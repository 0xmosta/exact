surfaces: ios, web
agent: Claude Code (Claude Opus 5.5)
task: Let the Keyboard, Far Focus and Scroll lists span the display on iOS, and find why Panes' and Arrange's panes stop short of the bars.

### Rough

Lists narrowed to a readable width by margins on the list put UIKit's collection view, and the bar's scroll edge effect over it, 32 points in from the open Duo's edge. Saying nothing gives UIKit's own card margins, those of a stock inset-grouped UIKit list on the same Duo.

Where UIKit draws a list, Exact's boxes for the list and its rows are not UIKit's: checking the lists took the collection view's frame from `layout <list>`'s native subviews and a card's from its row's `native.groupedList.frame`.

Turning a route's clearance off so the panes span the display, with each pane padding by `var(--exact-safe-area-inset-*)`, placed them right at rest but took them off UIKit's adjustment, so a bar that changes height would move their content with it. The guide's arrangement recipe stays for Split and Overlay; in Split the host stops UIKit's arranged panes above the home indicator, and in Authored mode it stops side-by-side panes of the app's own above it too (queued, with the order of events logs showed).

Moving Panes' description into its first pane let its panes start under the bar in Split, closed and opened flat, but then the Activity pane came back at its top, its count kept, in 2 of 12 smoke runs (queued).

### Lean in

The guide's arrangement recipe, and a list that says nothing about its width.

### Needed

- arranged panes and side-by-side scrollers that take a route's edges: not yet (queued, with the Safe Areas session)
- a pane that keeps its scroll as it moves into UIKit's arrangement: not yet (queued)

### Checkpoints

- the Duo smoke's lab leg, which checks the three lists' collection views and the Keyboard list's cards in every pose, Duo Lab's web and iOS tests, `scripts/duo/fold.test.contract` and `duo-panes.test.mjs`: smooth on this change
- the Duo smoke's arrangement leg: smooth on this change; with Panes' description moved into its first pane it failed "pane 2 stays scrolled" in 2 runs of 12 (queued)
