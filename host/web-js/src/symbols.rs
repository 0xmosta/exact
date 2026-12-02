//! The symbol tables symbols.js draws a bound source from (LLP 1011; LLP
//! 1121 D10): each entry `name: [path, flags]` (bit 0 = filled, bit 1 = mirror
//! in RTL), and an icon's `[path, flags, viewBox, file]` (a path drawn, or a
//! file the page shows), with a fifth `1` for an icon filled even-odd (stage 14 C2).

use exact_plan::Plan;

/// One entry, as JavaScript; an even-odd icon's carries a fifth `1`.
fn entry(
    name: &str,
    path: &str,
    filled: bool,
    mirror: bool,
    view_box: &str,
    file: &str,
    even_odd: bool,
) -> String {
    let j = |s: &str| serde_json::to_string(s).unwrap();
    let flags = u8::from(filled) | (u8::from(mirror) << 1);
    match (view_box, file) {
        ("", "") => format!("{}:[{},{}]", j(name), j(path), flags),
        _ => format!(
            "{}:[{},{},{},{}{}]",
            j(name),
            j(path),
            flags,
            j(view_box),
            j(file),
            if even_odd { ",1" } else { "" }
        ),
    }
}

/// A role's entries: by its name, and (`sf`) by its Apple name as an SF
/// Symbol, which draws the role where no SF Symbol is.
fn role(name: &str, sf: bool) -> Vec<String> {
    let Some((apple, path, filled, mirror)) = exact_kernel::generated::symbol(name) else {
        return Vec::new();
    };
    let mut out = vec![entry(name, path, filled, mirror, "", "", false)];
    if sf && !apple.is_empty() {
        out.push(entry(
            &format!("sf/{apple}"),
            path,
            filled,
            mirror,
            "",
            "",
            false,
        ));
    }
    out
}

/// The plan's table: its icon tokens, by name and by SF Symbol (those come
/// first, as an icon's `sf` does before a role's Apple name), and, when a
/// source is bound, each role the plan's strings name.
pub(crate) fn table(plan: &Plan, bound: bool) -> String {
    let s = |id: u32| plan.strings.get(id as usize).unwrap_or("");
    let mut out: Vec<String> = Vec::new();
    for i in &plan.icons {
        // The row through its one reader, which strips an even-odd icon's
        // marker into its rule (stage 14 C2); a row it can't read is no entry.
        let Some(icon) = exact_runner::icon_of(plan, i) else {
            continue;
        };
        let (path, file) = match icon.path {
            "" => ("", icon.svg),
            path => (path, ""),
        };
        out.push(entry(
            s(i.name.0),
            path,
            true,
            false,
            icon.view_box,
            file,
            icon.even_odd,
        ));
        if !icon.sf.is_empty() {
            out.push(entry(
                &format!("sf/{}", icon.sf),
                path,
                true,
                false,
                icon.view_box,
                file,
                icon.even_odd,
            ));
        }
    }
    if bound {
        for text in &plan.strings {
            out.extend(role(text.strip_prefix("symbol:").unwrap_or(text), false));
        }
    }
    let mut seen = std::collections::BTreeSet::new();
    out.retain(|e| seen.insert(e.split(':').next().unwrap_or("").to_string()));
    format!("{{{}}}", out.join(","))
}

/// What the plan's images ask of symbols.js (rows.rs `image_piece`).
#[derive(Default)]
pub(crate) struct Use {
    /// An image has a symbol, a tint, a bound source or an `app:/` file.
    any: bool,
    /// An image's source is bound: its roles are then the plan's strings.
    bound: bool,
    /// An image needs the module before its source can change.
    start: bool,
}

impl Use {
    /// An image's piece: whether its source is bound, and whether it needs
    /// the module from the start.
    pub(crate) fn image(&mut self, piece: Option<(bool, bool)>) {
        if let Some((bound, start)) = piece {
            self.any = true;
            self.bound |= bound;
            self.start |= start;
        }
    }

    /// The module the app imports and its call in the app's body. A plan
    /// with a symbol, an `app:/` file or a tinted picture, or one whose
    /// strings or icon tokens can name a symbol or a file, links symbols.js.
    /// Any other only binds sources that data alone can make one, and links
    /// image-source.js, which loads symbols.js when data first does.
    pub(crate) fn link(&self, plan: &Plan) -> Option<(&'static str, String)> {
        let named = plan.icons.iter().next().is_some()
            || plan
                .strings
                .iter()
                .any(|s| s.starts_with("symbol:") || s.starts_with("app:/"));
        match (self.any, self.start || named) {
            (false, _) => None,
            (true, true) => Some((
                "import{symbols as $symbols}from\"./symbols.js\";",
                format!("$symbols({});", table(plan, self.bound)),
            )),
            (true, false) => Some((
                "import{sources as $sources}from\"./image-source.js\";",
                "$sources();".into(),
            )),
        }
    }
}

