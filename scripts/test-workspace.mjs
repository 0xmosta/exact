// What a throwaway Cargo workspace a test builds needs to be like the real one.
import { createHash } from 'node:crypto';
import { copyFileSync, mkdirSync, writeFileSync } from 'node:fs';
import { resolve } from 'node:path';

/** `dir` with the repository's toolchain pin, as an exact2 root or app has: Cargo
 *  outside this checkout otherwise needs a rustup default, which a machine need not
 *  configure. Returns `dir`. */
export function pinned(dir) {
  copyFileSync(resolve(import.meta.dir, '../rust-toolchain.toml'), resolve(dir, 'rust-toolchain.toml'));
  return dir;
}

/** A Cargo home under `root` whose crates.io is a directory of the crates a test publishes, so a resolution needs
 *  no network and sees only those versions. `publish` takes the checksum a lock records for the crate, for one
 *  that stands for a version a real lock holds. */
export function directoryRegistry(root) {
  const manifest = (name, version) => `[package]\nname = "${name}"\nversion = "${version}"\nedition = "2021"\n[lib]\npath = "lib.rs"\n`;
  const home = resolve(root, 'cargo-home'), vendor = resolve(root, 'registry');
  const env = {...process.env, CARGO_HOME:home, CARGO_NET_OFFLINE:'true'};
  const publish = (name, version, dependencies = '', checksum) => {
    const dir = resolve(vendor, name + '-' + version);
    const toml = manifest(name, version) + '[dependencies]\n' + dependencies;
    mkdirSync(dir, {recursive:true});
    writeFileSync(resolve(dir, 'lib.rs'), '');
    writeFileSync(resolve(dir, 'Cargo.toml'), toml);
    const packageChecksum = checksum ?? createHash('sha256').update(toml).digest('hex');
    writeFileSync(resolve(dir, '.cargo-checksum.json'), JSON.stringify({files:{}, package:packageChecksum}));
  };
  mkdirSync(home);
  writeFileSync(resolve(home, 'config.toml'), `[source.crates-io]\nreplace-with = "fixture"\n[source.fixture]\ndirectory = ${JSON.stringify(vendor)}\n`);
  pinned(root);
  return {env, manifest, publish};
}
