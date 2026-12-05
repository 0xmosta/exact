import { test, expect } from 'bun:test';
import { spawnSync } from 'node:child_process';
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { createServer } from 'node:net';
import { join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import zlib from 'node:zlib';
import { createCookieJar, defaultPath, fetchWithJar, pathMatches } from './agent-test-cookies.mjs';
import { runTests, serverRequest } from './agent-test.mjs';
import { engineTests } from './coverage.mjs';

const engineTest = await engineTests(['chromium']);

const setCookieResponse = (...lines) => {
  const headers = new Headers();
  for (const line of lines) headers.append('set-cookie', line);
  return new Response(null, { headers });
};

test('cookie jar follows RFC 6265 §5.1.4-§5.4 and the three test-driver rules', () => {
  // Default path and path-match boundaries (RFC 6265 §5.1.4).
  expect(defaultPath('')).toBe('/');
  expect(defaultPath('/')).toBe('/');
  expect(defaultPath('/sign-in')).toBe('/');
  expect(defaultPath('/v1/auth/verify')).toBe('/v1/auth');
  expect(defaultPath('/v1/auth/')).toBe('/v1/auth');
  expect(pathMatches('/v1', '/v1')).toBe(true);
  expect(pathMatches('/v1/messages', '/v1')).toBe(true);
  expect(pathMatches('/v10/messages', '/v1')).toBe(false);
  expect(pathMatches('/v1/messages', '/')).toBe(true);
  expect(pathMatches('/v1', '/v1/')).toBe(false);

  // Wall-clock expiry, Max-Age precedence over Expires, replacement preserving order, path sorting.
  let clockMs = Date.UTC(2026, 11, 5, 12, 0, 0);
  const jar = createCookieJar({ now: () => clockMs });
  jar.store('http://127.0.0.1:8787/v1/auth/verify', setCookieResponse(
    'a=1; Path=/',
    'b=2; Path=/',
    'scoped=v1', // default path /v1/auth
    'no-equals',
    '=empty-name',
    'emptyval=; Path=/',
    'b64=abc==; Path=/; HttpOnly; SameSite=Strict',
  ));
  expect(jar.header('http://127.0.0.1:8787/v1/auth/me')).toBe('scoped=v1; a=1; b=2; emptyval=; b64=abc==');
  expect(jar.header('http://127.0.0.1:8787/v1/auth2/me')).toBe('a=1; b=2; emptyval=; b64=abc==');

  // Same-name replacement keeps original creation order; different path does not overwrite.
  jar.store('http://127.0.0.1:8787/', setCookieResponse('a=updated; Path=/', 'a=deep; Path=/v1/auth'));
  expect(jar.header('http://127.0.0.1:8787/v1/auth/me')).toBe('scoped=v1; a=deep; a=updated; b=2; emptyval=; b64=abc==');

  // Max-Age takes precedence over Expires in either order; invalid Max-Age/Expires are ignored.
  jar.store('http://127.0.0.1:8787/', setCookieResponse(
    'temp=1; Path=/; Max-Age=10; Expires=Thu, 01 Jan 1970 00:00:00 GMT',
    'gone=1; Path=/; Expires=Wed, 21 Oct 2099 07:28:00 GMT; Max-Age=0',
    'exp=1; Path=/; Expires=Sat, 05-Dec-26 12:00:05 GMT',
    'bad=1; Path=/; Max-Age=+5; Expires=30 Feb 2099 00:00:00 GMT',
  ));
  expect(jar.header('http://127.0.0.1:8787/')).toContain('temp=1');
  expect(jar.header('http://127.0.0.1:8787/')).not.toContain('gone=1');
  expect(jar.header('http://127.0.0.1:8787/')).toContain('exp=1');
  expect(jar.header('http://127.0.0.1:8787/')).toContain('bad=1');
  clockMs += 5_000;
  expect(jar.header('http://127.0.0.1:8787/')).not.toContain('exp=1');
  expect(jar.header('http://127.0.0.1:8787/')).toContain('temp=1');
  clockMs += 5_000;
  expect(jar.header('http://127.0.0.1:8787/')).not.toContain('temp=1');
  // Past Expires deletes an existing cookie (Unix epoch 0 is falsy and must still delete).
  jar.store('http://127.0.0.1:8787/', setCookieResponse('b=; Path=/; Expires=Thu, 01 Jan 1970 00:00:00 GMT'));
  expect(jar.header('http://127.0.0.1:8787/')).not.toContain('b=');

  // Origin scoping (port included; Domain never widens; unrelated Domain rejected).
  jar.store('https://api.example.test/', setCookieResponse(
    '__Host-s=ok; Path=/; HttpOnly; Secure',
    'widened=no; Path=/; Domain=example.test',
    'alien=no; Path=/; Domain=evil.test',
  ));
  expect(jar.header('https://api.example.test/x')).toBe('__Host-s=ok; widened=no');
  expect(jar.header('https://example.test/x')).toBe('');
  expect(jar.header('https://other.example.test/x')).toBe('');
  expect(jar.header('https://api.example.test:8443/x')).toBe('');
  expect(jar.header('http://api.example.test/x')).toBe('');

  // (6) A Secure cookie from a non-loopback http:// response is not stored and cannot overwrite an existing cookie.
  jar.store('http://api.example.test/', setCookieResponse('plain=1; Path=/'));
  jar.store('http://api.example.test/', setCookieResponse('__Host-s=bad; Path=/; Secure', 'plain=overwrite; Path=/; Secure'));
  jar.store('http://192.168.1.5:8787/', setCookieResponse('__Secure-lan=bad; Path=/; Secure'));
  expect(jar.header('http://api.example.test/')).toBe('plain=1');
  expect(jar.header('http://192.168.1.5:8787/')).toBe('');

  // RFC 6265bis §5.7 cookie prefixes: __Secure- requires Secure + secure transport; __Host- also requires no Domain and Path=/.
  jar.store('http://api.example.test/', setCookieResponse('__Secure-session=sample', '__secure-lower=sample', '__Host-session=sample; Path=/'));
  jar.store('https://api.example.test/sign-in', setCookieResponse(
    '__Secure-nosec=1; Path=/',
    '__secure-nosec=1; Path=/',
    '__Host-nosec=1; Path=/',
    '__Host-withdomain=1; Path=/; Secure; Domain=api.example.test',
    '__host-withdomain=1; Path=/; Secure; Domain=api.example.test',
    '__Host-nopath=1; Secure',
    '__Host-subpath=1; Path=/sub; Secure',
    '__Host-badpath=1; Path=invalid; Secure',
    '__Host-emptydomain=ok; Path=/; Secure; Domain=',
  ));
  expect(jar.header('http://api.example.test/')).toBe('plain=1');
  expect(jar.header('https://api.example.test/sign-in')).toBe('__Host-s=ok; widened=no; __Host-emptydomain=ok');

  // Secure cookies ARE accepted and sent on loopback HTTP: 127.0.0.1, [::1], localhost.
  for (const origin of ['http://127.0.0.1:9001', 'http://[::1]:9001', 'http://localhost:9001']) {
    jar.store(`${origin}/sign-in`, setCookieResponse(
      '__Host-session=tok; Path=/; HttpOnly; Secure',
      '__Host-bad=no; Path=/; Secure; Domain=127.0.0.1',
      '__Secure-nosec=no; Path=/',
    ));
    expect(jar.header(`${origin}/messages`)).toBe('__Host-session=tok');
  }
  // Loopback origins stay isolated from each other and from other ports.
  expect(jar.header('http://127.0.0.1:9002/messages')).toBe('');
  expect(jar.header('http://localhost:9002/messages')).toBe('');
  expect(jar.header('http://[::1]:9002/messages')).toBe('');

  // Re-creating an expired cookie resets creation order (RFC 6265 §5.3 step 12 / §5.4 step 2); replacing a live one preserves it.
  let expClock = 0;
  const expJar = createCookieJar({ now: () => expClock });
  expJar.store('http://127.0.0.1:9004/', setCookieResponse('a=1; Path=/; Max-Age=5', 'b=2; Path=/'));
  expClock = 2_000;
  expJar.store('http://127.0.0.1:9004/', setCookieResponse('a=live; Path=/; Max-Age=3'));
  expect(expJar.header('http://127.0.0.1:9004/')).toBe('a=live; b=2');
  expClock = 10_000; // a is expired (expiryMs=5_000); re-store without calling header() first.
  expJar.store('http://127.0.0.1:9004/', setCookieResponse('a=3; Path=/'));
  expect(expJar.header('http://127.0.0.1:9004/')).toBe('b=2; a=3');

  // Bounded jar evicts the least recently accessed cookie (RFC 6265 §5.3), keeping an active session over unused cookies.
  const lru = createCookieJar({ now: () => clockMs });
  lru.store('http://127.0.0.1:9003/', setCookieResponse('session=active; Path=/messages'));
  for (let i = 0; i < 1023; i++) lru.store('http://127.0.0.1:9003/', setCookieResponse(`u${i}=${i}; Path=/archive`));
  expect(lru.header('http://127.0.0.1:9003/messages')).toBe('session=active');
  lru.store('http://127.0.0.1:9003/', setCookieResponse('u1023=1023; Path=/archive'));
  expect(lru.header('http://127.0.0.1:9003/messages')).toBe('session=active');
  const archive = lru.header('http://127.0.0.1:9003/archive');
  expect(archive.split('; ')).toHaveLength(1023);
  expect(archive).not.toContain('u0=0');
  expect(archive).toContain('u1=1');
  expect(archive).toContain('u1023=1023');

  // Without accesses, eviction falls back to oldest creation/access order once past the cap.
  const bounded = createCookieJar({ now: () => clockMs });
  for (let i = 0; i < 1026; i++) bounded.store('http://127.0.0.1:9005/', setCookieResponse(`c${i}=${i}; Path=/`));
  const header = bounded.header('http://127.0.0.1:9005/');
  expect(header.split('; ')).toHaveLength(1024);
  expect(header).not.toContain('c0=0');
  expect(header).not.toContain('c1=1');
  expect(header).toContain('c1025=1025');
});

test('serverRequest isolates personas, ports, anonymous requests, Max-Age=0 deletion, and replacement', async () => {
  const otherCookies = [];
  const other = Bun.serve({
    port: 0,
    hostname: '127.0.0.1',
    fetch(req) {
      otherCookies.push(req.headers.get('cookie'));
      return Response.json({ ok: true });
    },
  });
  const sessions = new Map();
  let nextToken = 0;
  const server = Bun.serve({
    port: 0,
    hostname: '127.0.0.1',
    async fetch(req) {
      const url = new URL(req.url);
      const cookie = req.headers.get('cookie') ?? '';
      if (req.method === 'POST' && url.pathname === '/sign-in') {
        const token = `tok-${++nextToken}`;
        const body = await req.json();
        sessions.set(token, body.user ?? 'bob');
        const headers = new Headers();
        headers.append('set-cookie', `__Host-session=${token}; Path=/; HttpOnly; Secure`);
        headers.append('set-cookie', `wide=${token}; Path=/; Domain=127.0.0.1`);
        return Response.json({ token }, { headers });
      }
      if (req.method === 'POST' && url.pathname === '/sign-out') {
        return Response.json({ ok: true }, {
          headers: { 'set-cookie': '__Host-session=; Path=/; HttpOnly; Secure; Max-Age=0' },
        });
      }
      if (req.method === 'POST' && url.pathname === '/messages') {
        const token = cookie.split(/;\s*/).find((p) => p.startsWith('__Host-session='))?.slice('__Host-session='.length);
        if (!token || !sessions.has(token)) return Response.json({ error: 'unauthorized' }, { status: 401 });
        return Response.json({ user: sessions.get(token), token }, { status: 201 });
      }
      if (req.method === 'GET' && url.pathname === '/echo-cookie') {
        return Response.json({ hasCookie: req.headers.has('cookie'), cookie: req.headers.get('cookie') });
      }
      return new Response('not found', { status: 404 });
    },
  });
  const base = `http://127.0.0.1:${server.port}`, otherBase = `http://127.0.0.1:${other.port}`;
  try {
    const bobJar = createCookieJar(), adaJar = createCookieJar();
    // Before any cookie is set, no Cookie header is sent on the wire.
    const emptyRes = await fetchWithJar(`${base}/echo-cookie`, { method: 'GET', headers: { authorization: 'Bearer bob' } }, bobJar);
    expect(await emptyRes.json()).toEqual({ hasCookie: false, cookie: null });
    // (1) Step 1 case: bob signs in and writes; ada and anonymous request are refused with 401.
    await serverRequest(base, { method: 'POST', path: '/sign-in', body: '{"user":"bob"}', as: 'bob' }, undefined, bobJar);
    await serverRequest(base, { method: 'POST', path: '/messages', body: '{"text":"hi"}', as: 'bob' }, undefined, bobJar);
    await serverRequest(base, { method: 'POST', path: '/messages', body: '{"text":"hi"}', as: 'ada', expect: 401 }, undefined, adaJar);
    await serverRequest(base, { method: 'POST', path: '/sign-in', body: '{"user":"anon"}', as: null });
    await serverRequest(base, { method: 'POST', path: '/messages', body: '{"text":"hi"}', as: null, expect: 401 });
    await expect(serverRequest(base, { method: 'GET', path: '/echo-cookie', body: null, as: null }, undefined, bobJar)).rejects.toThrow('no persona');

    // (4) A second local server on another port never receives either __Host-session or the unprefixed Domain=127.0.0.1 cookie.
    await serverRequest(base, { method: 'POST', path: `${otherBase}/probe`, body: '{}', as: 'bob' }, undefined, bobJar);
    expect(otherCookies).toEqual([null]);

    // (5) A second Set-Cookie of the same name replaces; Max-Age=0 deletes.
    expect(bobJar.header(`${base}/messages`)).toBe('__Host-session=tok-1; wide=tok-1');
    await serverRequest(base, { method: 'POST', path: '/sign-in', body: '{"user":"bob2"}', as: 'bob' }, undefined, bobJar);
    expect(bobJar.header(`${base}/messages`)).toBe('__Host-session=tok-3; wide=tok-3');
    await serverRequest(base, { method: 'POST', path: '/sign-out', body: null, as: 'bob' }, undefined, bobJar);
    expect(bobJar.header(`${base}/messages`)).toBe('wide=tok-3');
    await serverRequest(base, { method: 'POST', path: '/messages', body: '{"text":"after"}', as: 'bob', expect: 401 }, undefined, bobJar);
  } finally {
    await server.stop(true);
    await other.stop(true);
  }
});

test('redirects store hop cookies, drop authorization cross-origin, bound hops, and match plain fetch', async () => {
  const crossSeen = [];
  const other = Bun.serve({
    port: 0,
    hostname: '127.0.0.1',
    async fetch(req) {
      const url = new URL(req.url);
      crossSeen.push({
        method: req.method,
        path: url.pathname,
        auth: req.headers.get('authorization'),
        cookie: req.headers.get('cookie'),
        ct: req.headers.get('content-type'),
        body: await req.text(),
      });
      return Response.json({ origin: 'other', method: req.method, body: crossSeen.at(-1).body, auth: req.headers.get('authorization') });
    },
  });
  const server = Bun.serve({
    port: 0,
    hostname: '127.0.0.1',
    async fetch(req) {
      const url = new URL(req.url);
      if (url.pathname === '/sign-in-302') {
        return new Response(null, {
          status: 302,
          headers: { location: '/verify-hop', 'set-cookie': '__Host-session=redir-tok; Path=/; HttpOnly; Secure' },
        });
      }
      if (url.pathname === '/verify-hop') {
        if (req.headers.get('cookie') !== '__Host-session=redir-tok') return Response.json({ error: 'no cookie on hop' }, { status: 401 });
        return Response.json({ ok: true }, { headers: { 'set-cookie': 'extra=from-200; Path=/' } });
      }
      if (url.pathname.startsWith('/redir/')) {
        const code = Number(url.pathname.split('/')[2]);
        const target = url.searchParams.get('cross') ? `http://127.0.0.1:${other.port}/landed` : '/dest';
        const headers = { location: target };
        if (url.searchParams.get('cookie')) headers['set-cookie'] = 'hop=1; Path=/';
        return new Response('redirecting', { status: code, headers });
      }
      if (url.pathname === '/dest') {
        return Response.json({
          method: req.method,
          body: await req.text(),
          ct: req.headers.get('content-type'),
          auth: req.headers.get('authorization'),
        });
      }
      if (url.pathname.startsWith('/chain/')) {
        const remaining = Number(url.pathname.split('/')[2]);
        if (remaining <= 0) return Response.json({ done: true });
        return new Response(null, { status: 302, headers: { location: `/chain/${remaining - 1}` } });
      }
      if (url.pathname === '/no-location') {
        return new Response('stay', { status: 302, headers: { 'set-cookie': 'kept=1; Path=/' } });
      }
      if (url.pathname === '/bad-scheme') {
        return new Response(null, { status: 302, headers: { location: 'file:///etc/passwd' } });
      }
      if (url.pathname === '/hop1-bad-scheme') {
        return new Response(null, { status: 302, headers: { location: '/bad-scheme' } });
      }
      if (url.pathname === '/bad-url') {
        return new Response(null, { status: 302, headers: { location: 'http://[' } });
      }
      if (url.pathname === '/big-200') {
        const chunk = new Uint8Array(1024 * 1024).fill(65);
        return new Response(new ReadableStream({
          start(c) {
            for (let i = 0; i < 64; i++) c.enqueue(chunk);
            c.enqueue(new Uint8Array([66]));
            c.close();
          },
        }), { status: 200, headers: { 'set-cookie': 'big=ok; Path=/' } });
      }
      return new Response('not found', { status: 404 });
    },
  });
  // Raw HTTP server for wire-level redirect/encoding cases: non-ASCII Location bytes, empty query, URL credentials, compression, slow body, 101, and aborts.
  let slowHeadersSent, releaseSlowBody, onHang = null;
  const openRawSockets = new Set();
  const nextHang = () => new Promise((r) => { onHang = r; });
  const slowHeadersReady = new Promise((r) => { slowHeadersSent = r; });
  const slowBodyHold = new Promise((r) => { releaseSlowBody = r; });
  const rawServer = createServer((sock) => {
    openRawSockets.add(sock);
    sock.on('close', () => openRawSockets.delete(sock));
    let buf = '';
    const onData = (chunk) => {
      buf += chunk.toString('latin1');
      const headEnd = buf.indexOf('\r\n\r\n');
      if (headEnd < 0) return;
      sock.off('data', onData);
      const lines = buf.slice(0, headEnd).split('\r\n');
      const [reqMethod, reqPath] = lines[0].split(' ');
      const headerOf = (name) => {
        const line = lines.find((l) => l.toLowerCase().startsWith(`${name}:`));
        return line ? line.slice(line.indexOf(':') + 1).trim() : null;
      };
      const rawPort = rawServer.address().port;
      const sendLoc = (bytes) => {
        sock.end(Buffer.concat([Buffer.from('HTTP/1.1 302 Found\r\nLocation: '), bytes, Buffer.from('\r\nContent-Length: 0\r\nConnection: close\r\n\r\n')]));
      };
      const send302 = (hdrLines, body = '') => {
        sock.end(`HTTP/1.1 302 Found\r\n${hdrLines.join('\r\n')}\r\nContent-Length: ${Buffer.byteLength(body)}\r\nConnection: close\r\n\r\n${body}`);
      };
      const sendJson = (obj, status = 200, extra = []) => {
        const body = JSON.stringify(obj);
        sock.end(`HTTP/1.1 ${status} ${status === 200 ? 'OK' : 'Forbidden'}\r\nContent-Type: application/json\r\n${extra.length ? `${extra.join('\r\n')}\r\n` : ''}Content-Length: ${Buffer.byteLength(body)}\r\nConnection: close\r\n\r\n${body}`);
      };
      if (reqPath === '/utf8-loc') return sendLoc(Buffer.from('/café', 'utf8'));
      if (reqPath === '/latin1-loc') return sendLoc(Buffer.from([0x2f, 0x63, 0x61, 0x66, 0xe9]));
      if (reqPath === '/single-comma-space') return send302(['Location: /done, /done']);
      if (reqPath === '/single-comma') return send302(['Location: /a,b']);
      if (reqPath === '/empty-loc') return send302(['Location: '], 'stay');
      if (reqPath === '/ws-loc') return send302(['Location:    '], 'stay');
      if (reqPath === '/empty-q') return send302(['Location: /signed-in?']);
      if (reqPath === '/just-q') return send302(['Location: ?']);
      if (reqPath === '/cred-to-up') return send302([`Location: http://user:pass@127.0.0.1:${rawPort}/cred-no-auth`]);
      if (reqPath === '/cred-to-up-echo') return send302([`Location: http://user:pass@127.0.0.1:${rawPort}/cred-echo`]);
      if (reqPath === '/cred-to-up-cookie') return send302([`Location: http://user:pass@127.0.0.1:${rawPort}/cred-echo`, 'Set-Cookie: __Host-cred=ok; Path=/; HttpOnly; Secure']);
      if (reqPath === '/cred-to-u-other') return send302([`Location: http://user:other@127.0.0.1:${rawPort}/cred-echo`]);
      if (reqPath === '/cred-to-other-p') return send302([`Location: http://other:pass@127.0.0.1:${rawPort}/cred-echo`]);
      if (reqPath === '/cred-to-none') return send302([`Location: http://127.0.0.1:${rawPort}/cred-echo`]);
      if (reqPath === '/cred-to-rel') return send302(['Location: /cred-echo']);
      if (reqPath === '/cred-to-pass-only') return send302([`Location: http://:pass@127.0.0.1:${rawPort}/cred-echo`]);
      if (reqPath === '/cred-to-empty-both') return send302([`Location: http://:@127.0.0.1:${rawPort}/cred-echo`]);
      if (reqPath === '/cred-no-auth') {
        const auth = headerOf('authorization');
        return sendJson({ ok: !auth, auth }, auth ? 403 : 200);
      }
      if (reqPath === '/cred-echo') return sendJson({ auth: headerOf('authorization'), cookie: headerOf('cookie') });
      if (reqPath === '/slow-sign-in') {
        sock.write('HTTP/1.1 200 OK\r\nSet-Cookie: session=short; Path=/; Max-Age=1\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n');
        slowHeadersSent();
        return slowBodyHold.then(() => sock.end('2\r\nok\r\n0\r\n\r\n'));
      }
      if (reqPath === '/slow-check') return sendJson({ cookie: headerOf('cookie') }, headerOf('cookie') === 'session=short' ? 200 : 401);
      if (reqPath === '/bad-gzip-401') return sock.end('HTTP/1.1 401 Unauthorized\r\nContent-Encoding: gzip\r\nContent-Length: 5\r\nConnection: close\r\n\r\nplain');
      if (reqPath === '/bad-gzip-500') return sock.end('HTTP/1.1 500 Internal Server Error\r\nContent-Encoding: gzip\r\nContent-Length: 5\r\nConnection: close\r\n\r\nplain');
      if (reqPath === '/gzip-custom') return sock.end('HTTP/1.1 200 OK\r\nContent-Encoding: gzip, custom\r\nContent-Length: 5\r\nConnection: close\r\n\r\nhello');
      if (reqPath === '/101') return sock.end('HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\r\n');
      if (reqPath === '/hop1-101') return send302(['Location: /101']);
      if (reqPath === '/bad-http') return sock.end('NOT HTTP\r\n\r\n');
      if (reqPath === '/hop1-bad-http') return send302(['Location: /bad-http']);
      if (reqPath === '/204') return sock.end('HTTP/1.1 204 No Content\r\nSet-Cookie: c204=1; Path=/\r\nConnection: close\r\n\r\n');
      if (reqPath === '/hop1-hang') return send302(['Location: /hang']);
      if (reqPath === '/hang') { const notify = onHang; onHang = null; notify?.(); return; }
      if (reqPath.startsWith('/enc/')) {
        const enc = reqPath.slice(5);
        const payload = Buffer.from(JSON.stringify({ enc, text: 'café' }));
        const encoded = enc === 'gzip' ? zlib.gzipSync(payload)
          : enc === 'deflate' ? zlib.deflateSync(payload)
          : enc === 'deflate-raw' ? zlib.deflateRawSync(payload)
          : enc === 'br' ? zlib.brotliCompressSync(payload)
          : zlib.zstdCompressSync(payload);
        const ce = enc === 'deflate-raw' ? 'deflate' : enc;
        const head = `HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Encoding: ${ce}\r\nContent-Length: ${encoded.length}\r\nConnection: close\r\n\r\n`;
        return sock.end(reqMethod === 'HEAD' ? head : Buffer.concat([Buffer.from(head), encoded]));
      }
      if (['/caf%C3%A9', '/caf%EF%BF%BD', '/done,%20/done', '/a,b', '/signed-in?', '/just-q?'].includes(reqPath)) {
        return sendJson({ rawPath: reqPath });
      }
      sock.end('HTTP/1.1 404 Not Found\r\nContent-Length: 9\r\nConnection: close\r\n\r\nnot found');
    };
    sock.on('data', onData);
  });
  await new Promise((r) => rawServer.listen(0, '127.0.0.1', r));
  const rawPort = rawServer.address().port;
  const rawBase = `http://127.0.0.1:${rawPort}`;
  const base = `http://127.0.0.1:${server.port}`;
  try {
    // (7) A 302 sign-in keeps its cookie for the redirected hop and later requests, passing on the final 200.
    const jar = createCookieJar();
    await serverRequest(base, { method: 'POST', path: '/sign-in-302', body: '{"email":"bob@example.test"}', as: 'bob' }, undefined, jar);
    expect(jar.header(`${base}/messages`)).toBe('__Host-session=redir-tok; extra=from-200');

    // Cross-origin redirect drops authorization and does not leak origin A's cookies to origin B.
    crossSeen.length = 0;
    await serverRequest(base, { method: 'POST', path: '/redir/302?cross=1&cookie=1', body: '{"x":1}', as: 'bob' }, undefined, jar);
    expect(crossSeen).toEqual([{ method: 'GET', path: '/landed', auth: null, cookie: null, ct: null, body: '' }]);
    expect(jar.header(`${base}/messages`)).toContain('hop=1');

    // (8) Differential for redirects: 301, 302, 303, 307, 308 with GET and POST (plus PUT, HEAD, cross-origin 307).
    for (const code of [301, 302, 303, 307, 308]) {
      for (const method of ['GET', 'POST', 'PUT', 'HEAD']) {
        const hasBody = method === 'POST' || method === 'PUT';
        const init = {
          method,
          headers: { ...(hasBody ? { 'content-type': 'application/json' } : {}), authorization: 'Bearer bob' },
          body: hasBody ? '{"n":7}' : undefined,
        };
        const plain = await fetch(`${base}/redir/${code}`, init);
        const persona = await fetchWithJar(`${base}/redir/${code}`, init, createCookieJar());
        expect([persona.status, await persona.text()]).toEqual([plain.status, await plain.text()]);
      }
    }
    const plainCross307 = await fetch(`${base}/redir/307?cross=1`, {
      method: 'POST', headers: { 'content-type': 'application/json', authorization: 'Bearer bob' }, body: '{"k":9}',
    });
    const personaCross307 = await fetchWithJar(`${base}/redir/307?cross=1`, {
      method: 'POST', headers: { 'content-type': 'application/json', authorization: 'Bearer bob' }, body: '{"k":9}',
    }, createCookieJar());
    expect([personaCross307.status, await personaCross307.text()]).toEqual([plainCross307.status, await plainCross307.text()]);

    // Non-ASCII UTF-8 and invalid-UTF-8 Location header bytes match plain fetch byte for byte.
    for (const locPath of ['/utf8-loc', '/latin1-loc']) {
      const plain = await fetch(`${rawBase}${locPath}`);
      const persona = await fetchWithJar(`${rawBase}${locPath}`, { method: 'GET', headers: { authorization: 'Bearer bob' } }, createCookieJar());
      expect(persona.status).toBe(200);
      expect([persona.status, await persona.text()]).toEqual([plain.status, await plain.text()]);
    }

    // Single-URL commas, empty/whitespace Location, and empty query delimiters (`Location: /signed-in?`, `Location: ?`) match plain fetch.
    for (const locPath of ['/single-comma-space', '/single-comma', '/empty-loc', '/ws-loc', '/empty-q', '/just-q']) {
      const plain = await fetch(`${rawBase}${locPath}`);
      const persona = await fetchWithJar(`${rawBase}${locPath}`, { method: 'GET', headers: { authorization: 'Bearer bob' } }, createCookieJar());
      expect([persona.status, await persona.text()]).toEqual([plain.status, await plain.text()]);
    }

    // Changing URL credentials on a same-origin redirect drops Authorization (matching Bun fetch) while keeping same-origin cookies.
    await serverRequest(rawBase, { method: 'GET', path: '/cred-to-up', body: null, as: 'bob' }, undefined, createCookieJar());
    for (const credUrl of [
      `${rawBase}/cred-to-up`,
      `http://user:pass@127.0.0.1:${rawPort}/cred-to-up-echo`,
      `http://user:pass@127.0.0.1:${rawPort}/cred-to-rel`,
      `http://user:pass@127.0.0.1:${rawPort}/cred-to-u-other`,
      `http://user:pass@127.0.0.1:${rawPort}/cred-to-other-p`,
      `http://user:pass@127.0.0.1:${rawPort}/cred-to-none`,
      `${rawBase}/cred-to-pass-only`,
      `${rawBase}/cred-to-empty-both`,
    ]) {
      const plain = await fetch(credUrl, { headers: { authorization: 'Bearer bob' } });
      const persona = await fetchWithJar(credUrl, { method: 'GET', headers: { authorization: 'Bearer bob' } }, createCookieJar());
      expect([persona.status, await persona.text()]).toEqual([plain.status, await plain.text()]);
    }
    // Same-origin cookies still travel across a credential-changing redirect even though Authorization is dropped.
    const credCookieRes = await fetchWithJar(`${rawBase}/cred-to-up-cookie`, { method: 'GET', headers: { authorization: 'Bearer bob' } }, createCookieJar());
    expect(await credCookieRes.json()).toEqual({ auth: null, cookie: '__Host-cred=ok' });

    // Cookie expiry starts when response headers arrive, not when a slow response body finishes.
    let slowClock = 10_000;
    const slowJar = createCookieJar({ now: () => slowClock });
    const slowRes = await fetchWithJar(`${rawBase}/slow-sign-in`, { method: 'POST', body: '{}', signal: AbortSignal.timeout(1000) }, slowJar);
    await slowHeadersReady;
    expect(slowJar.header(`${rawBase}/slow-check`)).toBe('session=short');
    slowClock += 1_250;
    releaseSlowBody();
    expect(await slowRes.text()).toBe('ok');
    await serverRequest(rawBase, { method: 'GET', path: '/slow-check', body: null, as: 'bob', expect: 401 }, undefined, slowJar);

    // Content-Encoding (gzip, deflate, raw deflate, br, zstd, unknown outer coding), HEAD, 204, large bodies, malformed gzip, and AbortSignal match fetch.
    for (const enc of ['gzip', 'deflate', 'deflate-raw', 'br', 'zstd']) {
      const plain = await fetch(`${rawBase}/enc/${enc}`);
      const persona = await fetchWithJar(`${rawBase}/enc/${enc}`, { method: 'GET', headers: { authorization: 'Bearer bob' } }, createCookieJar());
      expect([persona.status, await persona.text()]).toEqual([plain.status, await plain.text()]);
    }
    const plainGzipCustom = await fetch(`${rawBase}/gzip-custom`);
    const personaGzipCustom = await fetchWithJar(`${rawBase}/gzip-custom`, { method: 'GET', headers: { authorization: 'Bearer bob' } }, createCookieJar());
    expect([personaGzipCustom.status, await personaGzipCustom.text()]).toEqual([plainGzipCustom.status, await plainGzipCustom.text()]);
    await serverRequest(rawBase, { method: 'GET', path: '/bad-gzip-401', body: null, as: 'bob', expect: 401 }, undefined, createCookieJar());
    await serverRequest(rawBase, { method: 'GET', path: '/bad-gzip-500', body: null, as: 'bob', expect: 500 }, undefined, createCookieJar());
    await expect(serverRequest(rawBase, { method: 'GET', path: '/bad-gzip-500', body: null, as: 'bob' }, undefined, createCookieJar())).rejects.toThrow('the server answered 500');
    const bigJar = createCookieJar();
    await serverRequest(base, { method: 'GET', path: '/big-200', body: null, as: 'bob' }, undefined, bigJar);
    expect(bigJar.header(`${base}/`)).toBe('big=ok');
    const headGz = await fetchWithJar(`${rawBase}/enc/gzip`, { method: 'HEAD', headers: { authorization: 'Bearer bob' } }, createCookieJar());
    expect([headGz.status, await headGz.text()]).toEqual([200, '']);
    const jar204 = createCookieJar();
    const res204 = await fetchWithJar(`${rawBase}/204`, { method: 'GET', headers: { authorization: 'Bearer bob' } }, jar204);
    expect([res204.status, await res204.text(), jar204.header(`${rawBase}/`)]).toEqual([204, '', 'c204=1']);
    for (const hangPath of ['/hang', '/hop1-hang']) {
      const hangReady = nextHang(), hangAbort = new AbortController();
      const hangPending = fetchWithJar(`${rawBase}${hangPath}`, { method: 'GET', signal: hangAbort.signal }, createCookieJar());
      await hangReady;
      hangAbort.abort();
      await expect(hangPending).rejects.toMatchObject({ name: 'AbortError' });
    }

    // IPv6 loopback ([::1] and localhost against a ::1-only server) keeps Secure __Host- cookies over loopback HTTP.
    const v6 = Bun.serve({
      port: 0,
      hostname: '::1',
      fetch(req) {
        const u = new URL(req.url);
        if (u.pathname === '/sign-in') return Response.json({ ok: true }, { headers: { 'set-cookie': '__Host-v6=yes; Path=/; HttpOnly; Secure' } });
        return Response.json({ host: req.headers.get('host'), cookie: req.headers.get('cookie') });
      },
    });
    try {
      const v6Base = `http://[::1]:${v6.port}`, v6Jar = createCookieJar();
      await serverRequest(v6Base, { method: 'POST', path: '/sign-in', body: '{}', as: 'bob' }, undefined, v6Jar);
      const v6Res = await fetchWithJar(`${v6Base}/check`, { method: 'GET', headers: { authorization: 'Bearer bob' } }, v6Jar);
      expect(await v6Res.json()).toEqual({ host: `[::1]:${v6.port}`, cookie: '__Host-v6=yes' });

      const localhostBase = `http://localhost:${v6.port}`, localhostJar = createCookieJar();
      await serverRequest(localhostBase, { method: 'POST', path: '/sign-in', body: '{}', as: 'bob' }, undefined, localhostJar);
      const localhostRes = await fetchWithJar(`${localhostBase}/check`, { method: 'GET', headers: { authorization: 'Bearer bob' } }, localhostJar);
      expect(await localhostRes.json()).toEqual({ host: `localhost:${v6.port}`, cookie: '__Host-v6=yes' });
    } finally { await v6.stop(true); }

    // Fetch proxy selection (HTTP_PROXY and NO_PROXY) applies on every hop (isolated subprocess so Bun's proxy cache stays clean).
    const proxyHits = [];
    const proxy = Bun.serve({
      port: 0,
      hostname: '127.0.0.1',
      fetch(req) {
        const u = new URL(req.url);
        proxyHits.push({ url: req.url, cookie: req.headers.get('cookie'), auth: req.headers.get('authorization') });
        if (u.pathname === '/sign-in') return new Response(null, { status: 302, headers: { location: '/signed-in', 'set-cookie': 'ps=tok; Path=/' } });
        if (u.pathname === '/signed-in') return Response.json({ cookie: req.headers.get('cookie') }, { status: req.headers.get('cookie') === 'ps=tok' ? 200 : 401 });
        if (u.pathname === '/to-direct') return new Response(null, { status: 302, headers: { location: `http://127.0.0.1:${other.port}/landed` } });
        return Response.json({ cookie: req.headers.get('cookie') }, { status: req.headers.get('cookie') === 'ps=tok' ? 200 : 401 });
      },
    });
    try {
      crossSeen.length = 0;
      const root = fileURLToPath(new URL('..', import.meta.url));
      const proxyUrl = `http://127.0.0.1:${proxy.port}`;
      const proxyEnv = Object.fromEntries(
        Object.entries(process.env).filter(([k]) => !['http_proxy', 'https_proxy', 'all_proxy', 'no_proxy'].includes(k.toLowerCase())),
      );
      Object.assign(proxyEnv, { HTTP_PROXY: proxyUrl, http_proxy: proxyUrl, NO_PROXY: '127.0.0.1', no_proxy: '127.0.0.1' });
      const proc = Bun.spawn([process.execPath, '-e', `
        import { createCookieJar } from './scripts/agent-test-cookies.mjs';
        import { serverRequest } from './scripts/agent-test.mjs';
        const jar = createCookieJar();
        await serverRequest(null, { method: 'POST', path: 'http://proxy-only.example.test/sign-in', body: '{}', as: 'bob' }, undefined, jar);
        await serverRequest(null, { method: 'POST', path: 'http://proxy-only.example.test/messages', body: '{}', as: 'bob' }, undefined, jar);
        await serverRequest(null, { method: 'GET', path: 'http://proxy-only.example.test/to-direct', body: null, as: 'bob' }, undefined, jar);
      `], {
        cwd: root,
        env: proxyEnv,
        stdout: 'pipe',
        stderr: 'pipe',
      });
      const [exitCode, stderr] = await Promise.all([proc.exited, new Response(proc.stderr).text()]);
      expect(exitCode, stderr).toBe(0);
      expect(proxyHits.map((h) => [new URL(h.url).pathname, h.cookie])).toEqual([
        ['/sign-in', null],
        ['/signed-in', 'ps=tok'],
        ['/messages', 'ps=tok'],
        ['/to-direct', 'ps=tok'],
      ]);
      expect(crossSeen).toEqual([{ method: 'GET', path: '/landed', auth: null, cookie: null, ct: null, body: '' }]);
    } finally { await proxy.stop(true); }

    // Bound of 20 redirects, 302 without Location, 101 UnrequestedUpgrade, and redirect error parity with plain fetch through serverRequest.
    await serverRequest(base, { method: 'GET', path: '/chain/20', body: null, as: 'bob' }, undefined, createCookieJar());
    await expect(serverRequest(base, { method: 'GET', path: '/chain/21', body: null, as: 'bob' }, undefined, createCookieJar())).rejects.toThrow('nothing answered (The response redirected too many times.');
    const noLocJar = createCookieJar();
    await serverRequest(base, { method: 'GET', path: '/no-location', body: null, as: 'bob', expect: 302 }, undefined, noLocJar);
    expect(noLocJar.header(`${base}/`)).toBe('kept=1');
    for (const [errBase, errPath] of [[base, '/bad-url'], [base, '/bad-scheme'], [base, '/hop1-bad-scheme'], [rawBase, '/101'], [rawBase, '/hop1-101'], [rawBase, '/hop1-bad-http']]) {
      const errOf = (step, j) => serverRequest(errBase, step, undefined, j).then(() => null, (e) => e.message);
      const plainErr = await errOf({ method: 'GET', path: errPath, body: null, as: null });
      const personaErr = await errOf({ method: 'GET', path: errPath, body: null, as: 'bob' }, createCookieJar());
      expect(personaErr).toBe(plainErr.replace(': nothing answered', ' as bob: nothing answered'));
    }
    const plainHopErr = await fetch(`${rawBase}/hop1-101`).then(() => null, (e) => ({ code: e.code, path: e.path, message: e.message }));
    const personaHopErr = await fetchWithJar(`${rawBase}/hop1-101`, { method: 'GET' }, createCookieJar()).then(() => null, (e) => ({ code: e.code, path: e.path, message: e.message }));
    expect(personaHopErr).toEqual(plainHopErr);
  } finally {
    releaseSlowBody();
    for (const sock of openRawSockets) sock.destroy();
    await new Promise((r) => rawServer.close(r));
    await server.stop(true);
    await other.stop(true);
  }
});

function startSessionServer() {
  const messages = [];
  const sessions = new Map();
  let seq = 0;
  const server = Bun.serve({
    port: 0,
    hostname: '127.0.0.1',
    async fetch(req) {
      const url = new URL(req.url);
      const cors = { 'access-control-allow-origin': '*' };
      if (req.method === 'OPTIONS') return new Response(null, { status: 204, headers: cors });
      if (req.method === 'POST' && url.pathname === '/sign-in') {
        const body = await req.json();
        const token = `tok-${++seq}`;
        sessions.set(token, body.email ?? 'user');
        return Response.json({ ok: true }, {
          headers: { ...cors, 'set-cookie': `__Host-session=${token}; Path=/; HttpOnly; Secure` },
        });
      }
      if (req.method === 'POST' && url.pathname === '/sign-in-redirect') {
        const body = await req.json();
        const token = `tok-${++seq}`;
        sessions.set(token, body.email ?? 'user');
        return new Response(null, {
          status: 302,
          headers: { ...cors, location: '/signed-in', 'set-cookie': `__Host-session=${token}; Path=/; HttpOnly; Secure` },
        });
      }
      if (req.method === 'GET' && url.pathname === '/signed-in') {
        const cookie = req.headers.get('cookie') ?? '';
        const token = cookie.split(/;\s*/).find((p) => p.startsWith('__Host-session='))?.slice('__Host-session='.length);
        if (!token || !sessions.has(token)) return Response.json({ error: 'missing session cookie' }, { status: 401, headers: cors });
        return Response.json({ user: sessions.get(token) }, { headers: cors });
      }
      if (req.method === 'POST' && url.pathname === '/messages') {
        const cookie = req.headers.get('cookie') ?? '';
        const token = cookie.split(/;\s*/).find((p) => p.startsWith('__Host-session='))?.slice('__Host-session='.length);
        if (!token || !sessions.has(token)) return Response.json({ error: 'missing session cookie' }, { status: 401, headers: cors });
        const body = await req.json();
        messages.push(`${sessions.get(token)}:${body.text}`);
        return Response.json({ ok: true }, { status: 201, headers: cors });
      }
      if (req.method === 'GET' && url.pathname === '/messages') {
        return Response.json({ list: messages.join('|') }, { headers: cors });
      }
      return new Response('not found', { status: 404, headers: cors });
    },
  });
  return { server, base: `http://127.0.0.1:${server.port}` };
}

engineTest.chromium('authored test personas keep cookies per test, survive reload, and isolate other personas and ports (#3302)', async () => {
  const root = fileURLToPath(new URL('..', import.meta.url));
  const targetDir = process.env.CARGO_TARGET_DIR ? resolve(process.env.CARGO_TARGET_DIR) : resolve(root, 'target');
  mkdirSync(join(root, 'target'), { recursive: true });
  const dir = mkdtempSync(join(root, 'target', 'persona-cookies-e2e-'));
  const dist = join(dir, 'dist');
  const file = join(dir, 'app.test.contract');
  const api = startSessionServer();
  const otherCookies = [];
  const otherServer = Bun.serve({
    port: 0,
    hostname: '127.0.0.1',
    fetch(req) {
      otherCookies.push(req.headers.get('cookie'));
      return Response.json({ ok: true });
    },
  });
  const otherBase = `http://127.0.0.1:${otherServer.port}`;
  try {
    writeFileSync(join(dir, 'app.json'), JSON.stringify({
      name: 'Persona Cookie Fixture',
      app: { id: 'test.persona-cookie-fixture', name: 'Persona Cookie Fixture' },
      host: { web: {} },
      rust: false,
    }));
    writeFileSync(join(dir, 'app.contract'), `shape Feed
  list: string
component App
  state rev = 0
  resource feed = loadFeed(rev) as shape Feed
  task poll mount
    every(1000, refresh)
  action refresh
    rev = rev + 1
  view
    column
      text feed.list testId="feed"
`);
    writeFileSync(join(dir, 'app.ts'), `export const grants = 'net.fetch ${api.base}';
const origin = '${api.base}';
export async function answer(_source: string, _args: unknown[]) {
  const res = (await fetch(origin + '/messages')) as any;
  return await res.json();
}
`);
    writeFileSync(file, `test "bob signs in, writes, survives reload, and does not leak to ada, anonymous, or another port"
  request POST "/sign-in" {"email":"bob@example.test"} as bob
  request POST "/messages" {"text":"hello"} as bob
  request POST "/messages" {"text":"nope"} as ada expect 401
  request POST "/messages" {"text":"anon"} expect 401
  request POST "${otherBase}/probe" {} as bob
  clock +1000
  clock data
  expect text "feed" == "bob@example.test:hello"
  reload
  request POST "/messages" {"text":"after-reload"} as bob
  clock +1000
  clock data
  expect text "feed" == "bob@example.test:hello|bob@example.test:after-reload"
  expect no failures
test "the second test starts with bob signed out"
  request POST "/messages" {"text":"stale"} as bob expect 401
test "a 302 sign-in sets the persona cookie and passes on the final 200"
  request POST "/sign-in-redirect" {"email":"bob@example.test"} as bob
  request POST "/messages" {"text":"via-redirect"} as bob
`);
    const build = spawnSync(process.execPath, ['host/web/build.mjs', 'persona-cookie-fixture'], {
      cwd: root,
      env: { ...process.env, EXACT_APP_DIR: dir, EXACT_WEB_DIST: dist, CARGO_TARGET_DIR: targetDir },
      encoding: 'utf8',
      timeout: 150_000,
    });
    expect(build.status, build.stdout + build.stderr).toBe(0);
    const result = await runTests({ host: 'web', app: dir, file, webDist: dist });
    expect(result.results.map((t) => t.failures)).toEqual([[], [], []]);
    expect([result.passed, result.failed]).toEqual([3, 0]);
    expect(otherCookies).toEqual([null]);
  } finally {
    await api.server.stop(true);
    await otherServer.stop(true);
    rmSync(dir, { recursive: true, force: true });
  }
}, 180_000);
