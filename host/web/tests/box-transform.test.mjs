// End-to-end Chromium tests for CSS 2D `transform` on boxes (LLP 1055.000 D5,
// expo/exact#3322): computed matrix parity with a bare <div>, composition after
// translate/rotate/scale about transform-origin matching kernel `box_transform`,
// `frame()` parity with `getBoundingClientRect()`, dynamic case-insensitive
// units, and parallelogram hit testing via `scripts/agent.mjs web`.
//
// Build the wasm fixture first:
//   EXACT_WEB_LINK=all EXACT_WEB_DIST=<dist> bun host/web/build.mjs caltrain-web --wasm
// Run with EXACT_WEB_DIST=<dist> to exercise both the JS and wasm targets.
import { expect } from 'bun:test';
import { existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { createServer } from 'node:http';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { open } from '../../../scripts/agent.mjs';
import { chromium } from '../../../scripts/agent-launch.mjs';
import { need } from '../../../scripts/coverage.mjs';
import { EXE } from '../../../scripts/paths.mjs';
import { serveBuildTree } from '../serve.mjs';

const ROOT = resolve(fileURLToPath(new URL('../../..', import.meta.url)));

const APP = `component App
  state flipped = false
  state hits = 0
  state awningBox = ""
  state composedBox = ""
  action toggle
    flipped = !flipped
  action hit
    hits = hits + 1
  action measure
    let a = frame("awning")
    let c = frame("composed")
    awningBox = \`\${a.x},\${a.y},\${a.width},\${a.height}\`
    composedBox = \`\${c.x},\${c.y},\${c.width},\${c.height}\`
  view
    box id="stage" testId="stage" position="relative" width=400 height=400
      box id="awning" testId="awning" position="absolute" left=20 top=30 width=100 height=40 transform="skewX(-3deg) scaleY(1.06)" transform-origin="50% 0" background-color="#2563eb"
      box id="composed" testId="composed" position="absolute" left=60 top=100 width=100 height=40 translate="12px -8px" rotate="15deg" scale="1.2 0.8" transform="skewX(-3deg) scaleY(1.06) translate(5px, -4px)" transform-origin="25% 10px" background-color="#059669"
      box id="dynamic" testId="dynamic" position="absolute" left=200 top=30 width=100 height=40 transform=(flipped ? "SKEWX(-3DEG) SCALEY(1.06)" : "none") transform-origin="50% 0" background-color="#7c3aed"
      box id="shear-hit" testId="shear-hit" position="absolute" left=100 top=220 width=100 height=80 transform="skewX(-30deg)" transform-origin="50% 0" background-color="#d97706" press=hit
      box id="singular" testId="singular" position="absolute" left=260 top=220 width=60 height=40 transform="matrix(1, 2, 2, 4, 0, 0)" press=hit
      box id="rot-singular" position="absolute" left=100 top=100 width=100 height=100 transform-origin="0 0" transform="rotate(17deg) matrix(1, 2, 3, 6, 0, 0)" press=hit
      box id="content-skew" position="absolute" left=0 top=200 width=100 height=40 padding-left=20 transform-box="content-box" transform-origin="0 0" transform="skewY(45deg)"
      box id="grad-pct" position="absolute" left=200 top=100 width=100 height=40 transform="skewX(3grad) scaleY(106%)" transform-origin="50% 0"
      box id="abs-len" position="absolute" left=200 top=150 width=100 height=40 transform="skewX(5deg) translateX(1in)" transform-origin="0 0"
      box id="skew90" position="absolute" left=260 top=300 width=60 height=40 transform="skewX(90deg) skewX(-90deg)"
      box id="media-skew" position="absolute" left=20 top=300 width=100 height=40 transform="skewX(10deg)"
        @media (min-width: 400px)
          transform="skewX(-3deg)"
      box id="media-none" position="absolute" left=140 top=300 width=100 height=40 transform="skewX(10deg)"
        @media (min-width: 400px)
          transform="none"
      box id="scroll-host" position="absolute" left=350 top=220 width=100 height=100 overflow="auto"
        box width=100 height=100 transform="skewX(45deg)" transform-origin="0 0"
      box id="fixed-scroll" position="absolute" left=350 top=330 width=100 height=100 overflow="auto" transform="translate(0px)"
        box width=100 height=100 overflow="hidden"
          box position="fixed" width=100 height=100 transform="skewX(45deg)" transform-origin="0 0"
      button "Measure" testId="measure" position="absolute" left=0 top=340 press=measure
      button "Toggle" testId="toggle" position="absolute" left=120 top=340 press=toggle
      text awningBox testId="awning-box" position="absolute" left=0 top=380
      text composedBox testId="composed-box" position="absolute" left=0 top=395
`;

// Kernel formula: T(origin) · T(translate) · R · S · M · T(-origin) (CSS Transforms 2 §6.1).
function kernelBoxMatrix({ ox, oy, tx, ty, deg, sx, sy, m }) {
  const rad = (deg * Math.PI) / 180;
  const sin = Math.sin(rad);
  const cos = Math.cos(rad);
  const [r0, r1, r2, r3] = [cos * sx, sin * sx, -sin * sy, cos * sy];
  const a = r0 * m[0] + r2 * m[1];
  const b = r1 * m[0] + r3 * m[1];
  const c = r0 * m[2] + r2 * m[3];
  const d = r1 * m[2] + r3 * m[3];
  const qx = tx + r0 * m[4] + r2 * m[5];
  const qy = ty + r1 * m[4] + r3 * m[5];
  return [a, b, c, d, ox + qx - (a * ox + c * oy), oy + qy - (b * ox + d * oy)];
}

function mappedBounds(left, top, width, height, m) {
  const pts = [
    [0, 0],
    [width, 0],
    [0, height],
    [width, height],
  ].map(([x, y]) => [left + m[0] * x + m[2] * y + m[4], top + m[1] * x + m[3] * y + m[5]]);
  const xs = pts.map(([x]) => x);
  const ys = pts.map(([, y]) => y);
  const x0 = Math.min(...xs);
  const y0 = Math.min(...ys);
  return [x0, y0, Math.max(...xs) - x0, Math.max(...ys) - y0];
}

function mul2d(a, b) {
  return [
    a[0] * b[0] + a[2] * b[1],
    a[1] * b[0] + a[3] * b[1],
    a[0] * b[2] + a[2] * b[3],
    a[1] * b[2] + a[3] * b[3],
    a[0] * b[4] + a[2] * b[5] + a[4],
    a[1] * b[4] + a[3] * b[5] + a[5],
  ];
}

const TAN_NEG3 = Math.tan((-3 * Math.PI) / 180);
const AWNING_M = mul2d([1, 0, TAN_NEG3, 1, 0, 0], [1, 0, 0, 1.06, 0, 0]);
const COMPOSED_LIST_M = mul2d(AWNING_M, [1, 0, 0, 1, 5, -4]);
const KERNEL_AWNING = kernelBoxMatrix({
  ox: 50,
  oy: 0,
  tx: 0,
  ty: 0,
  deg: 0,
  sx: 1,
  sy: 1,
  m: AWNING_M,
});
const KERNEL_COMPOSED = kernelBoxMatrix({
  ox: 25,
  oy: 10,
  tx: 12,
  ty: -8,
  deg: 15,
  sx: 1.2,
  sy: 0.8,
  m: COMPOSED_LIST_M,
});

async function run(cmd, env = process.env) {
  const proc = Bun.spawn(cmd, { cwd: ROOT, env, stdout: 'pipe', stderr: 'pipe' });
  const [code, stdout, stderr] = await Promise.all([proc.exited, proc.stdout.text(), proc.stderr.text()]);
  return { code, stdout, stderr };
}

async function compilePlan(srcPath, planPath) {
  const bin = resolve(ROOT, `target/debug/contract${EXE}`);
  const cmd = existsSync(bin)
    ? [bin, 'build', srcPath, '-o', planPath]
    : ['cargo', 'run', '-q', '-p', 'contract', '--', 'build', srcPath, '-o', planPath];
  const built = await run(cmd);
  expect(built.code, built.stdout + built.stderr).toBe(0);
}

const INSPECT_EXPR = `(() => {
  const bare = document.createElement('div');
  bare.style.position = 'absolute';
  bare.style.left = '20px';
  bare.style.top = '30px';
  bare.style.width = '100px';
  bare.style.height = '40px';
  bare.style.transform = 'skewX(-3deg) scaleY(1.06)';
  bare.style.transformOrigin = '50% 0';
  document.body.appendChild(bare);

  const bareComposed = document.createElement('div');
  bareComposed.style.position = 'absolute';
  bareComposed.style.left = '60px';
  bareComposed.style.top = '100px';
  bareComposed.style.width = '100px';
  bareComposed.style.height = '40px';
  bareComposed.style.translate = '12px -8px';
  bareComposed.style.rotate = '15deg';
  bareComposed.style.scale = '1.2 0.8';
  bareComposed.style.transform = 'skewX(-3deg) scaleY(1.06) translate(5px, -4px)';
  bareComposed.style.transformOrigin = '25% 10px';
  document.body.appendChild(bareComposed);

  const bareGradPct = document.createElement('div');
  bareGradPct.style.transform = 'skewX(3grad) scaleY(106%)';
  bareGradPct.style.transformOrigin = '50% 0';
  document.body.appendChild(bareGradPct);
  const bareSkew = document.createElement('div');
  bareSkew.style.transform = 'skewX(-3deg)';
  document.body.appendChild(bareSkew);

  const awning = document.getElementById('awning');
  const composed = document.getElementById('composed');
  const gradPct = document.getElementById('grad-pct');
  const mediaSkew = document.getElementById('media-skew');
  const mediaNone = document.getElementById('media-none');
  const scrollHost = document.getElementById('scroll-host');
  const awningCs = getComputedStyle(awning);
  const bareCs = getComputedStyle(bare);
  const composedCs = getComputedStyle(composed);
  const bareComposedCs = getComputedStyle(bareComposed);
  const gradPctCs = getComputedStyle(gradPct);
  const bareGradPctCs = getComputedStyle(bareGradPct);
  const mediaSkewCs = getComputedStyle(mediaSkew);
  const mediaNoneCs = getComputedStyle(mediaNone);
  const bareSkewCs = getComputedStyle(bareSkew);

  const [ox, oy] = composedCs.transformOrigin.split(' ').map(parseFloat);
  const m = new DOMMatrix().translateSelf(ox, oy);
  if (composedCs.translate !== 'none') {
    const [tx, ty = 0] = composedCs.translate.split(' ').map(parseFloat);
    m.translateSelf(tx, ty);
  }
  if (composedCs.rotate !== 'none') m.rotateSelf(parseFloat(composedCs.rotate));
  if (composedCs.scale !== 'none') {
    const [sx, sy = sx] = composedCs.scale.split(' ').map(Number);
    m.scaleSelf(sx, sy);
  }
  if (composedCs.transform !== 'none') m.multiplySelf(new DOMMatrix(composedCs.transform));
  m.translateSelf(-ox, -oy);

  const rect = (el) => {
    const r = el.getBoundingClientRect();
    return [r.x, r.y, r.width, r.height];
  };
  const readBox = (testId) =>
    (document.querySelector('[data-testid="' + testId + '"]')?.textContent ?? '').split(',').map(Number);
  const out = {
    awningTransform: awningCs.transform,
    bareTransform: bareCs.transform,
    composedTransform: composedCs.transform,
    bareComposedTransform: bareComposedCs.transform,
    gradPctTransform: gradPctCs.transform,
    bareGradPctTransform: bareGradPctCs.transform,
    mediaSkewTransform: mediaSkewCs.transform,
    mediaSkewTranslate: mediaSkewCs.translate,
    bareSkewTransform: bareSkewCs.transform,
    mediaNoneTransform: mediaNoneCs.transform,
    mediaNoneTranslate: mediaNoneCs.translate,
    scrollWidth: scrollHost.scrollWidth,
    fixedScrollWidth: document.getElementById('fixed-scroll').scrollWidth,
    absLenTx: new DOMMatrix(getComputedStyle(document.getElementById('abs-len')).transform).e,
    skew90Hit: document.elementFromPoint(290, 320)?.id ?? null,
    awningRect: rect(awning),
    composedRect: rect(composed),
    bareComposedRect: rect(bareComposed),
    composedMatrix: [m.a, m.b, m.c, m.d, m.e, m.f],
    awningBox: readBox('awning-box'),
    composedBox: readBox('composed-box'),
    singularHit: document.elementFromPoint(280, 240)?.id ?? null,
    rotSingularHit: document.elementFromPoint(100, 100)?.id ?? null,
    contentSkewY: document.getElementById('content-skew').getBoundingClientRect().y,
  };
  bare.remove();
  bareComposed.remove();
  bareGradPct.remove();
  bareSkew.remove();
  return out;
})()`;

function wasmAppName(dist) {
  const marker = JSON.parse(readFileSync(join(dist, '.exact-build.json'), 'utf8'));
  const entry = Object.keys(marker.inputs ?? {}).find((k) => k.startsWith('apps/'));
  return entry ? entry.split('/')[1] : 'caltrain';
}

const { unavailable } = chromium();

for (const [runtime, webDist] of Object.entries({ JS: true, wasm: process.env.EXACT_WEB_DIST })) {
  const check = unavailable
    ? need('chrome', unavailable)
    : need('fixture', webDist ? null : 'no wasm web dist: name one with EXACT_WEB_DIST');

  check(
    `${runtime}: box 2D transform matches bare div, kernel box_transform, frame() and parallelogram hits`,
    async () => {
      const dir = mkdtempSync(resolve(tmpdir(), 'exact-box-transform-'));
      let server;
      let session;
      try {
        const src = join(dir, 'app.contract');
        const plan = join(dir, 'app.plan');
        writeFileSync(src, APP);
        // Compile before writing app.json so the plan carries no app_id and can
        // reload into any wasm fixture (caltrain in the hourly lane, svg-gallery locally).
        await compilePlan(src, plan);

        let options;
        let jsDist;
        const appEnv = { ...process.env, EXACT_APP_DIR: dir };
        if (runtime === 'JS') {
          writeFileSync(
            join(dir, 'app.json'),
            JSON.stringify({
              name: 'Box transform',
              app: { id: 'com.example.box-transform', name: 'Box transform' },
              host: { web: {} },
            }),
          );
          jsDist = join(dir, 'dist');
          const built = await run(
            [process.execPath, 'host/web/build.mjs', '--render', 'none'],
            { ...appEnv, EXACT_WEB_DIST: jsDist },
          );
          expect(built.code, built.stdout + built.stderr).toBe(0);
          server = createServer((req, res) => serveBuildTree(jsDist, req, res));
          await new Promise((ok) => server.listen(0, '127.0.0.1', ok));
          options = { app: 'svg-gallery', url: `http://127.0.0.1:${server.address().port}/` };
        } else {
          const dist = resolve(webDist);
          options = { app: wasmAppName(dist), plan, webDist: dist };
        }

        session = await open({ host: 'web', browser: 'chrome', size: '480x480', ...options });
        await session.tap('measure');
        await session.clock('settle');

        const result = await session.carrier.evaluate(INSPECT_EXPR);
        expect(result.awningTransform).toBe(result.bareTransform);
        expect(result.composedTransform).toBe(result.bareComposedTransform);
        expect(result.gradPctTransform).toBe(result.bareGradPctTransform);
        expect(result.mediaSkewTransform).toBe(result.bareSkewTransform);
        expect(result.mediaSkewTranslate).toBe('none');
        expect(result.mediaNoneTransform).toBe('none');
        expect(result.mediaNoneTranslate).toBe('none');
        expect(result.scrollWidth).toBe(200);
        expect(result.fixedScrollWidth).toBe(200);
        expect(Math.abs(result.absLenTx - 96)).toBeLessThan(0.01);
        expect(result.skew90Hit).toBe('skew90');
        expect(result.singularHit).not.toBe('singular');
        expect(result.rotSingularHit).not.toBe('rot-singular');
        expect(Math.abs(result.contentSkewY - 180)).toBeLessThan(0.01);

        // Web composed matrix equals kernel `box_transform` for all four set.
        for (let i = 0; i < 6; i++) {
          expect(Math.abs(result.composedMatrix[i] - KERNEL_COMPOSED[i])).toBeLessThan(1e-4);
        }

        // `frame()` equals `getBoundingClientRect()` and kernel bounds within 0.01 px.
        const expectedAwning = mappedBounds(20, 30, 100, 40, KERNEL_AWNING);
        const expectedComposed = mappedBounds(60, 100, 100, 40, KERNEL_COMPOSED);
        for (let i = 0; i < 4; i++) {
          expect(Math.abs(result.awningBox[i] - result.awningRect[i])).toBeLessThan(0.01);
          expect(Math.abs(result.awningRect[i] - expectedAwning[i])).toBeLessThan(0.01);
          expect(Math.abs(result.composedBox[i] - result.composedRect[i])).toBeLessThan(0.01);
          expect(Math.abs(result.composedRect[i] - expectedComposed[i])).toBeLessThan(0.01);
          expect(Math.abs(result.composedRect[i] - result.bareComposedRect[i])).toBeLessThan(0.01);
        }

        // Dynamic literal choice with uppercase units resolves to the same computed transform.
        await session.tap('toggle');
        const dynamicTransform = await session.carrier.evaluate(
          `getComputedStyle(document.getElementById('dynamic')).transform`,
        );
        expect(dynamicTransform).toBe(result.bareTransform);

        // Parallelogram hit test: (68, 290) is inside the sheared bottom-left corner;
        // (88, 230) and (175, 290) are inside its bounding box but outside the sheared edges.
        await session.tap('stage', { at: [68, 290] });
        await session.tap('stage', { at: [88, 230] });
        await session.tap('stage', { at: [175, 290] });
        expect((await session.state()).slots.hits).toBe(1);
        await session.close();
        session = null;

        // End-to-end CLI drive via `bun scripts/agent.mjs web`.
        if (runtime === 'JS') {
          const drive = await run(
            [
              process.execPath,
              'scripts/agent.mjs',
              'web',
              'tap stage at 68 290',
              'tap stage at 88 230',
              'tap stage at 175 290',
              'state',
            ],
            { ...process.env, EXACT_APP_DIR: dir, EXACT_WEB_DIST: jsDist },
          );
          expect(drive.code, drive.stdout + drive.stderr).toBe(0);
          expect(drive.stdout).toContain('"hits":1');
        }
      } finally {
        await session?.close();
        server?.close();
        rmSync(dir, { recursive: true, force: true });
      }
    },
    120_000,
  );
}
