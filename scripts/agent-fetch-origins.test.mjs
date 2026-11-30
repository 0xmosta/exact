import { expect, test } from 'bun:test';
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { faultRequest, fetchOrigins, nativeFetchOrigins } from './agent-test.mjs';

test('net.fetch loopback grants match loopback fault prefixes without warning and diagnose path aliases (#2298)', () => {
  const warnings = [], dir = mkdtempSync(join(tmpdir(), 'exact-loopback-origins-'));
  try {
    mkdirSync(join(dir, '.gen'), { recursive: true });
    mkdirSync(join(dir, '.exact'), { recursive: true });
    writeFileSync(join(dir, 'app.json'), '{}');
    writeFileSync(join(dir, '.exact/typescript-inputs.json'), JSON.stringify({ modules: [['app.ts', join(dir, 'app.ts')]], types: [] }));
    writeFileSync(join(dir, '.gen/admission-data.js'), 'export const tsGrantSet = { entries: [[1, "development net.fetch loopback", ["fetch-loopback"]]] };');
    writeFileSync(join(dir, 'app.ts'), "export const grants = 'net.fetch loopback';\n");
    expect(fetchOrigins(dir)).toEqual(['loopback']);
    expect(nativeFetchOrigins(dir, {})).toEqual(['loopback']);
    for (const prefix of ['http://127.0.0.1:56886/blank.html', 'http://127.2.3.4:8080/a', 'http://localhost:3000/api', 'https://[::1]:8443/x', 'http://127.0.0.1:']) {
      expect(faultRequest('fail', ['fetch', prefix], ['loopback'], s => warnings.push(s))).toEqual({ op: 'prefer', faults: { fail: prefix } });
    }
    expect(warnings).toEqual([]);
    for (const prefix of ['http://example.com/a', 'http://127.0.0.1.evil.com/a', 'ftp://localhost/a']) {
      faultRequest('fail', ['fetch', prefix], ['loopback'], s => warnings.push(s));
    }
    expect(warnings).toHaveLength(3);
    expect(() => faultRequest('fail', ['fetch', '/x'], ['loopback'])).toThrow(/loopback grant names no port/);
    expect(() => faultRequest('pass', ['fetch', 'backend'], ['loopback'])).toThrow(/loopback grant names no port/);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});
