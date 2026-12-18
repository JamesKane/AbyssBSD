/* SPDX-License-Identifier: BSD-2-Clause
 *
 * XWayland, behind a small C interface (P6.0d: opt-in). wlroots' XWayland
 * headers pull in xcb; Swift never sees them. Every type here is opaque, and
 * the whole interface exists on a wlroots built without XWayland too, where
 * `tw_xwayland_available` is false and the rest does nothing.
 */
#ifndef OTO_XWAYLAND_H
#define OTO_XWAYLAND_H

#include <stdbool.h>
#include <stdint.h>
#include <sys/types.h>

struct wl_display;
struct wl_client;
struct wlr_compositor;
struct wlr_seat;
struct wlr_surface;
struct wlr_xwayland;
struct wlr_xwayland_surface;
struct tw_listener;
typedef void (*tw_xnotify_fn)(void *ctx, void *data);

/* Whether this build of wlroots has XWayland, and whether an Xwayland
 * executable is on PATH (so a caller can say why it did not start). */
bool tw_xwayland_available(void);
bool tw_xwayland_executable_found(void);

/* The server, started on the first X client when `lazy`. NULL when it
 * cannot be made. The seat is given at once: X windows share it. */
struct wlr_xwayland *tw_xwayland_create(struct wl_display *display, struct wlr_compositor *compositor,
                                        struct wlr_seat *seat, bool lazy);
void tw_xwayland_destroy(struct wlr_xwayland *x);
/* ":1" and the like: what `DISPLAY` should be. NULL until known. */
const char *tw_xwayland_display_name(const struct wlr_xwayland *x);
/* The Wayland connection Xwayland itself is, or NULL before it runs. */
struct wl_client *tw_xwayland_client(const struct wlr_xwayland *x);
/* Its process id, or 0 before it runs. */
pid_t tw_xwayland_pid(const struct wlr_xwayland *x);

enum tw_xwayland_event {
    TW_XW_NEW_SURFACE = 0,  /* data: struct wlr_xwayland_surface * */
    TW_XW_READY,
    TW_XW_DESTROY,
};
struct tw_listener *tw_xwayland_listen(struct wlr_xwayland *x, int event, tw_xnotify_fn fn, void *ctx);

enum tw_xsurface_event {
    TW_XS_DESTROY = 0,
    TW_XS_ASSOCIATE,
    TW_XS_DISSOCIATE,
    TW_XS_REQUEST_CONFIGURE,   /* data: tw_xsurface_configure_event */
    TW_XS_REQUEST_MOVE,
    TW_XS_REQUEST_RESIZE,      /* data: resize event; tw_xsurface_resize_edges */
    TW_XS_REQUEST_MINIMIZE,
    TW_XS_REQUEST_MAXIMIZE,
    TW_XS_REQUEST_FULLSCREEN,
    TW_XS_REQUEST_ACTIVATE,
    TW_XS_REQUEST_CLOSE,
    TW_XS_SET_TITLE,
    TW_XS_SET_CLASS,
    TW_XS_SET_OVERRIDE_REDIRECT,
    TW_XS_SET_GEOMETRY,
    TW_XS_SET_WINDOW_TYPE,
};
struct tw_listener *tw_xsurface_listen(struct wlr_xwayland_surface *s, int event, tw_xnotify_fn fn, void *ctx);

/* What the event of TW_XS_REQUEST_CONFIGURE and _RESIZE carry. */
void tw_xsurface_configure_event(const void *data, int *x, int *y, int *width, int *height, unsigned *mask);
uint32_t tw_xsurface_resize_edges(const void *data);

struct wlr_surface *tw_xsurface_surface(const struct wlr_xwayland_surface *s);
uint32_t tw_xsurface_window_id(const struct wlr_xwayland_surface *s);
int tw_xsurface_x(const struct wlr_xwayland_surface *s);
int tw_xsurface_y(const struct wlr_xwayland_surface *s);
int tw_xsurface_width(const struct wlr_xwayland_surface *s);
int tw_xsurface_height(const struct wlr_xwayland_surface *s);
bool tw_xsurface_override_redirect(const struct wlr_xwayland_surface *s);
/* A client's own words: NULL, or a NUL-terminated string. */
const char *tw_xsurface_title(const struct wlr_xwayland_surface *s);
const char *tw_xsurface_class(const struct wlr_xwayland_surface *s);
const char *tw_xsurface_instance(const struct wlr_xwayland_surface *s);
/* _NET_WM_PID: the client's claim, 0 if none. Never a fact. */
pid_t tw_xsurface_pid(const struct wlr_xwayland_surface *s);
struct wlr_xwayland_surface *tw_xsurface_parent(const struct wlr_xwayland_surface *s);
bool tw_xsurface_fullscreen(const struct wlr_xwayland_surface *s);
bool tw_xsurface_maximized(const struct wlr_xwayland_surface *s);
bool tw_xsurface_minimized(const struct wlr_xwayland_surface *s);
bool tw_xsurface_modal(const struct wlr_xwayland_surface *s);
/* The first _NET_WM_WINDOW_TYPE it names, as a tw_xwindow_type; the type
 * lists themselves are classified in Swift. */
enum tw_xwindow_type {
    TW_XWT_NORMAL = 0, TW_XWT_DIALOG, TW_XWT_UTILITY, TW_XWT_SPLASH, TW_XWT_MENU, TW_XWT_TOOLTIP,
    TW_XWT_NOTIFICATION, TW_XWT_DND, TW_XWT_DOCK, TW_XWT_DESKTOP,
};
int tw_xsurface_window_type(const struct wlr_xwayland_surface *s);
/* The X window that `surface` is, or NULL. */
struct wlr_xwayland_surface *tw_xsurface_from_surface(struct wlr_surface *surface);

void tw_xsurface_configure(struct wlr_xwayland_surface *s, int x, int y, int width, int height);
void tw_xsurface_activate(struct wlr_xwayland_surface *s, bool on);
void tw_xsurface_raise(struct wlr_xwayland_surface *s);
void tw_xsurface_close(struct wlr_xwayland_surface *s);
void tw_xsurface_set_minimized(struct wlr_xwayland_surface *s, bool on);
void tw_xsurface_set_maximized(struct wlr_xwayland_surface *s, bool on);
void tw_xsurface_set_fullscreen(struct wlr_xwayland_surface *s, bool on);

#endif
