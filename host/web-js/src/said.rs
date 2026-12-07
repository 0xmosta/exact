//! A bound `appearance` says `none` as element.rs marks a written one
//! (`data-exact-said~="appearance"`, LLP 1075.003 §9.10): the bar's rules
//! (neutral.css, index.html) and navigation.js, which projects after every
//! commit, read it, so a header bound to `none` is no bar while it is.

use super::Em;
use exact_kernel::PropId;
use exact_plan::{BindingKind::Prop, BindingsRow, Plan};
use exact_runner::bridge::BridgeError;
use std::fmt::Write as _;

pub(crate) fn deferred_prop_refusal(error: &BridgeError) -> bool {
    crate::svg_lengths::refused(error)
        || matches!(error, BridgeError::PropKind { prop, .. } if prop.aria_set_number().is_some())
}

pub(super) fn plan_set_positions(plan: &Plan) -> Vec<(PropId, Option<String>)> {
    let bs = &plan.bindings;
    [PropId::AccessibilityPosInSet, PropId::AccessibilitySetSize]
        .into_iter()
        .filter(|&p| bs.iter().any(|b| b.kind == Prop && b.id == p as u16))
        .filter_map(|p| Some((p, Some(p.aria_set_number()?.0.into()))))
        .collect()
}

impl Em<'_> {
    /// The node's said words (`said`, the element's static ones) with
    /// `appearance` while binding `f` reads `none`.
    pub(super) fn said_appearance(&mut self, e: &str, f: &str, said: Option<&String>) {
        let words: Vec<&str> = said
            .map(|s| {
                s.split(' ')
                    .filter(|w| !w.is_empty() && *w != "appearance")
                    .collect()
            })
            .unwrap_or_default();
        let words = serde_json::to_string(&words).unwrap();
        let p = self.uses.rt("P");
        let _ = write!(
            self.out,
            "{p}({e},\"data-exact-said\",()=>{{const v=({f})(),w={words};if(/^\\s*none\\s*$/i.test(v??\"\"))w.push(\"appearance\");return w.length?w.join(\" \"):null}});"
        );
    }

    pub(super) fn set_number_guard(&mut self, b: &BindingsRow, f: String) -> String {
        let prop = (b.kind == Prop).then_some(b.id).and_then(PropId::from_wire);
        let Some((name, min)) = prop.and_then(PropId::aria_set_number) else {
            return f;
        };
        let (say, max) = (self.uses.rt("say"), i32::MAX);
        let m = self.uses.share('m', format!(r#"(v)=>Number.isInteger(v)&&v>={min}&&v<={max}?v:({say}(`invalid {name} value ${{JSON.stringify(v)}}; unset`),null)"#));
        format!("()=>{m}(({f})())")
    }
}
