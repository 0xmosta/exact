// A resource's answers on the JS target, over the runtime's own modules in Bun (js-runtime-harness.mjs).
import { expect, test } from 'bun:test';
import { writeFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { runtimeHarness } from './js-runtime-harness.mjs';
import { runtimeSource } from './stand-ins.mjs';

const { root, dir, freshRuntime } = runtimeHarness();
// ts-data.js over a source that answers later and counts its calls, written before anything is imported from here.
writeFileSync(resolve(dir, 'app.mjs'), `export const appId = 'test'; export const asked = [], waiting = [];
  export const answer = (source, [x]) => { const v = x + ' #' + asked.push(x); return new Promise(done => waiting.push(() => done(v))); };`);
writeFileSync(resolve(dir, 'ts-data.js'), "import './ts-link.js';\n" + runtimeSource('ts-data.js').replace("'__APP_TS__'", JSON.stringify(resolve(dir, 'app.mjs')))
  .replace('__AUTH_IMPORT__', '').replace('__AUTH_INSTALL__', '').replace("'__FETCH_MODULE__'", "'./ts-fetch.js'"));

// A Rust source's answer at once outside its shape fails the resource with `shape`, as a TypeScript source's reply
// does: the commit stands and the last answer shows (runner `shaped_answer`). With nothing to show, neither an
// answer nor an `else`, the shape refusal refuses the commit, as the runner's does.
test('an answer at once outside its shape fails the resource and the commit stands', async () => {
  const { res, W, data, commit, sig, act, journal } = await freshRuntime('shape-now');
  data.answer = (source, [mode]) => (source === 'shapeProbe' ? { v: mode === 'good' ? 1 : 'extra' } : null);
  const mode = sig('good', 's');
  let probe;
  commit(() => { probe = res('shapeProbe', 'shapeProbe', () => [mode()], undefined, undefined, 'n', 0); probe(); });
  act(() => W(mode, 'extra'))();
  expect([mode(), probe(), probe.f(), probe.e()?.[0]]).toEqual(['extra', 1, true, 'shape']);
  const bare = res('bareProbe', 'shapeProbe', () => ['extra'], undefined, undefined, 'n');
  expect(commit(() => bare())).toBe(false);
  expect(journal.at(-1)).toContain('bareProbe: the answer does not conform to its shape');
});

// A refused commit lets its tickets go before any reply is heard (request-send.js `send` runs once the commit
// stands), so the rejection of an answer it asked reaches no one.
test('a rejected answer whose commit was refused is no unhandled rejection, and one still asked fails', async () => {
  const { res, mut, M, data, commit, sig, Refusal } = await freshRuntime('let-go');
  const pending = [];
  data.answer = source => source === 'unshaped' ? { v: 1 } : { promise: new Promise((_, reject) => pending.push(reject)) };
  const unhandled = [], listen = e => unhandled.push(e.message);
  process.on('unhandledRejection', listen);
  try {
    const items = res('items', 'items', () => [], undefined, undefined, 's', '');
    const saved = mut('saved', sig(null), [], 's'), other = mut('other', sig(null), [], 's');
    expect(commit(() => { items(); throw new Refusal('refused'); })).toBe(false);
    // The second send's answer is outside its shape, which refuses the commit after the first has asked.
    expect(commit(() => { M(saved, 'save', []); M(other, 'unshaped', []); })).toBe(false);
    // in a later turn, or it would hear the answer the refused commit asked for (resources.js `unheard`)
    await 0;
    expect(commit(() => items())).toBe(true);
    expect(pending).toHaveLength(3);
    for (const [i, reject] of pending.entries()) reject(new Error(`answer ${i} rejected`));
    // Bun reports an unhandled rejection after the microtasks of the task that made it.
    await new Promise(done => setTimeout(done, 0));
    expect(unhandled).toEqual([]);
    expect([items.f(), items.e()?.[1]]).toEqual([true, 'answer 2 rejected']);
  } finally { process.off('unhandledRejection', listen); }
});

// A page rendered at one location and opened at another: the adoption commit reads the root's resources and is
// refused, and the boot that follows at once reads the same ones (mount.js). These are the two commits over what
// `build` makes, with every call of the source in `asked`; `answer()` ends the calls in flight.
async function refusedAdoption(tag, later, build, refresh) {
  const rt = await freshRuntime(tag), each = await import(resolve(root, `web-js-${tag}`, 'each.js'));
  const asked = [], waiting = [];
  rt.data.answer = (_source, [x]) => {
    const v = `${x} #${asked.push(x)}`;
    return later ? { promise: new Promise(done => waiting.push(() => done(v))), ...(later === 'sent' && { effects: [() => {}] }) } : { v };
  };
  const read = build({ ...rt, ...each });
  expect(rt.commit(() => { read(); throw new rt.Refusal('adoption: expected <div>, found nothing'); }, 'adopt')).toBe(false);
  expect(rt.commit(() => { if (refresh) rt.R(read); read(); }, 'boot')).toBe(true);
  const answer = async () => { for (const done of waiting.splice(0)) done(); await new Promise(done => setTimeout(done, 0)); };
  return { rt, read, asked, answer };
}
// Settled for "" as the page was rendered, and read at `q`.
const items = q => ({ res, sig }) => res('items', 'items', (at => () => [at()])(sig(q, 's')), ' #0', [''], 's', undefined, true);

test.each([
  ['its changed arguments', 'x', false, ['x', 'x'], 'x #2'],
  ['nothing at unchanged arguments', '', false, [], ' #0'],
  ['a refresh', '', true, [''], ' #1'],
])('the boot after a refused adoption asks a resource %s', async (_, q, refresh, calls, value) => {
  const { read, asked } = await refusedAdoption(`boot-${q}${refresh}`, false, items(q), refresh);
  expect([asked, read(), read.p()]).toEqual([calls, value, false]);
});

// A TypeScript source has sent what it fetches by the time it answers with a promise, so the refused adoption's call
// is the request: the boot hears it, and calls the source again only for a refresh.
test.each([
  ['hears the answer the adoption asked for', 'x', false, ['x'], 'x #1'],
  ['asks nothing at unchanged arguments', '', false, [], ' #0'],
  ['asks again for a refresh', 'x', true, ['x', 'x'], 'x #2'],
])('the boot after a refused adoption %s', async (_, q, refresh, calls, value) => {
  const { read, asked, answer } = await refusedAdoption(`heard-${q}${refresh}`, true, items(q), refresh);
  expect([asked, read.p()]).toEqual([calls, calls.length > 0]);
  await answer();
  expect([asked, read(), read.p()]).toEqual([calls, value, false]);
});

// The same through a TypeScript module's own answers (ts-data.js `install`), each of which carries the callback that
// tells its call whether the commit stood.
test('the boot after a refused adoption hears the answer a TypeScript source is making', async () => {
  const tag = 'ts-heard', rt = await freshRuntime(tag);
  (await import(resolve(root, `web-js-${tag}`, 'ts-data.js'))).install(rt.data);
  const { asked, waiting } = await import(resolve(dir, 'app.mjs'));
  const read = items('x')(rt);
  expect(rt.commit(() => { read(); throw new rt.Refusal('adoption: expected <div>, found nothing'); }, 'adopt')).toBe(false);
  expect(rt.commit(() => read(), 'boot')).toBe(true);
  expect([asked, read.p()]).toEqual([['x'], true]);
  for (const done of waiting.splice(0)) done();
  await new Promise(done => setTimeout(done, 0));
  expect([asked, read(), read.p()]).toEqual([['x'], 'x #1', false]);
});

// What a source sent on a socket the refusal took back, so its answer is not the boot's.
test('the boot after a refused adoption asks again an answer that sent on a socket', async () => {
  const { read, asked, answer } = await refusedAdoption('sent', 'sent', items('x'));
  await answer();
  expect([asked, read()]).toEqual([['x', 'x'], 'x #2']);
});

// A refused commit puts the store back (rt.js `Store.restore`). An answer is not the boot's where its source wrote the
// store, or read a key after a write to it that the refusal took back: the boot calls the source, which reads the store
// that stands and writes it again. `asked` holds what each call read; a write asks the store's readers once more.
// `key`: the key the source reads, on its call as the module's store and a declared fetch's header record it
// (admission.js, fetches.js); with none recorded, a read may have been of any key.
test.each([
  ['asks again a source that read the store and wrote it', ['read', 'write'], null, false, ['none', 'none', 'mark'], 'mark'],
  ['asks again a source that wrote the store', ['write'], null, false, ['unread', 'unread'], 'mark'],
  ['asks again a source that read the store after the refused commit wrote it', ['read'], null, true, ['mark', 'none'], undefined],
  ['hears a source that read a store the refused commit did not write', ['read'], null, false, ['none'], undefined],
  ['asks again a source that read the key the refused commit wrote', ['read'], 'seen', true, ['mark', 'none'], undefined],
  ['hears a source that read a key the refused commit did not write', ['read'], 'token', true, ['none'], undefined],
  ['asks again a declared fetch whose header took the key the refused commit wrote', ['declared'], 'seen', true, ['mark', 'none'], undefined],
  ['hears a declared fetch whose header took a key the refused commit did not write', ['declared'], 'token', true, ['none'], undefined],
])('the boot after a refused adoption %s', async (_, does, key, written, calls, kept) => {
  const rt = await freshRuntime(`store-${does.join('-')}${key}${written}`), asked = [];
  const call = key && { seen: { read: true, names: new Set([key]) } };
  rt.data.answer = (_source, _args, store) => {
    const read = does.includes('read');
    asked.push(read ? store.get(key ?? 'seen') ?? 'none' : 'unread');
    if (does.includes('write')) store.set('seen', 'mark');
    return { promise: new Promise(() => {}), store: read, ...(call && { call }) };
  };
  if (does.includes('declared')) rt.data.reserved = { items: () => {
    asked.push(rt.Store.get(key) ?? 'none');
    return Object.assign(new Promise(() => {}), { call });
  } };
  const read = items('x')(rt);
  expect(rt.commit(() => {
    if (written) rt.Store.set('seen', 'mark');
    read();
    throw new rt.Refusal('adoption: expected <div>, found nothing');
  }, 'adopt')).toBe(false);
  expect(rt.commit(() => read(), 'boot')).toBe(true);
  expect([asked, rt.Store.map.get('seen')]).toEqual([calls, kept]);
});

const rows = ({ resEach, sig }) => resEach('rows', 'row', (rows.ids = sig(['a', 'b'], '[s')), x => x, x => [x], '[s', 's', '');

test.each([
  ['asks each element of a list', false, ['a', 'b', 'a', 'b'], ['a #3', 'b #4']],
  ['hears the answers the adoption asked a list\'s elements for', true, ['a', 'b'], ['a #1', 'b #2']],
])('the boot after a refused adoption %s', async (_, later, calls, values) => {
  const { read, asked, answer } = await refusedAdoption(`list-${later}`, later, rows);
  expect(read.p()).toBe(later);
  await answer();
  expect([asked, read(), read.p()]).toEqual([calls, values, false]);
});

// The boot made the list's elements, so what follows reaches them: a changed list asks its new element alone, and a
// refresh each element once.
test.each([
  ['a changed list, answered at once', false, rt => rt.W(rows.ids, ['a', 'c']), ['a', 'b', 'a', 'b', 'c'], ['a #3', 'c #5']],
  ['a changed list, answered later', true, rt => rt.W(rows.ids, ['a', 'c']), ['a', 'b', 'c'], ['a #1', 'c #3']],
  ['a refreshed list', false, (rt, read) => rt.R(read), ['a', 'b', 'a', 'b', 'a', 'b'], ['a #5', 'b #6']],
])('a list booted after a refused adoption asks as any other: %s', async (_, later, change, calls, values) => {
  const { rt, read, asked, answer } = await refusedAdoption(`list-next-${calls.length}`, later, rows);
  await answer();
  rt.act(() => change(rt, read))();
  await answer();
  expect([asked, read()]).toEqual([calls, values]);
});
