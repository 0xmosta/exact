surfaces: macos
agent: Claude (Fable 5.2), with Codex (GPT-6.2 Sol) writing the host change
task: Say where the Safe areas section's full-screen cover is shown on the Mac, once the host covers the window with it.

### Rough

On the Mac the section's cover was laid out in the list column's view while the section's page stayed in the
detail's pane, so it covered neither the window nor the page it stood over, and the section described that as
filling "the sidebar's pane beside the page". The host now shows a full-screen route over every pane of the window
(LLP 1115.002 D7.6). The two sentences that described the old place say the new one.

### Lean in

Nothing in the app changed but its words: the route says `navigationPresentation="fullscreen"` and the host places
it. Under the app's `viewport-fit="cover"` the cover runs under the title bar and reads the bar as its top inset, as
the page does.

### Needed

- safe areas: provided

### Checkpoints

- driving the app (`agent.mjs macos --app ui-gallery --chrome platform`, 1200 x 800; Safe areas, then Full-screen
  cover): smooth. `screenshot <png> window` shows the cover over the list's column and the page, its readout says
  top 52 and 0 on the other edges, and Done returns to the section.
