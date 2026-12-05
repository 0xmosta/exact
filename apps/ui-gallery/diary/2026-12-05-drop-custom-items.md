surfaces: macos, ios
agent: Claude (Opus 5.5)
task: Show the custom items a drop carries in the drag page's drop zone, and test them.

### Rough

To list custom items the zone had to declare `dropAccept`: left out, a target takes files, text and links but never
custom data. So the zone now names all four, `"files, text/plain, text/uri-list, x-exact/landmark"`, to keep taking
what it took before. Named types also change how an Apple host hands over a text file: the omitted rule gives only its
words, and a named `files` takes the file itself (`host/apple/Sources/ExactDragIn/DropItems.swift`).

### Lean in

`e.items` gives each custom item with its index in the drag, so one `map` and `join` show every item in its place,
the empty value too.

### Needed

- none

### Checkpoints

- macOS build: `bun host/apple/build.mjs ui-gallery`
- driving the app (`bun scripts/agent.mjs macos --app ui-gallery --test apps/ui-gallery/drag.test.contract`, and the
  same on `ios`): the new test drops a file, text and two `x-exact/landmark` items, the first empty, and reads them at
  indices 2 and 3.
