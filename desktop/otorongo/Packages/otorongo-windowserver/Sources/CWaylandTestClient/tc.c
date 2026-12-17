/* SPDX-License-Identifier: BSD-2-Clause
 *
 * The WindowServer's test client: see include/tc.h.
 */
#define _GNU_SOURCE
#include "tc.h"

#include <errno.h>
#include <poll.h>
#include <stdlib.h>
#include <stdio.h>
#include <string.h>
#include <sys/mman.h>
#include <unistd.h>
#include <wayland-client.h>

#include "xdg-decoration-unstable-v1-client-protocol.h"
#include "xdg-shell-client-protocol.h"
#include "otorongo-shell-v1-client-protocol.h"
#include "otorongo-workspace-v1-client-protocol.h"
#include "otorongo-menu-v1-client-protocol.h"
#include "otorongo-application-v1-client-protocol.h"
#include "otorongo-window-v1-client-protocol.h"
#include "wlr-layer-shell-unstable-v1-client-protocol.h"
#include "ext-session-lock-v1-client-protocol.h"
#include "idle-inhibit-unstable-v1-client-protocol.h"
#include "pointer-constraints-unstable-v1-client-protocol.h"
#include "relative-pointer-unstable-v1-client-protocol.h"
#include "xdg-activation-v1-client-protocol.h"
#include "text-input-unstable-v3-client-protocol.h"
#include "wlr-output-management-unstable-v1-client-protocol.h"
#include "wlr-foreign-toplevel-management-unstable-v1-client-protocol.h"
#include "ext-foreign-toplevel-list-v1-client-protocol.h"
#include "gtk-shell1-client-protocol.h"
#include "org-kde-appmenu-client-protocol.h"

#define TC_MAX_GLOBALS 96

struct tc_client {
    struct wl_display *display;
    struct wl_registry *registry;
    struct wl_compositor *compositor;
    struct wl_subcompositor *subcompositor;
    struct wl_shm *shm;
    struct xdg_wm_base *wm_base;
    struct wl_seat *seat;
    struct wl_keyboard *keyboard;
    struct wl_pointer *pointer;
    struct zxdg_decoration_manager_v1 *decorations;
    char *globals[TC_MAX_GLOBALS];
    uint32_t global_names[TC_MAX_GLOBALS];
    int nglobals;
    bool failed;

    struct wl_output *output;
    struct zwlr_layer_shell_v1 *layer_shell;
    struct ext_session_lock_manager_v1 *lock_manager;
    struct ext_session_lock_v1 *lock;
    int locked, finished;
    struct zwp_idle_inhibit_manager_v1 *idle;
    struct zwp_pointer_constraints_v1 *constraints;
    struct zwp_relative_pointer_manager_v1 *relative_manager;
    struct zwp_relative_pointer_v1 *relative;
    int relative_motions;
    struct zwp_locked_pointer_v1 *locked_pointer;
    int pointer_locks, pointer_unlocks;
    struct xdg_activation_v1 *activation;
    char *token;
    struct zwp_text_input_manager_v3 *text_input_manager;
    struct zwp_text_input_v3 *text_input;
    int text_enters;
    struct zwlr_output_manager_v1 *output_manager;
    struct zwlr_output_head_v1 *heads[8];
    int nheads;
    uint32_t output_serial;
    int output_succeeded, output_failed, output_cancelled;
    struct ext_foreign_toplevel_list_v1 *toplevel_list;
    int foreign_toplevels;
    struct zwlr_foreign_toplevel_manager_v1 *wlr_toplevels;
    struct zwlr_foreign_toplevel_handle_v1 *wlr_handles[8];
    int nwlr_handles;
    struct gtk_shell1 *gtk;
    struct org_kde_kwin_appmenu_manager *kde;
    int gtk_capability_events;
    uint32_t gtk_capabilities;
    struct otorongo_shell_v1 *shell;
    struct otorongo_workspace_v1 *workspace;
    struct { uint32_t app; int32_t pid; uint32_t state; char app_id[512]; } running[16], building[16];
    int running_count, building_count, workspace_listings;
    uint32_t shell_focused;
    char shell_address[80];
    struct otorongo_menu_manager_v1 *menus;
    int keyboard_enters;
    uint32_t keyboard_enter_serial;
    struct otorongo_application_v1 *application;
    struct otorongo_window_v1 *window_manager;
    int application_active;
    int application_hidden, application_events;
    int shell_focus_events, shell_apps, shell_windows, shell_dones, shell_switches, shell_force_quit_requests;
    uint32_t shell_force_quit_app, shell_last_app, shell_last_window;
    int shell_keys;
    uint32_t shell_key_sym, shell_key_modifiers;
    int shell_switch_ends, shell_switch_cancelled;
    int shell_changes, shell_pushed_apps, shell_pushed_windows, shell_apps_before, shell_windows_before;
    bool shell_last_hidden;

    int keys;
    uint32_t last_key;
    struct wl_surface *keyboard_focus;
    int buttons, releases;
    uint32_t press_serial;
    struct wl_data_device_manager *data_manager;
    struct wl_data_source *drag_source;
    int drags_cancelled;
    struct wl_surface *pointer_focus;
    double px, py;
};

struct tc_window {
    struct tc_client *c;
    struct wl_surface *surface;
    struct xdg_surface *xdg;
    struct xdg_toplevel *toplevel;
    struct xdg_popup *popup;
    struct zxdg_toplevel_decoration_v1 *decoration;
    struct wl_buffer *buffer;
    struct wl_callback *frame;
    int32_t width, height;       /* what the next buffer is */
    int32_t want_w, want_h;      /* what the last toplevel configure said */
    int32_t buffer_w, buffer_h;
    uint32_t argb;
    int configures, closes, frames, popup_done, mode;
    bool activated, maximized, suspended;
    struct zwlr_layer_surface_v1 *layer;
    struct ext_session_lock_surface_v1 *lock_surface;
    struct wl_subsurface *subsurface;
    struct otorongo_attachment_v1 *attachment;
};

/* MARK: - Buffers */

static struct wl_buffer *make_buffer(struct tc_client *c, int32_t w, int32_t h, uint32_t argb) {
    size_t stride = (size_t)w * 4, size = stride * (size_t)h;
    int fd = memfd_create("otorongo-tc", MFD_CLOEXEC);
    if (fd < 0) return NULL;
    if (ftruncate(fd, (off_t)size) != 0) { close(fd); return NULL; }
    uint32_t *px = mmap(NULL, size, PROT_READ | PROT_WRITE, MAP_SHARED, fd, 0);
    if (px == MAP_FAILED) { close(fd); return NULL; }
    for (size_t i = 0; i < (size_t)w * (size_t)h; i++) px[i] = argb;
    munmap(px, size);
    struct wl_shm_pool *pool = wl_shm_create_pool(c->shm, fd, (int32_t)size);
    struct wl_buffer *b = wl_shm_pool_create_buffer(pool, 0, w, h, (int32_t)stride, WL_SHM_FORMAT_ARGB8888);
    wl_shm_pool_destroy(pool);
    close(fd);
    return b;
}

static void frame_done(void *data, struct wl_callback *cb, uint32_t time);
static const struct wl_callback_listener frame_listener = { .done = frame_done };

static void ask_frame(struct tc_window *w) {
    if (w->frame) return;
    w->frame = wl_surface_frame(w->surface);
    wl_callback_add_listener(w->frame, &frame_listener, w);
}

static void frame_done(void *data, struct wl_callback *cb, uint32_t time) {
    (void)time;
    struct tc_window *w = data;
    wl_callback_destroy(cb);
    w->frame = NULL;
    w->frames++;
    ask_frame(w);
    wl_surface_commit(w->surface);
}

/* Draw (if the size changed) and commit. */
static void present(struct tc_window *w) {
    if (!w->buffer || w->buffer_w != w->width || w->buffer_h != w->height) {
        struct wl_buffer *old = w->buffer;
        w->buffer = make_buffer(w->c, w->width, w->height, w->argb);
        w->buffer_w = w->width; w->buffer_h = w->height;
        wl_surface_attach(w->surface, w->buffer, 0, 0);
        wl_surface_damage_buffer(w->surface, 0, 0, w->width, w->height);
        if (old) wl_buffer_destroy(old);
    }
    ask_frame(w);
    wl_surface_commit(w->surface);
}

/* MARK: - xdg-shell */

static void wm_ping(void *data, struct xdg_wm_base *b, uint32_t serial) { (void)data; xdg_wm_base_pong(b, serial); }
static const struct xdg_wm_base_listener wm_listener = { .ping = wm_ping };

static void xdg_configure(void *data, struct xdg_surface *xdg, uint32_t serial) {
    struct tc_window *w = data;
    xdg_surface_ack_configure(xdg, serial);
    w->configures++;
    if (w->toplevel && w->want_w > 0 && w->want_h > 0) { w->width = w->want_w; w->height = w->want_h; }
    present(w);
}
static const struct xdg_surface_listener xdg_listener = { .configure = xdg_configure };

