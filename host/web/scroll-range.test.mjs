import { hostFixtureFile as readFileSync } from './tests/glue-fixture.mjs';
import { test, expect } from 'bun:test';

import { layoutBoxes, agentInput, viewBox, flowRun } from './agent-input.js';
import { fixture } from './glue-fixture.mjs';

// The wasm host loads the agent's helpers as `agentInput` and binds each by name (glue.js `agentInputReady`): a name
// it binds that `agentInput` lacks is undefined at the first call, as `scrollRange` once was in every `layout <target>`.
test('the wasm host binds no agent helper that agent-input.js does not hand it', () => {
  const glue = readFileSync(new URL('./wasm/agent.js', import.meta.url), 'utf8');
  const bound = /\(\{([^}]+)\} = helpers\)/.exec(glue)?.[1].split(',').map(binding => binding.trim().split(':')[0]);
  expect(bound).toContain('scrollRange');
  for (const name of bound) expect([name, typeof agentInput[name]]).toEqual([name, 'function']);
});

test('the wasm host\'s layout reports a scroller\'s range beside its offset, a hidden overflow\'s too (LLP 1012 rx/ry)', () => {
  const saved = { style: globalThis.getComputedStyle, frame: globalThis.HTMLIFrameElement };
  globalThis.getComputedStyle = () => ({ display: 'block' });
  globalThis.HTMLIFrameElement ??= class {};
  try {
    const element = (dataset, size) => ({ isConnected: true, dataset, scrollLeft: 0, scrollTop: 40, ...size, hasAttribute: () => false, getBoundingClientRect: () => ({ x: 0, y: 0, width: 400, height: 600 }) });
    const [plain, wide, fits] = layoutBoxes(new Map([
      [1, element({}, {})],
      // `overflow-x: hidden` over content 84 wider: a programmatic range all the same
      [2, element({ scroll: 'true' }, { scrollWidth: 484, clientWidth: 400, scrollHeight: 1200, clientHeight: 600 })],
      [3, element({ scroll: 'true' }, { scrollWidth: 300, clientWidth: 400, scrollHeight: 600, clientHeight: 600 })],
    ]));
    expect(plain.rx).toBeUndefined();
    expect(wide).toMatchObject({ sx: 0, sy: 40, rx: 84, ry: 600 });
    expect(fits).toMatchObject({ rx: 0, ry: 0 });
  } finally {
    globalThis.getComputedStyle = saved.style;
    globalThis.HTMLIFrameElement = saved.frame;
  }
});

// A held `expect layout` checkpoint refuses a box of negative size as a protocol fault (scripts/agent-compare.mjs), so a
// folded text whose parent's padding exceeds the parent's rectangle reports an empty content box.
test('a folded text\'s box is empty, never of negative size, when its parent\'s padding exceeds its rectangle', () => {
  const saved = { style: globalThis.getComputedStyle, doc: globalThis.document, rect: globalThis.DOMRect };
  const styles = new Map();
  globalThis.DOMRect = class { constructor(x, y, width, height) { Object.assign(this, { x, y, width, height }); } };
  globalThis.getComputedStyle = el => styles.get(el);
  globalThis.document = { createRange: () => ({ selectNodeContents() {}, getBoundingClientRect: () => ({ x: 0, y: 0, width: 0, height: 0 }) }) };
  const pad = { paddingLeft: '10px', paddingRight: '10px', paddingTop: '10px', paddingBottom: '10px' };
  try {
    // A `display: none` parent: no rectangle, its computed padding all the same.
    for (const [display, size] of [['none', 'width'], ['flex', 'height']]) {
      const parent = { getBoundingClientRect: () => ({ left: 0, right: 0, top: 0, bottom: 0 }) };
      const text = { parentElement: parent, hasAttribute: () => false };
      styles.set(parent, { display, flexDirection: 'row', alignItems: 'normal', ...pad });
      styles.set(text, { display: 'contents' });
      expect(viewBox(text)[size]).toBe(0);
    }
  } finally {
    Object.assign(globalThis, { getComputedStyle: saved.style, document: saved.doc, DOMRect: saved.rect });
  }
});

test('wasm nodeDetail and layoutBoxes inspect detached flowed inline runs and still reject genuinely stale nodes', () => {
  const f = fixture();
  const rect1 = { x: 64, y: 12, left: 64, top: 12, right: 140, bottom: 30, width: 76, height: 18 };
  const rect2 = { x: 10, y: 32, left: 10, top: 32, right: 90, bottom: 50, width: 80, height: 18 };
  const detached = { isConnected: false, localName: 'span', dataset: {}, clientWidth: 0, clientHeight: 0, parentElement: null, hasAttribute: () => false, getClientRects: () => [] };
  const stale = { isConnected: false, localName: 'span', dataset: {}, clientWidth: 0, clientHeight: 0, parentElement: null, hasAttribute: () => false, getClientRects: () => [] };
  const owner = { isConnected: true, localName: 'span', dataset: {}, parentElement: null, exactFlowOriginals: [detached], querySelector: sel => sel === ':scope > [data-flow-fragment]' ? fragment : null, checkVisibility: () => true, getBoundingClientRect: () => ({ left: 0, top: 0, right: 300, bottom: 200 }) };
  const fragment = { parentElement: owner };
  const clone1 = { exactFlowOriginal: detached, closest: () => fragment, getClientRects: () => [rect1], checkVisibility: () => true };
  const clone2 = { exactFlowOriginal: detached, closest: () => fragment, getClientRects: () => [rect2], checkVisibility: () => true };
  f.DOMRect = class { constructor(x = 0, y = 0, width = 0, height = 0) { Object.assign(this, { x, y, width, height, left: x, top: y, right: x + width, bottom: y + height }); } };
  f.document.querySelectorAll = sel => sel === '[data-flow-fragment] *' ? [clone1, clone2] : sel === '[data-exact-text]' ? [owner] : [];
  f.INHERITED_CSS = { font_size: 'font-size' };
  f.getComputedStyle = el => el === clone1
    ? { overflowX: 'visible', overflowY: 'visible', clipPath: 'none', getPropertyValue: p => (p === 'font-size' ? '15px' : '') }
    : { overflowX: 'visible', overflowY: 'visible', clipPath: 'none', getPropertyValue: () => '' };
  f.textBaseline = el => (el === clone1 ? 26 : undefined);
  f.views.set(2, owner);
  f.views.set(3, detached);
  f.views.set(4, stale);

  const detail = f.nodeDetail(3);
  expect(detail.error).toBeUndefined();
  expect(detail.space.viewport).toEqual({ x: 10, y: 12, w: 130, h: 38 });
  expect(detail.space.baseline).toBe(26);
  expect(detail.visible).toEqual({ hidden: false, inert: false, inViewport: true, clipped: false });
  expect(detail.browser.font_size).toBe('15px');
  expect(f.nodeDetail(4)).toEqual({ error: 'stale node #4' });

  const saved = { doc: globalThis.document, rect: globalThis.DOMRect };
  globalThis.DOMRect = f.DOMRect;
  globalThis.document = f.document;
  try {
    expect(flowRun(detached)).toEqual({ owner, top: detached, clones: [clone1, clone2] });
    expect(flowRun(stale)).toBe(null);
    const box = viewBox(detached);
    expect([box.x, box.y, box.width, box.height]).toEqual([10, 12, 130, 38]);
  } finally {
    globalThis.document = saved.doc;
    globalThis.DOMRect = saved.rect;
  }
});
