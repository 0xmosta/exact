//! Static `@media` CSS rule projection and deduplication for the web JS target
//! (LLP 1048.003 D3, reopened 2026-11-30, expo/exact#2256).

use exact_kernel::{NodeRef, StyleId, StyleMask, StyleProps};
use exact_plan::{NodesId, Plan};
use exact_runner::bridge;
use exact_web::host::template::{button_size_words, is_native_button, Parts};
use std::collections::{BTreeMap, HashMap};
use std::fmt::Write;

/// Deduplicated table of `@media` rule sets emitted into `app.css` after `.cN`
/// and before `:hover` / `:focus-visible` looks.
#[derive(Default)]
pub(crate) struct Table {
    sets: Vec<(Vec<(String, String)>, bool)>,
    index: HashMap<(Vec<(String, String)>, bool), usize>,
    node_ids: BTreeMap<u32, usize>,
}

impl Table {
    /// Intern a node's media rules, recording its plan node id and returning
    /// the 1-based `data-exact-media` id when non-empty.
    pub(crate) fn intern(
        &mut self,
        node: u32,
        rules: &[(String, String)],
        is_root: bool,
    ) -> Option<usize> {
        let entries: Vec<(String, String)> = rules
            .iter()
            .filter(|(_, decls)| !decls.is_empty())
            .cloned()
            .collect();
        if entries.is_empty() {
            return None;
        }
        let key = (entries, is_root);
        let at = match self.index.get(&key) {
            Some(at) => *at,
            None => {
                let at = self.sets.len();
                self.sets.push(key.clone());
                self.index.insert(key, at);
                at
            }
        };
        let id = at + 1;
        self.node_ids.insert(node, id);
        Some(id)
    }

    /// The `data-exact-media` ids with a rule that `declares`.
    pub(crate) fn ids<'a>(
        &'a self,
        declares: impl Fn(&str) -> bool + 'a,
    ) -> impl Iterator<Item = usize> + 'a {
        let sets = self.sets.iter().enumerate();
        sets.filter(move |(_, (entries, _))| entries.iter().any(|(_, decls)| declares(decls)))
            .map(|(at, _)| at + 1)
    }

    /// Each node's `data-exact-media` id, for the node table (`node_table.rs`).
    pub(crate) fn node_ids(&self) -> &BTreeMap<u32, usize> {
        &self.node_ids
    }

    /// Emit all `@media` blocks in source cascade order.
    pub(crate) fn css(&self) -> String {
        let mut out = String::new();
        for (i, (entries, is_root)) in self.sets.iter().enumerate() {
            let id = i + 1;
            for (cond, decls) in entries {
                if decls.is_empty() {
                    continue;
                }
                let _ = write!(
                    out,
                    "@media {cond}{{#exact-root#exact-root [data-exact-media=\"{id}\"]{{{decls}}}}}"
                );
                if *is_root {
                    let canvas = crate::canvas::rule(decls);
                    if !canvas.is_empty() {
                        let _ = write!(out, "@media {cond}{{{canvas}}}");
                    }
                }
            }
        }
        out
    }
}

/// Whether node `i` has any dynamic binding (excluding text-only when `only_text`) or `@media` rule.
pub(crate) fn has_dynamic_or_media(plan: &Plan, i: usize, only_text: bool) -> bool {
    !plan.media_for(NodesId(i as u32)).is_empty()
        || plan
            .nodes
            .get(i)
            .unwrap()
            .bindings
            .iter()
            .map(|b| plan.binding(b))
            .any(|b| {
                crate::style::literal(plan, plan.code(b.expr)).is_none()
                    && !(only_text
                        && b.kind == exact_plan::BindingKind::Prop
                        && b.id == exact_kernel::PropId::Text as u16)
                    && (only_text || b.kind == exact_plan::BindingKind::Style)
            })
}