static void top_configure(void *data, struct xdg_toplevel *t, int32_t width, int32_t height,
                          struct wl_array *states) {
    (void)t;
    struct tc_window *w = data;
    w->want_w = width; w->want_h = height;
    w->activated = w->maximized = w->suspended = false;
    uint32_t *s;
    wl_array_for_each(s, states) {
        if (*s == XDG_TOPLEVEL_STATE_ACTIVATED) w->activated = true;
        if (*s == XDG_TOPLEVEL_STATE_MAXIMIZED) w->maximized = true;
        if (*s == 9 /* XDG_TOPLEVEL_STATE_SUSPENDED, v6 */) w->suspended = true;
    }
}
static void top_close(void *data, struct xdg_toplevel *t) { (void)t; ((struct tc_window *)data)->closes++; }
static void top_bounds(void *data, struct xdg_toplevel *t, int32_t w, int32_t h) { (void)data; (void)t; (void)w; (void)h; }
static void top_caps(void *data, struct xdg_toplevel *t, struct wl_array *caps) { (void)data; (void)t; (void)caps; }
static const struct xdg_toplevel_listener top_listener = {
    .configure = top_configure, .close = top_close, .configure_bounds = top_bounds, .wm_capabilities = top_caps,
};

static void popup_configure(void *data, struct xdg_popup *p, int32_t x, int32_t y, int32_t w, int32_t h) {
    (void)data; (void)p; (void)x; (void)y; (void)w; (void)h;
}
static void popup_done(void *data, struct xdg_popup *p) { (void)p; ((struct tc_window *)data)->popup_done++; }
static void popup_repositioned(void *data, struct xdg_popup *p, uint32_t token) { (void)data; (void)p; (void)token; }
static const struct xdg_popup_listener popup_listener = {
    .configure = popup_configure, .popup_done = popup_done, .repositioned = popup_repositioned,
};

static void deco_configure(void *data, struct zxdg_toplevel_decoration_v1 *d, uint32_t mode) {
    (void)d;
    ((struct tc_window *)data)->mode = mode == ZXDG_TOPLEVEL_DECORATION_V1_MODE_SERVER_SIDE ? 2 : 1;
}
static const struct zxdg_toplevel_decoration_v1_listener deco_listener = { .configure = deco_configure };

/* MARK: - Seat */

static void kb_keymap(void *data, struct wl_keyboard *k, uint32_t format, int32_t fd, uint32_t size) {
    (void)data; (void)k; (void)format; (void)size;
    close(fd);
}
static void kb_enter(void *data, struct wl_keyboard *k, uint32_t serial, struct wl_surface *s, struct wl_array *keys) {
    (void)k; (void)keys;
    ((struct tc_client *)data)->keyboard_enter_serial = serial;
    ((struct tc_client *)data)->keyboard_focus = s;
    ((struct tc_client *)data)->keyboard_enters++;
}
static void kb_leave(void *data, struct wl_keyboard *k, uint32_t serial, struct wl_surface *s) {
    (void)k; (void)serial;
    struct tc_client *c = data;
    if (c->keyboard_focus == s) c->keyboard_focus = NULL;
}
static void kb_key(void *data, struct wl_keyboard *k, uint32_t serial, uint32_t time, uint32_t key, uint32_t state) {
    (void)k; (void)serial; (void)time;
    struct tc_client *c = data;
    if (state == WL_KEYBOARD_KEY_STATE_PRESSED) { c->keys++; c->last_key = key; }
}
static void kb_mods(void *data, struct wl_keyboard *k, uint32_t serial, uint32_t d, uint32_t l, uint32_t lk,
                    uint32_t g) {
    (void)data; (void)k; (void)serial; (void)d; (void)l; (void)lk; (void)g;
}
static void kb_repeat(void *data, struct wl_keyboard *k, int32_t rate, int32_t delay) {
    (void)data; (void)k; (void)rate; (void)delay;
}
static const struct wl_keyboard_listener kb_listener = {
    .keymap = kb_keymap, .enter = kb_enter, .leave = kb_leave, .key = kb_key,
    .modifiers = kb_mods, .repeat_info = kb_repeat,
};

static void pt_enter(void *data, struct wl_pointer *p, uint32_t serial, struct wl_surface *s, wl_fixed_t x,
                     wl_fixed_t y) {
    (void)p; (void)serial;
    struct tc_client *c = data;
    c->pointer_focus = s; c->px = wl_fixed_to_double(x); c->py = wl_fixed_to_double(y);
}
static void pt_leave(void *data, struct wl_pointer *p, uint32_t serial, struct wl_surface *s) {
    (void)p; (void)serial;
    struct tc_client *c = data;
    if (c->pointer_focus == s) c->pointer_focus = NULL;
}
static void pt_motion(void *data, struct wl_pointer *p, uint32_t time, wl_fixed_t x, wl_fixed_t y) {
    (void)p; (void)time;
    struct tc_client *c = data;
    c->px = wl_fixed_to_double(x); c->py = wl_fixed_to_double(y);
}
static void pt_button(void *data, struct wl_pointer *p, uint32_t serial, uint32_t time, uint32_t button,
                      uint32_t state) {
    (void)p; (void)time; (void)button;
    struct tc_client *c = data;
    if (state == WL_POINTER_BUTTON_STATE_PRESSED) { c->buttons++; c->press_serial = serial; }
    else c->releases++;
}
static void pt_axis(void *data, struct wl_pointer *p, uint32_t time, uint32_t axis, wl_fixed_t v) {
    (void)data; (void)p; (void)time; (void)axis; (void)v;
}
static void pt_frame(void *data, struct wl_pointer *p) { (void)data; (void)p; }
static void pt_axis_source(void *data, struct wl_pointer *p, uint32_t s) { (void)data; (void)p; (void)s; }
static void pt_axis_stop(void *data, struct wl_pointer *p, uint32_t t, uint32_t a) {
    (void)data; (void)p; (void)t; (void)a;
}
static void pt_axis_discrete(void *data, struct wl_pointer *p, uint32_t a, int32_t d) {
    (void)data; (void)p; (void)a; (void)d;
}
static const struct wl_pointer_listener pt_listener = {
    .enter = pt_enter, .leave = pt_leave, .motion = pt_motion, .button = pt_button, .axis = pt_axis,
    .frame = pt_frame, .axis_source = pt_axis_source, .axis_stop = pt_axis_stop,
    .axis_discrete = pt_axis_discrete,
};

static void seat_caps(void *data, struct wl_seat *s, uint32_t caps) {
    struct tc_client *c = data;
    if ((caps & WL_SEAT_CAPABILITY_KEYBOARD) && !c->keyboard) {
        c->keyboard = wl_seat_get_keyboard(s);
        wl_keyboard_add_listener(c->keyboard, &kb_listener, c);
    }
    if ((caps & WL_SEAT_CAPABILITY_POINTER) && !c->pointer) {
        c->pointer = wl_seat_get_pointer(s);
        wl_pointer_add_listener(c->pointer, &pt_listener, c);
    }
}
static void seat_name(void *data, struct wl_seat *s, const char *name) { (void)data; (void)s; (void)name; }
static const struct wl_seat_listener seat_listener = { .capabilities = seat_caps, .name = seat_name };

/* MARK: - Registry */

static uint32_t min_u(uint32_t a, uint32_t b) { return a < b ? a : b; }

