import { expect, test } from 'bun:test';
import { existsSync } from 'node:fs';
import { resolve } from 'node:path';
import { suiteBrowser } from '../../scripts/agent-launch.mjs';
import { engineTests } from '../../scripts/coverage.mjs';
import { hostFixtureFile } from '../web/tests/glue-fixture.mjs';

// The runtime's modules in Chrome, over an empty `#exact-root`.
const root = resolve(import.meta.dir, '../..');
async function fixture(run, engine = 'chromium') {
  let browser, server;
  try {
    server = Bun.serve({ hostname: '127.0.0.1', port: 0, fetch(request) {
      const path = new URL(request.url).pathname;
      if (path === '/favicon.ico') return new Response(null, { status: 204 });
      if (path === '/app.css') return new Response('');
      if (path === '/') return new Response('<link rel="stylesheet" href="/app.css"><div id="exact-root"></div>', { headers: { 'content-type': 'text/html' } });
      if (path.endsWith('/names.js')) return new Response('export const sourceTypes={};', { headers: { 'content-type': 'text/javascript' } });
      const local = path.startsWith('/host/') ? resolve(root, '.' + path) : resolve(root, 'host', path.slice(1));
      const file = existsSync(local) ? local : resolve(root, 'host/web-js', path.split('/').pop());
      const actual = existsSync(file) ? file : resolve(root, 'host/web', path.split('/').pop());
      return new Response(hostFixtureFile(actual), { headers: { 'content-type': path.endsWith('.css') ? 'text/css' : 'text/javascript' } });
    } });
    browser = await suiteBrowser(engine);
    const page = await browser.newPage();
    await page.goto(server.url.href);
    await run(page);
  } finally { await browser?.close(); server?.stop(true); }
}

test.each([false, true])('keyed moves preserve row identity and handlers (several roots: %s)', multi => fixture(async page => {
  const result = await page.evaluate(async multi => {
    const rt = await import('/host/web-js/rt.js');
    rt.clock.agent = true;
    const items = rt.sig([1, 2, 3, 4]), picked = [];
    rt.mount(() => rt.each(document.getElementById('exact-root'), items, item => item(), (p, item) => {
      const button = rt.h(p, 'button', 0, { 'data-row': String(item()) }, String(item()));
      button.addEventListener('click', () => picked.push(item()));
      if (multi) rt.h(p, 'span', 0, { 'data-tail': String(item()) }, 'tail');
    }, 1));
    const original = [...document.querySelectorAll('button')];
    const moves = [];
    for (const next of [[4, 1, 2, 3], [3, 2, 1, 4], [1, 3, 4, 2]]) {
      rt.commit(() => rt.W(items, next));
      const buttons = [...document.querySelectorAll('button')];
      moves.push(buttons.map(e => e === original[Number(e.dataset.row) - 1]));
      for (const e of buttons) e.click();
    }
    return { moves, picked, order: [...document.querySelectorAll('[data-row], [data-tail]')].map(e => e.dataset.row ?? 'tail' + e.dataset.tail) };
  }, multi);
  expect(result.moves.flat().every(Boolean)).toBe(true);
  expect(result.picked).toEqual([4, 1, 2, 3, 3, 2, 1, 4, 1, 3, 4, 2]);
  expect(result.order).toEqual([1, 3, 4, 2].flatMap(n => multi ? [String(n), 'tail' + n] : [String(n)]));
}));

test('a style binding writes the live style once, including its first value and refusals', () => fixture(async page => {
  const result = await page.evaluate(async () => {
    const { css } = await import('/host/web-js/rt.js');
    const el = document.createElement('span'), writes = [];
    const set = el.style.setProperty, remove = el.style.removeProperty;
    el.style.setProperty = function(...args) { writes.push(args); return set.apply(this, args); };
    el.style.removeProperty = function(...args) { writes.push(args); return remove.apply(this, args); };
    const colors = [], counts = [];
    for (const value of ['rgb(12, 34, 56)', 'not-a-color', 'rgb(23, 45, 67)', 'rgb(23, 45, 67)', '', null]) {
      writes.length = 0;
      css(el, 'color', '', value);
      colors.push(el.style.color); counts.push(writes.length);
    }
    el.style.color = 'rgb(34, 56, 78)'; writes.length = 0;
    css(el, 'color', '', 'rgb(34, 56, 78)', true);
    const adopted = writes.length;
    css(el, '--empty', '', '');
    return { colors, counts, adopted, empty: el.style.getPropertyValue('--empty') };
  });
  expect(result.colors).toEqual(['rgb(12, 34, 56)', 'unset', 'rgb(23, 45, 67)', 'rgb(23, 45, 67)', 'unset', '']);
  expect(result.counts).toEqual([1, 1, 1, 0, 1, 1]);
  expect(result.adopted).toBe(0);
  expect(result.empty).toBe('');
}));

