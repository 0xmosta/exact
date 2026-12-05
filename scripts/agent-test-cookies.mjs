// Per-persona HTTP cookie jar and Fetch redirect loop for authored test `request` steps (LLP 1116.006 D8, #3302).
import { address, isLoopback } from '../host/web/navigation/network.js';

const MAX_COOKIES = 1024, MAX_REDIRECTS = 20;
const REDIRECT_STATUSES = new Set([301, 302, 303, 307, 308]);
const BODY_HEADERS = ['content-encoding', 'content-language', 'content-length', 'content-location', 'content-type'];
const MONTHS = { jan: 0, feb: 1, mar: 2, apr: 3, may: 4, jun: 5, jul: 6, aug: 7, sep: 8, oct: 9, nov: 10, dec: 11 };
const trimWsp = (text) => text.replace(/^[ \t]+|[ \t]+$/g, '');

function parseHttpUrl(input) {
  const url = input instanceof URL ? input : new URL(input);
  if (url.protocol !== 'http:' && url.protocol !== 'https:') throw new Error(`cookie jar requires an http(s) URL, got ${url.protocol}`);
  return url;
}

// Secure cookies (including __Host- and __Secure-) are kept on HTTPS and loopback HTTP (127.0.0.1, [::1], localhost).
const isSecureTransport = (url) => url.protocol === 'https:' || (url.protocol === 'http:' && isLoopback(url.hostname));

// RFC 6265 §5.1.1 cookie-date parser (UTC).
function parseCookieDate(input) {
  let hour = -1, minute = -1, second = -1, day = -1, month = -1, year = -1, match;
  for (const token of input.split(/[\t\x20-\x2f\x3b-\x40\x5b-\x60\x7b-\x7e]+/)) {
    if (!token) continue;
    if (hour < 0 && (match = /^(\d{1,2}):(\d{1,2}):(\d{1,2})(?:[^\d]|$)/.exec(token))) [hour, minute, second] = [Number(match[1]), Number(match[2]), Number(match[3])];
    else if (day < 0 && (match = /^(\d{1,2})(?:[^\d]|$)/.exec(token))) day = Number(match[1]);
    else if (month < 0 && Object.hasOwn(MONTHS, token.slice(0, 3).toLowerCase())) month = MONTHS[token.slice(0, 3).toLowerCase()];
    else if (year < 0 && (match = /^(\d{2,4})(?:[^\d]|$)/.exec(token))) year = Number(match[1]);
  }
  if (hour < 0 || day < 0 || month < 0 || year < 0) return null;
  year += year >= 70 && year <= 99 ? 1900 : year <= 69 ? 2000 : 0;
  if (day < 1 || day > 31 || year < 1601 || hour > 23 || minute > 59 || second > 59) return null;
  const ms = Date.UTC(year, month, day, hour, minute, second), check = new Date(ms);
  return check.getUTCFullYear() === year && check.getUTCMonth() === month && check.getUTCDate() === day ? ms : null;
}

// RFC 6265 §5.1.3 domain-match: rejects unrelated Domain attributes; stored cookies stay scoped to the setting origin.
function domainMatches(host, domain) {
  if (!domain) return false;
  if (host === domain) return true;
  if (address(host) !== null) return host.startsWith('[') && host.slice(1, -1) === domain;
  return host.endsWith(`.${domain}`);
}

// RFC 6265 §5.1.4 default-path and path-match.
export function defaultPath(pathname) {
  if (!pathname || !pathname.startsWith('/')) return '/';
  const slash = pathname.lastIndexOf('/');
  return slash <= 0 ? '/' : pathname.slice(0, slash);
}

export function pathMatches(requestPath, cookiePath) {
  return requestPath === cookiePath || (requestPath.startsWith(cookiePath) && (cookiePath.endsWith('/') || requestPath[cookiePath.length] === '/'));
}

