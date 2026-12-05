import { test, expect } from 'bun:test';
import { createHash } from 'node:crypto';
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { resolve } from 'node:path';
import { spawnSync } from 'node:child_process';
import { deflateSync } from 'node:zlib';
import { pngPixels, pngBytes, resizePixels, bitmapPixels } from './image.mjs';
import { appleCommand } from './toolchain.mjs';
import { encodePng } from '../../scripts/png.mjs';

test('the portable SVG catalog rasterizer preserves viewport, colours and alpha', () => {
  const dir = mkdtempSync(resolve(tmpdir(), 'exact-svg-raster-'));
  try {
    const source = resolve(dir, 'two.svg'), output = resolve(dir, 'two.png');
    writeFileSync(source, '<svg xmlns="http://www.w3.org/2000/svg" width="40" height="20" viewBox="10 20 40 20"><path fill="#ff0000" d="M10 20h20v20H10Z"/><path fill="#0000ff" opacity=".5" d="M30 20h20v20H30Z"/></svg>');
    const result = spawnSync(process.execPath, [resolve(import.meta.dir, 'image.mjs'), '-s', 'format', 'png', '-Z', '192', source, '--out', output], { encoding: 'utf8', timeout: 30_000 });
    expect(result.status, result.stderr).toBe(0);
    const image = pngPixels(readFileSync(output));
    expect([image.width, image.height]).toEqual([192, 96]);
    const sample = x => [...image.data.subarray((192 * 20 + x) * 4, (192 * 20 + x) * 4 + 4)];
    expect(sample(40)).toEqual([255, 0, 0, 255]);
    expect(sample(140)).toEqual([0, 0, 255, 128]);
  } finally { rmSync(dir, { recursive: true, force: true }); }
});

