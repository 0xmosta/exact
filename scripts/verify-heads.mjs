import { spawnSync } from 'node:child_process';
import { resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { assertOwnTarget } from './app.mjs';
import { refuse } from './deploy-signing.mjs';

const root = fileURLToPath(new URL('../', import.meta.url));
let verifier;

function headVerifier() {
  if (verifier) return verifier;
  const target = resolve(root, process.env.CARGO_TARGET_DIR ?? 'target');
  assertOwnTarget(target, root);
  const built = spawnSync('cargo', ['build', '--quiet', '--locked', '--offline', '-p', 'exact-bake', '--bin', 'exact-bake',
    '--target-dir', target, '--target', 'host-tuple', '--message-format=json-render-diagnostics'], {
    cwd: root, encoding: 'utf8', maxBuffer: 64 << 20, timeout: 600_000,
  });
  if (built.status !== 0) refuse(`could not build exact-bake verify-head: ${built.error?.message ?? (built.stderr.trim() || built.signal || built.status)}`);
  const artifacts = built.stdout.split('\n').filter(Boolean).map(line => JSON.parse(line));
  const binary = artifacts.find(message => message.reason === 'compiler-artifact' && message.target.name === 'exact-bake' && message.target.kind.includes('bin'))?.executable;
  if (!binary) refuse('could not build exact-bake verify-head: Cargo reported no executable');
  return verifier = binary;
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
  const result = spawnSync(headVerifier(), ['verify-head', JSON.stringify(config)], {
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
