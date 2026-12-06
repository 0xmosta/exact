import { expect, test } from 'bun:test';
import { readFileSync } from 'node:fs';
import { suiteBrowser } from '../../../scripts/agent-launch.mjs';
import { engineTests } from '../../../scripts/coverage.mjs';
import { accessibleMarkerName, parseCssColor, roster } from '../web/index.js';

const mapSource = readFileSync(new URL('../web/index.js', import.meta.url), 'utf8');
const hostStyle = readFileSync(new URL('../../../host/web/index.html', import.meta.url), 'utf8').match(/<style>([\s\S]*?)<\/style>/)[1];

for (const [longitude, zoom, dx, dy, expected] of [
  [-122.404, 15, 0, 0, -122.404],
  [-122.404, 15, 80, 0, -122.40056677246094],
  [122.404, 15, -80, 0, 122.40056677246094],
  [-122.404, 15.8, 0, 80, -122.404],
  [179, 1, 8, 0, -175.375],
  [-179, 1, -8, 0, 175.375],
  [0, 1, 3 * 512, 0, 0],
  [0, 1, -3 * 512, 0, 0],
  [0, 1, 256, 0, -180],
]) {
  test(`pan from longitude ${longitude} at zoom ${zoom} by (${dx}, ${dy}) pixels reaches ${expected}`, () => {
    const map = Object.assign(Object.create(roster['exact-map'].view.prototype), {
      centre: [37.7946, longitude], zoom, draw() {},
    });
    map.panBy(dx, dy);
    expect(map.centre[1]).toBeCloseTo(expected, 9);
    if (dy === 0) expect(map.centre[0]).toBeCloseTo(37.7946, 9);
    expect(map.zoom).toBe(zoom);
  });
}

// A marker across 180° from the centre is drawn on the world copy beside it, not a world away.
for (const [longitude, marker, zoom, expected] of [
  [179.9, -179.9, 8, 200 + 0.2 / 360 * 256 * 2 ** 8],
  [-179.9, 179.9, 8, 200 - 0.2 / 360 * 256 * 2 ** 8],
  [179.9, 179.9, 8, 200],
  [179, -179, 1, 200 + 2 / 360 * 256 * 2],
]) {
  test(`a marker at longitude ${marker} is drawn at x ${expected.toFixed(1)} on a 400-pixel map centred on ${longitude} at zoom ${zoom}`, () => {
    // A fake element whose first child, the pin's svg and its path, is itself.
    const element = () => { const e = { dataset: {}, style: {}, setAttribute() {}, append() {} }; e.firstChild = e; return e; };
    const map = Object.assign(Object.create(roster['exact-map'].view.prototype), {
      centre: [0, longitude], zoom, maxZoom: 19, plain: true, size: { w: 400, h: 400 }, images: new Map(), selected: '',
      markers: [{ id: 'pin', latitude: 0, longitude: marker }],
      map: { ownerDocument: { createElement: element } }, tiles: { append() {} }, layer: { replaceChildren() {} },
    });
    map.draw();
    expect(Number.parseFloat(map.parts.get('pin').style.left)).toBeCloseTo(expected, 6);
  });
}

async function mapPage(browser, { extraProps = {}, ...options } = {}) {
  const page = await browser.newPage({ viewport: { width: 600, height: 600 }, ...options });
  await page.setContent('<exact-map id="map" style="position:absolute;left:100px;top:100px;width:400px;height:400px"></exact-map>');
  await page.addStyleTag({ content: hostStyle });
  await page.evaluate(async ({ source, extraProps }) => {
    const { roster, implementation } = await import(`data:text/javascript,${encodeURIComponent(source)}`);
    window.moves = [];
    window.changes = [];
    window.map = new roster['exact-map'].view({
      element: document.getElementById('map'),
      implementation: implementation({ agent: true }),
      view: 1,
      props: {
        latitude: '0', longitude: '0', zoomLevel: '15',
        markers: JSON.stringify([{ id: 'pin', latitude: 0, longitude: 0 }]),
        ...extraProps,
      },
      events: {
        load() {},
        change: id => changes.push(id),
        emit: (name, camera) => moves.push({ name, camera }),
      },
    });
  }, { source: mapSource, extraProps });
  await page.waitForFunction(() => map.size.w === 400);
  await page.clock.setFixedTime(1000);
  await page.clock.pauseAt(1000);
  return page;
}

