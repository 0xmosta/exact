// The AppDrop origin adapter: the URL app.json's "appdrop" resolves to, and
// the signed requests a publish sends. A local stand-in records them; the
// real server is expo/appdrop's web/worker/exactUpdates.ts.
import { afterAll, expect, test } from 'bun:test';
import { createPublicKey, generateKeyPairSync, sign, verify } from 'node:crypto';
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { readManifest } from './app.mjs';
import { namePlatform } from './app-shells.mjs';
import { loadSigner } from './deploy-signing.mjs';
import { AppDropOrigin, HttpsOrigin, DirectoryOrigin, appdropOrigin, channelOrigin, openOrigin, sha256, webRootPath } from './origin.mjs';

const SHELF = '/dF36/m50wjVH0iDogmQB4FTDF6bx+qwAyD0seHMV70=';
const manifest = (channels) => ({ deploy: { channels, signing: { key: 'shelf', keys: { shelf: SHELF } } } });

function signer() {
  const { privateKey, publicKey } = generateKeyPairSync('ed25519');
  return {
    keyId: 'test',
    publicKey: publicKey.export({ type: 'spki', format: 'der' }).subarray(-32).toString('base64'),
    signBytes: (bytes) => sign(null, bytes, privateKey),
  };
}

const requests = [];
let head = null;
const server = Bun.serve({
  port: 0,
  async fetch(request) {
    const body = Buffer.from(await request.arrayBuffer());
    requests.push({ method: request.method, path: new URL(request.url).pathname, headers: request.headers, body });
    if (request.method === 'GET' && request.url.endsWith('/exact.json')) return head ? new Response(head, { headers: { etag: '"h1"' } }) : new Response('', { status: 404 });
    if (request.method === 'GET') return Response.json({ names: ['a', 'b'] });
    if (request.headers.get('if-match') && request.headers.get('if-match') !== '"h1"') return Response.json({ error: 'The head changed since it was read' }, { status: 412 });
    return Response.json({ written: true });
  },
});
afterAll(() => server.stop());

test('"appdrop" is AppDrop\'s origin for the signing key, as the build bakes it', () => {
  // The same key id bake/src/compat_signing_tests.rs expects.
  expect(appdropOrigin(manifest({}))).toBe('https://appdrop.app/u/832cad2da443ed7c9e8948f16e5b137d');
  expect(channelOrigin(manifest({ dogfood: 'appdrop' }), 'dogfood')).toBe('https://appdrop.app/u/832cad2da443ed7c9e8948f16e5b137d');
  expect(channelOrigin(manifest({ dogfood: '/srv/origin' }), 'dogfood')).toBe('/srv/origin');
  expect(() => appdropOrigin({ deploy: {} })).toThrow('deploy.signing.keys');
  expect(openOrigin('https://appdrop.app/u/832cad2da443ed7c9e8948f16e5b137d')).toBeInstanceOf(AppDropOrigin);
  expect(openOrigin('https://example.com/updates')).not.toBeInstanceOf(AppDropOrigin);
  const previous = process.env.EXACT_APPDROP_ORIGIN;
  try {
    process.env.EXACT_APPDROP_ORIGIN = 'http://127.0.0.1:4321/';
    expect(appdropOrigin(manifest({}))).toBe('http://127.0.0.1:4321/u/832cad2da443ed7c9e8948f16e5b137d');
  } finally {
    if (previous === undefined) delete process.env.EXACT_APPDROP_ORIGIN;
    else process.env.EXACT_APPDROP_ORIGIN = previous;
  }
}, 600_000);

