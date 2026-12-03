surfaces: web (Chromium)
agent: Claude (Fable 5.2), with Codex (GPT-6.2 Sol) writing the change
task: Take the Safe areas section's own clearance of the top inset out of its web headers, once the web host's bar clears it.

### Rough

Under `viewport-fit="cover"` with a top inset of 47, the web host drew a route's bar at the window's top, so the
section's page had its Back and title at about y 26, inside the band. The pushed scenarios worked around it in the
app: a pushed header padded by `env(safe-area-inset-top)`, and the transparent bar's header moved down by
`margin-top` and pulled its scroller back up by `margin-bottom` at a fixed 56 px height, so that the host's
measurement of the bar added the inset once. Moved by a margin, the bar's ground did not reach the band:
scrolled, the rows showed through the top 47 px.

Those margins also hid a fault in the host. With them gone, the picture under the transparent bar started below the
bar: the route scrolls the page at a phone's width, and the host placed the page's scroller where it stood before the
clear bar's height was written, a frame after the bar is marked, and kept it there. The host now places what follows
a clear bar as drawn under it (`host/web/navigation/page-scroll.js`), and the section's test checks that the picture
starts at the window's top.

### Lean in

The web host's bar now pads its top by the band its route lies in, so a `header` with nothing said clears the status
bar, and a transparent bar's ground covers the band once the content scrolls under it. The pushed scenarios' headers
say only their side padding on the web. A browser popover's header still pads by the window's inset it reads, which
the host's bar leaves out of a popover, as a popover stands by its anchor.

### Needed

- safe areas: provided (the web host's bar clears its route's top inset; a box reads `var(--exact-safe-area-inset-*)`)

### Checkpoints

- driving the app (`agent.mjs web`, `prefer safe-area "47 16 34 24"`, 390 x 844): smooth. The transparent bar's
  header is 52.59 CSS px at a zero inset and 99.59 at 47, and the scenario's readout reads top 53 and top 100, where
  the fixed 56 px header read 56 and 103.
