// Closed 4-import deterministic host table for Rust Wasm data modules across
// module.mjs, rust-data.js, and host/web/rust-glue.js (LLP 1069.005 D5, expo/exact#2840).
import { test, expect } from 'bun:test';
import { copyFileSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { resolve } from 'node:path';
import { pathToFileURL } from 'node:url';
import { checkWasmModuleImports, moduleGrants } from './module.mjs';
import { usesWasmGetrandom } from '../../scripts/cargo-dep-info.mjs';
import { rustRuntime } from '../web/rust-glue.js';

const ROOT = resolve(import.meta.dir, '../..');
const ABI = 13;

// Minimal Wasm binary encoder for focused import-table tests (no external wat binary required).
const leb = n => { const out = []; do { let b = n & 0x7f; n >>>= 7; if (n) b |= 0x80; out.push(b); } while (n); return out; };
const sec = (id, body) => [id, ...leb(body.length), ...body];
const str = s => { const b = [...new TextEncoder().encode(s)]; return [...leb(b.length), ...b]; };

function minimalImportModule(imports) {
  // Type 0: () -> (), Type 1: (i32, i32) -> (), Type 2: () -> f64
  const types = sec(1, [3, 0x60, 0, 0, 0x60, 2, 0x7f, 0x7f, 0, 0x60, 0, 1, 0x7c]);
  const imp = sec(2, [imports.length, ...imports.flatMap(([m, n, t]) => [...str(m), ...str(n), 0x00, t])]);
  return new Uint8Array([0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00, ...types, ...imp]);
}

function encodeMeta(appId, grants) {
  const b = new TextEncoder(), a = b.encode(appId), g = b.encode(grants);
  const buf = new Uint8Array(5 + 4 + a.length + 4 + g.length), d = new DataView(buf.buffer);
  d.setUint32(0, ABI, true); buf[4] = 0;
  d.setUint32(5, a.length, true); buf.set(a, 9);
  d.setUint32(9 + a.length, g.length, true); buf.set(g, 13 + a.length);
  return [...buf];
}
function encodeUnit() {
  const buf = new Uint8Array(7), d = new DataView(buf.buffer);
  d.setUint32(0, ABI, true); buf[4] = 1; buf[5] = 0; buf[6] = 3;
  return [...buf];
}
function encodeNumberReply(val = 0) {
  // op 2 reply: abi(4) + kind=2(1) + obs=0(1) + topics=0(4) + draws=0(4) + writes=0(4) + ops=0(4) + over=0(1) + why=""(4) + tag=0(1) + numTag=0(1) + f64(8)
  const buf = new Uint8Array(37), d = new DataView(buf.buffer);
  d.setUint32(0, ABI, true); buf[4] = 2; buf[27] = 0; buf[28] = 0;
  d.setFloat64(29, val, true);
  return [...buf];
}

// Build a valid ABI 12 Wasm module that imports all 4 closed host functions and:
// - op 0 -> meta("test.imports", "secret.keep k")
// - op 1/2 -> unit
// - op 3 -> if source first char == 'g' grows memory by 1 page then draws 16 bytes into page 1;
//           if 'b' draws 65537 bytes (refused); if 'o' draws OOB; if 't' traps;
//           else draws 16 bytes + reads agent_seed + returns epoch() + now()
// - op 5 -> calls exact_clock.now() (refused in overlay)
function abiModuleWithImports() {
  const meta = encodeMeta('test.imports', 'secret.keep k');
  const unit = encodeUnit();
  const ans = encodeNumberReply(0);
  const f64Addr = 256 + ans.length - 8;
  // Types:
  // 0: (i32, i32) -> ()      [exact_data.random]
  // 1: () -> f64             [agent_seed, now, epoch]
  // 2: () -> i32             [abi, create]
  // 3: (i32) -> ()           [destroy]
  // 4: (i32) -> i32          [alloc, output, output_len]
  // 5: (i32, i32, i32) -> i32 [call]
  const types = sec(1, [
    6,
    0x60, 2, 0x7f, 0x7f, 0,
    0x60, 0, 1, 0x7c,
    0x60, 0, 1, 0x7f,
    0x60, 1, 0x7f, 0,
    0x60, 1, 0x7f, 1, 0x7f,
    0x60, 3, 0x7f, 0x7f, 0x7f, 1, 0x7f,
  ]);
  // Imports (func indices 0..3): random=0, seed=1, now=2, epoch=3
  const imports = sec(2, [
    4,
    ...str('exact_data'), ...str('random'), 0x00, 0,
    ...str('exact_data'), ...str('agent_seed'), 0x00, 1,
    ...str('exact_clock'), ...str('now'), 0x00, 1,
    ...str('exact_clock'), ...str('epoch'), 0x00, 1,
  ]);
  // Defined funcs (indices 4..11): abi=4, create=5, destroy=6, alloc=7, dealloc=8, call=9, out=10, out_len=11
  const funcs = sec(3, [8, 2, 2, 3, 4, 0, 5, 4, 4]);
  const memory = sec(5, [1, 0x00, 1]);
  // Globals: 0=$out (mut i32), 1=$len (mut i32)
  const globals = sec(6, [2, 0x7f, 1, 0x41, 0, 0x0b, 0x7f, 1, 0x41, 0, 0x0b]);
  const exports = sec(7, [
    9,
    ...str('memory'), 0x02, 0,
    ...str('exact_logic_abi'), 0x00, 4,
    ...str('exact_logic_create'), 0x00, 5,
    ...str('exact_logic_destroy'), 0x00, 6,
    ...str('exact_logic_alloc'), 0x00, 7,
    ...str('exact_logic_dealloc'), 0x00, 8,
    ...str('exact_logic_call'), 0x00, 9,
    ...str('exact_logic_output'), 0x00, 10,
    ...str('exact_logic_output_len'), 0x00, 11,
  ]);
  const body = (locals, code) => { const b = [...locals, ...code, 0x0b]; return [...leb(b.length), ...b]; };
  const i32Const = n => {
    const out = [];
    let more = true;
    while (more) {
      let b = n & 0x7f; n >>= 7;
      if ((n === 0 && (b & 0x40) === 0) || (n === -1 && (b & 0x40) !== 0)) more = false;
      else b |= 0x80;
      out.push(b);
    }
    return [0x41, ...out];
  };
  const callBody = [
    // local 3 = op = load8_u(ptr + 4)
    0x20, 1, 0x2d, 0x00, 4, 0x21, 3,
    // if op == 0 -> meta
    0x20, 3, 0x45, 0x04, 0x40,
      ...i32Const(0), 0x24, 0, ...i32Const(meta.length), 0x24, 1, ...i32Const(0), 0x0f,
    0x0b,
    // if op <= 2 -> unit
    0x20, 3, ...i32Const(2), 0x4d, 0x04, 0x40,
      ...i32Const(128), 0x24, 0, ...i32Const(unit.length), 0x24, 1, ...i32Const(0), 0x0f,
    0x0b,
    // if op == 5 (overlay) -> call now(); return 0
    0x20, 3, ...i32Const(5), 0x46, 0x04, 0x40,
      0x10, 2, 0x1a, ...i32Const(0), 0x0f,
    0x0b,
    // local 4 = first char of source name = load8_u(ptr + 9)
    0x20, 1, 0x2d, 0x00, 9, 0x21, 4,
    // 'b' (98): random(1024, 65537)
    0x20, 4, ...i32Const(98), 0x46, 0x04, 0x40,
      ...i32Const(1024), ...i32Const(65537), 0x10, 0, ...i32Const(0), 0x0f,
    0x0b,
    // 'o' (111): random(65530, 32)
    0x20, 4, ...i32Const(111), 0x46, 0x04, 0x40,
      ...i32Const(65530), ...i32Const(32), 0x10, 0, ...i32Const(0), 0x0f,
    0x0b,
    // 't' (116): unreachable trap
    0x20, 4, ...i32Const(116), 0x46, 0x04, 0x40, 0x00, 0x0b,
    // 'g' (103): memory.grow(1) then random(65536, 16) in new page!
    0x20, 4, ...i32Const(103), 0x46, 0x04, 0x40,
      ...i32Const(1), 0x40, 0x00, 0x1a,
      ...i32Const(65536), ...i32Const(16), 0x10, 0,
      ...i32Const(f64Addr), 0x10, 1, 0x39, 0x03, 0,
      ...i32Const(256), 0x24, 0, ...i32Const(ans.length), 0x24, 1, ...i32Const(0), 0x0f,
    0x0b,
    // default: random(1024, 16), seed(), store epoch() + now()
    ...i32Const(1024), ...i32Const(16), 0x10, 0,
    0x10, 1, 0x1a,
    ...i32Const(f64Addr), 0x10, 3, 0x10, 2, 0xa0, 0x39, 0x03, 0,
    ...i32Const(256), 0x24, 0, ...i32Const(ans.length), 0x24, 1, ...i32Const(0),
  ];
  const code = sec(10, [
    8,
    ...body([0], i32Const(ABI)),
    ...body([0], i32Const(1)),
    ...body([0], []),
    ...body([0], i32Const(4096)),
    ...body([0], []),
    ...body([1, 2, 0x7f], callBody),
    ...body([0], [0x23, 0]),
    ...body([0], [0x23, 1]),
  ]);
  const dataSeg = (offset, bytes) => [0x00, ...i32Const(offset), 0x0b, ...leb(bytes.length), ...bytes];
  const data = sec(11, [3, ...dataSeg(0, meta), ...dataSeg(128, unit), ...dataSeg(256, ans)]);
  return new Uint8Array([0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00, ...types, ...imports, ...funcs, ...memory, ...globals, ...exports, ...code, ...data]);
}

test('checkWasmModuleImports permits only the closed 4-import table and gives actionable bindgen guidance', () => {
  expect(() => checkWasmModuleImports(minimalImportModule([]))).not.toThrow();
  expect(() => checkWasmModuleImports(minimalImportModule([
    ['exact_data', 'random', 1],
    ['exact_data', 'agent_seed', 2],
    ['exact_clock', 'now', 2],
    ['exact_clock', 'epoch', 2],
  ]))).not.toThrow();
  expect(() => checkWasmModuleImports(minimalImportModule([
    ['wbg', '__wbindgen_throw', 1],
  ]), 'demo.wasm')).toThrow(/wbg\.__wbindgen_throw.*getrandom.*exact_data::time/);
  expect(() => checkWasmModuleImports(minimalImportModule([
    ['wasi_snapshot_preview1', 'fd_write', 0],
  ]), 'demo.wasm')).toThrow(/wasi_snapshot_preview1\.fd_write/);
});

test('moduleGrants inspects a module using the closed 4-import table', async () => {
  const dir = mkdtempSync(resolve(tmpdir(), 'exact-wasm-imports-'));
  try {
    const file = resolve(dir, 'app.module.wasm');
    writeFileSync(file, abiModuleWithImports());
    expect(await moduleGrants(file)).toBe('secret.keep k');
  } finally { rmSync(dir, { recursive: true, force: true }); }
});

test('rust-data.js wires closed 4-import table across initial load, memory.grow, tainting, overlay refusal and trap recovery', async () => {
  const dir = mkdtempSync(resolve(tmpdir(), 'exact-rust-data-imports-'));
  const prevEntropy = globalThis.__exactAmbientEntropy;
  const prevClock = globalThis.__exactClock;
  try {
    for (const name of ['rust-data.js', 'held.js', 'rt-link.js']) {
      copyFileSync(resolve(ROOT, 'host/web-js', name), resolve(dir, name));
    }
    writeFileSync(resolve(dir, 'admission.js'), 'export const admitsSecret = () => true; export const createRequestExecutor = () => async () => ({}); export const fetchHostAsset = async () => { throw new Error("unused"); }; export const sameGrantDeclaration = () => true;\n');
    writeFileSync(resolve(dir, 'admission-data.js'), "export const rustGrantSet = { entries: [['', '', ['secret-keep', 'k']]] };\n");
    writeFileSync(resolve(dir, 'http-body.js'), 'export const boundedHttpBody = async () => new Uint8Array(); export const longPollRefusal = () => null; export const streamed = async () => ({});\n');
    const { rt } = await import(pathToFileURL(resolve(dir, 'rt-link.js')).href);
    Object.assign(rt, { clock: { now: 125, agent: true }, time() {}, agentSeed: () => 42, epoch: () => 1767225600000, journal: [] });
    const { install } = await import(pathToFileURL(resolve(dir, 'rust-data.js')).href);
    const bytes = abiModuleWithImports();
    let entropyCalls = 0, clockCalls = 0;
    globalThis.__exactAmbientEntropy = () => { entropyCalls++; };
    globalThis.__exactClock = () => { clockCalls++; };
    const data = { q: [] };
    await install(data, { valid: '|n', grow: '|n', big: '|n', oob: '|n', trap: '|n' }, async p => p.endsWith('.wasm') ? bytes.buffer.slice(0) : new ArrayBuffer(0));

    const store = { map: new Map(), set() {} };
    expect(data.answer('valid', [], store, 'valid').v).toBe(1767225600125);
    expect(entropyCalls).toBeGreaterThan(0);
    expect(clockCalls).toBeGreaterThan(0);

    // memory.grow + live memory.buffer re-read + agent_seed value.
    expect(data.answer('grow', [], store, 'grow').v).toBe(42);

    // Bounds checks: > 65536 and OOB refused cleanly; instance recovers with imports wired.
    expect(() => data.answer('big', [], store, 'big')).toThrow(/65536/);
    expect(() => data.answer('oob', [], store, 'oob')).toThrow(/out of bounds/);

    // Overlay refuses ambient clock/entropy reads and recovers cleanly.
    expect(() => data.overlay('valid', [], 1, [])).toThrow(/overlay must be deterministic/);

    // Trap recovery preserves all 4 imports on the fresh instance.
    expect(() => data.answer('trap', [], store, 'trap')).toThrow();
    rt.clock.now = 500;
    expect(data.answer('valid', [], store, 'valid').v).toBe(1767225600500);
  } finally {
    globalThis.__exactAmbientEntropy = prevEntropy;
    globalThis.__exactClock = prevClock;
    rmSync(dir, { recursive: true, force: true });
  }
});

test('host/web/rust-glue.js wires closed 4-import table and refuses overlay ambient calls and disallowed imports', () => {
  const mem = new WebAssembly.Memory({ initial: 2 });
  const runtime = rustRuntime(() => mem, { agentSeed: () => 99, clockNow: () => 250, clockEpoch: () => 1000 });
  const write = bytes => { new Uint8Array(mem.buffer, 0, bytes.length).set(bytes); return bytes.length; };

  // Disallowed import returns 0 (load refused).
  const bad = minimalImportModule([['wbg', '__wbindgen_throw', 1]]);
  expect(runtime.load(0, write(bad), ABI)).toBe(0);

  // Valid 4-import module loads and answers op 0 (meta) and op 3 (call), refuses op 5 (overlay).
  const good = abiModuleWithImports();
  const id = runtime.load(0, write(good), ABI);
  expect(id).toBeGreaterThan(0);

  const req = (op, src = 'ok') => {
    const s = new TextEncoder().encode(src), b = new Uint8Array(9 + s.length), d = new DataView(b.buffer);
    d.setUint32(0, ABI, true); b[4] = op; d.setUint32(5, s.length, true); b.set(s, 9);
    return b;
  };
  const callReq = req(3, 'valid');
  const replyLen = runtime.call(id, 0, write(callReq));
  expect(replyLen).toBe(37);
  expect(runtime.read(id, 1024, replyLen)).toBe(0);
  expect(new DataView(mem.buffer, 1024, replyLen).getFloat64(29, true)).toBe(1250);

  // Overlay op 5 calling exact_clock.now fails (returns 0xffffffff).
  const overlayReq = req(5, 'valid');
  expect(runtime.call(id, 0, write(overlayReq))).toBe(0xffffffff);
  runtime.drop(id);
});

test('usesWasmGetrandom detects only normal wasm32 getrandom 0.3/0.4 dependencies', () => {
  const meta = (target, kind = null, version = '0.3.4') => ({
    packages: [{ id: 'app', name: 'app', version: '0.1.0' }, { id: 'gr', name: 'getrandom', version }],
    resolve: { root: 'app', nodes: [{ id: 'app', deps: [{ pkg: 'gr', dep_kinds: [{ kind, target }] }] }, { id: 'gr', deps: [] }] },
  });
  expect(usesWasmGetrandom(meta(null))).toBe(true);
  expect(usesWasmGetrandom(meta('cfg(target_arch = "wasm32")', null, '0.4.3'))).toBe(true);
  expect(usesWasmGetrandom(meta('cfg(not(target_arch = "wasm32"))'))).toBe(false);
  expect(usesWasmGetrandom(meta('cfg(unix)'))).toBe(false);
  expect(usesWasmGetrandom(meta(null, 'build'))).toBe(false);
  expect(usesWasmGetrandom(meta(null, 'dev'))).toBe(false);
  expect(usesWasmGetrandom(meta(null, null, '0.2.17'))).toBe(false);
  expect(usesWasmGetrandom({ packages: [], resolve: { nodes: [] } })).toBe(false);
});