// The mount looks at the document once; after that a commit looks only while a field built or bound may be waiting.
test('a commit looks for autofocus fields only while one may be waiting', () => fixture(async page => {
  const result = await page.evaluate(async () => {
    const rt = await import('/host/web-js/rt.js');
    const root = document.getElementById('exact-root'), query = root.querySelectorAll;
    const scans = [];
    let n = 0;
    root.querySelectorAll = function(selector) {
      if (selector.includes('[autofocus]')) n++;
      return query.call(this, selector);
    };
    const step = (name, f) => { const was = n; f(); scans.push([name, n - was]); };
    const label = rt.sig('first'), enabled = rt.sig(false);
    let first, second;
    step('mount', () => rt.mount(() => rt.P(rt.h(root, 'span', 0, 0, 0), 'text', label)));
    step('text', () => rt.commit(() => rt.W(label, 'second')));
    step('literal', () => { first = rt.h(root, 'input', 0, { autofocus: 'true' }, 0); rt.commit(() => {}); });
    const literal = document.activeElement === first;
    first.blur();
    step('after', () => rt.commit(() => rt.W(label, 'third')));
    step('quiet', () => rt.commit(() => rt.W(label, 'fourth')));
    step('bound', () => { second = rt.h(root, 'input', 0, 0, 0); rt.P(second, 'autofocus', enabled); rt.commit(() => rt.W(enabled, true)); });
    return { scans, literal, bound: document.activeElement === second };
  });
  expect(result.literal).toBe(true);
  expect(result.bound).toBe(true);
  // `after` looks once more and finds every field offered.
  expect(result.scans).toEqual([['mount', 1], ['text', 0], ['literal', 1], ['after', 1], ['quiet', 0], ['bound', 1]]);
}));

test('autofocus candidates follow DOM order after a move and are offered only once', () => fixture(async page => {
  const result = await page.evaluate(async () => {
    const rt = await import('/host/web-js/rt.js'), root = document.getElementById('exact-root');
    const back = rt.h(root, 'input', 0, { autofocus: 'true' }, 0);
    const front = rt.h(root, 'input', 0, { autofocus: 'true' }, 0);
    root.insertBefore(front, back);
    rt.commit(() => {});
    const first = document.activeElement === front;
    front.blur();
    rt.commit(() => {});
    const second = document.activeElement === back;
    back.blur();
    rt.commit(() => {});
    return { first, second, done: document.activeElement === document.body };
  });
  expect(result).toEqual({ first: true, second: true, done: true });
}));

test.each([false, true])('deferred adoption preserves autofocus suppression (carried reload: %s)', carried => fixture(async page => {
  const result = await page.evaluate(async carried => {
    await import('/host/web-js/page-checkpoint.js'); // hears the reader's acts on waiting rows
    const rt = await import('/host/web-js/rt.js');
    const { prepareDev } = await import('/host/web-js/checkpoint.js');
    const root = document.getElementById('exact-root');
    root.innerHTML = '<div></div>'.repeat(9999) + '<div><input autofocus style="display:none"></div>';
    const field = root.lastElementChild.firstChild;
    if (carried) {
      const cp = document.createElement('script');
      cp.type = 'application/vnd.exact.dev-checkpoint';
      cp.textContent = '{}';
      document.head.append(cp);
    }
    rt.checkpoint().kept = new Map();
    const restore = prepareDev(), now = performance.now.bind(performance);
    let elapsed = now(), adopted = 0;
    // Exhaust the adoption budget after the first row without depending on machine speed.
    performance.now = () => elapsed += 100;
    try {
      rt.mount(() => rt.each(root, () => Array.from({ length: 10000 }, (_, i) => i), item => item(), (p, item) => {
        adopted++;
        const row = rt.h(p, 'div', 0, 0, 0);
        if (item() === 9999) rt.h(row, 'input', 0, { autofocus: 'true' }, 0);
      }, 1));
    } finally { performance.now = now; }
    restore();
    const initial = adopted;
    field.dispatchEvent(new Event('input', { bubbles: true }));
    const deferred = adopted;
    field.style.display = '';
    rt.commit(() => {});
    return { initial, deferred, identity: root.lastElementChild.firstChild === field, focused: document.activeElement === field };
  }, carried);
  expect(result).toEqual({ initial: 1, deferred: 2, identity: true, focused: !carried });
}));

