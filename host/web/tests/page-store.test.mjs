import { hostFixtureFile as readFileSync } from './glue-fixture.mjs';
// The page's store (navigation/store.js). Its writes: kept answers share
// `localStorage`'s quota with the app's secrets and persisted states, and
// are the cache among them (LLP 1027 D4). Its reads: what the first boot
// reads, and the writes that failed and are still owed (LLP 1018 D2).
import { test, expect } from 'bun:test';
import { storeInPage, pageStore, pageEntries, WINDOW_STATE } from '../navigation/store.js';
import vm from 'node:vm';
import { glueDeclarations, wasmSource } from './glue-fixture.mjs';

/** A `localStorage` of `quota` characters, keys and values together, refusing as a browser does. */
function page(quota, entries = {}) {
  const kept = new Map(Object.entries(entries));
  const used = () => [...kept].reduce((n, [k, v]) => n + k.length + v.length, 0);
  return {
    kept,
    get length() { return kept.size; },
    key: i => [...kept.keys()][i] ?? null,
    getItem: k => kept.get(k) ?? null,
    setItem(k, v) {
      const before = kept.get(k);
      kept.set(k, String(v));
      if (used() > quota) {
        before == null ? kept.delete(k) : kept.set(k, before);
        throw Object.assign(new Error('quota'), { name: 'QuotaExceededError' });
      }
    },
    removeItem: k => { kept.delete(k); },
  };
}

// Run the actual batch consumer; unrelated presentation work has no nodes here.
function host(storage, warned, enabled = true) {
  const noop = () => {}, scope = {
    agentKeepsStore: enabled, root: {}, views: new Map(),
    presence: {}, listSelection: null, followedScrolls: new Map(), pendingScrolls: new Map(),
    prepareContexts: noop, navigation: { project: noop }, refreshSymbols: noop,
    pageSaid: () => [], // a page with no title and no address: a commit leaves the head alone
    collections: { restyled: noop }, syncLists: noop, focusAutofocus: noop,
    inputHandlers: null, positionContexts: noop, markScrollDocument: noop, log: noop,
    console: { warn: (...line) => warned.push(line), error: (...line) => { throw new Error(line.join(' ')); } },
  };
  Object.defineProperty(scope, 'localStorage', { get: storage });
  const load = async (file, exported) => {
    expect(file).toBe('./storage-environment.js');
    expect(exported).toBe('retrySecretWrite');
    return (await import('../storage-environment.js'))[exported];
  };
  scope.pendingStore = pageStore(load, storage, scope.console.warn, { request: (_key, work) => work() });
  scope.host = scope;
  vm.createContext(scope);
  vm.runInContext(glueDeclarations(readFileSync(new URL('../glue.js', import.meta.url), 'utf8'), ['headOp', 'headTitle', 'headAddress', 'apply']), scope);
  return async (...ops) => { scope.apply({ ops }); await scope.pendingStore.flush(); };
}
const write = value => ({ op: 'store', name: 'token', value });

test('a batch with no store ops retries failures, once per name until success or replacement', async () => {
  const storage = page(1000), warned = [];
  let blocked = true;
  const set = storage.setItem;
  storage.setItem = (...args) => { if (blocked) throw new Error('unavailable'); set(...args); };
  const apply = host(() => storage, warned);
  await apply(write('first')); await apply(); await apply();
  expect(warned).toHaveLength(1);
  blocked = false; await apply();
  expect(storage.getItem('exact.secret.token')).toBe('first');
  blocked = true; await apply(write('second')); await apply();
  expect(warned).toHaveLength(2);
  await apply(write('third')); await apply();
  expect(warned).toHaveLength(3);
  blocked = false; await apply();
  expect(storage.getItem('exact.secret.token')).toBe('third');
  blocked = true; await apply(write('obsolete'));
  await apply(write(null)); blocked = false; await apply();
  expect(storage.getItem('exact.secret.token')).toBeNull();
});

