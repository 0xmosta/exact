use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

use exact_kernel::arena::NodeArena;
use exact_kernel::layout::{LayoutMirror, LayoutTree, Unmirrored};
use exact_kernel::selector::SelectorIndex;
use exact_kernel::txn::{self, Target};
use exact_kernel::{NodeType, Op};

#[derive(Clone, Copy, Default, Debug)]
struct Allocations {
    calls: usize,
    bytes: usize,
    live: isize,
    peak: isize,
}

thread_local! {
    static ALLOCATIONS: Cell<Allocations> = const { Cell::new(Allocations {
        calls: 0, bytes: 0, live: 0, peak: 0,
    }) };
}

fn record(bytes: usize, freed: usize, allocation: bool) {
    let _ = ALLOCATIONS.try_with(|cell| {
        let mut count = cell.get();
        count.calls += usize::from(allocation);
        count.bytes += bytes;
        count.live += bytes as isize - freed as isize;
        count.peak = count.peak.max(count.live);
        cell.set(count);
    });
}

struct Counting;

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let ptr = unsafe { System.alloc(layout) };
        if !ptr.is_null() {
            record(layout.size(), 0, true);
        }
        ptr
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        record(0, layout.size(), false);
        unsafe { System.dealloc(ptr, layout) };
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        let next = unsafe { System.realloc(ptr, layout, size) };
        if !next.is_null() {
            record(size, layout.size(), true);
        }
        next
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

fn measured<T>(f: impl FnOnce() -> T) -> (T, Allocations) {
    let start = ALLOCATIONS.with(|cell| {
        let start = cell.get().live;
        cell.set(Allocations {
            live: start,
            peak: start,
            ..Allocations::default()
        });
        start
    });
    let result = f();
    let mut count = ALLOCATIONS.with(Cell::get);
    count.live -= start;
    count.peak -= start;
    (result, count)
}

fn create(id: u32) -> Op {
    Op::CreateView {
        id,
        node_type: NodeType::View,
    }
}

#[test]
fn create_move_destroy_churn_allocations() {
    let mut measurements = Vec::new();
    for mirrored in [false, true] {
        let mut arena = NodeArena::new();
        let mut layout: Box<dyn LayoutMirror> = if mirrored {
            Box::new(LayoutTree::new())
        } else {
            Box::new(Unmirrored)
        };
        let mut selectors = SelectorIndex::default();
        let mut apply = |arena: &mut NodeArena, ops: &[Op], batch| {
            txn::apply(
                Target {
                    arena,
                    layout: layout.as_mut(),
                    selectors: &mut selectors,
                },
                ops,
                batch,
                0,
                batch,
            )
            .unwrap()
        };
        let mut initial: Vec<_> = (1..=3).chain(10..230).map(create).collect();
        initial.extend([
            Op::SetChildren {
                id: 1,
                children: vec![2, 3],
            },
            Op::SetChildren {
                id: 2,
                children: (10..230).collect(),
            },
            Op::AttachRoot { id: 1 },
        ]);
        apply(&mut arena, &initial, 0);
        let mut total = Allocations::default();
        for round in 0..500u32 {
            let first = 10 + round * 20;
            let next = first + 220;
            let destination = if round % 2 == 0 { 3 } else { 2 };
            let mut ops: Vec<_> = (next..next + 20).map(create).collect();
            ops.push(Op::SetChildren {
                id: destination,
                children: (first..next + 20).collect(),
            });
            ops.extend((first..first + 20).map(|id| Op::DestroyView { id }));
            let destroyed: Vec<_> = (first..first + 20)
                .map(|id| arena.key_of(id).unwrap())
                .collect();
            let (receipt, count) = measured(|| apply(&mut arena, &ops, u64::from(round) + 1));
            total.calls += count.calls;
            total.bytes += count.bytes;
            total.peak = total.peak.max(count.peak);
            assert_eq!(receipt.created.len(), 20);
            assert_eq!(receipt.destroyed, destroyed);
            assert_eq!(arena.live_count(), 223);
            assert_eq!(
                receipt
                    .created
                    .iter()
                    .map(|key| arena.local_id(key.index))
                    .collect::<Vec<_>>(),
                (next..next + 20).collect::<Vec<_>>()
            );
        }
        eprintln!(
            "mirrored={mirrored}: {} allocations, {} requested bytes, {} peak live bytes",
            total.calls, total.bytes, total.peak,
        );
        measurements.push((mirrored, total));
    }
    // Without reservations: 536,507 / 545,519 allocations, 191,308,872 /
    // 199,982,068 requested bytes, and 172,484 / 246,788 peak live bytes,
    // with a four-word style mask. Each further word (the fifth for style rows
    // past 256, the sixth past 320) adds 8 bytes to each mask: 2,064,000
    // requested bytes here, and 2,080 / 2,048 peak live bytes. The unitless line-height
    // row holds an f64 so a platform pitch survives multiplication by the font
    // size. Keep the allocation-count caps and bound the extra storage for that row.
    for (mirrored, total) in measurements {
        let (calls, bytes, peak) = if mirrored {
            (540_000, 202_500_000, 254_000)
        } else {
            (531_000, 194_000_000, 179_000)
        };
        assert!(total.calls < calls, "{total:?}");
        assert!(total.bytes < bytes, "{total:?}");
        assert!(total.peak < peak, "{total:?}");
    }
}