// A row waiting for its adoption slice has run no `h()`: its rendered field is a candidate from the mount's offer on.
test.each(['earlier', 'parsed'])('a rendered field awaiting adoption is a candidate at mount (%s)', mode => fixture(async page => {
  const result = await page.evaluate(async mode => {
    await import('/host/web-js/page-checkpoint.js'); // hears the reader's acts on waiting rows
    const rt = await import('/host/web-js/rt.js');
    const root = document.getElementById('exact-root');
    root.innerHTML = '<div>' + '<div></div>'.repeat(5) + '<div><input autofocus></div>' + '<div></div>'.repeat(4) + '</div><input autofocus>';
    const waiting = root.firstChild.children[5].firstChild, after = root.lastChild;
    // As the browser's own autofocus does while it parses the page.
    if (mode === 'parsed') waiting.focus();
    rt.checkpoint().kept = new Map();
    const now = performance.now.bind(performance);
    let elapsed = now();
    performance.now = () => elapsed += 100;
    try {
      rt.mount(() => {
        const list = rt.h(root, 'div', 0, 0, 0);
        rt.each(list, () => Array.from({ length: 10 }, (_, i) => i), item => item(), (p, item) => {
          const row = rt.h(p, 'div', 0, 0, 0);
          if (item() === 5) rt.h(row, 'input', 0, { autofocus: 'true' }, 0);
        }, 1);
        rt.h(root, 'input', 0, { autofocus: 'true' }, 0);
      });
    } finally { performance.now = now; }
    const atMount = document.activeElement === waiting ? 'waiting' : document.activeElement === after ? 'after' : 'other';
    if (mode === 'parsed') waiting.blur();
    // The slice adopts the row, then a commit runs.
    waiting.dispatchEvent(new Event('input', { bubbles: true }));
    rt.commit(() => {});
    const afterCommit = document.activeElement === waiting ? 'waiting' : document.activeElement === after ? 'after' : 'body';
    return { atMount, afterCommit, identity: root.firstChild.children[5].firstChild === waiting };
  }, mode);
  // Offered at mount, the waiting field takes the focus (or keeps the parser's); the field after it waits its turn.
  expect(result).toEqual({ atMount: 'waiting', afterCommit: mode === 'parsed' ? 'after' : 'waiting', identity: true });
}));

// Rows wait under two lists and under a list inside the first list's rows, with every slice held.
test('a list that changes adopts its own waiting rows and leaves the other lists\' to their slices', () => fixture(async page => {
  const result = await page.evaluate(async () => {
    await import('/host/web-js/page-checkpoint.js'); // hears the reader's acts on waiting rows
    const rt = await import('/host/web-js/rt.js');
    const root = document.getElementById('exact-root');
    const group = '<section>' + '<b></b>'.repeat(3) + '</section>';
    root.innerHTML = `<div>${group.repeat(6)}</div><div>${'<p></p>'.repeat(4)}</div>`;
    const rendered = [...root.querySelectorAll('section, b, p')];
    rt.checkpoint().kept = new Map();
    const now = performance.now.bind(performance), postTask = scheduler.postTask;
    let elapsed = now(), slice = null;
    const built = { group: 0, inner: 0, other: 0 }, steps = [];
    const step = name => steps.push([name, built.group, built.inner, built.other]);
    const inner = rt.sig([0, 1, 2]), other = rt.sig([0, 1, 2, 3]);
    performance.now = () => elapsed += 100;
    scheduler.postTask = f => { slice = f; return new Promise(() => {}); };
    try {
      rt.mount(() => {
        rt.each(rt.h(root, 'div', 0, 0, 0), () => [0, 1, 2, 3, 4, 5], item => item(), (p, item) => {
          built.group++;
          rt.each(rt.h(p, 'section', 0, 0, 0), item() ? () => [0, 1, 2] : inner, item => item(), p => { built.inner++; rt.h(p, 'b', 0, 0, 0); }, 1);
        }, 1);
        rt.each(rt.h(root, 'div', 0, 0, 0), other, item => item(), p => { built.other++; rt.h(p, 'p', 0, 0, 0); }, 1);
      });
      performance.now = now;
      step('mount');
      rt.commit(() => rt.W(other, [3, 0, 1, 2, 4]));
      step('the second list changes');
      rt.commit(() => rt.W(inner, [2, 1]));
      step('the first group\'s list changes');
      root.firstChild.children[4].lastChild.dispatchEvent(new Event('pointerdown', { bubbles: true }));
      step('a press in the fifth group');
      while (slice) { const f = slice; slice = null; f(); }
      step('the slices');
    } finally { performance.now = now; scheduler.postTask = postTask; }
    const kept = rendered.filter(e => e.isConnected);
    return { steps, kept: kept.length, adopted: kept.every(e => e.$exactTree), settled: rt.inflight.n,
      shape: [...root.children].map(list => [...list.children].map(e => e.children.length)),
      afresh: rt.journal.filter(line => line.includes('afresh')) };
  });
  expect(result.steps).toEqual([
    ['mount', 1, 1, 1],
    ['the second list changes', 1, 1, 5],
    ['the first group\'s list changes', 1, 3, 5],
    ['a press in the fifth group', 2, 6, 5],
    ['the slices', 6, 18, 5],
  ]);
  // Every rendered element but the removed `b` is the one the plan now owns.
  expect(result).toMatchObject({ kept: 27, adopted: true, settled: 0, afresh: [],
    shape: [[2, 3, 3, 3, 3, 3], [0, 0, 0, 0, 0]] });
}));

