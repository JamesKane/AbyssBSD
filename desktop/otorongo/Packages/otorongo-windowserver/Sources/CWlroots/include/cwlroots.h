/* SPDX-License-Identifier: BSD-2-Clause
 *
 * CWlroots: the C floor under the WindowServer. From ADE's `cwlroots`
 * (e329b0c2^, relicensed BSD-2-Clause by the owner).
 *
 * Swift's importer reads wlroots' headers directly; what cannot cross is
 * libwayland's event model, which is macros: `wl_signal_add` is a static
 * inline and `wl_container_of` is offset arithmetic. So every wlroots event
 * arrives through one C trampoline that carries a Swift context pointer.
 * The few other helpers here exist for the same reason (`wl_list_for_each`,
 * variadic event senders).
 */
#ifndef OTO_CWLROOTS_H
#define OTO_CWLROOTS_H

#define WLR_USE_UNSTABLE 1

#include <wayland-server-core.h>
#include <wlr/backend.h>
#include <wlr/version.h>
#include <wlr/backend/headless.h>
/* **Which backend an output actually landed on, which is not what we asked
 * for.** `--backend auto` gives DRM on metal, a nested Wayland window inside a
 * session, or X11 — and §2.48's whole lesson is that those are three different
 * clocks wearing one name. A nested output reports *real* present timestamps
 * from somebody else's vblank, so "did we see a hardware clock" cannot tell it
 * apart from DRM. The backend can. */
#include <wlr/backend/drm.h>
#include <wlr/backend/wayland.h>
#include <wlr/backend/x11.h>
/* Phase 4: the backend that drives a real display, and the session that owns the
 * VT and the device descriptors it needs. `wlr_backend_autocreate` returns the
 * session as an out-parameter, so the type has to be visible even though we
 * never call anything on it — we only have to keep it alive. */
#include <wlr/backend/session.h>
/* How a backend makes a keyboard. Nothing in undertow does; the tests do, so
 * they can hand `Seat.giveKeymap` the same bare keyboard libinput would. */
#include <wlr/interfaces/wlr_keyboard.h>
#include <wlr/render/allocator.h>
#include <wlr/render/drm_format_set.h>
#include <wlr/render/pass.h>
#include <wlr/render/wlr_renderer.h>
#include <wlr/render/wlr_texture.h>
#include <wlr/render/swapchain.h>
#include <wlr/render/gles2.h>
#include <wlr/render/pixman.h>
#include <wlr/render/vulkan.h>
#include <wlr/types/wlr_damage_ring.h>
#include <wlr/types/wlr_buffer.h>
#include <wlr/types/wlr_compositor.h>
#include <wlr/types/wlr_cursor_shape_v1.h>
#include <wlr/types/wlr_data_device.h>
#include <wlr/types/wlr_ext_data_control_v1.h>
#include <wlr/types/wlr_foreign_toplevel_management_v1.h>
#include <wlr/types/wlr_input_device.h>
#include <wlr/types/wlr_layer_shell_v1.h>
#include <wlr/types/wlr_linux_dmabuf_v1.h>
#include <wlr/types/wlr_linux_drm_syncobj_v1.h>
#include <wlr/render/drm_syncobj.h>
#include <wlr/types/wlr_keyboard.h>
#include <wlr/types/wlr_output.h>
#include <wlr/types/wlr_pointer.h>
#include <wlr/interfaces/wlr_pointer.h>
#include <wlr/types/wlr_touch.h>
#include <wlr/types/wlr_presentation_time.h>
#include <wlr/types/wlr_pointer_constraints_v1.h>
#include <wlr/types/wlr_relative_pointer_v1.h>
#include <wlr/types/wlr_screencopy_v1.h>
#include <wlr/types/wlr_output_layout.h>
#include <wlr/types/wlr_xdg_output_v1.h>
#include <wlr/types/wlr_output_management_v1.h>
#include <wlr/types/wlr_seat.h>
#include <wlr/types/wlr_shm.h>
#include <wlr/types/wlr_subcompositor.h>
#include <wlr/types/wlr_xdg_activation_v1.h>
#include <wlr/types/wlr_xdg_decoration_v1.h>
#include <wlr/types/wlr_server_decoration.h>
#include <wlr/types/wlr_pointer_gestures_v1.h>
#include <wlr/types/wlr_tablet_v2.h>
#include <wlr/types/wlr_virtual_keyboard_v1.h>
#include <wlr/types/wlr_text_input_v3.h>
#include <wlr/types/wlr_input_method_v2.h>
#include <wlr/types/wlr_virtual_pointer_v1.h>
#include <wlr/types/wlr_xdg_shell.h>
#include <wlr/types/wlr_primary_selection.h>
#include <wlr/types/wlr_primary_selection_v1.h>
#include <wlr/types/wlr_idle_inhibit_v1.h>
#include <wlr/types/wlr_ext_foreign_toplevel_list_v1.h>
#include <wlr/types/wlr_idle_notify_v1.h>
#include <wlr/types/wlr_session_lock_v1.h>
#include <wlr/types/wlr_security_context_v1.h>
#include <wlr/types/wlr_viewporter.h>
#include <wlr/types/wlr_fractional_scale_v1.h>
#include <wlr/util/box.h>
#include <wlr/util/transform.h>
#include <wlr/util/log.h>