// RFC 6265 §5.2 Set-Cookie parser and §5.3 transport/domain checks.
function parseSetCookie(header, url, nowMs) {
  const semi = header.indexOf(';'), pair = semi < 0 ? header : header.slice(0, semi), eq = pair.indexOf('=');
  if (eq < 0) return null;
  const name = trimWsp(pair.slice(0, eq)), value = trimWsp(pair.slice(eq + 1));
  if (!name) return null;

  let path = defaultPath(url.pathname), explicitPath = null, domain = null, secure = false, maxAgeExpiryMs = null, expiresExpiryMs = null;
  if (semi >= 0) {
    for (const raw of header.slice(semi + 1).split(';')) {
      const avEq = raw.indexOf('=');
      const attrName = trimWsp(avEq < 0 ? raw : raw.slice(0, avEq)).toLowerCase();
      const attrValue = avEq < 0 ? '' : trimWsp(raw.slice(avEq + 1));
      if (attrName === 'max-age' && /^-?\d+$/.test(attrValue)) {
        maxAgeExpiryMs = Number(attrValue) <= 0 ? -Infinity : nowMs + Number(attrValue) * 1000;
      } else if (attrName === 'expires') {
        const parsed = parseCookieDate(attrValue);
        if (parsed !== null) expiresExpiryMs = parsed;
      } else if (attrName === 'domain' && attrValue) domain = (attrValue.startsWith('.') ? attrValue.slice(1) : attrValue).toLowerCase();
      else if (attrName === 'path') {
        explicitPath = attrValue.startsWith('/') ? attrValue : null;
        path = explicitPath ?? defaultPath(url.pathname);
      } else if (attrName === 'secure') secure = true;
      // HttpOnly, SameSite and unknown attributes do not affect the test driver.
    }
  }
  if (domain !== null && !domainMatches(url.hostname, domain)) return null;
  // RFC 6265bis §5.7 prefixes: __Secure- requires Secure + secure transport; __Host- also requires no Domain and Path=/.
  const lowerName = name.toLowerCase();
  if (lowerName.startsWith('__secure-') && !secure) return null;
  if (lowerName.startsWith('__host-') && (!secure || domain !== null || explicitPath !== '/')) return null;
  if (secure && !isSecureTransport(url)) return null;
  const expiryMs = maxAgeExpiryMs !== null ? maxAgeExpiryMs : expiresExpiryMs !== null ? expiresExpiryMs : Infinity;
  return { name, value, path, secure, expiryMs };
}

/** One persona's cookie jar for one test (origin-scoped, wall-clock expiry, loopback-HTTP Secure allowed). */
export function createCookieJar({ now = () => Date.now() } = {}) {
  const cookies = new Map();
  let nextSeq = 0;

  const readNow = () => {
    const nowMs = now();
    if (!Number.isFinite(nowMs)) throw new Error('cookie jar clock returned non-finite time');
    return nowMs;
  };

  const evictIfFull = (nowMs) => {
    for (const [key, c] of cookies) if (c.expiryMs <= nowMs) cookies.delete(key);
    if (cookies.size < MAX_COOKIES) return;
    // RFC 6265 §5.3: at equal removal priority, evict the least recently accessed cookie.
    let victimKey = null, victim = null;
    for (const [key, c] of cookies)
      if (!victim || c.accessed < victim.accessed || (c.accessed === victim.accessed && c.created < victim.created)) { victimKey = key; victim = c; }
    if (victimKey !== null) cookies.delete(victimKey);
  };

  return {
    store(inputUrl, response) {
      const url = parseHttpUrl(inputUrl);
      if (!response?.headers || typeof response.headers.getSetCookie !== 'function') throw new Error('cookie jar store requires a Response with headers.getSetCookie()');
      const nowMs = readNow();
      for (const line of response.headers.getSetCookie()) {
        const parsed = parseSetCookie(line, url, nowMs);
        if (!parsed) continue;
        const key = JSON.stringify([url.origin, parsed.path, parsed.name]);
        const existing = cookies.get(key), live = existing !== undefined && existing.expiryMs > nowMs;
        cookies.delete(key);
        if (parsed.expiryMs <= nowMs) continue;
        if (cookies.size >= MAX_COOKIES) evictIfFull(nowMs);
        const seq = nextSeq++;
        // RFC 6265 §5.3 steps 11.3 & 12: replacing a live cookie keeps its creation order and refreshes last-access.
        cookies.set(key, { origin: url.origin, ...parsed, created: live ? existing.created : seq, accessed: seq });
      }
      if (cookies.size > MAX_COOKIES) throw new Error(`cookie jar invariant violated: size=${cookies.size}`);
    },
    header(inputUrl) {
      const url = parseHttpUrl(inputUrl);
      if (cookies.size === 0) return '';
      const nowMs = readNow(), secureTransport = isSecureTransport(url), matched = [];
      for (const [key, cookie] of cookies) {
        if (cookie.expiryMs <= nowMs) { cookies.delete(key); continue; }
        if (cookie.origin !== url.origin || (cookie.secure && !secureTransport)) continue;
        if (pathMatches(url.pathname, cookie.path)) matched.push(cookie);
      }
      if (matched.length === 0) return '';
      const accessSeq = nextSeq++;
      for (const cookie of matched) cookie.accessed = accessSeq;
      // RFC 6265 §5.4 step 2: longer paths first, then earlier creation order.
      matched.sort((a, b) => (b.path.length - a.path.length) || (a.created - b.created));
      return matched.map((c) => `${c.name}=${c.value}`).join('; ');
    },
  };
}

