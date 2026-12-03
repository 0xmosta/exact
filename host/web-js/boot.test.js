// The JS target's boot refusal names the step it stopped in and the exception's own words, cut, never the journal's
// last line (which the refused commit's own settlement writes past). Run alone, `bun test ./host/web-js/boot.test.js`:
// reorder.test.js mocks rt.js for its process.
import { test, expect, mock } from "bun:test";
import { createDocument } from "./dom.js";

// The build copies navigation.js in from host/web and writes names.js.
mock.module("./navigation.js", () => import("../web/navigation.js"));
mock.module("./names.js", () => ({ sourceTypes: {} }));
globalThis.document = createDocument();
globalThis.location ??= { pathname: "/", search: "", href: "http://boot.invalid/", origin: "" };
const { mount, journal, say, Refusal, sig, memo, effect, onEnd, commit, W } = await import("./rt.js");

test("a refused boot says its step and the exception's words, cut, and the journal keeps them whole", () => {
  const value = "x".repeat(1000);
  expect(() => mount(() => { say("a line the refusal is not"); throw new Refusal(`a write does not conform to its slot's type: "${value}"`); }))
    .toThrow(/^boot refused while building the view: a write does not conform to its slot's type: "x{254}… \(747 more characters in the journal\)$/);
  expect(journal.some(l => l.endsWith(`refused boot: a write does not conform to its slot's type: "${value}"`))).toBe(true);
});

test("a boot that throws names the exception's kind", () => {
  expect(() => mount(() => { throw new TypeError("table[name] is not a function"); }))
    .toThrow(/^boot refused while building the view: TypeError: table\[name\] is not a function$/);
});

test("a reason is cut between code points, and counted in them", () => {
  const astral = "😀".repeat(400);
  expect(() => mount(() => { throw new Refusal(astral); }))
    .toThrow(`boot refused while building the view: ${"😀".repeat(300)}… (100 more characters in the journal)`);
});

test("a boot refused during settlement ends its view scope", () => {
  const count = sig(0);
  let ended = 0, effectRuns = 0;
  expect(() => mount(() => {
    onEnd(() => ended++);
    effect(() => { count(); effectRuns++; });
    memo(() => "not a number", "n", "bad");
  })).toThrow(/^boot refused while settling its derives and resources:/);
  expect([ended, effectRuns]).toEqual([1, 1]);
  expect(commit(() => W(count, 1))).toBe(true);
  expect(effectRuns).toBe(1);
});

test('observation commands keep launch handlers and otherwise write the journal', async () => {
  const { Hosts, useCommands } = await import('./rt.js');
  const { observe, observeAttributes, observeError, observeFeedback } = await import('./commands.js');
  const commands = { observe, observeAttributes, observeError, observeFeedback }, seen = [];
  try {
    for (const name in commands) Hosts[name] = value => seen.push([name, value]);
    useCommands(commands);
    Hosts.observe('launch'); Hosts.observeAttributes('attributes'); Hosts.observeError('error'); Hosts.observeFeedback('feedback');
    expect(seen).toEqual([['observe', 'launch'], ['observeAttributes', 'attributes'], ['observeError', 'error'], ['observeFeedback', 'feedback']]);
    for (const name in commands) delete Hosts[name];
    useCommands(commands);
    Hosts.observe('local'); Hosts.observeAttributes('ignored'); Hosts.observeError('local error'); Hosts.observeFeedback('checkout');
    expect(journal.slice(-3).map(line => line.slice(line.indexOf(' ') + 1))).toEqual(['observe local', 'observeError local error', 'observeFeedback checkout']);
  } finally {
    for (const name in commands) delete Hosts[name];
  }
});