test('a marker press released outside the map does not keep the next mouse drag active', async () => {
  const browser = await suiteBrowser();
  try {
    const page = await mapPage(browser);

    await page.mouse.move(300, 280);
    await page.mouse.down();
    await page.mouse.move(300, 50);
    await page.mouse.up();
    expect(await page.evaluate(() => changes)).toEqual([]);

    const before = await page.evaluate(() => map.camera());
    await page.mouse.move(350, 400);
    await page.mouse.down();
    await page.mouse.move(310, 400, { steps: 3 });
    expect(await page.evaluate(() => map.map.classList.contains('dragging'))).toBe(true);
    await page.mouse.up();
    const camera = await page.evaluate(() => map.camera());
    expect(camera).not.toEqual(before);
    await page.clock.runFor(249);
    expect(await page.evaluate(() => moves)).toEqual([]);
    await page.clock.runFor(1);
    expect(await page.evaluate(() => ({
      dragging: map.map.classList.contains('dragging'), moves, changes,
    }))).toEqual({ dragging: false, moves: [{ name: 'moveend', camera }], changes: [] });

    await page.mouse.move(200, 350);
    expect(await page.evaluate(() => map.camera())).toEqual(camera);
    await page.clock.runFor(250);
    expect(await page.evaluate(() => moves)).toEqual([{ name: 'moveend', camera }]);

    const marker = await page.locator('.marker').boundingBox();
    await page.mouse.click(marker.x + marker.width / 2, marker.y + marker.height / 2);
    expect(await page.evaluate(() => changes)).toEqual(['pin']);
  } finally {
    await browser.close();
  }
});

for (const [target, releaseFirst] of [['marker', 'drag'], ['marker', 'second'], ['map', 'second']]) {
  test(`a touch drag ends after a second touch on the ${target}, releasing ${releaseFirst} first`, async () => {
    const browser = await suiteBrowser();
    try {
      const page = await mapPage(browser, { hasTouch: true });
      const cdp = await page.context().newCDPSession(page);
      const touch = (type, touchPoints) => cdp.send('Input.dispatchTouchEvent', { type, touchPoints });
      let drag = { id: 1, x: 350, y: 400 };
      const before = await page.evaluate(() => map.camera());
      await touch('touchStart', [drag]);
      drag = { ...drag, x: 310 };
      await touch('touchMove', [drag]);
      const camera = await page.evaluate(() => map.camera());
      expect(camera).not.toEqual(before);
      const marker = await page.locator('.marker').boundingBox();
      const second = target === 'marker'
        ? { id: 2, x: marker.x + marker.width / 2, y: marker.y + marker.height / 2 }
        : { id: 2, x: 400, y: 400 };
      await touch('touchStart', [drag, second]);
      await touch('touchEnd', releaseFirst === 'drag' ? [drag] : [second]);
      expect(await page.evaluate(() => map.map.classList.contains('dragging'))).toBe(releaseFirst === 'second');
      await touch('touchEnd', []);
      expect(await page.evaluate(() => map.map.classList.contains('dragging'))).toBe(false);
      await page.clock.runFor(249);
      expect(await page.evaluate(() => moves)).toEqual([]);
      await page.clock.runFor(1);
      expect(await page.evaluate(() => moves)).toEqual([{ name: 'moveend', camera }]);
      await page.mouse.move(200, 350);
      expect(await page.evaluate(() => map.camera())).toEqual(camera);
    } finally {
      await browser.close();
    }
  });
}

for (const end of ['touchEnd', 'touchCancel']) {
  test(`a marker touch selects only on release (${end})`, async () => {
    const browser = await suiteBrowser();
    try {
      const page = await mapPage(browser, { hasTouch: true });
      const cdp = await page.context().newCDPSession(page);
      await cdp.send('Input.dispatchTouchEvent', {
        type: 'touchStart', touchPoints: [{ id: 1, x: 300, y: 280 }],
      });
      expect(await page.evaluate(() => changes)).toEqual([]);
      await cdp.send('Input.dispatchTouchEvent', { type: end, touchPoints: [] });
      expect(await page.evaluate(() => changes)).toEqual(end === 'touchEnd' ? ['pin'] : []);
    } finally {
      await browser.close();
    }
  });
}

