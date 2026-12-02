// Tests for `scripts/verify-rust.mjs` (#2696): formatting, clippy, and unit tests
// for an app's own Rust crates via `verify` and `bun exact.mjs test rust`.
import assert from 'node:assert/strict';
import { test } from 'bun:test';
import { spawnSync } from 'node:child_process';
import { mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { resolve } from 'node:path';
import { ownRustCrates, rustVerify } from './verify-rust.mjs';
import { resolveApp } from './app.mjs';

const ROOT = realpathSync(resolve(import.meta.dir, '..'));

function makeApp(parent, name, args = []) {
  const dir = resolve(parent, name);
  const r = spawnSync(process.execPath, [resolve(ROOT, 'scripts/exact.mjs'), 'new', dir, ...args], {
    cwd: parent,
    env: { ...process.env, EXACT_FEEDBACK: '0' },
    encoding: 'utf8',
  });
  assert.equal(r.status, 0, r.stdout + r.stderr);
  return dir;
}

test('pure TypeScript apps report no own Rust crates and skip rustVerify', async () => {
  const parent = realpathSync(mkdtempSync(resolve(tmpdir(), 'exact-verify-rust-ts-')));
  try {
    const dir = makeApp(parent, 'tsapp');
    assert.deepEqual(ownRustCrates(dir), []);
    const app = resolveApp(dir);
    const run = rustVerify(app, { strict: true });
    assert.equal(await run.done, null);
    const cli = spawnSync(process.execPath, [resolve(dir, 'exact.mjs'), 'test', 'rust'], {
      cwd: dir,
      env: { ...process.env, EXACT_FEEDBACK: '0' },
      encoding: 'utf8',
    });
    assert.equal(cli.status, 2, cli.stdout + cli.stderr);
    assert.match(cli.stderr, /no authored Rust crates/);
  } finally {
    rmSync(parent, { recursive: true, force: true });
  }
});

test('rustVerify and `test rust` format, lint, and unit-test a --rust app data crate (#2696)', async () => {
  const parent = realpathSync(mkdtempSync(resolve(tmpdir(), 'exact-verify-rust-')));
  try {
    const dir = makeApp(parent, 'rustapp', ['--rust']);
    const crates = ownRustCrates(dir);
    assert.deepEqual(crates.map((c) => c.name), ['rustapp-data']);

    // Add a passing unit test to data/src/lib.rs.
    const libPath = resolve(dir, 'data/src/lib.rs');
    const cleanSource = `${readFileSync(libPath, 'utf8')}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn greeting_answers_name() {
        let mut src = Rustapp;
        let out = src.query("greeting", &[Value::str("Exact")]).unwrap();
        assert_eq!(
            out,
            Greeting {
                text: "Hello from Exact.".into(),
            }
            .to_value()
        );
    }
}
`;
    writeFileSync(libPath, cleanSource);

    // 1. Clean pass under both `test rust` and `rustVerify`.
    const cleanCli = spawnSync(process.execPath, [resolve(dir, 'exact.mjs'), 'test', 'rust'], {
      cwd: dir,
      env: { ...process.env, EXACT_FEEDBACK: '0' },
      encoding: 'utf8',
    });
    assert.equal(cleanCli.status, 0, cleanCli.stdout + cleanCli.stderr);

    const app = resolveApp(dir);
    const cleanRes = await rustVerify(app, { strict: true }).done;
    assert.equal(cleanRes.problems, 0, JSON.stringify(cleanRes));
    assert.equal(cleanRes.exit, 0);
    assert.match(cleanRes.summary, /rust \(rustapp-data\): clean/);

    // 2. Unformatted file + clippy warning: non-strict reports problems with exit 0; strict and `test rust` exit 1.
    const messySource = cleanSource
      .replace('let mut src = Rustapp;', 'let mut src=Rustapp;')
      .replace('Ok(Greeting {', 'return Ok(Greeting {')
      .replace('.to_value())', '.to_value());');
    writeFileSync(libPath, messySource);

    const nonStrict = await rustVerify(app, { strict: false }).done;
    assert.equal(nonStrict.fmt.ok, false);
    assert.equal(nonStrict.clippy.ok, false);
    assert.equal(nonStrict.test.ok, true);
    assert.equal(nonStrict.problems, 2);
    assert.equal(nonStrict.exit, 0);

    const strictRes = await rustVerify(app, { strict: true }).done;
    assert.equal(strictRes.exit, 1);

    const messyCli = spawnSync(process.execPath, [resolve(dir, 'exact.mjs'), 'test', 'rust'], {
      cwd: dir,
      env: { ...process.env, EXACT_FEEDBACK: '0' },
      encoding: 'utf8',
    });
    assert.equal(messyCli.status, 1);

    // 3. Failing unit test: fails both non-strict verify and `test rust`.
    writeFileSync(libPath, cleanSource.replace('"Hello from Exact."', '"Wrong"'));
    const failing = await rustVerify(app, { strict: false }).done;
    assert.equal(failing.test.ok, false);
    assert.equal(failing.exit, 1);
  } finally {
    rmSync(parent, { recursive: true, force: true });
  }
}, 240_000);
