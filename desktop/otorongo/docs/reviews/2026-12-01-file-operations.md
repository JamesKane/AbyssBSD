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

What it noted besides is under "Every finding left over", below.

## Fourth pass, of the closing work

Fable, read-only, of `58ae3c7~1..a31c86b` (the third pass's last fix among
it), then of the fixes for what it found (`a31c86b..6825458`).

- **Must-fix:** FreeBSD's `getmntinfo` has one buffer for the process, which
  the Finder read from two threads. Now `getfsstat` into each call's own.
- **Should-fix, fixed:** Close chosen from the bar's menu could give the next
  window the keys; what left a trash asked after every volume; a list every
  NFS file has would have kept every move's original.
- **Found outside what it was given, and the worst of all:** emptying the
  Trash had no check for a disk mounted inside what was thrown away, and
  deleted what was on it; a move to another volume had the same gap. Fixed:
  both stop at a mounted disk. Empty Trash was in the Finder on `main`
  from the merge `9ef8147` until this one.

**The confirmation found every item closed and no new must-fix.**

## Every finding left over

Each is fixed with a test, or is a limit decided here with its reason.
**The limits are Proposed:** the owner may want any of them otherwise.

### Fixed

| Finding | How |
|---|---|
| What ⌘⌫ acts on could be heard out of order between the two connections | Weighed by the WindowServer's keyboard serials, which are one sequence for all its clients |
| The volumes were asked about on the main thread | Only off it; the main thread reads the last look |
| A move between volumes lost attributes, access lists and second names, and didn't sync folders | Carried and synced; where the other volume can't hold them, the original stays too (Proposed) |
| A change in place since the copy might not be seen | The change time is compared too, for a file with one name |
| An icon's place was written on the main thread, outside the one-at-a-time rule, a file's at a time | One batch, off the thread, in the order asked; what can be kept nowhere is traced |
| A file dragged out of the Trash left its information | It goes |
| A trash's own folders could be thrown away | Refused |
| The move across volumes was tested only where two file systems are | The whole of it runs on both hosts, with the rename answering that it is across. The one real two-file-system test still runs on Linux alone: the jail has one |

### Limits

| Finding | Why it stays |
|---|---|
| **A hung volume that is being shown stops the Finder:** listing, the two-second look and icon places run on the main thread for a folder in a window | Listing is synchronous. A volume not shown is never touched there. Changing it means listing off the thread, a piece of work of its own |
| A hung volume leaves the look at the Trash under way, so the Trash's picture goes stale; a hung operation holds up those after it | Starting more would pile up threads stuck on the same disk |
| A write through a memory map already written to, or within the file clock's step, isn't seen before an original goes; nor a disk mounted on a folder in the instant between a move's look and its listing (the copy is complete and synced first) | As with any copy-then-remove without freezing the file system |
| A move between volumes drops attributes outside the user's own and the access lists, and a second name outside what is moved | The first belong to the system; the second keeps its own copy of the data. On Linux an NFSv4 list is dropped on a move to a volume that can't hold one |
| A move of another's file, or of what has a mode or attribute that can't be set, leaves both copies | The safe side |
| A btrfs subvolume inside a thrown-away folder reads as a mounted disk, and Empty Trash leaves it | It can't be told from one; the message names it |
| The mounts are read once for each thing emptied or moved | A bind mount of the same device made during a long emptying is rare |
| The new shell request doesn't check that the application is the asker's own | Only the shell's privileged clients can ask, and the server can't tie that connection to an application |
| A Finder with no window, brought forward from the Dock, takes the keys from its own desktop until it is pressed | Its ⌘ keys reach it through the bar, and the commands still act on the desktop. The server can't know whose a desktop is |
| A Finder still starting, with no menus yet, can't be brought forward, and its desktop keeps keys pressed on it | A moment at login, and what the keys act on is what was just pressed |
| Reading places is one call for each file, on the main thread | As listing is |
| Setting a place changes the file's change time | Any attribute does |
| A folder's metadata file that isn't wholly understood is left, and places aren't kept there | Writing it again would lose what wasn't understood |
| A temporary left by a crash stays | Removing files by pattern in the person's folders risks theirs |
| `flagsChanged` has no modifier's key code when the keys arrive with one held | There is no key event to take it from |
| The name editor relies on this `NSTextField` taking keys itself | To be looked at if a field editor comes |