static void reg_global(void *data, struct wl_registry *r, uint32_t name, const char *iface, uint32_t version) {
    struct tc_client *c = data;
    if (c->nglobals < TC_MAX_GLOBALS) { c->global_names[c->nglobals] = name; c->globals[c->nglobals++] = strdup(iface); }
    if (!strcmp(iface, wl_compositor_interface.name)) {
        c->compositor = wl_registry_bind(r, name, &wl_compositor_interface, min_u(version, 4));
    } else if (!strcmp(iface, wl_subcompositor_interface.name)) {
        c->subcompositor = wl_registry_bind(r, name, &wl_subcompositor_interface, 1);
    } else if (!strcmp(iface, wl_shm_interface.name)) {
        c->shm = wl_registry_bind(r, name, &wl_shm_interface, 1);
    } else if (!strcmp(iface, xdg_wm_base_interface.name)) {
        c->wm_base = wl_registry_bind(r, name, &xdg_wm_base_interface, min_u(version, 6));
        xdg_wm_base_add_listener(c->wm_base, &wm_listener, c);
    } else if (!strcmp(iface, wl_data_device_manager_interface.name)) {
        c->data_manager = wl_registry_bind(r, name, &wl_data_device_manager_interface, min_u(version, 3));
    } else if (!strcmp(iface, wl_seat_interface.name)) {
        c->seat = wl_registry_bind(r, name, &wl_seat_interface, min_u(version, 5));
        wl_seat_add_listener(c->seat, &seat_listener, c);
    } else if (!strcmp(iface, zxdg_decoration_manager_v1_interface.name)) {
        c->decorations = wl_registry_bind(r, name, &zxdg_decoration_manager_v1_interface, 1);
    } else if (!strcmp(iface, wl_output_interface.name) && !c->output) {
        c->output = wl_registry_bind(r, name, &wl_output_interface, 1);
    } else if (!strcmp(iface, zwlr_layer_shell_v1_interface.name)) {
        c->layer_shell = wl_registry_bind(r, name, &zwlr_layer_shell_v1_interface, min_u(version, 4));
    } else if (!strcmp(iface, ext_session_lock_manager_v1_interface.name)) {
        c->lock_manager = wl_registry_bind(r, name, &ext_session_lock_manager_v1_interface, 1);
    } else if (!strcmp(iface, zwp_idle_inhibit_manager_v1_interface.name)) {
        c->idle = wl_registry_bind(r, name, &zwp_idle_inhibit_manager_v1_interface, 1);
    } else if (!strcmp(iface, zwp_pointer_constraints_v1_interface.name)) {
        c->constraints = wl_registry_bind(r, name, &zwp_pointer_constraints_v1_interface, 1);
    } else if (!strcmp(iface, zwp_relative_pointer_manager_v1_interface.name)) {
        c->relative_manager = wl_registry_bind(r, name, &zwp_relative_pointer_manager_v1_interface, 1);
    } else if (!strcmp(iface, xdg_activation_v1_interface.name)) {
        c->activation = wl_registry_bind(r, name, &xdg_activation_v1_interface, 1);
    } else if (!strcmp(iface, zwp_text_input_manager_v3_interface.name)) {
        c->text_input_manager = wl_registry_bind(r, name, &zwp_text_input_manager_v3_interface, 1);
    }
}
static void reg_remove(void *data, struct wl_registry *r, uint32_t name) { (void)data; (void)r; (void)name; }
static const struct wl_registry_listener reg_listener = { .global = reg_global, .global_remove = reg_remove };

/* MARK: - The client */

struct tc_client *tc_connect(const char *socket) {
    struct tc_client *c = calloc(1, sizeof(*c));
    if (!c) return NULL;
    c->display = wl_display_connect(socket);
    if (!c->display) { free(c); return NULL; }
    c->registry = wl_display_get_registry(c->display);
    wl_registry_add_listener(c->registry, &reg_listener, c);
    return c;
}

bool tc_pump(struct tc_client *c) {
    if (c->failed) return false;
    struct wl_display *d = c->display;
    while (wl_display_prepare_read(d) != 0) {
        if (wl_display_dispatch_pending(d) < 0) { c->failed = true; return false; }
    }
    if (wl_display_flush(d) < 0 && errno != EAGAIN) { wl_display_cancel_read(d); c->failed = true; return false; }
    struct pollfd p = { .fd = wl_display_get_fd(d), .events = POLLIN };
    if (poll(&p, 1, 0) > 0 && (p.revents & POLLIN)) {
        if (wl_display_read_events(d) < 0) { c->failed = true; return false; }
    } else {
        wl_display_cancel_read(d);
    }
    if (wl_display_dispatch_pending(d) < 0) { c->failed = true; return false; }
    if (wl_display_flush(d) < 0 && errno != EAGAIN) { c->failed = true; return false; }
    return wl_display_get_error(d) == 0;
}

bool tc_has_global(struct tc_client *c, const char *interface) {
    for (int i = 0; i < c->nglobals; i++) if (!strcmp(c->globals[i], interface)) return true;
    return false;
}

void tc_disconnect(struct tc_client *c) {
    if (!c) return;
    wl_display_disconnect(c->display);
    for (int i = 0; i < c->nglobals; i++) free(c->globals[i]);
    free(c);
}

static struct tc_window *window_new(struct tc_client *c, int32_t w, int32_t h, uint32_t argb) {
    if (!c->compositor || !c->shm || !c->wm_base) return NULL;
    struct tc_window *win = calloc(1, sizeof(*win));
    if (!win) return NULL;
    win->c = c; win->width = w; win->height = h; win->argb = argb;
    win->surface = wl_compositor_create_surface(c->compositor);
    win->xdg = xdg_wm_base_get_xdg_surface(c->wm_base, win->surface);
    xdg_surface_add_listener(win->xdg, &xdg_listener, win);
    return win;
}

struct tc_window *tc_window_create(struct tc_client *c, int32_t width, int32_t height, const char *title,
                                   const char *app_id, enum tc_decoration decoration, uint32_t argb) {
    struct tc_window *w = window_new(c, width, height, argb);
    if (!w) return NULL;
    w->toplevel = xdg_surface_get_toplevel(w->xdg);
    xdg_toplevel_add_listener(w->toplevel, &top_listener, w);
    if (title) xdg_toplevel_set_title(w->toplevel, title);
    if (app_id) xdg_toplevel_set_app_id(w->toplevel, app_id);
    if (decoration != TC_DECORATION_DONT_ASK && c->decorations) {
        w->decoration = zxdg_decoration_manager_v1_get_toplevel_decoration(c->decorations, w->toplevel);
        zxdg_toplevel_decoration_v1_add_listener(w->decoration, &deco_listener, w);
        zxdg_toplevel_decoration_v1_set_mode(w->decoration, decoration == TC_DECORATION_SERVER
                                             ? ZXDG_TOPLEVEL_DECORATION_V1_MODE_SERVER_SIDE
                                             : ZXDG_TOPLEVEL_DECORATION_V1_MODE_CLIENT_SIDE);
    }
    wl_surface_commit(w->surface);
    return w;
}

static struct tc_window *popup_new(struct tc_window *parent, int32_t x, int32_t y, int32_t width,
                                   int32_t height, uint32_t argb, uint32_t adjustment) {
    struct tc_client *c = parent->c;
    struct tc_window *w = window_new(c, width, height, argb);
    if (!w) return NULL;
    struct xdg_positioner *pos = xdg_wm_base_create_positioner(c->wm_base);
    xdg_positioner_set_size(pos, width, height);
    xdg_positioner_set_anchor_rect(pos, x, y, 1, 1);
    xdg_positioner_set_anchor(pos, XDG_POSITIONER_ANCHOR_TOP_LEFT);
    xdg_positioner_set_gravity(pos, XDG_POSITIONER_GRAVITY_BOTTOM_RIGHT);
    xdg_positioner_set_constraint_adjustment(pos, adjustment);
    w->popup = xdg_surface_get_popup(w->xdg, parent->xdg, pos);
    xdg_positioner_destroy(pos);
    xdg_popup_add_listener(w->popup, &popup_listener, w);
    wl_surface_commit(w->surface);
    return w;
}

struct tc_window *tc_popup_create(struct tc_window *parent, int32_t x, int32_t y, int32_t width,
                                  int32_t height, uint32_t argb) {
    return popup_new(parent, x, y, width, height, argb, XDG_POSITIONER_CONSTRAINT_ADJUSTMENT_NONE);
}

struct tc_window *tc_popup_create_sliding(struct tc_window *parent, int32_t x, int32_t y, int32_t width,
                                          int32_t height, uint32_t argb) {
    return popup_new(parent, x, y, width, height, argb,
                     XDG_POSITIONER_CONSTRAINT_ADJUSTMENT_SLIDE_X |
                     XDG_POSITIONER_CONSTRAINT_ADJUSTMENT_SLIDE_Y);
}

void tc_window_set_geometry(struct tc_window *w, int32_t x, int32_t y, int32_t width, int32_t height) {
    xdg_surface_set_window_geometry(w->xdg, x, y, width, height);
    wl_surface_commit(w->surface);
}

void tc_window_set_title(struct tc_window *w, const char *title) {
    if (w->toplevel) { xdg_toplevel_set_title(w->toplevel, title); wl_surface_commit(w->surface); }
}

void tc_window_request_maximized(struct tc_window *w, bool on) {
    if (!w->toplevel) return;
    if (on) xdg_toplevel_set_maximized(w->toplevel); else xdg_toplevel_unset_maximized(w->toplevel);
}

void tc_window_request_decoration(struct tc_window *w, enum tc_decoration decoration) {
    struct tc_client *c = w->c;
    if (!w->toplevel || !c->decorations || decoration == TC_DECORATION_DONT_ASK) return;
    if (!w->decoration) {
        w->decoration = zxdg_decoration_manager_v1_get_toplevel_decoration(c->decorations, w->toplevel);
        zxdg_toplevel_decoration_v1_add_listener(w->decoration, &deco_listener, w);
    }
    zxdg_toplevel_decoration_v1_set_mode(w->decoration, decoration == TC_DECORATION_SERVER
                                         ? ZXDG_TOPLEVEL_DECORATION_V1_MODE_SERVER_SIDE
                                         : ZXDG_TOPLEVEL_DECORATION_V1_MODE_CLIENT_SIDE);
}

void tc_window_set_input_region(struct tc_window *w, int x, int y, int width, int height) {
    struct wl_region *region = wl_compositor_create_region(w->c->compositor);
    wl_region_add(region, x, y, width, height);
    wl_surface_set_input_region(w->surface, region);
    wl_region_destroy(region);
    wl_surface_commit(w->surface);
}