/*
 * A wlroots/libwayland listener that carries a Swift context.
 *
 * `notify` is a Swift @convention(c) function; `ctx` is typically an
 * Unmanaged<T>.toOpaque(). The struct is heap-allocated because libwayland
 * keeps the pointer for the signal's life — HANDOFF §2.2, which this project
 * has now walked into twice (§2.35), so it is stated again here.
 */
typedef void (*tw_notify_fn)(void *ctx, void *data);

struct tw_listener {
    struct wl_listener listener;
    tw_notify_fn fn;
    void *ctx;
};

/* Attach to a wl_signal. Returns NULL on allocation failure. */
struct tw_listener *tw_listen(struct wl_signal *signal, tw_notify_fn fn, void *ctx);

/* Detach and free. Safe on NULL. MUST be called before the context it carries
 * is released, or the compositor delivers events into freed memory. */
/* `fn(ctx, client)` when `client` goes, before its objects are destroyed.
 * Freed like any listener, which the callback may do itself. */
struct tw_listener *tw_listen_client_destroy(struct wl_client *client, tw_notify_fn fn, void *ctx);
void tw_listener_free(struct tw_listener *l);

/* The heads of an output configuration a client sent (P14.7b), into `out`, at
 * most `max`; returns how many there are. wl_list_for_each is a macro Swift
 * cannot call, and walking `link` by hand from Swift is offset arithmetic on a
 * struct wlroots may reorder. */
/* A keyboard with no keymap of its own, fed key codes by a test (T.2). */
struct wlr_keyboard *tw_stand_in_keyboard_create(void);
void tw_stand_in_keyboard_key(struct wlr_keyboard *k, uint32_t keycode, bool pressed, uint32_t time_msec);

size_t tw_output_config_heads(struct wlr_output_configuration_v1 *config,
                              struct wlr_output_configuration_head_v1 **out, size_t max);

/*
 * Silence wlroots' own logging, or route it at a level. Not a macro problem —
 * a convenience, because wlr_log_init takes a callback we never want to set.
 */
/* A pointer the WindowServer owns, fed by a test: what libinput hands a
 * compositor on metal, without a device. Motion is absolute, in 0…1 of the
 * layout's bounds, as a tablet's or a virtual pointer's. */
struct wlr_pointer *tw_stand_in_pointer_create(void);
void tw_stand_in_pointer_move(struct wlr_pointer *p, double x, double y, uint32_t time_msec);
/* A relative motion, as a mouse makes. */
void tw_stand_in_pointer_move_relative(struct wlr_pointer *p, double dx, double dy, uint32_t time_msec);
void tw_stand_in_pointer_button(struct wlr_pointer *p, uint32_t button, bool pressed, uint32_t time_msec);
void tw_stand_in_pointer_destroy(struct wlr_pointer *p);
void tw_stand_in_keyboard_destroy(struct wlr_keyboard *k);

