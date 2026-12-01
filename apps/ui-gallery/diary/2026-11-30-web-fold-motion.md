surfaces: web (Safari on the iPhone Duo simulator, iOS 27.1, with Safari's Device Posture and Viewport Segments flags), ios
agent: Claude (Opus 5.5)
task: Move the gallery's split to the fold and back as the Duo folds and opens, on the web as UIKit moves it natively.

### Rough

On the web the split's columns jumped to the fold in one frame. Natively they spring there: a film of the iOS app's split on the Duo simulator, at 60 frames a second, fits a critically damped spring at √439 a second, the one Duo Lab's panes take. The gallery writes nothing for this; Exact's web host now moves the columns itself.

Two things showed only in Safari, found with a page probe that logged each frame's segments and column edges and a film of the simulator's inner display. A move started where a fold reaches the page, a media query's `change` event, was missing from that frame, which painted the columns at their new place before they sprang back. And in 1 of 20 opens Safari reported one segment to script while the segment media query still counted two, and the host read both, ending the split for that moment, so the columns jumped without moving. Each is fixed in Exact, with a test that fails without it.

On the iOS 27.1 simulator a fold reaches Safari's pages only with its Device Posture and Viewport Segments feature flags on; without them a fold changes nothing on the page. Opening and closing the Duo resizes the page, which places the columns at once, as a resize places every layout.

### Lean in

Nothing in the gallery's contract: the split, its columns at the fold and now their motion are the platform's.

### Needed

- a fold's segments in the browser: provided behind Safari's feature flags
- a split's column motion at a fold: provided by Exact (web host), as UIKit provides it natively

### Checkpoints

- filming the native split and Safari on the Duo simulator: smooth (`simctl io recordVideo --display=3`, frames at their own times)
- web build: smooth
