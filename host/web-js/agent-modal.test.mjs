import { hostFixtureFile } from '../web/tests/glue-fixture.mjs';
import { afterAll, test, expect } from 'bun:test';
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { open } from '../../scripts/agent.mjs';
import { webCompiler } from './module.mjs';
import { chromium, suiteBrowser } from '../../scripts/agent-launch.mjs';
import { engineTests, need } from '../../scripts/coverage.mjs';

const exitSheet = `keyframes fade
  from opacity=1
  to opacity=0
component Sheet
  state calls = 0
  action present
    showModal("sheet")
  action dismiss
    close("sheet")
  action closed
    calls = calls + 1
  view
    column
      button "Open" id="launch" press=present
      text \`Closed \${calls}\` id="status"
      dialog id="sheet" closedby="any" close=closed animation="fade 100ms reverse both" -exact-exit-animation="fade 10s linear both"
        button "Close" id="dismiss" press=dismiss
        button "Close by command" id="command" command="close" commandfor="sheet"
        button "Stay open" id="stay" press=present
      dialog id="positioned" position="absolute"
`;

const fixtures = new Map();
const chromeTest = need('chrome', chromium().unavailable);
afterAll(async () => {
  for (const pending of fixtures.values()) {
    const fixture = await pending.catch(() => null);
    if (!fixture) continue;
    const { server, dir } = fixture;
    server.stop(true);
    rmSync(dir, { recursive: true, force: true });
  }
});

// Each test opens a fresh browser session on its fixture.
function fixture(kind) {
  if (!fixtures.has(kind)) fixtures.set(kind, buildFixture(kind));
  return fixtures.get(kind);
}

async function buildFixture(kind) {
  if (webCompiler().cmd === 'cargo') throw new Error('build the compiler first: cargo build -p exact-web-js');
  const root = resolve(import.meta.dir, '../..');
  mkdirSync(resolve(root, 'target'), { recursive: true });
  const dir = mkdtempSync(resolve(root, 'target/modal-agent-test-'));
  try {
    writeFileSync(resolve(dir, 'app.json'), JSON.stringify({ name: 'Modal Agent Test', app: { id: 'test.modal-agent', name: 'Modal Agent Test' }, host: { web: {} }, file_handlers: [{ action: '/', accept: { 'text/plain': ['.txt'] } }] }));
    writeFileSync(resolve(dir, 'app.contract'), kind === 'exit' ? exitSheet : kind === 'busy' ? `component BusyModal
  state spinning = true
  action stop
    spinning = false
  view
    column
      button "Stop" press=stop testId="stop"
      if spinning
        progress aria-label="Loading page" testId="spin"
      dialog id="modal"
        progress aria-label="Loading dialog"
` : `component ModalAgent
  state blocked = false
  state presses = 0
  state panned = 0
  state drops = 0
  state downs = 0
  state ups = 0
  state moves = 0
  state wheels = 0
  state editing = false
  action drop
    drops = drops + 1
  action down
    downs = downs + 1
  action up
    ups = ups + 1
  action move
    moves = moves + 1
  action wheel
    wheels = wheels + 1
  action edit
    editing = true
  action block
    blocked = true
  action pick
    presses = presses + 1
  action pan(dx: number, dy: number)
    panned = panned + dx
  view
    column inert=blocked testId="ancestor"
      button "Open modal" commandfor="modal" command="show-modal" testId="open-modal"
      button "Outside" press=pick testId="outside"
      dialog id="modal" testId="modal"
        button "Block ancestor" press=block testId="block"
        button "Pick" press=pick pointerdown=down pointerup=up wheel=wheel contextPopover="menu" testId="inside"
        box drop=drop width=240 height=40 testId="drop"
        box pointermove=move width=240 height=40 testId="hover"
        button "Edit" press=edit testId="edit"
        if editing
          input autofocus=true testId="editor"
        box pan=pan touch-action="none" width=240 height=60 testId="panner"
        column inert=true
          button "Inert child" press=pick testId="inert-child"
        button "Open menu" popovertarget="menu" testId="open-menu"
${kind === 'reveal' ? `        box height=1200
        column inert=true
          button "Inert below" press=pick testId="inert-below"
        button "Below scrollport" press=pick testId="below"
` : ''}        column id="menu" popover="manual" testId="menu"
          button "Read menu" press=pick testId="read-menu"
`);
    const dist = resolve(dir, 'dist');
    const build = Bun.spawn([process.execPath, 'host/web-js/build.mjs', 'modal-agent-test', '--out', dist, '--render', 'none'], {
      cwd: root, env: { ...process.env, EXACT_APP_DIR: dir }, stdout: 'pipe', stderr: 'pipe',
    });
    const [status, stdout, stderr] = await Promise.all([build.exited, new Response(build.stdout).text(), new Response(build.stderr).text()]);
    expect({ status, error: status ? stdout + stderr : '' }).toEqual({ status: 0, error: '' });
    const server = Bun.serve({ hostname: '127.0.0.1', port: 0, fetch(req) {
      const path = new URL(req.url).pathname;
      if (path.startsWith('/shared/')) return new Response(Bun.file(resolve(root, 'host/web', path.slice('/shared/'.length))));
      const file = resolve(dist, path === '/' ? 'index.html' : path.slice(1));
      return existsSync(file) ? new Response(Bun.file(file)) : new Response('Not found', { status: 404 });
    } });
    return { dir, server };
  } catch (error) {
    rmSync(dir, { recursive: true, force: true });
    throw error;
  }
}