export function personaJar(jars, persona) {
  let jar = jars.get(persona);
  if (!jar) jars.set(persona, jar = createCookieJar());
  return jar;
}

async function failRedirect(response, code, message) {
  await response.body?.cancel().catch(() => {});
  throw Object.assign(new TypeError(message), { code });
}

// Fetch exposes raw Location header bytes as ByteString code units; decode UTF-8 as Fetch and Bun do before URL parsing.
const decodeLocation = (raw) => Buffer.from(raw, 'latin1').toString('utf8');

/** Fetch's HTTP-redirect fetch (at most 20 hops), storing each hop's cookies in `jar` and sending matching ones. */
export async function fetchWithJar(url, init, jar) {
  if (!jar || typeof jar.store !== 'function' || typeof jar.header !== 'function') throw new Error('fetchWithJar requires a cookie jar');
  const initialUrl = parseHttpUrl(url), opts = init ?? {};
  let currentUrl = initialUrl, method = (opts.method ?? 'GET').toUpperCase(), body = opts.body ?? undefined;
  const headers = new Headers(opts.headers), { signal } = opts;

  for (let hops = 0; ; hops++) {
    const cookie = jar.header(currentUrl);
    if (cookie) headers.set('cookie', cookie); else headers.delete('cookie');
    const res = await fetch(currentUrl.href, { method, headers, body, redirect: 'manual', signal }).catch((err) => {
      const from = currentUrl.href, to = initialUrl.href, rw = (k) => Object.getOwnPropertyDescriptor(err, k)?.writable;
      if (err && typeof err === 'object' && from !== to) {
        if (err.path === from && rw('path')) err.path = to;
        if (typeof err.message === 'string' && err.message.includes(from) && rw('message')) err.message = err.message.replaceAll(from, () => to);
      }
      throw err;
    });
    jar.store(currentUrl, res);
    const location = REDIRECT_STATUSES.has(res.status) ? res.headers.get('location') : null;
    if (!location) return res;
    if (hops >= MAX_REDIRECTS) await failRedirect(res, 'TooManyRedirects', 'The response redirected too many times. For more information, pass `verbose: true` in the second argument to fetch()');
    let nextUrl;
    try { nextUrl = new URL(decodeLocation(location), currentUrl); }
    catch { await failRedirect(res, 'RedirectURLInvalid', 'Redirect URL in Location header is invalid.'); }
    if (nextUrl.protocol !== 'http:' && nextUrl.protocol !== 'https:') await failRedirect(res, 'UnsupportedRedirectProtocol', `UnsupportedRedirectProtocol fetching ${JSON.stringify(initialUrl.href)}. For more information, pass \`verbose: true\` in the second argument to fetch()`);
    await res.body?.cancel().catch(() => {});
    // Fetch HTTP-redirect fetch steps 13-14: downgrade method/body on 303 or POST+301/302; drop Authorization when origin or credentials change.
    if ((res.status === 303 && method !== 'GET' && method !== 'HEAD') || ((res.status === 301 || res.status === 302) && method === 'POST')) {
      method = 'GET'; body = undefined;
      for (const name of BODY_HEADERS) headers.delete(name);
    }
    if (nextUrl.origin !== currentUrl.origin || nextUrl.username !== currentUrl.username || nextUrl.password !== currentUrl.password) headers.delete('authorization');
    currentUrl = nextUrl;
  }
}
