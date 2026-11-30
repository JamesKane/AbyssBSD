/* SPDX-License-Identifier: BSD-2-Clause
 *
 * otorongo_application_v1 (PHASE4 S2.7): an application hides and shows
 * itself, and hears when it is hidden or shown. The wire side only; the
 * policy is Swift's, through the hooks (Shell.swift). C for the same reason
 * as the rest of this target: libwayland's implementation tables.
 */
#include "cwlroots.h"
#include "otorongo-application-v1-protocol.h"

#include <stdlib.h>

struct tw_applications {
    struct wl_global *global;
    struct wl_list resources;
    struct tw_application_hooks hooks;
};

static void application_destroy(struct wl_client *client, struct wl_resource *resource) {
    (void)client;
    wl_resource_destroy(resource);
}

static void application_hide(struct wl_client *client, struct wl_resource *resource) {
    struct tw_applications *a = wl_resource_get_user_data(resource);
    if (a) a->hooks.hide(a->hooks.ctx, client);
}

static void application_unhide(struct wl_client *client, struct wl_resource *resource, uint32_t activate) {
    struct tw_applications *a = wl_resource_get_user_data(resource);
    if (a) a->hooks.unhide(a->hooks.ctx, client, activate != 0);
}

static void application_hide_others(struct wl_client *client, struct wl_resource *resource) {
    struct tw_applications *a = wl_resource_get_user_data(resource);
    if (a) a->hooks.hide_others(a->hooks.ctx, client);
}

static void application_unhide_all(struct wl_client *client, struct wl_resource *resource) {
    struct tw_applications *a = wl_resource_get_user_data(resource);
    if (a) a->hooks.unhide_all(a->hooks.ctx, client);
}

static void application_set_menu_address(struct wl_client *client, struct wl_resource *resource,
                                         const char *address) {
    struct tw_applications *a = wl_resource_get_user_data(resource);
    if (!a) return;
    if (address[0] != '\0' && !tw_menu_address_valid(address)) {
        wl_resource_post_error(resource, OTORONGO_APPLICATION_V1_ERROR_BAD_ADDRESS,
                               "the address is not a service name");
        return;
    }
    a->hooks.set_menu_address(a->hooks.ctx, client, address);
}

static void application_activate(struct wl_client *client, struct wl_resource *resource) {
    struct tw_applications *a = wl_resource_get_user_data(resource);
    if (a) a->hooks.activate(a->hooks.ctx, client);
}

static const struct otorongo_application_v1_interface application_impl = {
    .destroy = application_destroy,
    .hide = application_hide,
    .unhide = application_unhide,
    .hide_others = application_hide_others,
    .unhide_all = application_unhide_all,
    .set_menu_address = application_set_menu_address,
    .activate = application_activate,
};

static void application_resource_destroyed(struct wl_resource *resource) {
    wl_list_remove(wl_resource_get_link(resource));
}

static void application_bind(struct wl_client *client, void *data, uint32_t version, uint32_t id) {
    struct tw_applications *a = data;
    struct wl_resource *r = wl_resource_create(client, &otorongo_application_v1_interface, (int)version, id);
    if (!r) { wl_client_post_no_memory(client); return; }
    wl_resource_set_implementation(r, &application_impl, a, application_resource_destroyed);
    wl_list_insert(&a->resources, wl_resource_get_link(r));
    otorongo_application_v1_send_hidden(r, a->hooks.is_hidden(a->hooks.ctx, client));
    if (version >= OTORONGO_APPLICATION_V1_ACTIVE_SINCE_VERSION)
        otorongo_application_v1_send_active(r, a->hooks.is_active(a->hooks.ctx, client));
}

struct tw_applications *tw_applications_create(struct wl_display *display,
                                               const struct tw_application_hooks *hooks) {
    struct tw_applications *a = calloc(1, sizeof(*a));
    if (!a) return NULL;
    wl_list_init(&a->resources);
    a->hooks = *hooks;
    a->global = wl_global_create(display, &otorongo_application_v1_interface, 2, a, application_bind);
    if (!a->global) { free(a); return NULL; }
    return a;
}

void tw_applications_destroy(struct tw_applications *a) {
    if (!a) return;
    /* Objects clients still hold now do nothing: their data is gone. */
    struct wl_resource *res, *tmp;
    wl_resource_for_each_safe(res, tmp, &a->resources) {
        wl_resource_set_user_data(res, NULL);
        wl_list_remove(wl_resource_get_link(res));
        wl_list_init(wl_resource_get_link(res));
    }
    wl_global_destroy(a->global);
    free(a);
}

void tw_applications_send_hidden(struct tw_applications *a, struct wl_client *client, bool hidden) {
    if (!a) return;
    struct wl_resource *r;
    wl_resource_for_each(r, &a->resources) {
        if (wl_resource_get_client(r) == client) otorongo_application_v1_send_hidden(r, hidden);
    }
}

void tw_applications_send_active(struct tw_applications *a, struct wl_client *client, bool active) {
    if (!a) return;
    struct wl_resource *r;
    wl_resource_for_each(r, &a->resources) {
        if (wl_resource_get_client(r) == client &&
            wl_resource_get_version(r) >= OTORONGO_APPLICATION_V1_ACTIVE_SINCE_VERSION)
            otorongo_application_v1_send_active(r, active);
    }
}
