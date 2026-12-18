/* SPDX-License-Identifier: BSD-2-Clause
 *
 * otorongo_menu_manager_v1 (PHASE3 P3.7): which MenuWire service a surface's
 * menus live at. New for Otorongo, after ADE's abyss_menu_manager_v1 (menus.c,
 * 381a0bc4). C for the same reason as the rest of this target: libwayland's
 * implementation tables and destroy listeners.
 *
 * The WindowServer keeps one record per surface that has an address, and
 * forgets it when the surface goes. The policy (which address the menu bar
 * hears, and when) is Swift's, through one hook.
 */
#include "cwlroots.h"
#include "otorongo-menu-v1-protocol.h"

#include <stdlib.h>
#include <string.h>

#define TW_MENU_ADDRESS_MAX 64

struct tw_menu_record {
    struct wl_list link;
    struct tw_menus *menus;
    struct wlr_surface *surface;
    struct wl_listener surface_destroy;
    char address[TW_MENU_ADDRESS_MAX + 1];
};

struct tw_menus {
    struct wl_global *global;
    struct wl_list records;
    struct wl_list resources;   /* bound managers, so destroy can orphan them */
    void *ctx;
    tw_menu_changed_fn changed;
};

static struct tw_menu_record *find(struct tw_menus *m, struct wlr_surface *surface) {
    struct tw_menu_record *r;
    wl_list_for_each(r, &m->records, link) {
        if (r->surface == surface) return r;
    }
    return NULL;
}

static void forget(struct tw_menu_record *r) {
    wl_list_remove(&r->link);
    wl_list_remove(&r->surface_destroy.link);
    free(r);
}

static void surface_destroyed(struct wl_listener *listener, void *data) {
    (void)data;
    struct tw_menu_record *r = wl_container_of(listener, r, surface_destroy);
    struct tw_menus *m = r->menus;
    struct wlr_surface *surface = r->surface;
    forget(r);
    if (m->changed) m->changed(m->ctx, surface);
}

/* A service name, as bytes: 1–64 of [A-Za-z0-9._-], no leading or trailing
 * dot, no empty part (OtoIPC's Bootstrap.isValid). */
bool tw_menu_address_valid(const char *a) {
    size_t n = strlen(a);
    if (n == 0 || n > TW_MENU_ADDRESS_MAX || a[0] == '.' || a[n - 1] == '.') return false;
    for (size_t i = 0; i < n; i++) {
        unsigned char c = (unsigned char)a[i];
        bool ok = (c >= '0' && c <= '9') || (c >= 'A' && c <= 'Z') || (c >= 'a' && c <= 'z') ||
                  c == '-' || c == '_' || c == '.';
        if (!ok) return false;
        if (c == '.' && i > 0 && a[i - 1] == '.') return false;
    }
    return true;
}

static void manager_destroy(struct wl_client *client, struct wl_resource *resource) {
    (void)client;
    wl_resource_destroy(resource);
}

static void manager_set_address(struct wl_client *client, struct wl_resource *resource,
                                struct wl_resource *surface_resource, const char *address) {
    struct tw_menus *m = wl_resource_get_user_data(resource);
    if (!m) return;
    if (wl_resource_get_client(surface_resource) != client) {
        wl_resource_post_error(resource, OTORONGO_MENU_MANAGER_V1_ERROR_FOREIGN_SURFACE,
                               "the surface belongs to another client");
        return;
    }
    if (address[0] != '\0' && !tw_menu_address_valid(address)) {
        wl_resource_post_error(resource, OTORONGO_MENU_MANAGER_V1_ERROR_BAD_ADDRESS,
                               "the address is not a service name");
        return;
    }
    struct wlr_surface *surface = wlr_surface_from_resource(surface_resource);
    struct tw_menu_record *r = find(m, surface);
    if (address[0] == '\0') {
        if (!r) return;
        forget(r);
    } else {
        if (!r) {
            r = calloc(1, sizeof(*r));
            if (!r) { wl_client_post_no_memory(client); return; }
            r->menus = m;
            r->surface = surface;
            r->surface_destroy.notify = surface_destroyed;
            wl_signal_add(&surface->events.destroy, &r->surface_destroy);
            wl_list_insert(&m->records, &r->link);
        } else if (strcmp(r->address, address) == 0) {
            return;
        }
        strcpy(r->address, address);
    }
    if (m->changed) m->changed(m->ctx, surface);
}

static const struct otorongo_menu_manager_v1_interface manager_impl = {
    .destroy = manager_destroy,
    .set_address = manager_set_address,
};

static void manager_resource_destroyed(struct wl_resource *resource) {
    wl_list_remove(wl_resource_get_link(resource));
}

static void manager_bind(struct wl_client *client, void *data, uint32_t version, uint32_t id) {
    struct tw_menus *m = data;
    struct wl_resource *r = wl_resource_create(client, &otorongo_menu_manager_v1_interface, (int)version, id);
    if (!r) { wl_client_post_no_memory(client); return; }
    wl_resource_set_implementation(r, &manager_impl, m, manager_resource_destroyed);
    wl_list_insert(&m->resources, wl_resource_get_link(r));
}

struct tw_menus *tw_menus_create(struct wl_display *display, void *ctx, tw_menu_changed_fn changed) {
    struct tw_menus *m = calloc(1, sizeof(*m));
    if (!m) return NULL;
    wl_list_init(&m->records);
    wl_list_init(&m->resources);
    m->ctx = ctx;
    m->changed = changed;
    m->global = wl_global_create(display, &otorongo_menu_manager_v1_interface, 1, m, manager_bind);
    if (!m->global) { free(m); return NULL; }
    return m;
}

void tw_menus_destroy(struct tw_menus *m) {
    if (!m) return;
    struct tw_menu_record *r, *tmp;
    wl_list_for_each_safe(r, tmp, &m->records, link) forget(r);
    /* Managers clients still hold now do nothing: their data is gone. */
    struct wl_resource *res, *rtmp;
    wl_resource_for_each_safe(res, rtmp, &m->resources) {
        wl_resource_set_user_data(res, NULL);
        wl_list_remove(wl_resource_get_link(res));
        wl_list_init(wl_resource_get_link(res));
    }
    wl_global_destroy(m->global);
    free(m);
}

const char *tw_menu_address(struct tw_menus *m, struct wlr_surface *surface) {
    if (!m || !surface) return "";
    struct tw_menu_record *r = find(m, surface);
    return r ? r->address : "";
}

int tw_menu_record_count(struct tw_menus *m) {
    if (!m) return 0;
    return wl_list_length(&m->records);
}
