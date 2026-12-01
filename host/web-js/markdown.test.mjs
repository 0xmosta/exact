import { expect, test } from 'bun:test';
import { readerSources } from './markdown.js';

// The build prepares the texts each path reaches in a resource its run has answered: a record's field by its index,
// and every element of a list where a step is `null`, through nested lists. The runtime holds a record as an array of
// its fields.
test('readerSources follows each path through records and lists of an answer', () => {
  const doc = [[[1, 'one', []], [2, 'two', ['x']], [3, null, []]], [[7, [[8, 'nested', []]]]], ['line', 3, null]];
  const built = { value: doc, settled: [] };
  expect(readerSources([[0, [0, null, 1]], [0, [1, null, 1, null, 1]], [0, [2, null]]], [built]))
    .toEqual(['one', 'two', 'nested', 'line']);
  // An empty list and a missing field reach nothing
  expect(readerSources([[0, [0, null, 1]]], [{ value: [[]], settled: [] }])).toEqual([]);
  expect(readerSources([[0, [5, null]]], [built])).toEqual([]);
  // Nor does a resource that has not answered, is still asking, failed, or reads a store
  for (const r of [{ ...built, settled: undefined }, { ...built, ticket: 1 }, { ...built, failed: true }, { ...built, store: true }, undefined]) {
    expect(readerSources([[0, [0, null, 1]]], [r])).toEqual([]);
  }
});

// Every page carries what the build bakes, so it keeps the sources in the order the app gave them up to a bound and
// leaves the rest to the parser, stopping at the first one that does not fit.
test('boundedMarkdown keeps sources up to its bound, in order', async () => {
  const { boundedMarkdown } = await import('./render.mjs');
  const entry = (source) => [source, '', '', JSON.stringify([[source, 1, 0, 0, '']])];
  const compiled = [entry('one'), entry('a longer second source'), entry('3')];
  const size = (e) => Buffer.byteLength(JSON.stringify(e));
  expect(boundedMarkdown(compiled, Infinity)).toEqual({ kept: compiled, bytes: compiled.reduce((n, e) => n + size(e), 0), left: 0 });
  expect(boundedMarkdown(compiled, size(compiled[0]) + size(compiled[1]) - 1)).toEqual({ kept: [compiled[0]], bytes: size(compiled[0]), left: 2 });
  expect(boundedMarkdown(compiled, 0)).toEqual({ kept: [], bytes: 0, left: 3 });
});
