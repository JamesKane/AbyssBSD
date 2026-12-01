<!-- SPDX-License-Identifier: BSD-2-Clause -->

# Review: the Finder's file operations and dragging

Fable, read-only, 2026-12-01, of commit `4b82256`, before the merge. It
looked for ways files could be lost or moved unasked, for hangs, and at the
AppKit changes. **No must-fix.** It fetched no Apple documentation, so it
says nothing of Cocoa behaviour against the documents. The slice of icon
places and the modifier-key fix came after it and **were not reviewed.**

## Fixed before the merge

- What the file commands act on could change on a reload, or by a half-second
  rule.
- A file trashed through a link to another volume could go to a trash never
  listed; so could one in a folder with a device of its own but no mount.
- A drop onto a folder that happened to be selected in the destination went
  to the window's folder; a drop onto a disk on the desktop went to
  `~/Desktop`.
- A move between volumes removed whatever was in the source afterwards,
  copied or not, without checking that the copy had reached the disk.
- Another program's drag was read again at every move of the pointer.
- The list's name editor stayed over its row when the rows were read again.
- ⌘⌫ and ⌘D acted on the file while its name was being typed.
- Dragged names that aren't UTF-8 were left out going, and came in through
  `URL.path`. A drag onto a link to another volume moved.
- Operations ran side by side.

Found beside these, and fixed: the root volume was left out of the volumes
whose trashes are listed; and a move to the Trash that failed after copying
removed the copy's `.trashinfo`.

## Open

- The mounted volumes are still asked for on the main thread, once for each
  drag motion over a folder and at each validation of Empty Trash. A hung
  network mount would stop the Finder.
- A file dragged out of the Trash leaves its `.trashinfo` behind (harmless:
  names with one are passed over).
- The name editor relies on this `NSTextField` taking keys itself; a field
  editor would need it looked at again.
