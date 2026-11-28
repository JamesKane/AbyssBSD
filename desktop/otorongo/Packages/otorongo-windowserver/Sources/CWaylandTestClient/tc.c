/* SPDX-License-Identifier: BSD-2-Clause
 *
 * The WindowServer's test client: see include/tc.h.
 */
#define _GNU_SOURCE
#include "tc.h"

#include <errno.h>
#include <poll.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>
#include <unistd.h>
#include <wayland-client.h>

#include "xdg-decoration-unstable-v1-client-protocol.h"
#include "xdg-shell-client-protocol.h"

#define TC_MAX_GLOBALS 96

struct tc_client {
    struct wl_display *display;
    struct wl_registry *registry;
    struct wl_compositor *compositor;
    struct wl_shm *shm;
    struct xdg_wm_base *wm_base;
    struct wl_seat *seat;
    struct wl_keyboard *keyboard;
    struct wl_pointer *pointer;
    struct zxdg_decoration_manager_v1 *decorations;
    char *globals[TC_MAX_GLOBALS];
    int nglobals;
    bool failed;

    int keys;
    uint32_t last_key;
    struct wl_surface *keyboard_focus;
    int buttons;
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
    (void)k; (void)serial; (void)keys;
    ((struct tc_client *)data)->keyboard_focus = s;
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
    (void)p; (void)serial; (void)time; (void)button;
    if (state == WL_POINTER_BUTTON_STATE_PRESSED) ((struct tc_client *)data)->buttons++;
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
    if (c->nglobals < TC_MAX_GLOBALS) c->globals[c->nglobals++] = strdup(iface);
    if (!strcmp(iface, wl_compositor_interface.name)) {
        c->compositor = wl_registry_bind(r, name, &wl_compositor_interface, min_u(version, 4));
    } else if (!strcmp(iface, wl_shm_interface.name)) {
        c->shm = wl_registry_bind(r, name, &wl_shm_interface, 1);
    } else if (!strcmp(iface, xdg_wm_base_interface.name)) {
        c->wm_base = wl_registry_bind(r, name, &xdg_wm_base_interface, min_u(version, 6));
        xdg_wm_base_add_listener(c->wm_base, &wm_listener, c);
    } else if (!strcmp(iface, wl_seat_interface.name)) {
        c->seat = wl_registry_bind(r, name, &wl_seat_interface, min_u(version, 5));
        wl_seat_add_listener(c->seat, &seat_listener, c);
    } else if (!strcmp(iface, zxdg_decoration_manager_v1_interface.name)) {
        c->decorations = wl_registry_bind(r, name, &zxdg_decoration_manager_v1_interface, 1);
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

struct tc_window *tc_popup_create(struct tc_window *parent, int32_t x, int32_t y, int32_t width,
                                  int32_t height, uint32_t argb) {
    struct tc_client *c = parent->c;
    struct tc_window *w = window_new(c, width, height, argb);
    if (!w) return NULL;
    struct xdg_positioner *pos = xdg_wm_base_create_positioner(c->wm_base);
    xdg_positioner_set_size(pos, width, height);
    xdg_positioner_set_anchor_rect(pos, x, y, 1, 1);
    xdg_positioner_set_anchor(pos, XDG_POSITIONER_ANCHOR_TOP_LEFT);
    xdg_positioner_set_gravity(pos, XDG_POSITIONER_GRAVITY_BOTTOM_RIGHT);
    w->popup = xdg_surface_get_popup(w->xdg, parent->xdg, pos);
    xdg_positioner_destroy(pos);
    xdg_popup_add_listener(w->popup, &popup_listener, w);
    wl_surface_commit(w->surface);
    return w;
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

void tc_window_destroy(struct tc_window *w) {
    if (!w) return;
    if (w->frame) wl_callback_destroy(w->frame);
    if (w->decoration) zxdg_toplevel_decoration_v1_destroy(w->decoration);
    if (w->toplevel) xdg_toplevel_destroy(w->toplevel);
    if (w->popup) xdg_popup_destroy(w->popup);
    xdg_surface_destroy(w->xdg);
    wl_surface_destroy(w->surface);
    if (w->buffer) wl_buffer_destroy(w->buffer);
    free(w);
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
bool tc_pointer_focus_is(struct tc_client *c, struct tc_window *w) { return w && c->pointer_focus == w->surface; }
double tc_pointer_x(struct tc_client *c) { return c->px; }
double tc_pointer_y(struct tc_client *c) { return c->py; }
