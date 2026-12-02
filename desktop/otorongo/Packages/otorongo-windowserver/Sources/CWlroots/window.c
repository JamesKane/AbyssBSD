/* SPDX-License-Identifier: BSD-2-Clause
 *
 * otorongo_window_v1 (PHASE5 T3): a window hangs from another of the same
 * application, as a sheet from the title bar or a drawer from a side. The
 * wire side only; where the window goes and what it covers is Swift's,
 * through the hooks (Compositor.swift). C for the same reason as the rest of
 * this target: libwayland's implementation tables.
 */
#include "cwlroots.h"
#include "otorongo-window-v1-protocol.h"

#include <stdlib.h>

struct tw_windows {
    struct wl_global *global;
    struct tw_window_hooks hooks;
    struct wl_list attachments;
};

/* One attachment object: what it says and the hooks that hear it. */
struct tw_attachment {
    struct tw_windows *windows;
    struct wl_resource *resource;
    struct wl_resource *sheet;
    struct wl_list link;
};

static void attachment_destroy(struct wl_client *client, struct wl_resource *resource) {
    (void)client;
    wl_resource_destroy(resource);
}

static void attachment_set_offset(struct wl_client *client, struct wl_resource *resource, int32_t offset) {
    (void)client;
    struct tw_attachment *a = wl_resource_get_user_data(resource);
    if (a && a->windows) a->windows->hooks.set_offset(a->windows->hooks.ctx, resource, offset);
}

static const struct otorongo_attachment_v1_interface attachment_impl = {
    .destroy = attachment_destroy,
    .set_offset = attachment_set_offset,
};

static void attachment_resource_destroyed(struct wl_resource *resource) {
    struct tw_attachment *a = wl_resource_get_user_data(resource);
    if (!a) return;
    if (a->windows) {
        a->windows->hooks.detach(a->windows->hooks.ctx, resource);
        wl_list_remove(&a->link);
    }
    free(a);
}

static void window_destroy(struct wl_client *client, struct wl_resource *resource) {
    (void)client;
    wl_resource_destroy(resource);
}

static void window_attach(struct wl_client *client, struct wl_resource *resource, uint32_t id,
                          struct wl_resource *surface, struct wl_resource *parent, uint32_t edge, int32_t offset) {
    struct tw_windows *w = wl_resource_get_user_data(resource);
    if (!w) return;
    if (edge < OTORONGO_WINDOW_V1_EDGE_TOP || edge > OTORONGO_WINDOW_V1_EDGE_RIGHT) {
        wl_resource_post_error(resource, OTORONGO_WINDOW_V1_ERROR_BAD_EDGE, "no such edge");
        return;
    }
    struct tw_attachment *a = calloc(1, sizeof(*a));
    if (!a) { wl_client_post_no_memory(client); return; }
    struct wl_resource *r = wl_resource_create(client, &otorongo_attachment_v1_interface,
                                               wl_resource_get_version(resource), id);
    if (!r) { free(a); wl_client_post_no_memory(client); return; }
    a->windows = w;
    a->resource = r;
    a->sheet = surface;
    wl_list_insert(&w->attachments, &a->link);
    wl_resource_set_implementation(r, &attachment_impl, a, attachment_resource_destroyed);
    if (surface == parent || !w->hooks.attach(w->hooks.ctx, client, r, surface, parent, edge, offset)) {
        /* Not a window of this client's, or a window from itself: the object stays, attached to
         * nothing, so the client's later requests on it are not errors. */
        wl_resource_post_error(resource, OTORONGO_WINDOW_V1_ERROR_BAD_SURFACE,
                               "the surface is not an xdg_toplevel of this client, or is its own parent");
    }
}

static const struct otorongo_window_v1_interface window_impl = {
    .destroy = window_destroy,
    .attach = window_attach,
};

static void window_bind(struct wl_client *client, void *data, uint32_t version, uint32_t id) {
    struct tw_windows *w = data;
    struct wl_resource *r = wl_resource_create(client, &otorongo_window_v1_interface, (int)version, id);
    if (!r) { wl_client_post_no_memory(client); return; }
    wl_resource_set_implementation(r, &window_impl, w, NULL);
}

struct tw_windows *tw_windows_create(struct wl_display *display, const struct tw_window_hooks *hooks) {
    struct tw_windows *w = calloc(1, sizeof(*w));
    if (!w) return NULL;
    w->hooks = *hooks;
    wl_list_init(&w->attachments);
    w->global = wl_global_create(display, &otorongo_window_v1_interface, 1, w, window_bind);
    if (!w->global) { free(w); return NULL; }
    return w;
}

void tw_windows_destroy(struct tw_windows *w) {
    if (!w) return;
    /* Objects clients still hold now do nothing: they have nobody to tell. */
    struct tw_attachment *a, *tmp;
    wl_list_for_each_safe(a, tmp, &w->attachments, link) {
        wl_list_remove(&a->link);
        a->windows = NULL;
    }
    wl_global_destroy(w->global);
    free(w);
}