test('a failed write is owed while its key holds what it held at the failure', async () => {
  const storage = page(1000, { 'exact.state.theme': '"light"' }), set = storage.setItem;
  let refusing = true;
  storage.setItem = (k, v) => { if (refusing && k === 'exact.state.theme') throw new Error('unavailable'); set(k, v); };
  const load = async () => (await import('../storage-environment.js')).retrySecretWrite;
  const store = pageStore(load, () => storage, () => {}, { request: (_key, work) => work() });
  store.set('exact.state.theme', '"dark"');
  await store.flush();
  // Another tab's write to another key leaves the choice owed; one to its key supersedes it, and its retry with it, so
  // that tab's return to the value seen at the failure stands.
  set('exact.state.b', '9');
  expect(store.owed(false)).toEqual([['exact.state.theme', '"dark"']]);
  expect(store.owed(true)).toEqual([]);
  set('exact.state.theme', '"red"');
  expect(store.owed(false)).toEqual([]);
  set('exact.state.theme', '"light"');
  expect(store.owed(false)).toEqual([]);
  refusing = false;
  await store.flush();
  expect(storage.getItem('exact.state.theme')).toBe('"light"');
});

test("another tab's write to a key lets go of a failed write to it, even when the key holds the value seen at the failure", async () => {
  const storage = page(1000, { 'exact.state.theme': '"light"', 'exact.state.size': '1' }), set = storage.setItem;
  let refusing = true;
  storage.setItem = (k, v) => { if (refusing) throw new Error('unavailable'); set(k, v); };
  const load = async () => (await import('../storage-environment.js')).retrySecretWrite;
  const session = page(1000), setSession = session.setItem;
  session.setItem = (k, v) => { if (refusing) throw new Error('unavailable'); setSession(k, v); };
  const store = pageStore(load, name => name.startsWith(WINDOW_STATE) ? session : storage, () => {}, { request: (_key, work) => work() });
  store.set('exact.state.theme', '"dark"');
  store.set('exact.state.size', '2');
  store.set(WINDOW_STATE + 'draft', '"x"');
  await store.flush();
  // The other tab chooses red, then light again, before this one hears of either.
  set('exact.state.theme', '"red"');
  set('exact.state.theme', '"light"');
  store.heard('exact.state.theme', false);
  expect(store.owed(false)).toEqual([['exact.state.size', '2']]);
  // A cleared area lets go of every failed write to it, and only to it.
  store.heard(null, false);
  expect(store.owed(false)).toEqual([]);
  expect(store.owed(true)).toEqual([[WINDOW_STATE + 'draft', '"x"']]);
  refusing = false;
  await store.flush();
  expect(storage.getItem('exact.state.theme')).toBe('"light"');
  expect(storage.getItem('exact.state.size')).toBe('1');
});

test('a browser without toWellFormed reads the store, a lone surrogate as U+FFFD', () => {
  const toWellFormed = String.prototype.toWellFormed;
  delete String.prototype.toWellFormed;
  globalThis.localStorage = page(1000, { 'exact.state.theme': '"dark"', 'exact.secret.token': 'a\ud800b\ud83d\ude00' });
  try {
    expect(pageEntries(false)).toEqual([['exact.state.theme', '"dark"'], ['token', 'a\ufffdb\ud83d\ude00']]);
  } finally {
    String.prototype.toWellFormed = toWellFormed;
    delete globalThis.localStorage;
  }
});

test('the first boot reads both storage areas, and one it cannot read warns and is left out', () => {
  const area = (key, value, refused) => ({ length: 1, key: () => key, getItem() {
    if (refused) throw new Error('storage unavailable');
    return value;
  } });
  for (const refused of [false, true]) {
    const stored = [], warnings = [];
    const f = vm.createContext({ host: { incarnation: 0, wasm: { exact_store: text => { stored.push(text); return 0; } } },
      agentKeepsStore: true, writeIn: value => value, WINDOW_STATE, console: { warn: (...args) => warnings.push(args) },
      localStorage: area('exact.state.theme', '"dark"'), sessionStorage: area(WINDOW_STATE + 'selection', 'a\0b\ud800', refused) });
    vm.runInContext(glueDeclarations(wasmSource, ['storeName', 'wellFormed', 'pageEntries', 'restoreStore']), f);
    f.restoreStore();
    expect(warnings).toEqual(refused ? [['exact: window state', 'Error: storage unavailable']] : []);
    // Any text reaches the runner: a NUL as itself, a lone surrogate as U+FFFD.
    const window = refused ? [] : [[WINDOW_STATE + 'selection', 'a\0b\ufffd']];
    expect(stored.map(text => JSON.parse(text))).toEqual([[['exact.state.theme', '"dark"'], ...window]]);
    // A replacement carries its runner's store.
    f.host.incarnation = 1;
    f.restoreStore();
    expect(stored).toHaveLength(1);
  }
});

