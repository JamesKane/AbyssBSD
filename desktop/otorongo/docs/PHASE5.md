# Phase 5: real apps

- Status: **Scope settled by the owner, 2026-12-02: every recommendation in §3 is accepted (P5.0a–i).** Later rulings are recorded in §3.
- Date: 2026-12-02
- Roadmap entry: [ROADMAP.md](ROADMAP.md) Phase 5
- Depends on: [PHASE4](PHASE4.md) (shell, pasteboard, scrolling, tables,
  outline, toolbar, dragging, `NSWorkspace`, `dbus-bridge`),
  [PHASE3](PHASE3.md) (AppKit core, field editor), [FRAMEWORKS](design/FRAMEWORKS.md)

**Evidence marks** as in PHASE4: **[V]** checked for this draft by reading or
searching the tree, **[R]** reported or recorded in another doc and not
re-checked, **[I]** inferred. Nothing here was established by running it.

## 1. Goal

The roadmap's exit: **TextEdit edits, saves and undoes RTF and plain text;
Terminal runs a shell; a Services round trip of the "Make New Sticky Note"
class works.** Preview and Activity Monitor are named apps in the row but not
in the exit sentence; §3 P5.0c and P5.0d ask how far they go.

The phase also pays what Phase 4 pushed here: column view and `NSBrowser`
(D13), the text system, panels and sheets, the portal FileChooser and
Screenshot that S7 left out, and Services.

Every new screen passes its reference check, or takes the
[REFERENCE-SCREENS §5](REFERENCE-SCREENS.md) route with its own record.
The Jaguar line is visual only: features are unlimited, styles stop at Aqua.

## 2. Scope and size

What the tree has and lacks, found by searching the class names in
`Packages/*/Sources` **[V]**:

- **Present:** `NSScrollView`, `NSClipView`, `NSScroller`, `NSTableView`,
  `NSOutlineView`, `NSToolbar`, `NSSearchField`, `NSImage`, `NSImageView`,
  `NSBezierPath`, `NSAlert` (modal only), `NSPanel`, dragging, `NSPasteboard`,
  `NSWorkspace`, the field editor on `OtoTextModel`.
- **Absent:** `NSTextView`, `NSTextStorage`, `NSLayoutManager`,
  `NSTextContainer`, `NSParagraphStyle`, `NSFontManager`, `NSDocument` (and
  its controllers), `NSSavePanel`, `NSOpenPanel`, `NSColorPanel`, `NSFontPanel`,
  `NSBrowser`, `NSDrawer`, `NSTabView`, `NSSplitView`, `NSProgressIndicator`,
  `NSStepper`, `NSColorWell`, `NSMatrix`, sheets (`NSAlert.swift` says so),
  Services. `NSAttributedString`, `NSUndoManager`, `NSBundle` and
  `NSUserDefaults` are Foundation's names; whether the FreeBSD toolchain's
  Foundation has each in a usable form is not checked **[I]**.
- **Engine:** `OtoText` shapes and rasterises; `OtoTextModel` (504 lines) has
  caret, selection, undo, find and grapheme-aware wrap on plain storage.
  Bidi and UAX #14 line breaking were not built at the time of the audit
  (right-to-left text was reported once and laid out left to right,
  FRAMEWORKS) **[R]**. UAX #14 was built in Phase 5; bidi (UAX #9) in Phase 6
  S5 (see P5.0g below).
- **Protocols:** there is no `otorongo-window-v1` in `Protocols/` **[V]**.
  `text-input-unstable-v3.xml` is vendored and WindowServer serves it, but
  `WaylandClient` has no client for it **[V]**. `oto_spawn.c` already calls
  `posix_openpt` **[V]** (what for is not read).

Six stages, in dependency order. Each ends in something a person can run.

| Stage | Contents | Ends when | Size [I] |
|---|---|---|---|
| **T1. Text system** | Attributed storage, layout manager and container over `OtoText`; `NSTextView` with the field editor moved onto it; paragraph styles; bidi and UAX #14; text-input v3 client; `NSFontManager` | A text view edits styled text, scrolls, finds, and the Phase 3 fields still pass | XL |
| **T2. Containers and controls** | `NSTabView`, `NSSplitView`, `NSProgressIndicator`, `NSStepper`, `NSColorWell`, `NSMatrix` if needed; `NSBrowser`; Finder column view | Finder's column button works (D13); the Preferences scenes' parts exist | L |
| **T3. Documents, panels, sheets** | `NSUndoManager` check, `NSDocument` family; `otorongo-window-v1`; sheets, drawers; `NSOpenPanel`/`NSSavePanel`; `NSColorPanel`, `NSFontPanel`; portal FileChooser | An app opens and saves through a sheet; a foreign GTK app uses our file chooser | XL |
| **T4. TextEdit** | RTF reader and writer (bytes), plain text, ruler-lite, Font and Format menus, Find | **TextEdit edits, saves and undoes RTF and plain text** | L |
| **T5. Terminal** | pty, a terminal emulator engine, a grid view, scrollback, the Terminal app | **Terminal runs a shell** | L |
| **T6. Services** | Provider API, the Services menu, a registry, a round trip | **A Services round trip works** | M |
| **T7. Preview, Activity Monitor** | Image view and (P5.0c) PDF; process listing, three views | As far as P5.0c and P5.0d say | M–L each |

T1 blocks T3 (panels have text fields) and T4. T2 runs beside T1, and
T5, T6 and the process-listing half of T7 touch no text-system code and can
run beside everything. T3's sheet protocol should be settled early: the
sheet and Open/Save screens need it, and the Finder's file operations may
want to adopt it.

**Out (Phase 6 or later):** System Preferences and panes, the greeter and
lock screen, Exposé, genie, Graphite, IME and CJK composition (post-1.0,
FRAMEWORKS), printing, a GPU backend, AppleScript, spell checking, and
Spotlight. Hardware and the Mac halves of Phases 2 and 3 stay the owner's
([HANDOFF §2](HANDOFF.md)).

## 3. Decisions wanted

**Accepted 2026-12-02 (owner): all recommendations below, as written.** In
short: P5.0a Foundation's `NSAttributedString` after a spike (own type only if
it fails); P5.0b our own small `otorongo-window-v1` for sheets and drawers;
P5.0c Preview is images only, PDF deferred; P5.0d Activity Monitor reads real
data in all three views, and may slip to the phase's end; P5.0e the Services
exit uses a TextEdit provider; P5.0f xterm subset, `TERM=xterm-256color`;
P5.0g in-tree UAX #14, bidi from a licence-checked library or moved to Phase 6
(no silent stub); P5.0h the field editor moves onto `NSTextView` in one change
at the end of T1; P5.0i Force Quit rides with Activity Monitor, the `@safe`
audit runs as background work, the other Phase 4 leftovers wait for Phase 6.
As Phase 4's were, these may be reworked later if need be.

