// Each generation holds one build directory's registry units under <profile>/build/<package>/<hash>/.
// Cargo validates every copied fingerprint. A rebuilt copied unit is a failed warm.
// Path packages and their dependants remain private to each game target.
import { createHash } from 'node:crypto';
import { spawnSync } from 'node:child_process';
import { existsSync, readFileSync, readdirSync, realpathSync, rmSync, writeFileSync } from 'node:fs';
import { homedir } from 'node:os';
import { dirname, resolve } from 'node:path';
import { cargoUnits, makeCrateGeneration, profileFingerprints, takeCrateProfile } from '../../scripts/kept-crates.mjs';

/** What stands for the target directory in a kept `.d` file. */
const TARGET = '@exact-target@', BUILD = '@exact-build@';

const text = (path) => { try { return readFileSync(path, 'utf8'); } catch { return null; } };
const names = (dir) => { try { return readdirSync(dir); } catch { return []; } };

/** The registry packages of `lock` that hold nothing of a checkout: see the file comment. */
export function registryPackages(lock) {
  const packages = Bun.TOML.parse(readFileSync(lock, 'utf8')).package ?? [];
  const tainted = new Set(packages.filter(p => !p.source?.startsWith('registry+')).map(p => p.name));
  // A lock names a dependency by name, and by version where two share it: by name alone here, so either taints both.
  for (let grew = true; grew;) {
    grew = false;
    for (const p of packages) if (!tainted.has(p.name) && (p.dependencies ?? []).some(dep => tainted.has(dep.split(' ')[0]))) { tainted.add(p.name); grew = true; }
  }
  return new Set(packages.filter(p => p.source?.startsWith('registry+') && !tainted.has(p.name)).map(p => p.name));
}

/** Compiler identity and effective flags, without a game's directory or authored inputs. */
export function gameCrateKey({channel,profile,triple,rustc,flags,strip,env = {}}) {
  const names = ['RUSTFLAGS','CARGO_ENCODED_RUSTFLAGS','RUSTC','RUSTC_WRAPPER','RUSTC_WORKSPACE_WRAPPER','RUSTC_BOOTSTRAP','RUSTUP_TOOLCHAIN','CARGO_INCREMENTAL','CARGO_BUILD_RUSTFLAGS',
    ...Object.keys(env).filter(name => name.startsWith('CARGO_PROFILE_') || name.startsWith('CARGO_TARGET_') && name.endsWith('_RUSTFLAGS')).sort()];
  return createHash('sha256').update(JSON.stringify({channel,profile,triple,rustc,flags,strip,
    environment:Object.fromEntries(names.map(name => [name,env[name] ?? null]))})).digest('hex');
}

/** Resolve existing ancestors too: Cargo may spell /tmp as /private/tmp on macOS. */
function canonical(path) {
  try { return realpathSync(path); }
  catch (error) {
    if (error.code !== 'ENOENT') throw error;
    return resolve(canonical(dirname(path)), path.slice(dirname(path).length + 1));
  }
}
/** Cargo metadata, not app.target or an environment override, owns both directories. */
function placement(metadata) {
  const target = metadata.target_directory, build = metadata.build_directory;
  if (!target || !build) throw new Error('Cargo metadata must resolve target_directory and build_directory');
  // Shared directories name intermediates, including their symlink spellings.
  const product = canonical(target), intermediate = canonical(build);
  const productToken = product === intermediate ? BUILD : TARGET;
  const pairs = [[build, BUILD], [intermediate, BUILD], [target, productToken], [product, productToken]];
  return { target: intermediate,
    keep: pairs.sort(([a], [b]) => b.length - a.length),
    take: [[BUILD, intermediate], [TARGET, product]],
    plain: pairs.every(([path]) => /^[\w./+@-]+$/.test(path)) };
}

/** Registry generations for a profile. Pass resolved Cargo metadata to take/keep.
 * Only fresh profile directories are seeded; existing host or target profiles
 * stay private and prevent publication. Both sides of a split Cargo directory layout are relocated. */