for (const key of ['Enter', 'Space']) {
  test(`a focused marker selects with ${key}`, async () => {
    const browser = await suiteBrowser();
    try {
      const page = await mapPage(browser);
      await page.locator('.marker').focus();
      await page.keyboard.press(key);
      expect(await page.evaluate(() => changes)).toEqual(['pin']);
      expect(await page.locator('.marker').getAttribute('aria-pressed')).toBe('true');
    } finally {
      await browser.close();
    }
  });
}

const engineTest = await engineTests();

async function mapLayoutPage(browser, columns, styles, moduleFirst = false) {
  const page = await browser.newPage({ viewport: { width: 800, height: 1000 } });
  // The web host emits a flex column and custom element with authored rows in classes.
  await page.setContent(`<main id="exact-root">${columns.map(maps => `<div class="c1">${maps.map(name =>
    `<exact-map class="${name}" aria-label="Map"></exact-map>`).join('')}</div>`).join('')}</main>`);
  await page.addStyleTag({ content: hostStyle });
  await page.evaluate(async ({ source, styles, moduleFirst }) => {
    const app = document.createElement('style');
    app.textContent = `.c1 { display: flex; flex-direction: column; position: relative; width: 480px; height: 300px; }
      :where(exact-map) { display: block; }
      ${styles}`;
    if (!moduleFirst) document.head.append(app);
    const { roster, implementation } = await import(`data:text/javascript,${encodeURIComponent(source)}`);
    const tile = document.createElement('canvas');
    tile.width = tile.height = 256;
    const ctx = tile.getContext('2d');
    ctx.fillStyle = '#43865c';
    ctx.fillRect(0, 0, tile.width, tile.height);
    const impl = implementation({ config: { tiles: `${tile.toDataURL()}#{z}/{x}/{y}` } });
    document.querySelectorAll('exact-map').forEach((element, view) => {
      new roster['exact-map'].view({
        element, view, implementation: impl,
        props: { latitude: '37.7946', longitude: '-122.404', zoomLevel: '14' },
        events: { load() {} },
      });
    });
    if (moduleFirst) document.head.append(app);
  }, { source: mapSource, styles, moduleFirst });
  return page;
}

function mapLayout(hosts) {
  return hosts.evaluateAll(maps => maps.map(host => {
    const box = el => {
      const { x, y, width, height } = el.getBoundingClientRect();
      return { x, y, width, height };
    };
    return {
      position: getComputedStyle(host).position,
      host: box(host), surface: box(host.firstElementChild), column: box(host.parentElement),
    };
  }));
}

