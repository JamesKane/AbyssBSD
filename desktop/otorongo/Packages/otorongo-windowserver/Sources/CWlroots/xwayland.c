/* SPDX-License-Identifier: BSD-2-Clause
 *
 * XWayland behind a small C interface: see include/oto_xwayland.h. Written
 * from wlroots' public headers. */
#include "cwlroots.h"
#include <wlr/config.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

#if WLR_HAS_XWAYLAND
#include <wlr/xwayland.h>
#include <xcb/xcb.h>
#endif

bool tw_xwayland_executable_found(void) {
    const char *path = getenv("PATH");
    if (!path) return false;
    char *copy = strdup(path);
    if (!copy) return false;
    bool found = false;
    char *save = NULL;
    for (char *dir = strtok_r(copy, ":", &save); dir && !found; dir = strtok_r(NULL, ":", &save)) {
        char file[4096];
        if (snprintf(file, sizeof file, "%s/Xwayland", dir) < (int)sizeof file && access(file, X_OK) == 0) found = true;
    }
    free(copy);
    return found;
}

#if WLR_HAS_XWAYLAND

bool tw_xwayland_available(void) { return true; }

/* The server this process runs, for the one question wlroots does not answer on every system (see tw_xsurface_pid). */
static struct wlr_xwayland *the_xwayland;

struct wlr_xwayland *tw_xwayland_create(struct wl_display *display, struct wlr_compositor *compositor,
                                        struct wlr_seat *seat, bool lazy) {
    struct wlr_xwayland *x = wlr_xwayland_create(display, compositor, lazy);
    if (x) the_xwayland = x;
    if (x && seat) wlr_xwayland_set_seat(x, seat);
    return x;
}

void tw_xwayland_destroy(struct wlr_xwayland *x) {
    if (x == the_xwayland) the_xwayland = NULL;
    if (x) wlr_xwayland_destroy(x);
}

const char *tw_xwayland_display_name(const struct wlr_xwayland *x) { return x ? x->display_name : NULL; }

struct wl_client *tw_xwayland_client(const struct wlr_xwayland *x) {
    return x && x->server ? x->server->client : NULL;
}

pid_t tw_xwayland_pid(const struct wlr_xwayland *x) { return x && x->server ? x->server->pid : 0; }

struct tw_listener *tw_xwayland_listen(struct wlr_xwayland *x, int event, tw_xnotify_fn fn, void *ctx) {
    switch (event) {
    case TW_XW_NEW_SURFACE: return tw_listen(&x->events.new_surface, fn, ctx);
    case TW_XW_READY: return tw_listen(&x->events.ready, fn, ctx);
    case TW_XW_DESTROY: return tw_listen(&x->events.destroy, fn, ctx);
    }
    return NULL;
}

struct tw_listener *tw_xsurface_listen(struct wlr_xwayland_surface *s, int event, tw_xnotify_fn fn, void *ctx) {
    struct wl_signal *sig = NULL;
    switch (event) {
    case TW_XS_DESTROY: sig = &s->events.destroy; break;
    case TW_XS_ASSOCIATE: sig = &s->events.associate; break;
    case TW_XS_DISSOCIATE: sig = &s->events.dissociate; break;
    case TW_XS_REQUEST_CONFIGURE: sig = &s->events.request_configure; break;
    case TW_XS_REQUEST_MOVE: sig = &s->events.request_move; break;
    case TW_XS_REQUEST_RESIZE: sig = &s->events.request_resize; break;
    case TW_XS_REQUEST_MINIMIZE: sig = &s->events.request_minimize; break;
    case TW_XS_REQUEST_MAXIMIZE: sig = &s->events.request_maximize; break;
    case TW_XS_REQUEST_FULLSCREEN: sig = &s->events.request_fullscreen; break;
    case TW_XS_REQUEST_ACTIVATE: sig = &s->events.request_activate; break;
    case TW_XS_REQUEST_CLOSE: sig = &s->events.request_close; break;
    case TW_XS_SET_TITLE: sig = &s->events.set_title; break;
    case TW_XS_SET_CLASS: sig = &s->events.set_class; break;
    case TW_XS_SET_OVERRIDE_REDIRECT: sig = &s->events.set_override_redirect; break;
    case TW_XS_SET_GEOMETRY: sig = &s->events.set_geometry; break;
    case TW_XS_SET_WINDOW_TYPE: sig = &s->events.set_window_type; break;
    }
    return sig ? tw_listen(sig, fn, ctx) : NULL;
}