// LLP 1048.001 D5. Rows 1 to 11 wait for their slices, which never run. Each from the third on is rendered otherwise
// than the plan builds it, so adopting it builds it afresh. A real press ends in a click only while the pressed
// element is still in the document, so the browser's own input is what these drive.
const engineTest = await engineTests(['chromium', 'webkit']);
for (const engine of ['chromium', 'webkit']) engineTest[engine](`a press, an edit or a focus on a waiting row built afresh reaches the same control on ${engine}`, () => fixture(async page => {
  await page.evaluate(async () => {
    await import('/host/web-js/page-checkpoint.js');
    const rt = await import('/host/web-js/rt.js');
    const root = document.getElementById('exact-root');
    const pick = (i, text = `Pick ${i}`) => `<button data-exact-on="press" data-testid="pick-${i}">${text}</button>`;
    const field = i => `<input data-exact-on="input" data-testid="field-${i}">`;
    root.innerHTML = '<div>' + [
      `<div>${pick(0)}${field(0)}</div>`,
      `<div>${pick(1)}${field(1)}</div>`,
      `<p>${pick(2)}${field(2)}</p>`,
      `<div>${pick(3)}<i></i>${field(3)}</div>`,
      `<p>${pick(4, 'Remove 4')}${field(4)}</p>`,
      `<p>${pick(5)}${field(5)}</p>`,
      `<p>${field(6)}${pick(6)}</p>`,
      `<a href="#seven" data-exact-on="press" data-testid="row-7"><i>rendered</i></a>`,
      `<p>${pick(8)}${field(8)}</p>`,
      `<p>${pick(9)}${field(9)}</p>`,
      `<p>${pick(10)}${field(10)}</p>`,
      `<p><a href="#eleven" data-testid="link-11">Eleven</a></p>`,
    ].join('') + '</div>';
    for (const e of root.firstChild.children) e.dataset.rendered = '';
    const rendered = i => root.firstChild.children[i];
    rendered(9).lastChild.value = 'early';
    // What the reader did before the runtime ran (capture.js), and the field they left the focus in.
    globalThis.exact = { taps: () => [{ type: 'click', target: rendered(9).firstChild }, { type: 'input', target: rendered(9).lastChild }] };
    rendered(10).lastChild.focus();
    rt.checkpoint().kept = new Map();
    const heard = [];
    // As the router takes a link's click (router.js).
    document.addEventListener('click', ev => {
      if (!ev.target.closest('a[href]:not([data-exact-on])')) return;
      ev.preventDefault();
      heard.push(`routed ${ev.target.dataset.testid}`);
    }, true);
    globalThis.state = () => ({
      heard: heard.splice(0),
      afresh: [...root.firstChild.children].flatMap((e, i) => 'rendered' in e.dataset ? [] : [i]),
      dropped: rt.journal.filter(line => line.includes(' dropped ')).map(line => line.slice(line.indexOf(' ') + 1)),
      focus: document.activeElement.dataset.testid ?? null,
    });
    const now = performance.now.bind(performance), scheduler = globalThis.scheduler;
    let elapsed = now();
    // The adoption's budget ends with the first row, and no slice runs.
    performance.now = () => elapsed += 100;
    Object.defineProperty(globalThis, 'scheduler', { value: { postTask: () => new Promise(() => {}) }, configurable: true });
    try {
      rt.mount(() => rt.each(rt.h(root, 'div', 0, 0, 0), () => [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11], item => item(), (p, item) => {
        const i = item();
        if (i === 11) return rt.h(rt.h(p, 'div', 0, 0, 0), 'a', 0, { href: '#eleven', 'data-testid': 'link-11' }, 'Eleven');
        if (i === 7) {
          const row = rt.h(p, 'a', 0, { href: '#seven', 'data-exact-on': 'press', 'data-testid': 'row-7' }, 0);
          rt.on(row, 'press', () => heard.push('row 7'), rt.onPress);
          return rt.h(row, 'span', 0, 0, 'built');
        }
        const row = rt.h(p, 'div', 0, 0, 0);
        const button = () => rt.on(rt.h(row, 'button', 0, { 'data-exact-on': 'press', 'data-testid': `pick-${i}` }, `Pick ${i}`), 'press', () => heard.push(`pick ${i}`), rt.onPress);
        if (i !== 6) button();
        rt.on(rt.h(row, 'input', 0, { 'data-exact-on': 'input', 'data-testid': `field-${i}` }, 0), 'input', value => heard.push(`field ${i} ${value}`), rt.onValue);
        if (i === 6) button();
      }, 1));
    } finally {
      performance.now = now;
      Object.defineProperty(globalThis, 'scheduler', { value: scheduler, configurable: true });
    }
  });
  const state = () => page.evaluate(() => state());
  // The early press and edit went to the row built afresh for them, whose field shows what the reader left in it.
  expect(await state()).toEqual({ heard: ['pick 9', 'field 9 early'], afresh: [9], dropped: [], focus: 'field-10' });
  expect(await page.getByTestId('field-9').inputValue()).toBe('early');
  // A key in the focused field of a waiting row types into the new field, which hears the edit.
  await page.keyboard.type('k');
  expect(await state()).toEqual({ heard: ['field 10 k'], afresh: [9, 10], dropped: [], focus: 'field-10' });
  // A row that is the plan's projection is adopted in place.
  await page.getByTestId('pick-1').click();
  expect(await state()).toMatchObject({ heard: ['pick 1'], afresh: [9, 10] });
  // A press reaches its button once, whether the row differs at its root or after the button, where adopting had
  // bound the rendered button before it found the difference.
  await page.getByTestId('pick-2').click();
  await page.getByTestId('pick-3').click();
  expect(await state()).toMatchObject({ heard: ['pick 2', 'pick 3'], afresh: [2, 3, 9, 10], dropped: [] });
  // A button that the new row names otherwise is not the one pressed.
  await page.getByTestId('pick-4').click();
  expect(await state()).toMatchObject({ heard: [], afresh: [2, 3, 4, 9, 10], dropped: ['document: a click was dropped (its row was built afresh without its control)'] });
  // A press on a field focuses it, and what is typed next is the new field's.
  await page.getByTestId('field-5').click();
  await page.keyboard.type('ab');
  expect(await state()).toMatchObject({ heard: ['field 5 a', 'field 5 ab'], afresh: [2, 3, 4, 5, 9, 10], focus: 'field-5' });
  // Tab moves the focus into the next row, built afresh around it.
  await page.keyboard.press('Tab');
  expect(await state()).toMatchObject({ heard: [], afresh: [2, 3, 4, 5, 6, 9, 10], focus: 'field-6' });
  // The row's own press is its root's, whatever the row holds now, and its link goes nowhere by itself.
  await page.getByTestId('row-7').click();
  expect(await state()).toMatchObject({ heard: ['row 7'], afresh: [2, 3, 4, 5, 6, 7, 9, 10] });
  // A link that no control of its row hears is the router's, once.
  await page.getByTestId('link-11').click();
  expect(await state()).toMatchObject({ heard: ['routed link-11'], afresh: [2, 3, 4, 5, 6, 7, 9, 10, 11] });
  expect(new URL(page.url()).hash).toBe('');
  // A press that ends off its button is no click: the row is built afresh once the press has ended.
  const from = await page.getByTestId('pick-8').boundingBox(), to = await page.getByTestId('pick-0').boundingBox();
  await page.mouse.move(from.x + from.width / 2, from.y + from.height / 2);
  await page.mouse.down();
  expect(await state()).toMatchObject({ heard: [], afresh: [2, 3, 4, 5, 6, 7, 9, 10, 11] });
  await page.mouse.move(to.x + to.width / 2, to.y + to.height / 2);
  await page.mouse.up();
  await page.waitForFunction(() => state().afresh.includes(8));
  expect(await state()).toMatchObject({ heard: [], dropped: ['document: a click was dropped (its row was built afresh without its control)'] });
}, engine), 30000);

