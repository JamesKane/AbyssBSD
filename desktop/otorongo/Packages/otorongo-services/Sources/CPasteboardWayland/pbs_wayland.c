/* SPDX-License-Identifier: BSD-2-Clause
 *
 * See pbs_wayland.h.
 */
#include "pbs_wayland.h"

#include <errno.h>
#include <poll.h>
#include <stdlib.h>
#include <string.h>

#include <wayland-client.h>

#include "ext-data-control-v1-client-protocol.h"

/* As many names as an offer is listened for; more are dropped. */
#define PW_MIMES 256
#define PW_MIME_BYTES 255

struct offer {
    struct ext_data_control_offer_v1 *proxy;
    char *mimes[PW_MIMES];
    int n;
    struct offer *next;
};

struct pw {
    struct wl_display *display;
    struct wl_registry *registry;
    struct wl_seat *seat;
    struct ext_data_control_manager_v1 *manager;
    struct ext_data_control_device_v1 *device;
    struct pw_hooks hooks;
    /* Offers announced and not yet said to be a selection of either kind. */
    struct offer *pending;
    struct offer *selection;     /* the selection's, if it is another's */
    uint32_t selection_id;
    struct ext_data_control_source_v1 *source;
    char *mark;
    bool dead;
};

static void offer_free(struct offer *o) {
    if (!o) return;
    ext_data_control_offer_v1_destroy(o->proxy);
    for (int i = 0; i < o->n; i++) free(o->mimes[i]);
    free(o);
}

/* Take `proxy`'s offer off the pending list. */
static struct offer *claim(struct pw *p, struct ext_data_control_offer_v1 *proxy) {
    for (struct offer **at = &p->pending; *at; at = &(*at)->next) {
        if ((*at)->proxy == proxy) {
            struct offer *o = *at;
            *at = o->next;
            o->next = NULL;
            return o;
        }
    }
    return NULL;
}

static void offer_mime(void *data, struct ext_data_control_offer_v1 *proxy, const char *mime) {
    struct offer *o = data;
    (void)proxy;
    if (o->n >= PW_MIMES || strlen(mime) > PW_MIME_BYTES) return;
    char *copy = strdup(mime);
    if (copy) o->mimes[o->n++] = copy;
}

static const struct ext_data_control_offer_v1_listener offer_listener = { offer_mime };

static void device_data_offer(void *data, struct ext_data_control_device_v1 *device,
                              struct ext_data_control_offer_v1 *proxy) {
    struct pw *p = data;
    (void)device;
    struct offer *o = calloc(1, sizeof(*o));
    if (!o) {
        ext_data_control_offer_v1_destroy(proxy);
        return;
    }
    o->proxy = proxy;
    o->next = p->pending;
    p->pending = o;
    ext_data_control_offer_v1_add_listener(proxy, &offer_listener, o);
}

static void device_selection(void *data, struct ext_data_control_device_v1 *device,
                             struct ext_data_control_offer_v1 *proxy) {
    struct pw *p = data;
    (void)device;
    offer_free(p->selection);
    p->selection = NULL;
    p->selection_id++;
    if (!proxy) {
        p->hooks.emptied(p->hooks.ctx);
        return;
    }
    struct offer *o = claim(p, proxy);
    if (!o) return;
    for (int i = 0; p->mark && i < o->n; i++) {
        if (strcmp(o->mimes[i], p->mark) == 0) {    /* ours, told back */
            offer_free(o);
            return;
        }
    }
    p->selection = o;
    p->hooks.selection(p->hooks.ctx, p->selection_id, (const char *const *)o->mimes, o->n);
}

static void device_primary(void *data, struct ext_data_control_device_v1 *device,
                           struct ext_data_control_offer_v1 *proxy) {
    (void)device;
    if (proxy) offer_free(claim(data, proxy));
}

static void device_finished(void *data, struct ext_data_control_device_v1 *device) {
    struct pw *p = data;
    (void)device;
    p->dead = true;
}

static const struct ext_data_control_device_v1_listener device_listener = {
    device_data_offer, device_selection, device_finished, device_primary,
};

static void source_send(void *data, struct ext_data_control_source_v1 *source, const char *mime, int32_t fd) {
    struct pw *p = data;
    (void)source;
    p->hooks.send(p->hooks.ctx, mime, fd);
}