void tw_xsurface_configure_event(const void *data, int *x, int *y, int *width, int *height, unsigned *mask) {
    const struct wlr_xwayland_surface_configure_event *e = data;
    *x = e->x; *y = e->y; *width = e->width; *height = e->height; *mask = e->mask;
}

uint32_t tw_xsurface_resize_edges(const void *data) {
    const struct wlr_xwayland_resize_event *e = data;
    return e->edges;
}

struct wlr_surface *tw_xsurface_surface(const struct wlr_xwayland_surface *s) { return s->surface; }
uint32_t tw_xsurface_window_id(const struct wlr_xwayland_surface *s) { return s->window_id; }
int tw_xsurface_x(const struct wlr_xwayland_surface *s) { return s->x; }
int tw_xsurface_y(const struct wlr_xwayland_surface *s) { return s->y; }
int tw_xsurface_width(const struct wlr_xwayland_surface *s) { return s->width; }
int tw_xsurface_height(const struct wlr_xwayland_surface *s) { return s->height; }
bool tw_xsurface_override_redirect(const struct wlr_xwayland_surface *s) { return s->override_redirect; }
const char *tw_xsurface_title(const struct wlr_xwayland_surface *s) { return s->title; }
const char *tw_xsurface_class(const struct wlr_xwayland_surface *s) { return s->class; }
const char *tw_xsurface_instance(const struct wlr_xwayland_surface *s) { return s->instance; }
/* wlroots takes the pid from the X server's resource extension, which asks the socket's peer credentials: the X server on
 * FreeBSD does not fill the pid in (D4: kcalc under Xwayland in the AbyssBSD guest, pid 0). The window's own _NET_WM_PID is
 * then read over a connection of ours to the same server. It is the client's claim and nothing more; whoever relies on the
 * pid compares it with the pid the kernel names for the connection that registered the menus (dbus-bridge does). */
static pid_t claimed_pid(uint32_t window) {
    static xcb_connection_t *connection;
    static bool tried;
    static xcb_atom_t atom;
    if (!the_xwayland || !the_xwayland->display_name) return 0;
    if (!tried) {
        tried = true;
        connection = xcb_connect(the_xwayland->display_name, NULL);
        if (connection && xcb_connection_has_error(connection)) { xcb_disconnect(connection); connection = NULL; }
        if (connection) {
            const char name[] = "_NET_WM_PID";
            xcb_intern_atom_reply_t *r = xcb_intern_atom_reply(connection,
                xcb_intern_atom(connection, 1, sizeof name - 1, name), NULL);
            if (r) { atom = r->atom; free(r); }
        }
    }
    if (!connection || atom == XCB_ATOM_NONE) return 0;
    xcb_get_property_reply_t *r = xcb_get_property_reply(connection,
        xcb_get_property(connection, 0, window, atom, XCB_ATOM_CARDINAL, 0, 1), NULL);
    if (!r) return 0;
    pid_t pid = 0;
    if (r->type == XCB_ATOM_CARDINAL && r->format == 32 && xcb_get_property_value_length(r) == 4) {
        uint32_t value;
        memcpy(&value, xcb_get_property_value(r), sizeof value);
        pid = (pid_t)value;
    }
    free(r);
    return pid > 0 ? pid : 0;
}

pid_t tw_xsurface_pid(const struct wlr_xwayland_surface *s) {
    return s->pid > 0 ? s->pid : claimed_pid(s->window_id);
}
struct wlr_xwayland_surface *tw_xsurface_parent(const struct wlr_xwayland_surface *s) { return s->parent; }
bool tw_xsurface_fullscreen(const struct wlr_xwayland_surface *s) { return s->fullscreen; }
bool tw_xsurface_maximized(const struct wlr_xwayland_surface *s) { return s->maximized_horz && s->maximized_vert; }
bool tw_xsurface_modal(const struct wlr_xwayland_surface *s) { return s->modal; }
bool tw_xsurface_minimized(const struct wlr_xwayland_surface *s) { return s->minimized; }