test('"appdrop" refuses composite, mixed, and malformed key tables via exact-update', () => {
  const composite = `MLDSA65-Ed25519-SHA512:${Buffer.alloc(1984, 0x11).toString('base64')}`;
  for (const signing of [
    { key: 'c1', keys: { c1: composite } },
    { keys: { c1: composite } },
    { keys: { c1: composite, c2: composite } },
  ]) {
    const m = { deploy: { channels: { dogfood: 'appdrop' }, signing } };
    expect(() => appdropOrigin(m)).toThrow('the origin "appdrop" takes an Ed25519 key; MLDSA65-Ed25519-SHA512 trust roots are not supported by AppDrop (LLP 1026 D11)');
    expect(() => channelOrigin(m, 'dogfood')).toThrow(/Ed25519/);
  }
  // Mixed tables (either key kind first) name every ID, kind, and the cohort-move guidance.
  const mixedEdFirst = { deploy: { channels: { dogfood: 'appdrop' }, signing: { key: 'a', keys: { a: SHELF, b: composite } } } };
  const mixedEdPattern = /deploy\.signing\.keys holds keys of two kinds: "a" is Ed25519, "b" is MLDSA65-Ed25519-SHA512\. A binary trusts one kind \(LLP 1026 D11\)\. To move to the composite, keep only its keys/;
  expect(() => appdropOrigin(mixedEdFirst)).toThrow(mixedEdPattern);
  expect(() => channelOrigin(mixedEdFirst, 'dogfood')).toThrow(mixedEdPattern);
  const mixedCompFirst = { deploy: { channels: { dogfood: 'appdrop' }, signing: { key: 'b', keys: { a: composite, b: SHELF } } } };
  const mixedCompPattern = /deploy\.signing\.keys holds keys of two kinds: "a" is MLDSA65-Ed25519-SHA512, "b" is Ed25519\. A binary trusts one kind \(LLP 1026 D11\)\. To move to the composite, keep only its keys/;
  expect(() => appdropOrigin(mixedCompFirst)).toThrow(mixedCompPattern);
  expect(() => channelOrigin(mixedCompFirst, 'dogfood')).toThrow(mixedCompPattern);
  // Explicit AppDrop URLs validate the complete manifest key table identically to `"appdrop"`.
  const explicitUrl = 'https://appdrop.app/u/832cad2da443ed7c9e8948f16e5b137d';
  const mixedExplicit = { deploy: { channels: { dogfood: explicitUrl }, signing: { key: 'a', keys: { a: SHELF, b: composite } } } };
  expect(() => channelOrigin(mixedExplicit, 'dogfood')).toThrow(mixedEdPattern);
  const compExplicit = { deploy: { channels: { dogfood: explicitUrl }, signing: { key: 'c1', keys: { c1: composite } } } };
  expect(() => channelOrigin(compExplicit, 'dogfood')).toThrow(/Ed25519/);
  expect(channelOrigin({ deploy: { channels: { dogfood: explicitUrl }, signing: { keys: { a: SHELF, b: SHELF } } } }, 'dogfood'))
    .toBe(explicitUrl);
  // A malformed sibling key refuses the whole table instead of returning a URL for the selected key.
  expect(() => appdropOrigin({ deploy: { signing: { key: 'a', keys: { a: SHELF, b: 'unknown:AAAA' } } } }))
    .toThrow('unsupported algorithm "unknown"');
  for (const [bad, pattern] of [
    [`ml-dsa-87:${SHELF}`, /unsupported algorithm "ml-dsa-87"/],
    [`ed25519:${SHELF}`, /unsupported algorithm "ed25519"/],
    ['AAAA', /3 bytes/],
    ['AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAR=', /canonical base64/],
  ]) {
    expect(() => appdropOrigin({ deploy: { signing: { key: 'k', keys: { k: bad } } } })).toThrow(pattern);
  }
  const origin = new AppDropOrigin(explicitUrl);
  expect(() => origin.useSigner({ keyId: 'c1', publicKey: composite, signBytes: () => Buffer.alloc(64) })).toThrow(/Ed25519/);
  expect(() => origin.useSigner({ keyId: 'c1', publicKey: 'unknown:AAAA', signBytes: () => Buffer.alloc(64) })).toThrow(/unsupported algorithm "unknown"/);
  expect(() => origin.useSigner({ keyId: 'a', publicKey: SHELF, signing: mixedExplicit.deploy.signing, signBytes: () => Buffer.alloc(64) }))
    .toThrow(mixedEdPattern);
  expect(() => origin.useSigner({ keyId: 'a', publicKey: SHELF, signBytes: () => Buffer.alloc(64) }, mixedExplicit))
    .toThrow(mixedEdPattern);
  // End-to-end: loadSigner carries the manifest's signing table into AppDropOrigin.useSigner.
  const keysDir = mkdtempSync(join(tmpdir(), 'exact-appdrop-mixed-'));
  try {
    const { privateKey, publicKey } = generateKeyPairSync('ed25519');
    const pub = publicKey.export({ type: 'spki', format: 'der' }).subarray(-32).toString('base64');
    const id = sha256(Buffer.from(pub, 'base64')).slice(0, 32);
    writeFileSync(join(keysDir, 'a.pem'), privateKey.export({ type: 'pkcs8', format: 'pem' }), { mode: 0o600 });
    const app = { dir: keysDir, manifest: { deploy: { signing: { key: 'a', keys: { a: pub, b: composite } } } } };
    const loaded = loadSigner(app, keysDir);
    expect(() => openOrigin(`https://appdrop.app/u/${id}`).useSigner(loaded)).toThrow(mixedEdPattern);
  } finally {
    rmSync(keysDir, { recursive: true, force: true });
  }
}, 600_000);

