# Boot splash and boot time

Status: designed, not built

What the screen shows from the firmware's logo to the login, with the boot's stages shown as icons that light
in turn, and the work that keeps the boot short: a timeline from power-on, budgets per stage and the known
places where boots wait.

## 1. Overview

**One picture, drawn once by the loader and kept alive until the login, that never makes the boot wait.** The
loader decodes the theme, converts it to the framebuffer's pixel format and scale, and draws the first frame
before it reads the kernel. It hands the prepared sprites to the kernel. A low-priority kernel thread animates
them as the boot reports stages through a typed event; nothing in the boot waits for a frame. The switches are
FreeBSD's (`boot_mute`, `boot -m`, `splash`). Serial output is untouched unless FreeBSD's rule mutes it. A
splash shows the boot's length and does not hide it, so measuring and shortening the boot is half the design.

### 1.1 What exists

- The loader prints a few `loader:` lines, finds the GOP (Graphics Output Protocol) framebuffer, maps it
  write-combining and passes it in `bootproto::Framebuffer`. It never sets a mode.
- The kernel draws text from the start (`drivers/gpu/firmware/fb-console`, 8×16 cells) until `vt` takes over.
- `kern.boottrace` exists, off. `-m` becomes `boot_mute` in the loader, and nothing acts on it. There is no
  `TSLOG` and nothing reads the ACPI FPDT (Firmware Performance Data Table).
- Boot time is measured by the `boot` performance component: handoff to `login:` on the serial console, and
  `rc` alone. Nothing measures firmware or loader time.

### 1.2 Goals

- One continuous picture: no mode set, blank or text flash between the firmware's logo and the login. First
  frame within 50 ms of the loader starting.
- A row of icons, one per stage, lit as each completes (cross-fade, glow, the active one breathing), over a thin
  progress line calibrated by the previous boot.
- Free: the splash never delays the boot and costs under 1% of the `boot` component.
- `boot_mute`, `-m`, `splash`, `shutdown_splash`, `kern.consmute` and `kern.vt.splash_cpu*` behave as on
  FreeBSD.
- Safe: a panic, `ddb`, a fatal trap or a keypress gives back text.
- A shorter boot, with budgets per stage on each reference machine.

Not goals: a boot menu (the loader design in [installer.md](installer.md) covers it); changes to FreeBSD's
userland (`rc` stays unmodified); native display drivers (the splash runs on GOP and a KMS driver, kernel mode
setting, adopts it without a mode set); a boot chime; a graphical passphrase prompt.

The look is AbyssBSD's own. The BeOS boot screen is the inspiration for icons lit in turn, not a source of art
or layout.

## 2. FreeBSD's behaviour

| Item | Behaviour |
|---|---|
| `boot_mute` / `boot -m` | Sets `RB_MUTE`; the kernel sets `cn_mute` (`kern.consmute`), which drops output on every console, serial included, unless `RB_VERBOSE` or `RB_ASKNAME` is set |
| `splash`, `shutdown_splash` | PNG images the loader draws and passes as `MODINFOMD_SPLASH` and `MODINFOMD_SHTDWNSPLASH`; default `/boot/images/freebsd-logo-rev.png` |
| `vt` | With `RB_MUTE` draws the splash at attach (`VDF_SPLASH`) and redraws text when a terminal is opened (`getty` on `ttyv0`), the console is read, or the debugger entered. Shutdown image at `reboot` |
| `kern.vt.splash_cpu` | One logo per CPU along the top for `kern.vt.splash_cpu_duration` seconds, three styles |
| `TSLOG` | The loader logs timestamped events passed as the `TSLOG data` preload; `kern_tslog.c` adds its own (`TSENTER`, `TSEXIT`, `TSWAIT`, `TSHOLD`, …) and exports `kern.tslog`, `kern.tslog_user` |

FreeBSD has a still picture and no stages. AbyssBSD adds stages and motion behind the same switches and keeps
the still behaviour when `splash` names a plain PNG. Sources: `sys/dev/vt/vt_core.c`, `vt_cpulogos.c`,
`sys/kern/kern_cons.c`, `stand/common/gfx_fb.c`, `sys/kern/kern_tslog.c`, `stand/common/tslog.c`.

