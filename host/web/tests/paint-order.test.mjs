// Incremental structural facts on the server DOM use the same executor as
// the browser. These holders intentionally have no data-exact-box marker.
import { afterAll, test, expect } from 'bun:test';
import { createDocument } from '../../web-js/dom.js';
import { copyFileSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { resolve } from 'node:path';
import { bundleHostModule } from '../../web-js/glue.mjs';

const dir = mkdtempSync(resolve(tmpdir(), 'exact-paint-order-'));
afterAll(() => rmSync(dir, { recursive: true, force: true }));
copyFileSync(new URL('../../web-js/paint.js', import.meta.url), resolve(dir, 'paint.js'));
writeFileSync(resolve(dir, 'navigation.js'), await bundleHostModule(resolve(import.meta.dir, '../../..'), 'navigation.js'));
const { paintList, paintFacts, paintFlush, paintWait } = await import(resolve(dir, 'paint.js'));

function tree() {
  const doc = createDocument();
  const add = (p, kind = 'box', facts = {}) => {
    const e = doc.createElement('div');
    e.setAttribute('data-exact-f', { box: 0, text: 2048, canvas: 4, image: 0, control: 8192 }[kind]);
    for (const [k, v] of Object.entries(facts)) {
      if (k === 'zi') e.setAttribute('data-exact-zi', v);
      else (e.$pf ??= {})[k] = {
        root: 133, layout: 260, position: v === 'absolute' ? 513 : 1, wrap: 1024,
        flex: 4096, type: 16384, 'button-style': 131072, disabled: 65536,
        source: 4, semantic: 8,
      }[k];
    }
    p.append(e); paintList(e);
    return e;
  };
  const root = add(doc.root, 'box', { root: '' });
  return { doc, add, root };
}

test('a nested z insertion and removal propagates through unmarked lists to the root', () => {
  const { doc, root, add } = tree();
  const outer = add(root), holder = add(outer), follower = add(root);
  paintFlush();
  expect(holder.style.isolation).toBe('');
  const z = add(holder, 'box', { position: 'absolute', zi: '-2' });
  paintFlush();
  expect(holder.style.isolation).toBe('isolate');
  expect(outer.style.isolation).toBe('');
  expect(follower.style.isolation).toBe('isolate');
  const html = doc.rootHTML(); paintFlush(); expect(doc.rootHTML()).toBe(html);
  z.remove(); paintList(holder); paintFlush();
  expect(holder.style.isolation).toBe('');
  expect(follower.style.isolation).toBe('');
});

test('-exact-layout-transition and text-flow policy come from the actual children and siblings', () => {
  const { root, add } = tree();
  const holder = add(root), paragraph = add(holder, 'text');
  const child = add(holder, 'box', { layout: '', position: 'absolute', wrap: '' });
  paintFlush();
  expect(holder.hasAttribute('data-exact-policy')).toBe(true);
  expect(paragraph.style.isolation).toBe('isolate');
  child.remove(); paintList(holder); paintFlush();
  expect(holder.style.isolation).toBe('');
  expect(paragraph.style.isolation).toBe('');
});

test('applicability keeps authored z and responds to parent display and position', () => {
  const { root, add } = tree();
  const holder = add(root), item = add(holder, 'box', { zi: '-4' });
  paintFlush(); expect(holder.style.isolation).toBe('');
  holder.$pf = { flex: 4096 }; paintFacts(holder); paintFlush();
  expect(holder.style.isolation).toBe('isolate');
  delete holder.$pf.flex; paintFacts(holder); paintFlush();
  expect(holder.style.isolation).toBe('');
  expect(item.getAttribute('data-exact-zi')).toBe('-4');
  item.$pf = { position: 1 }; paintFacts(item); paintFlush();
  expect(holder.style.isolation).toBe('isolate');
});

test('host policy is separate from authored isolation and outside boxes contribute nothing', () => {
  const { root, add } = tree();
  const button = add(root, 'control', { type: 'button', 'button-style': 'plain', disabled: 'true' });
  const canvas = add(root, 'canvas'), image = add(root, 'image', { source: 'symbol:star' });
  const holder = add(root), dialog = add(holder, 'box', { semantic: 'dialog', position: 'relative', zi: '5' });
  paintFlush();
  for (const e of [button, canvas, image]) {
    expect(e.style.isolation).toBe('isolate');
    expect(e.hasAttribute('data-exact-own-isolation')).toBe(false);
  }
  expect(holder.style.isolation).toBe('');
  button.$pf['button-style'] = 0; paintFacts(button);
  delete image.$pf.source; paintFacts(image);
  delete dialog.$pf.semantic; paintFacts(dialog); paintFlush();
  expect(button.style.isolation).toBe('');
  expect(image.style.isolation).toBe('');
  expect(holder.style.isolation).toBe('isolate');
});

test('waiting server rows retain layout and exclusion facts for their adopted relatives', () => {
  const { root, add } = tree();
  const holder = add(root), paragraph = add(holder, 'text');
  const waiting = add(holder, 'box', { layout: '', position: 'absolute', wrap: '' });
  globalThis.__exactRender = true;
  try { paintFlush(); } finally { delete globalThis.__exactRender; }
  // A served row is its attributes alone: the summary the render wrote, and none of what the element held.
  expect(waiting.hasAttribute('data-exact-paint')).toBe(true);
  for (const held of ['$pf', '$paint', '$paintFacts']) delete waiting[held];
  paintWait(waiting);
  paintFacts(holder); paintFlush();
  expect(holder.style.isolation).toBe('isolate');
  expect(paragraph.style.isolation).toBe('isolate');
});
