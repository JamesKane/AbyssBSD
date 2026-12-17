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
/* The same, but it lets the compositor slide it to keep it on the display. */
struct tc_window *tc_popup_create_sliding(struct tc_window *parent, int32_t x, int32_t y, int32_t width,
                                          int32_t height, uint32_t argb);
/* The part of the surface that is the window (a client's own shadow lies
 * outside it); commits. */
void tc_window_set_geometry(struct tc_window *w, int32_t x, int32_t y, int32_t width, int32_t height);
void tc_window_destroy(struct tc_window *w);
/* Only this rectangle of the surface takes the pointer. */
void tc_window_set_input_region(struct tc_window *w, int x, int y, int width, int height);
void tc_window_set_title(struct tc_window *w, const char *title);
/* A desynchronised subsurface of `parent` at (x, y), filled with `argb`;
 * NULL if the server offers no wl_subcompositor. */
struct tc_window *tc_subsurface_create(struct tc_window *parent, int32_t x, int32_t y, int32_t width,
                                       int32_t height, uint32_t argb);
/* Refill a surface with `argb` and commit only that surface. */
void tc_surface_recolor(struct tc_window *w, uint32_t argb);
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
/* How many times any of this client's surfaces has been given the keyboard. */
int tc_keyboard_enters(struct tc_client *c);
uint32_t tc_keyboard_enter_serial(struct tc_client *c);
bool tc_keyboard_focus_is(struct tc_client *c, struct tc_window *w);
int tc_buttons(struct tc_client *c);
int tc_releases(struct tc_client *c);
/* Start a drag of some text from `w`, with the last press's serial. */
bool tc_start_drag(struct tc_window *w);
/* Drags that ended with nothing taking them. */
int tc_drags_cancelled(struct tc_client *c);
bool tc_pointer_focus_is(struct tc_client *c, struct tc_window *w);
double tc_pointer_x(struct tc_client *c);
double tc_pointer_y(struct tc_client *c);

/* Connect through an already connected socket (loginwindow hands its shell
 * children such a descriptor as WAYLAND_SOCKET). Takes the descriptor. */
struct tc_client *tc_connect_fd(int fd);
/* The numeric name of a global with this interface, 0 if not offered. */
uint32_t tc_global_name(struct tc_client *c, const char *interface);

/* otorongo_shell_v1, bound by numeric name (so an ordinary client can try
 * a name it was never offered). */
/* otorongo_workspace_v1: bind (once); how many listings have ended, and the
 * last one's applications (16 are kept). */
bool tc_workspace_bind(struct tc_client *c);
int tc_workspace_listings(struct tc_client *c);
int tc_workspace_count(struct tc_client *c);
uint32_t tc_workspace_app(struct tc_client *c, int i);
int32_t tc_workspace_pid(struct tc_client *c, int i);
uint32_t tc_workspace_state(struct tc_client *c, int i);
const char *tc_workspace_app_id(struct tc_client *c, int i);

/* otorongo_application_v1: bind (once), hide, unhide, and what the last
 * `hidden` event said (-1 before any) with how many there have been. */
bool tc_application_bind(struct tc_client *c);
void tc_application_hide(struct tc_client *c);
void tc_application_unhide(struct tc_client *c, bool activate);
int tc_application_hidden(struct tc_client *c);
/* otorongo_window_v1: hang `sheet` from `parent` at an edge (1 top, 2 left, 3 right). */
bool tc_window_attach(struct tc_window *sheet, struct tc_window *parent, uint32_t edge, int32_t offset);
void tc_window_set_attachment_offset(struct tc_window *sheet, int32_t offset);
void tc_window_detach(struct tc_window *sheet);
void tc_application_hide_others(struct tc_client *c);
void tc_application_unhide_all(struct tc_client *c);
/* The last `active` event, 0 before any. */
int tc_application_active(struct tc_client *c);
int tc_application_events(struct tc_client *c);

bool tc_shell_bind(struct tc_client *c, uint32_t name);
void tc_shell_list(struct tc_client *c);
void tc_shell_watch(struct tc_client *c);
/* Pushed listings received, and what was in the last. */
int tc_shell_changes(struct tc_client *c);
int tc_shell_pushed_applications(struct tc_client *c);
int tc_shell_pushed_windows(struct tc_client *c);
void tc_shell_activate_app(struct tc_client *c, uint32_t app);
void tc_shell_activate_keeping_desktop(struct tc_client *c, uint32_t app);
void tc_shell_set_minimize_effect(struct tc_client *c, uint32_t effect);
void tc_shell_hide_app(struct tc_client *c, uint32_t app);
void tc_shell_hide_others(struct tc_client *c, uint32_t app);
void tc_shell_show_all(struct tc_client *c);
void tc_shell_activate_window(struct tc_client *c, uint32_t window);
void tc_shell_force_quit(struct tc_client *c, uint32_t app);
uint32_t tc_shell_focused(struct tc_client *c);
/* The menu address the last `focused` carried. */
const char *tc_shell_focused_address(struct tc_client *c);
/* otorongo_menu_manager_v1.set_address for this window's surface (bound on
 * first use). False if the server offers no menu manager. */
