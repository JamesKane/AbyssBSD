# Scoria: a tiling Wayland desktop

Status: designed, not built

A tiling Wayland desktop for FreeBSD, written in Rust in this workspace, for people who play games, rice their
desktop and stream. It is **deferred indefinitely**: AbyssBSD's desktop is Otorongo (`desktop/otorongo/`), and
the Sway profile serves the tiling user from stock packages. Nothing on the roadmap waits for it.

The compositor (`scoriad`) renders with Vulkan 1.3 only, sets modes through the DRM (Direct Rendering Manager)
atomic interface and imports client buffers without copies. A small supervisor (`scoria-sup`) owns the session,
the configuration and every process it starts. Components talk over one typed protocol on `SOCK_SEQPACKET`
sockets. There is no D-Bus, udev daemon, logind, systemd or PipeWire in the core session. Scoria is ordinary
FreeBSD 15.x userland: the same package runs on stock FreeBSD, which is how it is measured. It is a design
carried from an Odin project of the same name.

## 1. Aims

### 1.1 Tenets

| # | Tenet | Consequence |
|---|---|---|
| T1 | One system, separate processes | Every core component lives in `desk/`, speaks one IPC protocol (§7) and reads one configuration that reloads atomically (§5) |
| T2 | FreeBSD interfaces, not Linux plumbing | kqueue, devd, Capsicum, `setrlimit`, `mixer(3)`, evdev, `pam_xdg` and small libraries that fit them (§3) |
| T3 | Vulkan 1.3 only | No OpenGL or EGL in anything Scoria renders. Atomic mode setting, explicit synchronization where the kernel has it, dma-buf import with format modifiers |
| T4 | The research is a requirement | Interaction rules from 1978–1997 human-interface research are adopted and tested (§8, §10) |
| T5 | Desktop input | Keyboard, mouse, trackpad. No hamburger menus, gesture-hidden chrome, finger padding, app grids, edge swipes or unlabeled toggle tiles. Touchscreens are an absolute pointer |
| T6 | Measured | A component under the [performance rule](../dev/performance.md): each benchmark against the same package on FreeBSD on the same machine (§12) |

### 1.2 The user

One composite user who plays demanding games, rices until every pixel is deliberate, and streams the result.

| Facet | Demands | What it forces |
|---|---|---|
| Gamer | Lowest latency, even pacing, variable refresh and tearing on request, no focus stealing | The desktop can leave the frame path entirely (§9.1) |
| Ricer | Every colour, gap, curve, font and shader changeable live | Data-driven, hot-reloadable theming with timed revert and contrast floors (§9.2) |
| Streamer | Control over what the audience sees | Capture is a compositor concern with its own render pass (§9.3) |

When facets disagree, the higher wins: (1) safety and privacy, (2) input latency and frame pacing,
(3) interface floors (§8.2), (4) expression.

### 1.3 Non-goals

No X server or X11 window manager in `scoriad` (X clients run through `xwayland-satellite`); no OpenGL or
software renderer other than Vulkan on lavapipe; no D-Bus or PipeWire in the core session (an opt-in bridge
brings them back for programs that need them); not Linux; no television interface.

## 2. Constraints

### 2.1 Dependencies

No Rust crates from any registry. A compositor needs C libraries, so for `desk/` only the dependency rule is
amended:

1. C libraries from FreeBSD packages or `base.txz`, linked dynamically, each through one FFI crate under
   `desk/ffi/` whose `unsafe` blocks carry `// SAFETY:` comments.
2. Bindings written or generated here and checked in (`tools/waylandgen` from Wayland XML, `tools/vkgen` from
   `vk.xml`; no `bindgen`, no `-sys` crates), each bound C structure with a layout test against a C compiler on
   the build server.
3. An inventory, `desk/ffi/inventory.txt`, lists every library with version, licence, transitive closure and
   the processes that load it; `cargo xtask check` fails on a link outside it.
4. C parsers see untrusted input only in the Capsicum worker (libucl, image decoders, templates, `glslang`).
5. GPL libraries are not linked and their headers not read.

| Library | Licence | Used for | Loaded by |
|---|---|---|---|
| libwayland-server, -client | MIT | Wayland wire protocol | `scoriad`; satellites |
| Vulkan loader and Mesa (RADV, panvk, Venus, lavapipe) | MIT, Apache-2.0 | Rendering | `scoriad`; satellites |
| libdrm, libgbm | MIT | Mode setting, scanout buffers | `scoriad` |
| libliftoff | MIT | Plane allocation | `scoriad` |
| libdisplay-info | MIT | EDID and DisplayID | `scoriad` |
| libseat | MIT | Seat and devices via seatd | `scoriad` |
| libinput (with libevdev, mtdev, libudev-devd) | MIT | Pointer, touchpad, tablet | `scoriad` |
| libxkbcommon | MIT | Keymaps | `scoriad`; satellites |
| libucl | BSD-2-Clause | Configuration syntax | parser worker |
| FreeType, HarfBuzz, fontconfig | FTL, MIT | Text | `scoria-ui`; `scoriad` |
| glslang | BSD-3-Clause and others | User shaders to SPIR-V | parser worker |
| libpam (base) | BSD | Unlocking | `scoria-lock` |

