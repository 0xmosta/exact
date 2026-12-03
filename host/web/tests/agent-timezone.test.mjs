// Under the agent, web Date and Intl follow the launch timeZone (default UTC) across the page, iframes, and workers (#2981).
import assert from 'node:assert/strict';
import { open } from '../../../scripts/agent.mjs';
import { browserMissing } from '../../../scripts/agent-playwright.mjs';
import { need } from '../../../scripts/coverage.mjs';

const PAGE = `<!doctype html>
<div id="exact-root" data-boot-ms="1"><iframe id="frame"></iframe></div>
<script>
  const read = () => {
    const d = new Date(1754762011000);
    return {
      hours: d.getHours(),
      date: d.getDate(),
      offset: d.getTimezoneOffset(),
      tz: Intl.DateTimeFormat().resolvedOptions().timeZone,
    };
  };
  globalThis.exact = {
    ready: Promise.resolve(),
    views: new Map(),
    async agentSettled(req) {
      if (req.op !== 'state') return {};
      const main = read();
      const iframe = document.getElementById('frame').contentWindow.eval('(' + read + ')()');
      const blob = new Blob(['postMessage((' + read + ')())'], { type: 'text/javascript' });
      const worker = await new Promise((resolve) => {
        const w = new Worker(URL.createObjectURL(blob));
        w.onmessage = (e) => resolve(e.data);
      });
      return { main, iframe, worker };
    },
  };
</script>`;

const CASES = [
  { label: 'default UTC', timeZone: undefined, expected: { hours: 17, date: 9, offset: 0, tz: 'UTC' } },
  { label: 'explicit Etc/UTC', timeZone: 'Etc/UTC', expected: { hours: 17, date: 9, offset: 0, tz: 'UTC' } },
  { label: 'explicit America/Los_Angeles', timeZone: 'America/Los_Angeles', expected: { hours: 10, date: 9, offset: 420, tz: 'America/Los_Angeles' } },
];

for (const [browser, engine] of [['chrome', 'chromium'], ['firefox', 'firefox'], ['webkit', 'webkit']]) {
  need(engine, await browserMissing(engine))(`agent web Date and Intl follow the session time zone (${browser})`, async () => {
    const server = Bun.serve({
      hostname: '127.0.0.1',
      port: 0,
      fetch: () => new Response(PAGE, { headers: { 'content-type': 'text/html' } }),
    });
    try {
      for (const { label, timeZone, expected } of CASES) {
        const session = await open({ host: 'web', browser, url: server.url.href, ...(timeZone ? { timeZone } : {}) });
        try {
          const got = await session.state();
          for (const realm of ['main', 'iframe', 'worker']) {
            assert.equal(got[realm].hours, expected.hours, `${browser} ${label} ${realm} hours`);
            assert.equal(got[realm].date, expected.date, `${browser} ${label} ${realm} date`);
            assert.equal(got[realm].offset, expected.offset, `${browser} ${label} ${realm} offset`);
            // Engines canonicalize Etc/UTC to UTC or Etc/UTC.
            assert.ok(
              got[realm].tz === expected.tz || (timeZone === 'Etc/UTC' && got[realm].tz === 'Etc/UTC'),
              `${browser} ${label} ${realm} tz: got ${got[realm].tz}, expected ${expected.tz}`,
            );
          }
        } finally {
          await session.close();
        }
      }
    } finally {
      await server.stop(true);
    }
  }, 60000);
}
