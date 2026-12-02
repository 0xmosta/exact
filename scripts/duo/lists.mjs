// Duo Lab's Scroll, Keyboard and Far Focus lists, as UIKit draws them: each collection view spans the viewport, under
// the bars, and UIKit places the Keyboard list's cards as a stock inset-grouped UIKit list does on the Duo, 20 points
// from each side or at the side bar's edge, then scrolls them behind the bar. Exact's own boxes for a list and its rows
// are not UIKit's, so the frames are the native ones: the collection view among the list's subviews, a card's from its
// row, and the navigation bar's from the route.
//
// The drive opens an app session of its own, so no route it leaves reaches another drive; the simulator's pose is
// shared, and its teardown attempts to reset it. A pose is measured only once the session reports it. Each pose starts by tapping the tab it reads, and each step is its own: a failure, thrown or
// not, is recorded once, and the suite attempts its screenshot before the drive moves on (`shot`). A route is judged
// only from a read taken once the clock settled (where it did not, `settle` reports that), and a screen counts only
// while it is shown. Its teardown attempts to leave the Duo open and upright, checks that it did where its session is
// up, and records any failure there without a screenshot. A session that would not open is one such failure: the poses
// are skipped, the teardown still runs, and the suite goes on.

const sleep = (ms) => new Promise((done) => setTimeout(done, ms));
const near = (a, b, eps = 0.01) => typeof a === 'number' && Math.abs(a - b) < eps;
const box = (b) => (Array.isArray(b) ? { x: b[0], y: b[1], w: b[2], h: b[3] } : b);
// Whether boxes, `[x, y, w, h]` or `{ x, y, w, h }`, share an area: the furthest left and top edges before the nearest
// right and bottom ones
const overlap = (...boxes) => {
  const all = boxes.map(box);
  return Math.max(...all.map((b) => b.x)) < Math.min(...all.map((b) => b.x + b.w)) && Math.max(...all.map((b) => b.y)) < Math.min(...all.map((b) => b.y + b.h));
};
// What the session reports of the Duo: the simulator's hinge angle, which panel shows, the device's orientation and
// whether the scene is ready (`layout simulatorRotation`), and the layout's posture and segments, read without a tree;
// where that second read fails, the first is kept with why (`said` formats it)
async function reading(s, said) {
  const rot = await s.op({ op: 'layout', simulatorRotation: true }), r = { angle: rot.angle, inner: rot.inner, device: rot.device, ready: rot.ready };
  try {
    const env = (await s.op({ op: 'layout' })).env;
    return { ...r, posture: env['device-posture'], segments: env['horizontal-viewport-segments'] * env['vertical-viewport-segments'] };
  } catch (e) { return { ...r, layout: 'unreadable', error: said(e) }; }
}
// Whether a reading is the Duo at `deg`, its scene ready: closed, the hinge at 0 and the cover shown; opened flat, at 180
// on the inner panel; folded partway (the simulator's hinge takes 130 as 127.8), on the inner panel with the posture
// folded and two segments. Flat or closed, the posture is continuous with one segment.
const posed = (r, deg) => r.ready === true && r.inner === (deg > 0)
  && (deg === 0 ? near(r.angle, 0, 1) : deg === 180 ? near(r.angle, 180, 1) : r.angle > 1 && r.angle < 179)
  && (deg > 0 && deg < 180 ? r.posture === 'folded' && r.segments === 2 : r.posture === 'continuous' && r.segments === 1);
// UIDeviceOrientation.portrait
const upright = (r) => posed(r, 180) && r.device === 1;
// Over up to 50 readings a tenth of a second apart, the first that meets `ok`, else the last
async function waitFor(s, ok, said) {
  let r;
  for (let i = 0; i < 50; i++) {
    if (i) await sleep(100);
    r = await reading(s, said);
    if (ok(r)) break;
  }
  return r;
}

/** The drive in each of the suite's `poses`, in a session `open` starts. `phase` names what follows for the suite's
 * failures and screenshots; `check` records a failure the suite photographs, `record` one with no screen to photograph;
 * `said` formats a thrown value; `turn` runs the simulator's hinge helper (`orient`, `set`). */
