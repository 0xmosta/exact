import { expect, test } from 'bun:test';
import { summarize } from './measure.mjs';

test('medians and paired differences skip a failed launch', () => {
  const rounds = [{ a: 100, b: 96 }, { a: 104, b: 98 }, { a: 110, b: NaN }, { a: 102, b: 99 }];
  expect(summarize(['a', 'b'], rounds)).toEqual([
    { name: 'a', n: 4, median: 103, diff: 0 },
    { name: 'b', n: 3, median: 98, diff: -4 },
  ]);
});
