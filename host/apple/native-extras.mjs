// What the app's native Apple code (Swift modules, launch/service Swift, SwiftPM dependencies, and authored Rust
// entry) is generated and compiled from, as one digest.
//
// A repack base stamps it in its receipt (build.nativeExtras); a repack recomputes it after its bake and
// refuses when it differs. The Contract and TypeScript reach these binaries without changing compat.json: a `use` or
// import of a package with an Apple implementation composes that package's Swift into ExactAppModules, app.json's
// `launch` modules link into the executable and service dylibs, `host.<os>.swiftPackages` and `Package.resolved` build
// ExactSwiftDependencies, and authored `apple/`/`ios/` crates compile directly into the Rust staticlib.
import { createHash } from 'node:crypto';
import { existsSync, lstatSync, readdirSync, readFileSync, readlinkSync, realpathSync } from 'node:fs';
import { basename, dirname, relative, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { appleImplementations } from '../../js/bake/src/typescript.mjs';
import { nativePackageConfig } from '../../js/bake/src/package-config.mjs';
import { launchModules } from '../../scripts/launch-modules.mjs';
import { nativePackages, swiftPackageInventories, xcframeworkSliceDigest } from '../../scripts/package-libraries.mjs';
import { dependencyTables, within } from '../../scripts/paths.mjs';
import { baseManifest } from '../../scripts/variants.mjs';
import { experimental } from './toolchain.mjs';
import { fitLinkedSections, reserveLinkedPlan } from './sections.mjs';
import { widgetsDigest } from './widgets.mjs';

const CHECKOUT = realpathSync(resolve(fileURLToPath(new URL('../..', import.meta.url))));
const TREE_DEPTH_LIMIT = 32;
const LOCAL_CRATE_LIMIT = 64;

/** Experimental (`EXACT_EXPERIMENTAL=1`): whether an iPhone development archive, or an iOS simulator development
 * build, is one repack.mjs can rebuild from a later bake. Its executable links the plan's sections with room to spare
 * (an app with widgets links its plan into its own ExactCore, which reserves room already), and its receipt records
 * repackReceipt. A production archive reserves room only when its build opts in. */
export const repackBase = ({ ios, tv, device, ipa, developmentArchive, distribution = false, productionBase = false }, env = process.env) =>
  !!(ios && !tv && (productionBase
    ? device && ipa && distribution && !developmentArchive
    : (device ? ipa && developmentArchive : !ipa) && !distribution && env.EXACT_UPDATE_TRUST !== 'production' && experimental(env)));
/** The linked plan directory a repack base links from: its sections reserved (sections.mjs). */
export const reservedPlan = (dir, base) => dir && base ? reserveLinkedPlan(dir) : dir;
/** A repack base's plan, fitted into its reserved sections after the link. */
export const fitReservedPlan = (executable, dir) => fitLinkedSections(executable, Object.fromEntries([['plan', 'app.plan'], ['compat', 'compat.json'], ['bytecode', 'app.hbc']].map(([section, file]) => [section, readFileSync(resolve(dir, file))])));
/** What a repack must find unchanged in its base's receipt: the native inputs digest and, for an app with widgets,
 * what the extension's binary is generated from (widgetsDigest, over the packaged extension kinds). */
export const repackReceipt = (app, graph, widgetKinds = null, options = {}) => ({ nativeExtras: nativeExtras(app, 'ios', graph.extensions, graph.contractSources, options), ...(widgetKinds ? { widgets: widgetsDigest(app, widgetKinds) } : {}) });

/** Link inputs of the device slices, including the resources of each embedded framework. */
export function repackFrameworkInputs(app) {
  return app.modulesFor('ios').frameworks.map(path =>
    [basename(path), ...xcframeworkSliceDigest(path, { platform: 'ios', arch: 'arm64' })]);
}

const sha = (bytes) => createHash('sha256').update(bytes).digest('hex');
/** An absent app privacy manifest and a supplied one are distinct inputs to bundle assembly. */
export const privacyDigest = ({ bytes }) => bytes === null ? null : sha(Buffer.from(bytes, 'base64'));
const canonical = (value) => Array.isArray(value) ? `[${value.map(canonical).join(',')}]` : value && typeof value === 'object' ? `{${Object.keys(value).sort().map(key => `${JSON.stringify(key)}:${canonical(value[key])}`).join(',')}}` : JSON.stringify(value ?? null);

/** Digest every file, directory and symlink under `root`, excluding build output directories. */
function sourceTreeDigest(root) {
  const realRoot = realpathSync(root);
  const hash = createHash('sha256');
  const walk = (dir, depth) => {
    if (depth > TREE_DEPTH_LIMIT) throw new Error(`${dir}: directory nesting exceeds ${TREE_DEPTH_LIMIT}`);
    for (const name of readdirSync(dir).sort()) {
      if (name === 'target' || name === '.git') continue;
      const path = resolve(dir, name), at = relative(root, path), info = lstatSync(path);
      if (info.isSymbolicLink()) {
        const target = readlinkSync(path);
        const resolved = existsSync(path) ? realpathSync(path) : null;
        if (!resolved || !within(realRoot, resolved)) throw new Error(`${path}: symlink escapes ${root}`);
        hash.update(JSON.stringify(['link', at, target]));
      } else if (info.isDirectory()) {
        hash.update(JSON.stringify(['directory', at]));
        walk(path, depth + 1);
      } else if (info.isFile()) {
        hash.update(JSON.stringify(['file', at, sha(readFileSync(path))]));
      } else {
        throw new Error(`${path} is neither a file, directory nor symlink`);
      }
    }
  };
  walk(root, 0);
  return hash.digest('hex');
}

/** Fingerprint the Rust crate Cargo compiles for the Apple target: an authored `ios/` or `apple/` crate (plus any
 * local path dependencies outside this checkout and authored workspace manifests), or the generated shell's inputs. */
function rustEntryDigest(app) {
  const kind = existsSync(resolve(app.dir, 'ios/Cargo.toml')) ? 'ios' : existsSync(resolve(app.dir, 'apple/Cargo.toml')) ? 'apple' : null;
  if (!kind) {
    const rootCargo = resolve(app.dir, 'Cargo.toml');
    return {
      authored: false,
      preload: Object.keys(app.manifest?.preload ?? {}).length > 0,
      native: nativePackages(app.dir).map(pkg => pkg.name).sort(),
      ...(existsSync(rootCargo) ? { rootCargo: sha(readFileSync(rootCargo)) } : {}),
    };
  }
  const crateDir = resolve(app.dir, kind);
  const realCrate = realpathSync(crateDir);
  const seen = new Set([realCrate]), queue = [realCrate], deps = [];
  while (queue.length) {
    if (seen.size > LOCAL_CRATE_LIMIT) throw new Error(`${crateDir}: local path dependency graph exceeds ${LOCAL_CRATE_LIMIT} crates`);
    const current = queue.shift();
    const manifestPath = resolve(current, 'Cargo.toml');
    if (!existsSync(manifestPath)) continue;
    const doc = Bun.TOML.parse(readFileSync(manifestPath, 'utf8'));
    for (const [, table] of dependencyTables(doc)) {
      for (const dep of Object.values(table)) {
        if (typeof dep?.path !== 'string') continue;
        const next = resolve(current, dep.path);
        const real = existsSync(next) ? realpathSync(next) : null;
        if (!real) { deps.push([relative(app.dir, next), 'missing']); continue; }
        if (within(CHECKOUT, real) || seen.has(real)) continue;
        seen.add(real);
        queue.push(real);
        deps.push([relative(app.dir, real), sourceTreeDigest(real)]);
      }
    }
  }
  deps.sort(([a], [b]) => a.localeCompare(b));
  const workspace = ['Cargo.toml', 'Cargo.lock']
    .filter(name => existsSync(resolve(app.dir, name)))
    .map(name => [name, sha(readFileSync(resolve(app.dir, name)))]);
  // An authored workspace above app.dir outside this checkout owns its Cargo.toml and Cargo.lock.
  const realApp = realpathSync(app.dir);
  if (!within(CHECKOUT, realApp)) {
    for (let dir = dirname(realApp); ; dir = dirname(dir)) {
      const manifest = resolve(dir, 'Cargo.toml');
      if (existsSync(manifest) && readFileSync(manifest, 'utf8').includes('[workspace]')) {
        workspace.push(['../Cargo.toml', sha(readFileSync(manifest))]);
        const lock = resolve(dir, 'Cargo.lock');
        if (existsSync(lock)) workspace.push(['../Cargo.lock', sha(readFileSync(lock))]);
        break;
      }
      if (dirname(dir) === dir) break;
    }
  }
  return {
    authored: true, kind, crate: sourceTreeDigest(crateDir),
    ...(deps.length ? { deps } : {}),
    ...(workspace.length ? { workspace } : {}),
  };
}

/** Apple targets the app ships, matching compose.mjs `appleTargets` for combined SwiftPM graph discovery. */
function swiftPackageTargets(app) {
  const base = app?.manifest?.[baseManifest] ?? app?.manifest;
  const keys = [base?.host, base?.deploy?.store, base?.deploy?.binaries].flatMap(table => Object.keys(table ?? {}));
  if (keys.length) return [...(keys.includes('ios') ? ['ios', 'tvos'] : []), ...(keys.includes('macos') ? ['macos'] : [])];
  const authored = kinds => Boolean(app?.dir) && kinds.some(k => existsSync(resolve(app.dir, k, 'Cargo.toml')));
  return [...(authored(['apple', 'ios', 'tvos']) ? ['ios', 'tvos'] : []), ...(authored(['macos']) ? ['macos'] : [])];
}

const normalizeSwiftPackages = (list) => (list ?? []).map(item => ({
  ...item,
  ...(Array.isArray(item?.products) ? { products: [...new Set(item.products)].sort() } : {}),
}));

/** Digest app-declared SwiftPM packages, cross-target SwiftPM package declarations, and Package.resolved. */
function swiftPackagesDigest(app, platform, implementations, extensions, contractSources) {
  const host = Object.fromEntries(['ios', 'macos']
    .map(os => [os, normalizeSwiftPackages(app.manifest?.host?.[os]?.swiftPackages)])
    .filter(([, values]) => values.length));
  const ownHas = Object.keys(host).length > 0 || implementations.some(impl => impl.swiftPackages?.length);
  if (!ownHas) return null;
  const extraImpls = [];
  const extraShipped = [];
  if (extensions) {
    for (const target of swiftPackageTargets(app)) {
      if (target === platform) continue;
      const other = appleImplementations(app.dir, target, extensions, contractSources);
      for (const impl of other) {
        if (impl.swiftPackages?.length) extraImpls.push([target, impl.extension, normalizeSwiftPackages(impl.swiftPackages)]);
      }
      for (const row of swiftPackageInventories(app, other, target)) extraShipped.push(row.identity);
    }
  }
  const hasRemote = Object.values(host).flat().some(p => p?.url)
    || implementations.some(impl => impl.swiftPackages?.some(p => p?.url))
    || extraImpls.some(([, , list]) => list.some(p => p?.url));
  const lockPath = resolve(app.dir, 'Package.resolved');
  const lock = hasRemote ? (existsSync(lockPath) ? sha(readFileSync(lockPath)) : 'missing') : null;
  return {
    ...(Object.keys(host).length ? { host } : {}),
    ...(extraImpls.length ? { extraImpls } : {}),
    ...(extraShipped.length ? { extraShipped } : {}),
    ...(lock !== null ? { lock } : {}),
  };
}

export function nativeExtras(app, platform = 'ios', extensions, contractSources = [], { release = false, env = process.env } = {}) {
  // Paths say where a checkout is, not what it holds: every file is named by where it is in its package or app,
  // and by its bytes.
  const named = (value) => typeof value === 'string' && value.startsWith('/') ? (existsSync(value) ? `${basename(value)}:${sha(readFileSync(value))}` : `missing:${basename(value)}`) : Array.isArray(value) ? value.map(named) : value && typeof value === 'object' ? Object.fromEntries(Object.entries(value).map(([k, v]) => [k, named(v)])) : value;
  // An implementation's package root is a directory, which has no bytes to name: a Swift package it ships by path is
  // named by its files instead, as the build's inputs name it (swiftPackageInventories).
  const implementations = appleImplementations(app.dir, platform, extensions, contractSources);
  const packages = implementations.map(({ swiftPackageRoot, ...impl }) => named(impl));
  const shipped = swiftPackageInventories(app, implementations, platform).map(row => row.identity);
  const swiftPackages = swiftPackagesDigest(app, platform, implementations, extensions, contractSources);
  const launch = app.manifest?.launch?.length
    ? launchModules(app.dir, app.manifest, ['apple']).map(m => ({
      name: m.name,
      launch: m.launch.map(file => [basename(file), sha(readFileSync(file))]),
      service: m.service.map(file => [basename(file), sha(readFileSync(file))]),
    }))
    : [];
  const modules = app.modulesFor(platform);
  const own = (modules.apple ?? []).map(file => [relative(app.dir, file), sha(readFileSync(file))]);
  const frameworks = (modules.frameworks ?? []).map(file => relative(app.dir, file));
  const composing = packages.length > 0 || own.length > 0;
  const forma = composing && existsSync(`${app.dir}/app.forma`) ? sha(readFileSync(`${app.dir}/app.forma`)) : null;
  const link = composing && app.manifest?.host?.[platform]?.link?.length ? app.manifest.host[platform].link : [];
  // The packages' configuration, using the same release/development mode as compose.mjs `appleConfig`.
  const config = composing ? nativePackageConfig(app.manifest, platform, env, !release) : {};
  const rustEntry = rustEntryDigest(app);
  const designCompatible = Boolean(app.manifest?.host?.[platform]?.designRequiresCompatibility);
  return sha(canonical({
    version: 2,
    packages, own, frameworks, composing, forma,
    data: composing ? app.manifest.data ?? null : null,
    tags: modules.tags ?? [],
    rustEntry,
    ...(link.length ? { link } : {}),
    ...(Object.keys(config).length ? { config } : {}),
    ...(shipped.length ? { shipped } : {}),
    ...(swiftPackages ? { swiftPackages } : {}),
    ...(launch.length ? { launch } : {}),
    ...(designCompatible ? { designCompatible: true } : {}),
  }));
}