libinput links `libudev` even through its path backend, so `libudev-devd` is in the closure; Scoria runs no
udev daemon. Not used: wlroots (Scoria differs in exactly its renderer, scene, frame scheduling and input
routing) and Smithay (a registry dependency with GLES and pixman renderers).

### 2.2 Rust

A compositor's object graph is cyclic, and Scoria uses neither `Rc<RefCell<…>>` nor an entity system:

- One owner: typed slabs (`Slab<Surface>`, `Slab<View>`, `Slab<Output>`, `Slab<Seat>`) in one `State` on the
  event-loop thread; references are `Handle<T>` (index and generation). A stale handle is a failed lookup and a
  client protocol error.
- One place where C calls back: libwayland handlers are trampolines generated by `waylandgen`; a resource's
  user data holds a handle; the aliasing argument is made once in `desk/ffi/wayland`.
- A per-frame arena for render graph and damage, a per-reload arena for configuration snapshots.
- [Engineering standards](../dev/engineering.md) apply: every client, IPC peer, configuration file, font,
  image, EDID and input report is untrusted. `unsafe` only in `desk/ffi/*`, generated bindings and the
  shared-memory module; satellite crates forbid it.
- Fuzzed on the host: CBOR codec, IPC decoders, snapshot decoder, FFI request handlers.

### 2.3 Toolchain and layout

Pinned stable Rust; `desk/` uses `std`, targets FreeBSD and builds there (the Linux host type-checks it and
tests its `lib/` crates). `aarch64-unknown-freebsd` has no prebuilt `std` and `-Zbuild-std` is not used, so
`desk/` is amd64 only until that is settled (§14). Pure code is in `lib/` (`no_std` + `alloc`): `lib/cbor`,
`lib/tiling` (layout solver), `lib/contrast`. Shaders are GLSL with checked-in SPIR-V.

```
desk/
  scoriad/   compositor: event loop, session, backends (kms, headless, nested), scene, layout,
             input policy, protocols, renderer, capture
  sup/       scoria-sup: supervisor, configuration authority, launch profiles
  worker/    scoria-worker: Capsicum parser (libucl, templates, palettes, glslang)
  ipc/       bus: framing, roles, message types generated from one schema
  ctl/       scoriactl
  ui/        scoria-ui: satellites' toolkit
  bar/ launch/ notify/ lock/     satellites
  greetd/ greet/                 login
  obs/       scoria-obs
  ffi/<lib>/ one crate per C library, and inventory.txt
  shaders/
tools/waylandgen, tools/vkgen
```

### 2.4 Distribution

`cargo xtask pkg scoria` makes a FreeBSD package under `/usr/local` (binaries in `bin/` and `libexec/scoria/`,
data in `share/scoria/`, system configuration in `etc/scoria/`) depending on the inventory's packages. The same
package installs on AbyssBSD and stock FreeBSD.

## 3. Linux plumbing and its replacements

| Subsystem | Linux | Scoria |
|---|---|---|
| Event loop | epoll, signalfd, timerfd | kqueue (`EVFILT_TIMER`, signals, `EVFILT_PROC`, vnode); libwayland's epoll-shim descriptor nested with `EVFILT_READ` |
| Hotplug, input | udevd, netlink | devd's socket (`/var/run/devd.seqpacket.pipe`) and libinput's path context (`libinput_path_add_device()`) |
| Seat, VT switching | logind | seatd and libseat |
| Runtime directory | logind | base `pam_xdg(8)` (`/var/run/xdg/<user>`, removed with the last session, so `scoria-sup` holds its login session open) |
| IPC | D-Bus | CBOR over `SOCK_SEQPACKET`, `LOCAL_PEERCRED`, large payloads in sealed shared memory over `SCM_RIGHTS` |
| Sandboxing, limits | bubblewrap, cgroups | Capsicum, `setrlimit(2)`; `rctl(8)` stays the administrator's |
| Audio control | PipeWire, PulseAudio | `mixer(3)`, `virtual_oss(8)`; `/dev/mixer*` posts no kqueue events, so the bar combines pushes, devd events and a slow timer |
| Notifications, portals | freedesktop | Scoria IPC and an opt-in D-Bus bridge |
| Configuration | scattered files | `~/.config/scoria/config.ucl` over `/usr/local/etc/scoria/`, libucl from packages |

## 4. Architecture

### 4.1 Overview

Mesa opens device nodes, driver manifests and shader caches by path, so Scoria separates privileges instead of
putting the compositor in capability mode. The session bus `$XDG_RUNTIME_DIR/scoria.sock` belongs to
`scoria-sup`; the compositor's endpoint `scoria-compositor.sock` belongs to `scoriad` and is found through the
bus, so compositor queries never pass through the supervisor.

