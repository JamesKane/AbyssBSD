/* SPDX-License-Identifier: BSD-2-Clause
 *
 * CWlroots: see include/cwlroots.h. From ADE (e329b0c2^), relicensed
 * BSD-2-Clause by the owner. */
#include "cwlroots.h"

#include <errno.h>
#include <stdlib.h>
#include <sys/types.h>
#include <unistd.h>
#if defined(__FreeBSD__)
#include <sys/rtprio.h>
#else
#ifndef _GNU_SOURCE
#define _GNU_SOURCE
#endif
#include <sched.h>
#ifndef SCHED_RESET_ON_FORK
#define SCHED_RESET_ON_FORK 0x40000000
#endif
#endif

static void tw_trampoline(struct wl_listener *listener, void *data) {
    /* wl_container_of is a macro; this line is the entire reason C is here. */
    struct tw_listener *l = wl_container_of(listener, l, listener);
    l->fn(l->ctx, data);
}

struct tw_listener *tw_listen(struct wl_signal *signal, tw_notify_fn fn, void *ctx) {
    struct tw_listener *l = calloc(1, sizeof(*l));
    if (!l) return NULL;
    l->fn = fn;
    l->ctx = ctx;
    l->listener.notify = tw_trampoline;
    wl_signal_add(signal, &l->listener);   /* static inline: also C-only */
    return l;
}

struct tw_listener *tw_listen_client_destroy(struct wl_client *client, tw_notify_fn fn, void *ctx) {
    struct tw_listener *l = calloc(1, sizeof(*l));
    if (!l) return NULL;
    l->fn = fn;
    l->ctx = ctx;
    l->listener.notify = tw_trampoline;
    wl_client_add_destroy_listener(client, &l->listener);
    return l;
}

void tw_listener_free(struct tw_listener *l) {
    if (!l) return;
    wl_list_remove(&l->listener.link);
    free(l);
}

void tw_log_silence(void) { wlr_log_init(WLR_SILENT, NULL); }
void tw_log_verbose(void) { wlr_log_init(WLR_DEBUG, NULL); }

size_t tw_output_config_heads(struct wlr_output_configuration_v1 *config,
                              struct wlr_output_configuration_head_v1 **out, size_t max) {
    size_t n = 0;
    struct wlr_output_configuration_head_v1 *h;
    wl_list_for_each(h, &config->heads, link) {
        if (n < max) out[n] = h;
        n++;
    }
    return n;
}

/* A stand-in for a hardware keyboard (BACKLOG T.2): a wlr_keyboard undertow
 * owns, with no keymap of its own — which is what libinput hands a compositor
 * on metal, and what a headless run otherwise never has. */
static const struct wlr_keyboard_impl stand_in_impl = { .name = "stand-in-keyboard" };

struct wlr_keyboard *tw_stand_in_keyboard_create(void) {
    struct wlr_keyboard *k = calloc(1, sizeof(*k));
    if (!k) return NULL;
    wlr_keyboard_init(k, &stand_in_impl, "stand-in keyboard");
    return k;
}

void tw_stand_in_keyboard_key(struct wlr_keyboard *k, uint32_t keycode, bool pressed, uint32_t time_msec) {
    struct wlr_keyboard_key_event e = {
        .time_msec = time_msec,
        .keycode = keycode,
        .update_state = true,
        .state = pressed ? WL_KEYBOARD_KEY_STATE_PRESSED : WL_KEYBOARD_KEY_STATE_RELEASED,
    };
    wlr_keyboard_notify_key(k, &e);
}

void tw_stand_in_keyboard_destroy(struct wlr_keyboard *k) {
    if (!k) return;
    wlr_keyboard_finish(k);
    free(k);
}

static const struct wlr_pointer_impl stand_in_pointer_impl = { .name = "stand-in-pointer" };

struct wlr_pointer *tw_stand_in_pointer_create(void) {
    struct wlr_pointer *p = calloc(1, sizeof(*p));
    if (!p) return NULL;
    wlr_pointer_init(p, &stand_in_pointer_impl, "stand-in pointer");
    return p;
}

void tw_stand_in_pointer_move(struct wlr_pointer *p, double x, double y, uint32_t time_msec) {
    struct wlr_pointer_motion_absolute_event e = { .pointer = p, .time_msec = time_msec, .x = x, .y = y };
    wl_signal_emit_mutable(&p->events.motion_absolute, &e);
    wl_signal_emit_mutable(&p->events.frame, p);
}

void tw_stand_in_pointer_move_relative(struct wlr_pointer *p, double dx, double dy, uint32_t time_msec) {
    struct wlr_pointer_motion_event e = {
        .pointer = p, .time_msec = time_msec, .delta_x = dx, .delta_y = dy, .unaccel_dx = dx, .unaccel_dy = dy,
    };
    wl_signal_emit_mutable(&p->events.motion, &e);
    wl_signal_emit_mutable(&p->events.frame, p);
}

void tw_stand_in_pointer_button(struct wlr_pointer *p, uint32_t button, bool pressed, uint32_t time_msec) {
    struct wlr_pointer_button_event e = {
        .pointer = p, .time_msec = time_msec, .button = button,
        .state = pressed ? WL_POINTER_BUTTON_STATE_PRESSED : WL_POINTER_BUTTON_STATE_RELEASED,
    };
    wlr_pointer_notify_button(p, &e);
    wl_signal_emit_mutable(&p->events.frame, p);
}

void tw_stand_in_pointer_destroy(struct wlr_pointer *p) {
    if (!p) return;
    wlr_pointer_finish(p);
    free(p);
}

int tw_client_pid_of(struct wl_resource *resource) {
    if (!resource) return -1;
    struct wl_client *c = wl_resource_get_client(resource);
    if (!c) return -1;
    pid_t pid = -1; uid_t uid; gid_t gid;
    wl_client_get_credentials(c, &pid, &uid, &gid);
    return pid;
}

int tw_request_realtime(int priority) {
#if defined(__FreeBSD__)
    struct rtprio rtp = { .type = RTP_PRIO_REALTIME, .prio = (u_short)(RTP_PRIO_MAX - priority) };
    return rtprio(RTP_SET, 0, &rtp) == 0 ? 0 : errno;
#else
    struct sched_param sp = { .sched_priority = priority };
    return sched_setscheduler(0, SCHED_FIFO | SCHED_RESET_ON_FORK, &sp) == 0 ? 0 : errno;
#endif
}
