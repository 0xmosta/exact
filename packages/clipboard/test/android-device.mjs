// @exact/clipboard's writes on an Android emulator's own clipboard (expo/exact#1588): the fixture bound to the device
// (`--bind clipboard`), each text kind written at Android's 256 KiB bound and one step past it and read back, an image
// written for a paste in another app, and a write made after the person went Home. What another app pastes, and a
// paste after `am kill`, are checked by hand (checklist.md).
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
const fill = (piece, budget) => {
  const repeated = piece.repeat(Math.floor(budget / weight(piece)));
  const suffix = Math.min(budget - Buffer.byteLength(repeated), Math.floor(budget / 2) - repeated.length);
  return repeated + 'a'.repeat(suffix);
};

const session = () => open({ host: 'android', app: basename(app), bind: 'clipboard', storage: `clipboard-device-${process.pid}` });
let s = await session();
try {
  await s.clock('data');
  for (const unit of ['ascii', 'cjk', 'emoji', 'html']) {
    const piece = { ascii: 'a', cjk: '語', emoji: '🍋', html: 'a' }[unit];
    const budget = 256 * 1024 - weight(label);
    const plainBudget = unit === 'html' ? Math.floor(budget / 2) : budget;
    const expected = fill(piece, plainBudget);
    for (const over of [false, true]) {
      const kind = `fill:${unit}:${weight(label)}${over ? ':over' : ''}`;
      const got = await custom(s, kind);
      const total = Number(got.split(' ').at(-1)) + weight(label);
      if (over) check(`api${api}`, `${unit} one step past the bound is refused`, /DataError: .*256 KiB bound/.test(got), got.slice(0, 200));
      else check(`api${api}`, `${unit} at the bound (${total} of ${256 * 1024}) lands`,
        got.startsWith('ok ') && total <= 256 * 1024 && total >= 256 * 1024 - 3, got.slice(0, 200));
      await s.tap('paste');
      await settle(s);
      const pasted = (await texts(s)).wrote ?? '';
      check(`api${api}`, `${unit} ${over ? 'preserves' : 'pastes'} the exact text`, pasted === expected,
        `${pasted.length} of ${expected.length} characters: ${pasted.slice(0, 80)}`);
      if (unit === 'html') {
        const expectedHtml = fill('é', budget - weight(expected));
        const pastedHtml = await custom(s, 'android-html');
        check(`api${api}`, `${over ? 'preserves' : 'pastes'} the exact HTML`, pastedHtml === expectedHtml,
          `${pastedHtml.length} of ${expectedHtml.length} characters: ${pastedHtml.slice(0, 80)}`);
      }
    }
  }
  await s.tap('both');
  await settle(s);
  check(`api${api}`, 'an image and its text land for another app to paste', (await texts(s)).wrote === 'ok both', (await texts(s)).wrote);
  await s.tap('paste');
  await settle(s);
  check(`api${api}`, 'the app reads back the image it copied', (await texts(s)).wrote === 'https://example.com/red.png | png 137 80', (await texts(s)).wrote);
  const pastedPng = await custom(s, 'android-png');
  check(`api${api}`, 'the clipboard PNG decodes to the exact 8×8 red image', pastedPng === 'png 8×8 red', pastedPng);
  await custom(s, 'promise-copy');
  await s.tap('contract-copy');
  await s.clock('+5000');
  await settle(s);
  const superseded = (await texts(s)).wrote;
  check(`api${api}`, 'Contract copy supersedes a write waiting for its data', /^AbortError:/.test(superseded), superseded);
  await s.tap('open-url');
  await settle(s);
  const newer = (await texts(s)).wrote;
  check(`api${api}`, 'the clipboard keeps the newer Contract copy', newer === 'Contract copy', newer);
  // The timer runs on the drive's clock, so the write is made while the app is at Home.
  await s.type('custom', 'later');
  await s.tap('custom-copy');
  adb('shell', 'input', 'keyevent', 'KEYCODE_HOME');
  // Wait for another app (the launcher) to become the resumed activity, with a bounded condition.
  let away = '', home = false;
  for (const deadline = Date.now() + 15_000; Date.now() < deadline;) {
    const lines = adb('shell', 'dumpsys', 'activity', 'activities').split('\n');
    away = lines.find((l) => /topResumedActivity.*ActivityRecord\{\S+ u\d+ [\w.]+\//.test(l))
      ?? lines.find((l) => /mResumedActivity.*ActivityRecord\{\S+ u\d+ [\w.]+\//.test(l))
      ?? lines.find((l) => /mResumedActivity|topResumedActivity/.test(l)) ?? '';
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
