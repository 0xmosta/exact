//! Row keys in the JS target's served document (LLP 1048.000 D6).

use crate::document::DocumentError;
use exact_kernel::{NodeFacts, PropId, ViewId};
use exact_plan::Value;
use exact_runner::Anchors;

pub(super) struct RowKeys {
    js_target: bool,
}

impl RowKeys {
    pub(super) fn new(js_target: bool) -> Self {
        Self { js_target }
    }

    pub(super) fn attr(
        &self,
        id: ViewId,
        anchors: &Option<Anchors>,
        node: NodeFacts<'_>,
        value: &str,
    ) -> Result<(String, Option<String>), DocumentError> {
        let key = if self.js_target && node.props.str(PropId::ListItemKey).is_some() {
            anchors
                .as_ref()
                .and_then(|anchors| anchors.row_key(id))
                .and_then(|(key, dup)| served_key_text(key, dup))
                .ok_or_else(|| DocumentError {
                    view: id,
                    reason: "a virtualized row has no valid typed key".into(),
                })?
        } else {
            value.to_owned()
        };
        Ok(("data-listitemkey".into(), Some(key)))
    }

    /// The plan node and its keys occupy separate words. Served keys escape spaces.
    pub(super) fn control_site(
        &self,
        id: ViewId,
        site: u32,
        anchors: &Option<Anchors>,
    ) -> Option<String> {
        if !self.js_target {
            return None;
        }
        let keys = anchors.as_ref()?.control_keys(id)?;
        debug_assert!(!keys.is_empty());
        instance_key(site, keys)
    }
}

/// The instance of plan site `site` inside the rows `keys`, outermost first,
/// as `mount.js` `instanceKey` writes it: the site, then each row's served
/// key, a space before each. `None` where a key has no served form.
pub(super) fn instance_key(site: u32, keys: &[(Value, u32)]) -> Option<String> {
    let mut identity = site.to_string();
    for (key, dup) in keys {
        identity.push(' ');
        identity.push_str(&served_key_text(key, *dup)?);
    }
    Some(identity)
}

/// The typed key and its zero-based repeat in the form `served-keys.js` reads.
/// The repeat prefix is disjoint from the type tags. Percent-escape string
/// bytes so the text fits in comments, and tag them `s1:` to distinguish
/// them from legacy raw `s:` strings.
pub(super) fn served_key_text(key: &Value, duplicate: u32) -> Option<String> {
    let mut out = String::new();
    if duplicate != 0 {
        exact_num::push_text!(&mut out, "d{}:", duplicate);
    }
    match key {
        key @ exact_plan::str_value!() => {
            out.push_str("s1:");
            const HEX: &[u8; 16] = b"0123456789ABCDEF";
            for b in key.text().bytes() {
                if b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'~') {
                    out.push(char::from(b));
                } else {
                    out.push('%');
                    out.push(char::from(HEX[usize::from(b >> 4)]));
                    out.push(char::from(HEX[usize::from(b & 15)]));
                }
            }
        }
        Value::Number(number) if number.is_finite() => {
            out.push_str("n:");
            exact_num::push_js(*number, &mut out);
        }
        Value::Bool(value) => out.push_str(if *value { "b:true" } else { "b:false" }),
        _ => return None,
    }
    debug_assert!(!out.contains("--") && !out.ends_with('-') && !out.contains(['<', '>', ' ']));
    Some(out)
}

/// Serialize one served region anchor comment (LLP 1048.000 D6).
pub(super) fn write_anchor(out: &mut String, anchor: &exact_runner::Anchor) {
    match anchor {
        exact_runner::Anchor::Empty => out.push_str("<!---->"),
        exact_runner::Anchor::ArmOpen(arm) => {
            out.push_str(if *arm == 0 { "<!--a0-->" } else { "<!--a1-->" });
        }
        exact_runner::Anchor::ArmClose => out.push_str("<!--/a-->"),
        exact_runner::Anchor::EachOpen(keys) => {
            if keys.is_empty() {
                out.push_str("<!--e-->");
                return;
            }
            let start = out.len();
            out.push_str("<!--e");
            for (key, dup) in keys {
                let Some(token) = served_key_text(key, *dup) else {
                    out.truncate(start);
                    exact_num::push_text!(out, "<!--e! {}-->", keys.len());
                    return;
                };
                out.push(' ');
                out.push_str(&token);
            }
            out.push_str("-->");
        }
        exact_runner::Anchor::EachClose => out.push_str("<!--/e-->"),
        exact_runner::Anchor::RowOpen => out.push_str("<!--r-->"),
        exact_runner::Anchor::RowClose => out.push_str("<!--/r-->"),
    }
}
