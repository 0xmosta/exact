import { spawnSync } from 'node:child_process';
import { resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { assertOwnTarget } from './paths.mjs';
import { refuse } from './deploy-signing.mjs';

const root = fileURLToPath(new URL('../', import.meta.url));
let verifier;

function exactBake() {
  const target = resolve(root, process.env.CARGO_TARGET_DIR ?? 'target');
  if (verifier?.target === target) return verifier.binary;
  assertOwnTarget(target, root);
  const built = spawnSync('cargo', ['build', '--quiet', '--locked', '--offline', '-p', 'exact-bake', '--bin', 'exact-bake',
    '--target-dir', target, '--target', 'host-tuple', '--message-format=json-render-diagnostics'], {
    cwd: root, encoding: 'utf8', maxBuffer: 64 << 20, timeout: 600_000,
  });
  if (built.status !== 0) refuse(`could not build exact-bake: ${built.error?.message ?? (built.stderr.trim() || built.signal || built.status)}`);
  const artifacts = built.stdout.split('\n').filter(Boolean).map(line => JSON.parse(line));
  const binary = artifacts.find(message => message.reason === 'compiler-artifact' && message.target.name === 'exact-bake' && message.target.kind.includes('bin'))?.executable;
  if (!binary) refuse('could not build exact-bake: Cargo reported no executable');
  verifier = { target, binary };
  return binary;
}

/** Resolve AppDrop's origin URL (or validate `deploy.signing` when `check` is
 * true) through `exact-bake` so the publisher and bake share
 * `exact_update::TrustRoot`'s parser and refusals for the whole key table
 * (LLP 1026 D11). */
export function resolveAppdropOrigin(signing, { check = false } = {}) {
  const payload = Buffer.from(JSON.stringify(signing ?? null, (_key, value) => (value === undefined ? null : value)));
  if (payload.length > 0xffffffff) refuse('deploy.signing JSON exceeds 4 GiB frame limit');
  const header = Buffer.alloc(4);
  header.writeUInt32BE(payload.length);
  const args = check ? ['appdrop-origin', '--check'] : ['appdrop-origin'];
  const result = spawnSync(exactBake(), args, {
    input: Buffer.concat([header, payload]), encoding: 'utf8', maxBuffer: payload.length * 4 + (16 << 20), timeout: 60_000,
  });
  if (result.status !== 0) {
    const raw = result.error?.message ?? (result.stderr.trim() || String(result.signal || result.status));
    refuse(raw.replace(/^exact-bake appdrop-origin:\s*/, ''));
  }
  if (check) return null;
  const url = result.stdout.trim();
  if (!url) refuse('exact-bake appdrop-origin returned no URL');
  return url;
}

/** Pass the binary's trust policy explicitly. Framing preserves the original bytes. */
export function verifyHeads(bodies, app, stream, trust) {
  if (!bodies.length) return [];
  const config = { app: app.id, channel: stream.channel, compatibilityId: stream.compatibilityId, trust,
    keys: app.manifest.deploy?.signing?.keys ?? {} };
  const input = Buffer.concat(bodies.flatMap((bytes) => {
    const length = Buffer.alloc(4);
    length.writeUInt32BE(bytes.length);
    return [length, bytes];
  }));
  const result = spawnSync(exactBake(), ['verify-head', JSON.stringify(config)], {
    input, encoding: 'utf8', maxBuffer: input.length * 2 + (16 << 20), timeout: 60_000,
  });
  if (result.status !== 0) refuse(`exact-bake verify-head failed: ${result.error?.message ?? (result.stderr.trim() || result.signal || result.status)}`);
  // An authenticated sequence or receipt can contain integers wider than a JS number.
  const answers = result.stdout.trimEnd().split('\n').map((line) => JSON.parse(line, (_key, value, context) =>
    typeof value === 'number' && !Number.isSafeInteger(value) && /^-?\d+$/.test(context.source)
      ? BigInt(context.source) : value));
  if (answers.length !== bodies.length) refuse(`exact-bake verify-head returned ${answers.length} replies for ${bodies.length} inputs`);
  return answers;
}