```
  config.ucl ──▶ scoria-sup (supervisor, configuration authority) ──▶ programs (pdfork, setrlimit, cpuset)
  (kqueue vnode)   │ fork, cap_enter, rights-limited directory fds        │ SOCK_SEQPACKET bus
                   ▼                                                      │
             scoria-worker                                                ▼
  scoriad: Wayland server · layout · Vulkan renderer · capture · devd · libinput · libseat · libliftoff
     │ /dev/dri/*         │ /dev/input/event*            │ Wayland
     ▼                    ▼                              ▼
  sys/drm             sys/evdev            bar · launch · notify · lock · applications · xwayland-satellite
```

Each satellite is an ordinary Wayland client with its own `VkDevice`.

### 4.2 Components

| Process | Privilege and sandbox | If it dies |
|---|---|---|
| `scoria-sup` | User; no graphics, Wayland or parsing | The session ends |
| `scoria-worker` | Short-lived, always Capsicum | The reload fails; old configuration stays |
| `scoriad` | User, device descriptors from seatd | Restarted; satellites reconnect |
| Satellites | User; capability mode once `scoria-ui` loads nothing by path | Restarted with backoff |
| `scoria-lock` | User; PAM through a setuid helper | The session stays locked |
| `xwayland-satellite`, providers | User, profile limits | Restarted |
| `scoria-greetd` | root, from `rc(8)`; PAM, sessions, one socket | `rc` restarts it; sessions continue |
| `scoria-greet`, greeter `scoriad` | `_scoriagreet`; restricted session | `scoria-greetd` restarts them |

1. **`scoria-sup`** supervises with `pdfork(2)`, keeping compositor state across restarts. Bound commands run in
   their own process group with per-profile `setrlimit` caps and `cpuset` affinity. It limits the configuration
   directory descriptors to `CAP_LOOKUP | CAP_READ | CAP_FSTAT` for the worker.
2. **`scoriad`** owns the window tree, workspaces, shortcuts, input devices and hotplug. Protocols, by the step
   that brings them (§15):

   | Group | Protocols |
   |---|---|
   | Core | `wl_compositor`, `wl_shm`, `wl_seat`, `wl_data_device`, `xdg_shell` [M-D.1]; decoration, activation, dialog, cursor shape, toplevel icon [M-D.2]; `zwp_text_input_v3` [M-D.6] |
   | Games and input | pointer constraints, relative pointer, shortcuts inhibit (with reserved chords), idle inhibit, content type, pointer gestures [M-D.2]; pointer warp once stable [M-D.3]; tablet [M-D.6] |
   | Frame timing | `wp_presentation` [M-D.1]; `wp_fifo_manager_v1`, `wp_commit_timing_manager_v1` [M-D.2] |
   | Desktop and security | layer shell [M-D.2]; foreign toplevel list, workspaces, session lock, idle notify, image capture source and copy capture [M-D.3]; data control, security context, input method, virtual keyboard [M-D.6] |
   | Graphics | viewporter, single pixel buffer, fractional scale, alpha modifier [M-D.2]; linux-dmabuf, syncobj (only with kernel support) [M-D.3]; tearing control (only with atomic asynchronous flips) [M-D.4]; color management [M-D.6] |
   | X11 | Rootless Xwayland through `xwayland-satellite`, so `scoriad` has no X11 window manager [M-D.3] |

3. **`scoria-bar`** is a layer-shell surface and widget host with the quick-settings popup. Collectors read the
   kernel directly: `kern.cp_time`, `vm.stats.vm.*`; `hw.acpi.battery.*` (devd `ACPI` `ACAD`/`CMBAT` notices);
   link state from `getifaddrs(3)` `AF_LINK` entries with a `PF_ROUTE` socket in kqueue; `mixer(3)`.
4. **`scoria-launch`** indexes `.desktop` files, `$PATH` and aliases, ranked by frecency, and is the command
   palette: every bindable action is listed with its keybinding.
5. **`scoria-notify`** shows notifications and volume or brightness displays under focus profiles (`normal`,
   `dnd`, `game`, `stream`). Under `game` and `stream` they are held, stripped or moved to another output, and
   never take keyboard focus.
6. **`scoria-lock`** uses `ext-session-lock-v1`: no frame leaks while locked, and a crashed locker leaves a solid
   fill until restarted. Idle locking uses `ext-idle-notify-v1`. `pam_unix` cannot read `/etc/master.passwd`
   unprivileged, so its policy uses `unix-selfauth-helper` through `pam_exec`, as FreeBSD's `swaylock` port does.
7. **`scoria-obs`** controls OBS over its WebSocket protocol. No OBS plugin can be written here, since OBS's
   plugin interface is GPL (§14).
8. **`scoria-dbus-bridge`** (opt-in) serves notifications, tray, portals, global shortcuts and AT-SPI.
9. **`scoria-greetd`** and **`scoria-greet`** are the login path (§4.3).