int tw_xsurface_window_type(const struct wlr_xwayland_surface *s) {
    struct wlr_xwayland_surface *m = (struct wlr_xwayland_surface *)s;
    static const struct { int wlr; int ours; } order[] = {
        { WLR_XWAYLAND_NET_WM_WINDOW_TYPE_DESKTOP, TW_XWT_DESKTOP },
        { WLR_XWAYLAND_NET_WM_WINDOW_TYPE_DOCK, TW_XWT_DOCK },
        { WLR_XWAYLAND_NET_WM_WINDOW_TYPE_SPLASH, TW_XWT_SPLASH },
        { WLR_XWAYLAND_NET_WM_WINDOW_TYPE_DIALOG, TW_XWT_DIALOG },
        { WLR_XWAYLAND_NET_WM_WINDOW_TYPE_UTILITY, TW_XWT_UTILITY },
        { WLR_XWAYLAND_NET_WM_WINDOW_TYPE_TOOLBAR, TW_XWT_UTILITY },
        { WLR_XWAYLAND_NET_WM_WINDOW_TYPE_MENU, TW_XWT_MENU },
        { WLR_XWAYLAND_NET_WM_WINDOW_TYPE_DROPDOWN_MENU, TW_XWT_MENU },
        { WLR_XWAYLAND_NET_WM_WINDOW_TYPE_POPUP_MENU, TW_XWT_MENU },
        { WLR_XWAYLAND_NET_WM_WINDOW_TYPE_COMBO, TW_XWT_MENU },
        { WLR_XWAYLAND_NET_WM_WINDOW_TYPE_TOOLTIP, TW_XWT_TOOLTIP },
        { WLR_XWAYLAND_NET_WM_WINDOW_TYPE_NOTIFICATION, TW_XWT_NOTIFICATION },
        { WLR_XWAYLAND_NET_WM_WINDOW_TYPE_DND, TW_XWT_DND },
    };
    for (size_t i = 0; i < sizeof order / sizeof order[0]; i++)
        if (wlr_xwayland_surface_has_window_type(m, order[i].wlr)) return order[i].ours;
    return TW_XWT_NORMAL;
}

struct wlr_xwayland_surface *tw_xsurface_from_surface(struct wlr_surface *surface) {
    return wlr_xwayland_surface_try_from_wlr_surface(surface);
}

void tw_xsurface_configure(struct wlr_xwayland_surface *s, int x, int y, int width, int height) {
    if (x < -32768) x = -32768;
    if (x > 32767) x = 32767;
    if (y < -32768) y = -32768;
    if (y > 32767) y = 32767;
    if (width < 1) width = 1;
    if (height < 1) height = 1;
    if (width > 65535) width = 65535;
    if (height > 65535) height = 65535;
    wlr_xwayland_surface_configure(s, (int16_t)x, (int16_t)y, (uint16_t)width, (uint16_t)height);
}
void tw_xsurface_activate(struct wlr_xwayland_surface *s, bool on) { wlr_xwayland_surface_activate(s, on); }
void tw_xsurface_raise(struct wlr_xwayland_surface *s) { wlr_xwayland_surface_restack(s, NULL, XCB_STACK_MODE_ABOVE); }
void tw_xsurface_close(struct wlr_xwayland_surface *s) { wlr_xwayland_surface_close(s); }
void tw_xsurface_set_minimized(struct wlr_xwayland_surface *s, bool on) { wlr_xwayland_surface_set_minimized(s, on); }
void tw_xsurface_set_maximized(struct wlr_xwayland_surface *s, bool on) { wlr_xwayland_surface_set_maximized(s, on, on); }
void tw_xsurface_set_fullscreen(struct wlr_xwayland_surface *s, bool on) { wlr_xwayland_surface_set_fullscreen(s, on); }

#else /* no XWayland in this wlroots */

