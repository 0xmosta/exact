import { chromium as browserPath } from '../../../scripts/agent-launch.mjs';
const pw = await import('playwright-core');
for (const engine of ['chromium', 'webkit']) for (const port of [8799, 8833]) {
  const browser = await pw[engine].launch({ headless: true, ...(engine === 'chromium' ? { executablePath: browserPath().executable } : {}) });
  const page = await browser.newPage({ viewport: { width: 390, height: 500 } });
  await page.goto(`http://127.0.0.1:${port}/`); await page.waitForTimeout(2500);
  await page.evaluate(() => scrollTo(0, 120)); await page.waitForTimeout(300);
  const film = () => page.evaluate(() => new Promise((done) => {
    const out = [], t0 = performance.now();
    const step = () => {
      const row = [...document.querySelectorAll('[navigationKey]')].filter((r) => r.querySelector(':scope > header')).map((r) => { const h = r.querySelector(':scope > header'); const b = h.getBoundingClientRect(); return `${(h.textContent || '').trim().slice(0, 8)}:${Math.round(b.left)},${Math.round(b.top)}${getComputedStyle(h).position[0]}`; }).join(' ');
      if (out.at(-1)?.[1] !== row) out.push([Math.round(performance.now() - t0), row]);
      performance.now() - t0 < 1000 ? requestAnimationFrame(step) : done(out);
    };
    requestAnimationFrame(step);
  }));
  const push = film(); await page.locator('a[href$="/demo/images"], [data-testid*="images"]').first().click(); const p = await push;
  console.log(engine, port, 'push', p.length, JSON.stringify(p.slice(0, 4)), '…', JSON.stringify(p.at(-1)));
  await page.waitForTimeout(400); await page.evaluate(() => scrollTo(0, 150)); await page.waitForTimeout(200);
  const back = film(); await page.goBack(); const b = await back;
  console.log(engine, port, 'back', b.length, JSON.stringify(b.slice(0, 4)), '…', JSON.stringify(b.at(-1)));
  await browser.close();
}