export async function listsLeg({ open, poses, settle, check, record, shot, said, phase, turn }) {
  phase('lists');
  let s;
  try {
    s = await open({ host: 'ios', app: 'duo-lab' });
    for (const [name, deg] of poses) {
      const tag = `lists-${name}`;
      phase(tag);
      // The session's fold turns the Duo; the pose is measured only once the session reports it and the clock settled
      let ready = false, step = `turning the Duo to ${deg}°`;
      try {
        const reply = await s.fold(deg);
        if (reply?.reason === 'hinge') {
          const r = await reading(s, said).catch((e) => `unreadable: ${said(e)}`);
          check(false, `${tag}: the app takes the fold to ${deg}°: ${JSON.stringify(reply)}; the session reports ${JSON.stringify(r)}`);
        } else {
          const r = await waitFor(s, (r) => posed(r, deg), said);
          step = 'settling the clock';
          if (check(posed(r, deg), `${tag}: the session reports the Duo at ${deg}°: ${JSON.stringify(r)}`)) ready = await settle(s);
        }
      } catch (e) {
        check(false, `${tag}: ${step}: ${said(e)}`);
      }
      if (!ready) { await shot(s); continue; }
      await listsSpan(s, tag, { settle, check, shot, said });
    }
  } catch (e) {
    (s ? check : record)(false, `lists: ${said(e)}`);
    if (s) await shot(s);
  } finally {
    phase('lists-teardown');
    for (const [command, value] of [['orient', 'portrait'], ['set', 180]]) {
      try { turn(command, value); } catch (e) { record(false, `lists-teardown: the hinge helper's ${command} ${value}: ${said(e)}`); }
    }
    if (s) {
      try { const r = await waitFor(s, upright, said); record(upright(r), `lists-teardown: the Duo is open and upright: ${JSON.stringify(r)}`); } catch (e) { record(false, `lists-teardown: reading the Duo: ${said(e)}`); }
    }
    try { await s?.close(); } catch (e) { record(false, `lists-teardown: closing its session: ${said(e)}`); }
  }
}