/// Populate `parts.media` for plan node `node_idx` from `plan.media`, lowering each rule's
/// literal style rows through `exact_web::css::css_text_relative` (preserving theme sentinels
/// for `modes.rs` substitution and explicit CSS-wide keywords like `unset`).
///
/// A native button's rule also says each size or padding word its rows write, a clear included,
/// as `--exact-said-<word>: ;`. neutral.css reads that token as it reads the marks `element.rs`
/// writes for a literal row: an attribute cannot follow the window's width.
pub(crate) fn populate(
    plan: &Plan,
    node_idx: usize,
    node: NodeRef<'_>,
    parts: &mut Parts,
) -> Result<(), String> {
    let rows = plan.media_for(NodesId(node_idx as u32));
    if rows.is_empty() {
        return Ok(());
    }
    let native_button = is_native_button(node.node_type, node.props);
    let fonts = exact_web::host::template::font_names(plan);
    let keyframes = bridge::keyframes(plan);
    for m in rows {
        let mut patch = StyleProps::default();
        let mut clears = String::new();
        let mut written = StyleMask::default();
        for row in m.bindings.iter().map(|b| plan.binding(b)) {
            let v = crate::style::literal(plan, plan.code(row.expr))
                .ok_or_else(|| format!("node {node_idx}: `@media` row must be literal"))?;
            let style = if bridge::unsets(row.id, &v) {
                // A form the browser has no counterpart for clears nothing, nor does the route clearance opt-out
                // the web has no use for (LLP 1123 D17)
                let style = StyleId::from_bit(row.id as u32);
                if let Some(style) = style.filter(|s| {
                    exact_web::css::browserless_form(*s).is_none() && *s != StyleId::SafeArea
                }) {
                    let kw = v.as_str().unwrap_or("unset");
                    let _ = write!(clears, "{}:{kw};", crate::style::css_property(style));
                }
                style
            } else {
                Some(
                    bridge::set_binding_style(&mut patch, &row, &v, plan)
                        .map_err(|e| format!("node {node_idx}: `@media` style error: {e:?}"))?,
                )
            };
            if let Some(style) = style.filter(|_| native_button && row.written) {
                written.set(style);
            }
        }
        let _ = keyframes.resolve(&mut patch.animation);
        let _ = keyframes.resolve(&mut patch.rare.exit_animation);
        let (mut css, skipped) = exact_web::css::css_text_relative(&patch, &fonts);
        // A rule's forms with no browser counterpart are warned for with the node's own (LLP 1123 D17)
        (parts.skipped).extend(
            (skipped.into_iter())
                .filter(|s| s.reason == exact_web::css::NO_BROWSER_FORM)
                .map(|s| (s.row.name().to_string(), s.reason)),
        );
        css.push_str(&clears);
        if native_button {
            for word in button_size_words(written) {
                let _ = write!(css, "--exact-said-{word}: ;");
            }
        }
        parts.media.push((m.to_css(), css));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn emits_deduplicated_media_css_after_base_before_hover_with_root_canvas_and_unset() {
        let plan = contract::compile(
            r##"component App
  view
    column testId="root" background-color="#ffffff" padding=12
      @media (min-width: 900px)
        background-color="#111111"
        padding=32
      button testId="a" background-color="#222222" padding-left=8
        @media (min-width: 900px)
          padding-left=24
          border-left-width="unset"
        :hover
          background-color="#333333"
        text "A"
      button testId="b" background-color="#222222" padding-left=8
        @media (min-width: 900px)
          padding-left=24
          border-left-width="unset"
        :hover
          background-color="#333333"
        text "B"
"##,
        )
        .unwrap();
        let out = crate::emit::emit(&plan, false, false).unwrap();
        let base_at = out
            .css
            .find("#exact-root#exact-root{.c")
            .expect("base class block");
        let media_at = out
            .css
            .find("@media (min-width:900px){#exact-root#exact-root [data-exact-media=\"1\"]")
            .expect("media rule for root");
        let hover_at = out.css.find(":hover").expect("hover look rule");
        assert!(
            base_at < media_at,
            "media must follow base classes: {}",
            out.css
        );
        assert!(
            media_at < hover_at,
            "media must precede :hover looks: {}",
            out.css
        );
        // Root background-color mirrors onto :root canvas rule inside @media.
        assert!(
            out.css.contains(
                "@media (min-width:900px){:root{--exact-root-background:rgba(17,17,17,1);}}"
            ),
            "root canvas mirror missing: {}",
            out.css
        );
        // Two buttons with identical media rules share data-exact-media="2" (no "3").
        assert!(
            out.css.contains("[data-exact-media=\"2\"]")
                && !out.css.contains("[data-exact-media=\"3\"]"),
            "media rule sets should deduplicate: {}",
            out.css
        );
        // `unset` emits an explicit CSS declaration.
        assert!(
            out.css.contains("border-left-width:unset;"),
            "unset declaration missing: {}",
            out.css
        );
        // `.gen/nodes.json` records each plan node's 1-based `data-exact-media` id.
        let nodes: serde_json::Value = serde_json::from_str(&out.nodes).unwrap();
        let media = nodes["media"].as_object().expect("media table");
        assert_eq!(media.len(), 3, "{nodes}");
        let ids: Vec<u64> = media.values().map(|v| v.as_u64().unwrap()).collect();
        assert_eq!(ids.iter().filter(|&&id| id == 1).count(), 1, "{nodes}");
        assert_eq!(ids.iter().filter(|&&id| id == 2).count(), 2, "{nodes}");
    }

    #[test]
    fn substitutes_theme_tokens_inside_media_rules() {
        let plan = contract::compile(
            r##"theme
  surface = "light-dark(#ffffff, #101010)"
  accent = "light-dark(#0055cc, #66aaff)"

component App
  view
    box testId="panel" background-color="surface"
      @media (min-width: 900px)
        background-color="accent"
      text "Themed"
"##,
        )
        .unwrap();
        let out = crate::emit::emit(&plan, false, false).unwrap();
        assert!(
            out.css.contains(
                "@media (min-width:900px){#exact-root#exact-root [data-exact-media=\"1\"]"
            ),
            "media rule missing: {}",
            out.css
        );
        assert!(
            out.css.contains("light-dark(") || out.css.contains("var(--"),
            "theme token resolution missing: {}",
            out.css
        );
    }

    #[test]
    fn marks_written_button_sizes_and_padding_once_per_rule() {
        let plan = contract::compile(
            r#"component App
  view
    column
      button "Native"
        @media (min-width: 900px)
          height="unset"
          max-height=56
          width=80
          padding=4
        @media (min-width: 1200px)
          width=100
      box
        @media (min-width: 900px)
          height="unset"
          max-height=56
          width=80
          padding=4
"#,
        )
        .unwrap();
        let out = crate::emit::emit(&plan, false, false).unwrap();
        let declarations: Vec<_> = out
            .css
            .split("@media ")
            .skip(1)
            .map(|rule| {
                rule.splitn(3, '{')
                    .nth(2)
                    .unwrap()
                    .split('}')
                    .next()
                    .unwrap()
            })
            .collect();
        assert_eq!(declarations.len(), 3, "{}", out.css);
        assert!(declarations[0].contains("height:unset;"), "{}", out.css);
        assert!(declarations[1].contains("width:100px;"), "{}", out.css);
        assert!(declarations[2].contains("height:unset;"), "{}", out.css);
        assert_eq!(
            declarations
                .iter()
                .map(|rule| {
                    rule.split(';')
                        .filter(|part| part.starts_with("--exact-said-"))
                        .collect::<Vec<_>>()
                })
                .collect::<Vec<_>>(),
            [
                vec![
                    "--exact-said-width: ",
                    "--exact-said-height: ",
                    "--exact-said-max-height: ",
                    "--exact-said-padding-inline: ",
                    "--exact-said-padding-block: ",
                ],
                vec!["--exact-said-width: "],
                vec![],
            ],
            "{}",
            out.css,
        );
    }

    #[test]
    fn box_transform_and_media_overrides_emit_css_without_row_collision() {
        let plan = contract::compile(
            r#"component App
  view
    column
      box width=100 height=40 transform="skewX(-3deg) scaleY(106%)" transform-origin="50% 0"
      box width=100 height=40 transform="skewX(3grad) scaleY(106%)"
      box width=100 height=40 transform="skewX(5deg) translateX(1in)"
      box width=100 height=40 transform="skewX(10deg)"
        @media (min-width: 600px)
          transform="skewX(-3deg)"
      box width=100 height=40 transform="skewX(10deg)"
        @media (min-width: 600px)
          transform="none"
"#,
        )
        .unwrap();
        let out = crate::emit::emit(&plan, false, false).unwrap();
        let awning = exact_kernel::svg::TransformList::parse("skewX(-3deg) scaleY(1.06)")
            .unwrap()
            .css();
        let grad = exact_kernel::svg::TransformList::parse("skewX(2.7deg) scaleY(1.06)")
            .unwrap()
            .css();
        let inch = exact_kernel::svg::TransformList::parse("skewX(5deg) translateX(96px)")
            .unwrap()
            .css();
        assert!(
            out.css.contains(&format!("transform:{awning};")),
            "missing awning transform ({awning}): {}",
            out.css
        );
        assert!(
            out.css.contains(&format!("transform:{grad};")),
            "missing grad transform ({grad}): {}",
            out.css
        );
        assert!(
            out.css.contains(&format!("transform:{inch};")),
            "missing 1in transform ({inch}): {}",
            out.css
        );
        assert!(
            out.css.contains("transform:skewX(10deg);"),
            "base transform should stay on transform row: {}",
            out.css
        );
        assert!(
            out.css
                .contains("@media (min-width:600px){#exact-root#exact-root [data-exact-media=\"1\"]{transform:skewX(-3deg);}}"),
            "missing @media skewX: {}",
            out.css
        );
        assert!(
            out.css
                .contains("@media (min-width:600px){#exact-root#exact-root [data-exact-media=\"2\"]{transform:none;}}"),
            "missing @media none: {}",
            out.css
        );
    }
}