bool tc_menu_set_address(struct tc_window *w, const char *address);
int tc_shell_focus_events(struct tc_client *c);
int tc_shell_applications(struct tc_client *c);
int tc_shell_windows(struct tc_client *c);
/* The application last named, in any listing. */
uint32_t tc_shell_last_application(struct tc_client *c);
void tc_application_set_menu_address(struct tc_client *c, const char *address);
void tc_application_activate(struct tc_client *c);
int tc_shell_dones(struct tc_client *c);
int tc_shell_switches(struct tc_client *c);
void tc_shell_take_switching(struct tc_client *c);
void tc_shell_take_key_equivalents(struct tc_client *c);
/* key_equivalent events, and the last one's. */
int tc_shell_key_equivalents(struct tc_client *c);
uint32_t tc_shell_key_sym(struct tc_client *c);
uint32_t tc_shell_key_modifiers(struct tc_client *c);
/* switch_ended events, and the last one's `cancelled`. */
int tc_shell_switch_ends(struct tc_client *c);
int tc_shell_switch_cancelled(struct tc_client *c);
int tc_shell_force_quit_requests(struct tc_client *c);
uint32_t tc_shell_force_quit_app(struct tc_client *c);
bool tc_shell_last_hidden(struct tc_client *c);

/* A layer surface (0 background … 3 overlay; anchor bits top 1, bottom 2,
 * left 4, right 8; keyboard 0 none, 1 exclusive, 2 on demand). */
struct tc_window *tc_layer_create(struct tc_client *c, uint32_t layer, uint32_t anchor, int32_t width, int32_t height,
                                  int32_t exclusive_zone, uint32_t keyboard, uint32_t argb);

/* A menu from a layer surface, as the menu bar opens one: grabbed with the
 * last press's serial, and free to slide sideways. */
struct tc_window *tc_layer_popup_create(struct tc_window *parent, int32_t x, int32_t y, int32_t width,
                                        int32_t height, uint32_t argb);

bool tc_lock(struct tc_client *c);
/* A lock surface on the first output, drawn in `argb` once configured. */
struct tc_window *tc_lock_surface(struct tc_client *c, uint32_t argb);
void tc_unlock(struct tc_client *c);
int tc_locked(struct tc_client *c);
int tc_lock_finished(struct tc_client *c);

bool tc_idle_inhibit(struct tc_window *w);

/* Lock the pointer on `w` (persistent) and listen for relative motion. */
bool tc_lock_pointer(struct tc_window *w);
int tc_pointer_locks(struct tc_client *c);
int tc_relative_motions(struct tc_client *c);

bool tc_request_token(struct tc_window *w, const char *app_id);
const char *tc_token(struct tc_client *c);
bool tc_activate(struct tc_window *w, const char *token);

/* A text input that enables itself whenever it is entered. */
bool tc_text_input(struct tc_client *c);
int tc_text_enters(struct tc_client *c);

bool tc_output_manager_bind(struct tc_client *c);
bool tc_output_configure(struct tc_client *c, bool apply, int32_t x, double scale);
int tc_output_heads(struct tc_client *c);
int tc_output_succeeded(struct tc_client *c);
int tc_output_failed(struct tc_client *c);

bool tc_toplevel_list_bind(struct tc_client *c);
int tc_foreign_toplevels(struct tc_client *c);
/* wlr-foreign-toplevel-management: the Dock's list, and its set_rectangle. */
bool tc_wlr_toplevels_bind(struct tc_client *c);
int tc_wlr_toplevels(struct tc_client *c);
bool tc_wlr_set_rectangle(struct tc_client *c, int index, struct tc_window *layer, int32_t x, int32_t y,
                          int32_t w, int32_t h);

/* gtk_shell1, as GTK binds it: at `version`, once. The capabilities events
 * heard, and the last one's value. */
bool tc_gtk_bind(struct tc_client *c, uint32_t version);
int tc_gtk_capability_events(struct tc_client *c);
uint32_t tc_gtk_capabilities(struct tc_client *c);
/* A gtk_surface1 for the window's surface (NULL before tc_gtk_bind). It
 * outlives the window until released. */
struct tc_gtk_surface;
struct tc_gtk_surface *tc_gtk_surface(struct tc_window *w);
void tc_gtk_set_dbus_properties(struct tc_gtk_surface *s, const char *application_id, const char *app_menu_path,
                                const char *menubar_path, const char *window_object_path,
                                const char *application_object_path, const char *unique_bus_name);
void tc_gtk_release(struct tc_gtk_surface *s);
/* Every request the server accepts and ignores, once. */
void tc_gtk_ignored_requests(struct tc_gtk_surface *s);

/* org_kde_kwin_appmenu_manager, as Qt binds it (false while the desktop runs
 * no menu bar: the global isn't there). One appmenu object per window; it
 * outlives the window until released. */
bool tc_kde_bind(struct tc_client *c);
struct tc_kde_appmenu;
struct tc_kde_appmenu *tc_kde_appmenu(struct tc_window *w);
void tc_kde_set_address(struct tc_kde_appmenu *a, const char *service_name, const char *object_path);
void tc_kde_release(struct tc_kde_appmenu *a);

#endif
