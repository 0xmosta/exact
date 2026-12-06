import { spawnSync } from 'node:child_process';
import { resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { assertOwnTarget, parseManifest } from './paths.mjs';
import { ENVELOPE_BYTES, refuse } from './deploy-signing.mjs';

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

/** Prove through `exact-bake verify-head --retired` that an unauthenticated head belongs to another key table (LLP 1156.006.000 D25). */
export function verifyRetiredHead(tool, headBytes, receiptBytes, app, stream) {
  const fail = (problem) => ({ retired: false, problem });
  if (typeof tool !== 'string' || !tool || !Buffer.isBuffer(headBytes)) return fail('no retired-head verifier or head bytes');
  const maxFile = 64 << 20;
  const request = Buffer.from(JSON.stringify({ app: app.id, channel: stream.channel, compatibilityId: stream.compatibilityId, keys: app.manifest.deploy?.signing?.keys ?? {} }));
  const frames = [['request', request, maxFile], ['envelope', headBytes, ENVELOPE_BYTES], ['cohort receipt', receiptBytes instanceof Uint8Array ? receiptBytes : Buffer.alloc(0), maxFile]];
  for (const [name, bytes, max] of frames) if (bytes.length > max) return fail(`the ${name} is ${bytes.length} bytes; the most is ${max}`);
  const input = Buffer.concat(frames.flatMap(([, bytes]) => [Uint8Array.of(bytes.length >>> 24, bytes.length >>> 16, bytes.length >>> 8, bytes.length), bytes]));
  const r = spawnSync(tool, ['verify-head', '--retired'], { input, maxBuffer: 1 << 20, timeout: 60_000 });
  if (r.error || r.status !== 0) return fail((r.error?.message ?? (r.stderr?.toString('utf8').trim() || String(r.signal || r.status))).replace(/^exact-bake verify-head:\s*/, ''));
  try {
    const lines = new TextDecoder('utf-8', { fatal: true, ignoreBOM: true }).decode(r.stdout ?? Buffer.alloc(0)).replace(/\r?\n$/, '').split('\n');
    if (lines.length !== 1 || !lines[0]) return fail('exact-bake verify-head did not return one reply line');
    const answer = parseManifest(lines[0]);
    if (answer?.retired === true && !Array.isArray(answer) && Object.keys(answer).length === 2 && (answer.platform === null || typeof answer.platform === 'string')) return { retired: true, platform: answer.platform };
    return fail(typeof answer?.problem === 'string' && answer.problem ? answer.problem : 'exact-bake verify-head did not prove retirement');
  } catch (e) {
    return fail(`exact-bake verify-head returned an invalid reply: ${e.message}`);
  }
}
