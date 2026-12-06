// End-to-end Chromium tests for `popover="hint"` and computed invalid
// `popover` values on both web targets (LLP 1021 D1/D2, #3617):
// 1. A root task opens `view id="tip" popover="hint" role="tooltip"` while a
//    `column popover="auto" role="menu"` is open (the menu stays); a second
//    hint hides the first; opening another `auto` popover hides the hint; a
//    press outside hides both; Escape hides the hint alone (leaving the menu
//    open until a second Escape); the same app with `popover="manual"` on the
//    tip keeps it open through the press outside.
// 2. A computed `popover` holding `"Hint"` matches HTML's keyword ASCII
//    case-insensitively, reflecting `"hint"` and closing on Escape without
//    dismissing an independent `auto` menu.
// 3. A computed `popover` holding `"bogus"` behaves like `"manual"`: outside
//    press and Escape keep it open, and Escape still reaches an
//    `aria-keyshortcuts="Escape"` button.
// 4. A `<form popover="auto|hint|bogus"><input name="popover"></form>` whose
//    named control shadows `form.popover` still resolves its Escape floor
//    through `HTMLElement.prototype`'s `popover` getter.
import { afterAll, beforeAll, expect } from 'bun:test';
import { mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } from 'node:fs';
import { createServer } from 'node:http';
import { join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { suiteBrowser } from '../../../scripts/agent-launch.mjs';
import { engineTests, need } from '../../../scripts/coverage.mjs';
import { webCompiler } from '../../web-js/module.mjs';
import { serveBuildTree, serveStatic } from '../serve.mjs';

const root = realpathSync(fileURLToPath(new URL('../../..', import.meta.url)));
const wasmDist = process.env.EXACT_WEB_DIST;
const engine = await engineTests(['chromium']);

function appSource({ tipPopover, dynKind }) {
  return `component App
  state hovered = ""
  state shown = ""
  state dynKind = ${JSON.stringify(dynKind)}
  state mixedKind = "Hint"
  state escCount = 0
  action noop
    escCount = escCount
  action hoverSave(on: bool)
    hovered = (on ? "save" : "")
    if not on
      shown = ""
  action hoverInfo(on: bool)
    hovered = (on ? "info" : "")
    if not on
      shown = ""
  action reveal
    shown = hovered
    if hovered == "save"
      showPopover("tip", source="save")
    else
      if hovered == "info"
        showPopover("tip2", source="info")
  action openOther
    showPopover("other", source="other-btn")
  action openDyn
    showPopover("dyn", source="open-dyn")
  action openMixed
    showPopover("mixed", source="open-mixed")
  action onEsc
    escCount = escCount + 1
  task tipDelay when hovered != "" and shown != hovered
    after(40, reveal)
  view
    main padding=24
      row gap=20
        button "Menu" id="menu-btn" testId="menu-btn" popovertarget="menu"
        button "Save" id="save" testId="save" hover=hoverSave aria-label="Save"
        button "Info" id="info" testId="info" hover=hoverInfo aria-label="Info"
        button "Other" id="other-btn" testId="other-btn" aria-keyshortcuts="Control+O" press=openOther
        button "Open dyn" id="open-dyn" testId="open-dyn" press=openDyn
        button "Open mixed" id="open-mixed" testId="open-mixed" aria-keyshortcuts="Control+M" press=openMixed
        button "Outside" id="outside" testId="outside" press=noop
        button "Escape" id="esc-btn" testId="esc-btn" aria-keyshortcuts="Escape" press=onEsc
      text \`\${escCount}\` testId="esc-count"
      column id="menu" testId="menu" popover="auto" role="menu" padding=8
        button "Item" testId="menu-item" press=noop
      column id="other" testId="other" popover="auto" padding=8
        text "Other popover"
      view id="tip" testId="tip" popover=${tipPopover} role="tooltip" padding=8
        text "Save the draft"
        button "Tip options" id="tip-menu-btn" testId="tip-menu-btn" popovertarget="tip-menu"
      column id="tip-menu" testId="tip-menu" popover="auto" padding=8
        text "Tip auto popover"
      view id="tip2" testId="tip2" popover="hint" role="tooltip" padding=8
        text "More info"
      view id="dyn" testId="dyn" popover=dynKind padding=8
        text "Dynamic popover"
      view id="mixed" testId="mixed" popover=mixedKind padding=8
        text "Mixed case hint"
`;
}

async function buildVariant(baseDir, name, appId, source) {
  const app = join(baseDir, `${name}-app`);
  const dist = join(baseDir, `${name}-dist`);
  mkdirSync(app, { recursive: true });
  writeFileSync(join(app, 'app.json'), JSON.stringify({
    name: `Popover ${name}`,
    app: { id: appId, name: `Popover ${name}` },
    host: { web: {} },
  }));
  writeFileSync(join(app, 'app.contract'), source);
  const env = { ...process.env, EXACT_APP_DIR: app };
  delete env.EXACT_WEB_DIST;
  const built = Bun.spawn(
    [process.execPath, 'host/web-js/build.mjs', `popover-${name}`, '--out', dist, '--render', 'none'],
    { cwd: root, env, stdout: 'pipe', stderr: 'pipe' },
  );
  const [code, stdout, stderr] = await Promise.all([built.exited, built.stdout.text(), built.stderr.text()]);
  expect(code, `${name}: ${stdout}\n${stderr}`).toBe(0);
  return dist;
}

async function serveTree(tree, serve, plans = {}) {
  const rootDir = realpathSync(tree);
  const server = createServer((req, res) => {
    if (req.url && Object.hasOwn(plans, req.url)) {
      res.writeHead(200, { 'content-type': 'application/octet-stream', 'cache-control': 'no-store' });
      res.end(readFileSync(plans[req.url]));
      return;
    }
    serve(rootDir, req, res);
  });
  await new Promise(ok => server.listen(0, '127.0.0.1', ok));
  return {
    url: `http://127.0.0.1:${server.address().port}/`,
    close: () => {
      server.closeAllConnections?.();
      server.close();
    },
  };
}

const POPOVER_IDS = ['menu', 'other', 'tip', 'tip-menu', 'tip2', 'dyn', 'mixed'];
const openIds = page => page.evaluate(
  ids => ids.filter(id => document.getElementById(id)?.matches(':popover-open')),
  POPOVER_IDS,
);

async function hoverCenter(page, id) {
  const box = await page.locator(`#${id}`).boundingBox();
  expect(box, `#${id} box`).not.toBeNull();
  await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2);
}