void tc_window_destroy(struct tc_window *w) {
    if (!w) return;
    if (w->frame) wl_callback_destroy(w->frame);
    if (w->attachment) otorongo_attachment_v1_destroy(w->attachment);
    if (w->decoration) zxdg_toplevel_decoration_v1_destroy(w->decoration);
    if (w->toplevel) xdg_toplevel_destroy(w->toplevel);
    if (w->popup) xdg_popup_destroy(w->popup);
    if (w->layer) zwlr_layer_surface_v1_destroy(w->layer);
    if (w->lock_surface) ext_session_lock_surface_v1_destroy(w->lock_surface);
    if (w->xdg) xdg_surface_destroy(w->xdg);
    if (w->subsurface) wl_subsurface_destroy(w->subsurface);
    wl_surface_destroy(w->surface);
    if (w->buffer) wl_buffer_destroy(w->buffer);
    free(w);
}

/* MARK: - Subsurfaces */

struct tc_window *tc_subsurface_create(struct tc_window *parent, int32_t x, int32_t y, int32_t width,
                                       int32_t height, uint32_t argb) {
    struct tc_client *c = parent->c;
    if (!c->subcompositor) return NULL;
    struct tc_window *w = calloc(1, sizeof(*w));
    if (!w) return NULL;
    w->c = c;
    w->surface = wl_compositor_create_surface(c->compositor);
    w->subsurface = wl_subcompositor_get_subsurface(c->subcompositor, w->surface, parent->surface);
    wl_subsurface_set_position(w->subsurface, x, y);
    wl_subsurface_set_desync(w->subsurface);
    w->width = width; w->height = height; w->argb = argb;
    w->buffer = make_buffer(c, width, height, argb);
    w->buffer_w = width; w->buffer_h = height;
    wl_surface_attach(w->surface, w->buffer, 0, 0);
    wl_surface_damage_buffer(w->surface, 0, 0, width, height);
    wl_surface_commit(w->surface);
    wl_surface_commit(parent->surface);     /* applies the position */
    return w;
}

void tc_surface_recolor(struct tc_window *w, uint32_t argb) {
    struct wl_buffer *old = w->buffer;
    w->argb = argb;
    w->buffer = make_buffer(w->c, w->width, w->height, argb);
    w->buffer_w = w->width; w->buffer_h = w->height;
    wl_surface_attach(w->surface, w->buffer, 0, 0);
    wl_surface_damage_buffer(w->surface, 0, 0, w->width, w->height);
    wl_surface_commit(w->surface);
    if (old) wl_buffer_destroy(old);
}

int tc_window_configures(struct tc_window *w) { return w->configures; }
int32_t tc_window_width(struct tc_window *w) { return w->width; }
int32_t tc_window_height(struct tc_window *w) { return w->height; }
bool tc_window_activated(struct tc_window *w) { return w->activated; }
bool tc_window_maximized(struct tc_window *w) { return w->maximized; }
bool tc_window_suspended(struct tc_window *w) { return w->suspended; }
int tc_window_closes(struct tc_window *w) { return w->closes; }
int tc_window_frames(struct tc_window *w) { return w->frames; }
int tc_window_decoration(struct tc_window *w) { return w->mode; }
int tc_window_popup_done(struct tc_window *w) { return w->popup_done; }

int tc_keys(struct tc_client *c) { return c->keys; }
uint32_t tc_last_key(struct tc_client *c) { return c->last_key; }
bool tc_keyboard_focus_is(struct tc_client *c, struct tc_window *w) { return w && c->keyboard_focus == w->surface; }
int tc_buttons(struct tc_client *c) { return c->buttons; }
int tc_releases(struct tc_client *c) { return c->releases; }

/* MARK: - Drag and drop: only as far as the source's end */

static void src_target(void *d, struct wl_data_source *s, const char *m) { (void)d; (void)s; (void)m; }
static void src_send(void *d, struct wl_data_source *s, const char *m, int32_t fd) { (void)d; (void)s; (void)m; close(fd); }
static void src_cancelled(void *d, struct wl_data_source *s) { (void)s; ((struct tc_client *)d)->drags_cancelled++; }
static void src_dnd_drop(void *d, struct wl_data_source *s) { (void)d; (void)s; }
static void src_dnd_finished(void *d, struct wl_data_source *s) { (void)d; (void)s; }
static void src_action(void *d, struct wl_data_source *s, uint32_t a) { (void)d; (void)s; (void)a; }
static const struct wl_data_source_listener src_listener = {
    .target = src_target, .send = src_send, .cancelled = src_cancelled,
    .dnd_drop_performed = src_dnd_drop, .dnd_finished = src_dnd_finished, .action = src_action,
};

bool tc_start_drag(struct tc_window *w) {
    struct tc_client *c = w->c;
    if (!c->data_manager || !c->seat) return false;
    struct wl_data_device *device = wl_data_device_manager_get_data_device(c->data_manager, c->seat);
    c->drag_source = wl_data_device_manager_create_data_source(c->data_manager);
    wl_data_source_add_listener(c->drag_source, &src_listener, c);
    wl_data_source_offer(c->drag_source, "text/plain");
    wl_data_source_set_actions(c->drag_source, WL_DATA_DEVICE_MANAGER_DND_ACTION_COPY);
    wl_data_device_start_drag(device, c->drag_source, w->surface, NULL, c->press_serial);
    return true;
}

int tc_drags_cancelled(struct tc_client *c) { return c->drags_cancelled; }
bool tc_pointer_focus_is(struct tc_client *c, struct tc_window *w) { return w && c->pointer_focus == w->surface; }
double tc_pointer_x(struct tc_client *c) { return c->px; }
double tc_pointer_y(struct tc_client *c) { return c->py; }

/* MARK: - Connecting through a descriptor (loginwindow's WAYLAND_SOCKET) */

struct tc_client *tc_connect_fd(int fd) {
    struct tc_client *c = calloc(1, sizeof(*c));
    if (!c) return NULL;
    c->display = wl_display_connect_to_fd(fd);
    if (!c->display) { free(c); return NULL; }
    c->registry = wl_display_get_registry(c->display);
    wl_registry_add_listener(c->registry, &reg_listener, c);
    return c;
}

uint32_t tc_global_name(struct tc_client *c, const char *interface) {
    for (int i = 0; i < c->nglobals; i++) if (!strcmp(c->globals[i], interface)) return c->global_names[i];
    return 0;
}

/* MARK: - otorongo_shell_v1 */

static void sh_focused(void *data, struct otorongo_shell_v1 *s, uint32_t app, const char *app_id, const char *address) {
    (void)s; (void)app_id;
    struct tc_client *c = data;
    c->shell_focused = app; c->shell_focus_events++;
    strncpy(c->shell_address, address ? address : "", sizeof(c->shell_address) - 1);
    c->shell_address[sizeof(c->shell_address) - 1] = '\0';
}
static void sh_application(void *data, struct otorongo_shell_v1 *s, uint32_t app, const char *app_id, int32_t pid,
                           uint32_t hidden) {
    (void)s; (void)app_id; (void)pid;
    struct tc_client *c = data;
    c->shell_apps++; c->shell_last_app = app; c->shell_last_hidden = hidden != 0;
}
static void sh_window(void *data, struct otorongo_shell_v1 *s, uint32_t app, uint32_t window, const char *title,
                      uint32_t minimized) {
    (void)s; (void)app; (void)title; (void)minimized;
    struct tc_client *c = data;
    c->shell_windows++; c->shell_last_window = window;
}
static void sh_done(void *data, struct otorongo_shell_v1 *s) { (void)s; ((struct tc_client *)data)->shell_dones++; }
static void sh_changed(void *data, struct otorongo_shell_v1 *s) {
    (void)s;
    struct tc_client *c = data;
    c->shell_changes++;
    c->shell_pushed_apps = c->shell_apps - c->shell_apps_before;
    c->shell_pushed_windows = c->shell_windows - c->shell_windows_before;
    c->shell_apps_before = c->shell_apps;
    c->shell_windows_before = c->shell_windows;
}
static void sh_switch_ended(void *data, struct otorongo_shell_v1 *s, uint32_t cancelled) {
    (void)s;
    struct tc_client *c = data;
    c->shell_switch_ends++;
    c->shell_switch_cancelled = (int)cancelled;
}
static void sh_key_equivalent(void *data, struct otorongo_shell_v1 *s, uint32_t keysym, uint32_t modifiers) {
    (void)s;
    struct tc_client *c = data;
    c->shell_keys++;
    c->shell_key_sym = keysym;
    c->shell_key_modifiers = modifiers;
}
static void sh_switch(void *data, struct otorongo_shell_v1 *s, uint32_t forward) {
    (void)s; (void)forward; ((struct tc_client *)data)->shell_switches++;
}
static void sh_force_quit_requested(void *data, struct otorongo_shell_v1 *s, uint32_t app) {
    (void)s;
    struct tc_client *c = data;
    c->shell_force_quit_requests++; c->shell_force_quit_app = app;
}
static const struct otorongo_shell_v1_listener shell_listener = {
    .focused = sh_focused, .application = sh_application, .window = sh_window, .done = sh_done,
    .switch_applications = sh_switch, .force_quit_requested = sh_force_quit_requested,
    .changed = sh_changed,
    .switch_ended = sh_switch_ended,
    .key_equivalent = sh_key_equivalent,
};

