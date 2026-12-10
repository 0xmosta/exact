// `perf render` (LLP 1144 D10): the render inventory of a settled iOS screen, what its window gives Core Animation that can
// cost the render server an offscreen pass, read from the model layer tree. It is not the render server's own tree or
// its GPU time, so it repeats and can hold a budget in a test; a frame's time is a trace's, Instruments' and a phone's.
// This module is the CLI's step and its table, and the arithmetic of `expect render`.
import { MalformedOperation, inputJSON, refuseDriveFlag } from './agent-keys.mjs';

/** The kinds `expect render` counts: the inventory's `features`, then its `private` ones. */
const RENDER_KINDS = ['mask', 'group', 'shadow', 'corner', 'filter', 'rasterize', 'material', 'backdrop', 'portal'];

/** Whether a step is `perf render`, by its unquoted word: `perf "render"` is `perf` over a target named render. */
export const isRenderStep = line => /^\s*perf\s+render(\s|$)/.test(line);

/** The CLI's `perf render [--scroller <target>]`, a target with spaces quoted as `tree "…"` takes one. Each host's
 * handler answers it or says why not. */
export async function renderStep(s, line) {
  const m = line.trim().match(/^perf\s+render(?:\s+--scroller\s+(?:"((?:[^"\\]|\\.)*)"|((?!--)[^\s"]\S*)))?$/);
  if (!m) {
    refuseDriveFlag(s.host, 'perf', line.trim().split(/\s+/).slice(1), ['--scroller']);
    throw new MalformedOperation("perf render [--scroller <target>]: the scroller whose content the rows place, a target or page for the document's own");
  }
  const scroller = m[1] != null ? inputJSON(`"${m[1]}"`) : m[2];
  return s.render(scroller == null ? {} : { scroller });
}

/** A reply's rows as records, by its `columns`. */
function renderRows(r) {
  return (r.rows ?? []).map(row => Object.fromEntries(r.columns.map((name, i) => [name, row[i]])));
}

const ROWS_SHOWN = 12;
const number = n => Math.round(n).toLocaleString('en-US');
// A layer no node holds is the node `""`, printed as `except` names it
const nodeName = node => (node === '' ? '""' : node);
const plural = (n, word) => `${number(n)} ${word}${n === 1 ? '' : 's'}`;

/** What a reply says had not settled when the host stopped waiting, as phrases. */
function unsettled(r) {
  return [
    r.landing ? "the app's work still landing" : '',
    r.loading ? `${plural(r.loading, 'picture')} still loading` : '',
    r.drawing ? 'canvases or SVG pictures still drawing' : '',
    r.moving ? 'still moving' : '',
    r.rastering ? `${plural(r.rastering, 'paragraph')} still rastering` : '',
  ].filter(Boolean);
}

/** The text form: the counts, per kind the layers shown and their pixels, then the rows with the most pixels. */
export function renderText(r) {
  const pending = unsettled(r);
  const lines = [
    [
      `${number(r.mounted)} layers mounted, ${number(r.layers)} shown over ${number(r.bounds)} px`,
      r.scroller != null ? `content of ${r.scroller} at ${r.offset} pt` : 'no scroller followed: every row is fixed',
      `read in ${r.ms} ms`,
      ...pending,
    ].join(' · '),
  ];
  const kinds = RENDER_KINDS.map(kind => {
    const held = r.features?.[kind] ?? r.private?.[kind];
    return [kind, ...(Array.isArray(held) ? [number(held[0]), number(held[1])] : [held ?? 'unavailable', ''])];
  });
  lines.push(...table([['kind', 'layers', 'pixels'], ...kinds], [false, true, true]));
  const rows = renderRows(r).sort((a, b) => b.pixels - a.pixels || b.shown - a.shown || b.count - a.count);
  if (rows.length) {
    lines.push('', `rows with the most pixels (${Math.min(rows.length, ROWS_SHOWN)} of ${rows.length}; --json lists them all):`);
    const shown = rows.slice(0, ROWS_SHOWN).map(row => [
      row.kind,
      row.place,
      nodeName(row.node),
      `${row.shown} of ${row.count}`,
      number(row.pixels),
      `${row.top} to ${Math.round((row.top + row.height) * 10) / 10}`,
    ]);
    lines.push(...table([['kind', 'place', 'node', 'shown', 'pixels', 'y (pt)'], ...shown], [false, false, false, true, true, false]));
  }
  return lines.join('\n');
}