async function clickCenter(page, id) {
  const box = await page.locator(`#${id}`).boundingBox();
  expect(box, `#${id} box`).not.toBeNull();
  await page.mouse.click(box.x + box.width / 2, box.y + box.height / 2);
}

async function waitOpen(page, expected) {
  await page.waitForFunction(
    ([ids, want]) => {
      const open = ids.filter(id => document.getElementById(id)?.matches(':popover-open'));
      return JSON.stringify(open) === JSON.stringify(want);
    },
    [POPOVER_IDS, expected],
    { timeout: 5000 },
  );
}

let tmpDir, jsServers, wasmServer;
beforeAll(async () => {
  if (webCompiler().cmd === 'cargo') throw new Error('build the compiler first: cargo build -p exact-web-js');
  const targetDir = join(root, 'target');
  mkdirSync(targetDir, { recursive: true });
  tmpDir = realpathSync(mkdtempSync(join(targetDir, 'exact-popover-hint-')));
  // A wasm session accepts only plans built for its baked app identity.
  const appId = wasmDist
    ? JSON.parse(readFileSync(resolve(wasmDist, 'exact.json'), 'utf8')).app.id
    : 'test.popover';
  const hintDist = await buildVariant(tmpDir, 'hint', appId, appSource({ tipPopover: '"hint"', dynKind: 'bogus' }));
  const manualDist = await buildVariant(tmpDir, 'manual', appId, appSource({ tipPopover: '"manual"', dynKind: 'manual' }));
  jsServers = {
    hint: await serveTree(hintDist, serveBuildTree),
    manual: await serveTree(manualDist, serveBuildTree),
  };
  if (wasmDist) {
    wasmServer = await serveTree(wasmDist, serveStatic, {
      '/hint.plan': resolve(hintDist, 'app.plan'),
      '/manual.plan': resolve(manualDist, 'app.plan'),
    });
  }
}, 120_000);

afterAll(() => {
  jsServers?.hint?.close();
  jsServers?.manual?.close();
  wasmServer?.close();
  if (tmpDir) rmSync(tmpDir, { recursive: true, force: true });
});

async function openVariant(page, target, variant) {
  if (target === 'wasm') {
    await page.goto(wasmServer.url);
    await page.waitForFunction(
      () => globalThis.exact?.reload && document.getElementById('exact-root')?.dataset.bootMs != null,
      null,
      { timeout: 15_000 },
    );
    await page.evaluate(async planPath => {
      await globalThis.exact.ready;
      const bytes = new Uint8Array(await (await fetch(planPath)).arrayBuffer());
      await globalThis.exact.reload(bytes, true);
    }, `/${variant}.plan`);
  } else {
    await page.goto(jsServers[variant].url);
  }
  await page.locator('#menu-btn').waitFor({ state: 'visible' });
}