chromeTest('clock settle names busy elements including a spinner in a closed dialog', async () => {
  const { server } = await fixture('busy');
  const browser = await open({ host: 'web', url: server.url.href });
  try {
    const busy = await browser.clock('settle');
    const { nodes } = await browser.tree();
    const spinner = nodes.find(node => node.props.accessibilityLabel === 'Loading dialog');
    expect(spinner.props.accessibilityBusy).toBe(true);
    const id = String(spinner.id);
    expect(busy).toMatchObject({ settled: false, reason: 'busy', busy: ['spin', id] });
    expect(busy.diagnostic).toContain(`aria-busy elements (spin, ${id})`);
    expect(busy.diagnostic).toContain('`aria-busy` marks an element as still loading');
    expect(busy.diagnostic).toContain('An indeterminate `progress` (no `value`) implies `aria-busy`');
    expect(busy.diagnostic).toContain('closed `dialog` keeps its content mounted');
    expect(busy.diagnostic).toContain('`layout <id>`');
    const { node } = await browser.layout(id);
    expect(node.props.accessibilityLabel).toBe('Loading dialog');
    expect(node.visible.hidden).toBe(true);

    await browser.tap('stop');
    expect(await browser.clock('settle')).toMatchObject({
      settled: false, reason: 'busy', busy: [id],
    });
  } finally {
    await browser.close();
  }
}, 30_000);