/* The pid of the client that owns `resource`, or -1 (Force Quit). */
int tw_client_pid_of(struct wl_resource *resource);

/* Real-time scheduling for the calling thread at `priority` (1…31): rtprio(2)
 * on FreeBSD, SCHED_FIFO with reset-on-fork on Linux. 0 on success, else an
 * errno: refused without the privilege, which is not an error to stop for. */
int tw_request_realtime(int priority);

/*
 * The privileged socket and otorongo_shell_v1 (PHASE2 P2.8, privileged.c).
 * Clients that connect through the privileged socket (mode 0600, handed by
 * loginwindow to the shell) are the only ones offered the globals added
 * with tw_privileged_add_global, and otorongo_shell_v1.
 */
struct tw_privileged;

struct tw_shell_hooks {
    void *ctx;
    /* A shell bound otorongo_shell_v1: send it `focused`. */
    void (*bound)(void *ctx, struct wl_resource *shell);
    /* Answer `list` with tw_shell_send_application/window, then _done. */
    void (*list)(void *ctx, struct wl_resource *shell);
    void (*activate_app)(void *ctx, uint32_t app);
    /* `asker` is the shell client asking. */
    void (*activate_app_keeping_desktop)(void *ctx, struct wl_client *asker, uint32_t app);
    /* The Dock preference: 0 scale, 1 genie (any other value is for the hook to ignore). */
    void (*set_minimize_effect)(void *ctx, uint32_t effect);
    void (*hide_app)(void *ctx, uint32_t app);
    void (*hide_others)(void *ctx, uint32_t app);
    void (*show_all)(void *ctx);
    void (*activate_window)(void *ctx, uint32_t window);
    void (*force_quit)(void *ctx, uint32_t app);
    /* A shell asked for the listing to be pushed: send it one now, ended
     * with tw_shell_send_changed. */
    void (*watch)(void *ctx, struct wl_resource *shell);
    /* tw_shell_has_menu_bar may have changed: a shell took key
     * equivalents, or one that had went. */
    void (*menu_bar_changed)(void *ctx);
};

/* Creates otorongo_shell_v1's global and installs the global filter. */
struct tw_privileged *tw_privileged_create(struct wl_display *display, const struct tw_shell_hooks *hooks);
void tw_privileged_destroy(struct tw_privileged *p);
/* Listen on `path` (absolute) for privileged clients: 0, or -errno
 * (-EADDRINUSE when a live server already answers there). */
int tw_privileged_socket_add(struct tw_privileged *p, const char *path);
/* Offer `global` only to privileged clients. False if out of memory. */
bool tw_privileged_add_global(struct tw_privileged *p, const struct wl_global *global);
bool tw_client_is_privileged(struct tw_privileged *p, const struct wl_client *client);
/* Connections accepted on the privileged socket so far. */
int tw_privileged_accepted(struct tw_privileged *p);
/* Connections closed at once: not made by our parent (loginwindow) or us. */
int tw_privileged_refused(struct tw_privileged *p);

void tw_shell_send_focused(struct wl_resource *shell, uint32_t app, const char *app_id, const char *address);
void tw_shell_send_focused_all(struct tw_privileged *p, uint32_t app, const char *app_id, const char *address);
void tw_shell_send_application(struct wl_resource *shell, uint32_t app, const char *app_id, int32_t pid,
                               bool hidden);
void tw_shell_send_window(struct wl_resource *shell, uint32_t app, uint32_t window, const char *title,
                          bool minimized);
void tw_shell_send_done(struct wl_resource *shell);
void tw_shell_send_changed(struct wl_resource *shell);
/* Call `each` (when not NULL) for every shell that asked to `watch`: how
 * many there are. */
int tw_shell_each_watcher(struct tw_privileged *p, void (*each)(void *ctx, struct wl_resource *shell), void *ctx);
/* The process at the other end of `client`, 0 if not known. */
pid_t tw_client_process(struct wl_client *client);
/* switch_applications, to the shells that took switching: how many. */
int tw_shell_send_switch(struct tw_privileged *p, bool forward);
/* The client the switcher is drawn by: the first that took switching, or
 * NULL. */