bool tc_shell_bind(struct tc_client *c, uint32_t name) {
    if (c->shell || name == 0) return false;
    c->shell = wl_registry_bind(c->registry, name, &otorongo_shell_v1_interface, 4);
    otorongo_shell_v1_add_listener(c->shell, &shell_listener, c);
    return true;
}

void tc_shell_list(struct tc_client *c) { if (c->shell) otorongo_shell_v1_list(c->shell); }
void tc_shell_activate_app(struct tc_client *c, uint32_t app) { if (c->shell) otorongo_shell_v1_activate_app(c->shell, app); }
void tc_shell_activate_keeping_desktop(struct tc_client *c, uint32_t app) {
    if (c->shell) otorongo_shell_v1_activate_app_keeping_desktop(c->shell, app);
}
void tc_shell_set_minimize_effect(struct tc_client *c, uint32_t effect) {
    if (c->shell) otorongo_shell_v1_set_minimize_effect(c->shell, effect);
}
void tc_shell_hide_app(struct tc_client *c, uint32_t app) { if (c->shell) otorongo_shell_v1_hide_app(c->shell, app); }
void tc_shell_hide_others(struct tc_client *c, uint32_t app) { if (c->shell) otorongo_shell_v1_hide_others(c->shell, app); }
void tc_shell_show_all(struct tc_client *c) { if (c->shell) otorongo_shell_v1_show_all(c->shell); }
void tc_shell_activate_window(struct tc_client *c, uint32_t w) { if (c->shell) otorongo_shell_v1_activate_window(c->shell, w); }
void tc_shell_force_quit(struct tc_client *c, uint32_t app) { if (c->shell) otorongo_shell_v1_force_quit(c->shell, app); }
void tc_shell_watch(struct tc_client *c) {
    if (!c->shell) return;
    c->shell_apps_before = c->shell_apps;
    c->shell_windows_before = c->shell_windows;
    otorongo_shell_v1_watch(c->shell);
}
int tc_shell_changes(struct tc_client *c) { return c->shell_changes; }
int tc_shell_pushed_applications(struct tc_client *c) { return c->shell_pushed_apps; }
int tc_shell_pushed_windows(struct tc_client *c) { return c->shell_pushed_windows; }
uint32_t tc_shell_focused(struct tc_client *c) { return c->shell_focused; }
const char *tc_shell_focused_address(struct tc_client *c) { return c->shell_address; }

int tc_keyboard_enters(struct tc_client *c) { return c->keyboard_enters; }
uint32_t tc_keyboard_enter_serial(struct tc_client *c) { return c->keyboard_enter_serial; }

/* MARK: - otorongo_workspace_v1 */

static void ws_application(void *data, struct otorongo_workspace_v1 *w, uint32_t app, int32_t pid,
                           const char *app_id, uint32_t state) {
    (void)w;
    struct tc_client *c = data;
    if (c->building_count >= 16) return;
    int i = c->building_count++;
    c->building[i].app = app; c->building[i].pid = pid; c->building[i].state = state;
    snprintf(c->building[i].app_id, sizeof(c->building[i].app_id), "%s", app_id);
}
static void ws_done(void *data, struct otorongo_workspace_v1 *w) {
    (void)w;
    struct tc_client *c = data;
    memcpy(c->running, c->building, sizeof(c->running));
    c->running_count = c->building_count;
    c->building_count = 0;
    c->workspace_listings++;
}
static const struct otorongo_workspace_v1_listener workspace_listener = {
    .application = ws_application,
    .done = ws_done,
};

bool tc_workspace_bind(struct tc_client *c) {
    if (c->workspace) return true;
    uint32_t name = tc_global_name(c, "otorongo_workspace_v1");
    if (!name) return false;
    c->workspace = wl_registry_bind(c->registry, name, &otorongo_workspace_v1_interface, 1);
    otorongo_workspace_v1_add_listener(c->workspace, &workspace_listener, c);
    return true;
}
int tc_workspace_listings(struct tc_client *c) { return c->workspace_listings; }
int tc_workspace_count(struct tc_client *c) { return c->running_count; }
uint32_t tc_workspace_app(struct tc_client *c, int i) { return i < c->running_count ? c->running[i].app : 0; }
int32_t tc_workspace_pid(struct tc_client *c, int i) { return i < c->running_count ? c->running[i].pid : 0; }
uint32_t tc_workspace_state(struct tc_client *c, int i) { return i < c->running_count ? c->running[i].state : 0; }
const char *tc_workspace_app_id(struct tc_client *c, int i) {
    return i < c->running_count ? c->running[i].app_id : "";
}

/* MARK: - otorongo_application_v1 */

static void app_hidden(void *data, struct otorongo_application_v1 *a, uint32_t hidden) {
    (void)a;
    struct tc_client *c = data;
    c->application_hidden = (int)hidden;
    c->application_events++;
}
static void app_active(void *data, struct otorongo_application_v1 *a, uint32_t active) {
    (void)a;
    ((struct tc_client *)data)->application_active = (int)active;
}
static const struct otorongo_application_v1_listener application_listener = {
    .hidden = app_hidden,
    .active = app_active,
};

bool tc_application_bind(struct tc_client *c) {
    if (c->application) return true;
    uint32_t name = tc_global_name(c, "otorongo_application_v1");
    if (!name) return false;
    c->application_hidden = -1;
    c->application = wl_registry_bind(c->registry, name, &otorongo_application_v1_interface, 2);
    otorongo_application_v1_add_listener(c->application, &application_listener, c);
    return true;
}
void tc_application_hide(struct tc_client *c) {
    if (c->application) otorongo_application_v1_hide(c->application);
}
void tc_application_unhide(struct tc_client *c, bool activate) {
    if (c->application) otorongo_application_v1_unhide(c->application, activate);
}
int tc_application_hidden(struct tc_client *c) { return c->application ? c->application_hidden : -1; }
void tc_application_hide_others(struct tc_client *c) {
    if (c->application) otorongo_application_v1_hide_others(c->application);
}
void tc_application_unhide_all(struct tc_client *c) {
    if (c->application) otorongo_application_v1_unhide_all(c->application);
}
void tc_application_set_menu_address(struct tc_client *c, const char *address) {
    if (c->application) otorongo_application_v1_set_menu_address(c->application, address);
}
void tc_application_activate(struct tc_client *c) {
    if (c->application) otorongo_application_v1_activate(c->application);
}
int tc_application_active(struct tc_client *c) { return c->application ? c->application_active : -1; }
int tc_application_events(struct tc_client *c) { return c->application_events; }

/* MARK: - otorongo_menu_manager_v1 */

bool tc_menu_set_address(struct tc_window *w, const char *address) {
    struct tc_client *c = w->c;
    if (!c->menus) {
        uint32_t name = tc_global_name(c, "otorongo_menu_manager_v1");
        if (name == 0) return false;
        c->menus = wl_registry_bind(c->registry, name, &otorongo_menu_manager_v1_interface, 1);
    }
    otorongo_menu_manager_v1_set_address(c->menus, w->surface, address);
    return true;
}
int tc_shell_focus_events(struct tc_client *c) { return c->shell_focus_events; }
int tc_shell_applications(struct tc_client *c) { return c->shell_apps; }
int tc_shell_windows(struct tc_client *c) { return c->shell_windows; }
uint32_t tc_shell_last_application(struct tc_client *c) { return c->shell_last_app; }
int tc_shell_dones(struct tc_client *c) { return c->shell_dones; }
int tc_shell_switches(struct tc_client *c) { return c->shell_switches; }
void tc_shell_take_switching(struct tc_client *c) { if (c->shell) otorongo_shell_v1_take_switching(c->shell); }
void tc_shell_take_key_equivalents(struct tc_client *c) { if (c->shell) otorongo_shell_v1_take_key_equivalents(c->shell); }
int tc_shell_key_equivalents(struct tc_client *c) { return c->shell_keys; }
uint32_t tc_shell_key_sym(struct tc_client *c) { return c->shell_key_sym; }
uint32_t tc_shell_key_modifiers(struct tc_client *c) { return c->shell_key_modifiers; }
int tc_shell_switch_ends(struct tc_client *c) { return c->shell_switch_ends; }
int tc_shell_switch_cancelled(struct tc_client *c) { return c->shell_switch_cancelled; }
int tc_shell_force_quit_requests(struct tc_client *c) { return c->shell_force_quit_requests; }
uint32_t tc_shell_force_quit_app(struct tc_client *c) { return c->shell_force_quit_app; }
bool tc_shell_last_hidden(struct tc_client *c) { return c->shell_last_hidden; }

