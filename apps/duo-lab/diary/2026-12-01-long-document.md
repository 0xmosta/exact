surfaces: web
agent: Claude Code (Claude Opus 5.5)
task: Find why the long document takes long to load on the web, and fix it.

### Rough

On a cold load in WebKit the long document's 155 Markdown blocks mounted as raw text, waited for the parser, and then drew into the page, where each node inserted cost WebKit about 0.7 ms: 744 insertions took 536 ms. The build bakes the Markdown it knows into the page, but it did not follow a `for` row's item to its list, so none of these blocks was baked. It does now, and the document draws as it mounts.

The cost per insertion comes from the web look's `:has()` rules that make a sheet a dialog: their argument tests a list item's `:first-child` two levels above its last compound, and WebKit checks them again on every insertion into a page with many list items (queued).

### Lean in

The build's baked Markdown (`compileReaders`), and building a block's pieces before putting them in the page.

### Needed

- a form of the sheet-as-dialog rules that WebKit checks again only near a sheet: not yet (queued)

### Checkpoints

- finding the cost in WebKit: Playwright's WebKit has no profiler, so timing DOM calls and deleting stylesheet rules one at a time found it