for (const target of ['js', 'wasm']) {
  const check = target === 'wasm' && !wasmDist
    ? need('fixture', 'build a wasm web dist and name it with EXACT_WEB_DIST')
    : engine.chromium;
  check(`popover="hint" and bogus computed popover follow HTML on the web ${target} target`, async () => {
    const browser = await suiteBrowser('chromium');
    const context = await browser.newContext({ viewport: { width: 900, height: 600 } });
    try {
      // --- Part 1: popover="hint" + bogus computed popover ---
      const page = await context.newPage();
      await openVariant(page, target, 'hint');

      // Both targets write `popover="hint"`, `popover="bogus"`, and `popover="Hint"` through;
      // Chromium matches keywords ASCII case-insensitively (`Hint` -> `hint`) and reflects invalid words as `manual`.
      expect(await page.evaluate(() => ({
        tipAttr: document.getElementById('tip').getAttribute('popover'),
        tipProp: document.getElementById('tip').popover,
        dynAttr: document.getElementById('dyn').getAttribute('popover'),
        dynProp: document.getElementById('dyn').popover,
        mixedAttr: document.getElementById('mixed').getAttribute('popover'),
        mixedProp: document.getElementById('mixed').popover,
      }))).toEqual({
        tipAttr: 'hint',
        tipProp: 'hint',
        dynAttr: 'bogus',
        dynProp: 'manual',
        mixedAttr: 'Hint',
        mixedProp: 'hint',
      });

      // Open menu, hover Save -> root task shows hint while menu stays open.
      await clickCenter(page, 'menu-btn');
      await waitOpen(page, ['menu']);
      await hoverCenter(page, 'save');
      await waitOpen(page, ['menu', 'tip']);

      // Hover Info -> second hint opens, first hint hides, independent menu stays open.
      await hoverCenter(page, 'info');
      await waitOpen(page, ['menu', 'tip2']);

      // Opening another `auto` popover (via shortcut, no outside pointer press) hides the hint and earlier menu.
      await page.keyboard.press('Control+o');
      await waitOpen(page, ['other']);

      // Press outside hides `other`; move pointer away first so hover resets cleanly.
      await clickCenter(page, 'outside');
      await waitOpen(page, []);

      // An `auto` popover opened from inside a hint (`#tip`) stacks with that hint:
      // showing an unrelated hint (`#tip2`) closes both `#tip` and `#tip-menu`.
      await hoverCenter(page, 'save');
      await waitOpen(page, ['tip']);
      await clickCenter(page, 'tip-menu-btn');
      await waitOpen(page, ['tip', 'tip-menu']);
      await hoverCenter(page, 'info');
      await waitOpen(page, ['tip2']);
      await clickCenter(page, 'outside');
      await waitOpen(page, []);

      // Reopen menu + hint, then press outside -> hides both.
      await clickCenter(page, 'menu-btn');
      await waitOpen(page, ['menu']);
      await hoverCenter(page, 'save');
      await waitOpen(page, ['menu', 'tip']);
      await clickCenter(page, 'outside');
      await waitOpen(page, []);

      // Reopen menu (by click) + hint (by 40 ms root task), then press Escape.
      // Clicking `#menu-btn` leaves transient user activation active when the task
      // shows `#tip`, so Chromium puts `#tip` in its own close-watcher group:
      // the first Escape hides `#tip` alone (never firing the page's Escape shortcut),
      // and a second Escape hides `#menu`.
      await clickCenter(page, 'menu-btn');
      await waitOpen(page, ['menu']);
      await hoverCenter(page, 'save');
      await waitOpen(page, ['menu', 'tip']);
      const escBeforeHint = Number(await page.getByTestId('esc-count').textContent());
      await page.keyboard.press('Escape');
      await page.waitForFunction(() => !document.getElementById('tip').matches(':popover-open'));
      expect(await openIds(page)).toEqual(['menu']);
      expect(Number(await page.getByTestId('esc-count').textContent())).toBe(escBeforeHint);
      await page.keyboard.press('Escape');
      await waitOpen(page, []);

      // Computed popover="Hint": Chromium matches HTML's keyword ASCII case-insensitively,
      // reflects `hint`, leaves an independent `auto` menu open, and closes on Escape before the menu.
      await clickCenter(page, 'menu-btn');
      await waitOpen(page, ['menu']);
      await page.keyboard.press('Control+m');
      await waitOpen(page, ['menu', 'mixed']);
      const escBeforeMixed = Number(await page.getByTestId('esc-count').textContent());
      await page.keyboard.press('Escape');
      await page.waitForFunction(() => !document.getElementById('mixed').matches(':popover-open'));
      expect(await openIds(page)).toEqual(['menu']);
      expect(Number(await page.getByTestId('esc-count').textContent())).toBe(escBeforeMixed);
      await page.keyboard.press('Escape');
      await waitOpen(page, []);

      // Computed popover="bogus": press outside and Escape leave it open, and Escape reaches the Escape shortcut button.
      await clickCenter(page, 'open-dyn');
      await waitOpen(page, ['dyn']);
      await clickCenter(page, 'outside');
      expect(await openIds(page)).toEqual(['dyn']);
      const escBeforeBogus = Number(await page.getByTestId('esc-count').textContent());
      await page.keyboard.press('Escape');
      await page.waitForFunction(
        want => Number(document.querySelector('[data-testid="esc-count"]').textContent) === want,
        escBeforeBogus + 1,
        { timeout: 3000 },
      );
      expect(await openIds(page)).toEqual(['dyn']);
      const bogusResult = {
        openAfterOutsideAndEsc: await openIds(page),
        escIncrement: Number(await page.getByTestId('esc-count').textContent()) - escBeforeBogus,
      };
      await page.evaluate(() => document.getElementById('dyn').hidePopover());
      await waitOpen(page, []);

      // A `<form popover="auto|hint|bogus"><input name="popover"></form>` (as a web module may render)
      // shadows `form.popover` with the named control; Escape reads `HTMLElement.prototype`'s getter
      // so `auto` and `hint` forms close instead of firing the page's Escape shortcut, while `bogus`
      // (reflected `manual`) leaves the form open and lets the shortcut fire.
      for (const [mode, closes] of [['auto', true], ['hint', true], ['bogus', false]]) {
        const shadowed = await page.evaluate(kind => {
          const form = document.createElement('form');
          form.id = 'shadowed-form';
          form.setAttribute('popover', kind);
          const input = document.createElement('input');
          input.name = 'popover';
          form.append(input);
          document.getElementById('exact-root').append(form);
          form.showPopover();
          return {
            shadowedByInput: form.popover === input,
            open: form.matches(':popover-open'),
          };
        }, mode);
        expect(shadowed).toEqual({ shadowedByInput: true, open: true });
        const escBeforeForm = Number(await page.getByTestId('esc-count').textContent());
        await page.keyboard.press('Escape');
        if (closes) {
          await page.waitForFunction(
            () => !document.getElementById('shadowed-form')?.matches(':popover-open'),
            null,
            { timeout: 3000 },
          );
          expect(Number(await page.getByTestId('esc-count').textContent())).toBe(escBeforeForm);
        } else {
          await page.waitForFunction(
            want => Number(document.querySelector('[data-testid="esc-count"]').textContent) === want,
            escBeforeForm + 1,
            { timeout: 3000 },
          );
          expect(await page.evaluate(() => document.getElementById('shadowed-form').matches(':popover-open'))).toBe(true);
        }
        await page.evaluate(() => document.getElementById('shadowed-form')?.remove());
      }
      await page.close();

      // --- Part 2: same file with popover="manual" on tip and dyn ---
      const manualPage = await context.newPage();
      await openVariant(manualPage, target, 'manual');

      await clickCenter(manualPage, 'menu-btn');
      await waitOpen(manualPage, ['menu']);
      await hoverCenter(manualPage, 'save');
      await waitOpen(manualPage, ['menu', 'tip']);
      // Press outside hides the auto menu, but leaves the manual tip open.
      await clickCenter(manualPage, 'outside');
      await waitOpen(manualPage, ['tip']);
      await manualPage.evaluate(() => document.getElementById('tip').hidePopover());
      await waitOpen(manualPage, []);

      // Manual dyn matches bogus dyn identically: stays open on outside press and Escape, Escape fires the shortcut.
      await clickCenter(manualPage, 'open-dyn');
      await waitOpen(manualPage, ['dyn']);
      await clickCenter(manualPage, 'outside');
      expect(await openIds(manualPage)).toEqual(['dyn']);
      const escBeforeManual = Number(await manualPage.getByTestId('esc-count').textContent());
      await manualPage.keyboard.press('Escape');
      await manualPage.waitForFunction(
        want => Number(document.querySelector('[data-testid="esc-count"]').textContent) === want,
        escBeforeManual + 1,
        { timeout: 3000 },
      );
      const manualResult = {
        openAfterOutsideAndEsc: await openIds(manualPage),
        escIncrement: Number(await manualPage.getByTestId('esc-count').textContent()) - escBeforeManual,
      };
      expect(bogusResult).toEqual(manualResult);
      await manualPage.close();
    } finally {
      await context.close();
    }
  }, 60_000);
}
