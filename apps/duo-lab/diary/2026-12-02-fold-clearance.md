surfaces: web, ios
agent: Claude Code (Claude Opus 5.5)
task: Keep Panes' web panes and the note screen at least 20 points off a fold with no band, as Fold's scrollers are.

### Rough

Safari on the iPhone Duo simulator (iOS 27.1, with its Device Posture and Viewport Segments flags on) reports the fold as two segments with no band, so Panes' panes and the note screen, whose content sits 16 points inside a segment's edge, kept it 16 points from the crease. An edge that meets the fold now pads `max(16px, 20px - half the band)` (`foldPaddingX` and `foldPaddingY` in `arrangement.contract`), which stays 16 points with UIKit's 40-point band. Side by side, both side edges of a pane take it, as the reading direction picks which one meets the fold; folded like a laptop, both ends of the note sheet take it, since a padding's percentages are of the width and so cannot tell whether the sheet is lifted onto the upper segment.

In a window too short for them, as an 800 by 340 one with the fold at 220, the lifted sheet's fields overflowed its padding onto the fold, as they did with 16 points of it. They now scroll inside the sheet below its handle, in a scroller that holds the side and bottom padding, as Fold's scrollers hold theirs; the handle keeps the side clearance as margins, so its draggable box stays off the crease.

### Lean in

`env(viewport-segment-*)` in a `max()` gives the padding from the band the browser reports, with no script.

### Needed

none

### Checkpoints

- padding the edges that meet a fold: smooth (Chromium's emulated folds with a 40-pixel band and with none)
- in Safari, folded like a book at 130°: the nearest edges of Panes' inputs are 20.2 points from the crease, and the note screen's Back button, title field and textarea start 20.2 points after it
- the short window's lifted sheet: rough (its fields overflowed before they scrolled)
