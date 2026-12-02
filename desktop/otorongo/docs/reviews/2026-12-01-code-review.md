<!-- SPDX-License-Identifier: BSD-2-Clause -->

# Whole-codebase code review (2026-12-01)

The code-review skill, at its "high" level, over `Packages/`, with Swift 6.4
practice as an added criterion. It found 11 things (2 important, 9 minor).
Each was **read against the code first**, given a test that failed before its
fix where a test can be written, and fixed in the order reported. It is a
sampling review (about 56 tool calls over a large tree), not a clean bill for
what it did not mention.

| # | Finding | Verified | Test, failing before | Fix |
|---|---|---|---|---|
| 1 | A failed `Display.init?` disconnects twice | Yes: `deinit` runs after the second `guard` | Yes: a peer that offers nothing crashed with "double free or corruption" | No disconnect on that path |
| 2 | `NSApplication._home` is read from any thread, unlocked | Yes: a data race (worst on aarch64) | **None possible:** a race, and stress tests are forbidden | Read and written under a lock |
| 3 | Run-loop source, observer and key-repeat timer hold `Display` strongly | Yes: a cycle | Yes: an attached display was never freed | Weak captures |
| 4 | `cap(_:)` ignores its argument | Yes; behaviour was right (the table is the source and the shell binds at its 3), the code misleading | None possible (no behaviour was wrong) | One rule, `Display.versionToBind`, pinned by a test |
| 5 | `oto_font_has_glyph` reads FreeType's face unlocked | Yes, but only that function (the metrics read fields that don't change; the outline path locks) | **None possible:** a race | Under the shaping lock |
| 6 | `checkIn` has no socket timeouts | Yes; `lookUp` has them | Yes: a silent `bootstrapd` hung it for ever | `applyTimeouts` before the handshake (`IPC.connect` has no connect timeout: a local socket's connect doesn't wait) |
| 7 | `bootstrapd` spins on `EMFILE`; connections unbounded | Yes | Yes (the options and the policy did not exist) | It stops taking connections for 0.1 s when out of descriptors, and closes those past `--max-clients` (256) |
| 8 | Wire field names merge as `String` | Yes: two invalid names, or two spellings of é, became one field | Yes, with raw frames | Fields are told apart by their **bytes**. A first fix that refused non-ASCII names was **wrong**: it changed the wire format, which the shared wire fixtures define (a non-ASCII name, an empty name, lenient invalid UTF-8); the fixture test caught it, and it was reverted |
| 9 | A fan-out test asserts on elapsed time; scratch under `/tmp` | Yes, 13 sites | Yes: a new check in `tools/dev check` failed on all 13 | 8 calls and state, not time; `Scratch.swift` (`$TMPDIR`) in each test target |
| 10 | Strict memory safety on three targets only; `@unchecked Sendable` without reasons | Yes | The build guard below failed on a provoked case | See below |

## 10, in full

- **Done:** strict memory safety is on for every Swift target whose package's
  tools version has it, about 4,900 `unsafe` markers (made by a script from the
  compiler's own positions, each compiled), so that a new unmarked use is
  seen. `tools/dev build` **fails** on one ("unmarked unsafe use"), tested.
  This also found that `OtoIPC` and `OtoPlatform`, strict already, had
  collected warnings from recent work; they are clean again.
- **Done:** `NSEvent`'s scroll deltas are `let`s; `NSEvent`, `NSFont`,
  `NSColor`, `NSWorkspace` and `NSPasteboard` each say why they are
  `@unchecked Sendable`. The open ones (as Cocoa's are subclassed) say that a
  subclass must guard what it adds.
- **Not done:** `Appearance` and `RefCheckCore`/`BundleCore` stay as they
  were: their tools version (6.0) predates the setting, and they have a few
  sites. **58 types "have storage involving unsafe types"** (`WindowServerCore`
  35, `WaylandClient` 17, `CoreGraphics` 4, `OtoText` 1, `PasteboardCore` 1):
  each needs `@safe` (audited: its API can't cause undefined behaviour) or
  `@unsafe` (its users must write `unsafe`), which is a judgement about its
  lifetime rules, not a mechanical edit. They stay as visible warnings.

## What this round taught

- The package-by-package checks looked only at swift-testing's output and
  missed an XCTest failure (the wire fixtures); the full `tools/dev test` log
  catches both. Use that.
- FreeBSD found a compile error in one of the new tests (socket constants are
  typed differently there).
