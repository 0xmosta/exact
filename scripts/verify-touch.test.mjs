// verify ios --touch platform and automatic XCTest touch routing for Apple native views (#2722).
import { expect, test } from 'bun:test';
import { spawnSync } from 'node:child_process';
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { resolve } from 'node:path';
import { iosTestTouch } from './agent-test.mjs';

const ROOT = resolve(import.meta.dir, '..');

test('iosTestTouch opens XCTest (drag) automatically for apps with Apple native views or drags', () => {
  const dir = mkdtempSync(resolve(tmpdir(), 'exact-touch-mode-'));
  try {
    expect(iosTestTouch('ios', 'agent', [{ op: 'tap', form: 'press' }], { dir, manifest: {} })).toBe('agent');
    expect(iosTestTouch('ios', 'platform', [{ op: 'tap', form: 'press' }], { dir, manifest: {} })).toBe('platform');
    expect(iosTestTouch('web', 'agent', [{ op: 'drag' }], { dir, manifest: { modules: [{ tag: 'map' }] } })).toBe('agent');
    expect(iosTestTouch('ios', 'agent', [{ op: 'drag' }], { dir, manifest: {} })).toBe('drag');
    expect(iosTestTouch('ios', 'agent', [{ op: 'tap', form: 'press' }], { dir, manifest: { modules: [{ tag: 'map' }] } })).toBe('drag');
    expect(iosTestTouch('ios', 'agent', [{ op: 'tap', form: 'press' }], { dir, manifest: { modules: [{ tag: 'map', hosts: ['web'] }] } })).toBe('agent');
    expect(iosTestTouch('ios', 'agent', [{ op: 'tap', form: 'press' }], { dir, manifest: { hatches: { ios: ['spin'] } } })).toBe('drag');
    mkdirSync(resolve(dir, 'modules/apple'), { recursive: true });
    expect(iosTestTouch('ios', 'agent', [{ op: 'tap', form: 'press' }], { dir, manifest: {} })).toBe('drag');
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test('verify validates --touch values and restricts --touch to iOS', () => {
  const dir = mkdtempSync(resolve(tmpdir(), 'exact-verify-touch-'));
  try {
    writeFileSync(resolve(dir, 'app.json'), JSON.stringify({ name: 'TouchFixture', app: { id: 'com.exact.touchfixture', name: 'TouchFixture' } }));
    writeFileSync(resolve(dir, 'app.contract'), 'component App\n  view\n    text "ok"\n');
    const run = (args) => spawnSync(process.execPath, [resolve(ROOT, 'scripts/verify.mjs'), ...args], {
      cwd: ROOT,
      env: { ...process.env, EXACT_APP_DIR: dir },
      encoding: 'utf8',
    });
    const badVal = run(['ios', '--touch', 'bogus']);
    expect(badVal.status).toBe(2);
    expect(badVal.stderr).toContain('--touch takes platform or agent');
    const wrongHost = run(['web', '--touch', 'platform']);
    expect(wrongHost.status).toBe(2);
    expect(wrongHost.stderr).toContain('--touch is iOS only');
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});