/* MARK: - Layer shell */

static void layer_configure(void *data, struct zwlr_layer_surface_v1 *l, uint32_t serial, uint32_t w, uint32_t h) {
    struct tc_window *win = data;
    zwlr_layer_surface_v1_ack_configure(l, serial);
    win->configures++;
    if (w > 0) win->width = (int32_t)w;
    if (h > 0) win->height = (int32_t)h;
    present(win);
}
static void layer_closed(void *data, struct zwlr_layer_surface_v1 *l) { (void)l; ((struct tc_window *)data)->closes++; }
static const struct zwlr_layer_surface_v1_listener layer_listener = { .configure = layer_configure, .closed = layer_closed };

struct tc_window *tc_layer_create(struct tc_client *c, uint32_t layer, uint32_t anchor, int32_t width, int32_t height,
                                  int32_t exclusive_zone, uint32_t keyboard, uint32_t argb) {
    if (!c->layer_shell || !c->compositor || !c->shm) return NULL;
    struct tc_window *w = calloc(1, sizeof(*w));
    if (!w) return NULL;
    w->c = c; w->width = width > 0 ? width : 1; w->height = height > 0 ? height : 1; w->argb = argb;
    w->surface = wl_compositor_create_surface(c->compositor);
    w->layer = zwlr_layer_shell_v1_get_layer_surface(c->layer_shell, w->surface, NULL, layer, "otorongo-test");
    zwlr_layer_surface_v1_add_listener(w->layer, &layer_listener, w);
    zwlr_layer_surface_v1_set_size(w->layer, (uint32_t)(width > 0 ? width : 0), (uint32_t)(height > 0 ? height : 0));
    zwlr_layer_surface_v1_set_anchor(w->layer, anchor);
    zwlr_layer_surface_v1_set_exclusive_zone(w->layer, exclusive_zone);
    zwlr_layer_surface_v1_set_keyboard_interactivity(w->layer, keyboard);
    wl_surface_commit(w->surface);
    return w;
}

struct tc_window *tc_layer_popup_create(struct tc_window *parent, int32_t x, int32_t y, int32_t width,
                                        int32_t height, uint32_t argb) {
    struct tc_client *c = parent->c;
    if (!parent->layer || !c->seat) return NULL;
    struct tc_window *w = window_new(c, width, height, argb);
    if (!w) return NULL;
    struct xdg_positioner *pos = xdg_wm_base_create_positioner(c->wm_base);
    xdg_positioner_set_size(pos, width, height);
    xdg_positioner_set_anchor_rect(pos, x, y, 1, 1);
    xdg_positioner_set_anchor(pos, XDG_POSITIONER_ANCHOR_TOP_LEFT);
    xdg_positioner_set_gravity(pos, XDG_POSITIONER_GRAVITY_BOTTOM_RIGHT);
    xdg_positioner_set_constraint_adjustment(pos, XDG_POSITIONER_CONSTRAINT_ADJUSTMENT_SLIDE_X);
    w->popup = xdg_surface_get_popup(w->xdg, NULL, pos);
    xdg_positioner_destroy(pos);
    xdg_popup_add_listener(w->popup, &popup_listener, w);
    zwlr_layer_surface_v1_get_popup(parent->layer, w->popup);
    xdg_popup_grab(w->popup, c->seat, c->press_serial);
    wl_surface_commit(w->surface);
    return w;
}

/* MARK: - Session lock */

static void lock_locked(void *data, struct ext_session_lock_v1 *l) { (void)l; ((struct tc_client *)data)->locked++; }
static void lock_finished(void *data, struct ext_session_lock_v1 *l) { (void)l; ((struct tc_client *)data)->finished++; }
static const struct ext_session_lock_v1_listener lock_listener = { .locked = lock_locked, .finished = lock_finished };

bool tc_lock(struct tc_client *c) {
    if (!c->lock_manager || c->lock) return false;
    c->lock = ext_session_lock_manager_v1_lock(c->lock_manager);
    ext_session_lock_v1_add_listener(c->lock, &lock_listener, c);
    return true;
}

static void lock_surface_configure(void *data, struct ext_session_lock_surface_v1 *s, uint32_t serial, uint32_t w,
                                   uint32_t h) {
    struct tc_window *win = data;
    ext_session_lock_surface_v1_ack_configure(s, serial);
    win->configures++;
    win->width = (int32_t)w; win->height = (int32_t)h;
    present(win);
}
static const struct ext_session_lock_surface_v1_listener lock_surface_listener = { .configure = lock_surface_configure };

struct tc_window *tc_lock_surface(struct tc_client *c, uint32_t argb) {
    if (!c->lock || !c->output) return NULL;
    struct tc_window *w = calloc(1, sizeof(*w));
    if (!w) return NULL;
    w->c = c; w->width = 1; w->height = 1; w->argb = argb;
    w->surface = wl_compositor_create_surface(c->compositor);
    w->lock_surface = ext_session_lock_v1_get_lock_surface(c->lock, w->surface, c->output);
    ext_session_lock_surface_v1_add_listener(w->lock_surface, &lock_surface_listener, w);
    return w;
}

void tc_unlock(struct tc_client *c) {
    if (!c->lock) return;
    ext_session_lock_v1_unlock_and_destroy(c->lock);
    c->lock = NULL;
}

int tc_locked(struct tc_client *c) { return c->locked; }
int tc_lock_finished(struct tc_client *c) { return c->finished; }

/* MARK: - Idle inhibit */

bool tc_idle_inhibit(struct tc_window *w) {
    if (!w->c->idle) return false;
    zwp_idle_inhibit_manager_v1_create_inhibitor(w->c->idle, w->surface);
    wl_surface_commit(w->surface);
    return true;
}

/* MARK: - Pointer constraints and relative pointer */

static void lp_locked(void *data, struct zwp_locked_pointer_v1 *p) { (void)p; ((struct tc_client *)data)->pointer_locks++; }
static void lp_unlocked(void *data, struct zwp_locked_pointer_v1 *p) { (void)p; ((struct tc_client *)data)->pointer_unlocks++; }
static const struct zwp_locked_pointer_v1_listener lp_listener = { .locked = lp_locked, .unlocked = lp_unlocked };

static void rel_motion(void *data, struct zwp_relative_pointer_v1 *r, uint32_t hi, uint32_t lo, wl_fixed_t dx,
                       wl_fixed_t dy, wl_fixed_t udx, wl_fixed_t udy) {
    (void)r; (void)hi; (void)lo; (void)dx; (void)dy; (void)udx; (void)udy;
    ((struct tc_client *)data)->relative_motions++;
}
static const struct zwp_relative_pointer_v1_listener rel_listener = { .relative_motion = rel_motion };

bool tc_lock_pointer(struct tc_window *w) {
    struct tc_client *c = w->c;
    if (!c->constraints || !c->pointer) return false;
    c->locked_pointer = zwp_pointer_constraints_v1_lock_pointer(c->constraints, w->surface, c->pointer, NULL,
                                                                ZWP_POINTER_CONSTRAINTS_V1_LIFETIME_PERSISTENT);
    zwp_locked_pointer_v1_add_listener(c->locked_pointer, &lp_listener, c);
    if (c->relative_manager && !c->relative) {
        c->relative = zwp_relative_pointer_manager_v1_get_relative_pointer(c->relative_manager, c->pointer);
        zwp_relative_pointer_v1_add_listener(c->relative, &rel_listener, c);
    }
    wl_surface_commit(w->surface);
    return true;
}

int tc_pointer_locks(struct tc_client *c) { return c->pointer_locks; }
int tc_relative_motions(struct tc_client *c) { return c->relative_motions; }

/* MARK: - xdg-activation */

static void token_done(void *data, struct xdg_activation_token_v1 *t, const char *token) {
    struct tc_client *c = data;
    free(c->token);
    c->token = strdup(token);
    xdg_activation_token_v1_destroy(t);
}
static const struct xdg_activation_token_v1_listener token_listener = { .done = token_done };

bool tc_request_token(struct tc_window *w, const char *app_id) {
    struct tc_client *c = w->c;
    if (!c->activation) return false;
    struct xdg_activation_token_v1 *t = xdg_activation_v1_get_activation_token(c->activation);
    xdg_activation_token_v1_add_listener(t, &token_listener, c);
    xdg_activation_token_v1_set_surface(t, w->surface);
    if (app_id) xdg_activation_token_v1_set_app_id(t, app_id);
    xdg_activation_token_v1_commit(t);
    return true;
}

const char *tc_token(struct tc_client *c) { return c->token; }

bool tc_activate(struct tc_window *w, const char *token) {
    if (!w->c->activation || !token) return false;
    xdg_activation_v1_activate(w->c->activation, token, w->surface);
    return true;
}

/* MARK: - Text input */

