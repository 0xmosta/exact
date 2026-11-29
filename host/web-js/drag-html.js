// @ref LLP 1094.000 D19 — a drag's formatted text on the JS target: the page's port of `exact_plan::canonical_html`
// (plan/src/drag_html.rs), which the runner applies on every other host. The markup is the author's, with data as
// escaped text (the compiler admits nothing else), read into the canonical form: only `p`, `br`, `b`, `i`, `a href`
// and `img src alt`, `strong` as `b` and `em` as `i`, inline runs at the top in a `p` of their own, whitespace
// collapsed as `white-space: normal` lays it out, C0 controls but whitespace and U+007F dropped, text escaped. A
// picture is kept when it shows one of the drag's files, each once and in their order, or, while the files as bound
// are empty, one of its pictures; a link when its `href` is an absolute `http:` or `https:` URL.
import { httpUrlRefusal } from './url.js';

const ESCAPES = { '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' };
const escape = (s) => s.replace(/[&<>"']/g, (c) => ESCAPES[c]);
const NAMED = { amp: '&', lt: '<', gt: '>', quot: '"', apos: "'", nbsp: ' ' };
const TAGS = { p: 'p', br: 'br', b: 'b', strong: 'b', i: 'i', em: 'i', a: 'a', img: 'img' };
const ATTRS = { a: ['href'], img: ['src', 'alt'] };
const SUBSET = '`p`, `br`, `b`, `strong`, `i`, `em`, `a href` and `img src alt`';

class Refused extends Error {}

/** `{ html, refused }`: the canonical form of `markup`, empty when the whole was refused, and each refusal's text. */
export function canonicalHtml(markup, files, pictures, noFiles) {
  const refused = [];
  const whole = (why) => ({ html: '', refused: [`html: ${why}; the drag carries no formatted text`] });
  let tokens;
  try { tokens = tokenize(markup); } catch (e) { if (e instanceof Refused) return whole(e.message); throw e; }
  const open = [], links = [], out = writer();
  let lastFile = -1;
  for (const t of tokens) {
    const why = nest(open, t);
    if (why) return whole(why);
    if (t.text != null) { out.text(t.text); continue; }
    if (t.end) {
      if (t.tag === 'p') out.closeP();
      else if (t.tag === 'b' || t.tag === 'i') out.inline(`</${t.tag}>`);
      else if (t.tag === 'a' && links.pop()) out.inline('</a>');
      continue;
    }
    if (t.tag === 'p') out.openP();
    else if (t.tag === 'br') out.br();
    else if (t.tag === 'b' || t.tag === 'i') out.inline(`<${t.tag}>`);
    else if (t.tag === 'a') {
      const href = t.attrs.href ?? '';
      const refusal = href === '' ? 'it is empty' : httpUrlRefusal(href);
      if (refusal) refused.push(`html: a link is not an absolute http: or https: URL (${refusal}), so its text goes without it`);
      else out.inline(`<a href="${escape(href)}">`);
      links.push(!refusal);
    } else if (t.tag === 'img') {
      const src = t.attrs.src ?? '', alt = t.attrs.alt ?? '', file = files.indexOf(src);
      if (file >= 0) {
        if (file <= lastFile) return whole(`the picture of ${JSON.stringify(src)} comes again, or before a picture of a file listed ahead of it in \`files=\``);
        lastFile = file;
      }
      if (file >= 0 || (noFiles && pictures.includes(src))) out.inline(`<img src="${escape(src)}"${alt ? ` alt="${escape(alt)}"` : ''}>`);
      else refused.push(`html: the picture ${JSON.stringify(src)} is none of the drag's files or pictures, so it is left out`);
    }
  }
  if (open.length) return whole(`opens a \`${open.at(-1)}\` it does not close; each piece of markup closes what it opens`);
  return { html: out.finish(), refused };
}

/** The nesting rule (`Nest::take`), or why `t` breaks it. */
function nest(open, t) {
  if (t.text != null) return null;
  const inP = open.includes('p'), inA = open.includes('a'), inline = open.some((o) => o === 'b' || o === 'i');
  if (!t.end) {
    if (t.tag === 'p' && (inP || inA || inline)) return 'puts a `p` inside another element; a `p` stands only at the top';
    if (t.tag === 'a' && inA) return 'puts an `a` inside an `a`';
    if (t.tag === 'img' && !('src' in t.attrs)) return 'gives an `img` no `src`';
    if (t.tag !== 'br' && t.tag !== 'img') open.push(t.tag);
    return null;
  }
  if (t.tag === 'br' || t.tag === 'img') return `closes a \`${t.tag}\`, which has no end tag`;
  const last = open.at(-1);
  if (last === t.tag) { open.pop(); return null; }
  return last ? `closes a \`${t.tag}\` while a \`${last}\` is open; close the \`${last}\` first`
    : `closes a \`${t.tag}\` it did not open; each piece of markup closes only what it opens`;
}

/** The markup's tokens (`tokens`): `{ text }`, `{ tag, attrs }` and `{ tag, end: true }`. */
function tokenize(s) {
  const out = [];
  let text = '', at = 0;
  const flush = () => { if (text) { out.push({ text }); text = ''; } };
  while (at < s.length) {
    const c = s[at];
    if (c === '<' && at + 1 === s.length) throw new Refused('ends a piece of markup with `<`, which what follows could join into a tag; write `&lt;`');
    if (c === '<' && /[A-Za-z/!]/.test(s[at + 1])) {
      flush();
      const [token, next] = tag(s, at);
      out.push(token);
      at = next;
    } else if (c === '&') {
      const [read, len] = reference(s, at);
      text += read;
      at += len;
    } else {
      text += c;
      at++;
    }
  }
  flush();
  return out;
}

/** A character reference at `s[at]`, or a lone `&`, as `[text, length]`. */
function reference(s, at) {
  const num = /^&#(?:[xX]([0-9A-Fa-f]+)|([0-9]+));/.exec(s.slice(at, at + 16));
  if (num) {
    const code = num[1] ? parseInt(num[1], 16) : parseInt(num[2], 10);
    const ok = code > 0 && code <= 0x10ffff && !(code >= 0xd800 && code <= 0xdfff);
    return [ok ? String.fromCodePoint(code) : '�', num[0].length];
  }
  const named = /^&([A-Za-z0-9]+);/.exec(s.slice(at, at + 40));
  if (!named) return ['&', 1];
  if (!Object.hasOwn(NAMED, named[1])) throw new Refused(`writes \`&${named[1]};\`, which a drag's formatted text does not read; write the character itself, or its numeric reference`);
  return [NAMED[named[1]], named[0].length];
}

/** The tag at `s[at]` and where reading goes on. */
function tag(s, at) {
  let i = at + 1;
  if (s[i] === '!') throw new Refused('has a comment or a declaration (`<!…>`), which a drag\'s formatted text does not carry');
  const end = s[i] === '/';
  if (end) i++;
  const nameEnd = (/[^A-Za-z0-9]/.exec(s.slice(i))?.index ?? s.length - i) + i;
  const name = s.slice(i, nameEnd).toLowerCase(), tagName = TAGS[name];
  if (!tagName) throw new Refused(`has a \`${name}\`, which a drag's formatted text does not carry. It takes ${SUBSET}`);
  i = nameEnd;
  const attrs = {};
  for (;;) {
    while (/\s/.test(s[i] ?? '')) i++;
    if (i >= s.length) throw new Refused(`leaves a \`${name}\` tag open`);
    if (s[i] === '>') { i++; break; }
    if (s.startsWith('/>', i)) { i += 2; break; }
    if (end) throw new Refused(`gives \`</${name}>\` an attribute`);
    const attrEnd = (/[\s=>/]/.exec(s.slice(i))?.index ?? s.length - i) + i;
    const attr = s.slice(i, attrEnd).toLowerCase();
    if (!(ATTRS[tagName] ?? []).includes(attr)) throw new Refused(`gives a \`${name}\` a \`${attr}\`, which a drag's formatted text does not carry; it keeps \`href\`, \`src\` and \`alt\``);
    i = attrEnd;
    while (/\s/.test(s[i] ?? '')) i++;
    if (s[i] !== '=') throw new Refused(`gives \`${attr}\` no value`);
    i++;
    while (/\s/.test(s[i] ?? '')) i++;
    let raw;
    if (s[i] === '"' || s[i] === "'") {
      const close = s.indexOf(s[i], i + 1);
      if (close < 0) throw new Refused(`leaves \`${attr}\`'s quote open`);
      raw = s.slice(i + 1, close);
      i = close + 1;
    } else {
      const valueEnd = (/[\s>]/.exec(s.slice(i))?.index ?? s.length - i) + i;
      raw = s.slice(i, valueEnd);
      i = valueEnd;
    }
    let value = '', j = 0;
    while (j < raw.length) {
      if (raw[j] === '&') { const [read, len] = reference(raw, j); value += read; j += len; } else value += raw[j++];
    }
    attrs[attr] = value;
  }
  return [end ? { tag: tagName, end: true } : { tag: tagName, attrs }, i];
}

/** The canonical form as it is written (`Writer`): paragraphs, whitespace collapsed. */
function writer() {
  let out = '', para = null, shown = false, space = false;
  const p = () => (para ??= { content: '' });
  const flush = () => {
    space = shown = false;
    if (para?.content) out += `<p>${para.content}</p>`;
    para = null;
  };
  return {
    text(t) {
      for (const c of t) {
        if (c === ' ' || c === '\t' || c === '\n' || c === '\r' || c === '\f') { space = shown; continue; }
        if (c < ' ' || c === '\u007f') continue;
        if (space) { p().content += ' '; space = false; }
        shown = true;
        p().content += ESCAPES[c] ?? c;
      }
    },
    inline(markup) {
      if (space) { p().content += ' '; space = false; }
      if (markup.startsWith('<img')) shown = true;
      p().content += markup;
    },
    br() { space = shown = false; p().content += '<br>'; },
    openP() { flush(); para = { content: '' }; },
    closeP: flush,
    finish() { flush(); return out; },
  };
}
