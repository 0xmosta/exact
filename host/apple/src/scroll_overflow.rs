use super::*;

/// Rebuild overflow below a scaled child before applying its transform. Layout's
/// aggregate content includes unscaled descendants, which would keep a squashed
/// 400px descendant at 400px instead of Chrome's 225px.
pub(super) fn scaled_content(
    node: &NodeRef<'_>,
    kernel: &Kernel,
    padding: bool,
) -> Option<(f32, f32)> {
    scaled_content_bounds(node, kernel, padding).map(|r| (r[2], r[3]))
}

fn scaled_content_bounds(node: &NodeRef<'_>, kernel: &Kernel, padding: bool) -> Option<[f32; 4]> {
    if !kernel.has_scale() || !kernel.has_scaled_descendant(node.key) {
        return None;
    }
    use exact_kernel::svg::transform as tf;
    fn bounds(node: &NodeRef<'_>, kernel: &Kernel, padding: bool) -> ([f32; 4], bool) {
        let children = node.children();
        let mut rect = [0.0, 0.0, node.frame.width, node.frame.height];
        let mut scaled = false;
        let (_, _, pad_right, pad_bottom) = if padding {
            kernel.layout_padding(node.key).unwrap_or_default()
        } else {
            (0.0, 0.0, 0.0, 0.0)
        };
        for id in children.iter().copied() {
            let Some(child) = kernel.node(id) else {
                continue;
            };
            if kernel.host_block(id).is_some()
                || super::layout::closed::fixed_elsewhere(&child, node.id)
                || child.node_type.is_metadata()
                || child.props.str(PropId::SemanticTag) == Some("dialog")
                || child.props.str(PropId::Popover).is_some()
            {
                continue;
            }
            let s = child.style;
            let (right, bottom) = if child.layout_position().is_out_of_flow() {
                (0.0, 0.0)
            } else {
                (pad_right, pad_bottom)
            };
            let visible =
                style::effective_overflow(&child) == (Overflow::Visible, Overflow::Visible);
            let (inside, below) = if visible {
                bounds(&child, kernel, true)
            } else {
                ([0.0, 0.0, child.frame.width, child.frame.height], false)
            };
            scaled |= below || s.scale.x != 1.0 || s.scale.y != 1.0;
            let x = child.frame.x - node.frame.x;
            let y = child.frame.y - node.frame.y;
            let (ox, oy) = s
                .transform_origin
                .resolve(child.frame.width, child.frame.height);
            let t = tf::mul(
                tf::translate(
                    x + ox + s.translate.x + s.translate_percent.x * child.frame.width / 100.0,
                    y + oy + s.translate.y + s.translate_percent.y * child.frame.height / 100.0,
                ),
                tf::mul(
                    tf::rotate(if s.rotate_axis.is_3d() { 0.0 } else { s.rotate }),
                    tf::mul(tf::scale(s.scale.x, s.scale.y), tf::translate(-ox, -oy)),
                ),
            );
            // CSS keeps the child's original border box as well as its
            // transformed overflow, rather than shrinking the scroll area.
            rect[0] = rect[0].min(x);
            rect[1] = rect[1].min(y);
            rect[2] = rect[2].max(x + child.frame.width + right);
            rect[3] = rect[3].max(y + child.frame.height + bottom);
            if s.scale.x == 0.0 || s.scale.y == 0.0 {
                continue;
            }
            for point in [
                (inside[0], inside[1]),
                (inside[2], inside[1]),
                (inside[2], inside[3]),
                (inside[0], inside[3]),
            ] {
                let (px, py) = tf::apply(t, point);
                rect[0] = rect[0].min(px);
                rect[1] = rect[1].min(py);
                rect[2] = rect[2].max(px + right);
                rect[3] = rect[3].max(py + bottom);
            }
        }
        if !scaled {
            rect[2] = rect[2].max(node.content.0);
            rect[3] = rect[3].max(node.content.1);
        }
        (rect, scaled)
    }
    let (rect, scaled) = bounds(node, kernel, padding);
    scaled.then_some(rect)
}