**P5.0a spike result (2026-12-02): it fails for the stock type as it is, and
the fallback is not clean.** A Swift-defined attribute value that isn't the
same instance crashes Foundation's run array on both hosts; a subclass's
derived mutators skip its overrides; `UndoManager` doesn't exist. An own
`NSAttributedString` can't take Foundation's name (the name is ambiguous in a
file that imports both: first reported as working, then corrected). Found
instead: a value class whose base is `NSDate` works. **Decided (owner, 2026-12-02):** keep the
stock type, give AppKit's value classes a private CF-registered base, have
`NSTextStorage` override every mutator; known limit, an app's own value class
as an attribute value still crashes. **Also decided:** an own `UndoManager` in
`otorongo-text`, its own target. [Spike report](spikes/P5-0a-attributed-text.md).
Reporting the crash upstream is still open.

**P5.0a: where attributed text comes from.** Foundation's `NSAttributedString`
(stock, as for the rest of Foundation: spike A, decided 2026-11-27) with
AppKit's attribute keys added as an extension, or our own type.
*Recommendation:* Foundation's, after a spike that builds and round-trips
attributes on both hosts. Our own only if the spike fails. **The spike failed;
the own type proved unworkable, and the stock one has a workaround: see the
result below.**

**P5.0b: the sheet and drawer protocol.** PHASE3 reserved
`otorongo-window-v1` for sheets and drawers. Options: (a) our own protocol
that parents a sheet to its window and tells WindowServer to keep it attached
and modal to that window only; (b) xdg-dialog plus a parented `xdg_toplevel`,
with the slide animation drawn by the client. (b) follows ADR-0004 (standard
protocols first) but cannot place a sheet on the title bar's edge or keep it
there when the parent moves, which every compositor leaves to the client or
ignores. *Recommendation:* (a), written from our own facts as ever, small:
parent, edge, size. Sheets have no gallery reference, so the look comes from
the second-source route.

**P5.0c: Preview's scope.** Images only (PNG, JPEG, GIF, TIFF) is a decode
library question; PDF is a licence question: poppler is GPL and mupdf is AGPL,
which the repo's rule forbids consulting or linking; pdfium is BSD-3 but large.
*Recommendation:* the phase ends with Preview as an **image** viewer with the
zoom and rotate it needs, decoders chosen by a licence note first (libpng,
libjpeg-turbo and giflib are permissive). PDF becomes its own decision after
1.0, or Phase 7's. This also means no PDF context in `CoreGraphics`.

**P5.0d: Activity Monitor's scope.** Reference `tasks-1`–`3` are Process
Listing's three views **[R]**. *Recommendation:* all three views read real
data (FreeBSD `sysctl kern.proc` / `kinfo_proc`; Linux `/proc`, for the dev
box), with Quit and Force Quit through `NSRunningApplication` and the signal
path the Dock's Force Quit already needs (D4). Not in the exit sentence, so
it may slip to the end of the phase without failing it.

**P5.0e: what the Services round trip uses.** The roadmap names "Make New
Sticky Note", whose provider is Stickies, an app we don't have. Options:
(a) a small **Stickies** (a floating note window) as the first provider;
(b) TextEdit's "New Window Containing Selection" style item as the provider.
*Recommendation:* (b) for the exit, since TextEdit is built anyway, then
(a) only if time is left. Either needs a service registry: where
`NSServices` entries in `Info.plist` are read (`lsd` already indexes
bundles **[R]**) and how a provider is started on demand (`bootstrapd`'s
on-demand start, S4.4 **[V from PHASE4]**).

**P5.0f: Terminal's emulation level.** *Recommendation:* the xterm subset
that a modern shell, `vi`, `top` and `less` need (VT100/ANSI, 256 colours,
alternate screen, bracketed paste, the mouse modes off), published as
`TERM=xterm-256color` and checked against `vttest`-style fixtures written as
bytes. Jaguar's Terminal was `xterm-color`; the look is Jaguar's (the
`commandprompt` reference) and the behaviour is what people use today.
The emulator is parsed from **bytes**, never `String` (CLAUDE.md), and runs
in its own library target so its tests need no window.

**P5.0g: bidi and line breaking.** The text engine promised both in Phase 5.
Options: an in-tree UAX #9 and #14, or a permissively licensed library after
a licence check. *Recommendation:* in-tree UAX #14 (the tables are small and
Unicode's own data files are free to use), and bidi from a library only if
one passes the licence check; otherwise right-to-left stays reported-once and
moves to Phase 6, **not** a silent stub. *Outcome:* UAX #14 in Phase 5; UAX #9
written in-tree in Phase 6 S5 from the public specification and Unicode's
data (no library), checked against the full BidiTest and BidiCharacterTest
files.

**P5.0h: the field editor.** Jaguar's is a shared `NSTextView`. Moving ours
onto the new view in T1 makes every Phase 3 and Phase 4 field depend on it.
*Recommendation:* do it, behind the existing field tests and reference
checks, in one step at the end of T1, with the old path deleted in the same
change.

**P5.0i: leftovers from Phase 4.** Do any ride along? The candidates are the
Dock's launch bounce, tile dragging and `applicationDockMenu`; the Force Quit
window; file watching in place of the two-second poll; spatial Finder windows
(D14, still no reference); the 58 types awaiting `@safe`/`@unsafe` ([HANDOFF §3](HANDOFF.md)).
*Recommendation:* Force Quit with Activity Monitor (they share the signal
path), the `@safe` audit as a background task for an idle agent, and the
rest wait for Phase 6.

## 4. Inherited debt

| Item | Stage | Detail |
|---|---|---|
| **Column view** | T2 | The Finder's button is disabled (D13); `filemanager-5`–`7` are its references **[R]** |
| **Field editor is private** | T1 | P5.0h |
| **Portal FileChooser, Screenshot** | T3 | Left out of S7 ([PHASE4 §13](PHASE4.md)): they need a panel and a capture UI. An absent interface makes the application use its own dialogs, so adding it changes behaviour for GTK apps: test it with `gtkmenu`'s sibling, not by hand |
| **`NSAlert` is modal only** | T3 | `beginSheetModal` is recorded as absent (`NSAlert.swift:17`) **[V]** |
| **Text types over `Character`** | T1 | PHASE4 and CLAUDE.md say wire and file formats are bytes. RTF is a file format: its reader works on `[UInt8]`, and only the decoded run text becomes `String` |
| **Clipboard types beyond text** | T4 | Only text was exercised against GTK (§13). RTF on the pasteboard needs the type tested both ways |
| **Mac half of the two-SDK test** | owner | Unchanged ([HANDOFF §2](HANDOFF.md)). The Phase 5 classes' spellings are checked against Apple's public documentation as before |
| **ABI** | all | Library evolution covers CoreGraphics only; AppKit's interface is unverified. A text-system API is the likeliest to be wrong in a way that is hard to change |

## 5. References per screen

From [REFERENCE-SCREENS](REFERENCE-SCREENS.md) §4 **[R]**:

| Screen | Reference | Notes |
|---|---|---|
| TextEdit | `texteditor` 503×496 | window, ruler and toolbar-less layout |
| Terminal | `commandprompt` 531×388 | |
| Activity Monitor | `tasks-1`, `-2`, `-3` | three views, not two |
| Open panel | `openfile` 478×396 | the Save panel and the sheet form have none |
| Font panel | `font-1`, `-2` | |
| Column view | `filemanager-5`–`7` | |
| Drawer | `mail-1` (one drawer) | |
| Preview | none; `mediaplayer` for layout only | brushed metal in the reference: excluded |
| Sheets, colour panel, indeterminate progress bar | none | §5 route: a second Jaguar source (Aqua HIG 2002), then a 10.2.8 capture |
| Services menu, Terminal's inspector, TextEdit's Font menu | none | composed, recorded in `refcheck/*-composed.md` as the Finder's were |

