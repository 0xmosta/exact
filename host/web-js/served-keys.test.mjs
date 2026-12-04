import { expect, test } from 'bun:test';
import { listKeyText, servedKeyText } from './served-keys.js';
import vectors from './served-keys.json';

test('served row keys match the Rust vectors', () => {
  const binary = new DataView(new ArrayBuffer(8));
  for (const [kind, input, duplicate, expected] of [...vectors.cases, ...vectors.ordinary, ...vectors.generated]) {
    let value = input;
    if (kind === 'number') value = Number(input);
    if (kind === 'bits') {
      binary.setBigUint64(0, BigInt('0x' + input));
      value = binary.getFloat64(0);
    }
    if (kind === 'unpaired') value = String.fromCharCode(...input);
    const label = JSON.stringify([kind, input, duplicate]);
    if (expected === null) {
      expect(() => servedKeyText(value, duplicate), label).toThrow(/row key/);
    } else {
      const base = listKeyText(value);
      const identity = duplicate ? `d${duplicate}:${base}` : base;
      const actual = servedKeyText(value, duplicate);
      expect(actual, label).toBe(expected);
      expect(actual, label).not.toMatch(/--|[<>"'&\s]|-$/);
      expect(decodeURIComponent(actual.replace(/^(d\d+:)?s1:/, '$1s:')), label).toBe(identity);
    }
  }
});
