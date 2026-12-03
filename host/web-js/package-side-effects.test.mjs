// The web build of an app whose package.json says `"sideEffects": false`: Exact's own modules that a bundle imports
// only to run (ts-link.js, symbols-link.js, image-link.js) stay in the page's bundle and the renderer's.
import { afterAll, expect } from 'bun:test';
import { spawnSync } from 'node:child_process';
import { mkdirSync, mkdtempSync, readFileSync, renameSync, rmSync, writeFileSync } from 'node:fs';
import { createServer } from 'node:http';
import { resolve } from 'node:path';
import { open } from '../../scripts/agent.mjs';
import { engineTests } from '../../scripts/coverage.mjs';
import { serveBuildTree } from '../web/serve.mjs';
import { webCompiler } from './module.mjs';

const ROOT = resolve(import.meta.dir, '../..');
const engineTest = await engineTests(['chromium']);
let scratch;
afterAll(() => { if (scratch) rmSync(scratch, { recursive: true, force: true }); });

/** The app built into its own `dist`, so that its package.json is the nearest one to what the build generates, then
 * moved to `name`. Every build is at one path: a development build's storage key holds the app's. Its page is rendered
 * at build, and asks its data module again when the picture has loaded. */
function build(name, fields) {
  const app = resolve(scratch, 'app'), dist = resolve(app, 'dist');
  mkdirSync(resolve(app, 'assets'), { recursive: true });
  writeFileSync(resolve(app, 'package.json'), JSON.stringify({ name: 'package-side-effects', private: true, ...fields }));
  writeFileSync(resolve(app, 'app.json'), JSON.stringify({ name: 'Package Side Effects', app: { id: 'test.package-side-effects', name: 'Package Side Effects' }, host: { web: {} } }));
  writeFileSync(resolve(app, 'assets/picture.svg'), '<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16"><rect width="16" height="16"/></svg>');
  writeFileSync(resolve(app, 'app.contract'), `routes nav
  home "/" render=build

component App
  state loads = 0
  resource message = message(loads) as shape string else empty()
  action loaded
    loads = loads + 1
  view
    column
      image "symbol:heart" width=16 height=16 alt="" testId="symbol"
      image "assets/picture.svg" width=16 height=16 alt="" load=loaded
      text \`\${loads}\` testId="loads"
      text message testId="answer"
`);
  writeFileSync(resolve(app, 'app.ts'), `export const grants = '';
export function answer(source: string, [loads]: [number]): string {
  if (source !== 'message') throw new Error('unknown source ' + source);
  return 'TypeScript read ' + loads;
}
`);
  const built = spawnSync(process.execPath, ['host/web-js/build.mjs', 'package-side-effects', '--out', dist, '--render', 'js'], { cwd: ROOT, env: { ...process.env, EXACT_APP_DIR: app }, encoding: 'utf8' });
  expect({ status: built.status, error: built.status ? built.stdout + built.stderr : '' }).toEqual({ status: 0, error: '' });
  renameSync(app, resolve(scratch, name));
  return resolve(scratch, name, 'dist');
}
/** What the build made: its files named by their content, the page it rendered, and the renderer's bundle. */
const written = dist => ({ files: JSON.parse(readFileSync(resolve(dist, 'routes.json'), 'utf8')).files, ...Object.fromEntries(['index.html', '.gen/server.js'].map(name => [name, readFileSync(resolve(dist, name), 'utf8')])) });

engineTest.chromium('an app whose package.json says "sideEffects": false builds what it builds without that, and its page shows its data, its picture and its symbol', async () => {
  if (webCompiler().cmd === 'cargo') throw new Error('build the compiler first: cargo build -p exact-web-js');
  mkdirSync(resolve(ROOT, 'target'), { recursive: true });
  scratch = mkdtempSync(resolve(ROOT, 'target/package-side-effects-'));
  // The same bytes whatever the package says.
  const unsaid = build('unsaid', {}), dist = build('side-effects-false', { sideEffects: false });
  expect(written(dist)).toEqual(written(unsaid));
  // The renderer's bundle ran the data module and drew the symbol.
  expect(written(dist)['index.html']).toContain('data-symbol-path="M');
  expect(written(dist)['index.html']).toContain('>TypeScript read 0<');

  const server = createServer((request, response) => serveBuildTree(dist, request, response));
  await new Promise(listening => server.listen(0, '127.0.0.1', listening));
  let session;
  try {
    session = await open({ host: 'web', url: `http://127.0.0.1:${server.address().port}/` });
    // The picture's load changes the argument, so the answer shown is one the page's own bundle asked for.
    await session.clock('until state loads == 1 within 10000');
    expect(await session.clock('settle')).toMatchObject({ settled: true });
    expect(await session.carrier.evaluate(`(() => {
      const shown = id => document.querySelector('[data-testid="' + id + '"]');
      return { answer: shown('answer').textContent, loads: shown('loads').textContent, symbol: !!shown('symbol').style.getPropertyValue('--exact-symbol-mask') };
    })()`)).toEqual({ answer: 'TypeScript read 1', loads: '1', symbol: true });
  } finally { await session?.close(); server.closeAllConnections(); await new Promise(closed => server.close(closed)); }
}, 60000);
