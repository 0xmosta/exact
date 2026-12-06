// LLP 1005: `compositionstart` and `compositionend` on plain `input` and `textarea` (web JS target).
import { expect, beforeAll, afterAll } from 'bun:test';
import { cdpBrowser, chromium, suiteBrowser } from '../../../scripts/agent-launch.mjs';
import { engineTests, need } from '../../../scripts/coverage.mjs';
import { readyPage } from './page.mjs';
import { runtimeSource, standIns } from './stand-ins.mjs';

const check = need('chrome', chromium().unavailable), engineTest = await engineTests();
const REAL = [
  'rt.js', 'clock.js', 'resources.js', 'tree.js', 'events.js', 'pieces.js', 'mount.js', 'strings.js', 'held.js', 'font-family.js',
  'grid.js', 'overlay.js', 'roster.js', 'router.js', 'route-pattern.js', 'schedule.js', 'budget.js', 'shape.js', 'elements.js', 'page-checkpoint.js',
];
const STUBS = standIns(REAL);
const moduleSource = name => (REAL.includes(name) ? runtimeSource(name) : STUBS.get(name) ?? null);

const PAGE = `<!doctype html><meta charset="utf-8"><div id="exact-root"></div>
<script type="module">
  import { P, on, onValue, onComposition, onFocus, onKey, sig, W, C, useCommands, commit, effect } from './rt.js';
  const root = document.getElementById('exact-root'), shown = sig(true);
  useCommands({ focus: () => id => window.fields[id]?.e.focus() });
  const push = (tid, msg) => window.log.push((window.f.tag ? tid + ':' : '') + msg);
  const onC = (e, k, fn, b) => on(e, k, (...a) => commit(() => fn(...a)), b);
  const bind = (tid, { tag = 'input', rewrite = v => v, compose = true } = {}) => {
    const e = root.appendChild(document.createElement(tag)), val = sig(''), disabled = sig(false), readonly = sig(false);
    P(e, 'disabled', () => disabled() ? 'true' : null);
    P(e, 'readonly', () => readonly() ? 'true' : null);
    P(e, 'value', () => val());
    onC(e, 'input', (v, ev) => {
      push(tid, 'input:' + v + ':' + ev[8]);
      if (window.f.roOnFirst && v === 'n') { window.f.roOnFirst = false; W(readonly, true); }
      W(val, rewrite(v));
      if (window.f.focusOnCommit && v === '日') C('focus', [window.f.focusOnCommit]);
      if (tid === 'removed' && v === '日') W(shown, false);
    }, onValue);
    onC(e, 'change', v => push(tid, 'change:' + v), onValue);
    onC(e, 'key', k => window.f.keys && push(tid, 'key:' + k), onKey);
    if (compose) {
      onC(e, 'compositionstart', v => {
        push(tid, 'start:' + v);
        if (window.f.lockOnStart) W(disabled, true);
        if (window.f.roOnStart) { window.f.roOnStart = false; W(readonly, true); }
        if (window.f.focusOnStart && tid === 'in') C('focus', [window.f.focusOnStart]);
      }, onComposition);
      onC(e, 'compositionend', v => {
        push(tid, 'end:' + v);
        if (window.f.blurOnEnd) { window.f.blurOnEnd = false; C('focus', ['inPlain']); }
        if (window.f.disableOnEnd) { window.f.disableOnEnd = false; W(disabled, true); }
        if (window.f.removeOnEnd) e.remove();
      }, onComposition);
    }
    onC(e, 'blur', () => window.f.blur && push(tid, 'blur'), onFocus);
    return { e, val, disabled, readonly };
  };
  const lower = v => v.toLowerCase();
  window.log = []; window.f = {};
  window.fields = {
    in: bind('in'), inPlain: bind('inPlain', { compose: false }), ta: bind('ta', { tag: 'textarea' }),
    low: bind('low', { rewrite: lower }), lowPlain: bind('lowPlain', { rewrite: lower, compose: false }),
  };
  effect(() => { if (shown()) window.fields.removed = bind('removed'); else window.fields.removed.e.remove(); });
  window.set = (t, props) => commit(() => { for (const [k, v] of Object.entries(props)) W(window.fields[t][k], v); });
  window.ready = true;
</script>`;
const ADOPT = `<!doctype html><meta charset="utf-8"><div id="exact-root"><input></div>
<script type="application/vnd.exact.checkpoint">{"location":"/adopt","answers":[],"open":[],"readers":[],"instances":[]}</script>
<script>window.ready = true;</script>`;

