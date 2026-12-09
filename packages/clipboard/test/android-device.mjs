// @exact/clipboard's writes on an Android emulator's own clipboard (expo/exact#1588): the fixture bound to the device
// (`--bind clipboard`), each text kind written at Android's 256 KiB bound and one step past it and read back, and a
// write made after the person went Home. What another app pastes is checked by hand (checklist.md).
//
// usage: ANDROID_SERIAL=emulator-<port> bun packages/clipboard/test/android-device.mjs
import { basename, join, resolve } from 'node:path';
import { readdirSync } from 'node:fs';
import { androidSdk, apkBuildDir } from '../../../scripts/agent-android.mjs';
import { checker, discard, makeFixture, root, run } from './fixture.mjs';

const serial = process.env.ANDROID_SERIAL;
if (!serial) throw new Error('Set ANDROID_SERIAL to the emulator to drive');
const { app } = makeFixture({ android: true });
const env = { ...process.env, EXACT_APP_DIR: app, EXACT: root, HERMES_LEAN_SYS_OFFLINE: '1', EXACT_ANDROID_READER: '1' };
Object.assign(process.env, env);
run('bun', [resolve(root, 'scripts/agent-android.mjs'), 'build', basename(app), '--apk'], root, env);
const { open } = await import(resolve(root, 'scripts/agent.mjs'));
const { check, failed } = checker();
const sdk = androidSdk(env);
const adb = (...args) => run(join(sdk, 'platform-tools', 'adb'), ['-s', serial, ...args], root, env).trim();
const api = adb('shell', 'getprop', 'ro.build.version.sdk');