// PngSuite: https://github.com/nothings/stb/tree/master/tests/pngsuite
// Golden RGBA bytes use stbi_load_16, scaled to eight bits with nearest rounding.
const references = {
  "0g01": "661985e83f94a569510ded43e65edb11f4ced1121c611209f7abe9a9c40c71a8",
  "0g02": "166bd68377b119b5e93e73ef554e35de7471bdd2fc3bc2070f0f7bd5be82ae97",
  "0g04": "b05a4bc8e7079c8aa0e491086ccb156dd4bdbc67e57bb8c9d803d7e75778da9e",
  "0g08": "982faa277e83f73ca15b491e67eb41fa25526418ed23e057a9986c4f620eb158",
  "0g16": "f17fa71e5e62a73b92827381f39e2702752ced03372d568b853ae1914b9dd047",
  "2c08": "23a53c674ec50d5a5eb9c3f679b6b19ba5304ae99dff76801bec4939e0f0c99e",
  "2c16": "a9dff6085fe81eea37100681e299a0504206137521dc59d592d87fa73b18c917",
  "3p01": "614996feb597f62b913614a57be5ce64eea97efc57cd55bbba535d2f61716833",
  "3p02": "a383497791948d8b7ae8f9158fb7b4e9fead4693814ee758a97bc426dc9a27cf",
  "3p04": "a7abc212cf1a44c85df377773f3722dc118f0c4159df89fdac2dfe6911abe378",
  "3p08": "b1c3302eceae6738c36edafa98c8054824d9440f3ba53a3f17cc81d29acc32cc",
  "4a08": "76b94a71d3c183a362c2cf6a46ebb50adc9d3a25a89bc0afc46fda6dbb002509",
  "4a16": "e071c0ea344f34b0070c2402329ec5f165c33566b082440aa8268ac69fa86e6d",
  "6a08": "2eb6a2cb3166e9c188add371157e9f81caa18fdf34d218844ed930b53b7431d2",
  "6a16": "3daad02ebc3eb86835c0acee955564e7fd62d2a9f37dd6230632f7655f8f8c1b"
};
test('PNG palettes, grayscale, RGB, alpha, sample depths and Adam7 match independent reference pixels', () => {
  for (const [format, hash] of Object.entries(references)) for (const layout of ['basn', 'basi']) {
    const bytes = readFileSync(new URL(`../../scripts/fixtures/pngsuite/${layout}${format}.png`, import.meta.url));
    const image = pngPixels(bytes);
    expect([image.width, image.height, image.depth]).toEqual([32, 32, Number(format.slice(2))]);
    expect(createHash('sha256').update(image.data).digest('hex'), layout + format).toBe(hash);
  }
  const png = encodePng({ width: 1, height: 1, data: Buffer.from([100, 200, 50, 128]) });
  const untinted = bitmapPixels(pngPixels(png));
  expect(untinted.pixels.subarray(0, 4)).toEqual(Buffer.from([25, 100, 50, 128]));
  expect(untinted.opaque).toBeUndefined();
  const tintedColor = bitmapPixels(pngPixels(png), { monochrome: true });
  expect([tintedColor.format, tintedColor.opaque]).toEqual([undefined, false]);
  expect(bitmapPixels({ width: 1, height: 1, data: Buffer.from([100, 200, 50, 255]), space: 1 }, { monochrome: true }).opaque).toBe(true);
  const gray = bitmapPixels({ width: 2, height: 1, data: Buffer.from([200, 200, 200, 128, 255, 0, 0, 0]), space: 1 }, { monochrome: true });
  expect([gray.format, gray.space, gray.stride, gray.opaque, ...gray.pixels.subarray(0, 4)]).toEqual([0x47413820, 2, 16, false, 100, 128, 0, 0]);
  expect(bitmapPixels({ width: 2, height: 1, data: Buffer.from([200, 200, 200, 255, 10, 10, 10, 255]), space: 1 }, { monochrome: true }).opaque).toBe(true);
  expect(bitmapPixels({ width: 2, height: 1, data: Buffer.from([200, 200, 200, 255, 10, 10, 10, 254]), space: 1 }, { monochrome: true }).opaque).toBe(false);
  const premulGray = bitmapPixels({ width: 1, height: 1, data: Buffer.from([128, 129, 128, 1]), space: 1 }, { monochrome: true });
  expect([premulGray.format, premulGray.space, premulGray.opaque, ...premulGray.pixels.subarray(0, 2)]).toEqual([0x47413820, 2, false, 1, 1]);
  expect(bitmapPixels({ width: 1, height: 1, data: Buffer.from([127, 128, 127, 1]), space: 1 }, { monochrome: true }).format).toBeUndefined();
  expect(() => bitmapPixels({ width: 1, height: 1, depth: 16, data: Buffer.from([128, 128, 128, 255]), space: 1 }, { monochrome: true, file: 'tinted.png' }))
    .toThrow(/16-bit tinted icon tinted\.png.*8 bits/);
  expect(() => bitmapPixels({ width: 1, height: 1, data: Buffer.from([128, 128, 128, 255]), space: 5 }, { monochrome: true })).toThrow('extended linear srgb');
  expect(() => bitmapPixels({ width: 1, height: 1, data: Buffer.from([255, 0, 0, 255]), space: 3 }, { monochrome: true })).toThrow('display-p3');
  expect(() => pngPixels(png.subarray(0, -1))).toThrow('truncated');
  const broken = Buffer.from(png); broken[44] ^= 1;
  expect(() => pngPixels(broken)).toThrow('checksum');
});