Screens without a reference stay "composed, unverified" in their records
until a source turns up; they are listed for the owner as in HANDOFF §2.

## 6. Where the code comes from

- Text: ADE's Swift commit `e329b0c2^` has text work; the text model is
  already imported (SALVAGE). What remains of ADE's is read only through
  SALVAGE's rules. **Never** GNUstep's `NSTextView` or Darling's
  (ADR-0002); `NSTextView`'s behaviour comes from Apple's public
  documentation and observation of a Mac.
- Terminal: our own emulator; no code from xterm, st, libvterm or any GPL
  terminal. A permissive library (libtsm is MIT) is a choice for P5.0f's
  note, not assumed.
- RTF: the published specification only.
- ADE's Rust tree may hold a terminal or file panel worth reading; if so it
  goes through SALVAGE like the rest.

## 7. Rules for the work

Phase 4's rules stand: BSD-2 with SPDX headers; every test under a second
with no stress or race tests; green on Linux and FreeBSD; parse formats as
bytes; ask before pushing; benches in the jail only; one agent at a time uses
the jail. Added for this phase:

- Text layout and the terminal grid have **fixtures as bytes**, kept next to
  the model tests, in the style of `TextModelFixtureTests`.
- A document-based app is tested without a window first (the model and
  `NSDocument` subclasses), then with one.
- Check each new class's spelling against Apple's public documentation before
  it is public; the text system's has the most overloads to get wrong.
- No `/tmp`; use `~/.cache/otorongo-tmp`. A terminal test that starts a shell
  starts it with `Spawn`'s rules (nothing new called after the fork).

## 8. Risks

| Risk | Mitigation |
|---|---|
| The text system is the largest single API in AppKit and everything in T3–T4 waits on it | T1 first and alone at the start; cut `NSTextView` to what TextEdit needs and list the rest, as Phase 4 did for its classes |
| Moving the field editor breaks fields everywhere (P5.0h) | One change, behind the existing reference checks and goldens |
| Foundation's attributed string or undo manager is incomplete on FreeBSD | The P5.0a spike comes before T1's design |
| Sheet protocol design blocks T3 | Settle P5.0b in the first week; the sheet's look has no reference, so don't wait for one |
| The pty and a shell in a test is slow or flaky (the jail's fork rules, the toolchain's spins) | The emulator is tested on bytes with no process; one live test only, and its time measured in the jail |
| PDF drags Preview into a licence problem | P5.0c: images only |
| Phase size: this is as large as Phase 4 | Stage exits are separate, T7 can slip, and T5 and T6 run in parallel with T1–T4 |

## 9. Exit checklist (to be ticked)

- [x] **TextEdit** opens, edits, saves and reopens plain text and RTF, with
  undo and redo across a save; its window passes the `texteditor` check (2026-12-17:
  `TextEditTests` round trips and undo across a save; `textedit-files.sh` in a real session;
  `texteditor-appkit` and `texteditor-live` PASS)
- [x] **Terminal** runs the user's shell, `vi` and `top` draw correctly, and
  copy and paste work; its window passes `commandprompt` (T5, 2026-12-17: the shell in a
  real session on Linux and FreeBSD, `vi` and `top` by the smoke, copy and paste in
  tests; the inspector and preferences are not built)
- [x] **A Services round trip** works from one application to another (T6, 2026-12-17:
  Terminal-style selection → TextEdit's "New Window Containing Selection", TextEdit started
  by `lsd` on demand, by `tools/smoke/services.sh` in a real session on Linux and FreeBSD;
  the return path is built and unit-tested, with no provider in the tree that uses it)
- [x] Open and Save panels used by TextEdit, and by a GTK app through the
  portal; sheets for Save changes? and Save (owner, 2026-12-17: Phase 5 closes with the sheets, the Save form and the colour panel still composed and unverified until a Jaguar capture exists; 2026-12-17: `tools/smoke/textedit-files.sh`, a real
  session on Linux and FreeBSD: Save sheet, Open panel, Save-changes sheet; `gtkchooser.sh`)
- [x] Column view in the Finder (T2, 2026-12-02: `finder-columns@filemanager-7` passes; see T2 progress)
- [x] Preview and Activity Monitor as P5.0c and P5.0d decide
- [x] Every package's tests on Linux and FreeBSD, each under a second; the
  session smoke; the jail bench; library evolution; every reference scene (2026-12-17:
  `tools/dev test` green on Linux and in the jail, no test at a second; `tools/dev check` ok;
  seven smokes ok on both; jail bench C1–C6 within 2σ; library evolution ok on both after
  `check-library-evolution.sh` learned CGJPEG; 52 Jaguar scenes PASS. The `tiger-*` scenes are
  Tiger captures and fail by design)
- [x] The Phase 4 owner items that ride along (P5.0i), or recorded as moved (2026-12-17:
  Force Quit rode with Activity Monitor (T7). **Moved to Phase 6**: the Dock's launch bounce,
  tile dragging and `applicationDockMenu`; file watching in place of the poll; spatial Finder
  windows (D14, no reference); the `@safe`/`@unsafe` audit of 58 types (HANDOFF §3), as a
  background task for an idle agent)

## 10. Progress

**T1.1 `UndoManager` (2026-12-02).** `OtoUndo`, its own target and library of
`otorongo-text` (`Sources/OtoUndo/UndoManager.swift`). Groups, nesting, redo,
action names and menu titles, levels, disable and enable, removal by target,
the eight notifications; `closeEventGroup()` (SPI) is the application's hook
for `groupsByEvent`, with no run loop. 18 tests, 13 ms on Linux and 31 ms in
the jail; `tools/dev check` ok. Deviations are listed in the file's header
(nested groups merge into their parent; no `prepare(withInvocationTarget:)` or
selector registration; misuse stops with a precondition). **Not yet:** AppKit
re-exporting `OtoUndo` (so `import AppKit` gives `UndoManager`),
`NSResponder.undoManager`, `NSWindow.undoManager`, and Edit-menu validation;
those come with the text view. The full `otorongo-text` suite was not re-run.