async function listsSpan(s, tag, { settle, check, shot, said }) {
  const guard = async (what, run) => {
    try { return await run(); } catch (e) { check(false, `${tag}: ${what}: ${said(e)}`); } finally { await shot(s); }
  };
  // One read of the route: the screen shown, the tab selected and the screens shown (the tree keeps a route that is
  // not shown, marked `inactive`), and whether Far Focus is open on the Keyboard tab's stack, shown or not
  const route = async () => {
    const nodes = (await s.tree()).nodes, at = (id) => nodes.find((n) => n.props.testId === id), shown = (id) => !!at(id) && !at(id).inactive;
    return { screen: nodes.find((n) => /^screen-|-screen$/.test(n.props.testId ?? '') && !n.inactive)?.props.testId ?? null,
      keyboard: at('tab-keyboard')?.props.accessibilitySelected === true, scroll: at('tab-scroll')?.props.accessibilitySelected === true,
      keyboardList: shown('screen-keyboard'), scrollList: shown('screen-scroll'), formShown: shown('screen-keyboard-form'), formOpen: !!at('screen-keyboard-form') };
  };
  // The route once the clock settled, or nothing where it did not
  const settled = async () => ((await settle(s)) ? route() : undefined);
  const onKeyboardList = (r) => !!r && r.keyboard && r.keyboardList && !r.formOpen;
  // Back from Far Focus: a refusal is one failure; else whether the Keyboard list shows after it, a failure where not
  const back = async () => {
    const reply = await s.back();
    if (reply?.refused) return check(false, `${tag}: the app refused Back from Far Focus: ${JSON.stringify(reply)}`);
    const r = await settled();
    return !!r && check(onKeyboardList(r), `${tag}: Back from Far Focus shows the Keyboard list: ${JSON.stringify(r)}`);
  };
  const spans = async (id) => {
    const l = await s.layout(id, null, { native: { depth: 1, limit: 200 } });
    const frame = l.node.native.subviews?.entries?.find((e) => e.role === 'grouped-list')?.frame;
    check(frame && near(frame.x, 0) && near(frame.y, 0) && near(frame.w, l.viewport.w) && near(frame.h, l.viewport.h), `${tag}: ${id}'s collection view spans the ${l.viewport.w}×${l.viewport.h} viewport: ${JSON.stringify(frame)}`);
  };
  const card = async () => (await s.layout('open-note')).node.native.groupedList?.frame;
  const bar = async () => (await s.layout('screen-keyboard')).node.native.navigationBar?.frame;

  await guard('the Scroll list', async () => {
    await s.tap('tab-scroll');
    const r = await settled();
    if (r && check(r.scroll && r.scrollList, `${tag}: the Scroll tab shows its list: ${JSON.stringify(r)}`)) await spans('scroll-cases');
  });
  const opened = await guard('opening the Keyboard tab', async () => {
    await s.tap('tab-keyboard');
    const r = await settled();
    if (!r) return false;
    // Far Focus that an earlier pose's failure left showing goes first, and Back's own check says where that leaves it
    if (r.formShown) return back();
    return check(onKeyboardList(r), `${tag}: the Keyboard tab shows its list: ${JSON.stringify(r)}`);
  });
  if (!opened) return;
  await guard('the Keyboard list', () => spans('keyboard-checks'));
  // From the list's top, which a tap that scrolled to a row may have left, the first card starts below the bar; a scroll
  // by its distance from the bar's middle carries it up until its top is within the bar, the card across the bar and on
  // screen
  await guard('the Keyboard list\'s cards', async () => {
    await s.tap('keyboard-checks', { wheel: [0, -100000] });
    if (!(await settle(s))) return;
    const l = await s.layout(), left = Math.max(20, l.env['safe-area-inset-left']), right = l.viewport.w - Math.max(20, l.env['safe-area-inset-right']);
    const screen = { x: 0, y: 0, w: l.viewport.w, h: l.viewport.h };
    const offset = (await s.layout('keyboard-checks')).node.native.groupedList?.offset, rest = await card(), above = await bar();
    check(rest && near(rest[0], left, 1) && near(rest[0] + rest[2], right, 1), `${tag}: the Keyboard list's cards run from ${left} to ${right}: ${JSON.stringify(rest)}`);
    if (!check(near(offset, 0, 1 / 3 + 0.01) && above && rest && rest[1] >= above.y + above.h, `${tag}: at the list's top (offset ${offset}, a device pixel at most) the first card starts below the bar: ${JSON.stringify({ card: rest, bar: above })}`)) return;
    await s.tap('keyboard-checks', { wheel: [0, Math.round(rest[1] - (above.y + above.h / 2))] });
    if (!(await settle(s))) return;
    const moved = await card(), under = await bar();
    check(moved && under && moved[1] < rest[1] && moved[1] > under.y && moved[1] < under.y + under.h && overlap(moved, under, screen), `${tag}: a card scrolls up behind the bar, its top within the bar: ${JSON.stringify({ card: moved, bar: under })}`);
  });
  // Far Focus from the Keyboard list, as a fresh read shows it; its measurement and Back are steps of their own, so Back
  // runs whatever the measurement does
  const ready = await guard('reading the route', async () => {
    const r = await settled();
    return !!r && check(onKeyboardList(r), `${tag}: the Keyboard list shows before Far Focus opens: ${JSON.stringify(r)}`);
  });
  if (!ready) return;
  const form = await guard('opening Far Focus', async () => {
    await s.tap('keyboard-open-form');
    const r = await settled();
    return !!r && check(r.formShown, `${tag}: Far Focus shows: ${JSON.stringify(r)}`);
  });
  if (!form) return;
  await guard('the Far Focus list', () => spans('keyboard-long-form'));
  await guard('going Back from Far Focus', back);
}
