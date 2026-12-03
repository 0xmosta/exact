surfaces: web, ios
agent: Claude Code (Claude Opus 5.5)
task: Keep Fold's content off the crease in Safari, slide its detail to the fold, drop the line's shadow.

### Rough

Safari on the iPhone Duo simulator (iOS 27.1, with its Device Posture and Viewport Segments flags on) reports the fold as two halves with no band, where UIKit reports a 40-point band (the crease and 20-point margins for interactive content), so half the band was 0 in Safari and Fold's content moved to the crease. `docs/recipes/foldables.md` said Safari reports no hinge; it now says to keep controls outside any reported band and at least 20 points from the crease.

A layout transition on a box that only changes size and paints nothing shows no motion on the web, which moves a size change with a stand-in painting the box's own background, border and shadow; Fold's list dropped its spring, and the detail, which paints its line and background, slides.

### Lean in

`-exact-layout-transition` with the fold's spring, as Panes and the tabs already move.

### Needed

Nothing new.

### Checkpoints

- `duo-panes.test.mjs`, Duo Lab's web and iOS tests, the fold tests and the Duo smoke's lab and arrangement legs: smooth
