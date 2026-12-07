import { test, expect } from 'bun:test';
import { EXE } from '../../scripts/paths.mjs';
import { spawnSync } from 'node:child_process';
import { existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { createServer } from 'node:http';
import { resolve } from 'node:path';
import { suiteBrowser } from '../../scripts/agent-launch.mjs';
import { withLook } from '../web/look.mjs';
import { serveBuildTree } from '../web/serve.mjs';
import { createDocument } from './dom.js';
import { listItem, unwrapListItem } from '../web/navigation/lists.js';
import { renderedPages } from './rendered-pages.mjs';
import { engineTests } from '../../scripts/coverage.mjs';

const engineTest = await engineTests(['chromium', 'webkit']);

test('the render DOM writes list items and unwraps their rows', () => {
  const previous = globalThis.document, doc = createDocument();
  globalThis.document = doc;
  try {
    const link = doc.createElement('a'); link.setAttribute('href', '#item'); link.textContent = 'Item';
    const wrapper = listItem(link); doc.root.append(wrapper);
    expect(wrapper.getAttribute('role')).toBe('listitem');
    expect(doc.rootHTML()).toContain('style="display:contents;"');
    expect(unwrapListItem(wrapper)).toBe(link);
    expect(doc.rootHTML()).toBe('<a href="#item">Item</a>');
  } finally { if (previous === undefined) delete globalThis.document; else globalThis.document = previous; }
});

engineTest.chromium('list role fallbacks agree with Chrome’s native accessibility tree', async () => {
  const previous = globalThis.document, doc = createDocument();
  globalThis.document = doc;
  const cases = [['future LIST group', 'widget LISTITEM note', 'listitem'], ['group list', 'note', 'note'], ['list', 'note listitem', 'listitem'], ['directory list', 'note', 'listitem'], ['doc-chapter list', 'note', 'note'], ['list', 'doc-tip listitem', 'listitem'], ['graphics-document list', 'note', 'note'], ['list', 'graphics-object listitem', 'listitem'], ['comment list', 'note', 'note'], ['list', 'mark listitem', 'listitem'], ['doc-invalid list', 'note', 'listitem']];
  try {
    for (const [i, [ownerRole, rowRole]] of cases.entries()) {
      const owner = doc.createElement('div'), row = doc.createElement('span');
      owner.setAttribute('id', `role-case-${i}`); owner.setAttribute('role', ownerRole); row.setAttribute('role', rowRole); row.textContent = 'Row';
      owner.append(listItem(row, owner)); doc.root.append(owner);
    }
  } finally { if (previous === undefined) delete globalThis.document; else globalThis.document = previous; }
  const browser = await suiteBrowser('chromium');
  try {
    const page = await browser.newPage();
    await page.setContent(doc.rootHTML());
    const session = await page.context().newCDPSession(page);
    // ariaSnapshot parses DOM roles itself and treats uppercase tokens differently from Chrome.
    const { nodes } = await session.send('Accessibility.getFullAXTree');
    const byId = new Map(nodes.map(n => [n.nodeId, n]));
    const exposed = ids => (ids ?? []).flatMap(id => { const n = byId.get(id); return n.ignored ? exposed(n.childIds) : [n.role.value]; });
    const { root } = await session.send('DOM.getDocument');
    for (const [i, [, , expected]] of cases.entries()) {
      const { nodeId } = await session.send('DOM.querySelector', { nodeId: root.nodeId, selector: `#role-case-${i}` });
      const { node } = await session.send('DOM.describeNode', { nodeId });
      const owner = nodes.find(n => n.backendDOMNodeId === node.backendNodeId);
      expect(exposed(owner.childIds), `case ${i}`).toEqual([expected]);
    }
  } finally { await browser.close(); }
}, 60000);

for (const engine of ['chromium', 'webkit']) engineTest[engine](`list items keep links, layout and identity on ${engine}`, async () => {
  const root = resolve(import.meta.dir, '../..');
  const dir = mkdtempSync(resolve(root, 'target/list-items-'));
  const style = withLook(readFileSync(resolve(root, 'host/web/index.html'), 'utf8')).match(/<style>([\s\S]*?)<\/style>/)[1];
  let server, browser;
  try {
    const compiled = spawnSync(resolve(root, `target/debug/exact-web-js${EXE}`), ['js', resolve(import.meta.dir, 'conformance/list-items.contract'), '-o', dir], { encoding: 'utf8' });
    expect(compiled.status, compiled.stderr).toBe(0);
    server = Bun.serve({ hostname: '127.0.0.1', port: 0, fetch(request) {
      const path = new URL(request.url).pathname.slice(1);
      if (!path) return new Response(`<style>${style}</style><link rel="stylesheet" href="/app.css"><div id="exact-root"></div><script type="module">import app from '/app.js';app();</script>`, { headers: { 'content-type': 'text/html' } });
      const bases = path.startsWith('web/') ? [resolve(root, 'host')] : [dir, import.meta.dir, resolve(root, 'host/web')];
      const file = bases.map(base => resolve(base, path)).find(existsSync);
      return file ? new Response(Bun.file(file)) : new Response(null, { status: 404 });
    } });
    browser = await suiteBrowser(engine);
    const page = await browser.newPage();
    await page.goto(server.url.href);
    await page.waitForFunction(() => document.querySelector('[data-testid="row-Orchard"]'));
    await page.evaluate(async () => { await (await import('/rt.js')).pieces(); });
    const items = id => page.locator(`[data-testid="${id}"]`).ariaSnapshot();
    expect(await items('rows')).toMatch(/listitem:[\s\S]*link "Orchard:0"[\s\S]*listitem:[\s\S]*link "Harbor:0"[\s\S]*listitem:[\s\S]*link "Meadow:0"/);
    expect((await items('rows')).match(/listitem/g)).toHaveLength(3);
    expect((await items('virtual')).match(/listitem/g)).toHaveLength(3);
    expect((await items('conditional')).match(/listitem/g)).toHaveLength(3);
    expect((await items('role-list')).match(/listitem/g)).toHaveLength(1);
    expect(await items('role-fallbacks')).not.toContain('listitem');
    expect((await items('earlier-role')).match(/listitem/g)).toHaveLength(1);
    expect((await items('directory-role')).match(/listitem/g)).toHaveLength(1);
    for (const id of ['dpub-owner', 'graphics-owner', 'comment-owner']) expect(await page.locator(`[data-testid="${id}"] > [data-exact-list-item][role="listitem"]`).count()).toBe(0);
    for (const id of ['dpub-row', 'graphics-row', 'mark-row', 'unknown-owner']) expect(await page.locator(`[data-testid="${id}"] > [data-exact-list-item][role="listitem"]`).count()).toBe(1);
    const initial = await page.evaluate(() => {
      const node = id => document.querySelector(`[data-testid="${id}"]`);
      const boxes = id => { const p = node(id).getBoundingClientRect(); return [...node(id).querySelectorAll('a')].map(el => { const b = el.getBoundingClientRect(); return [b.x-p.x,b.y-p.y,b.width,b.height]; }); };
      globalThis.keptListLink = node('row-Orchard');
      return { grid: boxes('grid'), reference: boxes('reference'), inset: getComputedStyle(node('row-Orchard')).paddingLeft, separator: getComputedStyle(node('row-Orchard')).boxShadow, virtualWrapped: !!node('virtual').querySelector('[data-exact-list-item]') };
    });
    expect(initial.grid).toEqual(initial.reference);
    expect(initial.inset).toBe('16px');
    expect(initial.separator).not.toBe('none');
    expect(initial.virtualWrapped).toBe(false);
    expect(await page.evaluate(async () => {
      const { fitText, listItem } = await import('/navigation.js');
      return [false, true].map(wrapped => {
        const host = document.createElement('div'), text = document.createElement('span');
        host.style.width = '320px'; text.textContent = 'Short';
        text.style.cssText = 'display:block;--exact-fit:shrink';
        host.append(wrapped ? listItem(text) : text); document.body.append(host);
        fitText(text); const zoom = text.style.zoom; host.remove(); return zoom;
      });
    })).toEqual(['', '']);
    await page.locator('[data-testid="row-Harbor"]').hover();
    expect(await page.locator('[data-testid="row-Harbor"]').evaluate(el => getComputedStyle(el).backgroundImage)).not.toBe('none');
    await page.mouse.down();
    expect(await page.evaluate(() => ['Orchard', 'Harbor'].map(name => getComputedStyle(document.querySelector(`[data-testid="row-${name}"]`)).boxShadow))).toEqual(['none', 'none']);
    await page.mouse.up();
    await page.locator('[data-testid="row-Orchard"]').click();
    await page.evaluate(() => { keptListLink.focus(); document.querySelector('[data-testid="reverse"]').click(); });
    expect(await page.evaluate(() => ({ same: keptListLink === document.querySelector('[data-testid="row-Orchard"]'), focused: document.activeElement === keptListLink, label: keptListLink.textContent }))).toEqual({ same: true, focused: true, label: 'Orchard:1' });
    const leaving = await page.evaluate(async () => {
      const list = document.querySelector('[data-testid="rows"]');
      document.querySelector('[data-testid="drop"]').click();
      const ghosts = [...list.querySelectorAll('[data-exiting]')];
      const before = { items: list.querySelectorAll('[data-exact-list-item]').length, ghosts: ghosts.length, hidden: ghosts.every(el => el.inert && el.getAttribute('aria-hidden') === 'true') };
      await Promise.all(document.getAnimations().map(a => (a.finish(), a.finished)));
      return { ...before, remaining: list.querySelectorAll('[data-exiting]').length };
    });
    expect(leaving).toEqual({ items: 2, ghosts: 1, hidden: true, remaining: 0 });
    expect((await items('rows')).match(/listitem/g)).toHaveLength(2);
    await page.locator('[data-testid="toggle"]').click();
    expect((await items('conditional')).match(/listitem/g)).toHaveLength(2);
    expect(await items('role-list')).not.toContain('listitem');
    await page.locator('[data-testid="clear"]').click();
    await page.evaluate(async () => { await Promise.all(document.getAnimations().map(a => (a.finish(), a.finished))); });
    expect(await items('rows')).toBe('- list');
    expect(await page.locator('[data-testid="rows"] > [data-exact-list-item]').count()).toBe(0);
  } finally { await browser?.close(); server?.stop(true); rmSync(dir, { recursive: true, force: true }); }
}, 60000);

engineTest.chromium('authored aria-posinset and aria-setsize render and unset out-of-range computed values', async () => {
  const root = resolve(import.meta.dir, '../..');
  const dir = mkdtempSync(resolve(root, 'target/set-position-'));
  const src = resolve(dir, 'app.contract');
  writeFileSync(src, `component Repro
  state place = 5
  state count = 5
  action clearPlace
    place = 0
  action restorePlace
    place = 3
  action setCount(v: number)
    count = v
  view
    column
      column role="listbox" aria-label="Fruits"
        text "Apple" role="option" aria-selected=false aria-posinset=5 aria-setsize=100 testId="apple"
        text "Pear" role="option" aria-setsize=-1 testId="pear"
        text "Plum" role="option" aria-posinset=place aria-setsize=100 testId="plum"
        text "Mango" role="option" aria-posinset=range(count).length aria-setsize=100 testId="mango"
        Child()
      button "Zero" press=clearPlace testId="zero"
      button "Three" press=restorePlace testId="three"
      button "Trap1" press=setCount(65537) testId="trap1"
      button "Trap2" press=setCount(65538) testId="trap2"
      button "ZeroCount" press=setCount(0) testId="zero-count"
      button "ValidCount" press=setCount(4) testId="valid-count"
component Child
  derive place = 0
  view
    text "Fig" role="option" aria-posinset=place aria-setsize=100 testId="fig"
`);
  let server, browser;
  try {
    const compiled = spawnSync(resolve(root, `target/debug/exact-web-js${EXE}`), ['js', src, '-o', dir], { encoding: 'utf8' });
    expect(compiled.status, compiled.stderr).toBe(0);
    server = Bun.serve({ hostname: '127.0.0.1', port: 0, fetch(request) {
      const path = new URL(request.url).pathname.slice(1);
      if (!path) return new Response(`<div id="exact-root"></div><script type="module">import app from '/app.js';import { journal } from '/rt.js';globalThis.__journal = journal;app();</script>`, { headers: { 'content-type': 'text/html' } });
      const bases = path.startsWith('web/') ? [resolve(root, 'host')] : [dir, import.meta.dir, resolve(root, 'host/web')];
      const file = bases.map(base => resolve(base, path)).find(existsSync);
      return file ? new Response(Bun.file(file)) : new Response(null, { status: 404 });
    } });
    browser = await suiteBrowser('chromium');
    const page = await browser.newPage();
    await page.goto(server.url.href);
    await page.waitForSelector('[data-testid="apple"]');
    const read = () => page.evaluate(() => ({
      apple: ['aria-posinset', 'aria-setsize'].map(a => document.querySelector('[data-testid="apple"]').getAttribute(a)),
      pear: ['aria-posinset', 'aria-setsize'].map(a => document.querySelector('[data-testid="pear"]').getAttribute(a)),
      plum: ['aria-posinset', 'aria-setsize'].map(a => document.querySelector('[data-testid="plum"]').getAttribute(a)),
      mango: ['aria-posinset', 'aria-setsize'].map(a => document.querySelector('[data-testid="mango"]').getAttribute(a)),
      fig: ['aria-posinset', 'aria-setsize'].map(a => document.querySelector('[data-testid="fig"]').getAttribute(a)),
      journal: [...globalThis.__journal],
    }));
    const first = await read();
    expect(first.apple).toEqual(['5', '100']);
    expect(first.pear).toEqual([null, '-1']);
    expect(first.plum).toEqual(['5', '100']);
    expect(first.mango).toEqual(['5', '100']);
    expect(first.fig).toEqual([null, '100']);
    expect(first.journal.some(l => l.includes('invalid aria-posinset value 0; unset'))).toBe(true);
    await page.locator('[data-testid="zero"]').click();
    await page.waitForFunction(() => !document.querySelector('[data-testid="plum"]').hasAttribute('aria-posinset'));
    const zeroed = await read();
    expect(zeroed.plum).toEqual([null, '100']);
    expect(zeroed.journal.filter(l => l.includes('invalid aria-posinset value 0; unset')).length).toBeGreaterThanOrEqual(2);
    await page.locator('[data-testid="three"]').click();
    await page.waitForFunction(() => document.querySelector('[data-testid="plum"]').getAttribute('aria-posinset') === '3');
    expect((await read()).plum).toEqual(['3', '100']);
    // A continuous trap in a metered binding logs one trap line and never journals `invalid ... null; unset`.
    await page.locator('[data-testid="trap1"]').click();
    await page.waitForFunction(() => !document.querySelector('[data-testid="mango"]').hasAttribute('aria-posinset'));
    const trapped1 = await read();
    expect(trapped1.mango).toEqual([null, '100']);
    expect(trapped1.journal.filter(l => l.includes('accessibilityPosInSet trapped Trap(IterationLimit')).length).toBe(1);
    expect(trapped1.journal.filter(l => l.includes('invalid aria-posinset value null; unset'))).toEqual([]);
    await page.locator('[data-testid="trap2"]').click();
    await page.locator('[data-testid="zero"]').click();
    await page.waitForFunction(() => !document.querySelector('[data-testid="plum"]').hasAttribute('aria-posinset'));
    const trapped2 = await read();
    expect(trapped2.mango).toEqual([null, '100']);
    expect(trapped2.journal.filter(l => l.includes('accessibilityPosInSet trapped Trap(IterationLimit')).length).toBe(1);
    expect(trapped2.journal.filter(l => l.includes('invalid aria-posinset value null; unset'))).toEqual([]);
    await page.locator('[data-testid="zero-count"]').click();
    await page.waitForFunction(() => globalThis.__journal.filter(l => l.includes('invalid aria-posinset value 0; unset')).length >= 4);
    await page.locator('[data-testid="valid-count"]').click();
    await page.waitForFunction(() => document.querySelector('[data-testid="mango"]').getAttribute('aria-posinset') === '4');
    expect((await read()).mango).toEqual(['4', '100']);
    await page.locator('[data-testid="trap1"]').click();
    await page.waitForFunction(() => !document.querySelector('[data-testid="mango"]').hasAttribute('aria-posinset'));
    const trapped3 = await read();
    expect(trapped3.journal.filter(l => l.includes('accessibilityPosInSet trapped Trap(IterationLimit')).length).toBe(2);
    expect(trapped3.journal.filter(l => l.includes('invalid aria-posinset value null; unset'))).toEqual([]);
  } finally { await browser?.close(); server?.stop(true); rmSync(dir, { recursive: true, force: true }); }
}, 60000);

engineTest.chromium('prerender adoption clears omitted authored set attributes and keeps virtualized positions', async () => {
  const src = `routes nav
  home "/" render=build

component Repro
  state mode = "served" persist
  state dynPlace = 5
  state items = ["Alpha", "Beta"]
  action switchBranch
    mode = "restored"
  view
    column
      column role="listbox" aria-label="Fruits"
        if mode == "served"
          text "Apple" role="option" aria-posinset=5 aria-setsize=100 testId="item"
        else
          text "Apple" role="option" aria-setsize=-1 testId="item"
        if mode == "served"
          text "Orange" role="option" aria-posinset=5 aria-setsize=100 testId="cleared"
        else
          text "Orange" role="option" testId="cleared"
        text "Plum" role="option" aria-posinset=dynPlace aria-setsize=100 testId="dyn"
      list virtualized=true height=120 role="listbox" aria-label="Virtual" testId="vlist"
        for item in items key=item
          text item role="option" testId=\`v-\${item}\`
      button "Switch" press=switchBranch testId="switch"
`;
  await renderedPages(src, async (_, html, dist) => {
    const servedHtml = html('');
    expect(servedHtml).toContain('aria-posinset="5"');
    expect(servedHtml).toContain('data-exact-list-position');
    const server = createServer((req, res) => serveBuildTree(dist, req, res));
    await new Promise(done => server.listen(0, '127.0.0.1', done));
    const url = `http://127.0.0.1:${server.address().port}/`;
    const browser = await suiteBrowser('chromium');
    try {
      const page = await browser.newPage();
      await page.addInitScript(() => {
        globalThis.__setAttrWrites = [];
        const obs = new MutationObserver(records => {
          for (const r of records) {
            const id = r.target.getAttribute?.('data-testid');
            if (id === 'dyn' || id === 'v-Alpha') globalThis.__setAttrWrites.push([id, r.attributeName]);
          }
        });
        document.addEventListener('DOMContentLoaded', () => {
          const root = document.getElementById('exact-root');
          if (root) obs.observe(root, { subtree: true, attributes: true, attributeFilter: ['aria-posinset', 'aria-setsize'] });
        });
      });
      await page.goto(url);
      await page.waitForFunction(() => globalThis.exact?.journal?.some(l => l.endsWith('adopted the document')));
      await page.evaluate(async () => { await exact.lists.pending(); await exact.lists.settle(); });
      const read = () => page.evaluate(() => {
        const pair = id => ['aria-posinset', 'aria-setsize'].map(a => document.querySelector(`[data-testid="${id}"]`)?.getAttribute(a) ?? null);
        return {
          adopted: exact.journal.some(l => l.endsWith('adopted the document')),
          item: pair('item'),
          cleared: pair('cleared'),
          dyn: pair('dyn'),
          vAlpha: pair('v-Alpha'),
          writes: [...globalThis.__setAttrWrites],
        };
      });
      const initial = await read();
      expect(initial.adopted).toBe(true);
      expect(initial.item).toEqual(['5', '100']);
      expect(initial.cleared).toEqual(['5', '100']);
      expect(initial.dyn).toEqual(['5', '100']);
      expect(initial.vAlpha).toEqual(['1', '2']);
      expect(initial.writes).toEqual([]);
      await page.locator('[data-testid="switch"]').click();
      await page.waitForFunction(() => !document.querySelector('[data-testid="item"]').hasAttribute('aria-posinset'));
      const flipped = await read();
      expect(flipped.item).toEqual([null, '-1']);
      expect(flipped.cleared).toEqual([null, null]);
      await page.reload();
      await page.waitForFunction(() => globalThis.exact?.journal?.some(l => l.endsWith('adopted the document')));
      await page.evaluate(async () => { await exact.lists.pending(); await exact.lists.settle(); });
      const reloaded = await read();
      expect(reloaded.adopted).toBe(true);
      expect(reloaded.item).toEqual([null, '-1']);
      expect(reloaded.cleared).toEqual([null, null]);
      expect(reloaded.dyn).toEqual(['5', '100']);
      expect(reloaded.vAlpha).toEqual(['1', '2']);
      expect(reloaded.writes).toEqual([]);
    } finally { await browser.close(); server.close(); }
  }, {}, {}, 'js');
}, 60000);