## 3. Stages and events

### 3.1 Stages

Each is a real wait a user could see and ends at an event the kernel already has.

| # | Stage | Starts | Ends |
|---|---|---|---|
| 1 | Firmware | power-on (FPDT) | the loader's first frame |
| 2 | Loader | loader entry | `ExitBootServices` |
| 3 | Kernel | handoff | CPUs started, timers and memory up (`smp::start_cpus` returns) |
| 4 | Devices | `devices::init` | no attach in flight, no hold outstanding |
| 5 | Storage | root mount begins | root mounted (with `fsck`, when `rc`'s `fsck` exits clean) |
| 6 | Services | `init` runs | `rc` exits |
| 7 | Ready | | the first `getty` opens a `ttyv`, or a DRM (Direct Rendering Manager) master takes the display |

Network is not a stage: it overlaps Services and Ready, and `dhclient` backgrounds. A theme may add a status
glyph.

### 3.2 The event

```rust
#[non_exhaustive]
pub enum Stage { Firmware, Loader, Kernel, Devices, Storage, Services, Ready }

/// Monotonic: a stage never un-completes.
pub enum BootEvent {
    Begin(Stage),
    Done(Stage),
    Within { stage: Stage, done: u32, of: u32 },
    Stopped(StopReason), // a person must see: back to text
}
```

`boot::report` is one atomic store into a sequence-numbered word and a wakeup. It takes no lock the boot holds
and never blocks. The same call writes the `TSLOG` mark, so timeline and icons cannot disagree.

Progress inside `rc` comes from FreeBSD's own mechanism: with `kern.boottrace.enabled=1`, `rc.subr` runs each
script through `boottrace(8)`, which writes `<script> start` and `<script> done`. The splash turns it on and
counts `done` records against the previous boot's count. This costs one more `fork` and `exec` per script (about
60 on a default install); if that exceeds the splash's budget, Services follows time calibration alone.

## 4. Switches and themes

### 4.1 FreeBSD's knobs

| Knob | Effect |
|---|---|
| `boot_mute="YES"`, `boot -m` | Splash on, and FreeBSD's `cn_mute` rule |
| `boot_verbose`, `-v` | No `cn_mute`: serial stays loud while the screen shows the splash |
| `splash="/boot/images/…"` | Boot image or theme |
| `shutdown_splash` | Shutdown image or theme |
| `kern.consmute` | Unmuting also ends the splash |
| `kern.vt.splash_cpu`, `_style`, `_duration` | CPU logos, drawn by the same compositor |

The loader reads these from the root's `loader.conf` and from `EFI/ABYSS/CMDLINE`.

### 4.2 Themes

`splash` names a PNG (one centred still image) or a theme directory (`/boot/images/abyss/`): a `theme.conf` of
`key=value` lines and PNGs (background colour or image, logo, one icon per stage dim and lit at 1× and 2×, glow,
progress line colours, layout as screen fractions, timings). PNG is used because `splash=` must take it anyway
and a second format would be a second parser.

### 4.3 Defaults

Off in development, QEMU, CI and bhyve (tests read the console). The installer writes `boot_mute="YES"` for
desktop installs and leaves it off for servers. Never on for a machine with no serial port while it is being
brought up.

## 5. Design

### 5.1 Pieces

| Piece | Where | What |
|---|---|---|
| `lib/inflate` | `no_std`, no `unsafe` | RFC 1951 inflate and zlib wrapper; host-tested, fuzzed |
| `lib/png` | `no_std`, no `unsafe` | PNG to premultiplied RGBA8 (8-bit truecolour, alpha, palette, grey), CRC-checked, size-limited |
| `lib/splash` | `no_std`, no `unsafe` | Theme, layout, atlas, compositor, animation: given a time and stage state, writes pixels into a slice |
| `boot/loader-efi` `splash.rs` | loader | Load, decode, scale, convert, first frame, place the atlas in `LoaderData`, pass `SplashInfo` |
| `bootproto::SplashInfo` | | Atlas range, sprite table, layout, animation clock offset, stages done |
| `kernel/src/splash.rs` | kernel | The thread, `boot::report`, screen ownership |

Only the loader parses images. The kernel receives sprites in its pixel format, so a bad theme can only fail the
loader's decode, which falls back to no splash.