struct wl_client *tw_shell_switch_client(struct tw_privileged *p);
/* key_equivalent, to the shells that take them: how many. */
int tw_shell_send_key_equivalent(struct tw_privileged *p, uint32_t keysym, uint32_t modifiers);
void tw_shell_send_switch_ended(struct tw_privileged *p, bool cancelled);
void tw_shell_send_force_quit_requested_all(struct tw_privileged *p, uint32_t app);
int tw_shell_count(struct tw_privileged *p);
/* Whether a menu bar is running: some shell binding took key equivalents,
 * which only the menu bar does (it has the application's menus). */
bool tw_shell_has_menu_bar(struct tw_privileged *p);

/*
 * otorongo_menu_manager_v1 (PHASE3 P3.7, menu.c): which MenuWire service a
 * surface's menus live at. Offered to every client. `changed` is called
 * whenever a surface's address is set, withdrawn, or forgotten because the
 * surface went.
 */
struct tw_menus;
typedef void (*tw_menu_changed_fn)(void *ctx, struct wlr_surface *surface);
struct tw_menus *tw_menus_create(struct wl_display *display, void *ctx, tw_menu_changed_fn changed);
void tw_menus_destroy(struct tw_menus *m);
/* The surface's address, or "" when it has none. */
const char *tw_menu_address(struct tw_menus *m, struct wlr_surface *surface);
/* Surfaces with an address now. */
int tw_menu_record_count(struct tw_menus *m);

/*
 * otorongo_application_v1 (PHASE4 S2.7, application.c): an application hides
 * and shows itself. Offered to every client. `is_hidden` answers a bind;
 * the other hooks carry the requests, and answer through
 * tw_applications_send_hidden, which tells every object `client` holds.
 */
struct tw_applications;
/* Whether `address` is a service name, as a menu address must be. */
bool tw_menu_address_valid(const char *address);

struct tw_application_hooks {
    void *ctx;
    bool (*is_hidden)(void *ctx, struct wl_client *client);
    void (*hide)(void *ctx, struct wl_client *client);
    void (*unhide)(void *ctx, struct wl_client *client, bool activate);
    /* Whether `client`'s application is the one in front. */
    bool (*is_active)(void *ctx, struct wl_client *client);
    void (*hide_others)(void *ctx, struct wl_client *client);
    void (*unhide_all)(void *ctx, struct wl_client *client);
    void (*set_menu_address)(void *ctx, struct wl_client *client, const char *address);
    void (*activate)(void *ctx, struct wl_client *client);
};
struct tw_applications *tw_applications_create(struct wl_display *display,
                                               const struct tw_application_hooks *hooks);
void tw_applications_destroy(struct tw_applications *a);
void tw_applications_send_active(struct tw_applications *a, struct wl_client *client, bool active);
void tw_applications_send_hidden(struct tw_applications *a, struct wl_client *client, bool hidden);

/*
 * otorongo_window_v1 (PHASE5 T3, window.c): sheets and drawers. `attach` says
 * `surface` hangs from `parent` at `edge` (1 top, 2 left, 3 right), `offset`
 * points below the parent's geometry top, as `attachment` for as long as that
 * object lives; false when either is not an xdg_toplevel of `client`. `detach`
 * is called once when the object goes.
 */
struct tw_windows;
struct tw_window_hooks {
    void *ctx;
    bool (*attach)(void *ctx, struct wl_client *client, struct wl_resource *attachment,
                   struct wl_resource *surface, struct wl_resource *parent, uint32_t edge, int32_t offset);
    void (*set_offset)(void *ctx, struct wl_resource *attachment, int32_t offset);
    void (*detach)(void *ctx, struct wl_resource *attachment);
};
struct tw_windows *tw_windows_create(struct wl_display *display, const struct tw_window_hooks *hooks);
void tw_windows_destroy(struct tw_windows *w);