// The clip's label is the app's name, as Android reads it from the APK.
const tools = join(sdk, 'build-tools');
const aapt = join(tools, readdirSync(tools).sort().at(-1), 'aapt2');
const apk = join(apkBuildDir(app), 'outputs/apk/release/app-release.apk');
// The package, which Android names without the app id's hyphens, and the label, as Android reads them from the APK.
const badging = run(aapt, ['dump', 'badging', apk], root, env);
const id = /package: name='([^']*)'/.exec(badging)?.[1], label = /application-label:'([^']*)'/.exec(badging)?.[1];
if (id === undefined || label === undefined) throw new Error(`no package name or application-label in ${apk}`);
const weight = (s) => Math.max(Buffer.byteLength(s), 2 * s.length);
console.log(`API ${api}, label ${JSON.stringify(label)} weighs ${weight(label)}`);

const texts = async (s) => {
  const { nodes } = await s.tree(), byId = new Map(nodes.map((n) => [n.id, n]));
  const text = (n) => n.props?.text ?? n.children.map((c) => text(byId.get(c))).join('');
  return Object.fromEntries(nodes.filter((n) => n.props?.testId).map((n) => [n.props.testId, text(n)]));
};
const settle = async (s) => { for (let i = 0; i < 6; i++) await s.clock('data'); };
const custom = async (s, kind) => {
  await s.type('custom', kind);
  await s.tap('custom-copy');
  await settle(s);
  return (await texts(s)).wrote ?? '';
};
/** What the fixture's `fill` writes: `piece` repeated, then ASCII, to weigh at most `budget`. */
const fill = (piece, budget) => {
  const repeated = piece.repeat(Math.floor(budget / weight(piece)));
  return repeated + 'a'.repeat(Math.min(budget - Buffer.byteLength(repeated), Math.floor(budget / 2) - repeated.length));
};

const session = () => open({ host: 'android', app: basename(app), bind: 'clipboard', storage: `clipboard-device-${process.pid}` });
let s = await session();
try {
  await s.clock('data');
  for (const unit of ['ascii', 'cjk', 'emoji', 'html']) {
    const budget = 256 * 1024 - weight(label);
    // At the bound and over it, the paste must give the at-bound write's exact text: over it, nothing landed.
    const expected = fill({ ascii: 'a', cjk: '語', emoji: '🍋', html: 'a' }[unit], unit === 'html' ? Math.floor(budget / 2) : budget);
    for (const over of [false, true]) {
      const kind = `fill:${unit}:${weight(label)}${over ? ':over' : ''}`;
      const got = await custom(s, kind);
      const total = Number(got.split(' ').at(-1)) + weight(label);
      if (over) check(`api${api}`, `${unit} one step past the bound is refused`, /DataError: .*256 KiB bound/.test(got), got.slice(0, 200));
      else check(`api${api}`, `${unit} at the bound (${total} of ${256 * 1024}) lands`, got.startsWith('ok ') && total <= 256 * 1024 && total >= 256 * 1024 - 3, got.slice(0, 200));
      await s.tap('paste');
      await settle(s);
      const pasted = (await texts(s)).wrote ?? '';
      check(`api${api}`, `${unit} ${over ? 'keeps' : 'pastes'} the exact text`, pasted === expected, `${pasted.length} of ${expected.length} characters: ${pasted.slice(0, 80)}`);
      if (unit === 'html') {
        const html = await custom(s, 'android-html'), expectedHtml = fill('é', budget - weight(expected));
        check(`api${api}`, `${over ? 'keeps' : 'pastes'} the exact HTML`, html === expectedHtml, `${html.length} of ${expectedHtml.length} characters: ${html.slice(0, 80)}`);
      }
    }
  }
  // Promised data is refused when `write` is called (expo/exact#1588 part 2 waits), here through the clipboard's reader.
  const promised = await custom(s, 'promise-never');
  check(`api${api}`, 'a promise that never settles is refused at the call', promised === 'NotSupportedError: clipboard.write: NotSupportedError: data given as a promise is not written on this host yet', promised);

  // Image writes via the host's Files content provider (expo/exact#1588 part 3):
  const uriPrefix = `content://${id}.exact.files/clipboard/`;
  for (const [kind, pixel, expectedMimes, expectedText] of [
    ['png', '255,0,0', 'image/png', ''],
    ['png-bytes', '255,0,0', 'image/png', ''],
    ['apng', '0,255,0', 'image/png', ''],
    ['both', '255,0,0', 'image/png,text/plain', 'https://example.com/red.png'],
  ]) {
    const beforeImg = await custom(s, 'token');
    await s.tap(kind);
    await settle(s);
    const wroteImg = (await texts(s)).wrote ?? '';
    check(`api${api}`, `${kind}: answers ok ${kind}`, wroteImg === `ok ${kind}`, wroteImg);
    const raw = await custom(s, 'android-image');
    const [uri, mime, mimes, dims, px, meta, clipText] = raw.split('|');
    check(`api${api}`, `${kind}: Files content URI serves sanitized ${dims} PNG (${pixel})`,
      uri?.startsWith(uriPrefix) && uri.endsWith('.png') && mime === 'image/png' && mimes === expectedMimes &&
      dims === '8x8' && px === pixel && meta === 'clean' && clipText === expectedText, raw);
    const hasImg = await custom(s, 'has-image');
    const hasTxt = await custom(s, 'has-text');
    check(`api${api}`, `${kind}: probes reflect image and text`,
      hasImg === 'true' && hasTxt === (expectedText ? 'true' : 'false'), `image=${hasImg} text=${hasTxt}`);
    const afterImg = await custom(s, 'token');
    check(`api${api}`, `${kind}: advances changeCount()`, afterImg !== beforeImg, `${beforeImg} → ${afterImg}`);
    await s.tap('paste');
    await settle(s);
    const pastedImg = (await texts(s)).wrote ?? '';
    const wantPaste = expectedText ? `${expectedText} | png 137 80` : 'png 137 80';
    check(`api${api}`, `${kind}: read() pastes back sanitized PNG`, pastedImg === wantPaste, pastedImg);
  }
  const keptClip = await custom(s, 'android-image');
  for (const [kind, wantErr] of [
    ['bad', 'DataError: clipboard.write: DataError: not a PNG'],
    ['large', 'DataError: clipboard.write: DataError: too large: 9000×9000 is over 64,000,000 pixels'],
    ['overflow', 'DataError: clipboard.write: DataError: not a PNG'],
  ]) {
    await s.tap(kind);
    await settle(s);
    const gotErr = (await texts(s)).wrote ?? '';
    check(`api${api}`, `${kind}: refuses with exact DataError`, gotErr === wantErr, gotErr);
    check(`api${api}`, `${kind}: leaves the prior image clip intact`, (await custom(s, 'android-image')) === keptClip, keptClip);
  }

  // The change token moves when a foreground write changes the clip description it observes.
  const before = await custom(s, 'token');
  await s.tap('text');
  await settle(s);
  const wrote = (await texts(s)).wrote;
  const after = await custom(s, 'token');
  check(`api${api}`, 'a confirmed foreground write moves changeCount()', wrote === 'ok text' && /^\d+$/.test(before) && after !== before, `${before} → ${wrote} → ${after}`);
  // The timer runs on the drive's clock, so the write is made while the app is at Home.
  await s.type('custom', 'later');
  await s.tap('custom-copy');
  adb('shell', 'input', 'keyevent', 'KEYCODE_HOME');
  // Wait, at most 15 s, for another app (the launcher) to be the resumed activity named in dumpsys.
  let away = '', home = false;
  for (const deadline = Date.now() + 15_000; Date.now() < deadline;) {
    away = adb('shell', 'dumpsys', 'activity', 'activities').split('\n').find((l) => /(mResumedActivity|topResumedActivity).*ActivityRecord/.test(l)) ?? '';
    home = /ActivityRecord\{\S+ u\d+ [\w.]+\//.test(away) && !away.includes(`${id}/`);
    if (home) break;
    await new Promise((r) => setTimeout(r, 100));
  }
  await s.clock('+5000');
  await settle(s);
  const later = (await texts(s)).wrote;
  check(`api${api}`, 'a write made while the app is at Home answers', home && later === 'ok later', `${away.trim() || 'no resumed activity'} / ${later}`);
  // The drive keeps its page hidden after Home, so a person's read is refused there; a new session reads the device's
  // clipboard, which holds what the write left.
  await s.close();
  s = await session();
  await s.clock('data');
  await s.tap('open-url');
  await settle(s);
  const read = (await texts(s)).wrote;
  check(`api${api}`, 'the device clipboard holds what was written at Home', read === 'written after Home', read);
} finally {
  await s.close();
}
if (!process.env.EXACT_CLIPBOARD_FIXTURE) discard(app);
console.log(failed() ? `${failed()} failed` : 'all passed');
process.exit(failed() ? 1 : 0);
