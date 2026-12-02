# NSFontPanel against `font-1`

Scene: `refcheck/scenes/appkit-fontpanel@font-1.plist` (live: `RefCheckApp fontpanel`, the real
`NSFontPanel`, a `.utilityWindow` 300 × 222).

Matches: the utility title bar (`window.titlebar.utility`, 17 rows, 11-pt lights at x 7, 25, 43;
`FrameMetrics.utility…`), window body, the three captions' places, the three list frames,
the size field's frame, the grow box, and the Extras… pull-down (`popup.small`, `pulldown` 1).

Masked (not accepted), each a known difference:

- Title and caption text, and the Extras… label (text: font and rasterising, as in other scenes).
- The list interiors, their rows, selections and scrollers: the reference shows the Jaguar
  machine's installed families (Helvetica, Herculanum…) and size 12; ours lists this machine's
  fonts and size 13. The geometry of the frames is checked, the contents are not.
- The size field's text.

Accepted: the pull-down arrow (hinted bitmap vs vector, `popup-small-pulldown@font-1`) and the
sizes list's right edge: `NSScrollView`'s bezel is closed, the reference's list is open on the
right (`listview.frame.openright`, passes in `font-1`). Recorded deviation: no open-right
scroll-view border yet.

Not in the reference: the colour panel, sheets and drawers (REFERENCE-SCREENS §5); they stay
unverified.

## font-2 (the sample pane open)

Scene `refcheck/scenes/appkit-fontpanel@font-2.plist` (live: `RefCheckApp fontpanel2`,
`NSFontPanel._showsPreview`): the white pane (y 17-117, edge to edge), captions 100 rows lower,
lists cut to y 148-185 and the size field above the sizes list. Passes. Masked: the pane's two
lines of text, list contents, and the sizes list's scroller (13 pt tall: ours draws its arrows,
the reference a bare track).