### 5.2 Compositor

Layers, back to front: background, logo, icon row, progress line, status glyphs. Motion is opacity, a ±3%
breathing scale and glow opacity, never movement across the screen.

- Never read the framebuffer (write-combining: reads are uncached). Compose in a small scratch buffer and write
  whole lines.
- Redraw only damaged rectangles; a 60 Hz frame is well under 1 MiB of writes.
- Integer premultiplied RGBA8 arithmetic, so the kernel thread needs no FPU state.
- 2× assets at 1440 lines or more.
- GOP has no vertical blank; after a native driver adopts the display, wait for vblank through it.

| Event | Animation (theme sets timings) |
|---|---|
| `Begin` | Icon breathes, 1.2 s period |
| `Done` | Dim to lit cross-fade 180 ms, glow 300 ms |
| `Within` | Progress line eases to the new fraction |
| `Done(Ready)` | Row and logo fade 200 ms, background stays |

Animations overlap; the boot never waits for them.

### 5.3 The kernel thread

`splash` runs at the lowest kernel priority above idle, started after the console in `kmain`. It draws a frame,
then sleeps until the next frame time or a report. 60 Hz while something animates, nothing otherwise; a late
frame is skipped, never slowed. It holds no lock the boot takes. After `Ready` and its fade it frees the atlas
and exits. The loader runs the same compositor between its steps, so animation is continuous across handoff.

### 5.4 Progress calibration

