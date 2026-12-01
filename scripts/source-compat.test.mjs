import { spawnSync } from 'node:child_process';
import { generateKeyPairSync } from 'node:crypto';
import { existsSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { resolve } from 'node:path';
import { expect, test } from 'bun:test';
import { classifyArtifacts, runnerOwnedSource } from './app.mjs';
import { need } from './coverage.mjs';
import { EXE } from './paths.mjs';
import { streamCandidates } from './publisher.mjs';
import { RESERVED_SOURCES, retainBinarySources, sourceMissing } from './source-compat.mjs';

const canonical = (v) => (v === null || typeof v !== 'object'
  ? JSON.stringify(v)
  : Array.isArray(v)
    ? `[${v.map(canonical).join(',')}]`
    : `{${Object.keys(v).sort().map((k) => `${JSON.stringify(k)}:${canonical(v[k])}`).join(',')}}`);

const record = (...fields) => ({ kind: 'Record', fields: fields.map(([name, type]) => ({ name, type })) });
const option = (item) => ({ kind: 'Option', item });
const list = (item) => ({ kind: 'List', item });
const shape = (result, params = []) => ({ params, result });

const built = (...tools) => {
  const debug = resolve(import.meta.dir, '..', process.env.CARGO_TARGET_DIR || 'target', 'debug');
  const absent = tools.filter((tool) => !existsSync(resolve(debug, `${tool}${EXE}`)));
  return absent.length ? `${absent.join(' and ')} not built: cargo build ${absent.map((t) => `-p ${t}`).join(' ')}` : null;
};

function classifyWithSources(needSources, haveSources) {
  const inputs = { app: 'fixture', platform: 'ios', store: { L: 'A' }, keys: { test: 'public' } };
  const candidate = {
    trust: 'production',
    compat: { id: 'a'.repeat(32), inputs },
    binary: { sha256: 'bin' },
    graph: {
      sources: needSources,
      artifacts: [{ name: 'app.plan', kind: 'bundle', requires: { sources: needSources } }],
    },
  };
  const cohort = { version: 1, compat: { id: 'a'.repeat(32), inputs }, binary: 'bin', sources: haveSources };
  return classifyArtifacts(candidate, cohort, { id: 'test', public: 'public' });
}

test('runnerOwnedSource recognizes every reserved runner and geometry source', () => {
  for (const name of RESERVED_SOURCES) expect(runnerOwnedSource(name), name).toBe(true);
  expect(runnerOwnedSource('exactPage')).toBe(true);
  expect(runnerOwnedSource('exactGeometry')).toBe(true);
  expect(runnerOwnedSource('exactNativeChain')).toBe(true);
  expect(runnerOwnedSource('exactSafeAreaUnsettled')).toBe(true);
  expect(runnerOwnedSource('appSource')).toBe(false);
});

test('retainBinarySources keeps binary-bound sources and fails closed without replaceableSources', () => {
  const page = shape(record(['platform', 'String']));
  const pkg = shape('String');
  const rustOnly = shape('Number');
  const tsOnly = shape('String');
  const all = { exactPage: page, nativePkg: pkg, rustOnly, tsOnly };

  // Missing or invalid replaceableSources fails closed by retaining every source.
  expect(retainBinarySources(all, undefined)).toEqual(all);
  expect(retainBinarySources(all, null)).toEqual(all);
  expect(retainBinarySources(all, 'tsOnly')).toEqual(all);

  // Reserved sources stay even if mistakenly listed in replaceableSources; fixedSources stay too.
  expect(retainBinarySources(all, ['exactPage', 'rustOnly', 'tsOnly'], ['rustOnly'])).toEqual({
    exactPage: page,
    nativePkg: pkg,
    rustOnly,
  });

  // Dropping the last source omits the requirement; non-object sources return undefined.
  expect(retainBinarySources({ tsOnly }, ['tsOnly'])).toBeUndefined();
  expect(retainBinarySources({}, ['tsOnly'])).toBeUndefined();
  expect(retainBinarySources('embedded', ['tsOnly'])).toBeUndefined();
});

test('reserved sources admit dropped and reordered fields while refusing unseen fields and type changes', () => {
  const cohortPage = shape(record(['platform', 'String'], ['visibilityState', 'String'], ['frozen', 'Bool']));

  // Subset and reordered fields are admitted.
  expect(classifyWithSources({ exactPage: shape(record(['frozen', 'Bool'], ['platform', 'String'])) }, { exactPage: cohortPage }).bundle).toBe(true);
  expect(classifyWithSources({ exactPage: shape(record(['platform', 'String'])) }, { exactPage: cohortPage }).bundle).toBe(true);

  // Unseen field is refused with the field path and marked needsBinary.
  const added = classifyWithSources(
    { exactPage: shape(record(['platform', 'String'], ['lifecycle', 'String'])) },
    { exactPage: cohortPage },
  );
  expect(added.bundle).toBe(false);
  expect(added.needsBinary).toContain('app.plan: sources.exactPage.lifecycle (missing field)');

  // Changed scalar field type is refused with the field path.
  const wrongType = classifyWithSources(
    { exactPage: shape(record(['platform', 'Number'])) },
    { exactPage: cohortPage },
  );
  expect(wrongType.bundle).toBe(false);
  expect(wrongType.needsBinary).toContain('app.plan: sources.exactPage.platform (different field type)');

  // Absent reserved source on an older cohort is refused.
  const absent = classifyWithSources({ exactPage: shape(record(['platform', 'String'])) }, {});
  expect(absent.bundle).toBe(false);
  expect(absent.needsBinary).toContain('app.plan: sources.exactPage (missing source or different parameter/result shape)');
});

test('reserved sources check nested Option and List record fields recursively', () => {
  const cohortGeom = shape(
    record(
      ['available', 'Bool'],
      ['frame', option(record(['x', 'Number'], ['width', 'Number']))],
      ['regions', list(record(['name', 'String'], ['active', 'Bool']))],
    ),
    ['String'],
  );

  // Subset of nested fields inside Option and List is admitted.
  expect(classifyWithSources({
    exactGeometry: shape(
      record(['frame', option(record(['width', 'Number']))], ['regions', list(record(['name', 'String']))]),
      ['String'],
    ),
  }, { exactGeometry: cohortGeom }).bundle).toBe(true);

  // Added nested field inside Option is refused with its dotted path.
  const nestedOpt = classifyWithSources({
    exactGeometry: shape(record(['frame', option(record(['x', 'Number'], ['height', 'Number']))]), ['String']),
  }, { exactGeometry: cohortGeom });
  expect(nestedOpt.bundle).toBe(false);
  expect(nestedOpt.needsBinary).toContain('app.plan: sources.exactGeometry.frame.height (missing field)');

  // Added nested field inside List is refused with its list path.
  const nestedList = classifyWithSources({
    exactGeometry: shape(record(['regions', list(record(['name', 'String'], ['priority', 'Number']))]), ['String']),
  }, { exactGeometry: cohortGeom });
  expect(nestedList.bundle).toBe(false);
  expect(nestedList.needsBinary).toContain('app.plan: sources.exactGeometry.regions[].priority (missing field)');

  // Changing Option<Record> to Record is refused.
  const unwrapped = classifyWithSources({
    exactGeometry: shape(record(['frame', record(['x', 'Number'])]), ['String']),
  }, { exactGeometry: cohortGeom });
  expect(unwrapped.bundle).toBe(false);
  expect(unwrapped.needsBinary).toContain('app.plan: sources.exactGeometry.frame (different field type)');

  // Adding a parameter to exactGeometry is refused.
  const extraArg = classifyWithSources({
    exactGeometry: shape(record(['available', 'Bool']), ['String', 'String']),
  }, { exactGeometry: cohortGeom });
  expect(extraArg.bundle).toBe(false);
  expect(extraArg.needsBinary).toContain('app.plan: sources.exactGeometry (missing source or different parameter/result shape)');
});

test('reserved source conflicting field entries refuse cohorts matching only one and admit cohorts matching both', () => {
  const conflict = shape(record(['mode', 'String'], ['mode', 'Number']), ['String']);
  const oneSurface = shape(record(['mode', 'String']), ['String']);
  expect(sourceMissing('exactSurface', conflict, oneSurface, canonical)).toBe('.exactSurface.mode (different field type)');
  expect(sourceMissing('exactSurface', conflict, conflict, canonical)).toBeNull();
});

test('Live Activity sends allow app state-record evolution while guarding other parameters and result', () => {
  const idResult = record(['id', 'String']);
  const cohortStart = shape(idResult, ['String', record(['step', 'Number'])]);
  const updatedStart = shape(idResult, ['String', record(['step', 'Number'], ['label', 'String'])]);
  expect(sourceMissing('startActivity', updatedStart, cohortStart, canonical)).toBeNull();

  const cohortUpdate = shape(idResult, ['String', record(['step', 'Number'])]);
  const addedAlert = shape(idResult, ['String', record(['step', 'Number']), option('String')]);
  expect(sourceMissing('updateActivity', addedAlert, cohortUpdate, canonical)).toBe(
    '.updateActivity (missing source or different parameter/result shape)',
  );

  const nonRecordState = shape(idResult, ['String', 'String']);
  expect(sourceMissing('startActivity', nonRecordState, cohortStart, canonical)).toBe(
    '.startActivity (missing source or different parameter/result shape)',
  );
});

test('non-reserved sources retain strict exact shape equality and deep shapes fail bounded', () => {
  const a = shape(record(['x', 'Number'], ['y', 'Number']));
  const b = shape(record(['y', 'Number'], ['x', 'Number']));
  expect(sourceMissing('nativeData', b, a, canonical)).toBe('.nativeData (missing source or different parameter/result shape)');
  expect(sourceMissing('nativeData', a, a, canonical)).toBeNull();

  let deep = 'String';
  for (let i = 0; i < 135; i++) deep = option(deep);
  expect(sourceMissing('exactPage', shape(deep), shape(deep), canonical)).toBe(
    '.exactPage (missing source or different parameter/result shape)',
  );
});

need('fixture', built('exact-js-bake', 'exact-bake'))('real TypeScript push refuses unseen reserved fields (including multi-reader) while admitting new TypeScript sources', async () => {
  const target = resolve(import.meta.dir, '..', process.env.CARGO_TARGET_DIR || 'target', 'debug');
  const tools = { graph: resolve(target, `exact-bake${EXE}`), typescript: resolve(target, `exact-js-bake${EXE}`) };
  const root = mkdtempSync(resolve(tmpdir(), 'exact-ts-reserved-'));
  const production = { ...process.env, EXACT_UPDATE_TRUST: 'production', EXACT_GAME_PROOF_PROFILE: 'release' };
  const { publicKey } = generateKeyPairSync('ed25519');
  const raw = publicKey.export({ type: 'spki', format: 'der' }).subarray(-32).toString('base64');
  const app = {
    id: 'fixture',
    name: 'fixture',
    displayName: 'Fixture',
    dir: root,
    target: root,
    manifest: { app: { id: 'fixture', name: 'Fixture' }, deploy: { signing: { key: 'test', keys: { test: raw } } } },
  };
  const key = { id: 'test', public: raw };
  const bakeCohort = (contractSource, tsSource) => {
    writeFileSync(resolve(root, 'app.json'), JSON.stringify({ name: 'fixture', app: { id: 'fixture', name: 'Fixture' }, deploy: { signing: { key: 'test', keys: { test: raw } } } }));
    writeFileSync(resolve(root, 'app.contract'), contractSource);
    writeFileSync(resolve(root, 'app.ts'), tsSource);
    const out = mkdtempSync(resolve(root, 'cohort-bake-'));
    rmSync(out, { recursive: true });
    const baked = spawnSync(tools.typescript, [root, '--out', out], { env: production, encoding: 'utf8' });
    expect(baked.status, baked.stderr).toBe(0);
    const compatRun = spawnSync(tools.graph, ['compat', root, '--platform', 'ios', '--target', 'aarch64-apple-ios', '--json', '--grants', ''], { env: production, encoding: 'utf8' });
    expect(compatRun.status, compatRun.stderr).toBe(0);
    const compat = JSON.parse(compatRun.stdout);
    const compatFile = resolve(out, 'compat.json');
    writeFileSync(compatFile, JSON.stringify(compat));
    const graphRun = spawnSync(tools.graph, ['graph', resolve(out, 'app.plan'), compatFile, 'aarch64-apple-ios', root], { env: production, encoding: 'utf8' });
    expect(graphRun.status, graphRun.stderr).toBe(0);
    const graph = JSON.parse(graphRun.stdout);
    return { version: 1, compat, binary: 'binary', sources: graph.sources };
  };
  const candidateFor = async (cohort, contractSource, tsSource) => {
    writeFileSync(resolve(root, 'app.contract'), contractSource);
    writeFileSync(resolve(root, 'app.ts'), tsSource);
    const stream = { channel: 'prod', compatibilityId: cohort.compat.id };
    const [update] = await streamCandidates(app, {}, [{ stream, head: { assets: [] }, cohort, platform: 'ios' }], production, { tools });
    expect(update.reason).toBeUndefined();
    return update;
  };
  try {
    const initialContract = 'shape Page\n  platform: string\ncomponent App\n  resource page = exactPage() as shape Page\n  resource title = title() as shape string\n  view\n    column\n      text page.platform\n      text title\n';
    const initialTs = "export const appId = 'fixture';\nexport const grants = '';\nexport const answer = (name: string) => name === 'title' ? 'hello' : '';\n";
    const cohort = bakeCohort(initialContract, initialTs);

    // 1. Adding a brand-new TypeScript data source while keeping the same reserved field is admitted.
    const addedTsContract = 'shape Page\n  platform: string\ncomponent App\n  resource page = exactPage() as shape Page\n  resource title = title() as shape string\n  resource greeting = greeting() as shape string\n  view\n    column\n      text page.platform\n      text title\n      text greeting\n';
    const addedTs = "export const appId = 'fixture';\nexport const grants = '';\nexport const answer = (name: string) => name === 'greeting' ? 'hi' : 'hello';\n";
    const update1 = await candidateFor(cohort, addedTsContract, addedTs);
    expect(classifyArtifacts(update1.build, cohort, key).bundle).toBe(true);

    // 2. Reading an unseen reserved-source field on exactPage is refused as needing a new binary.
    const addedFieldContract = 'shape Page\n  platform: string\n  frozen: bool\ncomponent App\n  resource page = exactPage() as shape Page\n  resource title = title() as shape string\n  view\n    column\n      text page.platform\n      text (page.frozen ? "frozen" : title)\n';
    const update2 = await candidateFor(cohort, addedFieldContract, initialTs);
    const check2 = classifyArtifacts(update2.build, cohort, key);
    expect(check2.bundle).toBe(false);
    expect(check2.needsBinary).toContain('app.plan: sources.exactPage.frozen (missing field)');

    // 3. Adding a second exactPage reader for the unseen field cannot bypass the check.
    const secondReaderContract = 'shape PageA\n  platform: string\nshape PageB\n  frozen: bool\ncomponent App\n  resource a = exactPage() as shape PageA\n  resource b = exactPage() as shape PageB\n  resource title = title() as shape string\n  view\n    column\n      text a.platform\n      text (b.frozen ? "frozen" : title)\n';
    const update3 = await candidateFor(cohort, secondReaderContract, initialTs);
    const check3 = classifyArtifacts(update3.build, cohort, key);
    expect(check3.bundle).toBe(false);
    expect(check3.needsBinary).toContain('app.plan: sources.exactPage.frozen (missing field)');

    // 4. A binary whose cohort has { platform, visibilityState, frozen } admits a reordered subset { frozen, platform }.
    const widerCohort = bakeCohort(
      'shape Page\n  platform: string\n  visibilityState: string\n  frozen: bool\ncomponent App\n  resource page = exactPage() as shape Page\n  resource title = title() as shape string\n  view\n    column\n      text page.platform\n      text page.visibilityState\n      text (page.frozen ? "frozen" : title)\n',
      initialTs,
    );
    const subsetContract = 'shape Page\n  frozen: bool\n  platform: string\ncomponent App\n  resource page = exactPage() as shape Page\n  resource title = title() as shape string\n  view\n    column\n      text page.platform\n      text (page.frozen ? "frozen" : title)\n';
    const update4 = await candidateFor(widerCohort, subsetContract, initialTs);
    expect(classifyArtifacts(update4.build, widerCohort, key).bundle).toBe(true);
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
}, 60000);
