// Web JS target: `globalThis.fetch` is already a function (not `null` / `"object"`)
// while `app.ts` and its dependencies load, and aliases captured at import time
// work inside answers in both granted and refused-fetch builds (#2496).
import { afterAll, expect, test } from 'bun:test';
import { spawnSync } from 'node:child_process';
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { resolve } from 'node:path';
import { suiteBrowser } from '../../scripts/agent-launch.mjs';

const root = resolve(import.meta.dir, '../..');
const tempDirs = [];
let browser;
afterAll(async () => {
  await browser?.close();
  for (const dir of tempDirs) rmSync(dir, { recursive: true, force: true });
});

async function runCase({ granted, production }) {
  const dir = mkdtempSync(resolve(tmpdir(), 'exact-fetch-global-'));
  tempDirs.push(dir);
  mkdirSync(resolve(dir, 'assets'), { recursive: true });
  writeFileSync(resolve(dir, 'assets/data.json'), JSON.stringify({ ok: true }));
  writeFileSync(resolve(dir, 'app.json'), JSON.stringify({ name: 'Fetch Global', app: { id: 'com.exact.fetchglobal', name: 'Fetch Global' } }));
  writeFileSync(resolve(dir, 'app.contract'), `
shape Out
  text: string

component App
  resource out = probe() as shape Out else empty(text="loading")
  view
    text out.text testId="out"
`);
  // Mimics @growthbook/growthbook: checks `typeof globalThis.fetch === "function"`
  // and binds `globalThis.fetch` at top-level module evaluation time.
  writeFileSync(resolve(dir, 'dep.ts'), `
export const depType = typeof globalThis.fetch;
export const depSame = globalThis.fetch === fetch;
export const boundFetch = typeof globalThis.fetch === 'function' ? globalThis.fetch.bind(globalThis) : null;
`);
  writeFileSync(resolve(dir, 'app.ts'), `
import { depType, depSame, boundFetch } from './dep';
export const grants = ${JSON.stringify(granted ? 'net.fetch http://127.0.0.1' : '')};
const appType = typeof globalThis.fetch;
export async function answer(source: string) {
  if (source !== 'probe') throw new Error('unknown ' + source);
  const res = boundFetch ? await boundFetch('/assets/data.json') : null;
  const body = res ? await res.text() : 'no-fetch';
  return { text: [depType, String(depSame), appType, body].join('|') };
}
`);
  const out = resolve(dir, 'dist');
  const args = ['host/web-js/build.mjs', 'fetch-global', '--out', out, '--render', 'none', ...(production ? ['--production'] : [])];
  const built = spawnSync(process.execPath, args, { cwd: root, env: { ...process.env, EXACT_APP_DIR: dir }, encoding: 'utf8' });
  expect(built.status, built.stdout + built.stderr).toBe(0);
  const server = Bun.serve({
    hostname: '127.0.0.1',
    port: 0,
    fetch(req) {
      const p = new URL(req.url).pathname;
      const target = resolve(out, p === '/' ? 'index.html' : p.slice(1));
      return new Response(Bun.file(target));
    },
  });
  try {
    browser ??= await suiteBrowser();
    const page = await browser.newPage();
    await page.goto(server.url.href);
    await page.waitForFunction(() => {
      const el = document.querySelector('[data-testid=out]');
      return el && el.textContent && el.textContent !== 'loading';
    }, null, { timeout: 10000 });
    const text = await page.getByTestId('out').textContent();
    await page.close();
    return text;
  } finally {
    server.stop(true);
  }
}

test('globalThis.fetch is a function during app.ts and dependency module load in all build modes', async () => {
  for (const cfg of [
    { granted: true, production: false },
    { granted: true, production: true },
    { granted: false, production: true },
  ]) {
    expect(await runCase(cfg), JSON.stringify(cfg)).toBe('function|true|function|{"ok":true}');
  }
}, 60000);
