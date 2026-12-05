# Recorded pointer streams

`chromium.json`, `firefox.json` and `webkit.json` record the pointer and touch event streams each
pinned browser engine dispatched while a pointer was held on a board whose pressed child was
removed, reordered, reparented, disabled or hidden (2,697 cells across 982 distinct streams:
Chromium 932, Firefox 885, WebKit 880).

Input was injected through CDP in Chromium, Juggler in Firefox and Playwright's macOS WebKit build.
The events are trusted browser dispatches; they do not substitute for hardware touch testing.

`../../pointer-replay.test.mjs` replays every recorded stream through both web pointer adapters
(`host/web-js/pointer.js` and `host/web/input-glue.js`'s `pointer`), checking that both agree,
comparing every contact's trace against `base-47bf44933.json` (captured from unmodified
`47bf44933`, verified identical across both adapters), and confirming that capture loss alone
cancels no held contact and no subsequent `pointerdown` is swallowed.
