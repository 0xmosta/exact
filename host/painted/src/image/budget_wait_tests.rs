//! Budget-wait behaviour across painted hosts (LLP 1010 §6.3, LLP 1145 D5).
use super::*;
use exact_raster::{variant, DecodeCost, ResidentBytes};
use png_decode::{DecodePlan, Header, PlatformFormat};
use std::{io::Cursor, ops::RangeInclusive};
const M: u64 = 1 << 20;
type Fix = (Gate, workers::Workers, Images, Kernel);
fn put(k: &mut Kernel, id: ViewId, (w, h): (f32, f32), src: &str) {
    boxed(k, id, w, h, exact_kernel::ObjectFit::Contain);
    source(k, id, src);
}
fn ask(i: &mut Images, k: &mut Kernel, ids: RangeInclusive<ViewId>, b: (f32, f32), s: &str) {
    ids.for_each(|id| put(k, id, b, s));
    i.sync_visible(k, &k.roots(), 1., |_| true);
    while i.backend.prepare() {}
    i.poll();
}
/// 1-component baseline JPEG peaking at `target` for `px`, solving slope from two plans.
fn photo_needing(w: u16, h: u16, px: (u32, u32), target: u64) -> Arc<[u8]> {
    let mut j = b"\xff\xd8\xff\xc0\0\x0b\x08\0\0\0\0\x01\x01\x11\0\xff\xda\0\x08\x01".to_vec();
    j[7..11].copy_from_slice(&[h.to_be_bytes(), w.to_be_bytes()].concat());
    let insp = |e| png_decode::inspect(&mut Cursor::new(&j), e).unwrap();
    let p = |e| DecodePlan::new(insp(e), px).unwrap().peak_bytes();
    let (p1, d) = (p(M), p(2 * M) - p(M));
    let enc = (target - (p1 - d)) / (d / M);
    assert!(d > 0 && d % M == 0 && p(enc) == target);
    j.resize(enc as usize, 0);
    j.into()
}
fn pool() -> &'static BTreeMap<&'static str, Arc<[u8]>> {
    static P: std::sync::OnceLock<BTreeMap<&'static str, Arc<[u8]>>> = std::sync::OnceLock::new();
    P.get_or_init(|| {
        let p = photo_needing;
        let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" width="8192" height="1024"/>"#;
        BTreeMap::from([
            ("a.png", encoded(1024, 1024, [1, 2, 3, 255])),
            ("b.png", encoded(1024, 1024, [4, 5, 6, 255])),
            ("wide.svg", svg.as_slice().into()),
            ("p29", p(800, 600, (1, 1), 29 * M)),
            ("mid", p(2048, 1536, (1024, 768), 30 * M + (512 << 10))),
            ("p11", p(2048, 2048, (128, 128), 36 * M)),
        ])
    })
}
fn h(s: &str) -> Header {
    png_decode::inspect(&mut Cursor::new(&pool()[s]), pool()[s].len() as u64).unwrap()
}
fn setup(n: u32, old: &[&str], extra: Option<Arc<[u8]>>) -> Fix {
    let (g, mut k) = (Gate::new(), kernel(n));
    let w = workers::Workers::isolated(g.clone());
    let get = move |k: &str| Ok(extra.clone().or_else(|| pool().get(k).cloned()));
    let a = Assets::selected(PathBuf::new(), Arc::new(get));
    let mut i = Images::make(a, Backend::for_workers_local(&w));
    (0..old.len()).for_each(|j| put(&mut k, j as ViewId + 1, (1024., 1024.), old[j]));
    i.sync_visible(&k, &k.roots(), 1., |_| true);
    while i.backend.prepare() || deliver(&g) {
        i.poll();
    }
    (g, w, i, k)
}
fn deliver(g: &Gate) -> bool {
    g.next_decode().is_some_and(|p| {
        let (px, n, output) = (p.key().pixels, p.metadata().natural, p.cost().output_bytes);
        let pix = tiny_skia::Pixmap::new(px.width, px.height).unwrap();
        let bmp = Arc::new(Bitmap::new(pix, (n.width, n.height), p.allocation_charge()));
        p.complete(bmp, ResidentBytes { output, copy: 0 }).unwrap()
    })
}
fn events(i: &Images, s: &str) -> Vec<(ViewId, Option<String>)> {
    let f = |e: &LoadEvent| (e.source == s).then(|| (e.id, e.error.clone()));
    i.load_events.iter().filter_map(f).collect()
}
fn waiting(i: &Images, id: ViewId) -> bool {
    let r = i.views.get(&id).and_then(|v| v.request).map(|r| r.0);
    r.and_then(|r| i.backend.session.status(r)) == Some(RequestStatus::WaitingBudget)
}
#[cfg(windows)]
#[test]
fn windows_shows_a_12mp_baseline_jpeg_at_session_budget_without_waiting() {
    let mut pic = tiny_skia::Pixmap::new(4000, 3000).unwrap();
    pic.fill(tiny_skia::Color::from_rgba8(180, 90, 40, 255));
    let enc = exact_runner::canvas_capture::Encoding::new("image/jpeg", Some(0.9));
    let jpg = crate::canvas2d::capture::encode(&pic, &enc).unwrap().0;
    let (g, _, mut i, mut k) = setup(1, &[], Some(jpg.into()));
    ask(&mut i, &mut k, 1..=1, (800., 600.), "photo.jpg");
    assert!(i.views[&1].request.is_some() && !waiting(&i, 1) && deliver(&g));
    i.poll();
    let b = &i.bitmaps[&1];
    let got = (b.width(), b.height(), b.natural());
    assert!(events(&i, "photo.jpg") == [(1, None)] && got == (896, 672, (4000, 3000)));
}
#[test]
fn named_budget_wait_cases() {
    fn ses(i: &Images) -> &exact_raster::RasterSession {
        &i.backend.session
    }
    let hold = |i: &Images, n| ses(i).reserve_allocation(n).unwrap().commit(n).unwrap();
    let park = |g: &Gate, i: &mut Images| (assert!(g.next_decode().is_none()), i.poll()).1;
    let run = |g: &Gate, i: &mut Images| (assert!(deliver(g)), i.poll()).1;
    let woke = |w: &workers::Workers, i: &Images, mut mt| {
        let (r0, mut saw) = (i.revision(), false);
        w.turn(&mut mt, || saw = (i.revision() > r0, ses(i).wake()).0);
        saw
    };
    let pin = |i: &mut Images| (i.poll(), i.stats().pinned_bytes).1;
    let bm = |i: &Images, id| i.bitmaps.contains_key(&id);
    let sz = |i: &Images, id| (i.bitmaps[&id].width(), i.bitmaps[&id].height());
    let wh = |p: PixelSize| (p.width, p.height);
    let pl = |s, b, c| wh(sizing::plan(h(s), b, c).unwrap().pixels);
    let (ab, a3): (&[&str], &[&str]) = (&["a.png", "b.png"], &["a.png"; 3]);
    // 1..4 & 10. Least-urgent release, shrink after release, both, shared hold, retained defer.
    let sp = pl("mid", (1024., 768.), 28 * M);
    for (old, src, bsz, exp, ret) in [
        (ab, "mid", (100., 75.), (4 * M, true, false), false),
        (ab, "mid", (1024., 768.), (4 * M, true, false), false),
        (ab, "p29", (100., 75.), (0, false, false), false),
        (a3, "p29", (100., 75.), (4 * M, true, true), false),
        (ab, "mid", (100., 75.), (4 * M, true, false), true),
    ] {
        let (g, _, mut i, mut k) = setup(old.len() as u32, old, None);
        let r2 = ret.then(|| {
            i.backend.forget_source(i.generation, "b.png");
            i.bitmaps[&2].clone()
        });
        ask(&mut i, &mut k, 1..=2, bsz, src);
        park(&g, &mut i);
        assert!(!exp.1 || exp.2 || i.posters_changed.contains(&2));
        if let Some(r2) = r2 {
            assert!(bm(&i, 1) && !bm(&i, 2) && (i.poll(), bm(&i, 1) && !bm(&i, 2)).1);
            i.posters_changed.clear();
            drop(r2);
            assert!(i.release_parked(&[(1, h("mid"), 26 * M)]));
        }
        assert_eq!((i.stats().pinned_bytes, bm(&i, 1), bm(&i, 2)), exp);
        if old.len() == 3 {
            ask(&mut i, &mut k, 3..=3, bsz, "");
            assert_eq!(i.stats().pinned_bytes, 0);
        }
        assert_eq!((run(&g, &mut i), events(&i, src)).1, [(1, None), (2, None)]);
        assert!(bsz.0 < 500. || (sp.0 < 1024 && sz(&i, 1) == sp && sz(&i, 2) == sp));
    }
    // 5. Budget shrink fails queued view and canvas with exact reason and journal line.
    let (g, _, mut i, mut k) = setup(1, &[], None);
    i.enable_journal();
    ses(&i).set_budget(64 * M);
    i.ask_canvas("p11".into());
    ask(&mut i, &mut k, 1..=1, (100., 75.), "p11");
    let peak = i.views[&1].requested_demand.unwrap().cost.peak().unwrap();
    ses(&i).set_budget(SESSION_BYTES);
    park(&g, &mut i);
    let why = format!("too large for the image budget: needs {peak} bytes, budget {SESSION_BYTES}");
    let ce = i.canvas_answers.pop().unwrap().1.unwrap_err();
    let ok = events(&i, "p11") == [(1, Some(why.clone()))] && &*ce == "p11: too large";
    assert!(ok && i.stats().queued == 0 && i.take_journal() == [format!("image p11: {why}")]);
    // 6 & 13. Halved request and 1,000 shared waiters hold under pressure, then load.
    let wp = pl("mid", (2048., 1536.), SESSION_BYTES);
    let c6 = (1, 8 * M, "mid", (2048., 1536.));
    for (n, hb, s, b) in [c6, (1000, 4 * M, "p29", (100., 75.))] {
        let (g, _, mut i, mut k) = setup(n, &[], None);
        let held = hold(&i, hb);
        ask(&mut i, &mut k, 1..=n, b, s);
        let req = i.views[&1].request.unwrap().0;
        park(&g, &mut i);
        let r1 = i.views[&1].request.map(|x| x.0);
        assert!(waiting(&i, 1) && waiting(&i, n) && r1 == Some(req) && events(&i, s).is_empty());
        drop(held);
        run(&g, &mut i);
        assert!(events(&i, s).len() == n as usize && (n > 1 || (wp.0 < 2048 && sz(&i, 1) == wp)));
    }
    // 7 & 12. Staggered arrival, metadata-turn parking, and unheld==0 drop wake via Workers::turn.
    let (g, w, mut i, mut k) = setup(2, ab, None);
    ask(&mut i, &mut k, 1..=1, (100., 75.), "p29");
    assert!(woke(&w, &i, false) && pin(&mut i) == 8 * M);
    put(&mut k, 2, (100., 75.), "p29");
    i.sync_visible(&k, &k.roots(), 1., |_| true);
    assert!(woke(&w, &i, true) && pin(&mut i) == 0);
    assert!((run(&g, &mut i), events(&i, "p29")).1 == [(1, None), (2, None)]);
    let (g, w, mut i, mut k) = setup(1, &["b.png"], None);
    ses(&i).set_budget(64 * M);
    let (_h1, h2) = (hold(&i, 30 * M), hold(&i, 2 * M));
    ses(&i).set_budget(SESSION_BYTES);
    ask(&mut i, &mut k, 1..=1, (1024., 1024.), "a.png");
    assert!(woke(&w, &i, true) && waiting(&i, 1) && pin(&mut i) == 4 * M);
    assert!(ses(&i).unheld_bytes() == 0 && (drop(h2), ses(&i).unheld_bytes() == 0).1);
    assert!(woke(&w, &i, false) && pin(&mut i) == 0);
    assert_eq!((run(&g, &mut i), events(&i, "a.png")).1, [(1, None)]);
    // 8. Same-source resize early release repaints when replacement lands, without second load.
    let min = DecodePlan::new(h("mid"), (1, 1)).unwrap().peak_bytes();
    let (g, _, mut i, mut k) = setup(1, &[], None);
    ask(&mut i, &mut k, 1..=1, (512., 384.), "mid");
    run(&g, &mut i);
    let _ext = hold(&i, SESSION_BYTES - min - i.stats().pinned_bytes + 1024);
    ask(&mut i, &mut k, 1..=1, (1024., 768.), "mid");
    park(&g, &mut i);
    assert!(!bm(&i, 1) && i.posters_changed.contains(&1));
    let rep = run(&g, &mut i);
    assert!(rep == [(1, Some((2048., 1536.)))] && events(&i, "mid").len() == 1 && bm(&i, 1));
    // 9 & 11. Changed box replaces before TooLarge; wide SVG canvas halves past MAX_SIDE.
    let (g, _, mut i, mut k) = setup(1, &[], None);
    ses(&i).set_budget(80 * M);
    let held = hold(&i, 40 * M);
    ask(&mut i, &mut k, 1..=1, (2048., 2048.), "p11");
    park(&g, &mut i);
    ses(&i).set_budget(48 * M);
    drop(held);
    i.ask_canvas("wide.svg".into());
    ask(&mut i, &mut k, 1..=1, (128., 128.), "p11");
    while deliver(&g) {}
    i.poll();
    let p = i.canvas_answers.pop().unwrap().1.unwrap().key().pixels;
    assert!(events(&i, "p11") == [(1, None)] && sz(&i, 1) == (128, 128) && wh(p) == (4096, 512));
}
fn poll_checked(i: &mut Images, seed: u64) {
    let (st0, ans0) = (i.stats(), i.canvas_answers.len());
    let pic = |l: &RasterLease| l.payload::<Arc<Bitmap>>().map(Arc::as_ptr);
    let mut b = Vec::new();
    for (&id, v) in &i.views {
        let l = v.lease.as_ref().filter(|_| v.visible && v.displayed);
        let info = l.map(|l| (pic(l), l.allocation_charge().bytes()));
        b.push((id, v.accepted, v.errored, info));
    }
    i.posters_changed.clear();
    i.poll();
    let mut pure = st0.ready == 0 && i.canvas_answers.len() == ans0;
    let mut rel = BTreeMap::new();
    for (id, acc, err, lease) in b {
        let v = &i.views[&id];
        pure &= v.accepted == acc && v.errored == err;
        if let Some((p, n)) = lease.filter(|_| !v.errored && v.lease.is_none()) {
            let ok = i.posters_changed.contains(&id) && !i.bitmaps.contains_key(&id);
            assert!(ok, "s={seed}");
            rel.insert(p, n);
        }
    }
    if pure && !rel.is_empty() {
        for v in i.views.values() {
            rel.remove(&v.lease.as_ref().and_then(pic));
        }
        let g: u64 = rel.values().sum();
        assert_eq!(st0.pinned_bytes - g, i.stats().pinned_bytes, "s={seed}");
    }
}
fn drive_to_rest(g: &Gate, i: &mut Images, seed: u64) {
    for iter in 0..64 {
        let (seq, e0) = (g.wake_sequence(), i.load_events.len());
        let mut busy = std::iter::from_fn(|| i.backend.prepare().then_some(())).count() > 0;
        poll_checked(i, seed);
        busy |= deliver(g);
        if iter > 0 && !busy && (seq, e0) == (g.wake_sequence(), i.load_events.len()) {
            return;
        }
    }
    panic!("s={seed}: did not reach rest");
}
#[test]
fn budget_wait_property_over_seeded_sequences() {
    let names = ["", "a.png", "b.png", "mid", "p29", "p11"];
    let boxes = [(1024., 1024.), (1024., 768.), (100., 75.)];
    let budgets = [32, 36, 40, 48, 64];
    for seed in 0..200u64 {
        let (mut rng, (g, _, mut i, mut k)) = (seed + 1, setup(4, &[], None));
        let mut pick = |n: usize| {
            rng = rng.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            ((rng >> 33) as usize) % n
        };
        let (mut shown, mut srcs, mut canvas) = ([true; 5], [""; 5], None::<&'static str>);
        for _ in 0..(4 + pick(21)) {
            let (op, id) = (pick(7), 1 + pick(4));
            match op {
                0..=2 => {
                    srcs[id] = [names[pick(6)], srcs[1 + pick(4)]][(op == 2) as usize];
                    put(&mut k, id as ViewId, boxes[pick(3)], srcs[id]);
                }
                3 => shown[id] ^= true,
                4 => i.backend.session.set_budget(budgets[pick(5)] * M),
                5 => {
                    let n = names[1 + pick(5)];
                    _ = canvas.replace(n).map(|o| i.cancel_canvas(o));
                    i.ask_canvas(n.into());
                }
                _ => _ = deliver(&g),
            }
            i.sync_visible(&k, &k.roots(), 1., |v| shown[v as usize]);
            while i.backend.prepare() {}
            poll_checked(&mut i, seed);
        }
        drive_to_rest(&g, &mut i, seed);
        for e in i.load_events.iter().filter_map(|e| e.error.as_deref()) {
            let m = e.strip_prefix("too large for the image budget: needs ");
            if let Some((n, b)) = m.and_then(|s| s.split_once(" bytes, budget ")) {
                let ok = n.parse::<u64>().unwrap() > b.parse::<u64>().unwrap();
                assert!(ok, "s={seed}");
            }
        }
        let s = &i.backend.session;
        let (u, b, mut parked) = (s.unheld_bytes(), s.budget(), Vec::new());
        for id in (1..=4).filter(|&v| shown[v as usize] && !srcs[v as usize].is_empty()) {
            let v = &i.views[&id];
            if waiting(&i, id) {
                let pk = v.requested_demand.unwrap().cost.peak().unwrap();
                parked.push((id, h(srcs[id as usize]), pk));
            } else {
                assert!(v.settled, "s={seed} v={id}");
            }
        }
        let ls = parked.iter().filter_map(|t| i.views[&t.0].lease.as_ref());
        let (ret, st) = (s.releasable_bytes(ls), s.stats());
        let ua = b.saturating_sub((st.pinned_bytes + st.retiring_bytes).saturating_sub(ret));
        for &(id, hd, pk) in &parked {
            let ok = ua >= u && pk <= b && pk > ua && !view_fits(hd, &i.views[&id], ua);
            assert!(ok, "s={seed}");
        }
        for (name, read) in &i.canvas_reads {
            let (req, pk) = read.request.unwrap_or_else(|| panic!("s={seed}"));
            let (hd, n) = (h(name), h(name).metadata.natural);
            let ok = s.status(req) == Some(RequestStatus::WaitingBudget) && pk <= b && pk > u;
            let nf = sizing::fit(hd, (n.width, n.height), u).is_none();
            assert!(ok && nf, "s={seed}");
        }
        let errs = |i: &Images| i.load_events.iter().filter(|e| e.error.is_some()).count();
        let (errs0, mut round) = (errs(&i), 0);
        while (1..=4).any(|id| waiting(&i, id)) || !i.canvas_reads.is_empty() {
            let mut rm = i.canvas_answers.drain(..).any(|(_, x)| x.is_ok());
            (1..=4).for_each(|v| rm |= !waiting(&i, v as u32) && std::mem::take(&mut shown[v]));
            assert!(round < 15 && rm, "s={seed}: stuck");
            round += 1;
            i.sync_visible(&k, &k.roots(), 1., |v| shown[v as usize]);
            drive_to_rest(&g, &mut i, seed);
        }
        assert_eq!(errs(&i), errs0, "s={seed}");
    }
}
#[allow(unused_mut)]
fn orig_plan(h: Header, plat: bool, (w, ht): (u32, u32)) -> ((u32, u32), u32, DecodeCost) {
    let (nat, nw) = (h.metadata.natural, h.metadata.natural.width as u64);
    let (mut out, mut var) = ((w, ht), variant::SRGB8);
    let sc = if !plat {
        (nw * 4 + 1) * 32 + M + ((w, ht) != (nat.width, nat.height)) as u64 * w as u64 * 64
    } else {
        #[cfg(target_os = "android")]
        {
            var = [variant::SRGB8, variant::HARDWARE_SRGB8][hardware::enabled() as usize];
            let fit = |s| h.snaps() && nat.width.div_ceil(s) >= w && nat.height.div_ceil(s) >= ht;
            let s = [8, 4, 2, 1].into_iter().find(|&s| fit(s)).unwrap_or(1);
            let (dw, dh) = (nat.width.div_ceil(s), nat.height.div_ceil(s));
            let no_r = std::env::var_os("EXACT_NO_RESAMPLE").is_some();
            let keep = dw as u64 * dh as u64 * 10 <= w as u64 * ht as u64 * 13 || no_r;
            let e = h.metadata.encoded_bytes + nw * 8 + M;
            out = if h.snaps() && keep { (dw, dh) } else { out };
            e + (h.snaps() && !keep) as u64 * dw as u64 * dh as u64 * 4
        }
        #[cfg(any(windows, target_os = "macos"))]
        {
            let (e, ob) = (h.metadata.encoded_bytes, w as u64 * ht as u64 * 4);
            let ex = [ob + e, (h.orientation != 1) as u64 * ob][cfg!(windows) as usize];
            e + nw * 8 + M + nw * nat.height as u64 * 4 + ex
        }
        #[cfg(not(any(windows, target_os = "macos", target_os = "android")))]
        png_decode::pure_platform_scratch(h, (w, ht)).unwrap()
    };
    let cost = DecodeCost::checked(out.0 as u64 * 4, out.1, sc, 0).unwrap();
    (out, var, cost)
}
#[test]
fn plan_and_decode_plan_match_origin_main_over_the_grid() {
    use PlatformFormat::*;
    let next = |&(w, h): &(u32, u32)| (w > 1 || h > 1).then(|| (w.div_ceil(2), h.div_ceil(2)));
    let p = |d: DecodePlan| ((d.pixels.width, d.pixels.height), d.storage(), d.cost);
    let check = |h: Header, plat: bool| {
        let (nat, step) = (h.metadata.natural, if h.snaps() { 32 } else { 128 });
        let long = nat.width.max(nat.height);
        for d in [(100., 75.), (800., 600.), (1868., 1401.), (4000., 3000.)] {
            let r = (d.0 / nat.width as f32).max(d.1 / nat.height as f32);
            let s = r.min(1.).min(2048. / long as f32);
            let bkt = (((long as f32 * s).ceil().max(1.) as u32).div_ceil(step) * step).min(long);
            let ax = |a| (a as u64 * bkt as u64).div_ceil(long as u64) as u32;
            let px = (ax(nat.width), ax(nat.height));
            let op = |p| orig_plan(h, plat, p);
            let seq: Vec<_> = std::iter::successors(Some(px), next).map(op).collect();
            assert_eq!(p(DecodePlan::new(h, px).unwrap()), seq[0]);
            for avail in [12 * M, 20 * M, SESSION_BYTES, 64 * M] {
                let exp = seq.iter().find(|c| c.2.peak().unwrap() <= avail);
                assert!(p(sizing::plan(h, d, avail).unwrap()) == *exp.unwrap_or(&seq[0]));
            }
        }
    };
    check(h("a.png"), false);
    let mut m = h("a.png").metadata;
    let fmts = [Jpeg, JpegProgressive, Webp, WebpAlpha, WebpAnimated, Gif];
    for (width, height) in [(640, 480), (2048, 1536), (4000, 3000), (8000, 6000)] {
        for e in [64 << 10, 3 * M, 12 * M, 28 * M] {
            (m.natural, m.encoded_bytes) = (PixelSize { width, height }, e);
            for f in fmts.into_iter().filter(|&f| !(cfg!(windows) && f == Jpeg)) {
                let _ = [1, 6].map(|o| check(Header::platform_format(m, f).oriented(o), true));
            }
        }
    }
}
