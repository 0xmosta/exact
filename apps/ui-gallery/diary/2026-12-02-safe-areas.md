surfaces: iOS (iPhone 18 Pro simulator, iOS 27.0; iPhone Duo simulator, iOS 27.1), web (Chromium)
agent: Claude (Opus 5.5)
task: A Safe areas section that shows how each container sets the safe area of the screen it holds, as UIKit gives each view controller its own.

### Rough

A screen's safe area is its container's on iOS: the navigation bar, a toolbar, a search field UIKit moves to the bottom, a sheet, a popover and a full-screen cover each change it. Nothing in the gallery showed the numbers, so a reader could not see where they come from. The agent driver's default `--chrome agent` draws the authored header in place of UIKit's bars, so a screen under a navigation bar read only the status bar until the drive asked for `--chrome platform`. Each drive relaunches the app into the screen it saved, so a scenario is opened and read within one drive.

### Lean in

Each numbered scenario reads its own insets from boxes sized by `var(--exact-safe-area-inset-*)`, with a `resize` handler, and a presented one that clears none of them itself (`-exact-safe-area="none"`) draws them as strips. Driven with UIKit's bars, as top, right, bottom and left:

- iPhone 18 Pro simulator, iOS 27.0, upright: a pushed screen 116, 0, 34, 0; with the toolbar, or the search field UIKit carries to the bottom, 116, 0, 86, 0; a full-screen cover 62, 0, 34, 0; a sheet, a form or page sheet, an edge-attached sheet, the inspector and the popover that adapts all land as sheets, 122, 0, 34, 0; the popover that stays one 116, 0, 0, 0; each arranged pane, laid out by CSS on iOS 27.0 under the cover's bar and large title, 168, 0, 34, 0.
- iPhone Duo simulator, iOS 27.1, open flat: a pushed screen 82, 84, 34, 320, the 320 being the sidebar UIKit floats over the page; with the toolbar 82, 84, 82, 320; the search field stays in the bar, 82, 84, 34, 320; a full-screen cover 0, 84, 34, 0, the status bar in the strip; a sheet 74, 0, 34, 0; the inspector, a column, 134, 84, 34, 0.
- iPhone Duo simulator, iOS 27.1, closed: a pushed screen 82, 84, 34, 0; a sheet 74, 76, 34, 0.
- Chromium, with no inset: the section's page and the scenarios read 0, 0, 0, 0, but the transparent bar's, whose top is its bar's 56; the List scenario shows row positions, not numbers. With the browser's insets set to 47 at the top, 34 at the bottom and 20 on each side: a full-screen cover and a popover read all four; a sheet 0 at its top, the sides and the bottom in a narrow window, and none in a wide one, as a card; the Inspector in a 1000 CSS px window is a column beside the page and reads 0 on every edge.

The strips of the presented scenarios were measured from screenshots against their readouts, in light and dark, each strip's depth its readout's number in the presented screen's own points:

- iOS: on the iPhone 18 Pro and the iPhone Duo open and closed, seven scenarios (Full-screen cover, Sheet, Form sheet, Edge-attached sheet, Inspector and both popovers), each opened from its button: 42 screens.
- Chromium: at 390 × 844 and 1000 × 800 CSS pixels with insets of 47 at the top, 34 at the bottom and 20 on each side, six scenarios (the iPhone's but the Edge-attached sheet), the popovers opened from their buttons and the others by address: 24 screens.

Page sheet and Arranged panes were left out of the strip measurements; their readouts are above. On the iPhone 18 Pro a sheet at its medium detent is laid out 402 points wide and drawn at 386, so its strips, 122 and 34 points deep in the sheet, are 96% of that on the screen.

### Needed

- the container's safe area as a box reads it: provided by `var(--exact-safe-area-inset-*)` (LLP 1123 D9)
- a box's size in logic: provided by `resize` (the element resize event)
- the window's `env()` beside it inside a route: the compiler warns for it (`lower-env-in-owner`), so the section explains the difference rather than measuring both

### Checkpoints

- reading each container's insets on iOS: smooth once the drive used UIKit's bars
- a large title on a pushed screen: rough (UI Gallery's pushed screens show inline titles, so the navigation bar scenario says "where UIKit shows one")
- a tab bar: rough (UIKit makes one only of a root tablist, and the compiler keeps every route of a tabbed root in a tab panel, so a tab bar scenario would make UI Gallery itself a tab container; the section points to Duo Lab, whose screens are tabs)
- the driver's `back` on the inspector: it refuses where the inspector is a column, so a drive closes presentations with their Done
- the forms that wait for LLP 1123's owner layout (a box's own safe area where a bar covers only part of it, and the safe-area padding, extra insets and bars an app declares): named on the section's page, not shown
