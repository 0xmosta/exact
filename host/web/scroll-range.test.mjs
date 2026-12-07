import { hostFixtureFile as readFileSync } from './tests/glue-fixture.mjs';
import { test, expect } from 'bun:test';

import { layoutBoxes, agentInput, viewBox } from './agent-input.js';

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