**T1.2 to T1.9, the rest of the text system (2026-12-02).** T1's exit holds on
Linux (a text view edits styled text, scrolls, finds, and the Phase 3 fields
pass on it). Run 2026-12-02: Linux `otorongo-text` 50, `otorongo-appkit` 517 (with
WaylandClient's 41, one of them live against the headless WindowServer),
`otorongo-shell` 203, `otorongo-integration` 53; the jail ran `otorongo-text` and
`otorongo-appkit` green (471 AppKit tests and WaylandClient's 41), none a second
long; `tools/dev check` ok; the field scenes `appkit-textfield@font-1` and
`appkit-textfield-focused@keyboard-1` and `appkit-toolbar@menu-1` still pass. The
benches were not run (the frame path did not change).

- **Storage, container, layout manager** (`NSTextStorage`, `NSTextContainer`,
  `NSLayoutManager`, `TextLayoutEngine`): eager, incremental layout per
  paragraph, equal to a fresh layout after any edit (a test replays seven
  edits and compares every insertion point). UAX #14 breaks
  (`OtoTextModel.LineBreaker`), indents, tab stops, alignment, line height by
  the tallest font, hit testing, selection rectangles, up/down by column.
  `NSTextStorage` reads dictionaries per key (`attributes(at:)`,
  `enumerateAttributes`, `attributedSubstring`) because Foundation's own turn
  an `NSDate`-based value into a `Date`, and stores `init(string:attributes:)`
  through `setAttributes` for the same reason (the spike's "what the limit is").
  `OtoAttributeValue.copy(with:)` returns self.
- **`NSText`, `NSTextView`**: typing, the arrows by character, word, line and
  document (Shift extends), Home/End/Page keys, Control-A/E/B/F/P/N/D/H/K,
  delete by character, word and line, selection by click, double click
  (word), triple click (paragraph), Shift-click and drag with autoscroll;
  copy, cut, paste (plain text); `allowsUndo` with typing coalesced into one
  undo until the caret moves, names for Typing, Cut, Paste, Delete, Set Font and
  Replace All, composed text kept out of the history; find on the find
  pasteboard (`performFindPanelAction:` with Cocoa's tags, `findNext`,
  `replaceAll` as one undo); `changeFont:` through `NSFontManager`; marked
  text; scrolling in an `NSScrollView` with `scrollRangeToVisible`; the
  container follows the view's width and the view grows with the text; the
  delegate (`NSTextViewDelegate`) can refuse a change, take a command over
  or move the selection. `UndoManager` is re-exported by `import AppKit`;
  `NSResponder.undoManager`, `NSWindow.undoManager` (with
  `windowWillReturnUndoManager`), Edit-menu validation of Undo and Redo with
  titles, and `closeEventGroup()` after each event in `sendEvent`.
- **`NSFontManager`**: traits, size, family, weight, `availableFontFamilies`,
  `addFontTrait:` and `modifyFont:` sending `changeFont:` up the chain. The
  theme has two families (Lucida Grande, Monaco) in regular and bold; italic
  is a 0.2126 skew the text system applies.
- **P5.0h, the field editor** moved in one change: `FieldEditor` and its use of
  `TextModel` are deleted; a field makes a single-line `NSTextView` when it
  begins editing (`isFieldEditor`, no padding, no wrap) and forwards keys and
  mouse to it, so ⌘Z now works in a field. The field still draws the editing
  state itself, through the editor's layout for positions, so the goldens and
  the reference checks did not move. **Deviations from Cocoa:** the editor is
  per session, not shared per window; the field stays the first responder
  (Cocoa's is the editor), which keeps Phase 3's `firstResponder === field`
  contract; a secure field lays out one bullet per UTF-16 unit.
- **Text input v3** (P5.0 text-input): `WaylandClient.TextInput` (enable,
  surrounding text with the 4000-byte limit and UTF-8 offsets, cursor
  rectangle in surface coordinates, content type, `done` batching with the
  serial check, destroyed before the connection), bound with the seat in
  `Display`; the AppKit seam (`_TextInputRequest`, `_TextInputBatch`,
  `WindowBackend.setTextInput`) is told on every focus, key-window, selection
  and text change and applies a batch in the protocol's order. Tested
  offscreen (commit, preedit, delete around, stale batches, secure and
  read-only fields) and live against the headless WindowServer (enable,
  update, disable, no protocol error). **Not run:** an input method driving
  it end to end.
- **Bidi (P5.0g):** no licence-checked library was adopted, so in Phase 5
  right-to-left text was laid out left to right and said once on stderr; it
  moved to Phase 6, where UAX #9 was built in-tree and the note removed (PHASE6
  S5). UAX #14 is built.
- **Left out, recorded:** a find panel (Phase 5's panels; the find actions
  work without one), RTF on the pasteboard (TextEdit), drag of selected text,
  justified text, right, centre and decimal tab stops (act as left), text
  attachments, spell checking, one text container per layout manager, and
  glyph indices equal to UTF-16 indices (so `NSGlyph` APIs see characters).


### T2. Containers and controls (2026-12-02)

Built in `otorongo-appkit`: `NSProgressIndicator` (determinate bar, verified
`progress`; the barber pole `progress.indeterminate` animates its `$phase`,
unverified), `NSStepper` (`stepper`, press and hold repeat, wrap and clamp),
`NSColorWell` (composed from the push button's bezel: **unverified**, no
reference; the colour panel is T3), `NSTabView`/`NSTabViewItem` (`tabpane`,
`tab`, `tab.merge`; delegate, selection by click and by API; top tabs only),
`NSSplitView` (thin and thick dividers, drag, delegate constraints, collapse;
the thick divider is composed and **unverified**) and `NSBrowser` (item-based
delegate; 18-px rows, focused and path selections, the arrow, the channel
with its grip, keys, a horizontal scroller, a preview column for a chosen
leaf, scroll offsets kept across resizes). `NSMatrix` is **not** built: no
screen in T2 needs it.

- **Finder column view (D13 ends).** `ViewMode.columns`, `FinderColumns`
  (an `NSBrowser` whose columns are folders, read with `Content.of` on the
  main thread when a column opens), the third segment of the view switch is
  enabled, View ▸ as Columns (⌘3), and the status line says "1 of 21 items
  selected". The columns start at the disk's root and open down to the
  window's place, as `filemanager-7` shows, and a chosen file shows a preview.
- **Reference checks (all pass).** `finder-columns@filemanager-7` passes with
  25 accepted regions (the toolbar's, as the list scene's, and the thumb's two
  caps, citing `scroller-v`). It masks the icons and names (as the list scenes
  do), the preview's *Created* and *Modified* and *Version* lines (the file
  model has neither Created nor Version, and its picture is a generic icon),
  and the horizontal scroller at the foot (the reference's thumb is long where
  ours, with every column fitting, shows none: **unverified**). Each column's
  scroller stops 15 px short of the foot, where `browser.grip` sits, and the
  preview has its own disabled channel with the grip, as the reference does.
  The Preferences scenes' parts now go through real controls:
  `appkit-tabview@power-1`, `@display-1` and `@timedate-1` (the `NSTabView`'s
  pane, band and edges; `power-1`, `display-1` and `keyboard-1` use it in
  place of the stand-in), `appkit-stepper@timedate-1` and
  `appkit-progress@copying-1` all pass. **Deviation, tabs:** a tab is its
  13-pt label's width plus 12 px each side, which the references fit to a
  pixel; with Noto's metrics instead of Lucida Grande's the tabs come out 1–3
  px off, so those scenes mask the tab row and the two band rows it opens
  into (the `tab` and `tab.merge` parts keep their own passing records at
  exact rectangles). The other AppKit and Finder scenes still pass.
- **Left out, recorded:** renaming in the column view, keeping the open path
  when the window reloads (it is rebuilt from the place), multiple selection,
  drag in the column view, column titles and resizing, the matrix-based
  delegate, spinning progress indicators, keyboard selection of tabs, drag
  of the colour well, and autosaved split positions.
- **Tests:** `ContainersControlsTests` (14, AppKit), the Finder's column
  test; AppKit 532, shell 204, integration 53 green on Linux; library
  evolution and `tools/dev check` ok.

### T3. Documents, panels, sheets (2026-12-02)

Built in `otorongo-appkit`, `otorongo-windowserver`, `otorongo-services` and
`otorongo-shell`; **not committed** when written.

- **Sheets** (`NSSheet.swift`). `beginSheet(_:completionHandler:)`,
  `endSheet(_:returnCode:)`, queued sheets (a second waits for the first), the
  sheet's title bar's room dropped while it hangs and given back after, input
  to the parent dropped but for releases, closing the parent ends its sheet
  with Cancel, `NSAlert.beginSheetModal(for:)`. The sheet is drawn with the
  pinstripe and rims at its sides and foot. **No slide animation** (Phase 6).
- **`otorongo-window-v1`** (`Protocols/otorongo-window-v1.xml`, own, MIT as
  the other own protocols; ADR-0004 optional). `attach(surface, parent, edge,
  offset)` makes an `otorongo_attachment_v1`; edge top is a sheet, left and
  right a drawer. The WindowServer (`Sheets.swift`, `window.c`) puts the
  window centred (or at the side) `offset` points below the top of the
  parent's geometry, raises it with the parent, moves it with it (also under a
  drag), and a click on the parent gives the sheet the keyboard
  (`Seat.focus`). An attachment ends with its object or either window; a window
  of another application, or its own sheet's parent, is a protocol error.
  Client: `Display` binds it, `Window.attach(to:edge:offset:)`,
  `WaylandWindowBackend.attachAsSheet` (attached when both toplevels exist;
  without the protocol AppKit places by hint, as before). Minimising a parent
  minimises its sheets and restores them with it (an app's hiding already takes
  all its windows). **Live:** `LiveAppTests.aSheetHangsUnderItsParentsTitleBar`
  runs an `NSAlert` sheet from `RefCheckApp --scene sheet` under the real
  WindowServer: it hangs centred under the title bar, in front. `Bench` not run (the
  frame path did not change; `relayout` gained a lookup in a list as long as
  the sheets).
- **`NSSavePanel`, `NSOpenPanel`** (`NSSavePanel.swift`). Jaguar's Open
  layout over `NSBrowser` (183-pt columns, 19-pt rows, blank channels, a 1-px
  list frame, `Go to:` field, `Add to Favorites` that does nothing); the save
  panel's name field and Where pop-up; file types grey out what they don't
  take; a path typed in `Go to:` goes there or is chosen; run modally, or as a
  sheet. Packages are files. **Not built:** accessory views, a file-type
  pop-up, the hidden-files option, a delegate, alias resolution, the
  Favorites list, creating folders (the button is not drawn).
  **Reference check:** `appkit-openpanel@openfile` passes with the list's
  rows, the pop-up, the horizontal scroller and its arrows masked
  (`refcheck/appkit-openpanel.md`): icons and names differ in kind (theme
  icons, Noto), and the scroller's thumb is sized by proportion, not as in the
  reference. The window has no lights (`FrameArt.Key.noLights`), as the
  reference. The save panel and the sheet form have **no reference**.
- **`NSDocument`, `NSWindowController`, `NSDocumentController`**
  (`NSDocument.swift`). Read and write by `Data` or by URL, the change count
  fed by the document's own `UndoManager` (any undo counts as a change; it
  does not know when it is back at the saved state), the dot in the close
  light, Save and Save As through a sheet, revert, "Do you want to save the
  changes…" on close and (`reviewUnsavedDocuments`) on quit, one window per
  controller, open and new from code-registered types (no Info.plist
  `CFBundleDocumentTypes`: a Mac developer's app registers its types in
  `NSDocumentController.registerDocumentType`; **deviation**). **Left out:**
  autosave, versions, printing, file wrappers. **The exit criterion holds in
  tests:** an app opens through the Open panel as a sheet and saves through
  the Save panel as a sheet (`DocumentTests`).
