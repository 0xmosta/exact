// Cold start of installed builds of the bench app (README.md), interleaved: each round launches every build once, in
// a rotated order, so a drift in the phone's state lands on all of them.
//
//   ANDROID_SERIAL=<device> bun bench/cold-start/measure.mjs <rounds> <name> <name>…
//
// A launch is `am start -W`'s TotalTime (from the launch request to the first frame drawn) after a force-stop. It
// prints each build's median and the median of its difference from the first build within a round.
import { spawnSync } from 'node:child_process';

const adb = (...args) => {
  const r = spawnSync('adb', ['shell', ...args], { encoding: 'utf8' });
  if (r.status !== 0) throw new Error(`adb shell ${args.join(' ')}: ${r.stderr || r.stdout}`);
  return r.stdout;
};

const median = xs => {
  const s = [...xs].sort((a, b) => a - b), m = s.length >> 1;
  return s.length % 2 ? s[m] : (s[m - 1] + s[m]) / 2;
};

/** Per build: its median and the median of its difference from the first build, over rounds where both launched. */
export function summarize(names, rounds) {
  return names.map(name => {
    const own = rounds.map(r => r[name]).filter(Number.isFinite);
    const pairs = rounds.filter(r => Number.isFinite(r[name]) && Number.isFinite(r[names[0]])).map(r => r[name] - r[names[0]]);
    return { name, n: own.length, median: median(own), diff: median(pairs) };
  });
}

if (import.meta.main) {
  const [count, ...names] = process.argv.slice(2);
  if (!(Number(count) > 0) || !names.length) {
    console.error('usage: bun bench/cold-start/measure.mjs <rounds> <name>… (packages dev.exact.bench.coldstart.<name>)');
    process.exit(2);
  }
  // The same ahead-of-time compilation for each, as an install from a store gets, so none is measured interpreted.
  for (const name of names) adb('cmd', 'package', 'compile', '-f', '-m', 'speed-profile', `dev.exact.bench.coldstart.${name}`);
  const launch = name => {
    const pkg = `dev.exact.bench.coldstart.${name}`;
    adb('am', 'force-stop', pkg);
    adb('input', 'keyevent', 'KEYCODE_HOME');
    Bun.sleepSync(1500);
    const out = adb('am', 'start', '-W', '-n', `${pkg}/dev.exact.app.MainActivity`);
    const total = Number(out.match(/TotalTime: (\d+)/)?.[1]);
    if (!Number.isFinite(total)) console.error(`${name}: no TotalTime: ${out.trim()}`);
    Bun.sleepSync(1000);
    return total;
  };
  const rounds = [];
  for (let i = 0; i < Number(count); i++) {
    const round = {};
    for (let j = 0; j < names.length; j++) {
      const name = names[(i + j) % names.length];
      round[name] = launch(name);
    }
    rounds.push(round);
    console.log(names.map(n => `${n} ${round[n]}`).join('  '));
  }
  for (const { name, n, median, diff } of summarize(names, rounds))
    console.log(`${name}: median ${median} ms over ${n}${name === names[0] ? '' : `, paired difference ${diff > 0 ? '+' : ''}${diff} ms`}`);
}
