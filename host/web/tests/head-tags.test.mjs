// The wasm host's twin of host/web-js/head-tags.test.mjs: a moved page's head tags are those the render host writes
// for its view (document-glue.js `documentHead`). A plan runs here as conform runs a synthetic one, on a wasm
// Caltrain dist, so the app's name and origin are Caltrain's.
import { expect } from 'bun:test';
import { existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { spawnSync } from 'node:child_process';
import { tmpdir } from 'node:os';
import { resolve } from 'node:path';
import { open, assertWebDistApp } from '../../../scripts/agent.mjs';
import { chromium, refuseStale, suiteBrowser, webChanges } from '../../../scripts/agent-launch.mjs';
import { resolveApp } from '../../../scripts/app.mjs';
import { EXE } from '../../../scripts/paths.mjs';
import { jsTargetBuild } from '../serve.mjs';
import { need } from '../../../scripts/coverage.mjs';
import { fileURLToPath } from 'node:url';

const ROOT = resolve(fileURLToPath(new URL('../../..', import.meta.url)));
const target = resolve(process.env.CARGO_TARGET_DIR ?? resolve(ROOT, 'target'));
const wasmDist = resolve(process.env.EXACT_WEB_DIST ?? resolve(ROOT, 'host/web/dist'));
const contract = resolve(target, `debug/contract${EXE}`), render = resolve(target, `debug/caltrain-render${EXE}`);
const app = resolveApp('caltrain');

async function prerequisite() {
  const { unavailable } = chromium();
  if (unavailable) return ['chrome', unavailable];
  // The wasm build makes the renderer as it renders the dist's own pages.
  for (const [file, build] of [[contract, 'cargo build -p contract'], [render, 'bun host/web/build.mjs caltrain-web --wasm']]) {
    if (!existsSync(file)) return ['fixture', `${file} is missing; run ${build}`];
  }
  try {
    await assertWebDistApp(wasmDist, app);
    if (jsTargetBuild(wasmDist)) return ['fixture', `${wasmDist} is a JS-target build; this test reads the wasm target (bun host/web/build.mjs caltrain-web --wasm)`];
    refuseStale('web', resolve(wasmDist, '.exact-build.json'), webChanges(wasmDist, app).all, 'bun host/web/build.mjs caltrain-web --wasm');
  } catch (error) { return ['fixture', error.message]; }
  return null;
}
const missing = await prerequisite();
const check = need(...(missing ?? ['chrome', null]));

const MOVES = `routes nav
  home "/"
  settings "/settings"
  plain "/plain"

component App
  view
    column
      if top(nav).name == "home"
        head title="Home" description="The home page" robots="noindex" canonical="/" image="/home.png"
        link href="/settings" testId="settings"
          text "Settings"
      if top(nav).name == "settings"
        link href="/plain" testId="plain"
          text "Plain"
      if top(nav).name == "plain"
        text "Plain"
`;
const VIEW_TAGS = 'meta[name="description"], meta[name="robots"], link[rel="canonical"], meta[property^="og:"], meta[name^="twitter:"]';
const viewTags = `[...document.head.querySelectorAll(${JSON.stringify(VIEW_TAGS)})].map(e => [e.getAttribute('property') ?? e.getAttribute('name') ?? e.rel, e.getAttribute('content') ?? e.getAttribute('href')])`;

check('the wasm host: a moved page\'s head is the head a render of its view has', async () => {
  const dir = mkdtempSync(resolve(tmpdir(), 'exact-head-tags-')), source = resolve(dir, 'app.contract'), plan = resolve(dir, 'app.plan');
  const run = args => { const r = spawnSync(args[0], args.slice(1), { cwd: ROOT, encoding: 'utf8' }); expect(r.status, r.stdout + r.stderr).toBe(0); return r.stdout; };
  let session, suite;
  try {
    writeFileSync(source, MOVES);
    run([contract, 'build', source, '-o', plan]);
    const { name, origin } = app.manifest.app;
    suite = await suiteBrowser();
    const parser = await suite.newPage({ javaScriptEnabled: false });
    const rendered = {};
    for (const path of ['/', '/settings', '/plain']) {
      await parser.setContent(JSON.parse(run([render, '--plan', plan, '--name', name, '--origin', origin, '--shell', resolve(ROOT, 'host/web/index.html'), path]).trim().split('\n').at(-1)).page);
      rendered[path] = await parser.evaluate(viewTags);
    }
    expect(rendered['/'].map(([tag]) => tag)).toEqual(['description', 'robots', 'canonical', 'og:type', 'og:site_name', 'og:title', 'og:description', 'og:url',
      'og:image', 'twitter:card', 'twitter:title', 'twitter:description', 'twitter:image']);
    expect(rendered['/settings']).toContainEqual(['og:url', `${origin}/settings`]);

    session = await open({ host: 'web', plan, webDist: wasmDist, size: [600, 800] });
    // The glue that writes the tags loads after a paint, which the agent's clock does not make.
    const at = async path => {
      await session.clock('settle');
      for (let i = 0; i < 100 && (await session.carrier.evaluate(`document.head.querySelector('meta[property="og:url"]')?.content`)) !== origin + path; i++) await new Promise(r => setTimeout(r, 50));
      return session.carrier.evaluate(viewTags);
    };
    expect(await at('/')).toEqual(rendered['/']);
    await session.tap('settings');
    expect(await at('/settings')).toEqual(rendered['/settings']);
    // Between two views with no head, the address alone moves.
    await session.tap('plain');
    expect(await at('/plain')).toEqual(rendered['/plain']);
    // The browser's Back: flat routes have none beneath them for the app's.
    await session.carrier.evaluate('history.back()');
    expect(await at('/settings')).toEqual(rendered['/settings']);
    await session.carrier.evaluate('history.back()');
    expect(await at('/')).toEqual(rendered['/']);
  } finally {
    await session?.close(); await suite?.close();
    rmSync(dir, { recursive: true, force: true });
  }
}, 180000);