/// Every role, which symbols.js loads when a bound source names one the
/// plan's strings don't (`symbol-roles.js`).
pub(crate) fn every() -> String {
    let roles: Vec<String> = exact_kernel::generated::SYMBOL_ROLES
        .iter()
        .flat_map(|r| role(r, true))
        .collect();
    format!("export default {{{}}};", roles.join(","))
}

pub(crate) fn path_in_source(attrs: &mut Vec<(String, String)>) {
    if attrs
        .iter()
        .any(|(k, v)| k == "data-symbol-source" && v.starts_with("symbol:icon|"))
    {
        attrs.retain(|(k, _)| k != "data-symbol-path");
    }
}

#[cfg(test)]
mod tests {
    use super::table;

    /// Stage 14 C2: an even-odd icon's row is read through
    /// `exact_kernel::Icon`: its entry's path without the marker and a fifth
    /// `1`; a nonzero icon's entry is as before; a row with a rule no reader
    /// knows is no entry.
    #[test]
    fn an_even_odd_icons_entry_carries_its_rule() {
        let mut b = exact_plan::builder::PlanBuilder::new(0, 0);
        b.icon(
            "icon.ring",
            "ring",
            "0 0 24 24",
            "evenodd:M2 2H22V22H2Z M8 8H16V16H8Z",
            "icons/ring.svg",
        );
        b.icon("icon.sq", "", "0 0 24 24", "M2 2H22V22H2Z", "icons/sq.svg");
        b.icon(
            "icon.odd",
            "",
            "0 0 24 24",
            "winding:M0 0h1Z",
            "icons/odd.svg",
        );
        let t = table(&b.finish().unwrap(), false);
        assert!(
            t.contains(r#""icon.ring":["M2 2H22V22H2Z M8 8H16V16H8Z",1,"0 0 24 24","",1]"#),
            "{t}"
        );
        assert!(
            t.contains(r#""sf/ring":["M2 2H22V22H2Z M8 8H16V16H8Z",1,"0 0 24 24","",1]"#),
            "{t}"
        );
        assert!(
            t.contains(r#""icon.sq":["M2 2H22V22H2Z",1,"0 0 24 24",""]"#),
            "{t}"
        );
        assert!(!t.contains("icon.odd") && !t.contains("evenodd:"), "{t}");
    }

    /// Which module a plan links for its images: symbols.js where an image
    /// needs it from the start or the plan can name a symbol or a file,
    /// image-source.js where only data can, and neither without a piece.
    #[test]
    fn a_plan_links_symbols_from_the_start_only_where_it_can_name_one() {
        const HEAD: &str =
            "component App\n  state s = \"a\"\n  state on = false\n  view\n    column\n";
        const SOURCE: &str = "(on ? `assets/${s}.png` : \"assets/a.png\")";
        let linked = |node: &str| {
            let plan = contract::compile(&format!("{HEAD}      {node}\n")).unwrap();
            let js = crate::emit::emit(&plan, false, false).unwrap().js;
            (
                js.contains("from\"./symbols.js\";") && js.contains("$symbols({"),
                js.contains("from\"./image-source.js\";") && js.contains("$sources();"),
            )
        };
        for (node, expected) in [
            ("image \"assets/a.png\" width=16 height=16".into(), (false, false)),
            (format!("image {SOURCE} width=16 height=16"), (false, true)),
            // The plan names a symbol, which the source may be when the page starts.
            ("image (on ? \"symbol:share\" : \"assets/a.png\") width=16 height=16".into(), (true, false)),
            (format!("image {SOURCE} width=16 height=16 alt=(on ? \"app:/data/a.png\" : \"\")"), (true, false)),
            // A bound source on a picture with a tint is a template from its first raster.
            (format!("image {SOURCE} width=16 height=16 -exact-tint-color=\"#FF0000\""), (true, false)),
            (format!("image {SOURCE} width=16 height=16 -exact-tint-color=(on ? \"#FF0000\" : \"#00FF00\")"), (true, false)),
            ("image \"assets/a.png\" width=16 height=16 -exact-tint-color=\"#FF0000\"".into(), (true, false)),
            ("image \"symbol:share\" width=16 height=16".into(), (true, false)),
        ] {
            assert_eq!(linked(&node), expected, "{node}");
        }
    }

    #[test]
    fn symbol_tables_encode_mirror_bit_for_directional_web_roles() {
        let all = super::every();
        let back = exact_kernel::generated::symbol("back").unwrap();
        let send = exact_kernel::generated::symbol("send").unwrap();
        let star_fill = exact_kernel::generated::symbol("star-fill").unwrap();
        assert!(all.contains(&format!("\"back\":[{:?},2]", back.1)), "{all}");
        assert!(
            all.contains(&format!("\"sf/chevron.backward\":[{:?},2]", back.1)),
            "{all}"
        );
        assert!(all.contains(&format!("\"send\":[{:?},0]", send.1)), "{all}");
        assert!(
            all.contains(&format!("\"star-fill\":[{:?},1]", star_fill.1)),
            "{all}"
        );
    }
}