static void ti_enter(void *data, struct zwp_text_input_v3 *t, struct wl_surface *s) {
    (void)s;
    struct tc_client *c = data;
    c->text_enters++;
    zwp_text_input_v3_enable(t);
    zwp_text_input_v3_commit(t);
}
static void ti_leave(void *data, struct zwp_text_input_v3 *t, struct wl_surface *s) { (void)data; (void)t; (void)s; }
static void ti_preedit(void *data, struct zwp_text_input_v3 *t, const char *x, int32_t b, int32_t e) {
    (void)data; (void)t; (void)x; (void)b; (void)e;
}
static void ti_commit(void *data, struct zwp_text_input_v3 *t, const char *x) { (void)data; (void)t; (void)x; }
static void ti_delete(void *data, struct zwp_text_input_v3 *t, uint32_t b, uint32_t a) { (void)data; (void)t; (void)b; (void)a; }
static void ti_done(void *data, struct zwp_text_input_v3 *t, uint32_t serial) { (void)data; (void)t; (void)serial; }
static const struct zwp_text_input_v3_listener ti_listener = {
    .enter = ti_enter, .leave = ti_leave, .preedit_string = ti_preedit, .commit_string = ti_commit,
    .delete_surrounding_text = ti_delete, .done = ti_done,
};

/* A text input that enables itself whenever it is entered. */
bool tc_text_input(struct tc_client *c) {
    if (!c->text_input_manager || !c->seat || c->text_input) return false;
    c->text_input = zwp_text_input_manager_v3_get_text_input(c->text_input_manager, c->seat);
    zwp_text_input_v3_add_listener(c->text_input, &ti_listener, c);
    return true;
}

int tc_text_enters(struct tc_client *c) { return c->text_enters; }

/* MARK: - Output management */

static void head_name(void *d, struct zwlr_output_head_v1 *h, const char *n) { (void)d; (void)h; (void)n; }
static void head_desc(void *d, struct zwlr_output_head_v1 *h, const char *n) { (void)d; (void)h; (void)n; }
static void head_phys(void *d, struct zwlr_output_head_v1 *h, int32_t w, int32_t ht) { (void)d; (void)h; (void)w; (void)ht; }
static void head_mode(void *d, struct zwlr_output_head_v1 *h, struct zwlr_output_mode_v1 *m) { (void)d; (void)h; (void)m; }
static void head_enabled(void *d, struct zwlr_output_head_v1 *h, int32_t e) { (void)d; (void)h; (void)e; }
static void head_cur(void *d, struct zwlr_output_head_v1 *h, struct zwlr_output_mode_v1 *m) { (void)d; (void)h; (void)m; }
static void head_pos(void *d, struct zwlr_output_head_v1 *h, int32_t x, int32_t y) { (void)d; (void)h; (void)x; (void)y; }
static void head_transform(void *d, struct zwlr_output_head_v1 *h, int32_t t) { (void)d; (void)h; (void)t; }
static void head_scale(void *d, struct zwlr_output_head_v1 *h, wl_fixed_t s) { (void)d; (void)h; (void)s; }
static void head_finished(void *d, struct zwlr_output_head_v1 *h) { (void)d; (void)h; }
static void head_make(void *d, struct zwlr_output_head_v1 *h, const char *s) { (void)d; (void)h; (void)s; }
static void head_model(void *d, struct zwlr_output_head_v1 *h, const char *s) { (void)d; (void)h; (void)s; }
static void head_serial(void *d, struct zwlr_output_head_v1 *h, const char *s) { (void)d; (void)h; (void)s; }
static void head_sync(void *d, struct zwlr_output_head_v1 *h, uint32_t s) { (void)d; (void)h; (void)s; }
static const struct zwlr_output_head_v1_listener head_listener = {
    .name = head_name, .description = head_desc, .physical_size = head_phys, .mode = head_mode,
    .enabled = head_enabled, .current_mode = head_cur, .position = head_pos, .transform = head_transform,
    .scale = head_scale, .finished = head_finished, .make = head_make, .model = head_model,
    .serial_number = head_serial, .adaptive_sync = head_sync,
};

static void mode_size(void *d, struct zwlr_output_mode_v1 *m, int32_t w, int32_t h) { (void)d; (void)m; (void)w; (void)h; }
static void mode_refresh(void *d, struct zwlr_output_mode_v1 *m, int32_t r) { (void)d; (void)m; (void)r; }
static void mode_preferred(void *d, struct zwlr_output_mode_v1 *m) { (void)d; (void)m; }
static void mode_finished(void *d, struct zwlr_output_mode_v1 *m) { (void)d; (void)m; }
static const struct zwlr_output_mode_v1_listener mode_listener = {
    .size = mode_size, .refresh = mode_refresh, .preferred = mode_preferred, .finished = mode_finished,
};

static void om_head(void *data, struct zwlr_output_manager_v1 *m, struct zwlr_output_head_v1 *h) {
    (void)m;
    struct tc_client *c = data;
    zwlr_output_head_v1_add_listener(h, &head_listener, c);
    if (c->nheads < 8) c->heads[c->nheads++] = h;
}
static void om_done(void *data, struct zwlr_output_manager_v1 *m, uint32_t serial) { (void)m; ((struct tc_client *)data)->output_serial = serial; }
static void om_finished(void *data, struct zwlr_output_manager_v1 *m) { (void)data; (void)m; }
static const struct zwlr_output_manager_v1_listener om_listener = { .head = om_head, .done = om_done, .finished = om_finished };

bool tc_output_manager_bind(struct tc_client *c) {
    uint32_t name = tc_global_name(c, zwlr_output_manager_v1_interface.name);
    if (!name || c->output_manager) return false;
    c->output_manager = wl_registry_bind(c->registry, name, &zwlr_output_manager_v1_interface, 2);
    zwlr_output_manager_v1_add_listener(c->output_manager, &om_listener, c);
    (void)mode_listener;
    return true;
}

static void oc_succeeded(void *data, struct zwlr_output_configuration_v1 *o) { ((struct tc_client *)data)->output_succeeded++; zwlr_output_configuration_v1_destroy(o); }
static void oc_failed(void *data, struct zwlr_output_configuration_v1 *o) { ((struct tc_client *)data)->output_failed++; zwlr_output_configuration_v1_destroy(o); }
static void oc_cancelled(void *data, struct zwlr_output_configuration_v1 *o) { ((struct tc_client *)data)->output_cancelled++; zwlr_output_configuration_v1_destroy(o); }
static const struct zwlr_output_configuration_v1_listener oc_listener = {
    .succeeded = oc_succeeded, .failed = oc_failed, .cancelled = oc_cancelled,
};

/* Every head enabled at (x, 0), with `scale`; test or apply. */
bool tc_output_configure(struct tc_client *c, bool apply, int32_t x, double scale) {
    if (!c->output_manager || c->nheads == 0 || c->output_serial == 0) return false;
    struct zwlr_output_configuration_v1 *cfg = zwlr_output_manager_v1_create_configuration(c->output_manager, c->output_serial);
    zwlr_output_configuration_v1_add_listener(cfg, &oc_listener, c);
    for (int i = 0; i < c->nheads; i++) {
        struct zwlr_output_configuration_head_v1 *h = zwlr_output_configuration_v1_enable_head(cfg, c->heads[i]);
        zwlr_output_configuration_head_v1_set_position(h, x, 0);
        zwlr_output_configuration_head_v1_set_scale(h, wl_fixed_from_double(scale));
    }
    if (apply) zwlr_output_configuration_v1_apply(cfg); else zwlr_output_configuration_v1_test(cfg);
    return true;
}

int tc_output_heads(struct tc_client *c) { return c->nheads; }
int tc_output_succeeded(struct tc_client *c) { return c->output_succeeded; }
int tc_output_failed(struct tc_client *c) { return c->output_failed; }

/* MARK: - ext-foreign-toplevel-list */

static void fh_closed(void *d, struct ext_foreign_toplevel_handle_v1 *h) { (void)d; ext_foreign_toplevel_handle_v1_destroy(h); }
static void fh_done(void *d, struct ext_foreign_toplevel_handle_v1 *h) { (void)d; (void)h; }
static void fh_title(void *d, struct ext_foreign_toplevel_handle_v1 *h, const char *t) { (void)d; (void)h; (void)t; }
static void fh_app_id(void *d, struct ext_foreign_toplevel_handle_v1 *h, const char *a) { (void)d; (void)h; (void)a; }
static void fh_identifier(void *d, struct ext_foreign_toplevel_handle_v1 *h, const char *i) { (void)d; (void)h; (void)i; }
static const struct ext_foreign_toplevel_handle_v1_listener fh_listener = {
    .closed = fh_closed, .done = fh_done, .title = fh_title, .app_id = fh_app_id, .identifier = fh_identifier,
};
static void fl_toplevel(void *data, struct ext_foreign_toplevel_list_v1 *l, struct ext_foreign_toplevel_handle_v1 *h) {
    (void)l;
    ((struct tc_client *)data)->foreign_toplevels++;
    ext_foreign_toplevel_handle_v1_add_listener(h, &fh_listener, data);
}
static void fl_finished(void *data, struct ext_foreign_toplevel_list_v1 *l) { (void)data; (void)l; }
static const struct ext_foreign_toplevel_list_v1_listener fl_listener = { .toplevel = fl_toplevel, .finished = fl_finished };

