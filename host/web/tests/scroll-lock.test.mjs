import { hostFixtureFile as readFileSync } from './glue-fixture.mjs';
// navigation/scroll.js `syncDocumentScrollLock` in Chromium (#3718): a commit's lock asks each of the document's dialogs
// and alertdialogs whether it is open now, so it finds an open modal as a query over the document does, including one
// that opens or arrives with no attribute written or that another window made, without that query.
import { test, expect } from 'bun:test';
import { suiteBrowser, chromium } from '../../../scripts/agent-launch.mjs';
import { need } from '../../../scripts/coverage.mjs';

const check = need('chrome', chromium().unavailable);
const source = readFileSync(new URL('../navigation.js', import.meta.url), 'utf8');

/** A page the document scrolls, with the navigation module's lock on `window` as `commit()`, which locks as a commit
 * does and answers whether the page is locked, and `queries`, the document-wide queries for open modals. */
async function lockPage(browser) {
  const page = await browser.newPage();
  await page.setContent(`<!doctype html><html data-scrolldocument><body><div id="exact-root">
    <div id="page" data-scrolldocument="true" style="height: 3000px"></div></div><script type="module">${source}
    const page = document.getElementById('page');
    window.commit = () => (syncDocumentScrollLock([page]), isDocumentScrollLocked());
    window.queries = 0;
    const all = Document.prototype.querySelectorAll;
    Document.prototype.querySelectorAll = function (selector) { if (/:modal/.test(selector)) window.queries++; return all.call(this, selector); };
    window.ready = true;</script></body></html>`);
  await page.waitForFunction('window.ready === true');
  return page;
}

check('an open dialog moved into the document locks the next commit', async () => {
  const browser = await suiteBrowser('chromium');
  try {
    const page = await lockPage(browser);
    const got = await page.evaluate(() => {
      const before = commit();
      const host = document.body.appendChild(document.createElement('div')), shadow = host.attachShadow({ mode: 'open' });
      const dialog = shadow.appendChild(document.createElement('dialog'));
      dialog.showModal();
      // A query over the document does not see into a shadow root.
      const shadowed = commit();
      document.body.moveBefore(dialog, null);
      const moved = [dialog.matches(':modal'), commit()];
      dialog.close();
      return { before, shadowed, moved, closed: commit(), queries };
    });
    expect(got).toEqual({ before: false, shadowed: false, moved: [true, true], closed: false, queries: 0 });
    await page.close();
  } finally { await browser.close(); }
}, 60000);

check('an alertdialog popover shown after a commit in its beforetoggle locks the next commit, before its toggle', async () => {
  const browser = await suiteBrowser('chromium');
  try {
    const page = await lockPage(browser);
    const got = await page.evaluate(() => {
      commit();
      const pop = document.body.appendChild(Object.assign(document.createElement('div'), { popover: 'manual' }));
      pop.setAttribute('role', 'alertdialog');
      const during = [];
      pop.addEventListener('beforetoggle', () => during.push(commit()));
      pop.showPopover();
      // `toggle` is queued: this commit runs before it.
      const shown = commit();
      pop.hidePopover();
      return { during, shown, hidden: commit(), queries };
    });
    expect(got).toEqual({ during: [false, true], shown: true, hidden: false, queries: 0 });
    await page.close();
  } finally { await browser.close(); }
}, 60000);

check('a modal dialog another window made, adopted into the document, locks the next commit', async () => {
  const browser = await suiteBrowser('chromium');
  try {
    const page = await lockPage(browser);
    const got = await page.evaluate(() => {
      const before = commit();
      const frame = document.body.appendChild(document.createElement('iframe'));
      const dialog = frame.contentDocument.createElement('dialog');
      document.body.append(dialog);
      dialog.showModal();
      const shown = [dialog instanceof Element, dialog.matches(':modal'), commit()];
      dialog.close();
      return { before, shown, closed: commit(), queries };
    });
    expect(got).toEqual({ before: false, shown: [false, true, true], closed: false, queries: 0 });
    await page.close();
  } finally { await browser.close(); }
}, 60000);
