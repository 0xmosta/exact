surfaces: ios, web
agent: Claude Code (Claude Opus 5.5)
task: Let Panes' panes start under UIKit's bar, so their content scrolls under it.

### Rough

Panes' description of the chosen layout stood between UIKit's bar and the panes, so nothing scrolled under the bar. The move needs UIKit's arrangement, iOS 27.1: before it Panes offers no Split or Overlay and keeps its line under the bar, as the web does. The bar's subtitle would have been the natural home, but UIKit drops the title and its subtitle on the closed Duo to fit Split, Overlay and Authored beside them, so the description opens the first pane instead and scrolls away with it.

With the panes at the route's top, the arrangement smoke had lost the Activity pane's scroll after Authored mode in 2 runs of 12 on 2026-12-01. On `19769293ec` with this change applied it passed 32 runs of 32, 16 with the pane's saved scroll traced through `hiddenScroll`, so there was no failing order to keep; `QUEUE.md` says what to trace if it comes back.

### Lean in

UIKit's split insets each pane's content below its bar on its own once the pane starts at the route's top: the route needs only the arrangement recipe's `-exact-safe-area="left right"`.

### Needed

none

### Checkpoints

- moving the description: smooth
- reproducing the scroll loss: rough (32 smoke runs, none failed)
