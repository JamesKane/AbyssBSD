# Review: NSPasteboard (PHASE4 S4.1)

By Fable, 2026-11-30, of the S4.1 commit before its merge. Reading code and
Apple's public pages only; it built and ran nothing. [M] marks what rests on
memory of Mac, wlroots or libwayland behaviour. This is a summary with what
was done about each point.

## Found as must-fix

| # | Finding | State |
|---|---|---|
| 1 | The hand-off to the connection's thread used `Thread.isMainThread` and the main queue. Under an async main or a test runner, main-actor code is served elsewhere: copies would never leave, and pastes would time out | Fixed **on the assumption `serve()` already makes**, that the thread which makes the backend goes on running main-actor code (`ServingThread`; tested under the test runner). An async main that made the backend before an `await` and ran the app after it might be on another thread, and the same would happen (not tried) |
| 2 | `readObjects(forClasses:)` had no default for `options`; `ReadingOptions.asData` was missing | Fixed |
| 3 | The server's "empty selection", which it also says of our own clearing, was taken as another program's: a later `setData` failed | Fixed: an empty selection is nobody's. Tested against a stand-in |
| 4 | After `cancelled`, our dead source's offer was reported as another program's | Fixed: it is dropped. No test; it needs a compositor |

## Also fixed

- A copy the server refused would have made every later selection look like
  ours. Offers now carry a mark, and a selection is ours only if it has it.
- A peer sending a byte at a time could hold a reader without end: a whole
  read now has 5 s. Tested.
- The paste's pipe was inherited by anything started meanwhile.
- A replaced provider was released under the pasteboard lock, so its `deinit`
  using a pasteboard would deadlock. Tested.

## Recorded as limits

- **The wait loop now reads input itself** (FreeBSD). The reviewer found no
  blocker: it can nest inside a handler's own loop, which libwayland allows
  [M]; nested and tracking loops now get input; input is delivered in whatever
  mode the loop is turned in; why the read source missed data is still unknown.
- Each publish is a new selection, so one copy may be several, and a watcher
  can see part of the types. A publish from another thread may arrive after a
  later one.
- Clearing while another program holds the selection tells the server nothing,
  so their data comes back with the keyboard.
- A reader of our selection that stalls costs a thread and a copy of the data
  for up to 10 s, with no cap on how many.
- Two threads asking at once may both call a provider; a provider is called on
  the asking thread. Owners are kept alive by the pasteboard (Apple leaves
  that to the caller). Boards are never freed.
- `NSPasteboard(name: .general) !== .general`. Our own stale items stay
  readable. Types match exactly, not by conformance. A copy mixing files and
  web addresses puts only one kind in `text/uri-list`. `propertyList` takes a
  string that begins `<?xml` for a property list.
- Both classes are `final`.
- **Missing:** `withUniqueName()`, `index(of:)`,
  `canReadItem(withDataConformingToTypes:)`, `prepareForNewContents(with:)`,
  `writingOptions`, the types `color`, `font`, `ruler`, `rtfd`, `sound`,
  `tabularText`, `multipleTextSelection`, `fileContents`, and the old
  `NSFilenamesPboardType` names.

## Open for a Mac

Whether Apple's protocols are bound to the main actor (their pages show no
attribute), and so whether a main-actor view conforms as a provider the same
way; and the raw values.
