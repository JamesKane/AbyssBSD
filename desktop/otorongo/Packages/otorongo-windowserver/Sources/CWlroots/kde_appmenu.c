/* SPDX-License-Identifier: BSD-2-Clause
 *
 * org_kde_kwin_appmenu_manager (PHASE4 S7.Q): how a Qt application with
 * KDE's platform integration says where a window's menu bar is on D-Bus.
 * Our own protocol file (Protocols/org-kde-appmenu.xml, ADR-0002's amendment
 * of 2026-11-30). The wire side only; the policy is Swift's, through the
 * hooks (KdeAppMenu.swift).
 *
 * Unlike gtk_shell1 this interface has no capabilities event, so the only
 * way to say "no global menu here" is to have no global: it is created
 * while a menu bar runs (`tw_kde_appmenu_set_offered`) and removed when it
 * goes. Qt reads the registry once, at start.
 *
 * One record per org_kde_kwin_appmenu object. It forgets its wl_surface when
 * either goes (the surface, or the object by `release`, destroy or the
 * client leaving), through one idempotent `detach`; the object stays,
 * inert, until the client lets it go. A second object for a surface
 * detaches the first.
 */
#include "cwlroots.h"
#include "org-kde-appmenu-protocol.h"

#include <stdlib.h>

struct tw_kde_appmenu_object {
    struct wl_list link;                /* tw_kde_appmenu.objects */
    struct tw_kde_appmenu *manager;     /* NULL once the manager is destroyed */
    struct wl_resource *resource;
    struct wlr_surface *surface;        /* NULL once detached */
    struct wl_listener surface_destroy;
};

struct tw_kde_appmenu {
    struct wl_display *display;
    struct wl_global *global;           /* NULL while not offered */
    struct wl_list resources;           /* bound managers */
    struct wl_list objects;             /* struct tw_kde_appmenu_object */
    struct tw_kde_appmenu_hooks hooks;
};

static struct tw_kde_appmenu_object *find(struct tw_kde_appmenu *m, struct wlr_surface *surface) {
    struct tw_kde_appmenu_object *o;
    wl_list_for_each(o, &m->objects, link) {
        if (o->surface == surface) return o;
    }
    return NULL;
}

/* The record forgets its surface, and Swift hears of it once. */
static void detach(struct tw_kde_appmenu_object *o) {
    if (!o->surface) return;
    struct wlr_surface *surface = o->surface;
    o->surface = NULL;
    wl_list_remove(&o->surface_destroy.link);
    wl_list_init(&o->surface_destroy.link);
    if (o->manager && o->manager->hooks.gone) o->manager->hooks.gone(o->manager->hooks.ctx, surface);
}

static void surface_destroyed(struct wl_listener *listener, void *data) {
    (void)data;
    struct tw_kde_appmenu_object *o = wl_container_of(listener, o, surface_destroy);
    detach(o);
}

/* MARK: - org_kde_kwin_appmenu */

static void appmenu_set_address(struct wl_client *client, struct wl_resource *resource,
                                const char *service_name, const char *object_path) {
    struct tw_kde_appmenu_object *o = wl_resource_get_user_data(resource);
    if (!o || !o->surface || !o->manager || !o->manager->hooks.address) return;
    o->manager->hooks.address(o->manager->hooks.ctx, client, o->surface, service_name, object_path);
}

static void appmenu_release(struct wl_client *client, struct wl_resource *resource) {
    (void)client;
    wl_resource_destroy(resource);
}

static const struct org_kde_kwin_appmenu_interface appmenu_impl = {
    .set_address = appmenu_set_address,
    .release = appmenu_release,
};

static void appmenu_resource_destroyed(struct wl_resource *resource) {
    struct tw_kde_appmenu_object *o = wl_resource_get_user_data(resource);
    if (!o) return;
    detach(o);
    wl_list_remove(&o->link);
    free(o);
}

/* MARK: - org_kde_kwin_appmenu_manager */

