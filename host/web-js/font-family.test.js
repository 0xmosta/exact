import { expect, test } from 'bun:test';
import { readFileSync } from 'node:fs';
import { fontFamily } from './font-family.js';

// font_family_cases.tsv, which the Rust CSS writer reads too (host/web/src/css/fonts.rs).
const cases = readFileSync(new URL('../web/src/font_family_cases.tsv', import.meta.url), 'utf8').split('\n')
  .filter(line => line && !line.startsWith('#')).map(line => line.split('\t'));

// An empty served column is a list the browser refuses.
test.each(cases)('the runtime list %s is served as %s', (written, served) => {
  expect(fontFamily(written)).toBe(served || written);
});

test('a list the browser would refuse is returned as written', () => {
  for (const list of ['Arial;', '1Arial, serif', 'serif,, monospace', "'unfinished, serif", 'Ari"al, ui-serif', ''])
    expect(fontFamily(list)).toBe(list);
});

test('a quoted name keeps its characters in a double-quoted string', () => {
  expect(fontFamily(`'A"B', '1Arial', Büro`)).toBe(`"A\\"B", "1Arial", Büro`);
});

test('CSS-wide keywords follow the kernel: initial is its family 0, revert inherits', () => {
  expect(fontFamily('initial')).toBe('system-ui');
  expect(fontFamily(' INITIAL ')).toBe('system-ui');
  expect(fontFamily('revert')).toBe('unset');
  expect(fontFamily('Revert-Layer')).toBe('unset');
  expect(fontFamily('inherit')).toBe('inherit');
  expect(fontFamily("'initial'")).toBe('"initial"');
});