export function keptGameCrates({ root, env, profile, triple, flags, strip = false, directory = resolve(homedir(), '.cache/exact/game-crates') }) {
  const idle = { take() {}, keep() {} };
  if (typeof Bun === 'undefined') return idle;
  const channel = env.RUSTUP_TOOLCHAIN ?? /channel\s*=\s*"([^"]+)"/.exec(text(resolve(root, 'rust-toolchain.toml')) ?? '')?.[1];
  if (!channel || !/^[\w.+-]+$/.test(channel)) return idle;
  const compiler = spawnSync(env.RUSTC ?? 'rustc', ['-vV'], {cwd:root, env, encoding:'utf8'});
  if (compiler.status !== 0) throw new Error('rustc -vV failed');
  const key = gameCrateKey({channel,profile,triple,rustc:compiler.stdout,flags,strip,env});
  const store = resolve(directory, channel, profile, triple, key);
  const generations = (kind) => names(resolve(store, kind)).filter(name => name.startsWith('gen-')).sort();
  // Build dependencies and target units belong to the same generation.
  const profileDirs = (dir) => [profile, `${triple}/${profile}`].filter(d => existsSync(resolve(dir, d, 'build')));
  const stampOf = (target) => resolve(target, `kept-game-crates-${key}.json`);
  const warn = (what, error) => console.warn(`game/cache: ${what} (${error.message}); compiling as usual`);
  return {
    store, key,
    take(metadata, kind) {
      const restored = [];
      try {
        const paths = placement(metadata), target = paths.target;
        const newest = generations(kind).at(-1);
        if (!paths.plain || !newest) return;
        const kept = resolve(store, kind, newest);
        let units = 0;
        const skipped = [profile, `${triple}/${profile}`].filter(dir => existsSync(resolve(target, dir)));
        for (const dir of profileDirs(kept)) {
          const here = resolve(target, dir);
          if (skipped.includes(dir)) continue;
          restored.push(here);
          units += takeCrateProfile(resolve(kept, dir), here, paths.take);
        }
        if (!units) {
          for (const here of restored) rmSync(here, { recursive: true, force: true });
          return;
        }
        writeFileSync(stampOf(target), JSON.stringify({ from: newest, saw: {}, skipped }));
        console.log(`game/cache: ${target.replace(root + '/', '')} starts with the ${units} registry units this machine has compiled (${kept.replace(homedir(), '~')})`);
      } catch (error) {
        for (const here of restored) rmSync(here, { recursive: true, force: true });
        warn('no kept crates', error);
      }
    },
    keep(metadata, kind, lock) {
      try {
        const paths = placement(metadata), target = paths.target;
        if (!paths.plain) return;
        const stamp = JSON.parse(text(stampOf(target)) ?? '{}');
        // Target units may depend on private host build scripts or proc macros.
        if (stamp.skipped?.length) return;
        const dirs = profileDirs(target);
        const saw = Object.fromEntries(dirs.map(dir => [dir, profileFingerprints(resolve(target, dir))]));
        if (dirs.every(dir => stamp.saw?.[dir] === saw[dir])) return;
        const newest = generations(kind).at(-1);
        // A directory that compiled its crates apart from every generation is not of their line: its units with theirs would be the two builds.
        if (!stamp.from && newest) return;
        const registry = registryPackages(lock), has = (dir) => new Set(newest ? cargoUnits(resolve(store, kind, newest, dir)) : []);
        // This lock's registry units, and those it took, which another lock (an app outside the repository) may be the one to use.
        const mine = (dir, kept = has(dir)) => cargoUnits(resolve(target, dir)).filter(unit => registry.has(dirname(unit)) || kept.has(unit));
        let from = stamp.from ?? null;
        if (dirs.some(dir => { const kept = has(dir); return mine(dir, kept).some(name => !kept.has(name)); })) {
          from = makeCrateGeneration(resolve(store, kind), target, dirs, mine, paths.keep);
        }
        writeFileSync(stampOf(target), JSON.stringify({ from, saw, skipped: stamp.skipped }));
      } catch (error) { warn('this build\'s crates were not kept', error); }
    },
  };
}
