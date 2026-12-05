import { listKeyText as keyText, missingReveal } from './served-keys.js';
import { probe, refuseReveal, revealRefusals, rt } from './rt-link.js';
import { end, scope, settled, untracked } from './rt.js';

export function collectionKey(value, unique) {
  const text = keyText(value);
  let occurrence = 0, id = text;
  while (unique.has(id)) id = 'd' + ++occurrence + ':' + text;
  return [id, occurrence];
}

function resolveText(text, keys) {
  if (!keys.has(text)) return [null, `no row keyed ${text} in the list`];
  if (keys.has('d1:' + text)) return [null, `the list holds ${text} more than once`];
  return [text];
}

/** The agent types numeric and boolean keys as text (LLP 1070.000 §2.2). */
export function resolveKey(key, keys) {
  if (typeof key === 'string') {
    const alt = key === 'true' || key === 'false' ? 'b:' + key
      : key.trim() && Number.isFinite(Number(key)) ? 'n:' + Number(key) : '';
    if (alt && resolveText(alt, keys)[0]) return [alt];
  }
  try { return resolveText(keyText(key), keys); }
  catch { return [null, 'the key is not a string, number or bool']; }
}

const ALIGN = ['start', 'center', 'end', 'nearest'];
const liveInner = (lists, mounted, id) => mounted.inner.find(list => lists.has(list.view) && list.el.getAttribute('id') === id);
const missingInner = id => `the row holds no list with id ${id}`;

/** Inspect the unmounted row's list bindings before admitting either scroll. */
function innerRefusal(lists, outer, row, id, key) {
  const mounted = outer.mounted.find(m => m.key === row);
  if (mounted) return (liveInner(lists, mounted, id)?.resolve(key) ?? [null, missingInner(id)])[1];
  const position = outer.index.pos.get(row);
  const inspect = (subject, rowKey) => {
    const keys = new Set();
    subject().forEach((item, index) => {
      const text = keyText(rowKey(() => item, () => index));
      keys.add(keys.has(text) ? 'd1:' + text : text);
    });
    return [resolveKey(key, keys)[1]];
  };
  let result;
  end(scope(() => {
    result = untracked(() => probe(() => outer.o.reveal(() => outer.items[position], () => position, id, inspect)));
  }, null));
  return result ? result[0] : missingInner(id);
}

export function installReveals(lists) {
  function intoView(id, key, block, inline, row, view, offset, smooth) {
    const refuse = why => refuseReveal(id, why);
    for (const a of [block, inline]) if (!ALIGN.includes(a)) return refuse(`no alignment ${a}`);
    const begin = (list, target, within) => list.intoView(target, list.axis === 'y' ? block : inline, within, smooth);
    if (row == null) {
      const list = view != null ? lists.get(view) : [...lists.values()].find(c => !c.up && c.el.getAttribute('id') === id);
      if (!list) return refuse(view != null ? `view ${view} is not a mounted virtualized list` : missingReveal(id));
      const [target, why] = list.resolve(key);
      if (!target) return refuse(why);
      begin(list, target, offset);
      return settled();
    }
    let firstRefusal;
    for (const outer of lists.values()) {
      if (outer.up || !outer.o.reveal) continue;
      const [target] = outer.resolve(row);
      if (!target) continue;
      const why = innerRefusal(lists, outer, target, id, key);
      if (why) { firstRefusal ??= why; continue; }
      const validate = () => {
        const why = resolveText(target, outer.index.pos)[1] ?? innerRefusal(lists, outer, target, id, key);
        return why && refuse(why);
      };
      const finish = () => {
        const mounted = outer.mounted.find(m => m.key === target);
        const list = mounted && liveInner(lists, mounted, id);
        const [inner, why] = list?.resolve(key) ?? [null, mounted ? missingInner(id) : 'the outer row did not mount'];
        if (inner) begin(list, inner, offset);
        else { const status = refuse(why); if (outer.target) outer.end(status); }
      };
      begin(outer, target, null);
      if (outer.requestWaits()) outer.target.inner = { validate, begin: finish };
      else finish();
      return settled();
    }
    return refuse(firstRefusal ?? missingReveal(id, row));
  }
  rt.revealRows = (id, key, block, inline, behavior, row, offset) =>
    intoView(id, key, block ?? 'start', inline ?? 'nearest', row, null, offset, behavior === 'smooth');
  return {
    into(view, key, block = 'start', inline = 'nearest') {
      for (const a of [block, inline]) if (!ALIGN.includes(a)) throw Object.assign(new Error(`no alignment ${a}: start, center, end or nearest`), { malformed: true });
      return intoView(`#${view}`, key, block, inline, null, view);
    },
    intoView: () => [...[...lists.values()].filter(c => c.status).map(c => ({ list: c.view, key: c.status[0], status: c.status[1] })), ...revealRefusals],
  };
}