bool tc_toplevel_list_bind(struct tc_client *c) {
    uint32_t name = tc_global_name(c, ext_foreign_toplevel_list_v1_interface.name);
    if (!name || c->toplevel_list) return false;
    c->toplevel_list = wl_registry_bind(c->registry, name, &ext_foreign_toplevel_list_v1_interface, 1);
    ext_foreign_toplevel_list_v1_add_listener(c->toplevel_list, &fl_listener, c);
    return true;
}

int tc_foreign_toplevels(struct tc_client *c) { return c->foreign_toplevels; }

/* MARK: - wlr-foreign-toplevel-management (what the Dock tells it: set_rectangle) */

static void wh_title(void *d, struct zwlr_foreign_toplevel_handle_v1 *h, const char *t) { (void)d; (void)h; (void)t; }
static void wh_app_id(void *d, struct zwlr_foreign_toplevel_handle_v1 *h, const char *t) { (void)d; (void)h; (void)t; }
static void wh_output(void *d, struct zwlr_foreign_toplevel_handle_v1 *h, struct wl_output *o) { (void)d; (void)h; (void)o; }
static void wh_state(void *d, struct zwlr_foreign_toplevel_handle_v1 *h, struct wl_array *a) { (void)d; (void)h; (void)a; }
static void wh_done(void *d, struct zwlr_foreign_toplevel_handle_v1 *h) { (void)d; (void)h; }
static void wh_closed(void *d, struct zwlr_foreign_toplevel_handle_v1 *h) { (void)d; (void)h; }
static void wh_parent(void *d, struct zwlr_foreign_toplevel_handle_v1 *h, struct zwlr_foreign_toplevel_handle_v1 *p) { (void)d; (void)h; (void)p; }
static const struct zwlr_foreign_toplevel_handle_v1_listener wh_listener = {
    .title = wh_title, .app_id = wh_app_id, .output_enter = wh_output, .output_leave = wh_output,
    .state = wh_state, .done = wh_done, .closed = wh_closed, .parent = wh_parent,
};
static void wlrm_toplevel(void *data, struct zwlr_foreign_toplevel_manager_v1 *m, struct zwlr_foreign_toplevel_handle_v1 *h) {
    (void)m;
    struct tc_client *c = data;
    if (c->nwlr_handles < 8) c->wlr_handles[c->nwlr_handles++] = h;
    zwlr_foreign_toplevel_handle_v1_add_listener(h, &wh_listener, c);
}
static void wlrm_finished(void *data, struct zwlr_foreign_toplevel_manager_v1 *m) { (void)data; (void)m; }
static const struct zwlr_foreign_toplevel_manager_v1_listener wlrm_listener = { .toplevel = wlrm_toplevel, .finished = wlrm_finished };

bool tc_wlr_toplevels_bind(struct tc_client *c) {
    uint32_t name = tc_global_name(c, zwlr_foreign_toplevel_manager_v1_interface.name);
    if (!name || c->wlr_toplevels) return false;
    c->wlr_toplevels = wl_registry_bind(c->registry, name, &zwlr_foreign_toplevel_manager_v1_interface, 3);
    zwlr_foreign_toplevel_manager_v1_add_listener(c->wlr_toplevels, &wlrm_listener, c);
    return true;
}

int tc_wlr_toplevels(struct tc_client *c) { return c->nwlr_handles; }

/* Say that handle `index`'s tile is x, y, w, h of `layer`'s surface. */
bool tc_wlr_set_rectangle(struct tc_client *c, int index, struct tc_window *layer, int32_t x, int32_t y,
                          int32_t w, int32_t h) {
    if (index < 0 || index >= c->nwlr_handles || !layer) return false;
    zwlr_foreign_toplevel_handle_v1_set_rectangle(c->wlr_handles[index], layer->surface, x, y, w, h);
    wl_display_flush(c->display);
    return true;
}

/* MARK: - gtk_shell1 */

static void gtk_capabilities(void *data, struct gtk_shell1 *shell, uint32_t capabilities) {
    (void)shell;
    struct tc_client *c = data;
    c->gtk_capability_events++;
    c->gtk_capabilities = capabilities;
}
static const struct gtk_shell1_listener gtk_listener = { .capabilities = gtk_capabilities };

bool tc_gtk_bind(struct tc_client *c, uint32_t version) {
    if (c->gtk) return true;
    uint32_t name = tc_global_name(c, "gtk_shell1");
    if (!name) return false;
    c->gtk = wl_registry_bind(c->registry, name, &gtk_shell1_interface, version);
    gtk_shell1_add_listener(c->gtk, &gtk_listener, c);
    return true;
}
int tc_gtk_capability_events(struct tc_client *c) { return c->gtk_capability_events; }
uint32_t tc_gtk_capabilities(struct tc_client *c) { return c->gtk_capabilities; }

static void gs_configure(void *d, struct gtk_surface1 *s, struct wl_array *a) { (void)d; (void)s; (void)a; }
static void gs_configure_edges(void *d, struct gtk_surface1 *s, struct wl_array *a) { (void)d; (void)s; (void)a; }
static const struct gtk_surface1_listener gs_listener = { .configure = gs_configure, .configure_edges = gs_configure_edges };

struct tc_gtk_surface *tc_gtk_surface(struct tc_window *w) {
    struct tc_client *c = w->c;
    if (!c->gtk) return NULL;
    struct gtk_surface1 *s = gtk_shell1_get_gtk_surface(c->gtk, w->surface);
    gtk_surface1_add_listener(s, &gs_listener, c);
    return (struct tc_gtk_surface *)s;
}

void tc_gtk_set_dbus_properties(struct tc_gtk_surface *s, const char *application_id, const char *app_menu_path,
                                const char *menubar_path, const char *window_object_path,
                                const char *application_object_path, const char *unique_bus_name) {
    gtk_surface1_set_dbus_properties((struct gtk_surface1 *)s, application_id, app_menu_path, menubar_path,
                                     window_object_path, application_object_path, unique_bus_name);
}

void tc_gtk_release(struct tc_gtk_surface *s) { gtk_surface1_release((struct gtk_surface1 *)s); }

void tc_gtk_ignored_requests(struct tc_gtk_surface *s) {
    struct gtk_surface1 *g = (struct gtk_surface1 *)s;
    struct tc_client *c = gtk_surface1_get_user_data(g);
    gtk_surface1_set_modal(g);
    gtk_surface1_unset_modal(g);
    gtk_surface1_present(g, 0);
    gtk_surface1_request_focus(g, NULL);
    if (c->seat) gtk_surface1_titlebar_gesture(g, 0, c->seat, 1);
    gtk_shell1_set_startup_id(c->gtk, NULL);
    gtk_shell1_system_bell(c->gtk, g);
    gtk_shell1_system_bell(c->gtk, NULL);
    gtk_shell1_notify_launch(c->gtk, "x");
}

/* MARK: - org_kde_kwin_appmenu_manager */

bool tc_kde_bind(struct tc_client *c) {
    if (c->kde) return true;
    uint32_t name = tc_global_name(c, "org_kde_kwin_appmenu_manager");
    if (!name) return false;
    c->kde = wl_registry_bind(c->registry, name, &org_kde_kwin_appmenu_manager_interface, 1);
    return true;
}

struct tc_kde_appmenu *tc_kde_appmenu(struct tc_window *w) {
    struct tc_client *c = w->c;
    if (!c->kde) return NULL;
    return (struct tc_kde_appmenu *)org_kde_kwin_appmenu_manager_create(c->kde, w->surface);
}

void tc_kde_set_address(struct tc_kde_appmenu *a, const char *service_name, const char *object_path) {
    org_kde_kwin_appmenu_set_address((struct org_kde_kwin_appmenu *)a, service_name, object_path);
}

void tc_kde_release(struct tc_kde_appmenu *a) { org_kde_kwin_appmenu_release((struct org_kde_kwin_appmenu *)a); }

/* MARK: - otorongo_window_v1 */

bool tc_window_attach(struct tc_window *sheet, struct tc_window *parent, uint32_t edge, int32_t offset) {
    struct tc_client *c = sheet->c;
    if (!c->window_manager) {
        uint32_t name = tc_global_name(c, "otorongo_window_v1");
        if (!name) return false;
        c->window_manager = wl_registry_bind(c->registry, name, &otorongo_window_v1_interface, 1);
    }
    sheet->attachment = otorongo_window_v1_attach(c->window_manager, sheet->surface, parent->surface, edge, offset);
    return sheet->attachment != NULL;
}

void tc_window_set_attachment_offset(struct tc_window *sheet, int32_t offset) {
    if (sheet->attachment) otorongo_attachment_v1_set_offset(sheet->attachment, offset);
}

void tc_window_detach(struct tc_window *sheet) {
    if (!sheet->attachment) return;
    otorongo_attachment_v1_destroy(sheet->attachment);
    sheet->attachment = NULL;
}
