// The linked plan's sections, written after the link.
//
// The link carries the plan, its compat.json and the module's bytecode in __TEXT (scripts/linked-plan.mjs;
// host/apple/src/baked.rs reads them with getsectiondata). __TEXT's later sections (__unwind_info, __eh_frame) and
// the segments after it cannot move without a link, so a section can take new bytes only where it already has room.
// A product linked with reserved room (`reserveLinkedPlan`) takes the bake's bytes afterwards (`fitLinkedSections`):
// the section's size is the bytes, and the rest of its room is zeros no reader sees. A link whose inputs are then
// the same for every plan of a size (the shared widget core) need not run again when only the plan changes.
import { spawnSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { closeSync, existsSync, fstatSync, lstatSync, mkdirSync, openSync, readdirSync, readFileSync, readlinkSync, readSync, realpathSync, renameSync, statSync, writeFileSync, writeSync } from 'node:fs';
import { basename, relative, resolve, sep } from 'node:path';
import { plistCommand } from './plist.mjs';

export const LINKED_SECTIONS = { plan: '__exact_plan', compat: '__exact_compat', bytecode: '__exact_hbc' };
/** A simulator executable's entitlements (build.mjs entitledArgs), which simulator Security reads by the section's size:
 * a repack base links them with room, so a repack can write another app's (reserveEntitlements). */
export const ENTITLEMENTS_SECTION = { entitlements: '__entitlements' };
const FILES = { plan: 'app.plan', compat: 'compat.json', bytecode: 'app.hbc' };
const MH_MAGIC = 0xfeedface, MH_MAGIC_64 = 0xfeedfacf, FAT_MAGIC = 0xcafebabe, FAT_MAGIC_64 = 0xcafebabf;
const CPU_SUBTYPE_MASK = 0x00ffffff;
const LC_SYMTAB = 0x2, LC_SEGMENT_64 = 0x19, LC_UUID = 0x1b, LC_CODE_SIGNATURE = 0x1d;
const CSMAGIC_EMBEDDED_SIGNATURE = 0xfade0cc0, CSMAGIC_CODEDIRECTORY = 0xfade0c02;
const CSMAGIC_REQUIREMENTS = 0xfade0c01, CSMAGIC_ENTITLEMENTS = 0xfade7171, CSMAGIC_DER_ENTITLEMENTS = 0xfade7172, CSMAGIC_BLOBWRAPPER = 0xfade0b01;
const CSSLOT_CODEDIRECTORY = 0, CSSLOT_REQUIREMENTS = 2, CSSLOT_ENTITLEMENTS = 5, CSSLOT_DER_ENTITLEMENTS = 7, CSSLOT_SIGNATURESLOT = 0x10000;
const CS_ADHOC = 0x00000002;
const MAX_FAT_SLICES = 16, MAX_SUPERBLOB_COUNT = 256, MAX_BUNDLE_DEPTH = 16, MAX_WALK_DEPTH = 64;
const CODE_HASH_TYPES = { 1: { algo: 'sha1', size: 20 }, 2: { algo: 'sha256', size: 32 }, 3: { algo: 'sha256', size: 20 }, 4: { algo: 'sha384', size: 48 } };
const NESTED_BUNDLE_RE = /\.(app|appex|framework|xpc|plugin|kext|qlgenerator|bundle)$/;

function readSliceDescriptors(fd, path, fileSize) {
  if (fileSize < 28) throw new Error(`${path}: not a Mach-O binary`);
  const head = Buffer.alloc(8);
  if (readSync(fd, head, 0, 8, 0) !== 8) throw new Error(`${path}: truncated Mach-O header`);
  const fatMagic = head.readUInt32BE(0);
  if (fatMagic !== FAT_MAGIC && fatMagic !== FAT_MAGIC_64) return [{ offset: 0, size: fileSize }];
  const count = head.readUInt32BE(4), width = fatMagic === FAT_MAGIC_64 ? 32 : 20;
  const headerEnd = 8 + count * width;
  if (!count || count > MAX_FAT_SLICES || headerEnd > fileSize) {
    throw new Error(`${path}: invalid universal Mach-O slice count`);
  }
  const table = Buffer.alloc(count * width);
  if (readSync(fd, table, 0, table.length, 8) !== table.length) {
    throw new Error(`${path}: truncated universal Mach-O header`);
  }
  const slices = [];
  for (let i = 0; i < count; i++) {
    const at = i * width;
    const offset = width === 32 ? Number(table.readBigUInt64BE(at + 8)) : table.readUInt32BE(at + 8);
    const size = width === 32 ? Number(table.readBigUInt64BE(at + 16)) : table.readUInt32BE(at + 12);
    if (!Number.isSafeInteger(offset) || !Number.isSafeInteger(size) || offset < headerEnd || size < 28 || offset + size > fileSize) {
      throw new Error(`${path}: universal Mach-O slice ${i} runs past file`);
    }
    slices.push({ offset, size });
  }
  return slices;
}

function readSliceUuids(fd, path) {
  const fileSize = fstatSync(fd).size;
  const descriptors = readSliceDescriptors(fd, path, fileSize);
  const slices = new Map();
  for (const { offset, size } of descriptors) {
    const head = Buffer.alloc(32);
    const headRead = readSync(fd, head, 0, Math.min(32, size), offset);
    if (headRead < 28) throw new Error(`${path}: truncated Mach-O header`);
    const magic = head.readUInt32LE(0);
    const headerSize = magic === MH_MAGIC_64 ? 32 : magic === MH_MAGIC ? 28 : 0;
    if (!headerSize || headRead < headerSize) throw new Error(`${path}: expected a little-endian Mach-O`);
    const cputype = head.readUInt32LE(4), cpusubtype = head.readUInt32LE(8) & CPU_SUBTYPE_MASK;
    const ncmds = head.readUInt32LE(16), sizeofcmds = head.readUInt32LE(20);
    const length = headerSize + sizeofcmds;
    if (length > size) throw new Error(`${path}: truncated Mach-O commands`);
    const commands = Buffer.alloc(length);
    if (readSync(fd, commands, 0, length, offset) !== length) {
      throw new Error(`${path}: truncated Mach-O commands`);
    }
    let uuidAt = null;
    for (let i = 0, at = headerSize; i < ncmds; i++) {
      if (at + 8 > length) throw new Error(`${path}: truncated Mach-O load command`);
      const cmd = commands.readUInt32LE(at), cmdSize = commands.readUInt32LE(at + 4);
      if (cmdSize < 8 || at + cmdSize > length) throw new Error(`${path}: invalid Mach-O load command size`);
      if (cmd === LC_UUID) {
        if (uuidAt !== null || cmdSize !== 24) throw new Error(`${path}: invalid Mach-O UUID command`);
        uuidAt = at;
      }
      at += cmdSize;
    }
    if (uuidAt === null) throw new Error(`${path}: missing Mach-O UUID`);
    const arch = `${cputype}:${cpusubtype}`;
    if (slices.has(arch)) throw new Error(`${path}: duplicate Mach-O architecture ${arch}`);
    slices.set(arch, { uuid: Buffer.from(commands.subarray(uuidAt + 8, uuidAt + 24)), fileOffset: offset + uuidAt + 8 });
  }
  return slices;
}

/** Read the Mach-O UUID of every architecture slice in a thin or universal Mach-O, keyed by `cputype:subtype`. */
export function machoUuids(path) {
  const fd = openSync(path, 'r');
  try {
    return new Map([...readSliceUuids(fd, path)].map(([arch, { uuid }]) => [arch, uuid]));
  } finally { closeSync(fd); }
}

/** Verify that a thin or universal dSYM's per-architecture UUIDs match `base`, then update only slices whose UUIDs
 * changed in `binary` while preserving every unchanged slice untouched. */
export function syncMachoUuids(image, base, binary) {
  const baseMap = machoUuids(base), binaryMap = machoUuids(binary);
  if (baseMap.size !== binaryMap.size || [...baseMap.keys()].some(arch => !binaryMap.has(arch))) {
    throw new Error(`${binary}: Mach-O architectures do not match ${base}`);
  }
  const fd = openSync(image, 'r');
  let dsymMap;
  try { dsymMap = readSliceUuids(fd, image); }
  finally { closeSync(fd); }
  if (dsymMap.size !== baseMap.size || [...baseMap.keys()].some(arch => !dsymMap.has(arch))) {
    throw new Error(`${image}: dSYM architectures do not match the base binary`);
  }
  const writes = [];
  for (const [arch, baseUuid] of baseMap) {
    const dsym = dsymMap.get(arch), targetUuid = binaryMap.get(arch);
    if (!dsym.uuid.equals(baseUuid)) throw new Error(`${image}: dSYM UUID does not match the base binary`);
    if (!targetUuid.equals(baseUuid)) writes.push([dsym.fileOffset, targetUuid]);
  }
  if (!writes.length) return;
  const writable = openSync(image, 'r+');
  try {
    for (const [at, uuid] of writes) writeSync(writable, uuid, 0, 16, at);
  } finally { closeSync(writable); }
}

/** The room a section is linked with: twice its bytes, and never less than twice `minimum`, in 16 KiB pages. Every
 * bake up to `minimum` gets the same room, so apps that differ only in their plans link with one layout (a repack onto
 * another app's base is then byte for byte what that app's full build links). */
export const reservedSize = (bytes, minimum = 1 << 20) => Math.ceil(Math.max(2 * bytes, 2 * minimum) / 16384) * 16384;

/** Copies of a linked bake directory's three files, each padded with zeros to its reserved room, in `dir/reserved`; the
 * directory to link from (linkedPlanArgs). A file is rewritten only when its bytes change, so an unchanged plan keeps
 * the link's inputs as they were. The room depends only on the size, rounded, so a small edit keeps the same layout. */
export function reserveLinkedPlan(dir) {
  const out = resolve(dir, 'reserved');
  mkdirSync(out, { recursive: true });
  for (const [kind, file] of Object.entries(FILES)) {
    const bytes = readFileSync(resolve(dir, file)), padded = Buffer.alloc(reservedSize(bytes.length, kind === 'compat' ? 65536 : 1 << 20));
    bytes.copy(padded);
    const path = resolve(out, file);
    try { if (statSync(path).size === padded.length && readFileSync(path).equals(padded)) continue; } catch { /* none yet */ }
    writeFileSync(`${path}.${process.pid}.tmp`, padded);
    renameSync(`${path}.${process.pid}.tmp`, path);
  }
  return out;
}

/** The __TEXT sections of a thin 64-bit Mach-O, in file order: name, file offset, size, and where its header's size
 * field is. A universal (fat) file is refused: an iOS device archive has one arm64 slice. */
export function textSections(bytes) {
  if (bytes.length < 32 || bytes.readUInt32LE(0) !== MH_MAGIC_64) throw new Error('not a thin 64-bit Mach-O');
  const ncmds = bytes.readUInt32LE(16), sizeofcmds = bytes.readUInt32LE(20), sections = [];
  let at = 32; const end = 32 + sizeofcmds;
  if (end > bytes.length) throw new Error('Mach-O load commands run past the file');
  let text = null;
  for (let i = 0; i < ncmds; i++) {
    if (at + 8 > end) throw new Error('Mach-O load command runs past its table');
    const cmd = bytes.readUInt32LE(at), size = bytes.readUInt32LE(at + 4);
    if (size < 8 || at + size > end) throw new Error('invalid Mach-O load command size');
    if (cmd === LC_SEGMENT_64 && bytes.toString('latin1', at + 8, at + 24).replace(/\0+$/, '') === '__TEXT') {
      const fileoff = Number(bytes.readBigUInt64LE(at + 40)), filesize = Number(bytes.readBigUInt64LE(at + 48)), nsects = bytes.readUInt32LE(at + 64);
      if (72 + nsects * 80 > size) throw new Error('__TEXT names more sections than its command holds');
      text = { fileoff, filesize };
      for (let s = 0; s < nsects; s++) {
        const h = at + 72 + s * 80;
        sections.push({ name: bytes.toString('latin1', h, h + 16).replace(/\0+$/, ''), offset: bytes.readUInt32LE(h + 48), size: Number(bytes.readBigUInt64LE(h + 40)), header: h, flags: bytes.readUInt32LE(h + 64) });
      }
    }
    at += size;
  }
  if (!text) throw new Error('Mach-O has no __TEXT segment');
  sections.sort((a, b) => a.offset - b.offset);
  // Each section's room: up to the next section, or to the end of __TEXT for the last.
  sections.forEach((s, i) => { s.room = (sections[i + 1]?.offset ?? text.fileoff + text.filesize) - s.offset; });
  return sections;
}

/** Each linked section's current bytes, or those of other __TEXT sections named as `sections` names them (ENTITLEMENTS_SECTION). */
export function readLinkedSections(executable, sections = LINKED_SECTIONS) {
  // The load commands, then each section's bytes: never the whole (tens of megabytes) executable.
  const fd = openSync(executable, 'r');
  try {
    const head = Buffer.alloc(32); readSync(fd, head, 0, 32, 0);
    if (head.readUInt32LE(0) !== MH_MAGIC_64) throw new Error(`${executable} is not a thin 64-bit Mach-O`);
    const commands = Buffer.alloc(32 + head.readUInt32LE(20)); readSync(fd, commands, 0, commands.length, 0);
    const found = textSections(commands), out = {};
    for (const [kind, name] of Object.entries(sections)) {
      const s = found.find(item => item.name === name);
      if (!s) throw new Error(`${executable} has no __TEXT,${name}`);
      out[kind] = Buffer.alloc(s.size); readSync(fd, out[kind], 0, s.size, s.offset);
    }
    return out;
  } finally { closeSync(fd); }
}

/** A copy of the entitlements plist at `path`, padded with zeros to its reserved room (at least 64 KiB), at
 * `<path>.reserved`: what a simulator repack base links (fitEntitlements writes its real size after the link). Rewritten
 * only when its bytes change, as reserveLinkedPlan's files are. Returns its path. */
export function reserveEntitlements(path) {
  const bytes = readFileSync(path), padded = Buffer.alloc(reservedSize(bytes.length, 32768)), out = `${path}.reserved`;
  bytes.copy(padded);
  try { if (readFileSync(out).equals(padded)) return out; } catch { /* none yet */ }
  writeFileSync(`${out}.${process.pid}.tmp`, padded);
  renameSync(`${out}.${process.pid}.tmp`, out);
  return out;
}
/** Write a simulator executable's entitlements into its __TEXT,__entitlements, as fitLinkedSections fits the plan. */
export const fitEntitlements = (executable, bytes) => fitLinkedSections(executable, { entitlements: Buffer.from(bytes) }, { sections: ENTITLEMENTS_SECTION });

/** Write `contents` ({plan, compat, bytecode}: Buffers) into the executable's linked sections, in place: each section's
 * size becomes its new bytes, and the rest of its room is zeroed. Throws, changing nothing, when one does not fit.
 * `sections` names other __TEXT sections to fit the same way, as readLinkedSections takes them; `uuidWith`, other bytes
 * the renewed UUID is derived from too.
 * The executable's code signature no longer matches; the caller signs it again. Returns each section's bytes and room. */
export function fitLinkedSections(executable, contents, { renewUuid = false, uuidWith = [], sections: named = LINKED_SECTIONS } = {}) {
  const fd = openSync(executable, 'r+');
  try {
    const head = Buffer.alloc(32); readSync(fd, head, 0, 32, 0);
    if (head.readUInt32LE(0) !== MH_MAGIC_64) throw new Error(`${executable} is not a thin 64-bit Mach-O`);
    const commands = Buffer.alloc(32 + head.readUInt32LE(20)); readSync(fd, commands, 0, commands.length, 0);
    const sections = textSections(commands);
    const plan = Object.entries(named).map(([kind, name]) => {
      const s = sections.find(item => item.name === name), bytes = contents[kind];
      if (!s) throw new Error(`${executable} has no __TEXT,${name}`);
      if (!Buffer.isBuffer(bytes)) throw new Error(`no new bytes for __TEXT,${name}`);
      // Every byte from the section's start to the next section's belongs to it alone (its reserve, then alignment).
      const room = s.room;
      if (bytes.length > room) throw Object.assign(new Error(`__TEXT,${name} needs ${bytes.length} bytes; the base executable has room for ${room}`), { code: 'EXACT_SECTION_ROOM' });
      return { s, bytes, room, kind };
    });
    for (const { s, bytes, room } of plan) {
      const filled = Buffer.alloc(room); bytes.copy(filled);
      writeSync(fd, filled, 0, room, s.offset);
      const size = Buffer.alloc(8); size.writeBigUInt64LE(BigInt(bytes.length));
      writeSync(fd, size, 0, 8, s.header + 40);
    }
    // A repack's executable is a new binary: its own UUID (what symbolication and the system's caches key by), derived
    // from the base's and the new sections, never the base's. The linker's own derivation needs the whole link.
    if (renewUuid) {
      const at = loadCommand(commands, LC_UUID);
      if (at === null) throw new Error(`${executable} has no LC_UUID`);
      const hash = createHash('sha256').update(commands.subarray(at + 8, at + 24));
      for (const bytes of [...plan.map(({ bytes }) => bytes), ...uuidWith]) hash.update(createHash('sha256').update(bytes).digest());
      const uuid = hash.digest().subarray(0, 16);
      uuid[6] = (uuid[6] & 0x0f) | 0x50; uuid[8] = (uuid[8] & 0x3f) | 0x80; // an RFC 4122 name-based UUID's version and variant
      writeSync(fd, uuid, 0, 16, at + 8);
    }
    return Object.fromEntries(plan.map(({ kind, bytes, room }) => [kind, { bytes: bytes.length, room }]));
  } finally { closeSync(fd); }
}

/** How often `text` appears in a thin Mach-O outside its linked sections (their whole room), its code signature and the
 * strings only debug symbols (stabs) name: the bytes a repack keeps from the base that the app may read. An app's id
 * there is compiled in, and would ship in another app's repack. A simulator build's debug map names its object paths
 * (N_OSO: target/clients/<key>/<app id>/...), which nothing the app runs reads; any other symbol's name is counted
 * (dladdr returns a local symbol's), and so is a debug string another symbol's name shares. */
export function occurrencesOutsideLinked(executable, text, { allowLinked = true } = {}) {
  const bytes = readFileSync(executable), needle = Buffer.from(text, 'utf8');
  if (!needle.length) return 0;
  const slices = machoSlices(executable, bytes);
  if (allowLinked && slices.length > 1) throw new Error(`${executable} is not a thin 64-bit Mach-O`);
  const within = (ranges, at) => ranges.some(([from, to]) => at >= from && at + needle.length <= to);
  let count = 0;
  for (const slice of slices) {
    if (slice.length < 28) throw new Error(`${executable} is not a thin 64-bit Mach-O`);
    const magic = slice.readUInt32LE(0);
    const headerSize = magic === MH_MAGIC_64 ? 32 : (!allowLinked && magic === MH_MAGIC ? 28 : 0);
    if (!headerSize || slice.length < headerSize) throw new Error(`${executable} is not a thin 64-bit Mach-O`);
    const cmdEnd = headerSize + slice.readUInt32LE(20);
    if (cmdEnd > slice.length) throw new Error(`${executable}: Mach-O load commands run past slice`);
    const commands = slice.subarray(0, cmdEnd);
    // The entitlements too: a simulator repack writes them again (repack.mjs --simulator).
    const skip = allowLinked ? textSections(commands).filter(s => [...Object.values(LINKED_SECTIONS), ...Object.values(ENTITLEMENTS_SECTION)].includes(s.name)).map(s => [s.offset, s.offset + s.room]) : [];
    const signature = loadCommand(commands, LC_CODE_SIGNATURE, headerSize);
    if (signature !== null) { const off = commands.readUInt32LE(signature + 8); skip.push([off, off + commands.readUInt32LE(signature + 12)]); }
    const { debug, named } = symbolStrings(slice, commands, headerSize);
    for (let at = slice.indexOf(needle); at !== -1; at = slice.indexOf(needle, at + 1)) {
      if (within(skip, at)) continue;
      if (within(debug, at) && !named.some(([from, to]) => at < to && at + needle.length > from)) continue;
      count++;
    }
  }
  return count;
}

/** The string table's strings (file ranges, to their NUL) that debug symbols (stabs: n_type & N_STAB) name, and those
 * every other symbol names. */
function symbolStrings(bytes, commands, headerSize = 32) {
  const symtab = loadCommand(commands, LC_SYMTAB, headerSize), debug = [], named = [];
  if (symtab === null) return { debug, named };
  const entrySize = headerSize === 32 ? 16 : 12;
  const symoff = commands.readUInt32LE(symtab + 8), nsyms = commands.readUInt32LE(symtab + 12);
  const stroff = commands.readUInt32LE(symtab + 16), strsize = commands.readUInt32LE(symtab + 20);
  for (let i = 0; i < nsyms && symoff + i * entrySize + entrySize <= bytes.length; i++) {
    const strx = bytes.readUInt32LE(symoff + i * entrySize), type = bytes[symoff + i * entrySize + 4];
    if (!strx || strx >= strsize) continue;
    const from = stroff + strx, end = bytes.indexOf(0, from), to = end === -1 || end > stroff + strsize ? stroff + strsize : end;
    (type & 0xe0 ? debug : named).push([from, to]);
  }
  return { debug, named };
}

/** The offset of the first load command `cmd` in a Mach-O's header bytes, or null. */
function loadCommand(bytes, cmd, headerSize = 32) {
  let at = headerSize;
  for (let i = 0, n = bytes.readUInt32LE(16); i < n; i++) {
    if (at + 8 > bytes.length) return null;
    const size = bytes.readUInt32LE(at + 4);
    if (size < 8 || at + size > bytes.length) return null;
    if (bytes.readUInt32LE(at) === cmd) return at;
    at += size;
  }
  return null;
}

const codeDigest = (hashType, bytes) => {
  const spec = CODE_HASH_TYPES[hashType];
  if (!spec) throw new Error(`unsupported CodeDirectory hashType ${hashType}`);
  return createHash(spec.algo).update(bytes).digest().subarray(0, spec.size);
};

function readPlistPortable(path) {
  const [cmd, args] = plistCommand(['-convert', 'json', '-o', '-', path]);
  const r = spawnSync(cmd, args, { encoding: 'utf8', maxBuffer: 32 * 1024 * 1024 });
  if (r.status !== 0) throw new Error(`cannot read plist ${path}: ${(r.stderr || r.error?.message || '').trim()}`);
  return JSON.parse(r.stdout);
}

function machoSlices(path, bytes) {
  if (bytes.length < 4) throw new Error(`${path}: not a Mach-O binary`);
  const magic = bytes.readUInt32BE(0);
  if (magic !== FAT_MAGIC && magic !== FAT_MAGIC_64) return [bytes];
  if (bytes.length < 8) throw new Error(`${path}: truncated universal Mach-O header`);
  const count = bytes.readUInt32BE(4), width = magic === FAT_MAGIC_64 ? 32 : 20;
  if (!count || count > MAX_FAT_SLICES || 8 + count * width > bytes.length) throw new Error(`${path}: invalid universal Mach-O slice count`);
  return Array.from({ length: count }, (_, i) => {
    const at = 8 + i * width;
    const offset = width === 32 ? Number(bytes.readBigUInt64BE(at + 8)) : bytes.readUInt32BE(at + 8);
    const size = width === 32 ? Number(bytes.readBigUInt64BE(at + 16)) : bytes.readUInt32BE(at + 12);
    if (!Number.isSafeInteger(offset) || !Number.isSafeInteger(size) || offset < 8 + count * width || offset + size > bytes.length) {
      throw new Error(`${path}: universal Mach-O slice ${i} runs past file`);
    }
    return bytes.subarray(offset, offset + size);
  });
}

function isMachoFile(path) {
  const fd = openSync(path, 'r');
  try {
    const head = Buffer.alloc(4);
    if (readSync(fd, head, 0, 4, 0) < 4) return false;
    return head.readUInt32LE(0) === MH_MAGIC_64 || [FAT_MAGIC, FAT_MAGIC_64].includes(head.readUInt32BE(0));
  } finally { closeSync(fd); }
}

/** Verify the embedded LC_CODE_SIGNATURE of every slice in a Mach-O binary (code page digests, special slots
 * -1/-2/-3/-5/-7, and CMS via `rcodesign verify` when non-ad-hoc). Returns its CodeDirectory hashes. */
function verifyMachoSignature(path, { infoBytes = null, codeResourcesBytes = null, env = process.env } = {}) {
  const bytes = readFileSync(path);
  const slices = machoSlices(path, bytes);
  const cdHashes = [];
  let needsCmsVerify = false;
  for (const slice of slices) {
    if (slice.length < 32 || slice.readUInt32LE(0) !== MH_MAGIC_64) throw new Error(`${path}: expected a 64-bit Mach-O`);
    const ncmds = slice.readUInt32LE(16), cmdEnd = 32 + slice.readUInt32LE(20);
    if (cmdEnd > slice.length) throw new Error(`${path}: Mach-O load commands run past slice`);
    let sigCmd = null;
    const segments = [];
    for (let i = 0, at = 32; i < ncmds; i++) {
      if (at + 8 > cmdEnd) throw new Error(`${path}: truncated Mach-O load command`);
      const cmd = slice.readUInt32LE(at), size = slice.readUInt32LE(at + 4);
      if (size < 8 || at + size > cmdEnd) throw new Error(`${path}: invalid Mach-O load command size`);
      if (cmd === LC_SEGMENT_64) {
        if (size < 72) throw new Error(`${path}: truncated LC_SEGMENT_64 command`);
        const name = slice.toString('latin1', at + 8, at + 24).replace(/\0+$/, '');
        const fileoff = Number(slice.readBigUInt64LE(at + 40)), filesize = Number(slice.readBigUInt64LE(at + 48));
        if (!Number.isSafeInteger(fileoff) || !Number.isSafeInteger(filesize) || fileoff + filesize > slice.length) {
          throw new Error(`${path}: LC_SEGMENT_64 ${name} runs past slice`);
        }
        segments.push({ name, fileoff, filesize });
      } else if (cmd === LC_CODE_SIGNATURE) {
        if (sigCmd !== null) throw new Error(`${path}: duplicate LC_CODE_SIGNATURE command`);
        sigCmd = at;
      }
      at += size;
    }
    if (sigCmd === null || slice.readUInt32LE(sigCmd + 4) < 16) throw new Error(`${path}: code object is not signed at all`);
    const dataoff = slice.readUInt32LE(sigCmd + 8), datasize = slice.readUInt32LE(sigCmd + 12);
    if (dataoff < cmdEnd || datasize < 12 || dataoff + datasize !== slice.length) {
      throw new Error(`${path}: invalid LC_CODE_SIGNATURE bounds`);
    }
    for (const seg of segments) {
      if (seg.name === '__LINKEDIT') {
        if (dataoff < seg.fileoff || dataoff + datasize > seg.fileoff + seg.filesize) {
          throw new Error(`${path}: LC_CODE_SIGNATURE lies outside __LINKEDIT`);
        }
      } else if (seg.filesize > 0 && seg.fileoff + seg.filesize > dataoff) {
        throw new Error(`${path}: segment ${seg.name} extends past LC_CODE_SIGNATURE`);
      }
    }
    const sig = slice.subarray(dataoff, dataoff + datasize);
    const sbLength = sig.readUInt32BE(4), count = sig.readUInt32BE(8);
    if (sig.readUInt32BE(0) !== CSMAGIC_EMBEDDED_SIGNATURE || sbLength > datasize || count > MAX_SUPERBLOB_COUNT || 12 + count * 8 > sbLength) {
      throw new Error(`${path}: invalid code signature SuperBlob`);
    }
    const blobs = new Map(), codeDirs = [];
    for (let i = 0; i < count; i++) {
      const slotType = sig.readUInt32BE(12 + i * 8), offset = sig.readUInt32BE(16 + i * 8);
      if (offset < 12 + count * 8 || offset + 8 > sbLength) throw new Error(`${path}: SuperBlob entry ${i} out of bounds`);
      const blobLen = sig.readUInt32BE(offset + 4);
      if (blobLen < 8 || offset + blobLen > sbLength) throw new Error(`${path}: SuperBlob entry ${i} truncated`);
      const blob = sig.subarray(offset, offset + blobLen);
      blobs.set(slotType, blob);
      if (slotType === CSSLOT_CODEDIRECTORY || (slotType >= 0x1000 && slotType < 0x1005)) codeDirs.push(blob);
    }
    if (!blobs.has(CSSLOT_CODEDIRECTORY) || !codeDirs.length) throw new Error(`${path}: code signature has no CodeDirectory`);
    const cmsBlob = blobs.get(CSSLOT_SIGNATURESLOT);
    if (cmsBlob && cmsBlob.readUInt32BE(0) !== CSMAGIC_BLOBWRAPPER) throw new Error(`${path}: invalid CMS wrapper blob`);
    const hasCms = Boolean(cmsBlob && cmsBlob.length > 8);
    if (hasCms) needsCmsVerify = true;
    let allAdhoc = true;
    for (const cd of codeDirs) {
      if (cd.length < 44 || cd.readUInt32BE(0) !== CSMAGIC_CODEDIRECTORY || cd.readUInt32BE(4) !== cd.length) {
        throw new Error(`${path}: invalid CodeDirectory header`);
      }
      const version = cd.readUInt32BE(8), flags = cd.readUInt32BE(12);
      const hashOffset = cd.readUInt32BE(16), identOffset = cd.readUInt32BE(20);
      const nSpecialSlots = cd.readUInt32BE(24), nCodeSlots = cd.readUInt32BE(28);
      const codeLimit32 = cd.readUInt32BE(32), hashSize = cd[36], hashType = cd[37], pageSizeLog2 = cd[39];
      const spec = CODE_HASH_TYPES[hashType];
      if (!spec || hashSize !== spec.size) throw new Error(`${path}: unsupported CodeDirectory hash (${hashType}/${hashSize})`);
      if (identOffset < 44 || identOffset > cd.length) throw new Error(`${path}: invalid CodeDirectory identOffset`);
      if (version >= 0x20100 && cd.length >= 48 && identOffset >= 48 && cd.readUInt32BE(44) !== 0) {
        throw new Error(`${path}: unsupported CodeDirectory scatter vector`);
      }
      if ((flags & CS_ADHOC) === 0) allAdhoc = false;
      const cdHash = codeDigest(hashType, cd);
      cdHashes.push(cdHash);
      if (cdHash.length > 20) cdHashes.push(cdHash.subarray(0, 20));
      const limit64 = version >= 0x20300 && cd.length >= 64 && identOffset >= 64 ? cd.readBigUInt64BE(56) : 0n;
      if (limit64 > 0n && codeLimit32 !== 0) throw new Error(`${path}: CodeDirectory sets both codeLimit and codeLimit64`);
      const limit = limit64 > 0n ? Number(limit64) : codeLimit32;
      if (!Number.isSafeInteger(limit) || limit !== dataoff) {
        throw new Error(`${path}: CodeDirectory codeLimit (${limit}) does not cover the signed Mach-O prefix (${dataoff})`);
      }
      if (hashOffset < 44 + nSpecialSlots * hashSize || hashOffset + nCodeSlots * hashSize > cd.length) {
        throw new Error(`${path}: CodeDirectory slot table out of bounds`);
      }
      if (pageSizeLog2 > 30) throw new Error(`${path}: unsupported CodeDirectory pageSize (${pageSizeLog2})`);
      const pageSize = pageSizeLog2 === 0 ? limit : (2 ** pageSizeLog2);
      const expectedCodeSlots = Math.ceil(limit / pageSize);
      if (expectedCodeSlots < 1 || nCodeSlots !== expectedCodeSlots) {
        throw new Error(`${path}: CodeDirectory code slot count mismatch (${nCodeSlots}, expected ${expectedCodeSlots})`);
      }
      for (let i = 0; i < nCodeSlots; i++) {
        const start = i * pageSize, end = Math.min(start + pageSize, limit);
        const expected = cd.subarray(hashOffset + i * hashSize, hashOffset + (i + 1) * hashSize);
        if (!codeDigest(hashType, slice.subarray(start, end)).equals(expected)) {
          throw new Error(`${path}: modified code at page ${i}`);
        }
      }
      const special = (k) => {
        if (k > nSpecialSlots) return null;
        const slot = cd.subarray(hashOffset - k * hashSize, hashOffset - (k - 1) * hashSize);
        return slot.every(byte => byte === 0) ? null : slot;
      };
      if (infoBytes) {
        const slot1 = special(1);
        if (!slot1 || !codeDigest(hashType, infoBytes).equals(slot1)) throw new Error(`${path}: Info.plist does not match sealed signature`);
      }
      if (codeResourcesBytes) {
        const slot3 = special(3);
        if (!slot3 || !codeDigest(hashType, codeResourcesBytes).equals(slot3)) throw new Error(`${path}: CodeResources does not match sealed signature`);
      }
      for (const [k, slotType, magic, label] of [
        [2, CSSLOT_REQUIREMENTS, CSMAGIC_REQUIREMENTS, 'requirements'],
        [5, CSSLOT_ENTITLEMENTS, CSMAGIC_ENTITLEMENTS, 'entitlements'],
        [7, CSSLOT_DER_ENTITLEMENTS, CSMAGIC_DER_ENTITLEMENTS, 'DER entitlements'],
      ]) {
        const expected = special(k);
        if (!expected) continue;
        const blob = blobs.get(slotType);
        if (!blob || blob.readUInt32BE(0) !== magic || !codeDigest(hashType, blob).equals(expected)) {
          throw new Error(`${path}: sealed ${label} does not match signature`);
        }
      }
    }
    if (!allAdhoc && !hasCms) throw new Error(`${path}: non-ad-hoc signature lacks a CMS signature`);
  }
  if (needsCmsVerify) {
    const signer = env.EXACT_APPLE_CODESIGN ?? 'rcodesign';
    const result = spawnSync(signer, ['verify', '--config-file', '/dev/null', path], { env, encoding: 'utf8' });
    if (result.status !== 0) {
      throw new Error(`${path}: ${signer} verify failed: ${(result.stderr || result.stdout || result.error?.message || '').trim()}`);
    }
  }
  return cdHashes;
}

function bundleLayout(dir) {
  for (const layout of [
    { root: dir, info: 'Contents/Info.plist', codeRes: 'Contents/_CodeSignature/CodeResources', codeSig: 'Contents/_CodeSignature', execDir: 'Contents/MacOS', execPrefix: 'Contents/MacOS/' },
    { root: resolve(dir, 'Versions/Current'), info: 'Resources/Info.plist', codeRes: '_CodeSignature/CodeResources', codeSig: '_CodeSignature', execDir: '', execPrefix: '', followRoot: true },
    { root: dir, info: 'Info.plist', codeRes: '_CodeSignature/CodeResources', codeSig: '_CodeSignature', execDir: '', execPrefix: '' },
  ]) {
    if (!existsSync(resolve(layout.root, layout.info))) continue;
    const resourceRoot = layout.followRoot ? realpathSync(layout.root) : layout.root;
    return {
      resourceRoot,
      infoPath: resolve(resourceRoot, layout.info),
      codeResPath: resolve(resourceRoot, layout.codeRes),
      codeSigRel: layout.codeSig,
      execDir: layout.execDir ? resolve(resourceRoot, layout.execDir) : resourceRoot,
      execPrefix: layout.execPrefix,
      infoRel: layout.info,
    };
  }
  return null;
}

function isCodeBundleDir(dir) {
  if (!NESTED_BUNDLE_RE.test(basename(dir))) return false;
  const layout = bundleLayout(dir);
  if (!layout) return false;
  try {
    const info = readPlistPortable(layout.infoPath);
    return typeof info?.CFBundleExecutable === 'string' && info.CFBundleExecutable.length > 0 && !info.CFBundleExecutable.includes('/');
  } catch { return false; }
}

function compileResourceRules(rules = {}) {
  return Object.entries(rules).map(([pattern, raw]) => {
    const spec = raw === true ? { weight: 1 } : raw === false ? { omit: true, weight: 1 } : raw;
    return { re: new RegExp(pattern), weight: spec?.weight ?? 1, omit: Boolean(spec?.omit), nested: Boolean(spec?.nested) };
  });
}

function winningResourceRule(compiled, rel) {
  let best = null;
  for (const rule of compiled) {
    if (rule.re.test(rel) && (!best || rule.weight >= best.weight)) best = rule;
  }
  return best;
}

/** Verify an Apple Mach-O binary or bundle on Linux, checking Mach-O code pages, special slots, CodeResources
 * digests, nested `cdhash` references, strict unsealed files, and recursive `--deep` nested code. */
export function verifyCodeSignature(target, { deep = false, strict = false, env = process.env, depth = 0, verified = new Map() } = {}) {
  if (depth > MAX_BUNDLE_DEPTH) throw new Error(`${target}: nested bundle depth exceeds ${MAX_BUNDLE_DEPTH}`);
  const abs = resolve(target);
  if (verified.has(abs)) return verified.get(abs);
  const stat = lstatSync(abs);
  if (stat.isFile()) {
    const hashes = verifyMachoSignature(abs, { env });
    verified.set(abs, hashes);
    return hashes;
  }
  if (!stat.isDirectory()) throw new Error(`${target}: not a file or bundle directory`);
  const layout = bundleLayout(abs);
  if (!layout) throw new Error(`${target}: bundle has no Info.plist`);
  const infoBytes = readFileSync(layout.infoPath);
  const info = readPlistPortable(layout.infoPath);
  const exe = info?.CFBundleExecutable;
  if (typeof exe !== 'string' || !exe || exe.includes('/') || exe === '.' || exe === '..') {
    throw new Error(`${target}: Info.plist has no valid CFBundleExecutable`);
  }
  const execPath = resolve(layout.execDir, exe);
  if (!existsSync(execPath) || !lstatSync(execPath).isFile()) throw new Error(`${target}: missing bundle executable ${exe}`);
  if (!existsSync(layout.codeResPath)) throw new Error(`${target}: missing _CodeSignature/CodeResources`);
  const codeResourcesBytes = readFileSync(layout.codeResPath);
  const cdHashes = verifyMachoSignature(execPath, { infoBytes, codeResourcesBytes, env });
  verified.set(abs, cdHashes);

  const cr = readPlistPortable(layout.codeResPath);
  const useV2 = cr?.files2 && typeof cr.files2 === 'object';
  const entries = useV2 ? cr.files2 : (cr?.files ?? {});
  const rules = compileResourceRules(useV2 ? (cr.rules2 ?? {}) : (cr.rules ?? {}));
  const sealed = new Set(), sealedNfc = new Set();

  for (const [rel, spec] of Object.entries(entries)) {
    if (rel.startsWith('/') || rel.split('/').includes('..')) throw new Error(`${target}: unsafe CodeResources path ${rel}`);
    sealed.add(rel);
    sealedNfc.add(rel.normalize('NFC'));
    const full = resolve(layout.resourceRoot, rel);
    let entryStat;
    try { entryStat = lstatSync(full); }
    catch (error) {
      if (error.code === 'ENOENT' && spec && typeof spec === 'object' && spec.optional === true) continue;
      throw new Error(`${target}: sealed resource missing: ${rel}`);
    }
    if (spec && typeof spec === 'object' && (typeof spec.cdhash === 'string' || typeof spec.requirement === 'string')) {
      const nestedHashes = verifyCodeSignature(full, { deep, strict, env, depth: depth + 1, verified });
      const cdhashHex = typeof spec.requirement === 'string' ? /^cdhash H"([0-9a-f]+)"$/i.exec(spec.requirement)?.[1] : null;
      for (const expected of [
        typeof spec.cdhash === 'string' ? Buffer.from(spec.cdhash, 'base64') : null,
        cdhashHex ? Buffer.from(cdhashHex, 'hex') : null,
      ]) {
        if (expected && (expected.length < 20 || !nestedHashes.some(hash => hash.equals(expected) || hash.subarray(0, expected.length).equals(expected)))) {
          throw new Error(`${target}: nested code ${rel} cdhash does not match CodeResources`);
        }
      }
      continue;
    }
    if (spec && typeof spec === 'object' && typeof spec.symlink === 'string') {
      if (!entryStat.isSymbolicLink() || readlinkSync(full) !== spec.symlink) {
        throw new Error(`${target}: sealed symlink mismatch at ${rel}`);
      }
      continue;
    }
    if (!entryStat.isFile()) throw new Error(`${target}: sealed resource ${rel} is not a regular file`);
    const fileBytes = readFileSync(full);
    let checked = false;
    if (typeof spec === 'string') {
      const expected = Buffer.from(spec, 'base64');
      const algo = expected.length === 32 ? 'sha256' : expected.length === 20 ? 'sha1' : null;
      if (!algo) throw new Error(`${target}: invalid CodeResources digest length for ${rel}`);
      if (!createHash(algo).update(fileBytes).digest().equals(expected)) throw new Error(`${target}: sealed resource modified: ${rel}`);
      checked = true;
    } else if (spec && typeof spec === 'object') {
      if (typeof spec.hash2 === 'string') {
        if (!createHash('sha256').update(fileBytes).digest().equals(Buffer.from(spec.hash2, 'base64'))) {
          throw new Error(`${target}: sealed resource modified: ${rel}`);
        }
        checked = true;
      }
      if (typeof spec.hash === 'string') {
        if (!createHash('sha1').update(fileBytes).digest().equals(Buffer.from(spec.hash, 'base64'))) {
          throw new Error(`${target}: sealed resource modified: ${rel}`);
        }
        checked = true;
      }
    }
    if (!checked) throw new Error(`${target}: unsupported CodeResources entry for ${rel}`);
  }

  const execRel = `${layout.execPrefix}${exe}`;
  const walk = (dir, walkDepth) => {
    if (walkDepth > MAX_WALK_DEPTH) throw new Error(`${dir}: bundle directory depth exceeds ${MAX_WALK_DEPTH}`);
    for (const name of readdirSync(dir).sort()) {
      const full = resolve(dir, name);
      const rel = relative(layout.resourceRoot, full).split(sep).join('/');
      if (rel === layout.codeSigRel || rel === layout.infoRel || rel === execRel) continue;
      const entryStat = lstatSync(full);
      const isSealed = sealed.has(rel) || sealedNfc.has(rel.normalize('NFC'));
      const rule = winningResourceRule(rules, rel);
      const dirRule = entryStat.isDirectory() ? winningResourceRule(rules, `${rel}/`) : null;
      if (entryStat.isDirectory() && isCodeBundleDir(full)) {
        if (deep) verifyCodeSignature(full, { deep: true, strict, env, depth: depth + 1, verified });
        if (strict && !isSealed && !rule?.omit && !dirRule?.omit) {
          throw new Error(`${target}: unsealed nested code bundle: ${rel}`);
        }
        continue;
      }
      if (entryStat.isDirectory()) {
        walk(full, walkDepth + 1);
        continue;
      }
      if (deep && entryStat.isFile() && (rel.endsWith('.dylib') || rule?.nested) && isMachoFile(full)) {
        verifyCodeSignature(full, { deep: true, strict, env, depth: depth + 1, verified });
      }
      if (strict && !isSealed && !rule?.omit) {
        throw new Error(`${target}: unsealed resource: ${rel}`);
      }
    }
  };
  if (deep || strict) walk(layout.resourceRoot, 0);
  return cdHashes;
}

function runVerifyCli(args) {
  let deep = false, strict = false, target = null;
  for (let i = 0; i < args.length; i++) {
    const arg = args[i];
    if (arg === '--verify' || arg === '-v' || arg === '--verbose' || arg.startsWith('--verbose=')) continue;
    if (arg === '--deep') deep = true;
    else if (arg === '--strict' || arg.startsWith('--strict=')) strict = true;
    else if (arg === '-R' || arg === '--requirements') throw new Error('portable codesign --verify does not support requirement queries');
    else if (arg.startsWith('-') || target) throw new Error(`unsupported portable codesign --verify argument ${arg}`);
    else target = arg;
  }
  if (!target) throw new Error('codesign --verify needs a path');
  verifyCodeSignature(target, { deep, strict, env: process.env });
}

if (import.meta.main && process.argv[2] === '--verify-codesign') {
  try { runVerifyCli(process.argv.slice(3)); }
  catch (error) { console.error(`codesign verify: ${error.message}`); process.exit(1); }
}