let server;
beforeAll(() => {
  server = Bun.serve({ hostname: '127.0.0.1', port: 0, fetch(req) {
    const p = new URL(req.url).pathname;
    if (p === '/' || p === '/adopt') return new Response(p === '/' ? PAGE : ADOPT, { headers: { 'Content-Type': 'text/html' } });
    const body = p === '/favicon.ico' ? null : moduleSource(p.slice(1));
    return body == null ? new Response(null, { status: p === '/favicon.ico' ? 204 : 404 })
      : new Response(body, { headers: { 'Content-Type': 'text/javascript' } });
  } });
});
afterAll(() => server?.stop(true));

async function inChrome(drive) {
  const suite = await cdpBrowser({ args: ['--window-size=600,400'] }), { cdp } = suite;
  try {
    const { sessionId } = await suite.page(), call = (m, p) => cdp.send(m, p, sessionId);
    const evaluate = async expression => {
      const r = await call('Runtime.evaluate', { expression, returnByValue: true, awaitPromise: true });
      if (r.exceptionDetails) throw new Error(r.exceptionDetails.exception?.description ?? r.exceptionDetails.text);
      return r.result.value;
    };
    const open = async (path = '') => {
      await readyPage(cdp, sessionId, server.url.href + path);
      await call('Emulation.setFocusEmulationEnabled', { enabled: true });
    };
    await open();
    await drive(evaluate, call, open);
  } finally { await suite.close(); }
}

const settle = ev => ev('new Promise(ok => requestAnimationFrame(() => setTimeout(() => ok([...window.log]), 0)))');
const mark = (call, text) => call('Input.imeSetComposition', { text, selectionStart: text.length, selectionEnd: text.length });
const insert = (call, text) => call('Input.insertText', { text });
const focus = (ev, tid, props = {}, flags = {}) => ev(`(() => {
  window.f = {}; window.set(${JSON.stringify(tid)}, ${JSON.stringify(props)});
  const e = window.fields[${JSON.stringify(tid)}].e;
  e.focus(); e.setSelectionRange(e.value.length, e.value.length);
  window.f = ${JSON.stringify(flags)}; window.log = [];
})()`);
const stripComp = log => log.filter(x => !x.startsWith('start:') && !x.startsWith('end:'));

