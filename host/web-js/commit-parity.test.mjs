import { expect, test } from 'bun:test';
import { existsSync } from 'node:fs';
import { suiteBrowser } from '../../scripts/agent-launch.mjs';
import { hostFixtureFile } from '../web/tests/glue-fixture.mjs';

function serve() {
  return Bun.serve({
    hostname: '127.0.0.1',
    port: 0,
    fetch(request) {
      const path = new URL(request.url).pathname;
      if (path === '/favicon.ico') return new Response(null, { status: 204 });
      if (path.endsWith('/names.js')) return new Response('export const sourceTypes={};', { headers: { 'content-type': 'text/javascript' } });
      if (path === '/') return new Response('<!doctype html><div id="exact-root"></div>', { headers: { 'content-type': 'text/html' } });
      const local = new URL('../..' + path, import.meta.url);
      const file = existsSync(local) ? local : new URL('../web/' + path.split('/').pop(), import.meta.url);
      return new Response(hostFixtureFile(file), { headers: { 'content-type': 'text/javascript' } });
    },
  });
}

async function inChrome(fn) {
  const server = serve();
  const browser = await suiteBrowser();
  const page = await browser.newPage();
  try {
    await page.goto(server.url.href);
    return await page.evaluate(fn);
  } finally {
    await page.close();
    server.stop(true);
  }
}

test('x_range traps RangeCount on negative, fractional, and non-finite numbers and TypeMismatch on non-numbers', async () => {
  const got = await inChrome(async () => {
    const { x_range } = await import('/host/web-js/budget.js');
    const catchMsg = fn => {
      try { fn(); return null; } catch (e) { return e.message; }
    };
    return {
      neg: catchMsg(() => x_range(-1, 0, 7)),
      frac: catchMsg(() => x_range(1.5, 0, 8)),
      nan: catchMsg(() => x_range(NaN, 0, 9)),
      inf: catchMsg(() => x_range(Infinity, 0, 10)),
      ninf: catchMsg(() => x_range(-Infinity, 0, 11)),
      str: catchMsg(() => x_range('3', 0, 12)),
      negZero: x_range(-0, 0, 13),
      three: x_range(3, 0, 14),
    };
  });
  expect(got).toEqual({
    neg: 'Trap(RangeCount { pc: 7, non_finite: false })',
    frac: 'Trap(RangeCount { pc: 8, non_finite: false })',
    nan: 'Trap(RangeCount { pc: 9, non_finite: true })',
    inf: 'Trap(RangeCount { pc: 10, non_finite: true })',
    ninf: 'Trap(RangeCount { pc: 11, non_finite: true })',
    str: 'Trap(TypeMismatch { pc: 12 })',
    negZero: [],
    three: [0, 1, 2],
  });
});

test('a child made in a commit renders once with its resources placeholders before asking', async () => {
  const result = await inChrome(async () => {
    const rt = await import('/host/web-js/rt.js');
    const seen = [];
    let asks = 0;
    rt.data.answer = (_source, [id]) => {
      asks++;
      return { v: `loaded:${id}` };
    };
    const show = rt.sig(false, 'b');
    const row = rt.owned('detail');
    rt.mount(root => {
      rt.when(root, show, parent => {
        const res = rt.own(
          row,
          () => rt.res('detail', 'load', () => ['a'], undefined, undefined, 's', 'placeholder', 0, undefined),
          '/0:0',
        );
        const el = rt.h(parent, 'div', 0, 0, 0);
        rt.effect(() => {
          const v = res();
          seen.push({ value: v, pending: res.p(), current: res.c(), asks });
          el.textContent = v;
        });
      });
    });
    rt.commit(() => rt.W(show, true), 'show child');
    return { seen, asks, text: document.getElementById('exact-root').textContent };
  });
  expect(result.asks).toBe(1);
  expect(result.text).toBe('loaded:a');
  // First render observed the placeholder before `load` was asked; second render observed the answer.
  expect(result.seen).toEqual([
    { value: 'placeholder', pending: false, current: false, asks: 0 },
    { value: 'loaded:a', pending: false, current: true, asks: 1 },
  ]);
});