for (const engine of ['chromium', 'firefox', 'webkit']) {
  engineTest[engine].each([['app before module', false], ['module before app', true]])(
    `${engine}: authored map positions win with styles in order %s`, async (_order, moduleFirst) => {
      const browser = await suiteBrowser(engine);
      try {
        const page = await mapLayoutPage(browser, [['c2'], ['c3', 'c4', 'c5']], `
          .c2 { position: absolute; inset: 0; }
          .c3, .c4, .c5 { width: 200px; height: 70px; }
          .c3 { position: fixed; top: 10px; left: 10px; }
          .c4 { position: sticky; top: 0; }
          .c5 { position: relative; top: 10px; }
        `, moduleFirst);
        const [absolute, ...others] = await mapLayout(page.locator('exact-map'));
        expect(absolute.host).toEqual(absolute.column);
        expect(absolute.surface).toEqual(absolute.column);
        expect([absolute, ...others].map(map => map.position)).toEqual(['absolute', 'fixed', 'sticky', 'relative']);
        for (const map of others) {
          expect(map.host).toMatchObject({ width: 200, height: 70 });
          expect(map.surface).toEqual(map.host);
        }
        const tile = page.locator('exact-map.c2 img.tile').first();
        expect(await tile.evaluate(async image => {
          await image.decode();
          return [image.naturalWidth, image.naturalHeight];
        }, undefined, { timeout: 3000 })).toEqual([256, 256]);
      } finally {
        await browser.close();
      }
    },
  );

  engineTest[engine](`${engine}: default-position maps keep their flex and explicit-size geometry`, async () => {
    const browser = await suiteBrowser(engine);
    try {
      const page = await mapLayoutPage(browser, [['c2'], ['c3']], `
        .c2 { flex: 1; }
        .c3 { width: 100%; height: 300px; }
      `);
      const layout = await mapLayout(page.locator('exact-map'));
      expect(layout).toEqual([0, 300].map(y => {
        const box = { x: 0, y, width: 480, height: 300 };
        return { position: 'relative', host: box, surface: box, column: box };
      }));
    } finally {
      await browser.close();
    }
  });

  engineTest[engine](`${engine}: an authored static map's surface fills its positioned ancestor`, async () => {
    const browser = await suiteBrowser(engine);
    try {
      const page = await mapLayoutPage(browser, [['c2']], '.c2 { position: static; width: 200px; height: 70px; }');
      const [map] = await mapLayout(page.locator('exact-map'));
      expect(map.position).toBe('static');
      expect(map.host).toMatchObject({ width: 200, height: 70 });
      expect(map.surface).toEqual(map.column);
    } finally {
      await browser.close();
    }
  });

  engineTest[engine]('map zoom glyphs stay centred under the host reset at 390 px', async () => {
    const browser = await suiteBrowser(engine);
    try {
      const page = await mapPage(browser, { viewport: { width: 390, height: 600 } });
      const buttons = page.locator('.zoom button');
      const offsets = await buttons.evaluateAll(buttons => buttons.map(button => {
        const range = document.createRange();
        range.selectNodeContents(button);
        const text = range.getBoundingClientRect(), box = button.getBoundingClientRect();
        return { x: text.x + text.width / 2 - box.x - box.width / 2,
          y: text.y + text.height / 2 - box.y - button.clientTop - button.clientHeight / 2 };
      }));
      for (const offset of offsets) {
        expect(Math.abs(offset.x)).toBeLessThan(1);
        expect(Math.abs(offset.y)).toBeLessThan(1);
      }
      for (const [index, key, zoom] of [[0, 'Enter', 16], [1, 'Space', 15]]) {
        await buttons.nth(index).focus();
        await page.keyboard.press(key);
        await page.clock.runFor(250);
        expect(await page.evaluate(() => moves.at(-1).camera.zoom)).toBe(zoom);
      }
    } finally {
      await browser.close();
    }
  });
}

test('badge CSS color parser and WCAG 2.5.3 accessible marker names (#2576)', () => {
  expect(parseCssColor('#fff')?.light).toEqual({ r: 255, g: 255, b: 255, a: 1, css: '#fff' });
  expect(parseCssColor('#11223380')?.light.a).toBeCloseTo(128 / 255, 5);
  expect(parseCssColor('rgba(10, 20, 30, 0.5)')?.light).toEqual({ r: 10, g: 20, b: 30, a: 0.5, css: 'rgba(10, 20, 30, 0.5)' });
  const ld = parseCssColor('light-dark(#eef2ff, #1e1b4b)');
  expect(ld?.css).toBe('light-dark(#eef2ff, #1e1b4b)');
  expect(ld?.light.r).toBe(0xee);
  expect(ld?.dark.r).toBe(0x1e);
  expect(parseCssColor('not-a-color')).toBeNull();
  expect(parseCssColor('light-dark(#fff)')).toBeNull();
  expect(accessibleMarkerName({ id: 'a', title: 'Ocean View Loft', badge: { label: '$249' } })).toBe('Ocean View Loft, $249');
  expect(accessibleMarkerName({ id: 'a', title: '$249', badge: { label: '$249' } })).toBe('$249');
  expect(accessibleMarkerName({ id: 'a', title: null, badge: { label: '$249' } })).toBe('$249');
  expect(accessibleMarkerName({ id: 'a', title: null, badge: null })).toBe('a');
});