Scoria has no installer of its own: it is an option of the [installer](../system/installer.md).

### 4.3 Login

1. `scoria-greetd` (`scoria_greetd_enable`) starts the greeter `scoriad` (devices from seatd; one output
   layout, no bus, no `exec` bindings, no other clients) and `scoria-greet` as `_scoriagreet`, over a socket
   pair. The greeter shares the lock screen's look, never sets a mode, and uses hold-to-confirm for power.
2. The greeter sends name and password; `scoria-greetd` runs PAM as root (`pam.d/scoria-greet`: `auth` and
   `account` from `system`, `session` with `pam_xdg`), so the greeter needs no setuid helper.
3. It stops the greeter, then forks the session: `setusercontext(LOGIN_SETALL)`, `XDG_RUNTIME_DIR` from
   `pam_xdg`, `scoria-sup`. It holds the PAM session open for the session's life and starts the greeter again
   afterwards.
4. **Automatic login** happens only once per boot after the loader unlocked the root disk
   (`abyss.boot.unlocked_root=1`) and `greet.ucl` names an owner, with a policy of `account` and `session` only
   (`scoria-greet-autologin`).
5. **One password.** `scoriactl account password` sends old and new to `scoria-greetd`, accepted only from the
   owner's session (`LOCAL_PEERCRED`); it verifies with PAM, changes it and runs `geli setkey` on each boot
   provider, restoring the password if re-keying fails.

## 5. Configuration

No component parses its own file. `scoria-sup` owns `~/.config/scoria/config.ucl`, falling back to
`/usr/local/etc/scoria/config.ucl`.

1. **Watch** the directory and files with `EVFILT_VNODE` (`NOTE_WRITE | NOTE_RENAME | NOTE_DELETE`), which
   catches atomic saves.
2. **Parse in a sandbox.** `scoria-worker` enters `cap_enter(2)` and validates the whole tree against the
   schema. libucl's `.include` opens absolute paths, so the worker registers its own, resolving with
   `openat(2)`. A failure leaves the running configuration and shows file, line and key.
3. **Seal and distribute.** The snapshot goes to sealable memory (`memfd_create(MFD_ALLOW_SEALING)` or
   `shm_open2(SHM_ANON, …, SHM_ALLOW_SEALING)`; plain `SHM_ANON` cannot be sealed), sealed
   (`F_SEAL_WRITE | F_SEAL_GROW | F_SEAL_SHRINK | F_SEAL_SEAL`), limited to `CAP_MMAP_R | CAP_FSTAT` and sent
   over `SCM_RIGHTS` in two phases: each component applies it in trial and answers within 500 ms; all OK
   commits, else abort.

```ucl
theme {
    font = "JetBrains Mono:size=11";
    gaps_inner = 8; gaps_outer = 12; border_width = 2;
    palette { bg0 = "#181a1f"; fg0 = "#d8dee9"; cyan = "#88c0d0"; red = "#bf616a"; }
    roles   { surface = "bg0"; on_surface = "fg0"; accent = "cyan"; urgent = "red"; }
}
compositor {
    layout = "scroll";            # scroll | master_stack | bsp | monocle
    focus_follows_mouse = true;   # suspended under a pointer constraint
    vrr = "game";                 # off | on | game
    tearing = "if_requested";     # never | if_requested
    direct_scanout = true;
}
input { keyboard { layout = "us"; repeat_rate = 35; repeat_delay = 250; }
        pointer  { accel_profile = "flat"; speed = 0.0; } }
binds {
    "Mod4+Return" = "exec foot";          "Mod4+d"     = "launcher toggle";
    "Mod4+Shift+q" = "window close";      "Mod4+Space" = "palette toggle";
    "Mod4+h" = "focus left";              "Mod4+Tab"   = "overview toggle";
    "Mod4+z" = "layout undo";             "XF86AudioRaiseVolume" = "audio volume +5%";
}
reserved_binds { "Mod4+Escape" = "input release"; "Mod4+F9" = "obs scene next"; "Mod4+F10" = "mic toggle"; }
bar {
    position = "top"; height = 28;
    left   { workspaces {} mode_indicator {} }
    center { label { bind = "window.title"; } }
    right  { meter { bind = "audio.volume"; } label { bind = "net.link"; }
             meter { bind = "acpi.battery"; } label { bind = "clock"; format = "%H:%M"; } }
}
```

## 6. Rendering

### 6.1 Display paths

`scoriad` uses only the [DRM interface](../graphics/overview.md) as FreeBSD exposes it, probes every feature at
run time (`drmGetCap()`, plane properties, test-only commits), and prints the result with `scoriad --probe`
(expected tables per machine in `tests/desk/`).