test('effective cHRM primaries and 16-bit tinted headers are validated before encoding', () => {
  const crcTable = Uint32Array.from({ length: 256 }, (_, n) => { for (let i = 0; i < 8; i++) n = n & 1 ? 0xedb88320 ^ (n >>> 1) : n >>> 1; return n >>> 0; });
  const crc32 = bytes => { let n = 0xffffffff; for (const b of bytes) n = crcTable[(n ^ b) & 255] ^ (n >>> 8); return (n ^ 0xffffffff) >>> 0; };
  const chunk = (name, data) => {
    const out = Buffer.alloc(12 + data.length);
    out.writeUInt32BE(data.length, 0); out.write(name, 4, 'ascii'); data.copy(out, 8);
    out.writeUInt32BE(crc32(out.subarray(4, 8 + data.length)), 8 + data.length);
    return out;
  };
  const u32s = arr => { const b = Buffer.alloc(arr.length * 4); arr.forEach((v, i) => b.writeUInt32BE(v, i * 4)); return b; };
  const p3Chrm = u32s([31270, 32900, 68000, 32000, 26500, 69000, 15000, 6000]);
  const srgbChrm = u32s([31271, 32902, 64000, 33000, 30000, 60000, 15000, 6000]);
  const bt2020Chrm = u32s([31270, 32900, 70800, 29200, 17000, 79700, 13100, 4600]);
  const base = encodePng({ width: 2, height: 2, data: Buffer.alloc(16).fill(Buffer.from([255, 0, 0, 255])) });
  const withChunks = extra => Buffer.concat([base.subarray(0, 33), ...extra, base.subarray(33)]);

  // Effective P3 and BT.2020 cHRM chromaticities survive decode/resize/encode and are refused for tinted icons by filename.
  const p3Img = pngPixels(withChunks([chunk('gAMA', u32s([45455])), chunk('cHRM', p3Chrm)]));
  expect(p3Img.chrm).toEqual(p3Chrm);
  expect(p3Img.gamma).toBe(45455);
  const p3Resized = pngPixels(pngBytes(resizePixels(p3Img, 4, 4)));
  expect(p3Resized.chrm).toEqual(p3Chrm);
  expect(p3Resized.gamma).toBe(45455);
  expect(() => bitmapPixels(p3Img, { monochrome: true, file: 'p3-chrm.png' })).toThrow(/display-p3 primaries in p3-chrm\.png/);
  const bt2020Img = pngPixels(withChunks([chunk('gAMA', u32s([45455])), chunk('cHRM', bt2020Chrm)]));
  expect(() => bitmapPixels(bt2020Img, { monochrome: true, file: 'bt2020.png' })).toThrow(/cHRM primaries in bt2020\.png/);
  expect(() => pngPixels(withChunks([chunk('cHRM', Buffer.alloc(16))]))).toThrow('invalid PNG: cHRM');

  // sRGB cHRM and higher-precedence sRGB chunk overriding P3 cHRM are accepted for tinted icons.
  const srgbChrmImg = pngPixels(withChunks([chunk('gAMA', u32s([45455])), chunk('cHRM', srgbChrm)]));
  expect(bitmapPixels(srgbChrmImg, { monochrome: true, file: 'srgb-chrm.png' }).space).toBe(1);
  const srgbOverride = pngPixels(withChunks([chunk('sRGB', Buffer.from([0])), chunk('gAMA', u32s([45455])), chunk('cHRM', p3Chrm)]));
  expect(srgbOverride.chrm).toBeUndefined();
  expect(bitmapPixels(srgbOverride, { monochrome: true, file: 'srgb-override.png' }).space).toBe(1);

  // sRGB cICP alongside P3 cHRM + gAMA=45455 keeps cHRM and gAMA through resize + re-encode, so tinted refusal stays consistent.
  const cicpP3 = pngPixels(withChunks([chunk('cICP', Buffer.from([1, 13, 0, 1])), chunk('gAMA', u32s([45455])), chunk('cHRM', p3Chrm)]));
  expect(() => bitmapPixels(cicpP3, { monochrome: true, file: 'cicp-p3.png' })).toThrow(/display-p3 primaries in cicp-p3\.png/);
  const cicpP3Resized = pngPixels(pngBytes(resizePixels(cicpP3, 4, 4)));
  expect(cicpP3Resized.cicp).toEqual(Buffer.from([1, 13, 0, 1]));
  expect(cicpP3Resized.chrm).toEqual(p3Chrm);
  expect(cicpP3Resized.gamma).toBe(45455);
  expect(() => bitmapPixels(cicpP3Resized, { monochrome: true, file: 'cicp-p3.png' })).toThrow(/display-p3 primaries in cicp-p3\.png/);
  const cicpOnly = pngPixels(pngBytes(resizePixels(pngPixels(withChunks([chunk('cICP', Buffer.from([1, 13, 0, 1]))])), 4, 4)));
  expect([cicpOnly.cicp, cicpOnly.chrm, cicpOnly.gamma, cicpOnly.space]).toEqual([Buffer.from([1, 13, 0, 1]), undefined, undefined, 1]);

  // 16-bit tinted PNGs with an unsupported Gray Gamma 2.2 ICC profile are refused as 16-bit before interpreting iCCP,
  // while corrupt 16-bit PNG framing still fails as an invalid PNG.
  const grayFixture = readFileSync(new URL('./tests/ExactKitTests/ColorFixtures/gray-gamma22.png', import.meta.url));
  let grayIccp;
  for (let o = 8; o < grayFixture.length;) {
    const len = grayFixture.readUInt32BE(o);
    if (grayFixture.toString('ascii', o + 4, o + 8) === 'iCCP') { grayIccp = grayFixture.subarray(o, o + 12 + len); break; }
    o += 12 + len;
  }
  const ihdr = Buffer.alloc(13);
  ihdr.writeUInt32BE(2, 0); ihdr.writeUInt32BE(2, 4); ihdr[8] = 16; ihdr[9] = 0;
  const raw = Buffer.alloc((1 + 4) * 2);
  const gray16Icc = Buffer.concat([Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]), chunk('IHDR', ihdr), grayIccp, chunk('IDAT', deflateSync(raw)), chunk('IEND', Buffer.alloc(0))]);
  expect(() => pngPixels(gray16Icc, { reject16Bit: 'tinted16.png' })).toThrow(/16-bit tinted icon tinted16\.png.*8 bits/);
  expect(() => pngPixels(gray16Icc.subarray(0, -1), { reject16Bit: 'tinted16.png' })).toThrow('invalid PNG');
});