/// Natural scrollable overflow origin and total extent `(min_x, min_y, width, height)`,
/// including padding and descendants. On a normal axis `min == 0` and `width`/`height`
/// is the positive overflow extent. On a reversed axis (`column-reverse`, `row-reverse`,
/// `wrap-reverse`, RTL), `min <= 0` is the negative scroll bound past the box's start
/// and `width`/`height` is the total scrollable span `frame - min`.
pub(crate) fn content_extent(node: &NodeRef<'_>, kernel: &Kernel) -> (f32, f32, f32, f32) {
    let (pl, pt, pr, pb) = kernel.layout_padding(node.key).unwrap_or_default();
    let [rev_x, rev_y] = node.content_reversed();
    let port = kernel.laid_out_scrollport(node.key).unwrap_or(node.frame);
    let (bl, bt) = (port.x - node.frame.x, port.y - node.frame.y);
    let scaled = scaled_content_bounds(node, kernel, true);
    let mut min_x = if rev_x {
        scaled
            .map(|r| (r[0] - bl).min(0.0))
            .unwrap_or_else(|| (port.width - node.content.0).min(0.0))
    } else {
        0.0
    };
    let mut min_y = if rev_y {
        scaled
            .map(|r| (r[1] - bt).min(0.0))
            .unwrap_or_else(|| (port.height - node.content.1).min(0.0))
    } else {
        0.0
    };
    let mut max_x = if rev_x {
        node.frame.width
    } else {
        scaled.map(|r| r[2]).unwrap_or(node.content.0)
    };
    let mut max_y = if rev_y {
        node.frame.height
    } else {
        scaled.map(|r| r[3]).unwrap_or(node.content.1)
    };
    for child in node.children() {
        // A child in a containing block of its own is in another space.
        let own = |c: &NodeRef<'_>| {
            kernel.host_block(c.id).is_some() || super::layout::closed::fixed_elsewhere(c, node.id)
        };
        if let Some(c) = kernel.node(child).filter(|c| !own(c)) {
            let (left, top, right, bottom) = if c.layout_position().is_out_of_flow() {
                (0.0, 0.0, 0.0, 0.0)
            } else {
                (pl, pt, pr, pb)
            };
            let cx = c.frame.x - node.frame.x;
            let cy = c.frame.y - node.frame.y;
            if rev_x {
                min_x = min_x.min(cx - bl - left);
            } else {
                max_x = max_x.max(cx + c.frame.width + right);
            }
            if rev_y {
                min_y = min_y.min(cy - bt - top);
            } else {
                max_y = max_y.max(cy + c.frame.height + bottom);
            }
        }
    }
    (
        min_x,
        min_y,
        if rev_x { max_x - min_x } else { max_x },
        if rev_y { max_y - min_y } else { max_y },
    )
}

pub(crate) fn push_content_op(
    out: &mut String,
    id: u32,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    fit_height: Option<f32>,
) {
    out.push_str("{\"op\":\"content\",\"id\":");
    crate::style::push_int(out, i64::from(id));
    if x != 0.0 {
        out.push_str(",\"x\":");
        crate::style::push_num(out, x);
    }
    if y != 0.0 {
        out.push_str(",\"y\":");
        crate::style::push_num(out, y);
    }
    out.push_str(",\"w\":");
    crate::style::push_num(out, w);
    out.push_str(",\"h\":");
    crate::style::push_num(out, h);
    if let Some(fh) = fit_height {
        out.push_str(",\"fitHeight\":");
        crate::style::push_num(out, fh);
    }
    out.push('}');
}

#[cfg(test)]
mod tests {
    use super::*;
    use exact_runner::{DataError, Value};

    struct NoData;
    impl DataSource for NoData {
        fn query(&mut self, name: &str, _: &[Value]) -> Result<Value, DataError> {
            Err(DataError::UnknownSource(name.into()))
        }
    }

    #[test]
    fn column_reverse_emits_negative_content_origin_and_total_height() {
        let plan = contract::compile(
            r#"component App
  view
    box testId="feed" display="flex" flex-direction="column-reverse" overflow-y="auto" width=240 height=120
      box height=60 flex-shrink=0
      box height=60 flex-shrink=0
      box height=60 flex-shrink=0
      box height=60 flex-shrink=0
"#,
        )
        .unwrap()
        .encode();
        let (host, batch) = Host::boot(
            &plan,
            NoData,
            Box::new(exact_kernel::MonospaceMeasurer::default()),
            300.,
            400.,
        )
        .unwrap();
        let k = host.runner.kernel();
        let feed = k.node_by_key(k.find_by_test_id("feed")[0]).unwrap();
        assert_eq!(content_extent(&feed, k), (0.0, -120.0, 240.0, 240.0));
        let ops: serde_json::Value = serde_json::from_str(&batch).unwrap();
        let content = ops["ops"]
            .as_array()
            .unwrap()
            .iter()
            .find(|op| op["op"] == "content" && op["id"] == feed.id)
            .expect("content op for column-reverse feed");
        assert_eq!(content["y"].as_f64(), Some(-120.0));
        assert_eq!(content["h"].as_f64(), Some(240.0));
        assert!(content.get("x").is_none());
    }
}
