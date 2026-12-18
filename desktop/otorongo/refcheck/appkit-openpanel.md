# NSOpenPanel against `openfile`

Scene: `refcheck/scenes/appkit-openpanel@openfile.plist` (live: `RefCheckApp openfile`,
the real `NSOpenPanel`, `allowedFileTypes = ["txt"]`, in a fixture home folder).

Matches: window body and title (no lights, `_hidesLights`), From label and pop-up
position, 2-column browser frame (`listview.frame`, 1 px), 183-pt columns, blank channels,
Go to field, Add to Favorites / Cancel / Open (disabled).

A dialog's body pinstripe is one row above a document window's (openfile: white on rows 0 mod 4
from the window's top, aboutgui: 1 mod 4), so a window with no lights (`_hidesLights`) draws
its body lifted by a row.

Masked (not accepted), each a known difference:

- Row icons and names (the reference shows 16-pt Jaguar folder icons and Lucida Grande;
  ours are the theme's generic icons and the system font), and the rows' 1-px vertical offset.
- The pop-up's folder icon (ours has none yet).
- The horizontal scroller's thumb length and arrows: the reference shows a scroller whose
  thumb spans the scrolled width; ours is sized by `NSScroller` proportions.
- Cap corners of the window and button anti-aliasing.

The sheet and the colour panel have no gallery reference; they are composed from verified
parts (`pinstripe`, buttons, fields) and stay unverified (REFERENCE-SCREENS §5).
