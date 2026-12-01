<!-- SPDX-License-Identifier: BSD-2-Clause -->

# Fable review: NSWorkspace and NSRunningApplication (2026-12-01)

Fable reviewed `phase4/s5-workspace` before the merge, from the code and
Apple's public pages; it built and ran nothing. Each finding and its state:

| # | Finding | State |
|---|---|---|
| 1 | **A listed application's process could have ended** (a joined client's first connection gone, or a client that forked): `terminate()` and `forceTerminate()` would signal whatever reused its number | **Fixed.** The server lists only a process that still has a connection; AppKit signals only one still running the program it was identified by, and answers false otherwise |
| 2 | Something started and never listed could be taken for a later application in its process number | **Fixed:** dead ones are dropped and stay terminated; one is taken for what was started only if `lsd` says the same of it |
| 3 | A second connection of one's own listed it twice, and its closing "terminated" the application itself | **Fixed:** one entry for this process, which never ends in its own list |
| 4 | Opening twice quickly started two; opening one's own bundle started a copy | **Fixed** |
| 5 | A tool with no `NSApplication`, off the first thread, could post `start` to itself for ever | **Fixed** (not reproduced by a test) |
| 6 | An application's identity, its program among it, was read again on every listing | **Fixed:** once |
| 7 | An accessory identified late could be told to launch and never to end | **Fixed** |
| 8 | `lsd` kept what it started under numbers that had ended | **Partly:** dead ones are dropped at each launch. A number reused between two launches by a program in no bundle would still be named wrongly |
| 9 | Two listings in the first round trip both counted as first; a failed round trip claimed success | **Fixed** |
| 10 | `Bootstrap.list` had no timeout | **Fixed.** Still blocking the caller: the first read (about a second, and `bootstrapd`'s own 2 s), `open(_:)` and `urlForApplication` (5 s at most) |
| 11 | An Otorongo application whose service isn't up yet, or when the list of names fails, gets `SIGTERM`: no chance to save | **Open** |
| 12 | An observer that runs the run loop inside a notification can hear a newer change before the rest of the older ones | **Open** |

Found while fixing: the object for something that had ended unlisted could
come back to "not terminated" once its number was reused. Fixed.

Also open, under finding 2: where what was started forks and a child of it is
what comes to be listed, the object `openApplication` gave never becomes the
listed one, and reads as terminated once the first process goes.

Found before the merge and fixed: `lsd` refused the path it gives for a port
(its desktop entry), so `NSWorkspace` couldn't open the application at a URL
it had just handed out.

## Cocoa differences left

**Won't compile:** both classes are `final` (Apple's can be subclassed);
there is no `urlsForApplications(withBundleIdentifier:)` or
`terminateAutomaticallyTerminableApplications()`. (`willLaunchApplication`'s
name was missing and is declared.) *Closed 2026-12-01 on
`phase4/s5-appkit-gaps`:* `OpenConfiguration` has Apple's members (only
`createsNewApplicationInstance` is acted on; the others are kept, as the
header of `NSWorkspace.swift` says) and is `NSCopying` and `open`;
`open(_:configuration:completionHandler:)` and
`open(_:withApplicationAt:configuration:completionHandler:)` exist, with
`async` forms (see [opening](2026-12-01-opening.md) 5).

**Behaves differently:** this application is in `runningApplications` only
once it has a window or menus (or where nothing is listed at all), though
`current` answers for itself on its own thread; off that thread the first
read has only this application; `open(_:)` answers true once the
application is found, before it starts; `terminate()` answers true once
asking has begun, whether or not it arrives; a reopened application isn't
brought forward. With PHASE4 §12's list for S5.5.

**Found sound:** the declarations present, isolation and `Sendable`, the
private notification center, userInfo and the notifications' order, when
values change, the lock, the private event queue, the server's pushes and
teardown, and the new `lsd` request's bounds.