| Machine | Display driver | Vulkan driver |
|---|---|---|
| Headless, nested | none | lavapipe |
| Firmware framebuffers | `gop-kms` | lavapipe, copied to a dumb buffer |
| QEMU | `virtio-gpu` 2D / 3D | lavapipe / Venus |
| Orange Pi 6 Plus | Sky1 display | panvk |
| X870E, Z690-A | RDNA2 | RADV |

- **Hardware path:** atomic commits; scanout buffers from GBM, imported with
  `VK_EXT_external_memory_dma_buf` and `VK_EXT_image_drm_format_modifier`.
- **Software path:** with no render device, lavapipe renders into a host-visible image and damaged rectangles
  are copied to a dumb buffer: the only path that copies.
- **Direct scanout:** a fullscreen opaque client dma-buf with a usable modifier goes onto a primary or overlay
  plane (libliftoff picks by test commits). The cursor uses a cursor plane.
- **Output identity** from libdisplay-info (serial, VRR range, HDR metadata).
- **Client buffers:** dma-bufs become `VkImage`s without copy; `wl_shm` goes through a staging ring.

### 6.2 Frames, synchronization, damage

- Dynamic rendering (Vulkan 1.3): no render passes to rebuild.
- Explicit synchronization maps syncobj to timeline semaphores with `DRM_IOCTL_SYNCOBJ_EVENTFD` for kqueue
  wakeups; offered only after `DRM_CAP_SYNCOBJ_TIMELINE` and a trial eventfd succeed.
  `compositor.explicit_sync = false` overrides.
- Tearing needs `DRM_CAP_ATOMIC_ASYNC_PAGE_FLIP`.
- Damage is tracked with buffer age in Scoria's own scanout ring. With no damage the loop sleeps in `kevent()`.
  Dirty rectangles go to `FB_DAMAGE_CLIPS`; blurred surfaces widen damage by the radius.
- One bindless signed-distance-field shader draws borders, corners, shadows and dual-Kawase blur.
- Text: fontconfig, FreeType, HarfBuzz glyph atlases. Subpixel only for opaque untransformed integer-scale text.

## 7. IPC and `scoriactl`

- A control message fits one `SOCK_SEQPACKET` record, capped at 4 KiB inline; larger goes as sealed shared
  memory.
- **Record boundaries need `MSG_EOR`.** FreeBSD joins consecutive sends into one record unless each has
  `MSG_EOR`. Every sender sets it, no receiver assumes one record per `recv`, and a short or long decode closes
  the connection. devd's records are split on newlines the same way.
- Peers are checked with `LOCAL_PEERCRED` for the same user. A declared role (`satellite`, `provider`, `ctl`,
  `plugin`), verified by process ID for supervised processes, has an allowlist of messages.
- Message types are defined once and generated into encoders and decoders over `lib/cbor`; unknown map keys are
  ignored; a lagging subscriber is dropped with `lagged`.

| Command | Does |
|---|---|
| `state --json` | Window tree, outputs, workspaces |
| `reload` | Validate, then apply atomically |
| `dispatch <action>`, `dispatch --list` | Run or list actions |
| `subscribe <event>` | `window_focus`, `workspace_change`, `output_hotplug`, `profile_change`, `capture_start`, `capture_stop` |
| `try <file\\|key=value> [--revert-after 15s]` | Apply and revert unless confirmed |
| `set`, `get` | One key; bindings, outputs, input go through `try` |
| `undo`, `redo` | Layout history |
| `theme set`, `commit`, `discard` | Live theme changes |
| `publish <key> <json>` | A provider's data |
| `keys`, `hud toggle`, `rules test`, `debug hitmap`, `showcase` | Cheat sheet, frame timing, rule explanation, hit regions, screenshot mode |

## 8. Interaction

Rules from 1978–1997 interface research are requirements and are tested (§8.5).

### 8.1 The canon