The loader reads the previous boot's stage durations and `rc` script count from the EFI variable
`AbyssBootTimeline` (AbyssBSD's vendor GUID; 7 × u32 ms and a u32 count); the kernel writes this boot's at
`Done(Ready)` through the EFI runtime services. The line targets the elapsed fraction of the expected total,
corrected by `Within` counts, and never moves backward. With no history it follows counts alone.

### 5.5 Screen ownership

```rust
enum Screen { Splash(SplashOwner), Text, Graphics }
```

- `fb-console` draws only in `Text`; under `Splash`, messages go to the message buffer and serial.
- `vt` attaches under `Splash` without drawing (FreeBSD's `VDF_SPLASH`).
- To `Text`: a `ttyv` opened, console read, debugger, a keypress, `kern.consmute=0`, `Stopped`. Fade 200 ms
  except for `Stopped` and the debugger.
- To `Graphics`: a DRM master sets `KD_GRAPHICS`; the last frame stays in scanout so the login window fades in
  from it.
- Panics, `ddb` and fatal traps take `Text` at once, without waiting for the thread.

### 5.6 Shutdown

`shutdown_splash` or the theme's variant: icons dim in reverse as `rc.shutdown`, file system sync and device
stop pass. The thread restarts at `reboot(2)` under `RB_MUTE` and stops drawing before devices detach.

### 5.7 Into the desktop

The firmware-framebuffer display driver keeps the GOP buffer as its first plane without clearing it; the login
window's first frame cross-fades from it and matches the splash's background colour (from a sysctl or the theme
file). Without a desktop, `Ready` is the `ttyv0` `getty`.

### 5.8 Firmware logo

A theme may keep the logo described by the ACPI BGRT (Boot Graphics Resource Table)
(`keep_firmware_logo=YES`): the loader does not paint over that rectangle and the icon row sits below. It is the
default when the BGRT is valid and fits the mode.

## 6. Failure and safety

- A theme that fails to load, decode or fit: no splash, a note in the loader's log, text boot.
- `Stopped` comes from the mountroot prompt, `rc` exiting non-zero (a failed `fsck`), single user,
  `RB_ASKNAME` and a root mount timeout. The message buffer's tail is drawn.
- A stage far past expected (4× the calibrated time and at least 30 s) pulses amber; a key shows text. It does
  not switch by itself.
- The thread never panics on its input, which is the loader-checked atlas, the clock and the stage word.
- `cn_mute` follows FreeBSD exactly: under `boot_mute` without `-v` the serial console is silent.

## 7. Testing

- Host: `lib/inflate` and `lib/png` against PngSuite (licence to confirm before vendoring) and fuzzed;
  `lib/splash` golden frames at both scales and all three pixel layouts.
- QEMU case `splash`, both architectures: `boot_mute="YES" -v`, every `Done` mark in order on serial, QMP
  screendumps at `Done(Devices)` and `Ready` compared by region; a keypress gives text; a forced root mount
  failure shows the prompt; a corrupt theme boots in text; `shutdown -r` checks the reverse marks.
- `perf --suite p6`'s `boot` component with the splash on, for the cost.

## 8. Boot time

### 8.1 Measure from power-on

- FreeBSD's `TSLOG`: the loader passes its buffer in `BootInfo`; the kernel adds `TSENTER`/`TSEXIT` around init
  steps, attaches (in the driver manager), root mount and waits. FreeBSD's flame-chart scripts read it
  unchanged.
- The FPDT: reset end, loader load and start, `ExitBootServices`.
- `xtask boottime`: boot a target, collect `kern.tslog` and the FPDT, write a stage table and flame chart.

### 8.2 Where boots wait

Nothing is tuned before measurement says it matters.

| Wait | Typical | Remedy |
|---|---|---|
| Firmware POST, memory training | 1–30 s | None; the FPDT shows it |
| Firmware mode set | 0.1–1 s | Never set a mode (done) |
| Loader reading the kernel | 10–200 ms | Large contiguous reads |
| PCI enumeration | 10–500 ms | Confirm on hardware |
| Controller resets (NVMe `CAP.TO`, xHCI) | 50–500 ms each | Parallel attach ([driver model](../drivers/model.md)) |
| USB enumeration | 100 ms+ per port | Ports of one hub in parallel; root mount waits for USB only if the root is on USB |
| PS/2 probes | up to 1.7 s | Probe only what ACPI lists |
| Root mount hold | until released | Only the root's chain holds (`root_mount_hold`) |
| Entropy | until seeded | The loader's seed |
| `fsck` after a crash | seconds to minutes | Soft updates journaling |
| `rc` | under 1 s in bhyve | Unmodified; `fork`, `exec` and `rtld` cost is gated by the performance suite |
| Link and DHCP | 1–3 s | `dhclient` backgrounds; no driver waits for link |

### 8.3 Budgets

First estimates for loader start to `Ready` on NVMe, to be replaced by measurement and recorded in
[performance](../dev/performance.md):

| Stage | Budget |
|---|---|
| Loader (splash at most 30 ms of it) | 150 ms |
| Kernel | 150 ms |
| Devices | 500 ms |
| Storage (clean) | 50 ms |
| Services | 1.5 s |
| Loader to `Ready` | under 2.5 s |

The gate stays the component rule: `boot` within 2% of FreeBSD on the same machine.

## 9. Performance

- Loader: decode and first frame within 30 ms for the default theme at 2× (assets under 1 MiB of PNG).
- Kernel: the thread's CPU time under 1% of the `boot` component's kernel time (10 runs each side).
- The FreeBSD comparison runs with the splash off (FreeBSD's still image is a different workload); the splash's
  cost is a separate diagnostic, `boot.splash`.

## 10. Implementation order

1. Measurement: `TSLOG`, FPDT, `xtask boottime`.
2. `boot::Stage` and `boot::report`.
3. `lib/inflate`, `lib/png`.
4. `lib/splash`.
5. Loader: switches, theme, first frame, `SplashInfo`; still image for a plain PNG.
6. Kernel: thread, `Screen`, `cn_mute`, `VDF_SPLASH`, keypress and `Stopped`, the QEMU case.
7. Calibration and `rc` progress.
8. Shutdown, BGRT logo, CPU logos.
9. Boot-time work from the measurements.
10. Vblank and the desktop handover.

The default theme's artwork (logo, seven icons in two states at two scales) is original, BSD-licensed, SVG
sources in the tree with PNGs built by `xtask`.

## 11. Open

- Deferred: passphrase prompt in the splash, boot chime, multiple displays, suspend and resume animations.
- Default on for desktop installs or opt-in everywhere (design: on for desktop).
- Whether to keep FreeBSD's muting of serial exactly (design: yes) or add an AbyssBSD knob.
- Seven stages or five (the theme chooses how many icons; `Stage` is fixed).
- Whether per-script progress is worth its cost.
- The calibration data as an EFI variable (survives a read-only EFI partition) or a file there.
