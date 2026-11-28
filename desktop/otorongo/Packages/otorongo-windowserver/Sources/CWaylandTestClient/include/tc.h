/* SPDX-License-Identifier: BSD-2-Clause
 *
 * A Wayland client for the WindowServer's tests: it connects, makes windows
 * and popups with solid shm buffers, asks for a decoration mode, and counts
 * what the server tells it (configures, frame callbacks, close, keys,
 * pointer events). Everything is non-blocking: `tc_pump` flushes, reads
 * what has arrived and dispatches it, so a test can drive the client and
 * the server on one thread, in turn, with no roundtrip that would wait for
 * a server nobody is running.
 */
#ifndef OTO_TC_H
#define OTO_TC_H

#include <stdbool.h>
#include <stdint.h>

struct tc_client;
struct tc_window;

/* Connect to `socket` (a path, or a name in XDG_RUNTIME_DIR). NULL if not. */
struct tc_client *tc_connect(const char *socket);
void tc_disconnect(struct tc_client *c);
/* Flush, read and dispatch whatever has arrived. False once the connection
 * has failed (the server closed it or sent a protocol error). */
bool tc_pump(struct tc_client *c);
/* Whether the server offered a global with this interface name. */
bool tc_has_global(struct tc_client *c, const char *interface);

enum tc_decoration { TC_DECORATION_DONT_ASK = 0, TC_DECORATION_CLIENT = 1, TC_DECORATION_SERVER = 2 };

/* A toplevel of `width` × `height` (used until the server chooses a size),
 * filled with `argb` (premultiplied). */
struct tc_window *tc_window_create(struct tc_client *c, int32_t width, int32_t height, const char *title,
                                   const char *app_id, enum tc_decoration decoration, uint32_t argb);
/* A popup of `width` × `height` at (x, y) in its parent's window geometry. */
struct tc_window *tc_popup_create(struct tc_window *parent, int32_t x, int32_t y, int32_t width,
                                  int32_t height, uint32_t argb);
void tc_window_destroy(struct tc_window *w);
void tc_window_set_title(struct tc_window *w, const char *title);
/* Ask to be zoomed, as a client may at any time. */
void tc_window_request_maximized(struct tc_window *w, bool on);
/* Ask for a decoration mode now, after the window exists (GTK's order:
 * first commit, then the decoration). */
void tc_window_request_decoration(struct tc_window *w, enum tc_decoration decoration);

int tc_window_configures(struct tc_window *w);
int32_t tc_window_width(struct tc_window *w);
int32_t tc_window_height(struct tc_window *w);
bool tc_window_activated(struct tc_window *w);
bool tc_window_maximized(struct tc_window *w);
bool tc_window_suspended(struct tc_window *w);
int tc_window_closes(struct tc_window *w);
int tc_window_frames(struct tc_window *w);
/* The mode the server configured: 0 none yet, 1 client-side, 2 server-side. */
int tc_window_decoration(struct tc_window *w);
int tc_window_popup_done(struct tc_window *w);

int tc_keys(struct tc_client *c);
uint32_t tc_last_key(struct tc_client *c);
bool tc_keyboard_focus_is(struct tc_client *c, struct tc_window *w);
int tc_buttons(struct tc_client *c);
bool tc_pointer_focus_is(struct tc_client *c, struct tc_window *w);
double tc_pointer_x(struct tc_client *c);
double tc_pointer_y(struct tc_client *c);

#endif
