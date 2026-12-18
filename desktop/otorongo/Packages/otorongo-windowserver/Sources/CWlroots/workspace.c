/* SPDX-License-Identifier: BSD-2-Clause
 *
 * otorongo_workspace_v1 (PHASE4 S5.5): the running applications, pushed to
 * any client that asks. The wire side only; what is listed is Swift's
 * (Workspace.swift). C for the same reason as the rest of this target.
 */
#include "cwlroots.h"
#include "otorongo-workspace-v1-protocol.h"

#include <stdlib.h>

struct tw_workspace {
    struct wl_global *global;
    struct wl_list resources;
    void *ctx;
    void (*bound)(void *ctx, struct wl_resource *resource);
};

static void workspace_destroy(struct wl_client *client, struct wl_resource *resource) {
    (void)client;
    wl_resource_destroy(resource);
}

static const struct otorongo_workspace_v1_interface workspace_impl = { .destroy = workspace_destroy };

static void workspace_resource_destroyed(struct wl_resource *resource) {
    wl_list_remove(wl_resource_get_link(resource));
}

static void workspace_bind(struct wl_client *client, void *data, uint32_t version, uint32_t id) {
    struct tw_workspace *w = data;
    struct wl_resource *r = wl_resource_create(client, &otorongo_workspace_v1_interface, (int)version, id);
    if (!r) { wl_client_post_no_memory(client); return; }
    wl_resource_set_implementation(r, &workspace_impl, w, workspace_resource_destroyed);
    wl_list_insert(&w->resources, wl_resource_get_link(r));
    w->bound(w->ctx, r);
}

struct tw_workspace *tw_workspace_create(struct wl_display *display, void *ctx,
                                         void (*bound)(void *ctx, struct wl_resource *resource)) {
    struct tw_workspace *w = calloc(1, sizeof(*w));
    if (!w) return NULL;
    wl_list_init(&w->resources);
    w->ctx = ctx;
    w->bound = bound;
    w->global = wl_global_create(display, &otorongo_workspace_v1_interface, 1, w, workspace_bind);
    if (!w->global) { free(w); return NULL; }
    return w;
}

void tw_workspace_destroy(struct tw_workspace *w) {
    if (!w) return;
    /* Objects clients still hold stay theirs to destroy. */
    struct wl_resource *res, *tmp;
    wl_resource_for_each_safe(res, tmp, &w->resources) {
        wl_resource_set_user_data(res, NULL);
        wl_list_remove(wl_resource_get_link(res));
        wl_list_init(wl_resource_get_link(res));
    }
    wl_global_destroy(w->global);
    free(w);
}

int tw_workspace_each(struct tw_workspace *w, void (*each)(void *ctx, struct wl_resource *resource), void *ctx) {
    if (!w) return 0;
    int n = 0;
    struct wl_resource *r;
    wl_resource_for_each(r, &w->resources) {
        if (each) each(ctx, r);
        n++;
    }
    return n;
}

void tw_workspace_send_application(struct wl_resource *resource, uint32_t app, int32_t pid, const char *app_id,
                                   uint32_t state) {
    otorongo_workspace_v1_send_application(resource, app, pid, app_id ? app_id : "", state);
}

void tw_workspace_send_done(struct wl_resource *resource) { otorongo_workspace_v1_send_done(resource); }
