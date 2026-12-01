surfaces: web (iOS Safari on an iPhone Duo with an HDR display)
agent: Claude (Opus 5.5)
task: On the web, Typography's HDR text rows looked like plain white.

### Rough

They are plain white on the web on purpose: the web build refuses `rec2100-*` colors, which no browser draws (LLP 1100), so `hdrWhite` gives the web `#ffffff`. Nothing on the page said so, so the rows read as a defect. Out-of-range colors that browsers do parse, `color(srgb-linear 4 4 4)` and `color(display-p3 2 2 2)`, a glow in the first included, drew no brighter than `#ffffff` in Safari on the Duo, beside an HDR picture that glowed.

### Lean in

The section says, under the HDR rows wherever they are plain white, that text shows in HDR on Apple platforms and why it does not here.

### Needed

- HDR text on the web: not possible in today's browsers (none draws text brighter than SDR white)

### Checkpoints

- testing HDR text on the phone: smooth (a plain HTML probe with an HDR picture as the reference and each color form in a row; a simulator shows no HDR)