- **`NSColorPanel`** (RGB sliders and fields, a hexadecimal field, the
  swatch; `changeColor:` or the target, the notification, an active
  `NSColorWell` takes it, and activating a well shows the panel) and
  **`NSFontPanel`** (families, faces, sizes, a size field, a preview;
  converts through `NSFontManager`, `orderFrontFontPanel:`). Both
  **unverified**: Jaguar's colour panel (the wheel, the crayons) and its font
  panel (`font-1`: collections, an action pop-up) are not copied, and no
  reference check was run for either.
- **`NSDrawer`**: opens at the left or right of its parent, follows it, the
  delegate may refuse, leading offset; the sheet's mechanism at a side. No
  slide animation, no reference (unverified).
- **Portal FileChooser** (`PortalFileChooser.swift`, `PortalBackend`,
  `oto-filechooser`). `OpenFile` and `SaveFile` (version 4) answer a request
  object, then `Response` with `uris` (percent-encoded from the path's bytes);
  cancel is 1, a failure 2. The backend runs `oto-filechooser` (an AppKit
  program in `otorongo-shell`, `FileChooserCore`; found on `PATH` or at
  `OTO_FILECHOOSER`) with the request on its command line and reads its
  standard output (`ok` or `cancel`, NUL, then the paths, each ended by a NUL)
  without blocking the bridge, for up to 30 minutes. **Left out:** SaveFiles
  (answered NotSupported), choices, `current_filter` in the answer, MIME-type
  filters (glob filters become file types; there is no filter pop-up), the
  parent window (the panel is a window of its own). **Font panel:** rebuilt to `font-1` (a `.utilityWindow`: 17-row bar, 11-pt lights, `FrameMetrics.utility…`; pull-down Extras…); `refcheck/scenes/appkit-fontpanel@font-1.plist` and `@font-2` (sample pane open) pass with the list contents masked (`refcheck/appkit-fontpanel.md`). A dialog's body pinstripe is lifted a row (`appkit-openpanel.md`), which also made `appkit-button-disabled@openfile` pass against the real panel. Drawers have one (`mail-1`): the new `drawer.frame` part passes `drawer-1` and the live `NSDrawer` passes `appkit-drawer@mail-1` (interior, corners and the parent-side edge masked). The colour panel, sheets and the Save-panel form have no gallery reference: the owner ruled (2026-12-02) to build them by inference from verified components and capture references later from real hardware (`refcheck/appkit-sheets.md`). T3 is complete on that basis. **Run:** `tools/smoke/gtkchooser.sh` starts the headless session
  (WindowServer, bootstrapd, dbus-bridge) and a stock GTK 3 application whose
  `GtkFileChooserNative` goes through the portal (`GTK_USE_PORTAL=1`). The bridge
  runs the real `oto-filechooser`; its Open panel is driven with the virtual
  keyboard (the path typed into Go to:, Return), and GTK reports
  `chose=/etc/passwd` (`gtk chooser: ok`), on Linux and in the FreeBSD jail (`tools/dev freebsd tools/smoke/gtkchooser.sh`; the virtual keyboard starts before the panel, and the file is one both systems have). `tools/smoke/session.sh` passes in the jail too (its portals check now expects FileChooser). With the program missing the run
  fails (a control), so the panel is what answered; `OTO_SMOKE_STANDIN=1` uses a
  script instead. **Installing it:** it must be on `loginwindow`'s `PATH`
  or named by `OTO_FILECHOOSER`; the ports overlay (Phase 7) is where it goes.
- **Tests:** `SheetTests`, `PanelTests`, `DrawerTests`, `DocumentTests`,
  `ColorPanelTests`, `FontPanelTests` (AppKit); `SheetTests` with the C test
  client (WindowServer); `FileChooserPortalTests`, `FileChooserPanelProgramTests`
  (services); `ArgumentTests`, `PanelTests` (shell's `FileChooserCoreTests`).
  Each runs in a fraction of a second.
- **Run (2026-12-02):** Linux: `otorongo-appkit` 564, `otorongo-windowserver` 195,
  `otorongo-shell` 211, `otorongo-services` 259 + the new ones, `otorongo-appearance` 40,
  `otorongo-integration` 53, all green; the scene checks of every `appkit-*` and
  `finder-columns` scene pass (including `appkit-openpanel@openfile`); library evolution
  and `tools/dev check` ok. The jail ran `otorongo-appkit`, `otorongo-shell`,
  `otorongo-services` and `otorongo-windowserver` green, each test well under a second
  (the slowest, a drawer's, 0.8 s). The benches were not run.

### T4. TextEdit (2026-12-17)

Built in `otorongo-text` (`OtoRTF`), `otorongo-appkit` and a new package,
`otorongo-apps` (`TextEditCore`, `TextEdit`, `oto-texteditscene`). **Not
committed** when written (now `d023fb2`). Green on Linux, and in the FreeBSD jail for `otorongo-text`, `otorongo-appkit`, `otorongo-apps` and `otorongo-shell` (2026-12-17).

- **RTF as bytes** (`OtoRTF`, from the published specification only). `RTFReader`
  reads font and colour tables, character styles (font, size, bold, italic,
  underline, strike, colours, super and subscript, `\up` and `\dn`), paragraph
  styles (alignment, indents, spacing, line height, tab stops), text in Windows-1252
  or Mac Roman and `\uN`, and skips what it does not know (`\*` groups, pictures,
  the style sheet, lists, fields) without an error. `RTFWriter` writes 7-bit ASCII
  (`\'hh` for Windows-1252, else `\uN?`), each paragraph opened with `\pard`, styles
  as changes. A neutral model (`RTFDocument`) sits between them and AppKit. 10 tests, 1 ms.
  **Left out:** tables, lists, pictures, headers, fields, character sets other than
  the two, `\sbasedon`-style style sheets (a named style is not applied).
- **`NSTextStorage(rtf:)` and `NSAttributedString.rtf(from:)`**
  (`NSAttributedStringRTF.swift`). The reader is a method of the *storage*, not of
  `NSAttributedString` as on a Mac: the stock class can't hold AppKit's attribute
  values on this Foundation (P5.0a). **Deviation:** no `documentAttributes`
  parameters. A font keeps the name it was written with (Helvetica stays Helvetica
  in the file), though the theme draws it in its interface face.
- **Format actions on `NSTextView`:** `alignLeft:`, `alignCenter:`, `alignRight:`,
  `alignJustified:` (whole paragraphs, one undo "Alignment"), `underline:` (toggles;
  "Underline"), `changeColor:` ("Set Color"), `toggleRuler:` (title says Show or
  Hide). All go through `modifyAttributes`, one undoable replace; with no
  selection the typing attributes change.
- **`NSRulerView`, `NSRulerMarker`** and `NSScrollView.hasHorizontalRuler`,
  `rulersVisible`, `horizontalRulerView`: Jaguar's ruler from `texteditor`
  (measured pixel by pixel: the scale line, ticks of 1/2/3/10 rows with fainter
  tails, numerals, ▶ at every half inch, the first-line and right-indent houses).
  The text view keeps the markers current from the paragraph at the selection.
  **Deviations:** shapes, not `NSImage`; markers can't be dragged, added or
  removed with the mouse; inches only; no vertical ruler.
  `NSScrollView.leavesRoomForGrowBox` (SPI) shortens the vertical scroller above the
  window's grow box and draws the corner, as the reference's does; it is opt-in so
  the Finder's windows, checked without it, stay as they are.
- **Smaller changes to the kit:** `NSDocument` is `@Responder` and a window
  controller's document is in the action chain (Save and Revert from the menu);
  `NSWindowController` answers `windowWillReturnUndoManager` with the document's, so
  a text view's edits and the document's change count meet; the `@Responder` macro
  now writes the action table one statement per action (`NSTextView` has too many
  actions for one dictionary literal: the type checker gave up).
- **TextEdit** (`TextEditCore`). `TextEditDocument` (RTF and plain text; new
  documents are rich, Helvetica 12; plain is Monaco 10; "Make Plain Text" and
  "Make Rich Text" keep the characters and drop the styling and the undo history),
  `PlainText` (UTF-8, UTF-16 with a byte-order mark, else Latin-1, as bytes; line
  ends read as LF), `TextEditWindowController` (the reference's 475 × 473 window, a
  text view in a scroll view under the ruler), `TextEditRulerAccessory` (the four
  alignment buttons, drawn to the reference's pixels, the chosen one pressed in),
  `TextEditMenus` (TextEdit, File, Edit with Find, Format with Font and Text,
  Window, Help, dimmed), `TextEditFindPanel` (find and replace fields and the
  buttons, over `performFindPanelAction:`), `TextEditAppDelegate` (document types,
  files from the launch, quit asks about each edited document). `tools/make-textedit-app.sh`
  makes `TextEdit.app` with `CFBundleDocumentTypes` for lsd.
- **Exit criterion** ("edits, saves and undoes RTF and plain text"): holds in tests
  without a window server (`TextEditDocumentTests`: RTF saved and reopened with bold
  and underline, plain text as bytes, undo and redo across a save, Make Plain Text,
  a bad RTF refused, the menu's alignment reaches the text in front, the Find panel
  finds and replaces). **Not run:** TextEdit as a real process under a real session
  (no smoke yet; `tools/make-textedit-app.sh` and the session's launch path are
  untried for it).
- **Reference check:** `texteditor-appkit` (`refcheck/scenes/texteditor-appkit.plist`,
  a live scene of `oto-texteditscene`) passes with 18 accepted (the three lights, as
  `texteditor-live`); masked: the strip right of the alignment buttons, the typed
  text and caret, the title and the ruler's seven numerals
  (`refcheck/texteditor-appkit.md`). **What `texteditor` shows that is not built:**
  the point field, the two line-spacing controls, the lock buttons and the tab-type
  buttons ("ruler-lite").
- **Tests:** `OtoRTFTests` (10), `AttributedRTFTests` (3) and `TextFormatActionTests`
  (3) in AppKit, `TextEditCoreTests` (9). Each runs in a fraction of a second.

### T5. Terminal (2026-12-17)

Built in `otorongo-apps` (`TerminalEngine`, `TerminalCore`, `Terminal`,
`oto-terminalscene`, `oto-terminalsmoke`), with small changes in `otorongo-appkit` and
`otorongo-platform`; **not committed** when written.

- **The emulator** (`TerminalEngine`, no AppKit, no pty). ADE's Swift terminal core
  (`de/terminal` at `e329b0c2^`, SALVAGE "Adapt": our own code) brought across:
  `VTParser` (Paul Williams's state machine, bytes in, `VTAction`s out; UTF-8 decoded
  in the ground state, a broken rune becomes U+FFFD and never swallows an ESC; OSC
  as bytes), `Screen` (cells, the pen, scroll regions, the alternate screen,
  1049/1047/47, DECSC/DECRC, DECCKM, DECAWM, origin mode, tab stops, bracketed
  paste 2004, ICH/DCH/ECH/IL/DL, REP, SGR with 256 colours and direct colour, DEC
  line drawing, the replies to DA and DSR, resize with history), `Selection` and
  `Paste` (copy across scrollback, wrapped lines copied as one, word and line
  ranges, bracketed pastes that cannot end themselves) and `KeyEncoder`, **changed**
  to take Cocoa's characters (function keys in 0xF700…) instead of X11 keysyms.
  XCTest's 22 tests ported to swift-testing, plus a property: a screen fed one byte
  at a time ends as one fed all at once. **Emulation level (P5.0f):** xterm's subset
  as `TERM=xterm-256color`; **left out:** double-width characters (every scalar is
  one column), combining marks, mouse reporting, double-height lines, 132 columns,
  window-manipulation `CSI t`, DECSCUSR.
- **`TerminalSession`.** The screen and a program on a pty (`Spawn.onTerminal`): a
  `DispatchSource` read source feeds output to the screen, one `onChange` per batch;
  the terminal's own replies go back; keys and pastes go in through `send` (a short
  write waits for a write source); the program ends on EIO (Linux) or end of file
  (FreeBSD) and is reaped (`SIGHUP`, then `reap`), its status kept; `resize` sets the
  screen and `TIOCSWINSZ`; `close` kills a program still running. It runs the user's
  `$SHELL` as `-l` (the login shell; `Spawn` resolves `argv[0]`, so `-zsh` is not
  used), with `TERM=xterm-256color` and `COLORTERM=truecolor`.
- **`TerminalView`** (`@Responder`). The reference's geometry, measured from
  `commandprompt`: cells 6 × 14 for a 10-pt Monaco, text from x = 5, the first row 3
  below the top, a flat `0x55` block for the cursor (an outline when the window is not
  in front; no blink, as the reference's is steady); each cell drawn at its own
  position, never as a run (the stand-in face's 6.02 advance would drift over 80
  columns). The view is as tall as its history and sits in an `NSScrollView` with
  `leavesRoomForGrowBox`; it follows the bottom while output arrives and stays put
  when scrolled up. Keys through `KeyEncoder`; a click selects, a double-click a word,
  a triple-click a line, a drag extends; Copy, Paste (bracketed when asked), Select
  All, Clear Scrollback (⌘K). **Left out:** input methods and marked text, mouse
  reporting to programs, autoscroll while dragging, a blinking cursor, colours for
  bold-as-bright, the Terminal inspector (no reference; composed screens come later).
- **`TerminalWindowController`, menus, `TerminalAppDelegate`.** The window is
  503 × 365 (23 of title, 342 of content: 24 rows) with an 80-column grid; it
  resizes the shell's grid with the window; when the shell ends the window stays and
  says "[Process completed]" (Jaguar's); closing it kills the shell. Menus as
  Jaguar's: Terminal, Shell (New Shell ⌘N, Close Window), Edit, Scrollback, Window,
  Help (dimmed). `tools/make-terminal-app.sh` makes `Terminal.app` (untried).
- **Small changes elsewhere.** `AppKit`: `NSFont.advance(of:)`, `lineHeight` and
  `draw(_:baseline:color:flipped:in:)` as SPI (`NSFontDrawing.swift`): there is no
  public string drawing yet. `OtoPlatform`: `Spawn.terminalName` (the pty's slave
  name, for the title). **`oto_child_release` now kills and waits itself on FreeBSD**
  as on Linux: on 15.2 closing a `pdfork` descriptor no longer kills or reaps the child
  (it did on 15.1, PHASE1 P1.2); `droppingTheHandleLeavesNoZombie` and
  `droppingARunningChildKillsIt` failed in the jail until then, and closing a Terminal
  window depends on it.
- **Reference check:** `terminal-appkit` (`refcheck/scenes/terminal-appkit.plist`, a
  live scene of `oto-terminalscene` with the reference's text fed in, no shell)
  **passes with 17 accepted** (the three lights): window frame, scroller and grow-box
  corner, row pitch, and the cursor block's position and colour are compared;
  masked: the five text rows and the prompt row's left (the reference's Monaco is a
  1-bit bitmap face, ours the theme's anti-aliased stand-in), the split-pane control
  above the scroller (not built), the title (`refcheck/terminal-appkit.md`).
- **`vi` and `top` draw correctly:** `tools/smoke/terminal.sh` runs
  `oto-terminalsmoke`, which runs `vi` and `top` through the real session and
  emulator and checks the screen: vi's lines and `~` column, an insert and Escape
  reaching it, `:wq` writing the file, top's header and table, `q` ending it.
  **Linux: ok; FreeBSD jail (nvi, FreeBSD's top): ok.**
- **Tests:** `TerminalEngineTests` (23: the parser, wrapping, editing, regions, the
  alternate screen, SGR, replies, modes, resize, keys, selection, paste, the
  one-byte-at-a-time property), `SessionTests` (7, on real ptys: output and exit
  status, `TERM`, keys and pastes through `cat`, the replies to `CSI 6n` reaching
  `dd`, a resize reaching `stty size`, a missing program, closing), `WindowTests` (5).
  Each takes milliseconds.
- **Terminal as a real process in a real session:** `tools/smoke/terminal-session.sh`
  starts `loginwindow` headless (WindowServer, bootstrapd), runs the real `Terminal`
  program, clicks its window, types `touch FILE` and Return through the virtual
  keyboard (the file appears: Wayland seat → `NSEvent` → `KeyEncoder` → pty → shell),
  then Control-D, which ends the shell and leaves the window up. **Linux and the jail: ok.**
  It found a framework bug: **Control chords never reached applications.** The window
  system drops control characters from a key's text, so `KeyCodes.characters` was nil for
  Control-D and `WaylandBackend.key` dropped the event; it now folds the unmodified key
  (`KeyCodes.control`, `KeyCodeTests`) as Cocoa's `characters` has it. And the full
  Linux run, which had to recompile everything after the platform change, surfaced
  hidden strict-memory-safety warnings in T3's `WindowServerCore/Sheets.swift` (a stored
  `OpaquePointer`, unmarked uses): fixed (the resource is kept as a `UInt`), so
  `tools/dev test` is green in a clean build.
- **Not done:** `tools/make-terminal-app.sh` and Terminal.app through lsd's launch path;
  copy and paste in the real session (they are tested at the view and session level);
  the inspector; Terminal's preferences; the split-pane control. **TextEdit's**
  exit-checklist box stays unticked until it too has a real-session run.
- **Run (2026-12-17):** Linux: `otorongo-apps` (TextEdit 9, `TerminalEngine` 23, `TerminalCore` 12)
  green, the `terminal-appkit` scene passes, `tools/smoke/terminal.sh` ok. Jail
  (FreeBSD 15.2, which the host runs now: the jail was not running after the host's
  reboot and was started with `tools/ci/make-jail.sh start`): `otorongo-platform` 30
  (after the `oto_child_release` fix), `otorongo-text`, `otorongo-appkit` 524,
  `otorongo-apps` 9 + 23 + 12, and the smoke (`vi` and `top` on nvi and FreeBSD's
  top) all green. The benches were not run (the frame path did not change).

### T6. Services (2026-12-17)

In `otorongo-ipc`, `otorongo-services` (lsd), `otorongo-appkit` and `otorongo-apps`;
**not committed** when written.

- **P5.0e, as ruled:** TextEdit is the first provider; no Stickies.
- **Registry.** `lsd` reads `NSServices` from each bundle's `Info.plist` next to
  `CFBundleDocumentTypes` (menu title, message, send and return types, key equivalent,
  user data, timeout; every count and length bounded) and answers a paged `services`
  request (`LaunchWire.services()`). `lsd` only lists and launches: it serves one client
  at a time, so nobody waits inside it for a provider.
- **Transport.** `ServiceWire` adds one method, `service`, to the `menus.<bundle>.<pid>`
  service every application already has (`MenuProvider.applicationService`), answered on
  AppKit's run loop as `open` is. The items on the pasteboard travel *in* the request and
  the reply (named pasteboards are private to a process here), capped at 40 KiB together
  (one record); bigger is refused, not cut. A provider that is not running is started
  through `lsd` (`LaunchWire.launch`) and then waited for up to 5 s (a bounded 20 ms poll
  of `Bootstrap.list`: **a per-process name cannot be looked up before it has checked in**,
  so on-demand start through `bootstrapd` (S4.4) does not apply to `menus.*` names).
- **AppKit.** `NSApp.servicesMenu` (filled as it opens from a registry kept 10 s, asked
  for 0.5 s at most; `Edit/Make Shout` gives a submenu), `validRequestor(forSendType:returnType:)`
  on `NSResponder` (an item is enabled when some responder in the chain takes its types),
  `NSServicesMenuRequestor` (`writeSelection(to:types:)`, `readSelection(from:)`),
  `registerServicesMenuSendTypes`, `NSApp.servicesProvider`. `NSTextView` and
  `TerminalView` are requestors for plain text. Spellings were type-checked against Apple's
  SDK on the Mac Studio. **Different on purpose:** a provider conforms to
  `NSServicesProviding.performService(_:pasteboard:userData:)` and is asked for the message,
  not found by selector (no Objective-C runtime here, ADR-0003), and errors are thrown
  (`NSServiceError`), not an `AutoreleasingUnsafeMutablePointer`.
  Legacy `NSStringPboardType` reads as the string type.
- **TextEdit** provides "TextEdit/New Window Containing Selection"
  (`tools/make-textedit-app.sh` declares it); both apps' application menus gained a
  Services submenu after About.
- **Tests:** `ServiceWireTests` (6), `ServicesDeclarationTests` (2), AppKit `ServicesTests`
  (8, with the registry and carrier as the tests' own), TextEdit (3), Terminal (1). **Smoke:**
  `tools/smoke/services.sh` runs a requestor (`oto-servicessmoke`) in a real headless
  session: it chooses the item in its Services menu, `lsd` starts TextEdit, TextEdit makes a
  second document holding the text (seen through `OTO_TEXTEDIT_TRACE`, since the Window menu
  does not list documents yet). Green on Linux and in the jail.
- **Not done:** the NSPerformService function, `NSUpdateDynamicServices`, key equivalents of
  services, service-type filtering beyond the registered types, an alert for a failed
  service (the error is kept: `_lastServiceError`), Services in the Finder's menu, a
  provider that returns data (the path is tested with a fake, not through a process).
  **No reference screen:** the submenu uses the existing menu parts; a composed record
  for the Services menu is still to write with the other composed screens.
- **Seen on the way:** `LaunchServicesBackendTests.lsdThatIsNotThereOrHangsUpFailsTheStep`
  (dbus-bridge tests) failed once in one full run and passed in seven others; not caused by
  this work, not chased.

### T7. Preview, Activity Monitor (2026-12-17)

In `otorongo-platform`, `otorongo-coregraphics`, `otorongo-appkit`, `otorongo-appearance`,
`otorongo-apps`.

- **P5.0c, as ruled:** Preview shows images only. `CGImage.decode` tells PNG, JPEG, GIF and
  TIFF by their first bytes: PNG through cairo, JPEG through libjpeg-turbo (`CGJPEG`; the C
  side owns the longjmp error path; licence in `LICENSES.md`, `jpeg-turbo` in the jail's
  package list), GIF and TIFF read from the bytes in Swift (no giflib or libtiff). Every
  count and offset is checked; truncated and damaged files give nil (tested). Not done:
  EXIF orientation, PDF. `PreviewCore`: `PreviewLayout` (zoom steps, fit, quarter turns),
  document, window, inferred menu (no reference screen, so no reference record; a composed
  record is owed).
- **P5.0d, as ruled:** Activity Monitor ("Process Listing") reads real data in all three
  views. `oto_process.c`: Linux `/proc/<pid>/stat` and `status` as bytes (the name ends at
  the *last* `)`), FreeBSD `sysctl kern.proc.proc`. %CPU is the CPU time between two samples
  over the time between them (the first read uses the system's own figure); %Memory is
  resident over physical. The Show pop-up's entries beyond "All Processes" are inferred.
  CPU time is a real duration ("h:mm:ss.cc"), not the reference's "31Dec69".
- **P5.0i:** Quit and Force Quit share one signal path (SIGTERM, SIGKILL), refuse pid 1 and
  themselves, ask first, and say why when the system refuses.
- **Reference checks:** `activitymonitor-tasks-1`, `-2`, `-3` pass with accepted deviations
  (`refcheck/scenes.md`). What the references taught the parts: the header corner is 16 wide
  and was re-measured, the open disclosure now has a reference (`tasks-2`), the list has no
  frame line above its header.
- **Checks:** Linux and jail green; `tools/smoke/activitymonitor.sh` (both apps idle in a
  headless session, no spinning core) ok on both.

### T3, real-session pass (2026-12-17)

`tools/smoke/textedit-files.sh` drives TextEdit through the virtual keyboard in a headless
session: type, Command-S (the Save sheet, a name, Return), Command-O (the Open panel, a path in
Go to:, Return), edit, Command-W (the "Do you want to save the changes?" sheet, Return). It found
four faults the unit tests could not, all fixed:

- **The document controller was not on the responder chain**, so File ▸ New and Open… did
  nothing from a menu; `NSDocumentController` is `@Responder` and last in `responderChainForActions`.
- **A document's undo groups never closed in a real run loop** (`sendEvent` closed only the
  window's own manager, not the document's through the delegate), so typing never made a document
  edited and closing never asked. `_undoManagerIfMade` now asks the delegate first.
- **The Save sheet's name field was not first responder**; it is, with its text selected.
- **A name with an extension the types do not allow** now gets the first type after it
  (`note.txt` becomes `note.txt.rtf`, as on a Mac), where only an empty extension did before.

Also: a panel starts in `$HOME` when set (`NSHomeDirectory` on Linux ignores it, which made a
smoke write into the real home). TextEdit traces `read`, `wrote` and `close` lines to
`OTO_TEXTEDIT_TRACE`. Sheets, the Save form and the colour panel still have no reference.