/*
 * otorongo_workspace_v1 (PHASE4 S5.5, workspace.c): the running
 * applications, offered to every client. `bound` sends a new object the
 * listing as it is.
 */
struct tw_workspace;
struct tw_workspace *tw_workspace_create(struct wl_display *display, void *ctx,
                                         void (*bound)(void *ctx, struct wl_resource *resource));
void tw_workspace_destroy(struct tw_workspace *w);
/* Call `each` (when not NULL) for every object bound: how many there are. */
int tw_workspace_each(struct tw_workspace *w, void (*each)(void *ctx, struct wl_resource *resource), void *ctx);
void tw_workspace_send_application(struct wl_resource *resource, uint32_t app, int32_t pid, const char *app_id,
                                   uint32_t state);
void tw_workspace_send_done(struct wl_resource *resource);

/*
 * gtk_shell1 (PHASE4 S6.2, gtk_shell.c): GTK's menus. Offered to every
 * client. `capabilities` answers a bind; `properties` carries
 * set_dbus_properties (its strings in GTK's order, each possibly NULL);
 * `gone` is called once when a surface's gtk_surface1 stops speaking for
 * it (the object or the surface went). No hook is called from
 * tw_gtk_shell_destroy.
 */
#define TW_GTK_PROPERTIES 6
enum tw_gtk_property {
    TW_GTK_APPLICATION_ID = 0,
    TW_GTK_APP_MENU_PATH = 1,
    TW_GTK_MENUBAR_PATH = 2,
    TW_GTK_WINDOW_OBJECT_PATH = 3,
    TW_GTK_APPLICATION_OBJECT_PATH = 4,
    TW_GTK_UNIQUE_BUS_NAME = 5,
};
struct tw_gtk_shell;
struct tw_gtk_shell_hooks {
    void *ctx;
    uint32_t (*capabilities)(void *ctx);
    void (*properties)(void *ctx, struct wl_client *client, struct wlr_surface *surface,
                       const char *const *strings);
    void (*gone)(void *ctx, struct wlr_surface *surface);
};
struct tw_gtk_shell *tw_gtk_shell_create(struct wl_display *display, const struct tw_gtk_shell_hooks *hooks);
void tw_gtk_shell_destroy(struct tw_gtk_shell *g);
/* Send `capabilities` to every bound gtk_shell1. */
void tw_gtk_shell_send_capabilities(struct tw_gtk_shell *g, uint32_t capabilities);
/* gtk_surface1 objects that still speak for a surface. */
int tw_gtk_surface_count(struct tw_gtk_shell *g);

/*
 * org_kde_kwin_appmenu_manager (PHASE4 S7.Q, kde_appmenu.c): Qt's menus.
 * The global exists only while `tw_kde_appmenu_set_offered(m, true)` holds
 * (a menu bar runs). `address` carries set_address; `gone` is called once
 * when an object stops speaking for its surface (the object or the surface
 * went, or a newer object replaced it). No hook is called from
 * tw_kde_appmenu_destroy.
 */
struct tw_kde_appmenu;
struct tw_kde_appmenu_hooks {
    void *ctx;
    void (*address)(void *ctx, struct wl_client *client, struct wlr_surface *surface,
                    const char *service_name, const char *object_path);
    void (*gone)(void *ctx, struct wlr_surface *surface);
};
struct tw_kde_appmenu *tw_kde_appmenu_create(struct wl_display *display, const struct tw_kde_appmenu_hooks *hooks);
/* Whether the global is there afterwards equals `offered`. */
bool tw_kde_appmenu_set_offered(struct tw_kde_appmenu *m, bool offered);
bool tw_kde_appmenu_is_offered(struct tw_kde_appmenu *m);
void tw_kde_appmenu_destroy(struct tw_kde_appmenu *m);
/* Objects that still speak for a surface. */
int tw_kde_appmenu_object_count(struct tw_kde_appmenu *m);

void tw_log_silence(void);
void tw_log_verbose(void);

#include "oto_xwayland.h"

#endif /* OTO_CWLROOTS_H */
