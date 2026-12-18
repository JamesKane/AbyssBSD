/* SPDX-License-Identifier: BSD-2-Clause
 *
 * gtk_shell1 (PHASE4 S6.2): GTK's way to learn whether the desktop shows its
 * menus, and to say where a window's menus are on D-Bus. Our own protocol
 * file (Protocols/gtk-shell1.xml, ADR-0002's amendment of 2026-11-30). The
 * wire side only; the policy is Swift's, through the hooks (GtkShell.swift).
 * C for the same reason as the rest of this target: libwayland's
 * implementation tables and destroy listeners.
 *
 * One record per gtk_surface1. It forgets its wl_surface when either goes
 * (the surface, or the object by `release`, destroy or the client leaving),
 * through one idempotent `detach`; after the surface is gone the object
 * stays, inert, until the client lets it go.
 */
#include "cwlroots.h"
#include "gtk-shell1-protocol.h"

#include <stdlib.h>

#define TW_GTK_SHELL_VERSION 5

struct tw_gtk_surface {
    struct wl_list link;                /* tw_gtk_shell.surfaces */
    struct tw_gtk_shell *shell;         /* NULL once the shell is destroyed */
    struct wl_resource *resource;
    struct wlr_surface *surface;        /* NULL once detached */
    struct wl_listener surface_destroy;
};

struct tw_gtk_shell {
    struct wl_global *global;
    struct wl_list resources;           /* bound gtk_shell1 objects */
    struct wl_list surfaces;            /* struct tw_gtk_surface */
    struct tw_gtk_shell_hooks hooks;
};

static struct tw_gtk_surface *find(struct tw_gtk_shell *g, struct wlr_surface *surface) {
    struct tw_gtk_surface *s;
    wl_list_for_each(s, &g->surfaces, link) {
        if (s->surface == surface) return s;
    }
    return NULL;
}

/* The record forgets its surface, and Swift hears of it once. */
static void detach(struct tw_gtk_surface *s) {
    if (!s->surface) return;
    struct wlr_surface *surface = s->surface;
    s->surface = NULL;
    wl_list_remove(&s->surface_destroy.link);
    wl_list_init(&s->surface_destroy.link);
    if (s->shell && s->shell->hooks.gone) s->shell->hooks.gone(s->shell->hooks.ctx, surface);
}

static void surface_destroyed(struct wl_listener *listener, void *data) {
    (void)data;
    struct tw_gtk_surface *s = wl_container_of(listener, s, surface_destroy);
    detach(s);
}

/* MARK: - gtk_surface1 */

static void gtk_surface_set_dbus_properties(struct wl_client *client, struct wl_resource *resource,
                                            const char *application_id, const char *app_menu_path,
                                            const char *menubar_path, const char *window_object_path,
                                            const char *application_object_path, const char *unique_bus_name) {
    struct tw_gtk_surface *s = wl_resource_get_user_data(resource);
    if (!s || !s->surface || !s->shell || !s->shell->hooks.properties) return;
    const char *strings[TW_GTK_PROPERTIES] = {
        [TW_GTK_APPLICATION_ID] = application_id,
        [TW_GTK_APP_MENU_PATH] = app_menu_path,
        [TW_GTK_MENUBAR_PATH] = menubar_path,
        [TW_GTK_WINDOW_OBJECT_PATH] = window_object_path,
        [TW_GTK_APPLICATION_OBJECT_PATH] = application_object_path,
        [TW_GTK_UNIQUE_BUS_NAME] = unique_bus_name,
    };
    s->shell->hooks.properties(s->shell->hooks.ctx, client, s->surface, strings);
}

/* Every request of the version gets a slot: a NULL one crashes the server
 * the first time a client sends it (ADE HANDOFF §2.3). These are accepted
 * and ignored: Otorongo has no use for them (gtk-shell1.xml). */
static void gtk_surface_set_modal(struct wl_client *client, struct wl_resource *resource) {
    (void)client; (void)resource;
}
static void gtk_surface_unset_modal(struct wl_client *client, struct wl_resource *resource) {
    (void)client; (void)resource;
}
static void gtk_surface_present(struct wl_client *client, struct wl_resource *resource, uint32_t time) {
    (void)client; (void)resource; (void)time;
}
static void gtk_surface_request_focus(struct wl_client *client, struct wl_resource *resource,
                                      const char *startup_id) {
    (void)client; (void)resource; (void)startup_id;
}
static void gtk_surface_titlebar_gesture(struct wl_client *client, struct wl_resource *resource, uint32_t serial,
                                         struct wl_resource *seat, uint32_t gesture) {
    (void)client; (void)resource; (void)serial; (void)seat; (void)gesture;
}

static void gtk_surface_release(struct wl_client *client, struct wl_resource *resource) {
    (void)client;
    wl_resource_destroy(resource);
}

static const struct gtk_surface1_interface gtk_surface_impl = {
    .set_dbus_properties = gtk_surface_set_dbus_properties,
    .set_modal = gtk_surface_set_modal,
    .unset_modal = gtk_surface_unset_modal,
    .present = gtk_surface_present,
    .request_focus = gtk_surface_request_focus,
    .release = gtk_surface_release,
    .titlebar_gesture = gtk_surface_titlebar_gesture,
};

