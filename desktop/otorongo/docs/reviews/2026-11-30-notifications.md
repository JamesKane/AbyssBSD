# Review: notifyd and DistributedNotificationCenter (PHASE4 S4.3)

By Fable, 2026-11-30, of the S4.3 commit before its merge: by reading, with
spikes on Linux (Swift 6.3.1) against a stub class; the real class and suites
weren't run, and nothing on FreeBSD. This is a summary with what was done.

## Found as must-fix

| # | Finding | State |
|---|---|---|
| 1 | A 141-byte binary property list as `userInfo`, which `notifyd` forwards unread, took seconds and hundreds of megabytes to read, on the serving thread of every watcher (run) | Fixed: only XML is read from another program, and off the serving thread. The pasteboard did the same with another program's data and is fixed too. Tested with a harmless binary list; the costly one wasn't rebuilt |
| 2 | One observer of an empty or over-long name stopped the centre connecting at all | Fixed and tested |
| 3 | `removeObserver(_:name:object:)` took `AnyObject`, so an observer held as `Any` went to the inherited method (run) | Fixed (`Any`) and tested |

## Also fixed

- A program that only listens stayed deaf after `notifyd` restarted, which the
  Dock and the bar would. It looks again, at 0.2, 1, 5 and 30 s. Tested.
- Coalescing kept one notification an observer. It keeps the last of each name
  and object, the safer reading of Apple's sentence. Tested.

## Before the merge

- The XML cases (nesting 100, 1000 and 5000 deep; entity expansion) were then
  run in the FreeBSD jail, Swift 6.4: each read or refused at once, in about
  30 MB. So reading XML only is enough there too.
- The retry now slows across connections that end, until a notification comes.
- Neither way of connecting sets a receive timeout, so a quiet listener stays
  connected (read in code).

## Recorded as limits
- **A listener that starts before `notifyd` has checked in stays deaf** until
  it next observes or posts: the retry follows only a connection that ended.
  S4.4 should settle whether a look-up waits for the service.
  **Settled by S4.4** for a `notifyd` that has been started or is declared:
  a look-up is answered at once and what is sent is delivered at check-in.

- **Calls that bypass the class**, with no diagnostic (run): `post` and
  `addObserver(forName:)` with an `object` typed `Any`, `Any?`, `AnyObject?`,
  `NSString` or anything but a `String`; and the one-argument
  `removeObserver` with a value typed `Any` or a generic, which can't be
  redeclared. A token held as `Any?` then stops observing but keeps its watch;
  a selector observer removed that way goes on hearing. Literals, `nil`,
  `String?` and `NSObjectProtocol` tokens are right. That a Mac distributes
  those calls is from memory.
- **Delivery thread.** Apple says always the main thread. Resuming from
  suspension runs observers on the thread that resumes; with no application and
  a first observer added off the main thread, blocks run on the reader's thread
  and selector observers are dropped; what is queued on a loop nobody turns any
  more is lost.
- **One lock** is held across the look-up (2 s at worst) and sends (1 s), and
  delivery takes it: a stalled `bootstrapd` or `notifyd` stalls both.
- A name or object over the caps isn't delivered even to the poster. Dead
  selector observers are forgotten only when their name next arrives. A
  flooding `notifyd` queues without bound. `notifications(named:)` doesn't
  exist in this Foundation.
- **`notifyd`:** one process of the user's can take every connection; its
  complaints are logged per message, unbounded; watching isn't rate limited; a
  post dropped for its rate says nothing.

Not checked by the reviewer: anything on FreeBSD, whether a 48 KiB record
fits its sockets, and the suites.