test('repeated manifest keys fail before JS rewrites or resolves AppDrop, and large key tables stay bounded', () => {
  const composite = `MLDSA65-Ed25519-SHA512:${Buffer.alloc(1984, 0x11).toString('base64')}`;
  const dir = mkdtempSync(join(tmpdir(), 'exact-appdrop-dup-'));
  try {
    const raw = `{"name":"Dup","app":{"id":"com.example.dup","name":"Dup"},"deploy":{"store":{"linux":"A"},"channels":{"dogfood":"appdrop"},"signing":{"key":"k","keys":{"k":"${composite}","k":"${SHELF}"}}}}`;
    writeFileSync(join(dir, 'app.json'), raw);
    expect(() => readManifest(dir, 'dup')).toThrow('the member name "k" repeats');
    expect(() => namePlatform(dir, 'linux')).toThrow('the member name "k" repeats');
    expect(readFileSync(join(dir, 'app.json'), 'utf8')).toBe(raw);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }

  // A mixed table whose Rust refusal exceeds 64 KiB preserves the complete diagnostic without ENOBUFS.
  const largeMixed = { c: composite };
  for (let i = 0; i < 3500; i++) largeMixed[`ed_${String(i).padStart(4, '0')}`] = SHELF;
  let mixedError = null;
  try { appdropOrigin({ deploy: { signing: { key: 'ed_0000', keys: largeMixed } } }); }
  catch (error) { mixedError = error; }
  expect(mixedError).not.toBeNull();
  expect(mixedError.message.length).toBeGreaterThan(64 << 10);
  expect(mixedError.message).toContain('"c" is MLDSA65-Ed25519-SHA512');
  expect(mixedError.message).toContain('"ed_3499" is Ed25519');
  expect(mixedError.message).toContain('To move to the composite, keep only its keys');

  // Valid large Ed25519 tables — both many entries (> 1 MiB) and > 64 MiB total — resolve via length framing.
  const largeEd = {};
  for (let i = 0; i < 20_000; i++) largeEd[`k${i}`] = SHELF;
  const over64MiB = { release: SHELF };
  const wideId = 'k'.repeat(65_536);
  for (let i = 0; i < 1030; i++) over64MiB[`${wideId}${i}`] = SHELF;
  const previous = process.env.EXACT_APPDROP_ORIGIN;
  try {
    delete process.env.EXACT_APPDROP_ORIGIN;
    expect(appdropOrigin({ deploy: { signing: { key: 'k0', keys: largeEd } } }))
      .toBe('https://appdrop.app/u/832cad2da443ed7c9e8948f16e5b137d');
    expect(appdropOrigin({ deploy: { signing: { key: 'release', keys: over64MiB } } }))
      .toBe('https://appdrop.app/u/832cad2da443ed7c9e8948f16e5b137d');
  } finally {
    if (previous === undefined) delete process.env.EXACT_APPDROP_ORIGIN;
    else process.env.EXACT_APPDROP_ORIGIN = previous;
  }
}, 600_000);

test('an AppDrop origin refuses a signer whose key it is not named after', () => {
  const origin = new AppDropOrigin('https://appdrop.app/u/832cad2da443ed7c9e8948f16e5b137d');
  expect(() => origin.useSigner(signer())).toThrow('belongs to another update key');
}, 600_000);

