// A list that opens at its end (`scroll-start="end"`) is put back there when its route arrives at another path with no
// fragment (fragment.js `arrive`, LLP 1153 D5.1). One compiled plan runs on each web target over its Caltrain dist
// (EXACT_WEB_DIST, built with `EXACT_WEB_LINK=all bun host/web/build.mjs caltrain-web --wasm`, and EXACT_WEB_JS_DIST):
// the JS target's list answers for itself (`$list`), the wasm host's by its `data-scrollstart`.
import { expect } from 'bun:test';
import { spawnSync } from 'node:child_process';
import { existsSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { resolve } from 'node:path';
import { chromium, webNeeds } from '../../../scripts/agent-launch.mjs';
import { open } from '../../../scripts/agent.mjs';
import { resolveApp } from '../../../scripts/app.mjs';
import { need } from '../../../scripts/coverage.mjs';
import { EXE } from '../../../scripts/paths.mjs';
import { jsTargetBuild } from '../serve.mjs';

const ROOT = resolve(import.meta.dir, '../../..');
const compiler = resolve(process.env.CARGO_TARGET_DIR ?? resolve(ROOT, 'target'), `debug/contract${EXE}`);
// The Chromium the driver launches for Caltrain, whose GPU module needs the full build.
const { unavailable } = chromium({ needs: webNeeds(resolveApp('caltrain')) });
const SOURCE = `routes nav
  home "/"
    other "/other"

component App
  action swap
    nav = replace(nav, "/other")
  view
    main navigationKey=\`\${top(nav).id}\` width="100%" height="100%"
      for e in stack(nav) key=e.id
        column navigationKey=\`\${e.id}\` position="absolute" inset=0 display="flex" flex-direction="column"
          button press=swap testId="swap"
            text "Swap"
          text e.name testId="page"
          list virtualized=true scroll-start="end" estimated-item-height=40 testId="thread" flex=1 min-height=0 width="100%"
            for n in range(200) key=n
              text \`line \${n}\` height=40
`;

for (const [runtime, named] of [['wasm', 'EXACT_WEB_DIST'], ['js', 'EXACT_WEB_JS_DIST']]) {
  const dist = process.env[named];
  const missing = !dist ? `no ${runtime} dist of Caltrain: name one with ${named}`
    : existsSync(compiler) ? null : 'no debug compiler: cargo build -p contract --bin contract';
  const check = unavailable ? need('chrome', unavailable) : need('fixture', missing);
  check(`${runtime}: a list that opens at its end is there again when its route arrives at another path`, async () => {
    expect(jsTargetBuild(resolve(dist)), `${named} names a build of the other target`).toBe(runtime === 'js');
    const dir = mkdtempSync(resolve(tmpdir(), 'exact-list-arrival-'));
    let session;
    try {
      const source = resolve(dir, 'app.contract'), plan = resolve(dir, 'app.plan');
      writeFileSync(source, SOURCE);
      const built = spawnSync(compiler, ['build', source, '-o', plan], { cwd: ROOT, encoding: 'utf8' });
      expect(built.status, built.stderr).toBe(0);
      session = await open({ host: 'web', plan, webDist: resolve(dist), size: [600, 800] });
      const { evaluate } = session.carrier, list = `document.querySelector('[data-testid="thread"]')`;
      const read = () => evaluate(`(() => {
        const el = ${list};
        return { top: el.scrollTop, end: el.scrollHeight - el.clientHeight, page: document.querySelector('[data-testid="page"]').textContent, url: history.state?.url };
      })()`);
      // What the page shows once the list has next scrolled after `act`. The clock does not wait for that scroll:
      // fragment.js loads at a page's first arrival.
      const afterScroll = async act => {
        await evaluate(`void (globalThis.scrolled = new Promise(done => ${list}.addEventListener('scroll', () => done(), { once: true })))`);
        await act();
        await evaluate('scrolled', 30000);
        await session.clock('settle');
        return read();
      };
      await session.clock('settle');
      const { top, end } = await read();
      expect(end).toBeGreaterThan(3000);
      expect(top).toBe(end);
      // The reader scrolls away, so that a list at its end afterwards was put there.
      expect((await afterScroll(() => evaluate(`${list}.scrollTop = 3000`))).top).toBe(3000);
      expect(await afterScroll(() => session.tap('swap'))).toEqual({ top: end, end, page: 'other', url: '/other' });
    } finally {
      await session?.close();
      rmSync(dir, { recursive: true, force: true });
    }
  }, 120000);
}
