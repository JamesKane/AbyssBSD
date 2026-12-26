# The Sway desktop

Status: partly built. Package, medium and installer work in QEMU on x86_64 and aarch64. No machine with a graphics card
has run it, and it is not compared with stock on one.

The second desktop of Release 2 ([roadmap](../overview/roadmap.md) §2.3): Sway, a tiling Wayland compositor, from FreeBSD's
packages, with configuration files kept here. We change none of the programs. The same package runs on stock FreeBSD with
`drm-kmod`, which is how a fault is told apart: what fails there too is not ours.

Package facts are of FreeBSD's `quarterly` repository for 15, amd64 and aarch64.

## 1. What must work

A new user logs in and has a terminal, a browser, a bar, a launcher, notifications, a screen lock, screenshots, and
recording with sound, accelerated on the X870E (roadmap §2.4). The installer offers it, and installs it without a network.

Not part of it: a login manager, a file manager, a settings program, a theme engine, screen sharing in a browser (it needs
PipeWire and a portal), and Wi-Fi and Bluetooth controls.

## 2. The programs

| Need | Program | Version | Licence |
|---|---|---|---|
| Compositor, wallpaper | `sway`, `swaybg` | 1.12, 1.2.2 | MIT |
| X11 programs | `xwayland` | 24.1 | MIT |
| Terminal | `foot` | 1.28 | MIT |
| Browser | `firefox` | 162 | MPL |
| Bar | `waybar` | 0.15 | MIT |
| Launcher | `fuzzel` | 1.15 | MIT |
| Notifications | `mako` | 1.11 | MIT |
| Lock, idle | `swaylock`, `swayidle` | 1.8, 1.9 | MIT |
| Screenshot | `grim`, `slurp`, `wl-clipboard` | 1.5, 1.6, 2.3 | MIT, GPL (`wl-clipboard`) |
| Recording | `wf-recorder`, with `pulseaudio` | 0.6, 17 | MIT, LGPL |
| Seat | `seatd` | 0.9 | MIT |
| Drawing | `mesa-dri`, `mesa-libs` | 26.2 | MIT |
| Fonts, icons | `dejavu`, `font-awesome`, `adwaita-icon-theme` | | free |

All are built for both architectures. GPL programs are installed as FreeBSD's packages and never read.

`mako` rather than `swaync`: it needs 46 packages against 156, and the exit asks for notifications, not a panel of them.

**Size on the medium.** Much is there for Otorongo already (Mesa, LLVM, GTK, wlroots). What is new on amd64:

| Part | Packages | To download |
|---|---|---|
| The desktop without browser and recorder | 81 | 48 MiB |
| `wf-recorder`, with FFmpeg and what that needs (GCC's runtime package among it) | 43 | 211 MiB |
| `firefox`, after that | 5 | 90 MiB |

Firefox needs FFmpeg too, so leaving out only one of the last two saves less than its line. The medium's packages
grow from about 470 to about 820 MiB. Installed, the desktop takes about 4.5 GiB.

## 3. Our package

`AbyssBSD-sway` holds configuration and scripts, depends on the packages of §2, and has no compiled code, so its
files are the same for both architectures. `cargo xtask package` makes it beside the kernel's, and it is in our repository.

| File, below `/usr/local` | Purpose |
|---|---|
| `bin/abyss-sway` | Starts the session (§4) |
| `bin/abyss-sway-shot`, `bin/abyss-sway-record` | Screenshot and recording (§6) |
| `bin/abyss-sway-keyboard` | The console's keyboard layout for Sway (§5) |
| `bin/abyss-sway-status` | The network and the battery for the bar (§5) |
| `etc/profile.d/abyss-sway.sh` | Starts the session at a login on the first console (§4) |
| `share/abyss-sway/` | The configuration of `sway`, `waybar`, `fuzzel`, `mako`, `foot` and `swaylock` |

**Whose configuration counts.** The programs' packages own files such as `etc/xdg/waybar/config.jsonc`, so ours are
elsewhere and named on each command line. A user's own file wins, whole: `~/.config/sway/config`, or
`~/.config/waybar/config.jsonc`, is used instead of ours when it is there. For small changes ours includes
`~/.config/sway/config.d/*` last. Nothing is copied into a home directory, so an upgrade of the package reaches everybody
who changed nothing.

## 4. Login and session

**The user logs in on the console, and Sway starts.** `getty` and `login` ask on `ttyv0` as on any FreeBSD. The account's
shell is `sh`, whose `/etc/profile` reads `/usr/local/etc/profile.d/*.sh`; our file there replaces the shell with
`abyss-sway` when all of this holds:

- `sway_login_enable="YES"` in `rc.conf`, which the installer sets;
- the terminal is `/dev/ttyv0`, and no Wayland or X display is set;
- the user is not root, and is in group `video`.

Any other console, `ssh`, and a system with Otorongo and this package too, are left as they are.

Why not something else:

| Choice | Against it |
|---|---|
| Otorongo's greeter | It logs in one user, for one session type, and brings Otorongo and the Swift runtime to a system that chose neither. When it can offer session types, `share/wayland-sessions/sway.desktop` is there for it |
| `lightdm`, `sddm`, `gdm` | An X server, or Qt or GNOME, only to ask for a password |
| `greetd` | Not in FreeBSD's packages |
| `ly` | Ruled out (roadmap §2.3) |
| Automatic login, then `swaylock` | One user; and until the lock is up the session is open |

The console login needs no daemon and no new code that sees a password. Its price is a text prompt.

`abyss-sway`:

1. reads `~/.profile`, which the replaced shell did not reach;
2. checks `XDG_RUNTIME_DIR`. FreeBSD's `pam_xdg` makes the directory (`/var/run/xdg/<user>`) and sets the variable at login;
3. sets `LIBSEAT_BACKEND=seatd`, `XDG_SESSION_TYPE=wayland` and `XDG_CURRENT_DESKTOP=sway`;
4. runs `sway` under `dbus-run-session`, which `mako` and Firefox need, with its output in `~/.local/state/abyss-sway.log`.

When Sway ends, it stops PulseAudio, which would go on without its runtime directory.

The renderer is left to wlroots where there is a render node. Where there is none the script chooses the processor's
(`WLR_RENDERER=pixman`): wlroots takes the node's name from the card without looking whether it exists, and gives up.

**The shell is replaced, not left waiting.** When Sway ends, the login ends. Nobody who switches consoles away from a locked
screen finds a shell under it. A mistake in the user's configuration does not end Sway: it keeps the lines that it understands and shows a bar about the
others. If Sway ends within ten seconds with an error, the script shows the end of the log and starts
a plain shell, so a session that cannot start does not lock a user out; other consoles always give a shell.

## 5. The configuration

Keys are Sway's defaults, so its manual and every guide hold. Ours adds:

| Key | Does |
|---|---|
| Super-D | `fuzzel` (the default's launcher is not installed) |
| Super-Shift-Escape | Lock now |
| Print; Shift-Print | Screenshot of the screen; of a chosen area |
| Super-Print | Start or stop a recording |
| Volume and mute keys | `pactl`, on the default output |
| Super-Shift-E | Ask, then log out, restart or turn off |

- **Bar:** workspaces, window title, volume, network, processor and memory, battery if there is one, clock. FreeBSD's
  `waybar` has no network module, and its battery module shows 0% where there is no battery, so `abyss-sway-status` gives both
  from `route`, `ifconfig` and `sysctl`.
- **Lock:** `swayidle` locks after 10 minutes, and turns the outputs off after 15. A console switch does not lock:
  `swayidle` learns of nothing like it without `logind`. A locked session stays locked across one. `swaylock` runs as the user, and `pam_unix` cannot check a password then; its package brings `unix-selfauth-helper`, a small
  program with root's rights that checks the caller's own password and no other.
- **Restart and shutdown** are `shutdown`, which group `operator` may run. The installer puts the account in it.
- **Keyboard layout:** the console's. `abyss-sway-keyboard` translates `keymap` of `rc.conf` to the names of the X keyboard
  extension (XKB), for each keymap of FreeBSD's. Layouts whose letters are not Latin have the US one beside them, and
  Alt-Shift changes between the two. `XKB_DEFAULT_LAYOUT` or an `input` line in the user's configuration comes first.
- One plain colour as wallpaper, one font, and no artwork of others.

## 6. Screenshots and recordings

- `abyss-sway-shot [area]` runs `grim`, with `slurp` for an area, saves a dated PNG in `~/Pictures`, copies it, and says so.
- `abyss-sway-record` starts `wf-recorder`, or stops the one it started, by its process id. Recordings are in `~/Videos`.
  While one runs, the bar shows it. Every frame is recorded, not only the changed ones, or the picture would end before the
  sound.

`wf-recorder` takes sound from PulseAudio or PipeWire only, not from `/dev/dsp`. PulseAudio is the choice: it plays through
the Open Sound System (OSS) interface, and each of its outputs has a monitor to record from. The session starts it with
Sway, so that Firefox plays through it from the beginning. **A program that opens `/dev/dsp` itself is heard but not
recorded.** The script records without sound, and says so, if PulseAudio does not answer.

## 7. The installer

Sway is one of the desktops the installer offers ([installer](../system/installer.md) §4) when the medium carries it:

- `installer/tools/medium-inputs` fetches FreeBSD's packages that `desktop/sway/packages` lists, with what they need;
- `AbyssBSD-sway` is in the medium's repository of ours, beside the kernel, and `desktops/sway` names it;
- the install sets `seatd_enable=YES` and `sway_login_enable=YES`, and puts the account in the groups `operator` and `video`.

## 8. Tests

| Test | Where |
|---|---|
| `<arch>-installer-sway`: install with Sway, start the disk, log in on `ttyv0` by key events; Sway, the bar and `mako` run; a terminal opens by its key; a screenshot is not one colour; the output goes off and comes on again | QEMU, both architectures |
| Lock: a wrong password is refused, the right one opens; `ttyv0` shows a login after Sway ends | the same case |
| Recording: a tone is played through PulseAudio, and the file's sound is not silence | By hand, QEMU with a sound device, x86_64 |
| A configuration that Sway refuses ends in a shell | By hand, QEMU |
| Every program of §2 by hand, with GPU drawing, two hours of use | X870E, second NVMe, installed from the medium |
| The package on stock FreeBSD with `drm-kmod`; differences are listed here | X870E's stock system |

## 9. Open

1. The X870E and the Sky1 display have not turned an output off and on under this session. It needs wlroots 0.20.3 or later:
   before that, the first commit after an output was off failed on every controller without a gamma table, which ours are.
2. On FreeBSD itself the package is tried in QEMU with an output off the screen only (`WLR_BACKENDS=headless,libinput`),
   as `drm-kmod` has no driver for a virtual card: login, keys, bar, sound, recording, lock and logout work. A
   picture there needs a machine with an AMD or Intel card.
3. FreeBSD's `vt` keeps Alt down after Alt-F1 to the session. After its end the login prompt takes wrong characters and
   then shows no output, and only the first of these ends when Alt is pressed again. Ours forgets Alt.

## 10. Order of work

1. The X870E, installed from the medium onto its second NVMe.
2. The comparison with stock FreeBSD on the same machine.

## 11. Decided by the owner

- The login is on the console (§4).
- Firefox and the recorder are on the medium, about 300 MiB: the exit names a browser and recording, and an install needs no
  network.
- The package is `AbyssBSD-sway`, in our repository. It also installs on FreeBSD.