test.each(['tap', 'pan', 'reveal', 'pointer', 'hover', 'wheel', 'check', 'contextpopover', 'autofocus', 'drop'])('a modal escapes an inert ancestor for agent %s input', async input => {
  const { server } = await fixture(input === 'reveal' ? 'reveal' : 'modal');
  let browser;
  try {
    browser = await open({ host: 'web', url: server.url.href, size: [800, 800] });
    await browser.tap('open-modal');
    if (input === 'tap') await browser.tap('open-menu');
    await browser.tap('block');
    expect((await browser.state()).slots.blocked).toBe(true);
    if (input === 'reveal') {
      const scroll = () => browser.carrier.evaluate('document.querySelector("dialog").scrollTop');
      const before = await browser.layout('below');
      expect(before.node.space.viewport.y).toBeGreaterThan(800);
      expect(await scroll()).toBe(0);
      // The standalone default keeps its DOM-ancestry refusal; both agents supply inertAncestor.
      expect(await browser.carrier.evaluate(`(async () => {
        const { reveal } = await import('/shared/agent-input.js');
        return reveal(document.querySelector('[data-testid="below"]'), 0).scrolled;
      })()`)).toBe(false);
      expect(await scroll()).toBe(0);
      await expect(browser.tap('inert-below')).rejects.toThrow('hidden or inert');
      expect(await scroll()).toBe(0);
      const tapped = await browser.tap('below');
      expect(tapped.scrolled).toBeTruthy();
      expect(await scroll()).toBeGreaterThan(0);
      expect((await browser.state()).slots.presses).toBe(1);
    } else if (input === 'pointer') {
      await browser.tap('inside');
      expect((await browser.state()).slots).toMatchObject({ downs: 1, ups: 1, presses: 1 });
      await browser.carrier.evaluate(`(() => {
        const target = document.querySelector('[data-testid="inside"]'); target.inert = true;
        for (const type of ['pointerdown', 'pointerup']) target.dispatchEvent(new PointerEvent(type, { bubbles: true, isPrimary: true, pointerId: 1 }));
      })()`);
      expect((await browser.state()).slots).toMatchObject({ downs: 1, ups: 1 });
    } else if (input === 'hover') {
      await browser.tap('hover', { hover: true });
      expect((await browser.state()).slots.moves).toBeGreaterThan(0);
    } else if (input === 'wheel') {
      await browser.tap('inside', { wheel: [0, 40] });
      expect((await browser.state()).slots.wheels).toBe(1);
      await browser.carrier.evaluate(`(() => {
        const target = document.querySelector('[data-testid="inside"]'); target.inert = true;
        target.dispatchEvent(new WheelEvent('wheel', { bubbles: true, deltaY: 40 }));
      })()`);
      expect((await browser.state()).slots.wheels).toBe(1);
    } else if (input === 'check') {
      const tree = (await browser.tree()).nodes;
      const checked = (await browser.op({ op: 'check' })).items.map(item => item.id);
      expect(checked).toContain(tree.find(n => n.props.testId === 'inside').id);
      for (const id of ['outside', 'inert-child']) expect(checked).not.toContain(tree.find(n => n.props.testId === id).id);
      await browser.carrier.evaluate('document.querySelector("dialog").inert = true');
      expect((await browser.op({ op: 'check' })).items).toHaveLength(0);
    } else if (input === 'contextpopover') {
      await browser.tap('inside', { contextmenu: true });
      expect(await browser.carrier.evaluate('document.querySelector("[popover]").matches(":popover-open")')).toBe(true);
    } else if (input === 'autofocus') {
      await browser.tap('edit');
      expect(await browser.carrier.evaluate('document.activeElement.dataset.testid')).toBe('editor');
    } else if (input === 'drop') {
      expect(await browser.carrier.evaluate(`(() => {
        const target = document.querySelector('[data-testid="drop"]'), dataTransfer = new DataTransfer();
        dataTransfer.items.add(new File(['hello'], 'note.txt', { type: 'text/plain' }));
        return ['dragover', 'drop'].map(type => {
          const event = new DragEvent(type, { bubbles: true, cancelable: true, dataTransfer });
          target.dispatchEvent(event); return event.defaultPrevented;
        });
      })()`)).toEqual([true, true]);
      await browser.clock('settle');
      expect((await browser.state()).slots.drops).toBe(1);
      // The inert drop zone declines (no copy effect, non-file drags uncancelled, drops stays 1) while the page drop guard cancels file navigation.
      expect(await browser.carrier.evaluate(`(() => {
        const target = document.querySelector('[data-testid="drop"]'), files = new DataTransfer(), text = new DataTransfer();
        target.inert = true; files.items.add(new File(['hello'], 'note.txt', { type: 'text/plain' }));
        text.setData('text/plain', 'hello');
        Object.defineProperty(files, 'dropEffect', { writable: true, value: 'move' });
        const run = dataTransfer => ['dragover', 'drop'].map(type => {
          const event = new DragEvent(type, { bubbles: true, cancelable: true, dataTransfer });
          target.dispatchEvent(event); return [event.defaultPrevented, dataTransfer.dropEffect];
        });
        return { files: run(files), text: run(text).map(([prevented]) => prevented) };
      })()`)).toEqual({ files: [[true, 'none'], [true, 'none']], text: [false, false] });
      await browser.clock('settle');
      expect((await browser.state()).slots.drops).toBe(1);
    } else if (input === 'pan') {
      await browser.tap('panner', { drag: { dx: 40, dy: 0, over: 300 } });
      expect((await browser.state()).slots.panned).toBeGreaterThan(0);
    } else {
      await browser.tap('inside');
      await browser.tap('read-menu');
      expect((await browser.state()).slots.presses).toBe(2);
      for (const target of ['inside', 'read-menu']) expect((await browser.layout(target)).node.visible.inert).toBe(false);
      expect(await browser.carrier.evaluate('document.querySelector("dialog").matches(":modal") && document.querySelector("[popover]").matches(":popover-open")')).toBe(true);
      for (const target of ['outside', 'inert-child']) {
        expect((await browser.layout(target)).node.visible.inert).toBe(true);
        await expect(browser.tap(target)).rejects.toThrow('hidden or inert');
      }
      await browser.carrier.evaluate('document.querySelector("dialog").inert = true');
      expect((await browser.layout('inside')).node.visible.inert).toBe(true);
      await expect(browser.tap('inside')).rejects.toThrow('hidden or inert');
      expect((await browser.state()).slots.presses).toBe(2);
    }
  } finally {
    await browser?.close();
  }
}, 30000);


