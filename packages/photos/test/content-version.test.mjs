import { test } from 'bun:test';
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { mkdirSync, mkdtempSync, rmSync } from 'node:fs';
import { join, resolve } from 'node:path';
import { walkForChanges } from './photokit-changes.mjs';

test.skipIf(process.platform !== 'darwin')('PhotoKitLibrary.contentVersion, dateMillis cursor pagination, and AgentLibrary version', () => {
  const root = resolve(import.meta.dir, '../../..');
  mkdirSync(join(root, 'target'), { recursive: true });
  const out = mkdtempSync(join(root, 'target/photos-content-version-'));
  const run = (command, args) => {
    const result = spawnSync(command, args, { cwd: root, encoding: 'utf8', timeout: 60_000 });
    assert.equal(result.status, 0, `${command}: ${result.error ?? result.signal ?? ''}\n${result.stdout}\n${result.stderr}`);
  };
  try {
    run('xcrun', ['swiftc', '-parse-as-library', '-emit-library', '-static', '-module-name', 'ExactPackage',
      '-emit-module', '-emit-module-path', join(out, 'ExactPackage.swiftmodule'),
      'host/apple/modules/ExactPackage.swift', '-o', join(out, 'libExactPackage.a')]);
    const apple = resolve(import.meta.dir, '../apple');
    run('xcrun', ['swiftc', '-parse-as-library', '-I', out, '-L', out, '-lExactPackage',
      join(apple, 'Photos.swift'), join(apple, 'Library.swift'),
      join(apple, 'AgentLibrary.swift'), join(apple, 'Changes.swift'),
      resolve(import.meta.dir, 'ContentVersion.swift'),
      '-o', join(out, 'content-version')]);
    const work = join(out, 'work');
    mkdirSync(work, { recursive: true });
    run(join(out, 'content-version'), [work]);
  } finally {
    rmSync(out, { recursive: true, force: true });
  }
}, 120_000);

const mkPage = (p) => ({ added: [], updated: [], deleted: [], addedMeta: {}, updatedMeta: {}, more: false, expired: false, error: '', ...p });