static void manager_create(struct wl_client *client, struct wl_resource *resource, uint32_t id,
                           struct wl_resource *surface_resource) {
    struct tw_kde_appmenu *m = wl_resource_get_user_data(resource);
    struct wlr_surface *surface = wlr_surface_from_resource(surface_resource);
    struct wl_resource *r = wl_resource_create(client, &org_kde_kwin_appmenu_interface, wl_resource_get_version(resource), id);
    if (!r) { wl_client_post_no_memory(client); return; }
    if (!m) {
        /* The manager is gone: an inert object. */
        wl_resource_set_implementation(r, &appmenu_impl, NULL, NULL);
        return;
    }
    struct tw_kde_appmenu_object *old = find(m, surface);
    if (old) detach(old);
    struct tw_kde_appmenu_object *o = calloc(1, sizeof(*o));
    if (!o) { wl_resource_destroy(r); wl_client_post_no_memory(client); return; }
    o->manager = m;
    o->resource = r;
    o->surface = surface;
    o->surface_destroy.notify = surface_destroyed;
    wl_signal_add(&surface->events.destroy, &o->surface_destroy);
    wl_list_insert(&m->objects, &o->link);
    wl_resource_set_implementation(r, &appmenu_impl, o, appmenu_resource_destroyed);
}

static const struct org_kde_kwin_appmenu_manager_interface manager_impl = {
    .create = manager_create,
};

static void manager_resource_destroyed(struct wl_resource *resource) {
    wl_list_remove(wl_resource_get_link(resource));
}

static void manager_bind(struct wl_client *client, void *data, uint32_t version, uint32_t id) {
    struct tw_kde_appmenu *m = data;
    struct wl_resource *r = wl_resource_create(client, &org_kde_kwin_appmenu_manager_interface, (int)version, id);
    if (!r) { wl_client_post_no_memory(client); return; }
    wl_resource_set_implementation(r, &manager_impl, m, manager_resource_destroyed);
    wl_list_insert(&m->resources, wl_resource_get_link(r));
}

/* MARK: - Setup */

struct tw_kde_appmenu *tw_kde_appmenu_create(struct wl_display *display, const struct tw_kde_appmenu_hooks *hooks) {
    struct tw_kde_appmenu *m = calloc(1, sizeof(*m));
    if (!m) return NULL;
    m->display = display;
    if (hooks) m->hooks = *hooks;
    wl_list_init(&m->resources);
    wl_list_init(&m->objects);
    return m;
}

bool tw_kde_appmenu_set_offered(struct tw_kde_appmenu *m, bool offered) {
    if (!m) return false;
    if (offered && !m->global) {
        m->global = wl_global_create(m->display, &org_kde_kwin_appmenu_manager_interface, 1, m, manager_bind);
    } else if (!offered && m->global) {
        wl_global_destroy(m->global);
        m->global = NULL;
    }
    return (m->global != NULL) == offered;
}

bool tw_kde_appmenu_is_offered(struct tw_kde_appmenu *m) {
    return m && m->global;
}

void tw_kde_appmenu_destroy(struct tw_kde_appmenu *m) {
    if (!m) return;
    /* No hook is called from here: the Swift side is going too. Objects
     * clients still hold stay, inert, and free their own records. */
    m->hooks.gone = NULL;
    m->hooks.address = NULL;
    struct tw_kde_appmenu_object *o, *ot;
    wl_list_for_each_safe(o, ot, &m->objects, link) {
        detach(o);
        o->manager = NULL;
        wl_list_remove(&o->link);
        wl_list_init(&o->link);
    }
    struct wl_resource *r, *rt;
    wl_resource_for_each_safe(r, rt, &m->resources) {
        wl_resource_set_user_data(r, NULL);
        wl_list_remove(wl_resource_get_link(r));
        wl_list_init(wl_resource_get_link(r));
    }
    if (m->global) wl_global_destroy(m->global);
    free(m);
}

int tw_kde_appmenu_object_count(struct tw_kde_appmenu *m) {
    if (!m) return 0;
    int n = 0;
    struct tw_kde_appmenu_object *o;
    wl_list_for_each(o, &m->objects, link) {
        if (o->surface) n++;
    }
    return n;
}
