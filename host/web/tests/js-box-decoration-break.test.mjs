// CSS Fragmentation 3 §5.1 (`box-decoration-break`, LLP 1093 §5): web-js
// emits both `-webkit-box-decoration-break` and `box-decoration-break` on
// static and bound inline spans, and a real browser clones padding and borders
// onto every wrapped fragment.
import { test, expect, afterAll } from 'bun:test';
import { spawnSync } from 'node:child_process';
import { mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { resolve } from 'node:path';
import { renderer } from '../../web-js/render.mjs';
import { fileURLToPath } from 'node:url';

const ROOT = resolve(fileURLToPath(new URL('../../..', import.meta.url)));
const dir = mkdtempSync(resolve(tmpdir(), 'exact-js-box-dec-break-'));
afterAll(() => rmSync(dir, { recursive: true, force: true }));

test('box-decoration-break emits both prefixed and unprefixed CSS and clones wrapped fragments in Chromium', async () => {
  writeFileSync(resolve(dir, 'app.json'), JSON.stringify({ name: 'BreakClone', app: { id: 'com.example.breakclone', name: 'BreakClone' }, host: { web: {} } }));
  writeFileSync(resolve(dir, 'app.contract'), [
    'component App',
    '  state mode = "clone"',
    '  view',
    '    column width=150',
    '      text font-size=16 font-family="monospace"',
    '        text "alpha beta gamma" testId="cloned" box-decoration-break="clone" padding="0 10px" border="4px solid #cc0000" border-radius=8 background-color="#ffee88"',
    '      text font-size=16 font-family="monospace"',
    '        text "alpha beta gamma" testId="bound" box-decoration-break=mode padding="0 10px" border="4px solid #0066cc" border-radius=8 background-color="#ddeeff"',
    '',
  ].join('\n'));
  const dist = resolve(dir, 'dist');
  const build = spawnSync(process.execPath, ['host/web-js/build.mjs', 'breakclone', '--out', dist, '--render', 'js'], {
    cwd: ROOT,
    encoding: 'utf8',
    env: { ...process.env, EXACT_APP_DIR: dir },
  });
  expect(build.status, build.stderr).toBe(0);
  const { html } = await renderer(dist)('/');
  expect(html).toContain('-webkit-box-decoration-break:clone;box-decoration-break:clone;');
  // Verify the built HTML renders cloned wrapped fragments in a real browser.
  const { chromium } = await import('playwright-core');
  const browser = await chromium.launch({ channel: 'chrome' });
  try {
    const page = await browser.newPage();
    await page.setContent(html);
    const rects = await page.evaluate(() =>
      [...document.querySelector('[data-testid="cloned"]').getClientRects()].map(r => ({
        left: Math.round(r.left),
        width: Math.round(r.width),
      }))
    );
    expect(rects.length).toBeGreaterThanOrEqual(2);
    // Every wrapped fragment has full border+padding box width (> text alone) and starts at left=0.
    for (const r of rects) {
      expect(r.left).toBe(0);
      expect(r.width).toBeGreaterThan(50);
    }
  } finally {
    await browser.close();
  }
}, 120000);
