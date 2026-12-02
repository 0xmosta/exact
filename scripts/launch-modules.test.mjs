import { test } from 'bun:test';
import assert from 'node:assert/strict';
import { mkdtempSync, mkdirSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { resolve } from 'node:path';

test('a game gets no launch part demanded for its default deploy.store platforms, but a declared or built host does', async () => {
  const { buildBake, readManifest } = await import('./app.mjs');
  const dir = mkdtempSync(resolve(tmpdir(), 'launch-modules-store-'));
  try {
    mkdirSync(resolve(dir, 'logic/src'), { recursive: true });
    writeFileSync(resolve(dir, 'logic/src/lib.rs'), 'impl Game for Demo { const ID: &\'static str = "demo"; }');
    const read = app => {
      writeFileSync(resolve(dir, 'app.json'), JSON.stringify({ launch: ['observe'], moduleConfig: { observe: { projectId: 'x' } }, ...app }));
      return readManifest(dir, 'demo');
    };
    const manifest = read({ host: { android: {} } });
    assert.equal(manifest.deploy.store.windows, '0');
    assert.throws(() => read({ host: { windows: {} } }), /observe has no windows launch part/);
    assert.throws(() => buildBake({ dir, manifest }, 'windows', 'x86_64-pc-windows-msvc'), /observe has no windows launch part/);
  } finally { rmSync(dir, { recursive: true, force: true }); }
});