function table(rows, right) {
  const widths = rows[0].map((_, i) => Math.max(...rows.map(row => String(row[i]).length)));
  return rows.map(row =>
    row.map((cell, i) => (right[i] ? String(cell).padStart(widths[i]) : String(cell).padEnd(widths[i]))).join('  ').trimEnd(),
  );
}

/** The layers of `kind` a reply's window shows and their pixels, in the followed scroller's content when `content`,
 * without the rows of the nodes `except` names, and those nodes' share, the most pixels first. The rows' pixels are
 * summed and then rounded, so a budget over every row agrees with the reply's `features`. */
function renderCount(r, { kind, content = false, except = [] }) {
  const rows = renderRows(r).filter(row => row.kind === kind && row.shown > 0 && (!content || row.place === 'content') && !except.includes(row.node));
  const byNode = new Map();
  for (const row of rows) {
    const held = byNode.get(row.node) ?? { node: row.node, shown: 0, hundredths: 0 };
    held.shown += row.shown;
    held.hundredths += hundredths(row.pixels);
    byNode.set(row.node, held);
  }
  return {
    shown: rows.reduce((n, row) => n + row.shown, 0),
    pixels: wholePixels(rows.reduce((n, row) => n + hundredths(row.pixels), 0)),
    nodes: [...byNode.values()].map(({ hundredths, ...n }) => ({ ...n, pixels: wholePixels(hundredths) })).sort((a, b) => b.pixels - a.pixels || b.shown - a.shown),
  };
}

// A row's pixels are whole hundredths of a device pixel, which add up the same in any order, as the host's `features`
// sum them (RenderInventoryIOS.swift); a budget rounds the sum once, half up
const hundredths = pixels => Math.round(pixels * 100);
const wholePixels = h => Math.floor((h + 50) / 100);

/** An authored test's `expect render` step, as compiled: null when it holds, else why not. */
export async function expectRender(s, st) {
  return renderExpectation(await s.render({ scroller: st.scroller }), st);
}

/** `expect render <kind> [in "<scroller>"] [except "<name>" …] [pixels] (== | <=) <n>`, as compiled
 * (`{kind, scroller, except, pixels, compare, value}`), over a `perf render` reply: null when it holds, else why not. */
export function renderExpectation(r, st) {
  const except = st.except ?? [];
  // A budget read before the screen settled could pass on what is still to come
  const pending = unsettled(r);
  if (pending.length) return `the screen did not settle, so its inventory holds no budget: ${pending.join(', ')}`;
  if (r.private?.[st.kind] === 'unavailable') return `this build cannot tell ${st.kind} layers, which only a development build names`;
  const found = renderCount(r, { kind: st.kind, content: st.scroller != null, except });
  const got = st.pixels ? found.pixels : found.shown;
  if (st.compare === '<=' ? got <= st.value : got === st.value) return null;
  const where = [st.scroller != null ? ` in ${JSON.stringify(st.scroller)}'s content` : '', except.length ? ` except ${except.map(n => JSON.stringify(n)).join(' ')}` : ''].join('');
  const nodes = found.nodes.slice(0, 5).map(n => `${nodeName(n.node)} (${n.shown} shown, ${number(n.pixels)} px)`);
  const more = found.nodes.length > 5 ? `, and ${plural(found.nodes.length - 5, 'more node')}` : '';
  return `expected ${st.kind}${st.pixels ? ' pixels' : ' layers shown'}${where} ${st.compare} ${number(st.value)}; found ${plural(found.shown, 'layer')} over ${number(found.pixels)} px${nodes.length ? `: ${nodes.join(', ')}${more}` : ''}`;
}
