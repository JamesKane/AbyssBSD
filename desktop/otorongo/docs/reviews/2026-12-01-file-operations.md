<!-- SPDX-License-Identifier: BSD-2-Clause -->

# Review: the Finder's file operations and dragging

Fable, read-only, 2026-12-01, of commit `4b82256`, before the merge. It
looked for ways files could be lost or moved unasked, for hangs, and at the
AppKit changes. **No must-fix.** It fetched no Apple documentation, so it
says nothing of Cocoa behaviour against the documents. A second pass, below,
took in all that came after.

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

## Second pass, of `4b82256..d7dcd81`

Fable, read-only, the same day: the fixes above, the icon places, the
modifier flags and the rule for the desktop's keyboard. **Three must-fix,**
all on what ⌘⌫ acts on, each fixed before the merge:

- Opening a document from the desktop left the keyboard on the desktop
  while the other application came forward (a test asserted it). Now only
  the new `activate_app_keeping_desktop` keeps it, which the Finder asks for
  its own desktop's press.
- The keyboard passed through the window on its way back to the desktop, and
  the Finder hears the two on separate connections in no certain order. Now
  it never leaves the desktop.
- An alert closed handed the keyboard, and the commands, to a window. Now an
  alert clears every selection, so a command given again does nothing.

Also fixed: a desktop remembered for a menu outlived a lock or a bar's death;
the Trash's refusal to take what holds it went by the given path alone; and
a `.otorongo-folder` not wholly understood could be written over.

## Third pass, of the second's fixes

Fable, read-only and narrow. A test written on the advice of this session's
own check had already shown, and fixed, that a windowless application brought
forward left the keys on the desktop. The pass found **one must-fix,** older
than those changes: ⌘W (or minimise) with the keys on the desktop gave them
to the application's next window, whose old selection ⌘⌫ would then take.
Fixed, with a test; **that last fix was not reviewed.**

It also noted, left open: a window's keyboard enter read after the desktop's
when the Finder stalls between two presses; a start-up Finder with no menus
yet can't be brought forward, and its desktop keeps the keys under another's
menus; the new request doesn't check that the application is the asker's; a
windowless Finder brought forward from the Dock takes the keys from its own
desktop until it is pressed again; a trash's `info` folder isn't refused;
where there are no extended attributes each icon moved rewrites and syncs the
folder's file on the main thread, and a file not wholly understood stops
places being remembered there without a word; temporaries left by a crash
stay.

## Open

- The mounted volumes are still asked for on the main thread, once for each
  drag motion over a folder and at each validation of Empty Trash. A hung
  network mount would stop the Finder.
- A move between volumes copies no extended attributes, access lists or
  hard links, and syncs files but not folders, before it removes the
  originals. A change that keeps a file's size within its clock's step, or
  through a memory map, isn't seen.
- The two connections: keys pressed on the desktop and then in a window
  faster than the Finder reads them could still be heard out of order.
- An icon's place is written on the main thread, outside the one-at-a-time
  lock: during a move of the same folder across volumes it would leave that
  folder behind. Setting it changes the file's ctime.
- Reading places is one call a file on the main thread.
- A file dragged out of the Trash leaves its `.trashinfo` behind (harmless:
  names with one are passed over).
- The name editor relies on this `NSTextField` taking keys itself; a field
  editor would need it looked at again.