bool tw_xwayland_available(void) { return false; }
struct wlr_xwayland *tw_xwayland_create(struct wl_display *d, struct wlr_compositor *c, struct wlr_seat *s, bool l) {
    (void)d; (void)c; (void)s; (void)l; return NULL;
}
void tw_xwayland_destroy(struct wlr_xwayland *x) { (void)x; }
const char *tw_xwayland_display_name(const struct wlr_xwayland *x) { (void)x; return NULL; }
struct wl_client *tw_xwayland_client(const struct wlr_xwayland *x) { (void)x; return NULL; }
pid_t tw_xwayland_pid(const struct wlr_xwayland *x) { (void)x; return 0; }
struct tw_listener *tw_xwayland_listen(struct wlr_xwayland *x, int e, tw_xnotify_fn fn, void *c) {
    (void)x; (void)e; (void)fn; (void)c; return NULL;
}
struct tw_listener *tw_xsurface_listen(struct wlr_xwayland_surface *s, int e, tw_xnotify_fn fn, void *c) {
    (void)s; (void)e; (void)fn; (void)c; return NULL;
}
void tw_xsurface_configure_event(const void *d, int *x, int *y, int *w, int *h, unsigned *m) {
    (void)d; *x = *y = *w = *h = 0; *m = 0;
}
uint32_t tw_xsurface_resize_edges(const void *d) { (void)d; return 0; }
struct wlr_surface *tw_xsurface_surface(const struct wlr_xwayland_surface *s) { (void)s; return NULL; }
uint32_t tw_xsurface_window_id(const struct wlr_xwayland_surface *s) { (void)s; return 0; }
int tw_xsurface_x(const struct wlr_xwayland_surface *s) { (void)s; return 0; }
int tw_xsurface_y(const struct wlr_xwayland_surface *s) { (void)s; return 0; }
int tw_xsurface_width(const struct wlr_xwayland_surface *s) { (void)s; return 0; }
int tw_xsurface_height(const struct wlr_xwayland_surface *s) { (void)s; return 0; }
bool tw_xsurface_override_redirect(const struct wlr_xwayland_surface *s) { (void)s; return false; }
const char *tw_xsurface_title(const struct wlr_xwayland_surface *s) { (void)s; return NULL; }
const char *tw_xsurface_class(const struct wlr_xwayland_surface *s) { (void)s; return NULL; }
const char *tw_xsurface_instance(const struct wlr_xwayland_surface *s) { (void)s; return NULL; }
pid_t tw_xsurface_pid(const struct wlr_xwayland_surface *s) { (void)s; return 0; }
struct wlr_xwayland_surface *tw_xsurface_parent(const struct wlr_xwayland_surface *s) { (void)s; return NULL; }
bool tw_xsurface_fullscreen(const struct wlr_xwayland_surface *s) { (void)s; return false; }
bool tw_xsurface_maximized(const struct wlr_xwayland_surface *s) { (void)s; return false; }
bool tw_xsurface_modal(const struct wlr_xwayland_surface *s) { (void)s; return false; }
bool tw_xsurface_minimized(const struct wlr_xwayland_surface *s) { (void)s; return false; }
int tw_xsurface_window_type(const struct wlr_xwayland_surface *s) { (void)s; return TW_XWT_NORMAL; }
struct wlr_xwayland_surface *tw_xsurface_from_surface(struct wlr_surface *s) { (void)s; return NULL; }
void tw_xsurface_configure(struct wlr_xwayland_surface *s, int x, int y, int w, int h) { (void)s; (void)x; (void)y; (void)w; (void)h; }
void tw_xsurface_activate(struct wlr_xwayland_surface *s, bool on) { (void)s; (void)on; }
void tw_xsurface_raise(struct wlr_xwayland_surface *s) { (void)s; }
void tw_xsurface_close(struct wlr_xwayland_surface *s) { (void)s; }
void tw_xsurface_set_minimized(struct wlr_xwayland_surface *s, bool on) { (void)s; (void)on; }
void tw_xsurface_set_maximized(struct wlr_xwayland_surface *s, bool on) { (void)s; (void)on; }
void tw_xsurface_set_fullscreen(struct wlr_xwayland_surface *s, bool on) { (void)s; (void)on; }

#endif
