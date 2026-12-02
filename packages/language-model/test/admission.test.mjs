// A create is the app's foreground act (LLP 1133.016 D5): the web's
// `LanguageModel.create()` may download the model whatever an earlier
// availability read said, so admission refuses every other caller before the
// browser is asked. The runtime's own modules run in Bun in production mode
// (js-runtime-harness.mjs), the row carries what the interface declares, and
// the implementation is the package's own over a stand-in `LanguageModel`.
import { afterEach, expect, test } from 'bun:test';
import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { runtimeHarness } from '../../../host/web/tests/js-runtime-harness.mjs';

const { freshRuntime, root } = runtimeHarness();
const declared = JSON.parse(readFileSync(resolve(import.meta.dir, '../exact.json'), 'utf8'))
  .names.find(n => n.send === 'createLanguageModel');
const info = { id: 's', contextUsage: ['?', 'n'], contextWindow: 'n', tools: ['[', 's'], overflowed: 'b' };
const rows = { createLanguageModel: ['language-model.createLanguageModel', true, { origin: declared.origin, foreground: declared.foreground }, info, '', {}, false] };

afterEach(() => { delete globalThis.LanguageModel; delete globalThis.document; });

test('only the app\'s foreground create reaches the browser\'s LanguageModel', async () => {
  const rt = await freshRuntime('create');
  const { modules } = await import(resolve(root, 'web-js-create', 'modules.js'));
  let created = 0;
  globalThis.LanguageModel = class {
    static async availability() { return 'downloadable'; }
    static async create() { created += 1; return { contextWindow: 4096, destroy() {} }; }
  };
  rt.clock.agent = false;
  modules(rows, { 'language-model': () => import('../web/index.js') });
  const create = origin => globalThis.exact.extensions.call({ extension: 'language-model', send: 'createLanguageModel', args: {}, origin });

  const refused = { error: 'NotAllowedError', message: 'person-required' };
  expect(await create('tool')).toEqual(refused);
  expect(await create('wake')).toEqual(refused);
  globalThis.document = { visibilityState: 'hidden' };
  expect(await create('app')).toEqual({ error: 'NotAllowedError' });
  expect(created).toBe(0);

  delete globalThis.document;
  expect(await create('app')).toMatchObject({ id: 'session-1' });
  expect(created).toBe(1);
});
