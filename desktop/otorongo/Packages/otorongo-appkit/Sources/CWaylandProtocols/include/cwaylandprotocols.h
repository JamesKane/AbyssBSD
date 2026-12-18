/* SPDX-License-Identifier: BSD-2-Clause
 *
 * CWaylandProtocols: libwayland-client plus the generated client code for
 * the protocols AppKit's Wayland client speaks (tools/gen-protocols.sh), and
 * the few helpers Swift can't express. From ADE's `cwayland` (381a0bc4),
 * relicensed BSD-2-Clause by the owner.
 *
 * Requests and `*_add_listener` are static inlines Swift calls directly. The
 * one exception is `wl_registry_bind`'s interface argument: libwayland keeps
 * the pointer as the new proxy's interface, and Swift can't take the address
 * of a C global (a release build passes a pointer to a copy; ADE HANDOFF
 * §2.93). These constants hold the real addresses as values.
 */
#ifndef OTO_CWAYLANDPROTOCOLS_H
#define OTO_CWAYLANDPROTOCOLS_H

#include <stddef.h>
#include <stdint.h>
#include <wayland-client.h>
#include "xdg-shell-client-protocol.h"
#include "xdg-decoration-unstable-v1-client-protocol.h"
#include "xdg-activation-v1-client-protocol.h"
#include "text-input-unstable-v3-client-protocol.h"
#include "fractional-scale-v1-client-protocol.h"
#include "viewporter-client-protocol.h"
#include "cursor-shape-v1-client-protocol.h"
#include "otorongo-menu-v1-client-protocol.h"
#include "otorongo-application-v1-client-protocol.h"
#include "otorongo-window-v1-client-protocol.h"
#include "otorongo-workspace-v1-client-protocol.h"
#include "otorongo-shell-v1-client-protocol.h"
/* The generated header names a request argument `namespace`. */
#define namespace namespace_
#include "wlr-layer-shell-unstable-v1-client-protocol.h"
#undef namespace
#include "ext-session-lock-v1-client-protocol.h"
#include "ext-idle-notify-v1-client-protocol.h"
#include "wlr-foreign-toplevel-management-unstable-v1-client-protocol.h"

static const struct wl_interface *const wc_compositor_iface = &wl_compositor_interface;
static const struct wl_interface *const wc_shm_iface = &wl_shm_interface;
static const struct wl_interface *const wc_seat_iface = &wl_seat_interface;
static const struct wl_interface *const wc_output_iface = &wl_output_interface;
static const struct wl_interface *const wc_data_device_manager_iface = &wl_data_device_manager_interface;
static const struct wl_interface *const wc_xdg_wm_base_iface = &xdg_wm_base_interface;
static const struct wl_interface *const wc_layer_shell_iface = &zwlr_layer_shell_v1_interface;
static const struct wl_interface *const wc_session_lock_manager_iface = &ext_session_lock_manager_v1_interface;
static const struct wl_interface *const wc_idle_notifier_iface = &ext_idle_notifier_v1_interface;
static const struct wl_interface *const wc_xdg_activation_iface = &xdg_activation_v1_interface;
static const struct wl_interface *const wc_text_input_manager_iface = &zwp_text_input_manager_v3_interface;
static const struct wl_interface *const wc_decoration_manager_iface = &zxdg_decoration_manager_v1_interface;
static const struct wl_interface *const wc_fractional_scale_manager_iface = &wp_fractional_scale_manager_v1_interface;
static const struct wl_interface *const wc_viewporter_iface = &wp_viewporter_interface;
static const struct wl_interface *const wc_cursor_shape_manager_iface = &wp_cursor_shape_manager_v1_interface;
static const struct wl_interface *const wc_menu_manager_iface = &otorongo_menu_manager_v1_interface;
static const struct wl_interface *const wc_application_iface = &otorongo_application_v1_interface;
static const struct wl_interface *const wc_window_manager_iface = &otorongo_window_v1_interface;
static const struct wl_interface *const wc_workspace_iface = &otorongo_workspace_v1_interface;
static const struct wl_interface *const wc_shell_iface = &otorongo_shell_v1_interface;
static const struct wl_interface *const wc_foreign_toplevel_manager_iface = &zwlr_foreign_toplevel_manager_v1_interface;

/* An anonymous, writable shared-memory descriptor of `size` bytes for
 * wl_shm_create_pool: memfd on Linux, shm_open(SHM_ANON) on FreeBSD.
 * Close-on-exec. -1 with errno on failure. */
int wc_create_shm(size_t size);

#endif /* OTO_CWAYLANDPROTOCOLS_H */