check('CDP commit, cancel, focus moves, abandoned sessions, removal and adoption match the rule', () => inChrome(async (ev, call, open) => {
  for (const tid of ['in', 'ta']) {
    await focus(ev, tid); await mark(call, 'n'); await mark(call, 'に'); await insert(call, '日');
    expect(await settle(ev)).toEqual(['start:', 'input:n:true', 'input:に:true', 'input:日:true', 'end:日']);
    await focus(ev, tid, { val: 'seed' }); await mark(call, 'に'); await mark(call, '');
    const cancelled = await settle(ev);
    expect([cancelled[0], cancelled.at(-1), cancelled.filter(x => x.startsWith('end:')).length]).toEqual(['start:seed', 'end:seed', 1]);
    expect(await ev(`window.fields[${JSON.stringify(tid)}].e.value`)).toBe('seed');
  }
  await focus(ev, 'low', { val: '' }, { blur: true }); await mark(call, 'K'); await ev('window.fields.inPlain.e.focus()');
  expect(await settle(ev)).toEqual(['start:', 'input:K:true', 'end:K', 'change:K', 'blur']);
  expect(await ev('window.fields.low.e.value')).toBe('k');
  await focus(ev, 'low', { val: '' }, { blur: true, blurOnEnd: true }); await mark(call, 'K'); await insert(call, 'K');
  expect(await settle(ev)).toEqual(['start:', 'input:K:true', 'input:K:true', 'end:K', 'change:K', 'blur']);
  expect(await ev('window.fields.low.e.value')).toBe('k');
  await focus(ev, 'in', { val: 'seed' }, { lockOnStart: true }); await mark(call, 'に');
  expect(await settle(ev)).toEqual(['start:seed', 'end:seed']);
  await focus(ev, 'in', { disabled: false }); await mark(call, 'に'); await insert(call, '日');
  expect(await settle(ev)).toEqual(['start:seed', 'input:seedに:true', 'input:seed日:true', 'end:seed日']);
  // Focus move in compositionstart hands composing edits and end to the receiving field.
  await focus(ev, 'ta', { val: '' }); await focus(ev, 'in', { val: '' }, { blur: true, tag: true, focusOnStart: 'ta' });
  await mark(call, 'に'); await insert(call, '日');
  expect(await settle(ev)).toEqual(['in:start:', 'in:end:', 'in:blur', 'ta:input:に:true', 'ta:input:日:true', 'ta:end:日']);
  // Focus move from committing input closes compositionend before change and consumes the late DOM end.
  await focus(ev, 'in', { val: '' }, { blur: true, focusOnCommit: 'inPlain' }); await mark(call, 'に'); await insert(call, '日');
  expect(await settle(ev)).toEqual(['start:', 'input:に:true', 'input:日:true', 'end:日', 'change:日', 'blur']);
  // Setting readonly in compositionstart abandons the preedit; next ordinary edit or new start closes it first.
  await focus(ev, 'in', { val: '' }, { blur: true, roOnStart: true }); await mark(call, 'に');
  await ev('window.set("in", { readonly: false })'); await insert(call, '!'); await ev('window.fields.in.e.blur()');
  expect(await settle(ev)).toEqual(['start:', 'end:', 'input:!:false', 'change:!', 'blur']);
  await focus(ev, 'in', {}, { roOnStart: true }); await mark(call, 'に');
  await ev('window.set("in", { readonly: false })'); await mark(call, 'か'); await insert(call, '日');
  expect(await settle(ev)).toEqual(['start:!', 'end:!', 'start:!', 'input:!か:true', 'input:!日:true', 'end:!日']);
  // Back-to-back commit + start when compositionend blurs or disables must not leave open stuck true.
  for (const [tid, mode, extra] of [['in', { blurOnEnd: true }, ['inPlain:input:か:true']], ['ta', { disableOnEnd: true }, []]]) {
    await focus(ev, tid, { val: '', disabled: false }, { blur: true, tag: true, ...mode });
    await mark(call, 'に'); await Promise.all([insert(call, '日'), mark(call, 'か')]);
    expect(await settle(ev)).toEqual([`${tid}:start:`, `${tid}:input:に:true`, `${tid}:input:日:true`, `${tid}:end:日`, `${tid}:change:日`, `${tid}:blur`, ...extra]);
    expect(await ev(`window.fields.${tid}.e.$compose.open`)).toBe(false);
    await focus(ev, tid, { disabled: false }, { blur: true, tag: true });
    await insert(call, 'abc'); await ev(`window.fields.${tid}.e.blur()`);
    expect(await settle(ev)).toEqual([`${tid}:input:日abc:false`, `${tid}:change:日abc`, `${tid}:blur`]);
  }
  await focus(ev, 'removed', {}, { blur: true }); await mark(call, 'に'); await insert(call, '日');
  expect(await settle(ev)).toEqual(['start:', 'input:に:true', 'input:日:true', 'change:日']);
  await open('adopt'); await ev('document.querySelector("input").focus()'); await mark(call, 'に');
  expect(await ev(`(async () => {
    const rt = await import('./rt.js'); await import('./page-checkpoint.js');
    const before = document.querySelector('input'); window.log = []; let out;
    rt.mount(root => {
      const adopting = rt.adopting(), e = rt.h(root, 'input', 0, {}, 0); out = { same: e === before, adopting };
      rt.on(e, 'input', (v, ev) => rt.commit(() => window.log.push('input:' + v + ':' + ev[8])), rt.onValue);
      for (const [k, p] of [['compositionstart', 'start:'], ['compositionend', 'end:']])
        rt.on(e, k, v => rt.commit(() => window.log.push(p + v)), rt.onComposition);
    }); return out;
  })()`)).toEqual({ same: true, adopting: true });
  await insert(call, '日'); expect(await settle(ev)).toEqual(['input:日:true', 'end:日']);
  await ev(`(() => {
    window.log = []; const e = document.querySelector('input');
    const c = (k, d) => e.dispatchEvent(new CompositionEvent(k, { bubbles: true, data: d }));
    c('compositionend', 'stray'); c('compositionstart'); e.blur(); c('compositionend', 'late');
  })()`);
  expect(await settle(ev)).toEqual(['start:日', 'end:日']);
}));

check('one-sidedness: non-IME disable+reset, immediate post-commit insert, readonly preedit and held replacement', () => inChrome(async (ev, call) => {
  const pair = async (tids, run) => {
    const out = [];
    for (const tid of tids) { await focus(ev, tid, { val: '', disabled: false, readonly: false }); out.push(await run(tid)); }
    expect(stripComp(out[0])).toEqual(out[1]); return out[0];
  };
  expect(await pair(['in', 'inPlain'], async tid => {
    await insert(call, 'draft'); await ev(`window.set(${JSON.stringify(tid)}, { disabled: true, val: 'reset' })`); return settle(ev);
  })).toEqual(['input:draft:false', 'change:draft']);
  for (const next of ['日', '!']) expect(await pair(['in', 'inPlain'], async () => {
    await mark(call, 'n'); await mark(call, 'に'); await Promise.all([insert(call, '日'), insert(call, next)]); return settle(ev);
  })).toEqual(['start:', 'input:n:true', 'input:に:true', 'input:日:true', 'end:日', `input:日${next}:false`]);
  expect(await pair(['in', 'inPlain'], async tid => {
    await ev('window.f.roOnFirst = true'); await mark(call, 'n');
    if (tid === 'in') expect(await settle(ev)).toEqual(['start:', 'input:n:true']);
    await ev(`window.set(${JSON.stringify(tid)}, { readonly: false })`); await insert(call, '日'); return settle(ev);
  })).toEqual(['start:', 'input:n:true', 'input:日:true', 'end:日']);
  const rep = await ev(`(async () => { const out = [];
    for (const tid of ['low', 'lowPlain']) {
      window.set(tid, { val: '' }); window.log = []; const e = window.fields[tid].e;
      e.dispatchEvent(new CompositionEvent('compositionstart')); e.value = 'K'; e.dispatchEvent(new InputEvent('input', { data: 'K', isComposing: true }));
      e.dispatchEvent(new CompositionEvent('compositionend', { data: 'K' })); e.value = 'replacement';
      e.dispatchEvent(new InputEvent('input', { inputType: 'insertReplacementText', data: 'replacement' }));
      await new Promise(r => setTimeout(r, 0)); out.push({ log: [...window.log], value: e.value });
    } return out; })()`);
  expect(rep[0]).toEqual({ log: ['start:', 'input:K:true', 'end:K', 'input:replacement:false'], value: 'replacement' });
  expect(stripComp(rep[0].log)).toEqual(rep[1].log); expect(rep[0].value).toBe(rep[1].value);
}));

