import { afterEach, beforeEach, expect, test } from 'bun:test';

const saved = {};
const keys = ['exact', 'location', 'fetch', 'ImageDecoder', 'innerHeight', 'innerWidth'];

function makeImg(src) {
  return {
    src,
    dataset: {},
    isConnected: true,
    complete: true,
    getBoundingClientRect: () => ({ width: 64, height: 64, top: 0, left: 0, bottom: 64, right: 64 }),
    decode: async () => {},
  };
}

beforeEach(() => {
  for (const k of keys) saved[k] = globalThis[k];
  saved.consoleError = console.error;
  globalThis.exact = {};
  globalThis.location = { href: 'http://127.0.0.1:59212/' , origin: 'http://127.0.0.1:59212' };
  globalThis.innerWidth = 800;
  globalThis.innerHeight = 600;
  globalThis.ImageDecoder = class {
    tracks = { ready: Promise.resolve(), selectedTrack: { animated: false, frameCount: 1 } };
    close() {}
  };
});

afterEach(() => {
  for (const k of keys) {
    if (saved[k] === undefined) delete globalThis[k];
    else globalThis[k] = saved[k];
  }
  console.error = saved.consoleError;
});

test('cross-origin webp/gif without CORS probes once per origin and logs no console.error or signed URL (#2900)', async () => {
  await import(`../image-glue.js?v=${Date.now()}-${Math.random()}`);
  const fetched = [], errors = [];
  console.error = (...args) => errors.push(args.join(' '));
  globalThis.fetch = async (url) => {
    fetched.push(url);
    throw new TypeError('Failed to fetch');
  };
  const imgs = [
    makeImg('http://127.0.0.1:8791/covers/a.webp?sig=secret-1'),
    makeImg('http://127.0.0.1:8791/covers/b.webp?sig=secret-2'),
    makeImg('http://127.0.0.1:8791/covers/c.gif?sig=secret-3'),
  ];
  const root = { querySelectorAll: () => imgs };
  const holder = globalThis.exact.holdImages({ root, now: () => 0 });
  holder.seek();
  await holder.ready();

  expect(fetched).toEqual(['http://127.0.0.1:8791/covers/a.webp?sig=secret-1']);
  expect(errors).toEqual([]);
  expect(imgs.map((i) => i.src)).toEqual([
    'http://127.0.0.1:8791/covers/a.webp?sig=secret-1',
    'http://127.0.0.1:8791/covers/b.webp?sig=secret-2',
    'http://127.0.0.1:8791/covers/c.gif?sig=secret-3',
  ]);
});

test('cross-origin webp with CORS proceeds for all images on the origin and decode errors strip signed queries', async () => {
  await import(`../image-glue.js?v=${Date.now()}-${Math.random()}`);
  const fetched = [], errors = [];
  console.error = (...args) => errors.push(args.join(' '));
  globalThis.fetch = async (url) => {
    fetched.push(url);
    return { ok: true, arrayBuffer: async () => new ArrayBuffer(8) };
  };
  const imgs = [
    makeImg('http://127.0.0.1:8792/a.webp?sig=ok-1'),
    makeImg('http://127.0.0.1:8792/b.webp?sig=ok-2'),
  ];
  const root = { querySelectorAll: () => imgs };
  const holder = globalThis.exact.holdImages({ root, now: () => 0 });
  holder.seek();
  await holder.ready();

  expect(fetched.length).toBe(2);
  expect(errors).toEqual([]);

  // Same-origin decode failure logs origin + pathname only, never signed query parameters.
  globalThis.ImageDecoder = class {
    constructor() { throw new Error('corrupt webp'); }
  };
  imgs.push(makeImg('http://127.0.0.1:59212/broken.webp?token=topsecret#frag'));
  holder.seek();
  await holder.ready();
  expect(errors.length).toBe(1);
  expect(errors[0]).toContain('http://127.0.0.1:59212/broken.webp');
  expect(errors[0]).not.toContain('topsecret');
  expect(errors[0]).not.toContain('#frag');
});