test('an inaccessible localStorage cannot safely retry an unobserved secret; a nameless drive never opens it', async () => {
  const storage = page(1000, { 'exact.secret.token': 'old' }), warned = [];
  let blocked = true;
  const get = () => { if (blocked) throw new Error('disabled storage'); return storage; };
  const apply = host(get, warned);
  await apply(write('new')); await apply(write(null)); await apply();
  expect(warned).toHaveLength(2);
  blocked = false; await apply();
  expect(storage.getItem('exact.secret.token')).toBe('old');
  blocked = true; await apply(write(null)); await apply(write('latest'));
  blocked = false; await apply();
  expect(storage.getItem('exact.secret.token')).toBe('old');
  let reads = 0;
  const memoryWarnings = [];
  const memory = host(() => { reads++; throw new Error('must not open storage'); }, memoryWarnings, false);
  await memory(write('private')); await memory();
  expect(reads).toBe(0);
  expect(memoryWarnings).toEqual([]);
});

test('a durable write the quota refuses forgets the kept answers and is written', () => {
  const storage = page(200, {
    'exact.secret.exact.kept.library': 'k'.repeat(120),
    'exact.secret.token': 'old',
    'exact.state.theme': 'dark',
  });
  const warned = [];
  storeInPage(storage, 'token', 't'.repeat(80), (...line) => warned.push(line));
  expect(warned).toEqual([]);
  expect(storage.getItem('exact.secret.token')).toBe('t'.repeat(80));
  expect(storage.getItem('exact.secret.exact.kept.library')).toBeNull();
  expect(storage.getItem('exact.state.theme')).toBe('dark');
  // A persisted state too, under its own name.
  storage.setItem('exact.secret.exact.kept.library', 'k'.repeat(40));
  storeInPage(storage, 'exact.state.theme', 'l'.repeat(60), (...line) => warned.push(line));
  expect(storage.getItem('exact.state.theme')).toBe('l'.repeat(60));
  expect(storage.getItem('exact.secret.exact.kept.library')).toBeNull();
});

test('a kept answer the quota refuses leaves the older one and evicts nothing durable', () => {
  const storage = page(200, {
    'exact.secret.exact.kept.library': 'old',
    'exact.secret.token': 't'.repeat(100),
  });
  const warned = [];
  storeInPage(storage, 'exact.kept.library', 'k'.repeat(150), (...line) => warned.push(line));
  expect(warned.map(l => l[1])).toEqual(['exact.kept.library']);
  expect(storage.getItem('exact.secret.exact.kept.library')).toBe('old');
  expect(storage.getItem('exact.secret.token')).toBe('t'.repeat(100));
});

test('a durable write that still does not fit is said, and the kept answers are put back', () => {
  const storage = page(100, { 'exact.state.theme': 'd'.repeat(30), 'exact.secret.exact.kept.library': 'k'.repeat(20) });
  const warned = [];
  storeInPage(storage, 'token', 't'.repeat(80), (...line) => warned.push(line));
  expect(warned.map(l => l[1])).toEqual(['token']);
  expect(storage.getItem('exact.secret.token')).toBeNull();
  expect(storage.getItem('exact.state.theme')).toBe('d'.repeat(30));
  expect(storage.getItem('exact.secret.exact.kept.library')).toBe('k'.repeat(20));
  // Forgetting writes nothing, so it never meets the quota.
  storeInPage(storage, 'exact.state.theme', null);
  expect(storage.getItem('exact.state.theme')).toBeNull();
});


test('failed page writes are fenced by a later realm or acknowledged durable write', async () => {
  const storage = page(1000, { 'exact.secret.token': 'old' }), warned = [];
  const set = storage.setItem; let blocked = true;
  storage.setItem = (...args) => { if (blocked) throw new Error('unavailable'); set(...args); };
  const apply = host(() => storage, warned);
  await apply(write('stale'));
  set('exact.secret.token', 'fresh-from-other-page');
  blocked = false; await apply();
  expect(storage.getItem('exact.secret.token')).toBe('fresh-from-other-page');
  blocked = true; await apply(write('older-retry'));
  await apply({ ...write('durable'), durable: true });
  set('exact.secret.token', 'durable'); blocked = false; await apply();
  expect(storage.getItem('exact.secret.token')).toBe('durable');
});
