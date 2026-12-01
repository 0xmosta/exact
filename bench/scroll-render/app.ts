// The scroll render bench's data (LLP 1144 D7): the case `run.mjs` wrote for this launch, and the rows of its screen,
// built from the fixture both apps share (fixture/rows.json, assets/pictures/pictures.json). The UIKit twin builds
// the same rows (uikit/App.swift, `buildRows(for:)`).
import type { Answer, Result, Storage } from './app.contract.d.ts';
import fixture from './fixture/rows.json';
import pictures from './assets/pictures/pictures.json';

export const grants = 'fs.read app:/data/case.json';

type Bench = Result<'benchCase'>;
type Row = Bench['rows'][number];
type Spec = { name: string; screen: string; space?: string; ink?: string; container?: string; variant?: string; inks: { css: string }[]; replaceAt: number[] };

const CASE = 'app:/data/case.json';
const EXTENSION: Record<string, string> = { gainmap: 'heic' };
const picture = (space: string, size: string, n: number) => {
  const count = pictures.pictures.filter((p) => p.space === space && p.size === size).length;
  return `assets/pictures/${space}-${size}-${n % count}.${EXTENSION[space] ?? 'png'}`;
};
const blank = { kind: '', parts: [] as string[], label: '', picture: '', file: '' };

/** Each screen's rows, in order: what a row shows, by its kind, and the file name of its picture */
export function rows(spec: Spec): Row[] {
  return built(spec).map((r) => ({ ...r, file: r.picture.split('/').pop() ?? '' }));
}

function built(spec: Spec): Row[] {
  const text = fixture.rows.map((r, index) => ({ ...blank, id: r.id, index, kind: r.kind, parts: r.parts, label: r.parts.join('') }));
  const space = spec.space ?? 'srgb';
  const each = (n: number, kinds: string[], make: (i: number, kind: string) => Partial<Row>) =>
    Array.from({ length: n }, (_, i) => ({ ...blank, id: `r${i}`, index: i, kind: kinds[i % kinds.length], ...make(i, kinds[i % kinds.length]) }));
  switch (spec.screen) {
    case 'text': return text;
    case 'pictures': return each(48, ['small', 'large', 'cover'], (i, kind) => ({
      picture: picture(space, kind === 'large' ? 'large' : 'small', Math.floor(i / 3)), label: `Picture ${i}: ${space} ${kind}` }));
    case 'colours': return each(60, ['solid', 'linear', 'conic'], (i, kind) => ({ label: `Colour ${i}: ${kind}` }));
    case 'effects': return each(60, ['box-shadow', 'card', 'hairline', 'material', 'group'], (i, kind) => ({ label: `Effect ${i}: ${kind}` }));
    case 'mixed': return each(96, ['text', 'picture'], (i, kind) => kind === 'text'
      ? { parts: text[i].parts, label: text[i].parts.join('') }
      : { picture: picture('srgb', i % 4 === 1 ? 'large' : 'small', i), label: `Picture ${i}: srgb` });
    case 'changing': return each(96, ['changing'], (i) => ({ label: `Row ${i}` }));
    case 'calibration-base': case 'calibration': return text.slice(0, 20);
    default: return [];
  }
}

async function benchCase(storage: Storage): Promise<Bench> {
  const bytes = await storage.fs.readFile(CASE);
  const spec = JSON.parse(new TextDecoder().decode(new Uint8Array(bytes))) as Spec;
  return {
    ready: true, name: spec.name, screen: spec.screen, container: spec.container ?? 'scroll', variant: spec.variant ?? '',
    single: spec.ink !== 'runs', inks: spec.inks.map((i) => i.css), rows: rows(spec), replaceAt: spec.replaceAt,
  };
}

export const answer: Answer = (source, _args, _store, storage) => {
  if (source === 'benchCase') return benchCase(storage);
  throw new Error(`Scroll Render has no source ${source}`);
};