// expo/exact#543: a box whose transform changes frame after frame is its own compositor layer while it changes, and
// is not once the transform has held for 200 ms; one change, or another property's, promotes nothing.
test('a box whose transform changes every frame is promoted while it changes', () => fixture(async page => {
  const result = await page.evaluate(async () => {
    const { css } = await import('/host/web-js/rt.js');
    const box = document.getElementById('exact-root').appendChild(document.createElement('div'));
    const frame = () => new Promise(ok => requestAnimationFrame(() => ok()));
    const hint = () => box.style.getPropertyValue('will-change').split(', ').sort().join(', ');
    css(box, 'scale', '', 1.5);
    await frame();
    css(box, 'width', 'px', 10);
    await frame();
    css(box, 'width', 'px', 20);
    const once = hint();
    for (let i = 0; i < 4; i++) {
      await frame();
      css(box, 'scale', '', 1.5 + i / 10);
      css(box, 'translate', '', `${i}px 0px`);
    }
    const moving = hint();
    await new Promise(ok => setTimeout(ok, 120));
    const held = hint();
    await new Promise(ok => setTimeout(ok, 200));
    return { once, moving, held, settled: hint() };
  });
  expect(result).toEqual({ once: '', moving: 'scale, translate', held: 'scale, translate', settled: '' });
}), 60_000);

