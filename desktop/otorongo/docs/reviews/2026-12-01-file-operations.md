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

## Fifth and sixth passes: the hung-drive work

Fable, read-only, of the loading, scheduling and per-volume Trash work, and
(its own pass) of the AppKit and opening work that came with it
([finder-appkit](2026-12-01-finder-appkit.md),
[opening](2026-12-01-opening.md)). **No must-fix in the Finder's.** Seven
should-fix, all fixed with tests: the scheduler claimed the home volume for
every put and went by path prefix; a rename lost an application's ".app" in an
open list folder; a switched view showed another place's rows; what waits for
a read was spent on an older one; the volumes learnt for a drag were never
forgotten; the Dock's tile froze while any volume hung; and, noted, one thread
for each mount point including those of no real file system, a shut folder
read at every reload, and one notice for each volume's failure. The AppKit
pass found two must-fix (a view-based table that redrew for ever; a tall
selection crashing the older drag) and eight should-fix, fixed on its branch.
The same two reviewers then confirmed the fixes, by reading only those lines:
the Finder's (no must-fix; every finding and note closed), and the AppKit's
in three rounds (the last found the document icon button answering nil right
after a URL is set, a late icon lookup overwriting a custom icon, and a test
reading a process-wide counter: all fixed and confirmed). What the
confirmations left is under "Limits".

## Every finding left over

Each is fixed with a test, or is a limit decided here with its reason.
**Accepted by the owner, 2026-12-01** (asked once, at the end of the Finder
work): two operations on one file named by two paths (one through a link)
running at once; a move to another volume that can't carry everything keeping
the original too; the new `NSAlert` having no sheets and no alert for a failed
open (Apple's pages don't say one is shown); and the pasteboard test that
fails about one run in twenty under load. The rest of the limits below were
decided the same day and are covered by the ruling that everything but btrfs
was to be fixed; they stand unless the owner says otherwise.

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
| The move across volumes was tested only where two file systems are | The whole of it runs on both hosts, with the rename answering that it is across. The real two-file-system test (UFS to tmpfs) was run once by hand in the local FreeBSD VM and passed; the jail has one file system, so it skips there |
| **A hung volume shown in a window stopped the Finder** (listing, the two-second look, icon places, a window's title, a drag's volumes all on the main thread) | Windows, the desktop, a list's open folders, a folder's time and a path's status are read by threads, one in flight for each window and place; items carry their volumes; nothing of the last place stays chosen while the next is read; tests assert the main thread asks no disk |
| A hung volume left the Trash's picture stale, and a hung operation held up all those after it | Each volume's trash has a look of its own (the Dock's too, `TrashWatch`); file work runs beside other work except where both touch the same files, in the order asked |
| Reading places was one call a file on the main thread | Part of a window's read |
| Empty Trash took away what was there when it began, not when it was confirmed | It takes the items seen at the confirmation, by volume, with one notice |
| An application renamed in an open list folder lost its ".app"; a switched view showed the last place's rows; what waited for a read was spent on an older one; a shut folder was read at every reload; a volume's number was kept for ever | Fixed with tests (fifth and sixth passes below) |

### Limits

| Finding | Why it stays |
|---|---|
| A write through a memory map already written to, or within the file clock's step, isn't seen before an original goes; nor a disk mounted on a folder in the instant between a move's look and its listing (the copy is complete and synced first) | As with any copy-then-remove without freezing the file system |
| A move between volumes drops attributes outside the user's own and the access lists, and a second name outside what is moved | The first belong to the system; the second keeps its own copy of the data. On Linux an NFSv4 list is dropped on a move to a volume that can't hold one |
| A move of another's file, or of what has a mode or attribute that can't be set, leaves both copies | The safe side |
| A btrfs subvolume inside a thrown-away folder reads as a mounted disk, and Empty Trash leaves it | **Owner's ruling (2026-12-01): btrfs is not a concern.** Linux only |
| Two operations on one file named by two paths (one through a link) may run at once; a path through a link to another volume is read as the volume it is shown on | Paths are compared by name, and a link can alias one: resolving them would ask a disk before work can be scheduled. A move between volumes still verifies its copy first |
| A folder's number on its disk, read in a listing, is as old as the listing: a disk mounted on a child since doesn't change its parent's time | The window is read again when it becomes key; a drop decided by a stale number at worst moves where a copy was due, and a move verifies its copy |
| A hung volume still holds up work that touches the same files, and a window of it shows nothing | That is the honest answer: it is the thing the person asked for |
| Empty Trash's one notice waits for every volume: one that hangs delays the others' problems | One notice, not one a volume |
| The Dock's Trash tile can be told a stale value last by two volumes answering together | The next look, two seconds on, corrects it |
| A drop on a path known only through the learnt cache is refused if ten seconds pass without the pointer moving | The cache is believed that long, no longer; a disk may be mounted on it since |
| Two renames to one new name starting in the same instant could overwrite (`rename(2)` replaces) | Each claims its folder, so they run one after the other; across two names for one folder (a link) the aliasing limit above holds |
| The mounts are read once for each thing emptied or moved | A bind mount of the same device made during a long emptying is rare |
| The new shell request doesn't check that the application is the asker's own | Only the shell's privileged clients can ask, and the server can't tie that connection to an application |
| A Finder with no window, brought forward from the Dock, takes the keys from its own desktop until it is pressed | Its ⌘ keys reach it through the bar, and the commands still act on the desktop. The server can't know whose a desktop is |
| A Finder still starting, with no menus yet, can't be brought forward, and its desktop keeps keys pressed on it | A moment at login, and what the keys act on is what was just pressed |
| Setting a place changes the file's change time | Any attribute does |
| A folder's metadata file that isn't wholly understood is left, and places aren't kept there | Writing it again would lose what wasn't understood |
| A temporary left by a crash stays | Removing files by pattern in the person's folders risks theirs |
| `flagsChanged` has no modifier's key code when the keys arrive with one held | There is no key event to take it from |
| The name editor relies on this `NSTextField` taking keys itself | To be looked at if a field editor comes |
