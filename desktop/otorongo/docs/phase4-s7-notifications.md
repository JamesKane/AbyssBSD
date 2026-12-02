# Phase 4, S7.N: desktop notifications

Written 2026-12-02 on branch `worktree-agent-a5f134dccac207ae4` (from
`phase4/s7-portals-notifications-qt`). PHASE4.md is not edited here; the
owner folds this in when the S7 branches merge.

Foreign applications call `org.freedesktop.Notifications` on their session
"bus", which is `dbus-bridge` (ADR-0005: never a bus), and the person sees a
floating banner. Jaguar had no banners: the look is composed, and recorded in
[refcheck/notification-banner-composed.md](../refcheck/notification-banner-composed.md).
`notifyd` is untouched (D9: distributed notifications only).

## Built

**1. The service** (`Packages/otorongo-services`, `DBusBridgeCore`):
`Notifications.swift` (`NotificationService`, a `BusService`),
`NotificationText.swift` (pure: text and image clean-up), `NotificationHub.swift`
(the banner's connection). Methods: `Notify`, `CloseNotification`,
`GetCapabilities` (`actions`, `body`, `icon-static`; **no** `body-markup`,
`persistence`, `sound`, `action-icons`), `GetServerInformation`
(`Otorongo`, `Otorongo`, `0.1`, `1.2`); Peer, Introspectable and Properties
answered. Signals `NotificationClosed` (1 expired, 2 dismissed, 3 closed by
call, 4 undefined: the oldest of an application that has too many) and
`ActionInvoked`, sent by `server.send(_, to:)` **to the owner only**.

- Ids come from 1, never 0, and the service gives them. `replaces_id` reuses
  the id only for the caller's own notification; another's (or none) gets a
  new id, so applications never see or touch each other's. `CloseNotification`
  of another's id does nothing and says nothing.
- Time: the **bridge keeps every clock** (`nextDeadline`/`expire()` in the
  bridge's poll loop). -1 means five seconds, except urgency 2 (stays until
  dismissed); 0 means never; a positive timeout is honoured to ten minutes.
- Bounds: 16 notifications per connection (the 17th ends the oldest, reason 4),
  64 in all (the 65th is a `LimitsExceeded` error), 32 hints, 16 action
  strings; summary 256 bytes, body 1024, app 64, icon 256, action key and label
  64, at most 4 actions; images at most 64 × 64 (a larger source, to 1024 a
  side, is reduced by nearest pixel; a source over that is ignored). Text is
  cut only at a character, control codes become spaces, the body's tags are
  dropped and its five entities read (the server claims no markup). Hints
  honoured: `urgency` (byte), `image-data` (also `image_data`, `icon_data`;
  8-bit RGB or RGBA with row stride, checked against the bytes sent),
  `image-path`/`app_icon` (as a **name or path; the bridge reads no file**,
  `file://` is stripped), `resident`, `category`, `desktop-entry`. `transient`
  is read as nothing, there being no history. A hint of the wrong type, or a
  variant in a variant, is ignored.
- **A notification outlives the connection that sent it** (a change from the
  brief, found live: `notify-send` and `gdbus call` post and exit, so taking a
  notification down with its connection made every one of them vanish at
  once). It becomes an orphan: nobody hears its signals, and it ends by its
  clock or by the person. Orphans don't count against a connection's share, and
  the oldest orphan is the first to go when all 64 places are taken (so a flood
  of one-shot processes can't lock the others out); only then is a call refused.
- **A click on a card** with a `default` action invokes it, then dismisses (2);
  a button invokes its action and the bridge then closes the notification unless
  it is `resident`.

**2. The wire** (`OtoIPC/NotificationWire.swift`, tests in `NotificationWireTests`):
banner → bridge `hello`, `invoked {id, action}`, `dismissed {id}`; bridge →
banner `post {id, app, summary, body, icon, image?, urgency, actions, expire,
resident, category, entry}` and `close {id}`. Text as bytes, refused if not
UTF-8; every limit is checked on both ends.

**A seam change (`BusService.paths`, `DBusServer.route`, additive):** GDBus's
proxies (libnotify's, so `notify-send`) look up the owner of a well-known name
and then send calls to its **unique name**, which is the bridge's `:1.0`; the
bridge used to answer those "the bridge exports no objects". A service may now
declare the object paths it has (`paths`, default none), and a call to the
bridge's unique name at such a path (or under it) goes to that service.
**The portals' and the Qt services don't declare paths yet**: a GDBus proxy to
`org.freedesktop.portal.Desktop` would meet the same wall. Their owner should
add `paths` (a one-line property each).

**Direction (Proposed):** the **banner connects to the bridge**, not the
other way: it looks up `com.otorongo.dbus-bridge` (the name the WindowServer's
control connections already arrive at) and says `hello`; the bridge tells it
by the first message's `op`, moves that descriptor to `NotificationHub`, and
writes to it non-blocking. So the bridge never looks up, connects or waits for
the banner, and needs no new grant from bootstrapd. A write that doesn't fit, or
a hung-up banner, drops the link (and the bridge says so); a banner that comes
back is sent everything still live. **With no banner, notifications are
accepted, held within the bounds above, and ended on expiry** (the application
hears reason 1 as ever); urgent and never-expiring ones wait for a banner. The
banner, on losing the bridge, exits, and `loginwindow` restarts it (restarts
are budgeted like any component's). Edits to shared files are additive:
`Bridge.swift` (a `notifications` hub, one branch in `readControl`, one line
each in `watched`, `ready`, `nextDeadline`, `expire`, `shutdown`),
`dbus-bridge/main.swift` (4 lines), `Package.swift` of the shell (new targets).

**3. The banner** (`Packages/otorongo-shell`): `BannerCore` (`BannerModel`:
pure layout and stacking, tested without a font; `BannerView`; `Banner`: the
window; `BridgeLink`), the `NotificationBanner` executable, `oto-bannershot`
(the picture), `BannerCoreTests` with the golden `banner-stack.png`. It is a
**shell process and service** (`--shell-service
com.otorongo.notifications=PATH`): `wlr-layer-shell` is offered only on the
privileged connection, which loginwindow hands it. A layer surface at the top
level, anchored top and right, **no exclusive zone and `keyboard: .never`**, so
it takes no focus; its input region is the cards only. Newest on top, five
shown, the rest wait; click dismisses; buttons invoke. The window is ordered out
while the stack is empty. `otorongo-window-v1` was not needed: nothing in this
work asks the WindowServer for a window level, only the layer shell that the bar
and Dock already use.

**4. The smoke** (`tools/smoke/session.sh`, its own block after the GTK menus):
starts the banner (`OTO_BANNER_TRACE=1`), calls `Notify` with real `gdbus`,
checks the banner's trace line (`banner: show N …`), that a notification with a
1.2 s timeout is closed by the bridge's clock, that a click at the card's place
(virtual pointer) says `banner: dismissed N`, and that `GetServerInformation`
answers; prints `notifications: ok|skipped|failed`. Skipped only without
`gdbus`, and a skip where `gdbus` is required (FreeBSD, or
`OTO_SMOKE_REQUIRE_GDBUS`) fails.

## Verified

On Linux, with private build directories, nothing in the FreeBSD jail:

- `swift test` of `otorongo-ipc` (66 tests, 0.30 s), `otorongo-services` (243
  tests, 0.54 s; the notification suite has 18 tests, each a few ms, against a
  recording banner and real D-Bus bytes from `FakeApp`) and
  `BannerCoreTests` in the shell (11 tests, 0.1 s, including the golden);
  `tools/dev check` ok.
- **`tools/smoke/session.sh`, a real `loginwindow` session** with the real
  bootstrapd, WindowServer (headless), dbus-bridge, SystemUIServer, Dock, Finder
  and `NotificationBanner`, run on the tree merged with the portals and Qt
  branch: `notifications: ok` (and `gtk menus: ok`, `portals: ok`, the Qt
  check skipped for want of `kcalc`; `session smoke: ok`). That run is real
  `gdbus call ... Notify` and real `notify-send -u critical`: the banner's trace
  says it showed each; a notification with a 1200 ms timeout is closed by the
  bridge's clock and the banner removes it; a notification with no timeout stays
  until the virtual pointer clicks it on the card (so the layer surface takes
  the pointer on the real WindowServer), the banner reports `dismissed`, and
  `GetServerInformation` answers `('Otorongo', 'Otorongo', '0.1', '1.2')`.
- `oto-bannershot stack` rendered and looked at by eye (see the composed
  record); the golden freezes that, it does not judge it.

Only against fakes: the signals the application hears (`NotificationClosed`,
`ActionInvoked`) are checked in the service tests against `FakeApp`, not by a
real client listening (a one-shot `gdbus call` isn't there to hear); a button
click was tested against `Banner` offscreen, not with the real pointer.

## Found

1. **`notify-send` first failed** with `UnknownObject: the bridge exports no
   objects`: GDBus proxies send to the owner's unique name (see the seam
   change above). Fixed with `BusService.paths`; `gdbus call`, which sends to
   the well-known name, had hidden it.
2. **A one-shot sender must not take its notifications with it** (above).
   Both came from the live run; the first plan and its tests were the other
   way about.
3. The banner appears in `otomenu list` as an application with menus
   (`menus.notificationbanner.<pid>`), as the Dock does: AppKit's default main
   menu is published. Harmless; not changed.
4. **Not established:** whether the layer surface is placed *under* the menu
   bar's exclusive zone by the WindowServer (the smoke's click at y = 50 hits a
   card either way). Look at it with a real display before calling the
   placement done.

## Not built

- **Markup** (`body-markup`): tags are dropped, not drawn. Not claimed.
- **Sound, `action-icons`, `persistence`, a history or Notification Center.**
- **Icon themes:** a name maps to a handful of theme icons or the generic
  application icon; an icon given as a path is read by the banner (regular
  file, 1 MiB, the shell's decoder). `desktop-entry` is carried, not used to
  fetch the application's icon from Launch Services.
- **Urgency has no look**, no hover, no grouping; see the composed record.
- **Do-not-disturb, per-application settings, a Preferences pane.**
- **Pausing a banner's clock while the pointer is over it.**
- **A second display or a scale of 2**, not tried.
- **FreeBSD:** nothing was run there (the jail was not used, by instruction).
  The code is plain POSIX and the shell targets keep strict memory safety;
  the smoke requires `gdbus` there.
- `NotificationBanner` copies MenuBarCore's `RunLoopWatch` (it is private to
  that target) as `DescriptorWatch`; one day both want a shared home.

## Decisions for the owner (Proposed, built as written)

1. The banner connects to the bridge (above), over the bridge's existing
   service name, rather than the bridge looking the banner up.
2. The bridge owns notification lifetimes (clocks, signals); the banner never
   times anything out, so a stuck banner cannot make an application wait.
3. Held while no banner; urgent ones wait for one. Bounds: 16 per connection,
   64 in all, 5 shown.
4. A banner that loses the bridge exits (loginwindow restarts it) instead of
   polling for it: no timer, because of the FreeBSD toolchain's spin.
5. The look (rounded 8 px card on the panel pinstripe, grey edge, soft shadow,
   top right under the bar) is composed; the owner may want a Jaguar-flavoured
   alternative, or a Panther-style one, once there is a source.
6. `GetCapabilities` includes `icon-static`, not `body-markup`.