test('walkForChanges advances on unrelated progress and enforces the absolute deadline', async () => {
  // 1. Single-page unrelated update advances t0 -> t1, then finds cv-1 at t2 within the deadline.
  {
    let clock = 1000;
    const requested = [];
    const responses = {
      t0: [mkPage({ updated: ['other-1'], token: 't1' })],
      t1: [mkPage({ token: 't1' }), mkPage({ updated: ['cv-1'], updatedMeta: { 'cv-1': { contentVersion: '1:abcd' } }, token: 't2' })],
    };
    const since = async (cursor, want, deadline) => {
      requested.push({ cursor, deadline });
      for (const page of responses[cursor] ?? []) {
        clock += 50;
        if (clock > deadline) return { ...page, stale: true };
        if (want(page)) return page;
      }
      return mkPage({ token: cursor, stale: true });
    };
    const res = await walkForChanges({ since, drain: async (f) => [f], token: 't0', list: 'updated', targetId: 'cv-1', ms: 500, now: () => clock });
    assert.deepEqual(requested, [{ cursor: 't0', deadline: 1500 }, { cursor: 't1', deadline: 1500 }]);
    assert.equal(res.last.stale, undefined);
    assert.equal(res.tok, 't2');
    assert.deepEqual(res.meta, { contentVersion: '1:abcd' });
  }

  // 2. Multi-page unrelated walk drains with the absolute deadline, then continues from t1 to find cv-1.
  {
    let clock = 2000;
    const requested = [], drainDeadlines = [];
    const since = async (cursor, want, deadline) => {
      requested.push({ cursor, deadline });
      clock += 20;
      const page = cursor === 't0'
        ? mkPage({ updated: ['u1'], more: true, token: 't0-p1' })
        : mkPage({ updated: ['cv-1'], updatedMeta: { 'cv-1': { contentVersion: '1:ef01' } }, token: 't2' });
      return want(page) ? page : { ...page, stale: true };
    };
    const drain = async (first, deadline) => {
      drainDeadlines.push(deadline);
      clock += 30;
      return [first, mkPage({ updated: ['u2'], token: 't1' })];
    };
    const res = await walkForChanges({ since, drain, token: 't0', list: 'updated', targetId: 'cv-1', ms: 400, now: () => clock });
    assert.deepEqual(requested, [{ cursor: 't0', deadline: 2400 }, { cursor: 't1', deadline: 2400 }]);
    assert.deepEqual(drainDeadlines, [2400]);
    assert.equal(res.last.stale, undefined);
    assert.equal(res.tok, 't2');
    assert.deepEqual(res.meta, { contentVersion: '1:ef01' });
  }

  // 3. Target returned by `since` past the deadline (100 ms budget; unrelated at 99 ms, target at 349 ms) is rejected.
  {
    let clock = 1000;
    const deadlines = [];
    const since = async (cursor, _want, deadline) => {
      deadlines.push(deadline);
      clock += cursor === 't0' ? 99 : 250;
      return cursor === 't0'
        ? mkPage({ updated: ['other'], token: 't1' })
        : mkPage({ updated: ['cv-1'], updatedMeta: { 'cv-1': { contentVersion: '1:late' } }, token: 't2' });
    };
    const res = await walkForChanges({ since, drain: async (f) => [f], token: 't0', list: 'updated', targetId: 'cv-1', ms: 100, now: () => clock });
    assert.deepEqual(deadlines, [1100, 1100]);
    assert.equal(res.last.stale, true);
    assert.equal(res.meta, undefined);
  }

  // 4. Target returned by `drain` past the deadline is rejected as stale.
  {
    let clock = 3000;
    const drainDeadlines = [];
    const since = async () => { clock += 60; return mkPage({ updated: ['u1'], more: true, token: 't0-p1' }); };
    const drain = async (first, deadline) => {
      drainDeadlines.push(deadline);
      clock += 60;
      return [first, mkPage({ updated: ['cv-1'], updatedMeta: { 'cv-1': { contentVersion: '1:late' } }, token: 't1' })];
    };
    const res = await walkForChanges({ since, drain, token: 't0', list: 'updated', targetId: 'cv-1', ms: 100, now: () => clock });
    assert.deepEqual(drainDeadlines, [3100]);
    assert.equal(res.last.stale, true);
    assert.equal(res.meta, undefined);
  }

  // 5. Advancing past 64 unrelated walks within the deadline keeps walking until the target arrives.
  {
    let clock = 1000, walks = 0;
    const since = async () => {
      walks++;
      clock += 250;
      if (walks < 65) return mkPage({ updated: [`other-${walks}`], token: `t${walks}` });
      return mkPage({ updated: ['cv-1'], updatedMeta: { 'cv-1': { contentVersion: '1:walk65' } }, token: `t${walks}` });
    };
    const res = await walkForChanges({ since, drain: async (f) => [f], token: 't0', list: 'updated', targetId: 'cv-1', ms: 30000, now: () => clock });
    assert.equal(walks, 65);
    assert.equal(res.last.stale, undefined);
    assert.equal(res.tok, 't65');
    assert.deepEqual(res.meta, { contentVersion: '1:walk65' });
  }

  // 6. A checkpoint that fails to advance (same or repeated token) stops immediately instead of spinning.
  {
    let clock = 1000, walks = 0;
    const tokens = ['t1', 't0'];
    const since = async () => {
      clock += 10;
      return mkPage({ updated: ['other'], token: tokens[walks++] ?? 't0' });
    };
    const res = await walkForChanges({ since, drain: async (f) => [f], token: 't0', list: 'updated', targetId: 'cv-1', ms: 30000, now: () => clock });
    assert.equal(walks, 2);
    assert.equal(res.last.stale, true);
    assert.equal(res.meta, undefined);
  }
});