test('resizing preserves constant colors and alpha without leaking hidden transparent colors', () => {
  const uniform = { width: 1, height: 1, data: Buffer.from([255, 0, 0, 128]) };
  const larger = resizePixels(uniform, 4, 3);
  for (let i = 0; i < larger.data.length; i += 4) expect(larger.data.subarray(i, i + 4)).toEqual(uniform.data);
  const edge = resizePixels({ width: 2, height: 1, data: Buffer.from([255, 0, 0, 255, 0, 0, 255, 0]) }, 8, 1);
  for (let i = 0; i < edge.data.length; i += 4) if (edge.data[i + 3]) expect([...edge.data.subarray(i, i + 3)]).toEqual([255, 0, 0]);
  expect(uniform.data).toEqual(Buffer.from([255, 0, 0, 128]));
  expect(() => resizePixels(uniform, 0, 1)).toThrow('dimensions');
});

test('UI Gallery’s Display P3 icon retains its color space and profile through resizing', () => {
  const original = pngPixels(readFileSync(new URL('../../apps/ui-gallery/assets/icon.png', import.meta.url)));
  expect(original.space).toBe(3); expect(original.profile.length).toBeGreaterThan(128);
  const resized = pngPixels(pngBytes(resizePixels(original, 120, 120)));
  expect([resized.width, resized.height, resized.space]).toEqual([120, 120, 3]);
  expect(resized.profile).toEqual(original.profile);
});

test('the portable image command implements square and proportional bundle-image resizing', () => {
  const dir = mkdtempSync(resolve(tmpdir(), 'exact-image-'));
  try {
    const source = resolve(dir, 'source.png'), target = resolve(dir, 'resized.png');
    writeFileSync(source, encodePng({ width: 2, height: 1, data: Buffer.from([255, 0, 0, 255, 255, 0, 0, 255]) }));
    for (const [args, dimensions] of [[['-z', '3', '3', source, '--out', target], [3, 3]], [['--resampleWidth', '4', source, '--out', target], [4, 2]]]) {
      const result = spawnSync(...appleCommand('sips', args, { encoding: 'utf8' }, 'linux'));
      expect(result.status, result.stderr).toBe(0);
      const image = pngPixels(readFileSync(target)); expect([image.width, image.height]).toEqual(dimensions);
      for (let i = 0; i < image.data.length; i += 4) expect([...image.data.subarray(i, i + 4)]).toEqual([255, 0, 0, 255]);
    }
  } finally { rmSync(dir, { recursive: true, force: true }); }
});