test('badged markers adapt live to color-scheme, stack by zIndex, and preserve part identity on pin<->badge swap (#2576)', async () => {
  const browser = await suiteBrowser();
  try {
    const page = await mapPage(browser, { colorScheme: 'light' });
    await page.addStyleTag({ content: ':root { color-scheme: light dark; }' });
    const markers = [
      { id: 'low', latitude: 0, longitude: 0, title: 'Ocean View Loft', zIndex: 5, badge: { label: '$249' } },
      { id: 'high', latitude: 0, longitude: 0, title: 'Sky Suite', zIndex: 20, badge: { label: '$399', backgroundColor: 'light-dark(#eef2ff, #1e1b4b)', color: 'light-dark(#312e81, #e0e7ff)' } },
      { id: 'empty', latitude: 0, longitude: 0.002, title: 'Fallback Pin', badge: { label: '   ' } },
    ];
    await page.evaluate(list => {
      map.setProps({ latitude: '0', longitude: '0', zoomLevel: '15', markers: JSON.stringify(list), selected: '' });
    }, markers);

    const lowEl = page.locator('[data-marker="low"]');
    const highEl = page.locator('[data-marker="high"]');
    const emptyEl = page.locator('[data-marker="empty"]');
    expect(await lowEl.getAttribute('aria-label')).toBe('Ocean View Loft, $249');
    expect(await lowEl.locator('.pill-body').textContent()).toBe('$249');
    expect(await emptyEl.locator('svg').count()).toBe(1);

    // Clicking the overlapping coordinate hits the higher zIndex marker first.
    const box = await highEl.boundingBox();
    await page.mouse.click(box.x + box.width / 2, box.y + box.height / 2);
    expect(await page.evaluate(() => changes)).toEqual(['high']);
    expect(await highEl.getAttribute('aria-pressed')).toBe('true');

    // Switching colorScheme updates default & light-dark() pills live without re-setting markers.
    const lightColors = await page.evaluate(() => ({
      low: getComputedStyle(document.querySelector('[data-marker="low"] .pill-body')).backgroundColor,
      high: getComputedStyle(document.querySelector('[data-marker="high"] .pill-body')).backgroundColor,
    }));
    await page.emulateMedia({ colorScheme: 'dark' });
    const darkColors = await page.evaluate(() => ({
      low: getComputedStyle(document.querySelector('[data-marker="low"] .pill-body')).backgroundColor,
      high: getComputedStyle(document.querySelector('[data-marker="high"] .pill-body')).backgroundColor,
    }));
    expect(darkColors.low).not.toBe(lightColors.low);
    expect(darkColors.high).not.toBe(lightColors.high);

    // State reports badges, and swapping a marker between badge and pin preserves the DOM element.
    const keptNode = await page.evaluate(() => {
      const before = map.part('low');
      const state = map.implementation.state().maps[0];
      map.setProps({
        latitude: '0', longitude: '0', zoomLevel: '15', selected: '',
        markers: JSON.stringify([{ id: 'low', latitude: 0, longitude: 0, title: 'Ocean View Loft' }]),
      });
      return { same: map.part('low') === before, badges: state.badges };
    });
    expect(keptNode.same).toBe(true);
    expect(keptNode.badges.low).toEqual({ label: '$249', zIndex: 5 });
    expect(keptNode.badges.high).toEqual({ label: '$399', zIndex: 20 });
  } finally {
    await browser.close();
  }
});

engineTest.chromium('a web map mounted with Apple or Android style words draws its markers and reports the same state (#3305)', async () => {
  const browser = await suiteBrowser();
  try {
    const read = p => p.evaluate(() => ({
      markers: [...document.querySelectorAll('.marker')].map(el => ({ id: el.dataset.marker, label: el.getAttribute('aria-label') })),
      camera: map.camera(), state: map.implementation.state(),
    }));
    const plain = await mapPage(browser);
    const appleStyled = await mapPage(browser, { extraProps: { 'apple.mapType': 'satellite', 'apple.emphasisStyle': 'muted' } });
    const androidStyled = await mapPage(browser, { extraProps: { 'android.mapType': 'terrain', 'android.mapId': '8e0a97af9386fef' } });
    const initial = await read(plain);
    expect(initial.markers).toEqual([{ id: 'pin', label: 'pin' }]);
    expect(await read(appleStyled)).toEqual(initial);
    expect(await read(androidStyled)).toEqual(initial);
    await plain.evaluate(() => map.setProps(map.last));
    await appleStyled.evaluate(() => map.setProps({ ...map.last, 'apple.mapType': 'hybrid' }));
    await androidStyled.evaluate(() => map.setProps({ ...map.last, 'android.mapType': 'satellite', 'android.mapId': 'other-id' }));
    const updated = await read(plain);
    expect(updated.state.maps[0].markers).toEqual(['pin']);
    expect(await read(appleStyled)).toEqual(updated);
    expect(await read(androidStyled)).toEqual(updated);
  } finally { await browser.close(); }
});