test('a dev checkpoint restores modal focus past inert ancestors, but not within inert content', async () => {
  const client = readFileSync(new URL('./dev.mjs', import.meta.url), 'utf8');
  const capture = ['capture'].map(name => client.match(new RegExp(`^const ${name}=.*;$`, 'm'))?.[0]);
  expect(capture.every(Boolean)).toBe(true);
  const server = Bun.serve({ hostname: '127.0.0.1', port: 0, fetch(request) {
    const path = new URL(request.url).pathname;
    if (path === '/rt.js') return new Response('export const After = [], PropHooks = {}, Resources = [], inflight = { n: 0 }, clock = {}, data = {}, journal = []; export const carryRouter = null, late = null, launchLocation = null, res = null, settled = null, sig = null;', { headers: { 'content-type': 'text/javascript' } });
    if (path === '/navigation.js') return new Response(hostFixtureFile(new URL('../web/navigation.js', import.meta.url)), { headers: { 'content-type': 'text/javascript' } });
    if (['/checkpoint.js', '/focus.js'].includes(path)) return new Response(Bun.file(new URL('.' + path, import.meta.url)));
    return new Response(`<main id="exact-root" inert><dialog data-carry-type="dialog"><div role="listitem" data-exact-list-item style="display:contents"><input data-carry-type="input"></div></dialog></main>
      <script type="application/vnd.exact.dev-checkpoint">{"focus":{"path":[0,0],"type":"input"}}</script>
      <script type="module">
        import { prepareDev } from '/checkpoint.js';
        const ch = {}, encode = value => value;
        ${capture.join('\n')}
        globalThis.exact = { clock: { now: 0 }, state: [[]], resources: [] };
        window.readFocus = () => capture(false).focus;
        document.querySelector('dialog').showModal();
        window.restore = prepareDev();
      </script>`, { headers: { 'content-type': 'text/html' } });
  } });
  let browser;
  try {
    browser = await suiteBrowser();
    const page = await browser.newPage();
    await page.goto(server.url.href);
    await page.waitForFunction(() => typeof window.restore === 'function');
    expect(await page.evaluate(() => { document.activeElement.blur(); restore(); return document.activeElement.localName; })).toBe('input');
    expect(await page.evaluate(() => readFocus())).toMatchObject({ path: [0, 0], type: 'input' });
    expect(await page.evaluate(() => { document.activeElement.blur(); document.querySelector('input').inert = true; restore(); return document.activeElement.localName; })).toBe('body');
    expect(await page.evaluate(() => { document.querySelector('input').inert = false; document.querySelector('dialog').inert = true; restore(); return document.activeElement.localName; })).toBe('body');
  } finally { await browser?.close(); server.stop(true); }
}, 30000);

const engines = await engineTests();
for (const engine of ['chromium', 'firefox', 'webkit']) engines[engine](`${engine}: a dialog closes and returns focus after its authored exit`, async () => {
  const { server } = await fixture('exit');
  const browser = await suiteBrowser(engine);
  try {
    const page = await browser.newPage({ viewport: { width: 390, height: 844 } });
    await page.goto(server.url.href);
    const launch = page.locator('#launch'), sheet = page.locator('#sheet');
    const open = async () => {
      await launch.focus();
      await launch.press('Enter');
      await sheet.evaluate(el => el.getAnimations().forEach(a => a.finish()));
    };
    let calls = 0;
    for (const how of ['action', 'command', 'Escape', 'outside']) {
      await open();
      expect(await sheet.evaluate(el => getComputedStyle(el).position)).toBe('fixed');
      if (how === 'Escape') await page.keyboard.press('Escape');
      else if (how === 'outside') await page.mouse.click(2, 2);
      else await page.locator(how === 'command' ? '#command' : '#dismiss').click();
      const sample = await sheet.evaluate(el => {
        const animation = el.getAnimations().find(a => a.animationName === 'fade');
        if (!animation) return { modal: el.matches(':modal') };
        animation.pause();
        animation.currentTime = 5000;
        const sample = { modal: el.matches(':modal'), opacity: Number(getComputedStyle(el).opacity) };
        animation.finish();
        return sample;
      });
      expect(sample.modal).toBe(true);
      expect(sample.opacity).toBeCloseTo(0.5, 2);
      await page.waitForFunction(count => document.querySelector('#status').textContent === 'Closed ' + count, ++calls);
      expect(await launch.evaluate(el => el === document.activeElement)).toBe(true);
    }
    await open();
    await page.locator('#dismiss').click();
    await page.locator('#stay').evaluate(el => el.click());
    expect(await sheet.evaluate(async el => {
      await Promise.resolve();
      return el.matches(':modal') && !el.hasAttribute('data-exact-dismissing');
    })).toBe(true);
    await page.emulateMedia({ reducedMotion: 'reduce' });
    expect(await sheet.evaluate(el => { document.querySelector('#dismiss').click(); return el.open; })).toBe(false);
    await page.waitForFunction(count => document.querySelector('#status').textContent === 'Closed ' + count, ++calls);
    expect(await page.locator('#positioned').evaluate(el => {
      el.showModal();
      return getComputedStyle(el).position;
    })).toBe('absolute');
  } finally { await browser.close(); }
}, 60_000);