/// Dense non-virtualized layout timing and live-memory probe (LLP 1208.000 D5.5).
/// Run with `cargo test -p exact-kernel --release --test txn_allocations dense_dashboard_layout_probe -- --ignored --nocapture`.
#[test]
#[ignore = "a measurement"]
fn dense_dashboard_layout_probe() {
    use exact_kernel::style::metrics::{self, Column};
    use exact_kernel::{
        ButtonMeasure, ButtonMeasureRequest, FieldChrome, FieldChromeRequest, Kernel,
        MonospaceMeasurer, Offer, PropId, PropValue, StyleId, StyleProps, StyleValue,
        TextMeasureRequest, TextMeasurer, TextMetrics, ViewId,
    };
    use std::time::Instant;

    struct NativeHostMeasurer(MonospaceMeasurer);

    impl TextMeasurer for NativeHostMeasurer {
        fn measure(&mut self, request: &TextMeasureRequest<'_>) -> TextMetrics {
            self.0.measure(request)
        }
        fn button_measure(&mut self, _request: &ButtonMeasureRequest) -> Option<ButtonMeasure> {
            Some(ButtonMeasure {
                width: 36.0,
                height: 28.0,
                provisional: false,
            })
        }
        fn field_chrome(&mut self, _request: &FieldChromeRequest) -> FieldChrome {
            FieldChrome {
                top: 1.0,
                right: 1.0,
                bottom: 1.0,
                left: 1.0,
                minimum_height: 32.0,
                provisional: false,
            }
        }
    }

    fn prop(id: ViewId, prop: PropId, value: impl Into<PropValue>) -> Op {
        Op::SetProp {
            id,
            prop,
            value: value.into(),
        }
    }

    fn style(id: ViewId, rows: &[(StyleId, StyleValue<'_>)]) -> Op {
        let mut patch = StyleProps::default();
        for (row, value) in rows {
            patch.set_dynamic(*row, value).unwrap();
        }
        patch.written = patch.mask;
        Op::SetStyle {
            id,
            patch: Box::new(patch),
        }
    }

    fn t(s: &str) -> StyleValue<'_> {
        StyleValue::Text(s.into())
    }
    fn n(x: f64) -> StyleValue<'static> {
        StyleValue::Number(x)
    }

    fn row_ops(i: u32) -> (Vec<Op>, ViewId, ViewId) {
        let base = 100 + i * 9;
        let (row, id_t, name_t, badge, st_t, lat_t, up_t, btn, lbl) = (
            base,
            base + 1,
            base + 2,
            base + 3,
            base + 4,
            base + 5,
            base + 6,
            base + 7,
            base + 8,
        );
        let ops = vec![
            Op::CreateView {
                id: row,
                node_type: NodeType::View,
            },
            style(
                row,
                &[
                    (StyleId::Display, t("flex")),
                    (StyleId::BackgroundColor, t("#ffffff")),
                    (StyleId::PaddingTop, n(8.0)),
                    (StyleId::PaddingBottom, n(8.0)),
                    (StyleId::ColumnGap, n(8.0)),
                ],
            ),
            Op::CreateView {
                id: id_t,
                node_type: NodeType::Text,
            },
            prop(id_t, PropId::Text, format!("row-{i}")),
            Op::CreateView {
                id: name_t,
                node_type: NodeType::Text,
            },
            prop(name_t, PropId::Text, format!("Service #{i}")),
            Op::CreateView {
                id: badge,
                node_type: NodeType::View,
            },
            Op::CreateView {
                id: st_t,
                node_type: NodeType::Text,
            },
            prop(
                st_t,
                PropId::Text,
                if i.is_multiple_of(3) {
                    "Healthy"
                } else {
                    "Degraded"
                },
            ),
            Op::SetChildren {
                id: badge,
                children: vec![st_t],
            },
            Op::CreateView {
                id: lat_t,
                node_type: NodeType::Text,
            },
            prop(lat_t, PropId::Text, format!("{} ms", 12 + (i % 90))),
            Op::CreateView {
                id: up_t,
                node_type: NodeType::Text,
            },
            prop(up_t, PropId::Text, format!("{}.{}%", 95 + (i % 5), i % 10)),
            Op::CreateView {
                id: btn,
                node_type: NodeType::Control,
            },
            prop(btn, PropId::Type, "button"),
            Op::CreateView {
                id: lbl,
                node_type: NodeType::Text,
            },
            prop(lbl, PropId::Text, "-"),
            Op::SetChildren {
                id: btn,
                children: vec![lbl],
            },
            Op::SetChildren {
                id: row,
                children: vec![id_t, name_t, badge, lat_t, up_t, btn],
            },
        ];
        (ops, row, lbl)
    }

    fn run_probe(label: &str, native: bool, column: Column, rows: u32) {
        let saved = metrics::column();
        metrics::set_column(column);
        let mem_before = ALLOCATIONS.with(|c| c.get().live);
        let mut k = if native {
            Kernel::new(Box::new(NativeHostMeasurer(MonospaceMeasurer::default())))
        } else {
            Kernel::with_monospace()
        };

        let mut ops = vec![
            Op::CreateView {
                id: 1,
                node_type: NodeType::View,
            },
            prop(1, PropId::NavigationKey, "root"),
            style(
                1,
                &[
                    (StyleId::Display, t("flex")),
                    (StyleId::Width, n(1280.0)),
                    (StyleId::Height, n(800.0)),
                ],
            ),
            Op::CreateView {
                id: 2,
                node_type: NodeType::View,
            },
            prop(2, PropId::SemanticTag, "header"),
            style(
                2,
                &[
                    (StyleId::Display, t("flex")),
                    (StyleId::FlexDirection, t("column")),
                    (StyleId::Width, n(200.0)),
                ],
            ),
            Op::CreateView {
                id: 3,
                node_type: NodeType::Text,
            },
            prop(3, PropId::AccessibilityRole, "heading"),
            prop(3, PropId::AccessibilityHeadingLevel, PropValue::Int(1)),
            prop(3, PropId::Text, "Dashboard"),
            Op::CreateView {
                id: 4,
                node_type: NodeType::TextInput,
            },
            prop(4, PropId::Value, ""),
            Op::CreateView {
                id: 5,
                node_type: NodeType::Text,
            },
            prop(5, PropId::Text, "Nav 0"),
            Op::SetChildren {
                id: 2,
                children: vec![3, 4, 5],
            },
            Op::CreateView {
                id: 6,
                node_type: NodeType::View,
            },
            style(
                6,
                &[
                    (StyleId::Display, t("flex")),
                    (StyleId::FlexDirection, t("column")),
                    (StyleId::FlexGrow, n(1.0)),
                ],
            ),
        ];

        let mut row_ids = Vec::with_capacity(rows as usize);
        let mut first_btn_lbl = 0;
        for i in 0..rows {
            let (r_ops, row_id, lbl_id) = row_ops(i);
            if i == 0 {
                first_btn_lbl = lbl_id;
            }
            ops.extend(r_ops);
            row_ids.push(row_id);
        }
        ops.push(Op::SetChildren {
            id: 6,
            children: row_ids.clone(),
        });
        ops.push(Op::SetChildren {
            id: 1,
            children: vec![2, 6],
        });
        ops.push(Op::AttachRoot { id: 1 });

        let offer = Offer::definite(1280.0, 800.0);
        let t0 = Instant::now();
        k.apply(0, 1, &ops).unwrap();
        let apply_ms = t0.elapsed().as_secs_f64() * 1000.0;
        drop(ops);
        let t1 = Instant::now();
        k.compute_layout(1, offer).unwrap();
        let lay_ms = t1.elapsed().as_secs_f64() * 1000.0;
        let mem_boot = (ALLOCATIONS.with(|c| c.get().live) - mem_before).max(0) as f64;

        let step = |k: &mut Kernel, epoch: u64, batch: &[Op], o: Offer| -> (f64, f64) {
            let a0 = Instant::now();
            if !batch.is_empty() {
                k.apply(0, epoch, batch).unwrap();
            }
            let a = a0.elapsed().as_secs_f64() * 1000.0;
            let l0 = Instant::now();
            k.compute_layout(1, o).unwrap();
            let l = l0.elapsed().as_secs_f64() * 1000.0;
            (a, l)
        };

        let (_, noop_l) = step(&mut k, 1, &[], offer);
        let (nav_a, nav_l) = step(&mut k, 2, &[prop(5, PropId::Text, "Nav 1")], offer);
        let (srch_a, srch_l) = step(&mut k, 3, &[prop(4, PropId::Value, "a")], offer);
        let (star_a, star_l) = step(&mut k, 4, &[prop(first_btn_lbl, PropId::Text, "*")], offer);
        let (sel_a, sel_l) = step(
            &mut k,
            5,
            &[
                style(row_ids[0], &[(StyleId::BackgroundColor, t("#e0e7ff"))]),
                style(row_ids[1], &[(StyleId::BackgroundColor, t("#e0e7ff"))]),
            ],
            offer,
        );
        let mut env = k.env();
        env.viewport_width = 1200.0;
        k.set_env(env).unwrap();
        let (_, vp_l) = step(&mut k, 5, &[], Offer::definite(1200.0, 800.0));

        let mut hide = vec![Op::SetChildren {
            id: 6,
            children: vec![],
        }];
        for &row_id in &row_ids {
            hide.push(Op::DestroyView { id: row_id });
        }
        let (hide_a, hide_l) = step(&mut k, 6, &hide, Offer::definite(1200.0, 800.0));
        drop(hide);
        let mem_hidden = (ALLOCATIONS.with(|c| c.get().live) - mem_before).max(0) as f64;

        let mut restore = Vec::new();
        for i in 0..rows {
            let (r_ops, _, _) = row_ops(i);
            restore.extend(r_ops);
        }
        restore.push(Op::SetChildren {
            id: 6,
            children: row_ids,
        });
        let (rest_a, rest_l) = step(&mut k, 7, &restore, Offer::definite(1200.0, 800.0));
        drop(restore);

        println!(
            "\n=== [{label}] N={rows} ({} live nodes) ===",
            k.live_count()
        );
        println!(
            "boot:            apply={apply_ms:6.2} ms  layout={lay_ms:6.2} ms  live={:5.2} MB ({:5.2} KB/row)",
            mem_boot / (1024.0 * 1024.0),
            mem_boot / 1024.0 / rows as f64
        );
        println!("noop_relayout:                   layout={noop_l:6.2} ms");
        println!("nav_unrelated:   apply={nav_a:6.2} ms  layout={nav_l:6.2} ms");
        println!("type_search:     apply={srch_a:6.2} ms  layout={srch_l:6.2} ms");
        println!("row_local_star:  apply={star_a:6.2} ms  layout={star_l:6.2} ms");
        println!("select_shared:   apply={sel_a:6.2} ms  layout={sel_l:6.2} ms");
        println!("viewport_resize:                 layout={vp_l:6.2} ms");
        println!(
            "hide_all:        apply={hide_a:6.2} ms  layout={hide_l:6.2} ms  live={:5.2} MB",
            mem_hidden / (1024.0 * 1024.0)
        );
        println!("restore_all:     apply={rest_a:6.2} ms  layout={rest_l:6.2} ms");
        metrics::set_column(saved);
    }

    run_probe("native/web", true, Column::Web, 3000);
    run_probe("monospace/web", false, Column::Web, 3000);
    run_probe("native/neutral", true, Column::Neutral, 3000);
}
