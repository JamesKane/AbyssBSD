# Lessons from ADE that bind the WindowServer

- Status: reference (2026-12-18). Selected from the archived old monorepo's `desktop/docs/HANDOFF.md` §2
  (133 entries; the entry numbers are given so the full text can be read there). ADE's compositor was
  called `undertow`; Otorongo's is the WindowServer, and both are wlroots compositors with Swift clients.
  ADE is deprecated ([desktop-scoria.md](../../../docs/designs/desktop-scoria.md)); these are the entries
  whose cause lives in wlroots, libwayland, vt(4) or Swift, so they apply here too.
- Each entry ends in **Check**: what to verify in this tree. They are tasks, not claims that Otorongo has the
  defect. Backlog item H7 (`docs/overview/roadmap.md`).

## wlroots

**1. A VT switch destroys every output (§2.114).** wlroots 0.20 destroys every DRM output when the
session is paused and announces new ones on resume (`backend/drm/backend.c`, `handle_session_active`).
Leaving a VT, fast user switching and a monitor unplug all do this. A compositor that keeps raw pointers
to outputs aborts in `wlr_output_finish` on the first switch. The headless backend has no session, so no VM
test shows it. ADE's fix kept every output's rig and swapped only the `wlr_output` under it, parking layer
surfaces while the output was lost. **Check:** switch VTs and replug a display with layer surfaces
(menu bar, Dock, desktop picture) mapped.

**2. `vt(4)` switches only to a window somebody has open (§2.116).** `vt_proc_window_switch` refuses a
window that is neither the console nor opened. VT 9 and up have no getty, so `VT_ACTIVATE` fails with
`EINVAL`. Open the target's own device (`ttyv8` for VT 9) and switch through it. **Check:** the login window
and sessions on VT 9 and up, as root, on a real machine (a stand-in daemon that records its switches cannot see this).

**3. A signal whose data became NULL compiles, and goes silent (§2.94).** wlroots 0.20 emits the text input's
`enable`, `commit`, `disable` and `destroy` with NULL data where 0.19 passed the object. Handlers of the form
`guard let data else { return }` compile and return every time. A listener's context must be the object it is
about, never learned from the signal. **Rule:** on a wlroots bump, read the breaking-changes notes for signals
whose data changed, and grep for `let data`. **Check:** every listener in `Sources/` against 0.20's payloads.

**4. A destroy handler must remove its own listener (§2.82).** wlroots 0.19 asserts that an object's
`events.destroy` list is empty after the emit (`wlr_input_method_keyboard_grab_v2_destroy` aborts otherwise).
Removing the listener during the emit is safe (`wl_signal_emit_mutable`). **Check:** every wlroots object with a
destroy listener, and the input-method grab in particular.

**5. Anything that can schedule a configure waits for `initialized` (§2.98).** `wlr_xdg_surface_schedule_configure`
asserts `surface->initialized`, so answering `request_fullscreen`, maximize or minimize before the first commit
kills the compositor and every window with it (Firefox `--kiosk` asks before committing). Gate request handlers
on `initialized` and grant the early wishes (`toplevel.requested`) in the initial-commit handler. **Check:**
a real Firefox `--kiosk`; a well-behaved test client proves nothing here.

**6. Routing a key is not telling a window it has focus (§2.59).** `wlr_seat_keyboard_notify_enter` routes
keys; it does not set the `activated` state a client draws with. Single-window screenshots cannot tell
"always active" from "correctly active". **Check:** two overlapping windows; only the front one draws active.

**7. A global with nothing behind it is furniture (§2.58).** Creating `wlr_foreign_toplevel_manager_v1` without
creating a handle per window advertises a protocol and tells clients nothing. For each global advertised,
name the object a client receives through it; if nothing constructs one, it is not implemented. Tests pointed
at sway pass because sway implements both halves. **Check:** the same exercise for every global the WindowServer
offers (see backlog D27).

**8. A pointer constraint has no region until its surface commits (§2.83).** The region is double-buffered
surface state; wlroots computes it on the next commit and then emits `set_region`. Re-check activation on
`set_region`. **Check:** SDL and GTK pointer lock.

**9. A popup grab outlives a change of focus, and the lock is one (§2.101).** While a popup holds the keyboard
grab, `wlr_seat_keyboard_notify_enter` and `clear_focus` go to the grab and are ignored; a menu open when the
session locks keeps the keyboard on the window behind the lock, and the password goes to it. End grabs when
the session locks and before every key, button and motion while locked. The test must open the popup **before**
locking (the attack's order). **Check:** the lock screen with a menu open.

**10. Protocol tables of other protocols are hidden in wlroots (§2.68).** A scanner `private-code` file that
names another protocol's interface needs that table by symbol; wlroots links its xdg-shell tables with hidden
visibility, so the link fails. Keep one copy of the shared tables in a single C target. **Check:** a custom
protocol that names `xdg_toplevel`; duplicate tables in a binary that links both halves.

**11. Explicit sync is two halves (§2.87).** Wait on the **acquire** point (hand it to the renderer as the
texture's `wait_timeline`, no CPU block) and arm the **release** point on each commit that brings a buffer
(`wlr_linux_drm_syncobj_v1_state_signal_release_with_buffer`). Offer the global only when both the renderer and
the backend have the `timeline` feature. Legacy modesetting GPUs (the Mac Pro's) take no timelines: fall back
to implicit sync. **Check:** the feature gate, and a GPU client under Venus.

## libwayland clients and Swift

**12. `wl_proxy_destroy` sends nothing (§2.57).** The destructor request lives in the generated per-interface
function (`xdg_toplevel_destroy`, `wl_surface_destroy`). Freeing the proxy frees only the client's handle and
leaves the compositor's object mapped and hit-testable, so closed windows keep swallowing clicks. Every close
test asked the client, so all passed; ask the compositor (a hit-test dump). **Check:** the AppKit window,
popup and layer-surface close paths, and a drop after a close.

**13. A proxy whose data is an unretained `self` is cancelled, not left to fire (§2.99).** A frame callback
requested after each commit outlives a closed surface; its `done` then runs on freed memory (SIGBUS in
`swift_weakLoadStrong`, FreeBSD only; Linux survived by timing). Keep the `wl_callback`, destroy it in `done`,
and destroy a pending one in `close()` before the surface. **Check:** closing a surface mid-frame, on FreeBSD
and on this kernel.

**14. A C global's address crosses into Swift as a pointer value, never as the struct (§2.93).**
`withUnsafePointer(to: wl_seat_interface)` gives the real address in a debug build and a stack copy in a
release build; `wl_registry_bind` keeps that pointer, so a release build binds with a dangling interface.
Use a header `static const struct wl_interface *const` or a `static inline` function returning the address.
**Check:** a release build of every package that binds a global (`swift test -c release`).

**15. A protocol bump needs the client's cap bumped (§2.117).** Clients bind at `min(advertised, N)`; raising
the server's version without the cap sends the new events to nobody, and nothing fails. Keep the caps in one
table and test it against each XML's `version`. **Check:** Otorongo's own protocols (`Protocols/`).

**16. When one process's exit is caused by another's, decide by the cause (§2.97).** A client disconnected
because its compositor is leaving has not failed; the order two exits are observed in is not the order they
happened. Ask whether the compositor's exit is already pending (a zero-timeout poll on its process descriptor)
before restarting a component. **Check:** `otorongo-session` restart logic.

## Method

**17.** A defence's test must set up the state the attack needs (§2.101), a test that has never failed has not
been shown to test anything (§2.37; added to `docs/dev/engineering.md`), and read the core before reasoning about a
symptom two processes away from the cause (§2.99).
