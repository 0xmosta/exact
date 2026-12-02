const START = '(?:[A-Za-z_]|[^\\0-\\x7f])', REST = '(?:[\\w-]|[^\\0-\\x7f])*', IDENT = `(?:--|-?${START})${REST}`;
const SPACE = /[ \t\n\r\f]+/, ONE = /* @__PURE__ */ new RegExp(`^-?${START}${REST}$`), NAME = /* @__PURE__ */ new RegExp(`^${IDENT}(?:${SPACE.source}${IDENT})*$`);
const GENERIC = /^(?:(ui-)?(?:serif|sans-serif|monospace)|(ui-)rounded|system-ui|cursive|fantasy|math|emoji|fangsong)$/;
const WIDE = /^(?:inherit|initial|unset|revert|revert-layer|default)$/;
// The generics that may not begin a longer unquoted name (exact_plan `is_css_family_name`).
const LEADS = /^(?:(?:sans-)?serif|cursive|fantasy|monospace|system-ui|math)[ \t\n\r\f]/;

/** A runtime family list as the page reads it, by the rule a compiled list
 * meets (host/web/src/css/fonts.rs `FamilyList`; font_family_cases.tsv holds
 * both to it): each member where the author wrote it, a family that is one
 * identifier bare (one beginning `--` excepted) and any other a string, and,
 * for a list that names a `ui-*` generic and no CSS generic, what its first
 * `ui-*` generic means at the end. A list the browser would refuse, or one
 * with a CSS escape outside a string, is returned as written. */
export function fontFamily(value) {
  if (typeof value !== 'string') return value;
  // CSS-wide keywords as the kernel reads them: `initial` is its family 0
  // (system-ui), not the browser's own default; `revert` on an author style
  // is `unset` (runner bridge.rs `unsets`, `set_style`).
  const wide = value.trim().toLowerCase();
  if (wide === 'initial') return 'system-ui';
  if (wide === 'revert' || wide === 'revert-layer') return 'unset';
  if (WIDE.test(wide)) return value;
  let quote = '', escaped = false, start = 0, fallback, generic, valid = true;
  const members = [];
  const push = end => {
    const part = value.slice(start, end).trim(), lower = part.toLowerCase(), kind = GENERIC.exec(lower);
    const quoted = part.length > 1 && /["']/.test(part[0]) && part.at(-1) === part[0];
    start = end + 1;
    if (kind && (kind[1] || kind[2])) fallback ??= lower === 'ui-monospace' ? 'monospace' : lower === 'ui-serif' ? 'serif' : 'system-ui, sans-serif';
    else if (kind) generic = true;
    else if (!quoted && (!NAME.test(part) || WIDE.test(lower) || LEADS.test(lower))) valid = false;
    // Unquoted, a family is its identifiers joined by single spaces (CSS Fonts 4 §2.1).
    const name = quoted ? part.slice(1, -1) : part.split(SPACE).join(' ');
    members.push(kind ? lower : ONE.test(name) && !GENERIC.test(name.toLowerCase()) && !WIDE.test(name.toLowerCase()) ? name : `"${name.replace(/[\\"]/g, '\\$&')}"`);
  };
  for (let i = 0; i < value.length; i++) {
    const c = value[i];
    if (escaped) { escaped = false; continue; }
    if (c === '\\') { escaped = true; continue; }
    if (quote) { if (c === quote) quote = ''; }
    else if (c === '"' || c === "'") quote = c;
    else if (c === ',') push(i);
  }
  push(value.length);
  if (quote || escaped || !valid) return value;
  if (fallback && !generic) members.push(fallback);
  return members.join(', ');
}
