surfaces: web
agent: Claude Code, Claude Fable 5.2
task: the placements of a second widget kind failed to read on the web

### Rough
Shelf reads the placements of two widget kinds, each with a resource of its own
shape (`placedProgress`, `placedLibrary`). The web build decoded both by the
first resource's shape, so a placement of the Your Shelf widget
(`{"book": "seed-2"}`) was read as a Reading Progress choice and
`placedLibrary` failed: `the answer does not conform to its shape`. No test saw
it: the web has no implementation and answers an empty list, which fits both
shapes. It showed in a drive with `prefer extension widgets.placedWidgets=…`,
and with `PlacedLibrary`'s two fields in the other order. Exact's web build now
decodes each resource by its own shape, and the test "Stats lists the placed
widgets of both kinds" holds it on every host.

A drive prefers one value for `placedWidgets`, which answers both kinds, so it
must fit both shapes: a placement that names a shelf is refused, because the
Your Shelf widget has no shelf row. A test cannot give the two kinds different
placements.

### Lean in
`prefer extension` refuses a value where it is written and names the resource
whose shape does not take it, so no drive has to find a failed resource
afterwards.

### Needed
- widgets: provided, rough (see Rough)

### Checkpoints
- editing app.contract / app.ts: smooth
- driving the app (`exact.mjs agent`, `exact.mjs test`): rough (see Rough)