static void gtk_surface_resource_destroyed(struct wl_resource *resource) {
    struct tw_gtk_surface *s = wl_resource_get_user_data(resource);
    if (!s) return;
    detach(s);
    wl_list_remove(&s->link);
    free(s);
}

/* MARK: - gtk_shell1 */

static void shell_get_gtk_surface(struct wl_client *client, struct wl_resource *resource, uint32_t id,
                                  struct wl_resource *surface_resource) {
    struct tw_gtk_shell *g = wl_resource_get_user_data(resource);
    struct wlr_surface *surface = wlr_surface_from_resource(surface_resource);
    if (g && find(g, surface)) {
        wl_resource_post_error(resource, GTK_SHELL1_ERROR_SURFACE_EXISTS,
                               "the wl_surface already has a gtk_surface1");
        return;
    }
    struct wl_resource *r = wl_resource_create(client, &gtk_surface1_interface, wl_resource_get_version(resource), id);
    if (!r) { wl_client_post_no_memory(client); return; }
    if (!g) {
        /* The shell is gone: an inert object. */
        wl_resource_set_implementation(r, &gtk_surface_impl, NULL, NULL);
        return;
    }
    struct tw_gtk_surface *s = calloc(1, sizeof(*s));
    if (!s) { wl_resource_destroy(r); wl_client_post_no_memory(client); return; }
    s->shell = g;
    s->resource = r;
    s->surface = surface;
    s->surface_destroy.notify = surface_destroyed;
    wl_signal_add(&surface->events.destroy, &s->surface_destroy);
    wl_list_insert(&g->surfaces, &s->link);
    wl_resource_set_implementation(r, &gtk_surface_impl, s, gtk_surface_resource_destroyed);
}

static void shell_set_startup_id(struct wl_client *client, struct wl_resource *resource, const char *startup_id) {
    (void)client; (void)resource; (void)startup_id;
}
static void shell_system_bell(struct wl_client *client, struct wl_resource *resource, struct wl_resource *surface) {
    (void)client; (void)resource; (void)surface;
}
static void shell_notify_launch(struct wl_client *client, struct wl_resource *resource, const char *startup_id) {
    (void)client; (void)resource; (void)startup_id;
}

static const struct gtk_shell1_interface shell_impl = {
    .get_gtk_surface = shell_get_gtk_surface,
    .set_startup_id = shell_set_startup_id,
    .system_bell = shell_system_bell,
    .notify_launch = shell_notify_launch,
};

static void shell_resource_destroyed(struct wl_resource *resource) {
    wl_list_remove(wl_resource_get_link(resource));
}

static void shell_bind(struct wl_client *client, void *data, uint32_t version, uint32_t id) {
    struct tw_gtk_shell *g = data;
    struct wl_resource *r = wl_resource_create(client, &gtk_shell1_interface, (int)version, id);
    if (!r) { wl_client_post_no_memory(client); return; }
    wl_resource_set_implementation(r, &shell_impl, g, shell_resource_destroyed);
    wl_list_insert(&g->resources, wl_resource_get_link(r));
    uint32_t caps = g->hooks.capabilities ? g->hooks.capabilities(g->hooks.ctx) : 0;
    gtk_shell1_send_capabilities(r, caps);
}

/* MARK: - Setup */

struct tw_gtk_shell *tw_gtk_shell_create(struct wl_display *display, const struct tw_gtk_shell_hooks *hooks) {
    struct tw_gtk_shell *g = calloc(1, sizeof(*g));
    if (!g) return NULL;
    if (hooks) g->hooks = *hooks;
    wl_list_init(&g->resources);
    wl_list_init(&g->surfaces);
    g->global = wl_global_create(display, &gtk_shell1_interface, TW_GTK_SHELL_VERSION, g, shell_bind);
    if (!g->global) { free(g); return NULL; }
    return g;
}

void tw_gtk_shell_destroy(struct tw_gtk_shell *g) {
    if (!g) return;
    /* No hook is called from here: the Swift side is going too. Objects
     * clients still hold stay, inert, and free their own records. */
    g->hooks.gone = NULL;
    g->hooks.properties = NULL;
    struct tw_gtk_surface *s, *st;
    wl_list_for_each_safe(s, st, &g->surfaces, link) {
        detach(s);
        s->shell = NULL;
        wl_list_remove(&s->link);
        wl_list_init(&s->link);
    }
    struct wl_resource *r, *rt;
    wl_resource_for_each_safe(r, rt, &g->resources) {
        wl_resource_set_user_data(r, NULL);
        wl_list_remove(wl_resource_get_link(r));
        wl_list_init(wl_resource_get_link(r));
    }
    wl_global_destroy(g->global);
    free(g);
}

void tw_gtk_shell_send_capabilities(struct tw_gtk_shell *g, uint32_t capabilities) {
    if (!g) return;
    struct wl_resource *r;
    wl_resource_for_each(r, &g->resources) gtk_shell1_send_capabilities(r, capabilities);
}

int tw_gtk_surface_count(struct tw_gtk_shell *g) {
    if (!g) return 0;
    int n = 0;
    struct tw_gtk_surface *s;
    wl_list_for_each(s, &g->surfaces, link) {
        if (s->surface) n++;
    }
    return n;
}
