import assert from 'node:assert/strict';
import { suiteBrowser } from './agent-launch.mjs';
import { browserMissing, waitForBoot } from './agent-playwright.mjs';
import { need } from './coverage.mjs';

need('chromium', await browserMissing('chromium'))('a page that does not boot fails with the wait\'s error and the page\'s state', async () => {
  // `/stalled` has its first frame and a runtime that never becomes ready, as when a deferred module's fetch hangs.
  const booted = ready => `<!doctype html><div id="exact-root" data-boot-ms="12"></div><script>exact = { ready: ${ready} }</script>`;
  const pages = { '/booted': booted('Promise.resolve()'), '/stalled': booted('new Promise(() => {})') };
  const server = Bun.serve({ hostname: '127.0.0.1', port: 0, fetch: request => new Response(
    pages[new URL(request.url).pathname] ?? '<!doctype html><div id="exact-root"></div>',
    { headers: { 'content-type': 'text/html' } },
  ) });
  const browser = await suiteBrowser('chromium'), page = await browser.newPage();
  try {
    await page.goto(new URL('/booted', server.url).href);
    assert.equal(await waitForBoot(page), 12);
    // The drive's parameters and the fragment are the app's and the carrier's to know, not an error's to print.
    await page.goto(new URL('/unbooted?agent=1&authFixture=held#at', server.url).href);
    const slow = await waitForBoot(page, 'the page never booted', { lines: ['console.log: last'], timeout: 300 }).catch(error => error);
    assert.equal(slow.message, [
      'the page never booted',
      'wait: waitForFunction: Timeout 300ms exceeded.',
      `page: ${new URL('/unbooted', server.url).href}, readyState complete, #exact-root without its boot mark, exact.ready unset`,
      'console.log: last',
    ].join('\n'));
    assert.equal(slow.cause.name, 'TimeoutError');
    await page.goto(new URL('/stalled', server.url).href);
    const stalled = await waitForBoot(page, 'the page never booted', { timeout: 300 }).catch(error => error);
    assert.equal(stalled.message, [
      'the page never booted',
      'wait: waitForFunction: Timeout 300ms exceeded.',
      `page: ${new URL('/stalled', server.url).href}, readyState complete, #exact-root with its boot mark, exact.ready set`,
    ].join('\n'));
    const waiting = waitForBoot(page).catch(error => error);
    await page.close();
    const [what, wait, state] = (await waiting).message.split('\n');
    assert.equal(what, 'the page never booted');
    assert.match(wait, /^wait: waitForFunction: .*closed/);
    assert.equal(state, wait.replace('wait:', 'page state unreadable:'));
  } finally { await browser.close(); await server.stop(true); }
}, 30000);
