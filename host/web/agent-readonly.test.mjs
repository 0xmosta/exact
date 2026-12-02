// #2801: Web agent `type` must refuse readonly and disabled text inputs/textareas before falling
// through to CDP `Input.insertText`, matching macOS, iOS, and painted hosts.
import { expect, test } from 'bun:test';
import { mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { spawnSync } from 'node:child_process';

const ROOT = resolve(import.meta.dir, '../..');

test('web agent refuses typing text into readonly and disabled inputs and textareas (#2801)', () => {
  const dir = mkdtempSync(join(tmpdir(), 'exact-readonly-2801-'));
  try {
    writeFileSync(
      join(dir, 'app.json'),
      JSON.stringify({ name: 'Readonly2801', app: { id: 'com.exact.readonly2801', name: 'Readonly2801' } }),
    );
    writeFileSync(
      join(dir, 'app.contract'),
      `component App
  state draft = "initial"
  state note = "kept"
  state open = ""
  action setDraft(v: string)
    draft = v
  action setNote(v: string)
    note = v
  action setOpen(v: string)
    open = v
  view
    column testId="root" padding=12 gap=8
      textarea testId="ro-area" value=draft readonly=true input=setDraft
      input testId="ro-input" value=note readonly=true input=setNote
      input testId="dis-input" value="off" disabled=true
      input testId="open-input" value=open input=setOpen
`,
    );
    const env = { ...process.env, EXACT_APP_DIR: dir };
    const build = spawnSync('bun', ['host/web/build.mjs'], { cwd: ROOT, env, encoding: 'utf8' });
    expect(build.status, build.stderr + build.stdout).toBe(0);

    for (const [target, pattern] of [
      ['ro-area', /view \d+ is readonly/],
      ['ro-input', /view \d+ is readonly/],
      ['dis-input', /view \d+ is disabled or inert/],
    ]) {
      const r = spawnSync('bun', ['scripts/agent.mjs', 'web', `type ${target} hello`], {
        cwd: ROOT,
        env,
        encoding: 'utf8',
      });
      expect(r.status, `${target}: expected refusal`).not.toBe(0);
      expect(r.stderr + r.stdout).toMatch(pattern);
    }

    const ok = spawnSync('bun', ['scripts/agent.mjs', '--json', 'web', 'type open-input ok', 'clock settle', 'state'], {
      cwd: ROOT,
      env,
      encoding: 'utf8',
    });
    expect(ok.status, ok.stderr + ok.stdout).toBe(0);
    const state = JSON.parse(ok.stdout.trim().split('\n').at(-1));
    expect(state.slots.open).toBe('ok');
    expect(state.slots.draft).toBe('initial');
    expect(state.slots.note).toBe('kept');
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
}, 60000);
