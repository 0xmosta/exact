import { afterEach, expect, test } from 'bun:test';
import { spawnSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { chmodSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { resolve } from 'node:path';
import { ENTITLEMENTS_SECTION, fitEntitlements, fitLinkedSections, machoUuids, occurrencesOutsideLinked, readLinkedSections, reserveEntitlements, reserveLinkedPlan, reservedSize, syncMachoUuids, textSections, verifyCodeSignature } from './sections.mjs';
import { plistFile } from './assets.mjs';

const dirs = []; afterEach(() => { for (const d of dirs.splice(0)) rmSync(d, { recursive: true, force: true }); });
const temp = () => { const d = mkdtempSync(resolve(tmpdir(), 'sections-')); dirs.push(d); return d; };

/** A minimal thin arm64 Mach-O: __TEXT with __text and the three linked sections (each `room` bytes, `used` of them
 * its size), then __unwind_info (and, with `entitled`, a simulator's __entitlements after it); an LC_UUID. */
function macho(used = { plan: 10, compat: 4, bytecode: 8 }, room = 64, entitled = false) {
  const names = ['__text', '__exact_plan', '__exact_compat', '__exact_hbc', '__unwind_info', ...(entitled ? ['__entitlements'] : [])];
  const segment = 72 + names.length * 80, uuid = 24, commands = segment + uuid, start = 1024;
  const bytes = Buffer.alloc(start + names.length * room);
  bytes.writeUInt32LE(0xfeedfacf, 0); bytes.writeUInt32LE(0x0100000c, 4); bytes.writeUInt32LE(2, 12); bytes.writeUInt32LE(2, 16); bytes.writeUInt32LE(commands, 20);
  let at = 32;
  bytes.writeUInt32LE(0x19, at); bytes.writeUInt32LE(segment, at + 4); bytes.write('__TEXT', at + 8, 'latin1');
  bytes.writeBigUInt64LE(0n, at + 40); bytes.writeBigUInt64LE(BigInt(bytes.length), at + 48); bytes.writeUInt32LE(names.length, at + 64);
  names.forEach((name, i) => {
    const h = at + 72 + i * 80, offset = start + i * room, size = { __exact_plan: used.plan, __exact_compat: used.compat, __exact_hbc: used.bytecode, __entitlements: used.entitlements }[name] ?? room;
    bytes.write(name, h, 'latin1'); bytes.write('__TEXT', h + 16, 'latin1'); bytes.writeBigUInt64LE(BigInt(size), h + 40); bytes.writeUInt32LE(offset, h + 48);
    bytes.fill(i + 1, offset, offset + size);
  });
  at += segment;
  bytes.writeUInt32LE(0x1b, at); bytes.writeUInt32LE(uuid, at + 4); bytes.fill(0xab, at + 8, at + 24);
  const path = resolve(temp(), 'App'); writeFileSync(path, bytes); return path;
}

test('the linked sections take new bytes up to their room, and their sizes become those bytes', () => {
  const exe = macho(), before = readFileSync(exe);
  expect(textSections(before).find(s => s.name === '__exact_plan')).toMatchObject({ size: 10, room: 64 });
  const next = { plan: Buffer.from('a new, longer plan'), compat: Buffer.from('{"id":"x"}'), bytecode: Buffer.alloc(64, 7) };
  expect(fitLinkedSections(exe, next)).toEqual({ plan: { bytes: 18, room: 64 }, compat: { bytes: 10, room: 64 }, bytecode: { bytes: 64, room: 64 } });
  expect(readLinkedSections(exe)).toEqual(next);
  const after = readFileSync(exe);
  // Only the three sections' bytes and size fields moved: __text, __unwind_info and the UUID are as they were.
  for (const name of ['__text', '__unwind_info']) { const s = textSections(before).find(x => x.name === name); expect(after.subarray(s.offset, s.offset + s.room)).toEqual(before.subarray(s.offset, s.offset + s.room)); }
  expect(after.subarray(after.length - 64)).toEqual(before.subarray(before.length - 64));
  const plan = textSections(after).find(s => s.name === '__exact_plan');
  expect(after.subarray(plan.offset + 18, plan.offset + plan.room).every(b => b === 0)).toBe(true);
});

test('bytes past a section\'s room are refused, and nothing is written', () => {
  const exe = macho(), before = readFileSync(exe);
  let error; try { fitLinkedSections(exe, { plan: Buffer.alloc(1), compat: Buffer.alloc(1), bytecode: Buffer.alloc(65) }); } catch (e) { error = e; }
  expect(error.code).toBe('EXACT_SECTION_ROOM'); expect(error.message).toContain('__exact_hbc needs 65 bytes');
  expect(readFileSync(exe)).toEqual(before);
});

test('renewing the UUID derives it from the old one and the new sections, the same way every time', () => {
  const contents = { plan: Buffer.from('p'), compat: Buffer.from('c'), bytecode: Buffer.from('b') };
  const uuid = (exe) => { const b = readFileSync(exe), at = 32 + 72 + 5 * 80; return b.subarray(at + 8, at + 24).toString('hex'); };
  const one = macho(), two = macho(), other = macho();
  fitLinkedSections(one, contents, { renewUuid: true }); fitLinkedSections(two, contents, { renewUuid: true }); fitLinkedSections(other, { ...contents, plan: Buffer.from('q') }, { renewUuid: true });
  expect(uuid(one)).toBe(uuid(two)); expect(uuid(one)).not.toBe(uuid(other)); expect(uuid(one)).not.toBe('ab'.repeat(16));
  expect(uuid(one)[12]).toBe('5'); // a name-based UUID
  // Other bytes of the executable it is derived from too (a simulator's entitlements): they alone tell two apart.
  const none = macho(), entitled = macho(), others = macho();
  fitLinkedSections(none, contents, { renewUuid: true, uuidWith: [] }); fitLinkedSections(entitled, contents, { renewUuid: true, uuidWith: [Buffer.from('<plist>a</plist>')] });
  fitLinkedSections(others, contents, { renewUuid: true, uuidWith: [Buffer.from('<plist>b</plist>')] });
  expect(uuid(none)).toBe(uuid(one)); expect(uuid(entitled)).not.toBe(uuid(one)); expect(uuid(entitled)).not.toBe(uuid(others));
});

test('a link takes each file padded to its reserved room, rewritten only when it changes', () => {
  const dir = temp();
  writeFileSync(resolve(dir, 'app.plan'), Buffer.alloc(300_000, 1)); writeFileSync(resolve(dir, 'compat.json'), '{"id":"x"}'); writeFileSync(resolve(dir, 'app.hbc'), Buffer.alloc(10, 2));
  const out = reserveLinkedPlan(dir);
  expect(readFileSync(resolve(out, 'app.plan')).length).toBe(reservedSize(300_000));
  expect(reservedSize(300_000)).toBeGreaterThanOrEqual(300_000 + (1 << 20));
  // One room for every bake up to the minimum: one layout for apps whose plans differ.
  expect(reservedSize(10)).toBe(reservedSize(300_000)); expect(reservedSize(3 << 20)).toBe(6 << 20);
  expect(readFileSync(resolve(out, 'compat.json')).length).toBe(reservedSize(10, 65536));
  expect(readFileSync(resolve(out, 'app.plan')).subarray(0, 300_000).every(b => b === 1)).toBe(true);
});

test('an app id counts only where a repack keeps the base\'s bytes: not in the linked sections, the code signature or a debug map\'s paths', () => {
  const id = 'com.example.base';
  // The fixture plus an LC_CODE_SIGNATURE whose blob, after __TEXT, names the id as a real signature does, and an
  // LC_SYMTAB: an N_OSO stab naming an object path with the id, as a simulator build's debug map does; a local symbol
  // `_com.example.base` (a hidden C function's assembler name, which dladdr returns at run time); and an external
  // symbol whose name is a suffix of the N_OSO path, which the linker may share.
  const oso = `/t/target/clients/k/${id}/a.o`, strings = Buffer.from(`\0${oso}\0_${'x'.repeat(id.length)}\0`);
  const nlist = (strx, type) => { const n = Buffer.alloc(16); n.writeUInt32LE(strx, 0); n[4] = type; return n; };
  const symbols = Buffer.concat([nlist(1, 0x66), nlist(oso.length + 2, 0x0e), nlist(1 + oso.indexOf(id), 0x0f)]);
  const base = readFileSync(macho()), blob = Buffer.from(`\0\0${id}\0`), bytes = Buffer.concat([base, blob, symbols, strings]);
  const sizeofcmds = bytes.readUInt32LE(20), at = 32 + sizeofcmds;
  bytes.writeUInt32LE(0x1d, at); bytes.writeUInt32LE(16, at + 4); bytes.writeUInt32LE(base.length, at + 8); bytes.writeUInt32LE(blob.length, at + 12);
  const symtab = (nsyms) => { bytes.writeUInt32LE(0x2, at + 16); bytes.writeUInt32LE(24, at + 20); bytes.writeUInt32LE(base.length + blob.length, at + 24); bytes.writeUInt32LE(nsyms, at + 28); bytes.writeUInt32LE(base.length + blob.length + symbols.length, at + 32); bytes.writeUInt32LE(strings.length, at + 36); };
  symtab(1); bytes.writeUInt32LE(4, 16); bytes.writeUInt32LE(sizeofcmds + 40, 20);
  const sections = textSections(bytes), put = (name, skip = 0) => { const s = sections.find(x => x.name === name); bytes.write(id, s.offset + skip, 'utf8'); };
  put('__exact_plan'); put('__exact_compat', 20); put('__exact_hbc', 40); // the id in each linked section, even in its reserve
  const exe = resolve(temp(), 'App'), count = (nsyms, text = id) => { symtab(nsyms); writeFileSync(exe, bytes); return occurrencesOutsideLinked(exe, text); };
  expect(count(1)).toBe(0);
  expect(occurrencesOutsideLinked(exe, id, { allowLinked: false })).toBe(3);
  expect(count(1, 'com.example.other')).toBe(0);
  // The local symbol's name is read at run time: counted, as is a string no symbol names. A path another symbol's
  // name shares: counted too.
  bytes.write(id, base.length + blob.length + symbols.length + oso.length + 3, 'utf8');
  expect(count(1)).toBe(1);
  expect(count(2)).toBe(1);
  expect(count(3)).toBe(2);
  // Compiled in: a literal in __text (rust_entry's `.named("<app.id>")`, 6c2c8bda22), and one in __unwind_info.
  put('__text', 3); put('__unwind_info');
  expect(count(2)).toBe(3);
  expect(count(1, '')).toBe(0);
});

// A simulator executable's entitlements (simulator Security reads them by the section's size): linked with room, then
// written for the app, so a repack onto another app's base gives this app's id, and the id there is not compiled code.
test('a simulator\'s entitlements are linked padded to their room, then fitted, and are no compiled-in app id', () => {
  const dir = temp(), plist = resolve(dir, 'ExactIOS-entitlements.plist');
  writeFileSync(plist, '<plist>SIMULATORX.com.example.base</plist>');
  const reserved = reserveEntitlements(plist);
  expect(reserved).toBe(`${plist}.reserved`);
  const padded = readFileSync(reserved);
  expect(padded.length).toBe(65536); expect(padded.subarray(0, 42).toString()).toBe('<plist>SIMULATORX.com.example.base</plist>'); expect(padded.subarray(42).every(b => b === 0)).toBe(true);
  const exe = macho({ plan: 10, compat: 4, bytecode: 8, entitlements: 30 }, 64, true), before = readFileSync(exe);
  const other = '<plist>SIMULATORX.com.example.app</plist>';
  expect(fitEntitlements(exe, other)).toEqual({ entitlements: { bytes: other.length, room: 64 } });
  expect(readLinkedSections(exe, ENTITLEMENTS_SECTION).entitlements.toString()).toBe(other);
  // The plan's sections are untouched.
  const plan = textSections(before).find(x => x.name === '__exact_plan');
  expect(readFileSync(exe).subarray(plan.offset, plan.offset + plan.room)).toEqual(before.subarray(plan.offset, plan.offset + plan.room));
  let error; try { fitEntitlements(exe, Buffer.alloc(65)); } catch (e) { error = e; }
  expect(error.code).toBe('EXACT_SECTION_ROOM');
  expect(occurrencesOutsideLinked(exe, 'com.example.app')).toBe(0);
});

// A real link: a hidden function whose assembler name is the base app id is a local symbol dladdr names at run time,
// and counts; the debug map's paths that name it (an object under a directory named for it) do not.
test.skipIf(process.platform !== 'darwin')('a linked local symbol named for the base app id counts; its debug map\'s paths do not', () => {
  const id = 'com.example.base', dir = resolve(temp(), id);
  mkdirSync(dir);
  const build = (hidden) => {
    writeFileSync(resolve(dir, 'a.c'), hidden ? `__attribute__((visibility("hidden"))) int f(void) __asm__("_${id}");\nint f(void) { return 1; }\nint main(void) { return f(); }\n` : 'int main(void) { return 0; }\n');
    for (const args of [['-g', '-c', 'a.c', '-o', 'a.o'], ['a.o', '-o', 'App']]) expect(spawnSync('xcrun', ['clang', ...args], { cwd: dir }).status).toBe(0);
    return occurrencesOutsideLinked(resolve(dir, 'App'), id);
  };
  expect(build(false)).toBe(0);
  expect(build(true)).toBeGreaterThanOrEqual(1);
});

/** Synthesize a thin 64-bit Mach-O with a valid LC_CODE_SIGNATURE SuperBlob and SHA-256 CodeDirectory. */
function writeSignedMacho(path, { id = 'com.example.fixture', infoBytes = null, codeResourcesBytes = null, adhoc = true, cmsPayload = null, codeFill = 0x42, prefixSize = 4096, codeLimitOverride = null, nCodeSlotsOverride = null, pageSizeLog2 = 12, trailingBytes = 0, segmentOverflow = 0 } = {}) {
  const sha256 = (buf) => createHash('sha256').update(buf).digest();
  const codeLimit = prefixSize, segSize = 72 + 80, sigCmdSize = 16, sizeofcmds = segSize + sigCmdSize;
  const prefix = Buffer.alloc(codeLimit);
  prefix.writeUInt32LE(0xfeedfacf, 0);
  prefix.writeUInt32LE(0x0100000c, 4);
  prefix.writeUInt32LE(2, 12);
  prefix.writeUInt32LE(2, 16);
  prefix.writeUInt32LE(sizeofcmds, 20);
  prefix.writeUInt32LE(0x19, 32);
  prefix.writeUInt32LE(segSize, 36);
  prefix.write('__TEXT', 40, 'latin1');
  prefix.writeBigUInt64LE(0n, 72);
  prefix.writeBigUInt64LE(BigInt(codeLimit + segmentOverflow), 80);
  prefix.writeUInt32LE(1, 96);
  prefix.write('__text', 104, 'latin1');
  prefix.write('__TEXT', 120, 'latin1');
  prefix.writeBigUInt64LE(BigInt(codeLimit - 512), 144);
  prefix.writeUInt32LE(512, 152);
  prefix.fill(codeFill, 512, codeLimit);

  const effectiveLimit = codeLimitOverride ?? codeLimit;
  const pageSize = pageSizeLog2 === 0 ? effectiveLimit : (2 ** Math.min(pageSizeLog2, 30));
  const nCodeSlots = nCodeSlotsOverride ?? (effectiveLimit > 0 ? Math.ceil(effectiveLimit / pageSize) : 0);
  const ident = Buffer.from(`${id}\0`, 'utf8');
  const nSpecialSlots = 3, hashSize = 32;
  const identOffset = 44, hashOffset = identOffset + ident.length + nSpecialSlots * hashSize;
  const cdLen = hashOffset + nCodeSlots * hashSize;
  const blobs = [[0, Buffer.alloc(cdLen)]];
  if (cmsPayload) {
    const cms = Buffer.alloc(8 + cmsPayload.length);
    cms.writeUInt32BE(0xfade0b01, 0);
    cms.writeUInt32BE(cms.length, 4);
    cmsPayload.copy(cms, 8);
    blobs.push([0x10000, cms]);
  }
  const sbHeader = 12 + blobs.length * 8;
  const sbLength = sbHeader + blobs.reduce((sum, [, blob]) => sum + blob.length, 0);
  // LC_CODE_SIGNATURE sits inside the hashed prefix, so write its size before hashing code pages.
  const sigAt = 32 + segSize;
  prefix.writeUInt32LE(0x1d, sigAt);
  prefix.writeUInt32LE(sigCmdSize, sigAt + 4);
  prefix.writeUInt32LE(codeLimit, sigAt + 8);
  prefix.writeUInt32LE(sbLength, sigAt + 12);

  const cd = blobs[0][1];
  cd.writeUInt32BE(0xfade0c02, 0);
  cd.writeUInt32BE(cdLen, 4);
  cd.writeUInt32BE(0x20001, 8);
  cd.writeUInt32BE(adhoc ? 0x2 : 0x0, 12);
  cd.writeUInt32BE(hashOffset, 16);
  cd.writeUInt32BE(identOffset, 20);
  cd.writeUInt32BE(nSpecialSlots, 24);
  cd.writeUInt32BE(nCodeSlots, 28);
  cd.writeUInt32BE(effectiveLimit, 32);
  cd[36] = hashSize;
  cd[37] = 2; // SHA-256
  cd[39] = pageSizeLog2;
  ident.copy(cd, identOffset);
  if (infoBytes) sha256(infoBytes).copy(cd, hashOffset - 1 * hashSize);
  if (codeResourcesBytes) sha256(codeResourcesBytes).copy(cd, hashOffset - 3 * hashSize);
  for (let i = 0; i < nCodeSlots; i++) {
    const start = i * pageSize, end = Math.min(start + pageSize, effectiveLimit);
    sha256(prefix.subarray(start, end)).copy(cd, hashOffset + i * hashSize);
  }

  const superBlob = Buffer.alloc(sbLength);
  superBlob.writeUInt32BE(0xfade0cc0, 0);
  superBlob.writeUInt32BE(sbLength, 4);
  superBlob.writeUInt32BE(blobs.length, 8);
  let cursor = sbHeader;
  blobs.forEach(([type, blob], i) => {
    superBlob.writeUInt32BE(type, 12 + i * 8);
    superBlob.writeUInt32BE(cursor, 16 + i * 8);
    blob.copy(superBlob, cursor);
    cursor += blob.length;
  });

  writeFileSync(path, Buffer.concat([prefix, superBlob, ...(trailingBytes ? [Buffer.alloc(trailingBytes)] : [])]));
  return sha256(cd).subarray(0, 20);
}

function writeCodeResources(bundleDir, files2) {
  const xml = plistFile({
    files2,
    rules2: {
      '^.*': true,
      '^Info\\.plist$': { omit: true, weight: 20 },
      '^_CodeSignature/': { omit: true, weight: 20 },
      '^(Frameworks|PlugIns)/': { nested: true, weight: 10 },
    },
  });
  // plistFile encodes strings; rewrite base64 hash2/cdhash slots as plist <data> tags matching Apple CodeResources.
  const dataXml = xml.replace(/<key>(hash2|cdhash)<\/key>\s*<string>([^<]+)<\/string>/g, '<key>$1</key><data>$2</data>');
  mkdirSync(resolve(bundleDir, '_CodeSignature'), { recursive: true });
  const bytes = Buffer.from(dataXml, 'utf8');
  writeFileSync(resolve(bundleDir, '_CodeSignature/CodeResources'), bytes);
  return bytes;
}

test('verifyCodeSignature verifies ad-hoc nested iOS bundles, catches tampering, and delegates CMS signatures', async () => {
  const root = temp();
  const sha256B64 = (buf) => createHash('sha256').update(buf).digest('base64');
  const app = resolve(root, 'Fixture.app');
  const fw = resolve(app, 'Frameworks/ExactCore.framework');
  const ext = resolve(app, 'PlugIns/ExactWidgets.appex');
  const dylib = resolve(app, 'Frameworks/libexact_web.dylib');
  mkdirSync(fw, { recursive: true });
  mkdirSync(ext, { recursive: true });

  const fwResource = Buffer.from('framework-data');
  writeFileSync(resolve(fw, 'data.txt'), fwResource);
  const fwInfo = Buffer.from(plistFile({ CFBundleExecutable: 'ExactCore', CFBundleIdentifier: 'com.example.core' }));
  writeFileSync(resolve(fw, 'Info.plist'), fwInfo);
  const fwCr = writeCodeResources(fw, { 'data.txt': { hash2: sha256B64(fwResource) } });
  const fwCdHash = writeSignedMacho(resolve(fw, 'ExactCore'), { id: 'com.example.core', infoBytes: fwInfo, codeResourcesBytes: fwCr, codeFill: 0x11 });

  const extInfo = Buffer.from(plistFile({ CFBundleExecutable: 'ExactWidgets', CFBundleIdentifier: 'com.example.widgets' }));
  writeFileSync(resolve(ext, 'Info.plist'), extInfo);
  const extCr = writeCodeResources(ext, {});
  const extCdHash = writeSignedMacho(resolve(ext, 'ExactWidgets'), { id: 'com.example.widgets', infoBytes: extInfo, codeResourcesBytes: extCr, codeFill: 0x22 });

  const dylibCdHash = writeSignedMacho(dylib, { id: 'libexact_web', codeFill: 0x33 });

  const receipt = Buffer.from('{"build":{"productionRepack":true}}');
  writeFileSync(resolve(app, 'receipt.json'), receipt);
  const appInfo = Buffer.from(plistFile({ CFBundleExecutable: 'Fixture', CFBundleIdentifier: 'com.example.fixture' }));
  writeFileSync(resolve(app, 'Info.plist'), appInfo);
  const appCr = writeCodeResources(app, {
    'receipt.json': { hash2: sha256B64(receipt) },
    'Frameworks/ExactCore.framework': { cdhash: fwCdHash.toString('base64'), requirement: `cdhash H"${fwCdHash.toString('hex')}"` },
    'PlugIns/ExactWidgets.appex': { cdhash: extCdHash.toString('base64'), requirement: `cdhash H"${extCdHash.toString('hex')}"` },
    'Frameworks/libexact_web.dylib': { cdhash: dylibCdHash.toString('base64'), requirement: `cdhash H"${dylibCdHash.toString('hex')}"` },
  });
  writeSignedMacho(resolve(app, 'Fixture'), { id: 'com.example.fixture', infoBytes: appInfo, codeResourcesBytes: appCr, codeFill: 0x44 });

  expect(() => verifyCodeSignature(app, { deep: true, strict: true })).not.toThrow();

  // Exercise the exact Linux adapter subprocess path (`appleCommand('codesign', ['--verify', '--deep', '--strict', ...])`).
  const { appleCommand } = await import('./toolchain.mjs');
  const cliOk = spawnSync(...appleCommand('codesign', ['--verify', '--deep', '--strict', app], { encoding: 'utf8' }, 'linux'));
  expect(cliOk.status, cliOk.stderr).toBe(0);

  // Tampered sealed resource fails both directly and through the Linux CLI adapter.
  writeFileSync(resolve(app, 'receipt.json'), '{"build":{"productionRepack":false}}');
  expect(() => verifyCodeSignature(app, { deep: true, strict: true })).toThrow('sealed resource modified: receipt.json');
  const cliBad = spawnSync(...appleCommand('codesign', ['--verify', '--deep', '--strict', app], { encoding: 'utf8' }, 'linux'));
  expect(cliBad.status).not.toBe(0);
  expect(cliBad.stderr).toContain('sealed resource modified: receipt.json');
  writeFileSync(resolve(app, 'receipt.json'), receipt);

  // Unsealed extra resource fails under --strict.
  writeFileSync(resolve(app, 'injected.txt'), 'unsealed');
  expect(() => verifyCodeSignature(app, { deep: true, strict: true })).toThrow('unsealed resource: injected.txt');
  rmSync(resolve(app, 'injected.txt'));

  // Tampered nested framework resource fails under --deep.
  writeFileSync(resolve(fw, 'data.txt'), 'tampered');
  expect(() => verifyCodeSignature(app, { deep: true, strict: true })).toThrow('sealed resource modified: data.txt');
  writeFileSync(resolve(fw, 'data.txt'), fwResource);

  // Tampered nested extension executable fails under --deep.
  const extBytes = readFileSync(resolve(ext, 'ExactWidgets'));
  extBytes[600] ^= 0xff;
  writeFileSync(resolve(ext, 'ExactWidgets'), extBytes);
  expect(() => verifyCodeSignature(app, { deep: true, strict: true })).toThrow('modified code at page 0');
  extBytes[600] ^= 0xff;
  writeFileSync(resolve(ext, 'ExactWidgets'), extBytes);

  // Tampered loose dylib fails under --deep.
  const dylibBytes = readFileSync(dylib);
  dylibBytes[600] ^= 0xff;
  writeFileSync(dylib, dylibBytes);
  expect(() => verifyCodeSignature(app, { deep: true, strict: true })).toThrow('modified code at page 0');
  dylibBytes[600] ^= 0xff;
  writeFileSync(dylib, dylibBytes);

  // Tampered Info.plist fails.
  writeFileSync(resolve(app, 'Info.plist'), plistFile({ CFBundleExecutable: 'Fixture', CFBundleIdentifier: 'com.example.tampered' }));
  expect(() => verifyCodeSignature(app, { deep: true, strict: true })).toThrow('Info.plist does not match sealed signature');
  writeFileSync(resolve(app, 'Info.plist'), appInfo);

  // Tampered main executable code fails.
  const appBytes = readFileSync(resolve(app, 'Fixture'));
  appBytes[600] ^= 0xff;
  writeFileSync(resolve(app, 'Fixture'), appBytes);
  expect(() => verifyCodeSignature(app, { deep: true, strict: true })).toThrow('modified code at page 0');
  appBytes[600] ^= 0xff;
  writeFileSync(resolve(app, 'Fixture'), appBytes);

  // Unsigned Mach-O fails.
  expect(() => verifyCodeSignature(macho())).toThrow('code object is not signed at all');

  // Non-ad-hoc CMS signature delegates to EXACT_APPLE_CODESIGN (`rcodesign verify --config-file /dev/null <path>`).
  const cmsBin = resolve(root, 'CmsSigned');
  writeSignedMacho(cmsBin, { id: 'com.example.cms', adhoc: false, cmsPayload: Buffer.from('cms-bytes') });
  const okSigner = resolve(root, 'rcodesign-ok'), failSigner = resolve(root, 'rcodesign-fail');
  writeFileSync(okSigner, '#!/bin/sh\ntest "$1" = "verify" && test "$2" = "--config-file" && test "$3" = "/dev/null" && test -f "$4"\n');
  writeFileSync(failSigner, '#!/bin/sh\necho "bad cms" >&2; exit 1\n');
  chmodSync(okSigner, 0o755); chmodSync(failSigner, 0o755);
  expect(() => verifyCodeSignature(cmsBin, { env: { ...process.env, EXACT_APPLE_CODESIGN: okSigner } })).not.toThrow();
  expect(() => verifyCodeSignature(cmsBin, { env: { ...process.env, EXACT_APPLE_CODESIGN: failSigner } })).toThrow('bad cms');
});

test('verifyCodeSignature requires complete signed prefix coverage, valid page size, and exact code slot counts', () => {
  const root = temp();
  // Zero codeLimit with zero code slots on a nonempty Mach-O must be rejected.
  const zeroLimit = resolve(root, 'ZeroLimit');
  writeSignedMacho(zeroLimit, { codeLimitOverride: 0, nCodeSlotsOverride: 0 });
  expect(() => verifyCodeSignature(zeroLimit)).toThrow('does not cover the signed Mach-O prefix');

  // Truncated codeLimit stopping before the end of executable code must be rejected.
  const shortLimit = resolve(root, 'ShortLimit');
  writeSignedMacho(shortLimit, { prefixSize: 8192, codeLimitOverride: 4096, nCodeSlotsOverride: 1 });
  expect(() => verifyCodeSignature(shortLimit)).toThrow('does not cover the signed Mach-O prefix');

  // Invalid pageSizeLog2 >= 31 must be rejected rather than overflowing bitwise shift.
  const badPage = resolve(root, 'BadPage');
  writeSignedMacho(badPage, { pageSizeLog2: 31, nCodeSlotsOverride: 1 });
  expect(() => verifyCodeSignature(badPage)).toThrow('unsupported CodeDirectory pageSize');

  // Mismatched code slot count must be rejected.
  const extraSlot = resolve(root, 'ExtraSlot');
  writeSignedMacho(extraSlot, { prefixSize: 4096, nCodeSlotsOverride: 2 });
  expect(() => verifyCodeSignature(extraSlot)).toThrow('code slot count mismatch');

  // Trailing unsigned bytes past LC_CODE_SIGNATURE must be rejected.
  const trailing = resolve(root, 'Trailing');
  writeSignedMacho(trailing, { trailingBytes: 16 });
  expect(() => verifyCodeSignature(trailing)).toThrow('invalid LC_CODE_SIGNATURE bounds');

  // Non-__LINKEDIT segment extending past LC_CODE_SIGNATURE must be rejected.
  const overflow = resolve(root, 'SegmentOverflow');
  writeSignedMacho(overflow, { segmentOverflow: 16 });
  expect(() => verifyCodeSignature(overflow)).toThrow('extends past LC_CODE_SIGNATURE');

  // Valid multi-page Mach-O passes and catches modification on page 1.
  const multi = resolve(root, 'MultiPage');
  writeSignedMacho(multi, { prefixSize: 8192 });
  expect(() => verifyCodeSignature(multi)).not.toThrow();
  const bytes = readFileSync(multi);
  bytes[5000] ^= 0xff;
  writeFileSync(multi, bytes);
  expect(() => verifyCodeSignature(multi)).toThrow('modified code at page 1');
});

test('machoUuids, syncMachoUuids, and occurrencesOutsideLinked handle universal Mach-O images across slices', () => {
  const root = temp();
  const sliceWith = (cputype, cpusubtype, uuidByte, payload = '') => {
    const body = Buffer.alloc(128);
    body.writeUInt32LE(0xfeedfacf, 0);
    body.writeUInt32LE(cputype, 4);
    body.writeUInt32LE(cpusubtype >>> 0, 8);
    body.writeUInt32LE(1, 16);
    body.writeUInt32LE(24, 20);
    body.writeUInt32LE(0x1b, 32);
    body.writeUInt32LE(24, 36);
    body.fill(uuidByte, 40, 56);
    if (payload) body.write(payload, 64, 'utf8');
    return body;
  };
  const fat64 = (entries) => {
    const head = Buffer.alloc(8 + entries.length * 32);
    head.writeUInt32BE(0xcafebabf, 0);
    head.writeUInt32BE(entries.length, 4);
    let offset = head.length;
    entries.forEach(({ cputype, cpusubtype, bytes }, i) => {
      const at = 8 + i * 32;
      head.writeUInt32BE(cputype, at);
      head.writeUInt32BE(cpusubtype >>> 0, at + 4);
      head.writeBigUInt64BE(BigInt(offset), at + 8);
      head.writeBigUInt64BE(BigInt(bytes.length), at + 16);
      offset += bytes.length;
    });
    return Buffer.concat([head, ...entries.map(e => e.bytes)]);
  };
  const ARM64 = 0x0100000c, ARM64E = 2, X86_64 = 0x01000007;
  const clean = resolve(root, 'VendorClean'), dirty = resolve(root, 'VendorDirty'), dsym = resolve(root, 'VendorDsym');
  writeFileSync(clean, fat64([
    { cputype: ARM64, cpusubtype: 0, bytes: sliceWith(ARM64, 0, 0xaa) },
    { cputype: ARM64, cpusubtype: ARM64E, bytes: sliceWith(ARM64, ARM64E, 0xbb) },
  ]));
  writeFileSync(dsym, readFileSync(clean));
  expect([...machoUuids(clean).keys()]).toEqual([`${ARM64}:0`, `${ARM64}:${ARM64E}`]);
  expect(() => syncMachoUuids(dsym, clean, clean)).not.toThrow();
  expect(occurrencesOutsideLinked(clean, 'com.example.base', { allowLinked: false })).toBe(0);

  writeFileSync(dirty, fat64([
    { cputype: ARM64, cpusubtype: 0, bytes: sliceWith(ARM64, 0, 0xaa) },
    { cputype: X86_64, cpusubtype: 3, bytes: sliceWith(X86_64, 3, 0xcc, 'com.example.base') },
  ]));
  expect(occurrencesOutsideLinked(dirty, 'com.example.base', { allowLinked: false })).toBe(1);
});
