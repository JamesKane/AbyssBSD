# Desktop open items

Status: reference

Open work on the Otorongo desktop that `desktop/otorongo/docs/` does not record. Otorongo's own documents
are the home of everything else: its roadmap (`overview/roadmap.md`) says where each open item is, among them flaky
tests (§3.5), settings that are saved and not applied (`desktop/applications.md`), the ports and packaging gaps
(`dev/packaging.md`), the compositor (`desktop/windowserver.md`), and what has run on which machine
(`dev/platforms.md`). The Sway desktop's open items are in [sway](../designs/sway.md) §9. Our roadmap is
[roadmap](roadmap.md).

## 1. Compositor

- **No disk I/O or lock wait on the compositor's main loop.** An `fsync` of a settings file there can stall
  page flips for hundreds of milliseconds. Audit the WindowServer (fontconfig, `unlink`, configuration
  writes), add "the main thread never sleeps on a vnode" to the C2 bench, and remember that a killed
  compositor loses queued writes.
- A window that starts fullscreen gets the display: ignore `unset_maximized` when it is not maximised, and do
  not re-place a fullscreen or maximised window when it maps (check with `firefox --kiosk`).
- Wayland protocols not offered: `wp-tearing-control-v1`, `keyboard-shortcuts-inhibit-v1` (with a reserved
  escape chord) and `xdg-toplevel-icon-v1`. A privileged protocol such as data control should go only to
  clients granted it through the security context.
- Variable refresh, tearing and direct scan-out of a fullscreen client, with a VRR switch in the Displays pane.
- Displays: multiple outputs with drag and snap, mirroring, turning a display off, display sleep after N
  minutes and wake on input, the 1 Hz clock for hidden clients.
- A conformance matrix with one live test per protocol (subsurfaces, minimised-window frame clock,
  fractional scale, viewporter, presentation time, xdg-shell `suspended`, text input with input method,
  pointer constraints, cursor shape), against independent clients (GTK, Qt `kcalc`, Firefox). For each
  global, name the object a client receives through it.
- Render on the GPU that owns the display (two-GPU test on the Mac Pro). Fall back to implicit sync where the
  backend has no timelines.

## 2. System integration

- The settings helper refuses a user who is not an administrator, and the refusal must be shown. In the live
  installer session the user is not in `wheel`, and System Preferences must still open there.
- Setup Assistant at a new account's first login (welcome, network, keyboard, account), continuing what the
  installer hands over.
- The fixed-feature power button powers the machine off in the kernel and sends no devctl event, so the
  desktop's Restart and Shut Down dialog cannot follow it.
- No sysctl gives a CPU's core class (performance or efficiency), so userland probes cache topology.
- Game controllers: DualSense and Xbox One/Series HID, with evdev force feedback (`EV_FF`).
- Software Update and Install Software panes over an update helper (needs installer updates).
- Sound: a Sound pane with three tabs, a device table, one output volume and mute and a test tone, listing
  only outputs with a connected sink; per-application volume through per-channel volume on the sound engine;
  system sounds through `sound(4)` and `mixer(3)`.

## 3. Packaging and bridge rules

- The runtime closure names no `libglib`, `libX11` or `libxcb` beyond what is chosen on purpose (check with
  `ldd` of every binary). wlroots X11, libinput `LIBWACOM`, seatd `BASU` and xkbcommon X11 options are off.
- GTK glue stays in `otorongo-foreign` and one protocol module (enforce with a grep rule).
- The D-Bus bridge keeps its security rules as tests: peer uid checked, only services reachable, no
  client-to-client routing, a check that no session bus exists, one portal dialog at a time, `Request.Close`
  mid-dialog, and menus that follow `org.gtk.Menus.Changed` and `LayoutUpdated`.
- Confirm that the input, save-panel, Empty Trash and Terminal and Text Edit defects recorded against the old
  Rust desktop's imported modules are closed.

## 4. Seen on hardware

- Firefox draws its own chrome, not the Aqua theme, and the Dock and Finder give it and other programs the
  same generic icon.
- A YouTube stream in Firefox on the Orange Pi stopped after about 45 seconds; whether data or the player
  stopped is unknown.