for (const engine of ['chromium', 'firefox', 'webkit']) engineTest[engine](`${engine}: post-end committing input, stray end, key fence and removal on next start`, async () => {
  const browser = await suiteBrowser(engine);
  try {
    const page = await browser.newPage();
    await page.goto(server.url.href); await page.waitForFunction(() => window.ready === true);
    const out = await page.evaluate(async () => {
      const e = window.fields.in.e, tick = () => new Promise(r => setTimeout(r, 0));
      const comp = (k, d) => e.dispatchEvent(new CompositionEvent(k, { bubbles: true, data: d }));
      const inp = (t, init) => e.dispatchEvent(new InputEvent(t, { bubbles: true, ...init }));
      const finish = () => { comp('compositionstart'); e.value = '日'; inp('input', { isComposing: true }); comp('compositionend', '日'); };
      e.focus();
      const postEnd = async (steps, { seed = '', change = true } = {}) => {
        window.set('in', { val: seed }); window.log = [];
        comp('compositionstart'); e.value = seed + 'に'; inp('input', { data: 'に', isComposing: true, inputType: 'insertCompositionText' });
        comp('compositionend', steps.at(-1)[1]); await Promise.resolve();
        for (const [inputType, val] of steps) for (const k of ['beforeinput', 'input']) {
          if (k === 'input') e.value = val;
          const ev = new InputEvent(k, { bubbles: true, data: val }); Object.defineProperty(ev, 'inputType', { value: inputType }); e.dispatchEvent(ev);
        }
        if (change) e.dispatchEvent(new Event('change', { bubbles: true }));
        await tick(); return [...window.log];
      };
      const step = async fn => { window.log = []; fn(); await tick(); return [...window.log]; };
      return {
        firefox: await postEnd([['insertCompositionText', '日']]), webkit: await postEnd([['insertFromComposition', '日']]),
        webkitDelCancel: await postEnd([['deleteCompositionText', 'seed']], { seed: 'seed', change: false }),
        webkitDelCommit: await postEnd([['deleteCompositionText', ''], ['insertFromComposition', '日']]),
        sameTaskInsert: await step(() => {
          comp('compositionend', 'stray'); finish();
          inp('beforeinput', { inputType: 'insertText', data: '日' });
          e.value = '日日'; inp('input', { inputType: 'insertText', data: '日' });
        }),
        keyFence: await step(() => {
          window.f.keys = true; finish();
          e.dispatchEvent(new KeyboardEvent('keydown', { bubbles: true, key: 'Enter' })); window.f.keys = false;
        }),
        removedNextStart: await step(() => {
          window.f.removeOnEnd = true;
          for (const k of ['compositionstart', 'compositionend', 'compositionstart']) comp(k);
        }),
      };
    });
    expect(out).toEqual({
      firefox: ['start:', 'input:に:true', 'input:日:false', 'end:日', 'change:日'],
      webkit: ['start:', 'input:に:true', 'input:日:false', 'end:日', 'change:日'],
      webkitDelCancel: ['start:seed', 'input:seedに:true', 'input:seed:false', 'end:seed'],
      webkitDelCommit: ['start:', 'input:に:true', 'input::false', 'input:日:false', 'end:日', 'change:日'],
      sameTaskInsert: ['start:日', 'input:日:true', 'end:日', 'input:日日:false'],
      keyFence: ['start:日日', 'input:日:true', 'end:日', 'key:Enter'],
      removedNextStart: ['start:日', 'end:日'],
    });
  } finally { await browser.close(); }
}, 30000);