static void source_cancelled(void *data, struct ext_data_control_source_v1 *source) {
    struct pw *p = data;
    if (p->source == source) p->source = NULL;
    ext_data_control_source_v1_destroy(source);
}

static const struct ext_data_control_source_v1_listener source_listener = { source_send, source_cancelled };

static void registry_global(void *data, struct wl_registry *registry, uint32_t name, const char *interface,
                            uint32_t version) {
    struct pw *p = data;
    (void)version;
    if (!p->seat && strcmp(interface, wl_seat_interface.name) == 0)
        p->seat = wl_registry_bind(registry, name, &wl_seat_interface, 1);
    else if (!p->manager && strcmp(interface, ext_data_control_manager_v1_interface.name) == 0)
        p->manager = wl_registry_bind(registry, name, &ext_data_control_manager_v1_interface, 1);
}

static void registry_removed(void *data, struct wl_registry *registry, uint32_t name) {
    (void)data;
    (void)registry;
    (void)name;
}

static const struct wl_registry_listener registry_listener = { registry_global, registry_removed };

struct pw *pw_new(const char *display, const struct pw_hooks *hooks, const char **why) {
    struct pw *p = calloc(1, sizeof(*p));
    const char *reason = "no memory";
    if (!p) goto fail;
    p->hooks = *hooks;
    p->display = wl_display_connect(display);
    reason = "no Wayland server";
    if (!p->display) goto fail;
    p->registry = wl_display_get_registry(p->display);
    wl_registry_add_listener(p->registry, &registry_listener, p);
    if (wl_display_roundtrip(p->display) < 0) goto fail;
    reason = "no seat";
    if (!p->seat) goto fail;
    reason = "no data control: not the privileged socket?";
    if (!p->manager) goto fail;
    p->device = ext_data_control_manager_v1_get_data_device(p->manager, p->seat);
    ext_data_control_device_v1_add_listener(p->device, &device_listener, p);
    reason = "the server went";
    if (wl_display_roundtrip(p->display) < 0) goto fail;
    return p;
fail:
    if (why) *why = reason;
    pw_destroy(p);
    return NULL;
}

void pw_destroy(struct pw *p) {
    if (!p) return;
    offer_free(p->selection);
    while (p->pending) {
        struct offer *o = p->pending;
        p->pending = o->next;
        offer_free(o);
    }
    if (p->source) ext_data_control_source_v1_destroy(p->source);
    if (p->device) ext_data_control_device_v1_destroy(p->device);
    if (p->manager) ext_data_control_manager_v1_destroy(p->manager);
    if (p->seat) wl_seat_destroy(p->seat);
    if (p->registry) wl_registry_destroy(p->registry);
    if (p->display) wl_display_disconnect(p->display);
    free(p->mark);
    free(p);
}

int pw_fd(struct pw *p) { return wl_display_get_fd(p->display); }

bool pw_dispatch(struct pw *p) {
    while (wl_display_prepare_read(p->display) != 0) {
        if (wl_display_dispatch_pending(p->display) < 0) return false;
    }
    struct pollfd ready = { .fd = wl_display_get_fd(p->display), .events = POLLIN };
    if (poll(&ready, 1, 0) > 0) {
        if (wl_display_read_events(p->display) < 0) return false;
    } else {
        wl_display_cancel_read(p->display);
    }
    return wl_display_dispatch_pending(p->display) >= 0 && !p->dead;
}

int pw_flush(struct pw *p) {
    if (wl_display_flush(p->display) >= 0) return 1;
    return errno == EAGAIN ? 0 : -1;
}

bool pw_receive(struct pw *p, uint32_t offer, const char *mime, int fd) {
    if (!p->selection || offer != p->selection_id) return false;
    ext_data_control_offer_v1_receive(p->selection->proxy, mime, fd);
    return true;
}

void pw_set_selection(struct pw *p, const char *const *mimes, int n, const char *mark) {
    struct ext_data_control_source_v1 *source = NULL, *old = p->source;
    free(p->mark);
    p->mark = strdup(mark);
    if (n > 0) {
        source = ext_data_control_manager_v1_create_data_source(p->manager);
        ext_data_control_source_v1_add_listener(source, &source_listener, p);
        for (int i = 0; i < n; i++) ext_data_control_source_v1_offer(source, mimes[i]);
        ext_data_control_source_v1_offer(source, mark);
    }
    p->source = source;
    ext_data_control_device_v1_set_selection(p->device, source);
    if (old) ext_data_control_source_v1_destroy(old);
}
