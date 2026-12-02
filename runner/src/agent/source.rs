//! Where a row's value came from, for `node` (LLP 1035.002 D1).

use super::token_json;
use crate::{DataSource, Runner};
use exact_kernel::{NodeRef, StyleId};
use std::fmt::Write;

/// Row `row`'s source on `node`, its own (`own`) row bound by an
/// expression (`dynamic`) or not, or another's: `dynamic`, `heading` (a
/// heading's implied size or weight, LLP 1115.000 D12.2), `authored`, `style`
/// with the node whose platform text style gives it (a weight or a leading,
/// D12.2), `inherited` with the ancestor that supplied the row (its view,
/// its plan site and token where present), or `initial`. Closes the row object.
pub(super) fn write<D: DataSource>(
    runner: &Runner<D>,
    node: &NodeRef,
    row: StyleId,
    own: bool,
    dynamic: bool,
    s: &mut String,
) {
    if dynamic {
        s.push_str(",\"source\":\"dynamic\"}");
    } else if own && node.heading_implies(row) {
        s.push_str(",\"source\":\"heading\"}");
    } else if own {
        s.push_str(",\"source\":\"authored\"}");
    } else if let Some(from) = node.source_of(row) {
        let _ = write!(s, ",\"source\":\"inherited\",\"from\":{from}");
        if let Some((site, _)) = runner.site_of(from) {
            let _ = write!(s, ",\"fromSite\":{}", site.0);
        }
        token_json(runner, from, row, s);
        s.push('}');
    } else if let Some(from) = node.style_source_of(row) {
        let _ = write!(s, ",\"source\":\"style\",\"from\":{from}}}");
    } else {
        s.push_str(",\"source\":\"initial\"}");
    }
}
