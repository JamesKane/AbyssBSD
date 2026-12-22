<!-- SPDX-License-Identifier: BSD-2-Clause -->

# Otorongo user guide

For someone who used Mac OS X 10.2 Jaguar and sits down at Otorongo. It describes what the desktop does **today**,
and says plainly where it does not do what Jaguar did. Program names are the working names in [NAMES.md](NAMES.md)
(Finder, Dock, System Preferences, TextEdit, Terminal, Preview, Activity Monitor), and a rename changes them there.

What is described here was checked against the code and against the real-session smoke tests recorded in
[PHASE6 §9](PHASE6.md) (the "Jaguar user's checklist"). Those smokes run a real session with a virtual display and
virtual input, on Linux and in the FreeBSD jail; **nothing here has been run on real hardware yet** (the metal run is
Phase 7's last stage). Where this guide goes beyond what a smoke shows, it says "not checked in a session".

## Starting a session

The login manager, or you from a console, runs `otorongo-session` ([man page](man/otorongo-session.8)). It starts
`loginwindow`, which starts the WindowServer (the compositor), the session's services, the menu bar, the Dock and the
Finder.

By default you see the **login window**: a panel with the computer's name and the people who can log in. Pick yourself,
type your password, press Return. A wrong password is refused and the window stays; after three refusals it returns to the
list. For development there is `OTO_AUTOLOGIN=1 otorongo-session`, which logs the current user in at once.

**Limits today:** this `loginwindow` runs as the user who started it, so the login window can only log *that* person in;
switching to another account needs a root `loginwindow`, which is not built. **Restart** and **Shut Down** in the login window
and in the system menu end the session and run `shutdown(8)`, which needs the person to be in the group `operator`; for anybody
else the login window comes back.

## The screen

![The desktop](images/desktop.png)

**Menu bar** across the top, with the **system menu** (the panther mark) at the left, the application's menus after it,
and at the right the volume and the clock. **Dock** at the bottom with the **Finder** first. **Desktop** icons from
`~/Desktop`, put by the Finder. Application windows have the Aqua frame, drawn the same for programs written for
Otorongo and for foreign ones (GTK, Qt, X11).

### The menu bar

The bar belongs to the frontmost application. For an Otorongo application its menus appear as it launches. For a GTK or
Qt application (with its menu bar exported) its menus appear in the bar as well, through the `dbus-bridge`; a program that
exports none shows no menus there.

The **system menu** has, in order: About This Computer; Software Update…; System Preferences…, Dock, Location; Recent Items;
Force Quit…; Sleep, Restart…, Shut Down…; Lock Screen; Log Out…. **Not all of it works yet.** Only
**About This Computer**, **System Preferences…**, **Restart…**, **Shut Down…**, **Lock Screen** and **Log Out…** are enabled. The other items are drawn as Jaguar drew them but do
nothing, and appear dimmed. Lock Screen is Otorongo's: Jaguar's menu had none.

- **Force Quit:** the keyboard shortcut ⌥⌘Esc asks the shell to force-quit the frontmost application; the menu item is
  not wired. (Not checked what the shell shows.)
- **The volume** (a speaker) offers steps rather than a slider; **the clock** shows the day and time ("Wed 4:10 PM"). Its
  menu cannot yet be used to change anything.
- **Log Out…**, **Restart…** and **Shut Down…** ask for confirmation, then end the session cleanly.

### The Dock

- **Tiles.** The Finder is first, then the applications you have **kept**, then those running that are not kept, a
  separator, minimised windows, and the Trash. Nothing is kept until you ask: a fresh Dock shows the Finder and what is
  running.
- **Open** an application by clicking its tile. If it is not running, the tile **hops** until the application is up (checked
  in a session).
- **Keep and remove.** Press a tile with the other mouse button, Control-click it, or hold the press; the menu lists its
  windows, then any items the application adds (`applicationDockMenu`), then **Keep In Dock** or **Remove from Dock**,
  **Show In Finder** (the application's bundle, selected in its folder), and **Quit** or **Open**. The Finder cannot quit.
- **Click the Finder** with no Finder window open, and it opens one on your home folder; an application with every
  window minimised brings back the last one minimised.
- **Move a tile** by dragging it; the order is saved and survives a restart of the Dock (test).
- **Minimise** a window (the yellow light, or ⌘M) and it goes to the Dock with a scale effect; click its tile to bring it back.
  The genie effect is an option (see System Preferences below); it is stepped in 8-pixel strips, not smooth.
- **Settings** are in the **Dock** pane of System Preferences: size, magnification, position (bottom, left, right) and the
  minimise effect. A change applies to the running Dock at once. Left and right positions are drawn (checked in a still, with no Jaguar picture to compare).
  **Auto-hide:** with it on the Dock slides off its edge; the pointer at that edge brings it back, and leaving sends it away after a moment. `OTO_REDUCE_EFFECTS=1` makes it instant.

### The Finder

The Finder's windows are the usual browser windows with a toolbar, and its desktop is behind everything.

- **Views** (View menu): **as Icons** ⌘1, **as List** ⌘2, **as Columns** ⌘3. Show All Files ⇧⌘. shows dotted files.
- **Go:** Back ⌘[, Forward ⌘], Enclosing Folder ⌘↑, Computer ⇧⌘C, Home ⇧⌘H, Favorites ⇧⌘F, Applications ⇧⌘A.
- **File:** New Finder Window ⌘N, New Folder ⇧⌘N, Open ⌘O, Close Window ⌘W, Duplicate ⌘D, Move to Trash ⌘⌫. **Empty Trash…** is
  ⇧⌘⌫ in the Finder menu.
- **Drag and drop** moves and copies files between windows and the desktop, and a drag from another program arrives too.
  A folder made by another program shows up without waiting (the Finder watches the folder; checked in a session).
- **The Trash** is a per-volume trash with the Dock's tile; its window is titled "Trash" and shows every volume's together.
- **Icon places** (where you put an icon) are kept in an extended attribute on the file; on a file system that keeps none
  the folder's `.otorongo-folder` keeps them by name, and a place is lost when the file is renamed. A copy has none.
- **Applications.** The Go menu's Applications goes to the system's Applications folder: the first that exists of
  the system entries of `OTO_APPLICATION_DIRS`, `/usr/local/Applications` (where programs installed with the system live) and
  `/Applications` ([ADR-0008](adr/0008-install-layout.md)); the top of the disk shows it as "Applications" whether or not
  `/Applications` is a link to it. Your own are in `~/Applications`.
- **Not built:** spatial windows (one window per folder), window frames and view choices remembered per folder.
  The Finder's look is composed from the verified controls; no Jaguar capture shows its selected icons or dialogs.

## Windows and Exposé

- **Press F9** and every window is shown tiled in a grid, live, with its title as the pointer is over it. **Click one** to
  bring it forward; the rest return. **Esc** returns without choosing. There are no F10 or F11 variants (a hot corner set by hand to 3 opens it); **minimised windows are skipped.** The key can be changed with `OTO_EXPOSE_KEYS` in the WindowServer's
  environment.
- **Menus and sheets** fade or slide as Jaguar's (sheets slide in over 0.2 s; they do not slide out yet).
- `OTO_REDUCE_EFFECTS=1` switches every effect off, for a slow machine.

(The effects are checked against frame budgets in the jail, and in a smoke that shows the timings of a scale minimise and
of F9, a pick and Esc. No pixels were compared.)

## System Preferences

Open it from the Finder (Applications), from the Dock if you keep it there, or from a shell with `open -a "System
Preferences"`. (The system menu's own item is not wired yet.) It opens to **Show All**: 24 panes in four groups,
**Personal** (Desktop, Dock, General, International, Login Items, My Account, Screen Effects), **Hardware** (CDs & DVDs,
ColorSync, Displays, Energy Saver, Keyboard, Mouse, Sound), **Internet & Network** (Internet, Network, QuickTime, Sharing)
and **System** (Accounts, Date & Time, Software Update, Speech, Startup Disk, Universal Access). Classic is left out.
Click a pane; **Show All** in the toolbar returns. The padlock at the bottom of a pane that changes the machine asks
for an administrator's name and password (somebody in the `wheel` group). It stays open until you click it again or quit
System Preferences.

Know before you trust a pane:

| Pane | What happens when you change it |
|---|---|
| Dock | Applied at once to the running Dock |
| Screen Effects | The idle time with "Use my user account password" locks the screen after that long (below). A corner marked with a check locks the screen (when a password is asked) after the pointer rests in it for 0.3 s |
| Date & Time | The time and the time zone go through `settings-helper`, a small privileged service that **refuses a caller outside the `wheel` group, and any change without the key that the padlock's password gives**. There is no network time |
| Sharing | The computer's name and Remote Login, through the helper; both last across a restart. While Remote Login is on, the pane shows what to type at the other computer (`ssh you@address`) and the fingerprint of this computer's key |
| Keyboard, Mouse, Displays, Universal Access | **Saved, not applied**: the seat and compositor do not read the values yet |
| Accounts, Network, Sound, Startup Disk, Software Update, Login Items, Desktop, My Account | Built from the 10.2 design; five have no Jaguar capture, so they are composed, not checked. Check what each actually does before relying on it |

Panes run inside the System Preferences program for now. A pane that asks to switch to another pane (Energy Saver
to Screen Effects) does not yet.

## Locking the screen

Choose **Lock Screen** in the system menu, or let it lock itself: in **Screen Effects**, set a time and tick "Use my
user account password"; after that long with no keyboard or mouse input, the screen is covered. Either way you must type your
password; a wrong one is refused and the screen stays locked. A video player or anything else that tells the compositor
not to idle holds the idle lock back. There is **no keyboard shortcut** for locking; a hot corner does it. If the lock program
itself dies, the screen stays locked by design; log in again from a console.

## Programs that come with it

- **TextEdit:** plain and rich text documents (RTF), with a ruler. **RTF does not save text
  direction** yet, so a right-to-left paragraph reopens left-to-right. Right-to-left text is laid out and edited by what
  the screen shows; words use the letters-and-digits runs, not Unicode's rules.
- **Terminal:** a shell in a window, with an Inspector (⌘I) and Preferences (⌘,). Font, colour and cursor choices, and
  foreground-process lists, are dimmed or absent.
- **Preview:** opens picture files, one document each.
- **Activity Monitor:** the processes and what they use.

## Installing and building applications

**An application is a `.app` folder.** Put it in `~/Applications` (yours) or `/usr/local/Applications` (everyone's). The
launcher, `lsd`, looks again each time it launches, so a new one is found at once. Open it from the Finder, the Dock, or `open`:

```sh
open ~/Applications/Foo.app
open -a Foo document.txt           # by name
open ~/Documents                   # a folder opens in the Finder
```

Drag an application's Dock tile to where you like it and choose **Keep In Dock** to keep it. ([open(1)](man/open.1).)

**To make one**, write it with Otorongo's AppKit and run `swift build` and then `otorongo-bundle`, as
[COMING-FROM-COCOA](COMING-FROM-COCOA.md) shows ([otorongo-bundle(1)](man/otorongo-bundle.1)). Two things from that page
that a user of such programs should know: preferences live in `~/.config/<domain>.plist`, and `defaults` reads and writes them ([defaults(1)](man/defaults.1)); quit the
application before changing its preference by hand.

**Foreign programs** (GTK 3 and 4, Qt, X11) run as they are, and `tools/foreign/install.sh` installs the "Otorongo-Aqua" GTK
theme, the icon theme and the cursor theme so they look like neighbours. GTK 4 was checked; GTK 3 was never loaded, and
neither GTK 3 menus and popovers nor Qt on Wayland without KDE's integration are checked. **X11 programs** run only if
you start the WindowServer with `OTO_XWAYLAND=1` (it is off by default); all of them then count as one application, "X11".
Qt menus appear in the bar where Qt exports them (with KDE's platform integration on Wayland, or under XWayland). Firefox and GIMP, which VISION §7 names, are
[PHASE7](PHASE7.md) S4 and were not checked for this guide.

## Settings that are not applied, in one place

Keyboard repeat and pointer speed, display options, Universal Access switches,
network time, account switching and Sleep. If one of these matters to you, it is on the list
of what is not done: [PHASE6 §10](PHASE6.md) ("Still open") and [PHASE7](PHASE7.md) S7 say which are being built.

## Where to go next

- The same screens, checked against Jaguar's: [REFERENCE-SCREENS](REFERENCE-SCREENS.md).
- How the desktop is put together: [ARCHITECTURE](ARCHITECTURE.md).
- Writing programs for it: [COMING-FROM-COCOA](COMING-FROM-COCOA.md) and [API-COVERAGE](API-COVERAGE.md).
