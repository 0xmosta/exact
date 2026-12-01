// A fold's move of a split's columns, in WebKit, which delivers a fold to the projection in a media query's `change`
// event during a frame's rendering steps (split-motion.js `hold`)
import { afterAll, expect } from 'bun:test';
import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { suiteBrowser } from '../../../scripts/agent-launch.mjs';
import { browserMissing } from '../../../scripts/agent-playwright.mjs';
import { need } from '../../../scripts/coverage.mjs';
import { withLook } from '../look.mjs';
import { serveModules } from './module-server.mjs';

const check = need('webkit', await browserMissing('webkit'));
const style = withLook(readFileSync(resolve(import.meta.dirname, '../index.html'), 'utf8')).match(/<style>[\s\S]*?<\/style>/)[0];
const abs = 'position:absolute;inset:0;display:flex;flex-direction:column';
// A split's list and its detail, as wide.test.mjs writes them. A change of the colour scheme stands for the fold's
// media query: its `change` sets the agent's fold substitute, the iPhone Duo's segments at 130°, and projects. Each
// frame records where the list ends.
const page = `<!doctype html>${style}<div id="exact-root"><main id="nav" navigationKey="2" navigationBack="back" style="width:100%;height:100%;position:relative">
  <div navigationKey="1" id="r1" style="${abs}" navigationSplit="split"><header><h1>People</h1></header><div data-exact-list role="list"><button data-exact-router-press="true">Bo</button></div></div>
  <div navigationKey="2" id="r2" style="${abs}"><header><h2>Bo</h2></header><div>Bo</div></div></main></div>
<script type="module">
  import { navigation } from './navigation.js';
  const root = document.getElementById('exact-root'), list = document.getElementById('r1');
  navigation.connect(root, () => false, () => {}, () => {}, null, () => false, false);
  navigation.project(root, () => {});
  window.ends = [];
  matchMedia('(prefers-color-scheme: dark)').addEventListener('change', () => {
    globalThis.exact = { foldSubstitute: { posture: 'folded', cols: 2, rows: 1, rects: [[0, 0, 456, 800], [496, 0, 455, 800]] } };
    navigation.project(root, () => {});
    ends.push('fold');
    (function frame() { ends.push(list.getBoundingClientRect().width); ends.length < 60 && requestAnimationFrame(frame); })();
  });
  window.ready = true;
</script>`;
const server = await serveModules({ '/': [page, 'text/html'] });
afterAll(() => server.close());

check('in WebKit, a fold delivered during a frame moves the list from where it showed, in that frame and every one after', async () => {
  const browser = await suiteBrowser('webkit');
  const view = await browser.newPage({ viewport: { width: 951, height: 800 }, colorScheme: 'light' });
  try {
    await view.goto(server.url);
    await view.waitForFunction(() => window.ready && document.getElementById('r1').getBoundingClientRect().width === 320);
    await view.emulateMedia({ colorScheme: 'dark' });
    await view.waitForFunction(() => window.ends.length >= 60);
    // The list ends at 320, then at each frame further along the spring, never back and never at its new end early
    const ends = (await view.evaluate(() => window.ends)).slice(1).map(Math.round);
    expect(ends[0]).toBeLessThan(330);
    expect(ends.every((end, i) => i === 0 || end >= ends[i - 1])).toBe(true);
    expect(ends.at(-1)).toBe(456);
  } finally {
    await view.close();
  }
}, 60000);