test('owned checkpoint answers with colliding paths take linear work in page order', () => fixture(async page => {
  const result = await page.evaluate(async () => {
    const rt = await import('/host/web-js/rt.js');
    const { keptOwned } = await import('/host/web-js/each.js');
    const path = '0=s:a/1=s:b/1=s:c', other = '0=s:other';
    let visits = 0, argumentReads = 0;
    const answers = Array.from({ length: 128 }, (_, i) => [[i], `answer ${i}`, false, false, path]);
    const candidates = new Proxy(answers.map((_, i) => i), {
      get(target, key, receiver) {
        if (/^\d+$/.test(String(key))) visits++;
        return Reflect.get(target, key, receiver);
      },
    });
    const kept = { source: 'mirror', answers, next: 0, byPath: new Map([[path, candidates]]) };
    rt.checkpoint().kept = new Map([['answer', kept]]);
    const read = (i, at = path) => keptOwned('answer', 'mirror', () => { argumentReads++; return [i]; }, 's', at)?.[1] ?? null;
    const values = [];
    let reordered, wrongPath, moved, missing, typed, orderedVisits, orderedReads, missingReads;
    rt.mount(() => {
      for (let i = 0; i < answers.length; i++) values.push(read(i));
      orderedVisits = visits;
      orderedReads = argumentReads;
      // The cursor can point at another instance, even when its arguments match.
      answers.push([[0], 'other instance', false, false, other]);
      kept.byPath.set(other, [128]);
      wrongPath = read(0);
      reordered = read(100);
      moved = read(128);
      const beforeMissing = argumentReads;
      missing = read(0, 'absent');
      missingReads = argumentReads - beforeMissing;
      kept.next = answers.length;
      candidates.push(answers.length, answers.length + 1);
      answers.push([[7], 42, false, false, path], [[7], 'typed answer', false, false, path]);
      typed = read(7);
    });
    return { values, visits: orderedVisits, argumentReads: orderedReads, wrongPath, reordered, moved, missing, missingReads, typed };
  });
  expect(result.values).toEqual(Array.from({ length: 128 }, (_, i) => `answer ${i}`));
  expect(result.argumentReads).toBe(128);
  expect(result.visits).toBeLessThanOrEqual(128);
  expect(result.wrongPath).toBe('answer 0');
  expect(result.reordered).toBe('answer 100');
  expect(result.moved).toBeNull();
  expect(result.missing).toBeNull();
  expect(result.missingReads).toBe(0);
  expect(result.typed).toBe('typed answer');
}));