| Principle | In Scoria |
|---|---|
| Fitts's law | Edges and corners are infinite targets; hit regions never smaller than they look |
| Hick–Hyman | Launcher ranks by frecency and preselects; menus short and grouped |
| Steering law | No cascading submenus; radial or flat searchable lists |
| Marking menus | The action wheel (§9.1) |
| Response limits (0.1 s, 1 s, 10 s; Doherty's 400 ms) | Feedback within a frame; progress past 1 s; capped animations |
| Keystroke-level model | Keystroke budgets tested |
| Direct manipulation | Drags preview drops; every layout operation undoable |
| Apple's guidelines (stability, forgiveness) | Windows do not move unless the user moved them |
| Universal commands (Xerox Star) | One verb vocabulary for bindings, `dispatch`, palette, menus |
| CUA keyboard completeness | Every pointer action has a binding and a verb |
| Tiled vs overlapping | Tiling by default; floating and monocle first-class; fixed-size content never tiled |
| Rooms | Named workspaces, each with its layout |
| Mode errors | Held quasimodes over latched modes |
| Norman's mapping | `Mod+h/j/k/l` and arrows move as pressed everywhere |
| Discoverability | A visible launcher target top-left; holding Mod 600 ms shows a cheat sheet (never under Game Focus) |

### 8.2 Floors

Enforced by `scoriad` and the validator; themes, rules and plugins can only raise them (showcase mode excepted).

1. **Edges are infinite.** An edge-anchored layer surface receives input up to the edge pixel (always for
   satellites; `edge_hit = true` for others). Between outputs an 8 px resistance.
2. **Corners are prime.** Top-left click launches, optional push opens overview; top-right quick settings;
   bottom corners are the user's. No dwell for clicks; hover needs a threshold and is off under Game Focus.
3. **Focus is never stolen.** Activation needs an `xdg-activation-v1` token tied to recent input, else an urgency
   hint. With a fullscreen or constrained client, nothing takes the keyboard unless asked. Reserved chords
   (`Mod4+Escape` built in) cannot be inhibited.
4. **Animations never delay input.** Layout changes are atomic; animation is render-side interpolation, springs
   retargetable, skipped on auto-repeat, at most 400 ms, off under `reduced_motion`.
5. **Feedback within one frame** for every binding, including ones that do nothing.
6. **Three ways to every action:** binding, IPC verb, visible path. Tooltips within 500 ms.
7. **Forgiveness.** Undo ring (`Mod4+z`); risky changes revert after 15 s; irreversible actions use
   hold-to-confirm (600 ms), not dialogs. `window close` asks; `window kill` sends `SIGKILL`.
8. **Perceived stability.** New windows never move untouched ones (except BSP and master-stack, previewed);
   hotplug restores workspaces by EDID serial; a game's resolution change is emulated by scaling.
9. **Modes are visible** (indicator, border colour, cursor); `Escape` leaves, as does 10 s idle.
10. **Legibility.** Text below 4.5:1 contrast and focus indicators below 3:1 or thinner than a pixel are
    rejected; `contrast_guard` raises translucent opacity instead.
11. **Privacy status is always visible** on a reserved layer.
12. **Desktop density:** bars 24–28 px at 1×, labeled menus.

### 8.3 Latency budget

| Path | Added latency |
|---|---|
| Fullscreen game, direct scanout, tearing | about zero |
| Fullscreen game, direct scanout, VRR | ≤ 1 ms |
| Composited window | ≤ 1 refresh; composition starts late, deadline predicted from GPU timestamps |
| Cursor | the cursor plane, at input rate |

Input is handled when `kevent()` returns it. Each output has its own frame clock. The event loop and render
thread may run at real-time priority through `mac_priority(4)`.

### 8.4 Input devices and gestures

Two-finger scroll and pinch pass to clients; three-finger horizontal swipe switches workspaces or columns 1:1;
three-finger vertical toggles the overview; tap and two-finger click are libinput's. No edge swipes, drawn
gestures or gesture-only actions. Game controllers (`hgame`, `xb360gp`, `ps4dshock` evdev nodes, a
`devfs.rules` snippet) are game input first and may drive launcher, overview and wheel.

### 8.5 Validation

Hit-map test (edges and corners reach the pixel; resize margins 8 px outside borders); keystroke budgets (any of
50 common programs in ≤ 4 keystrokes plus Enter; send window to workspace in one chord; any action in ≤ 5);
photodiode input-to-photon rig against §8.3; heuristic review against §8.2.

## 9. The three facets

### 9.1 Gamer

**Game Focus** is entered on `wp_content_type` `game`, a matching rule (`steam_app_*`, `*.exe`), or fullscreen
with a pointer constraint. While active on an output: direct scanout preferred, blur, shadows, corner masks and
post shaders suspended; VRR and tearing per policy; notifications held or moved without focus; hot corners off
and focus-follows-mouse suspended; the launch profile applies affinity and priority; idle lock inhibited while
the game inhibits idle or controller input is recent.

**Frame-timing display:** commit interval, frame graph, presentation latency, scanout path and why not direct,
VRR range and rate, tearing. **Action wheel:** a radial menu on a held chord, drawn on the overlay layer,
taking no keyboard focus.

```ucl
profiles { game { vrr = "on"; notifications = "hold"; effects = "suspend"; cpuset = "2-15"; } }
rules = [ { match { app_id = "steam_app_*"; } profile = "game"; },
          { match { app_id = "org.prismlauncher.*"; } profile = "game"; tearing = "never"; }, ]
```

### 9.2 Ricer

- Design tokens: palette, semantic roles (`surface`, `surface_variant`, `on_surface`, `accent`, `on_accent`,
  `urgent`, `warning`, `success`, `border_focused`, `border_unfocused`, `shadow`, `scrim`), per-component
  overrides. Contrast is checked on resolved roles.
- Palettes from the wallpaper (HCT or k-means), decoded in the worker, which returns only colours.
- Logic-less templates export tokens to allowlisted programs; reload hooks only from the user's configuration.
- Live editing with `theme set` and `commit`.
- Named animation curves per event, under floor 4.
- User GLSL shaders (per window, per output, wallpaper) with a GPU-time budget; an overrunning one is disabled.
- Declarative widget trees (`box`, `label`, `icon`, `graph`, `meter`, `image`, `slider`, `button`, `list`,
  `text_input`, `workspaces`, `mode_indicator`, `tray`) with data from collectors, events and provider
  processes. No scripting language in the compositor.
- Theme bundles (`.scoria-theme`) hold data only: no executables, links, hooks, providers, bindings or profiles.
- Showcase mode hides personal data, captures, and restores.

### 9.3 Streamer

Capture (`ext-image-capture-source-v1`, `ext-image-copy-capture-v1`) hands dma-bufs of outputs, windows,
workspaces and stages to clients. While capturing, `scoriad` renders a display pass and a capture pass from one
scene; night light and gamma apply to display only; a scanned-out game stays on its plane.

| `capture =` | Display | Capture | Default for |
|---|---|---|---|
| `allow` | shown | shown | ordinary windows, frame display |
| `redact` | shown | fill or blur with app icon | password managers, clipboard history, launcher history |
| `exclude` | shown | absent | lock, notifications under `stream` |
| `display_only` | shown | absent | private chat, dashboards, alert previews |
| `capture_only` | absent | shown | webcam frame, input visualizer, break card |

**Stages** are virtual outputs with a fixed mode that are also workspaces; the streamer captures a stage, and it
can be monitored as a `display_only` window. The **`stream` profile** starts with any capture or on
`scoria-obs`'s report: notifications held or contentless, clipboard history paused, a red capture indicator.

**Audio:** OSS has no per-stream routing, so a `virtual_oss(8)` topology (mic, game, desktop, music, mix) with
per-profile bus devices, the bar's mixer and a reserved mute binding. It needs `cuse` or
[sound](../devices/audio.md)'s native taps.

```ucl
stream { auto_profile = true;
         stages { main { mode = "1920x1080@60"; workspace = "stage"; monitor_on = "DP-2"; } } }
rules = [ { match { app_id = "org.keepassxc.KeePassXC"; } capture = "redact"; },
          { match { app_id = "chatterino"; } capture = "display_only"; }, ]
```

## 10. Current conventions: adopt, adapt, reject

| Adopted | Why |
|---|---|
| Scrollable tiling (`scroll`, default), as PaperWM and niri | Opening a window never resizes others |
| Zoomed overview, keyboard driven | Recognition over recall |
| Named per-output workspaces, scratchpads | Working sets |
| Command palette showing keybindings | Teaches accelerators |
| Tabs and groups in a tile | Content that does not fit |
| Interruptible spring animation | Feedback, not delay |
| Notification center with focus profiles; privacy indicators | No focus theft; visible status |
| Wallpaper palettes; HDR, color management, VRR, fractional scale, tearing | Expression and games, each probed |
| Clipboard history (skips password hints, redacted from capture) | Forgiveness |
| Session restore by `app_id`; pinned floating windows; night light; magnifier, sticky keys, reduced motion, high contrast | Stability, legibility |

| Adapted | Form |
|---|---|
| Floating bars | Hit region reaches the edge |
| Rounded corners | Hit zones extend under; resize margins outside the border |
| Hot corners | Pressure or velocity barrier; off in Game Focus |
| Auto-hide bars | Reveal on edge push; privacy and mode indicators never hide |
| Icon-only bars | Tooltips; hold Mod for labels |
| Blur | `contrast_guard`; suspended in Game Focus |
| Quick settings | Dense labeled menu |
| Gestures | Common set, each with binding and verb |
| Window swallowing | Opt-in per rule; terminal returns in place |

| Rejected | Why |
|---|---|
| Touch padding, hamburger menus, app grids, edge swipes, gesture-only actions, unlabeled tiles | Density, discoverability, pointing efficiency |
| Focus-stealing dialogs | Locus of control |
| Animations that delay input or cannot be disabled | Doherty threshold |
| Unindicated latched modes; focus shown only by tint | Mode errors; focus floor |
| Real mode sets on request | The screen blanks on every switch |
| Confirmation dialogs as safety net | Undo and hold-to-confirm instead |
| Executable themes | Supply-chain risk |

## 11. Kernel needs

The kernel already has: rtld, TLS, umtx; kqueue with `PROCDESC`, `eventfd`; UNIX sockets with `SEQPACKET`,
`SCM_RIGHTS`, `LOCAL_PEERCRED`; sealed `memfd_create`/`shm_open2`; `pdfork`; Capsicum; `setrlimit`, `cpuset`,
`rtprio`; devd; PAM, evdev, `vt` switching; `PF_ROUTE`; DRM with atomic commits, dumb buffers, syncobj timelines
and `SYNCOBJ_EVENTFD`; `sound(4)`.

To check against FreeBSD: `SOCK_SEQPACKET` record joining and `net.local.seqpacket.*`; devd strings for DRM and
input hotplug; cursor and overlay planes and `IN_FORMATS` per driver.

| Missing | Used by |
|---|---|
| Atomic asynchronous flips (`DRM_CAP_ATOMIC_ASYNC_PAGE_FLIP` answers 0) | Tearing |
| Variable refresh, `FB_DAMAGE_CLIPS`, HDR metadata, `Colorspace`, `max bpc` | Game Focus, damage, HDR |
| MAC framework with `mac_priority` | Unprivileged real-time render thread |
| `cuse` (or audio's native taps) | `virtual_oss` for stream audio |
| Game-controller drivers | Games, controller navigation |
| ACPI sleep, buttons, lid | Power keys, lid |
| Battery and AC adapter drivers (`hw.acpi.battery.*` is a stub; see [deviations](../overview/deviations.md)) | Bar |

## 12. Testing and performance

- **Host:** `lib/cbor`, `lib/tiling`, `lib/contrast`; fuzzed decoders and handlers.
- **Headless:** scripted sessions on lavapipe with pixel comparison (lavapipe cannot exercise modifiers, planes or
  syncobjs; those need Venus or hardware).
- **Differential:** every suite on AbyssBSD and on FreeBSD in the same VM from the same package; differences in
  `tests/desk/known-differences.txt` with reason.
- **QEMU tier:** `cargo xtask test --tier desktop` boots an image with the package and drives it from serial.
- **Performance:** component `desk`, within 2% of the same package on FreeBSD (bhyve headless; metal with
  `drm-kmod`). Without a FreeBSD driver (panvk) results do not gate. Benchmarks: `desk.frame` (1, 8, 32 windows,
  with and without blur), `desk.latency`, `desk.flip`, `desk.ipc`, `desk.startup`, `desk.capture`.

## 13. Hardware

amd64: X870E and Z690-A (RDNA2); desktop runs on the Z690-A boot from USB and never write its drives. arm64:
Orange Pi 6 Plus (Sky1 display, `panthor`), once `desk/` builds there. NVIDIA does not gate. rv64 waits for the
board's graphics and a userland target.

## 14. Open questions

1. Whether `xwayland-satellite` passes pointer constraints, relative motion, fullscreen and emulated modes well
   enough for Wine titles and builds on FreeBSD; if not, a Rust X11 window manager in `scoriad`.
2. The aarch64 `std` target: native build with `lang/rust`, or an AbyssBSD userland target first.
3. Whether to read controllers for idle detection.
4. `cuse` or native taps for stream audio.
5. Whether media carry the package as a distribution set.
6. A ten-foot session type (conflicts with floor 12).
7. Edge hits for other layer-shell clients: opt-in, or an upstream extension.
8. OBS: a third-party source speaking image-copy-capture, an upstream request, or the screencast portal; control
   by WebSocket only if its specification is usable without GPL sources. Or replace OBS with a native
   `scoria-cast` taking the capture pass and audio buses: scenes (stages), Vulkan Video encode (SVT-AV1 or
   OpenH264 fallback; x264/x265 are GPL), libopus and ffmpeg's AAC, libavformat from an LGPL build only
   (FreeBSD's packaged ffmpeg may be GPL-configured), fragmented MP4, Matroska, RTMP(S), later SRT and WHIP,
   replay buffer, one capture and audio clock.
9. Capture cost at 1080p60 and 1440p60 with a game on a plane.
10. Re-keying the disk on any `passwd` change (a PAM module).

## 15. Phasing

| Step | Work | Needs | Exit |
|---|---|---|---|
| M-D.0 | Dependency rule in `check`, inventory, generators, aarch64 answer | — | Generators' `--check` and layout tests pass |
| M-D.1 | Headless: loop, devd, probe, renderer on lavapipe, core protocols, layouts, undo | — | Headless suite passes as on FreeBSD or is listed; `desk` within 2% in bhyve |
| M-D.2 | `gop-kms`, libseat, libinput, VT switching, cursor plane, floors 1–5, game and timing protocols, layer shell, Xwayland spike | firmware framebuffer KMS, `mac_priority` | A tiled session with real input in QEMU and on both framebuffers |
| M-D.3 | dma-buf, explicit sync, direct scanout; `scoria-sup`, bus, `scoriactl`, worker, `ui`, bar, launcher, notifier, locker, overview, capture, stream profile | virtio-gpu, Venus | A full session: terminal, browser, X11 program, live configuration, redacted and display-only capture |
| M-D.4 | Planes on metal, VRR, tearing, Game Focus, frame display, wheel, controllers, latency rig | native drivers, async flips, VRR, controller drivers | `desk` within 2% with `drm-kmod`; §8.3 holds |
| M-D.5 | Greeter and installer option | loader, ZFS, GELI | Installed disk boots to a Scoria session |
| M-D.6 | OBS or `scoria-cast`, stages, audio, palettes, templates, shaders, bundles, showcase, input methods, color management, clipboard, tablets, accessibility, restore, bridge | `cuse` or taps | A 1080p60 stage stream with per-program audio |