test('a child made in a commit whose placeholder poisons never asks its owned resource', async () => {
  const result = await inChrome(async () => {
    const rt = await import('/host/web-js/rt.js');
    let asks = 0;
    rt.data.answer = () => {
      asks++;
      return { v: 44 };
    };
    const show = rt.sig(false, 'b');
    const row = rt.owned('est');
    rt.mount(root => {
      rt.when(root, show, parent => {
        const res = rt.own(
          row,
          () => rt.res('est', 'height', () => [], undefined, undefined, 'n', 0, 0, undefined),
          '/0:0',
        );
        const el = rt.h(parent, 'div', 0, 0, 0);
        rt.effect(() => {
          const h = res();
          if (h <= 0) throw new rt.Refusal('estimated item height must be positive and finite');
          el.textContent = String(h);
        });
      });
    });
    const ok = rt.commit(() => rt.W(show, true), 'show bad child');
    return { ok, asks, poisoned: rt.Poisoned };
  });
  expect(result.ok).toBe(false);
  expect(result.poisoned).toBe(true);
  expect(result.asks).toBe(0);
});

test('a commit that poisons dispatches none of its commands including preventDefault and focus', async () => {
  const result = await inChrome(async () => {
    const rt = await import('/host/web-js/rt.js');
    const cmds = await import('/host/web-js/commands.js');
    const dispatched = [];
    rt.useCommands({
      preventDefault: cmds.preventDefault,
      stopPropagation: cmds.stopPropagation,
      focus: () => id => dispatched.push(`focus:${id}`),
    });
    const boom = rt.sig(false, 'b');
    let btn;
    rt.mount(root => {
      btn = rt.h(root, 'button', 0, { id: 'btn' }, 0);
      rt.on(
        btn,
        'key',
        rt.act(() => {
          rt.C('preventDefault', []);
          rt.C('stopPropagation', []);
          rt.C('focus', ['btn']);
          rt.W(boom, true);
        }),
        rt.onKey,
      );
      const label = rt.h(root, 'div', 0, 0, 0);
      rt.effect(() => {
        if (boom()) throw new rt.Refusal('render boom');
        label.textContent = 'ok';
      });
    });
    let parentHeard = false;
    document.getElementById('exact-root').addEventListener('keydown', () => { parentHeard = true; });
    const ev = new KeyboardEvent('keydown', { key: 'Enter', bubbles: true, cancelable: true });
    const notCancelled = btn.dispatchEvent(ev);
    return {
      poisoned: rt.Poisoned,
      defaultPrevented: ev.defaultPrevented,
      notCancelled,
      parentHeard,
      dispatched,
      commandLines: rt.journal.filter(l => l.startsWith('command ')),
    };
  });
  expect(result.poisoned).toBe(true);
  expect(result.defaultPrevented).toBe(false);
  expect(result.notCancelled).toBe(true);
  expect(result.parentHeard).toBe(true);
  expect(result.dispatched).toEqual([]);
  expect(result.commandLines).toEqual([]);
});

test('web-js permission grant settles held calls before held stops effects, matching runner', async () => {
  const result = await inChrome(async () => {
    const rt = await import('/host/web-js/rt.js');
    const { modules } = await import('/host/web-js/modules.js');
    rt.clock.agent = true;
    const arrival = {
      field: 'tag',
      from: 'tags',
      scan: 'scan',
      write: 'write',
      lock: 'lock',
      reading: 'reading',
      readingerror: 'readingerror',
    };
    const perm = { name: 'nfc', denied: 'NotAllowedError', asks: true };
    modules({
      'nfc.write': [
        'nfc.write',
        true,
        { permission: perm, arrival, stopped: { error: 'AbortError' } },
        { error: '?s' },
        'always',
        { message: 'o' },
      ],
      'nfc.abortWrite': [
        'nfc.abortWrite',
        true,
        { effect: true, permission: perm, stops: ['write'] },
        's',
        'always',
        {},
      ],
    });
    const person = rt.Origin.person();
    const writePromise = rt.Origin.as(person, () =>
      rt.Origin.callData(
        { extension: 'nfc', send: 'write', args: { message: { records: [{ recordType: 'text', data: 'hi' }] } } },
        () => true,
        true,
      ),
    );
    const abortPromise = rt.Origin.as(person, () =>
      rt.Origin.callData({ extension: 'nfc', send: 'abortWrite', args: {} }, () => true, true),
    );
    globalThis.exact.extensions.prefer({ permission: { nfc: 'granted' } });
    const [written, aborted] = await Promise.all([writePromise, abortPromise]);
    return {
      written,
      aborted,
      held: globalThis.exact.extensions.state().nfc.held,
      log: rt.journal.filter(l => l.includes('stopped by abortWrite')),
    };
  });
  expect(result.written).toEqual({ error: 'AbortError' });
  expect(result.aborted).toBeNull();
  expect(result.held).toEqual([]);
  expect(result.log.length).toBeGreaterThan(0);
});