test('every write is signed over its path and body, and the head is put If-Match what was read', async () => {
  const key = signer();
  const keyId = sha256(Buffer.from(key.publicKey, 'base64')).slice(0, 32);
  const origin = new AppDropOrigin(`http://127.0.0.1:${server.port}/u/${keyId}`).useSigner(key);
  const blob = Buffer.from('plan');
  expect(await origin.put(`.exact/blobs/${sha256(blob)}`, blob)).toBe('written');
  const put = requests.at(-1);
  const message = Buffer.from(`appdrop-exact-put\n${keyId}\n.exact/blobs/${sha256(blob)}\n${sha256(blob)}`);
  const publicKey = createPublicKey({ key: Buffer.concat([Buffer.from('302a300506032b6570032100', 'hex'), Buffer.from(key.publicKey, 'base64')]), format: 'der', type: 'spki' });
  expect(verify(null, message, publicKey, Buffer.from(put.headers.get('x-exact-signature'), 'base64'))).toBe(true);

  expect(await origin.list('.exact/dogfood')).toEqual(['a', 'b']);
  expect(requests.at(-1).path).toBe(`/u/${keyId}/.exact/dogfood/`);

  const stream = { channel: 'dogfood', compatibilityId: 'c' };
  await origin.putHead(stream, Buffer.from('{"seq":1}'), { previousDigest: null });
  expect(requests.at(-1).headers.get('if-none-match')).toBe('*');
  head = '{"seq":1}';
  await origin.putHead(stream, Buffer.from('{"seq":2}'), { previousDigest: sha256(Buffer.from(head)) });
  expect(requests.at(-1).headers.get('if-match')).toBe('"h1"');
  await expect(origin.putHead(stream, Buffer.from('{"seq":3}'), { previousDigest: sha256(Buffer.from('other')) })).rejects.toThrow('changed since it was read');
}, 600_000);

test('publisher refuses redirects for reads and signed writes and caps streamed heads', async () => {
  const seen = [];
  const fixture = Bun.serve({ port: 0, fetch(request) {
    const path = new URL(request.url).pathname;
    seen.push([request.method, path]);
    if (path.includes('/large/')) return new Response(new ReadableStream({
      start(controller) { controller.enqueue(new Uint8Array((64 << 10) + 1)); controller.close(); },
    }));
    if (path.includes('/direct/')) return Response.json({ exact: 1 });
    if (path === `/${webRootPath}`) return new Response(new Uint8Array((64 << 10) + 1));
    return new Response(null, { status: 307, headers: { location: '/must-not-follow' } });
  } });
  try {
    const base = `http://127.0.0.1:${fixture.port}`;
    await expect(new HttpsOrigin(base).get('exact.json')).rejects.toThrow();
    const key = signer();
    const keyId = sha256(Buffer.from(key.publicKey, 'base64')).slice(0, 32);
    const origin = new AppDropOrigin(`${base}/u/${keyId}`).useSigner(key);
    await expect(origin.putHead({ channel: 'prod', compatibilityId: 'c' }, Buffer.from('{}'))).rejects.toThrow();
    await expect(origin.list('.exact/prod')).rejects.toThrow();
    expect(seen.some(([, path]) => path === '/must-not-follow')).toBe(false);
    await expect(new HttpsOrigin(base).get('large/exact.json')).rejects.toThrow('exceeds');
    expect(JSON.parse(await new HttpsOrigin(base).get('direct/exact.json'))).toEqual({ exact: 1 });
    // The web root's pointer lists every file of the root, so it is not held to a head's bound.
    expect((await new HttpsOrigin(base).get(webRootPath)).length).toBe((64 << 10) + 1);
  } finally { fixture.stop(true); }
}, 600_000);

test('directory puts refuse case variants of guarded heads before calling the tool', async () => {
  const origin = new DirectoryOrigin('/unused');
  let called = false;
  origin.operation = () => { called = true; throw Error('unexpected tool call'); };
  for (const name of ['Exact.json', 'EXACT.JSON', '.Lock', '.LOCK']) {
    await expect(origin.put(`.EXACT/prod/id/${name}`, Buffer.from('{}'))).rejects.toThrow('stream lock');
  }
  expect(called).toBe(false);
});
