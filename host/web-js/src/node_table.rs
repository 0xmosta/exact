//! The build's node table (`.gen/nodes.json`): what the runtime gives each plan node's element when it builds it, for
//! a renderer that writes the element without running the runtime (`host/render`, through `exact_web::document`
//! `NodeTables`). Its served element then has the class and marks adoption would have written (LLP 1048.000 D6).

use exact_plan::Plan;
use std::collections::BTreeMap;

#[derive(Default)]
pub(crate) struct Table(
    BTreeMap<u32, serde_json::Value>,
    BTreeMap<u32, Vec<(u16, String)>>,
);

impl Table {
    /// Node `node`'s runtime writes `name` beside its bound style row `row`: a mark, or the property a bound font
    /// size keeps a text style's fill in. In the order the runtime's bindings run.
    pub(crate) fn bind(&mut self, node: u32, row: u16, name: &str) {
        let bound = self.1.entry(node).or_default();
        if !bound.iter().any(|(r, n)| *r == row && n == name) {
            bound.push((row, name.into()));
        }
    }

    /// Node `node`'s static class (`"0"` for none) and the `data-` attributes of its element.
    pub(crate) fn record(&mut self, node: u32, class: &str, attrs: &[(String, String)]) {
        let marks: Vec<_> = attrs
            .iter()
            .filter(|(name, _)| name.starts_with("data-"))
            .collect();
        let class: u32 = class.parse().unwrap_or(0);
        if class != 0 || !marks.is_empty() {
            self.0
                .insert(node, serde_json::json!({ "class": class, "attrs": marks }));
        }
    }

    /// The table with each node's `data-exact-media` id; `sites` says a development build's elements name their plan
    /// node. `plan` is the plan it was built from, which a reader checks against its own, and `unnamed` that plan
    /// without the app it names, which a reader whose plan names none checks.
    pub(crate) fn json(&self, plan: &Plan, media: &BTreeMap<u32, usize>, sites: bool) -> String {
        let mut nodes = self.0.clone();
        for (node, bound) in &self.1 {
            nodes
                .entry(*node)
                .or_insert_with(|| serde_json::json!({ "class": 0, "attrs": [] }))["bound"] =
                serde_json::json!(bound);
        }
        let mut table = serde_json::json!({
            "plan": exact_web::document::plan_digest(plan),
            "sites": sites,
            "media": media,
            "nodes": nodes,
        });
        if let Some(unnamed) = exact_web::document::unnamed_digest(plan) {
            table["unnamed"] = unnamed.into();
        }
        table.to_string()
    }
}

#[cfg(test)]
mod tests {
    /// A node's entry holds what `h` gives its element: the class of its static rows and its `data-` attributes, the
    /// look set among them; a development build says its elements name their nodes; a node with neither a class nor a
    /// mark has no entry.
    #[test]
    fn the_table_holds_each_nodes_class_and_marks() {
        let plan = contract::compile(
            "component App\n  action go\n  view\n    column overflow-y=\"auto\" height=300 press=go testId=\"scroller\"\n      :hover\n        opacity = 0.5\n      text \"x\"\n",
        )
        .unwrap();
        let out = crate::emit::emit(&plan, false, false).unwrap();
        let table: serde_json::Value = serde_json::from_str(&out.nodes).unwrap();
        assert_eq!(table["plan"], exact_web::document::plan_digest(&plan));
        assert_eq!(table["sites"], false);
        let column = &table["nodes"]["0"];
        let class = column["class"].as_u64().unwrap();
        assert!(out.css.contains(&format!(".c{class}{{")), "{}", out.css);
        let attrs = column["attrs"].as_array().unwrap();
        let attr = |name: &str| {
            attrs
                .iter()
                .find(|pair| pair[0] == name)
                .map(|pair| pair[1].as_str().unwrap())
        };
        assert_eq!(attr("data-exact-looks"), Some("1"), "{column}");
        assert_eq!(attr("data-testid"), Some("scroller"), "{column}");
        assert!(
            attr("tabindex").is_none(),
            "only `data-` attributes: {column}"
        );
        let dev = crate::emit::emit(&plan, true, false).unwrap();
        let dev: serde_json::Value = serde_json::from_str(&dev.nodes).unwrap();
        assert_eq!(dev["sites"], true, "{dev}");
    }

    /// The render host's element carries what the runtime writes beside a bound row, so adopting it writes none:
    /// the mark of a declared row, the sizing mark of an image once for its two bound rows, and the property a
    /// bound font size keeps its text style's fill in while the filled row is bound as well. A row that holds
    /// nothing brings no mark.
    #[test]
    fn a_served_element_carries_what_the_runtime_writes_beside_its_bound_rows() {
        let plan = contract::compile(
            "component App\n  state size = \"-exact-title1\"\n  state lead = 2\n  state edge = 1\n  state ar = 2\n  state on = false\n  view\n    column\n      text \"a\" font-size=size line-height=lead\n      column border-top-width=edge border-top-style=\"solid\" border-bottom-width=(on ? 1 : none)\n        text \"c\"\n      image \"assets/x.png\" width=32 aspect-ratio=ar flex-grow=ar\n",
        )
        .unwrap();
        let out = crate::emit::emit(&plan, false, false).unwrap();
        let tables = exact_web::document::NodeTables::parse(out.nodes.as_bytes()).unwrap();
        exact_web::link(exact_web_capabilities::ALL);
        let (host, _) = exact_web::Host::boot(&plan.encode(), (), Default::default(), "/").unwrap();
        let root = exact_web::document::project_for_js_with(host.runner(), Some(&tables))
            .unwrap()
            .root;
        for (written, times) in [
            ("--exact-style-line-height:var(--exact-said-line-height,", 1),
            (" data-exact-top-width ", 1),
            (" data-symbol-sized ", 1),
            ("data-exact-bottom-width", 0),
        ] {
            assert_eq!(root.matches(written).count(), times, "{written}: {root}");
        }
        // Without the table the document has none of them, as the wasm runtime's has not.
        let bare = host.document().unwrap().root;
        assert!(
            !bare.contains("--exact-style-") && !bare.contains("data-exact-top-width"),
            "{bare}"
        );
    }

    /// An SVG element's bound `id` is served as the runtime writes it, its value, and a paint or an `href` that
    /// names it as its author wrote it. A literal `id` stays the element's own, and a reference to it that one.
    #[test]
    fn a_served_svg_element_has_its_bound_id_and_a_reference_names_it() {
        let plan = contract::compile(
            "component App\n  state gid = \"shade\"\n  view\n    svg viewBox=\"0 0 24 24\"\n      defs\n        linearGradient id=gid\n          stop offset=0 stop-color=\"#000000\"\n        linearGradient id=\"again\" href=\"#shade\"\n      path d=\"M0 0H24V24H0Z\" fill=\"url(#shade)\"\n      path d=\"M0 0H24V24H0Z\" fill=\"url(#again)\"\n",
        )
        .unwrap();
        let out = crate::emit::emit(&plan, false, false).unwrap();
        let tables = exact_web::document::NodeTables::parse(out.nodes.as_bytes()).unwrap();
        exact_web::link(exact_web_capabilities::ALL);
        let (host, _) = exact_web::Host::boot(&plan.encode(), (), Default::default(), "/").unwrap();
        let root = exact_web::document::project_for_js_with(host.runner(), Some(&tables))
            .unwrap()
            .root;
        let again = root.split(" data-exact-id=\"again\"").next().unwrap();
        let again = &again[again.rfind(" id=\"").unwrap() + 5..again.len() - 1];
        assert!(again.starts_with('x'), "{root}");
        for written in [" id=\"shade\"", " href=\"#shade\"", "fill:url(#shade)"] {
            assert_eq!(root.matches(written).count(), 1, "{written}: {root}");
        }
        assert!(root.contains(&format!("fill:url(#{again})")), "{root}");
        // The wasm runtime's document names every element by its DOM id.
        let bare = host.document().unwrap().root;
        assert!(
            !bare.contains("shade") && bare.contains("fill:url(#x"),
            "{bare}"
        );
    }

    /// A table is its plan's alone. An edit that only styles a node keeps every node where it was and numbers the
    /// classes anew, so the table from before it would put another element's class on each: it is not the edited
    /// plan's, nor is a table that marks nothing. A plan read back from its bytes, as a render host has it, is the
    /// same plan.
    #[test]
    fn a_table_from_before_a_style_edit_is_not_the_edited_plans() {
        let source = "component App\n  view\n    column\n      text \"a\"\n      text \"b\" color=\"#aa0000\"\n";
        let plan = contract::compile(source).unwrap();
        let edited =
            contract::compile(&source.replace("\"a\"", "\"a\" color=\"#0000aa\"")).unwrap();
        let table = |plan: &exact_plan::Plan| crate::emit::emit(plan, false, false).unwrap().nodes;
        let class = |nodes: &str| {
            serde_json::from_str::<serde_json::Value>(nodes).unwrap()["nodes"]["2"]["class"].clone()
        };
        assert_ne!(class(&table(&plan)), class(&table(&edited)));
        let before = exact_web::document::NodeTables::parse(table(&plan).as_bytes()).unwrap();
        assert!(before.of(&plan));
        assert!(before.of(&exact_plan::Plan::decode(&plan.encode()).unwrap()));
        assert!(!before.of(&edited));
        let nothing = br#"{"plan":"","sites":false,"media":{},"nodes":{}}"#;
        assert!(!exact_web::document::NodeTables::parse(nothing)
            .unwrap()
            .of(&plan));
    }

    /// A bake writes the answers its sources settled on into the plan's resource rows, and marks a row whose source
    /// read the store a reader (`set_resource_reader`; the test marks one). The compiler reads them only for the
    /// page's script (a resource's first value, the Markdown it prepares, a reader's constructor), never for a
    /// class or a mark, so the table of the plan before the bake is the baked plan's, byte for byte.
    #[test]
    fn a_table_is_also_its_plans_with_a_bakes_answers() {
        use exact_plan::Value;
        struct Hello;
        impl exact_runner::DataSource for Hello {
            fn query(&mut self, _: &str, _: &[Value]) -> Result<Value, exact_runner::DataError> {
                Ok(Value::Record(vec![Value::str("**Hello**")].into()))
            }
        }
        let plan = contract::compile(
            "shape Greeting\n  text: string\n\ncomponent App\n  resource greeting = hello() as shape Greeting else empty()\n  view\n    column padding=8\n      text greeting.text color=\"#aa0000\"\n      text greeting.text markup=\"markdown\" testId=\"body\"\n",
        )
        .unwrap();
        let mut baked = contract::bake(plan.clone(), Hello).unwrap();
        assert!(baked.resources.iter().any(|row| row.initial.len > 0));
        baked.resources[0].reader = true;
        let out = |plan: &exact_plan::Plan| crate::emit::emit(plan, false, false).unwrap();
        for answered in ["Hello", "$reader("] {
            assert!(out(&baked).js.contains(answered) && !out(&plan).js.contains(answered));
        }
        assert_eq!(out(&baked).nodes, out(&plan).nodes);
        let table = exact_web::document::NodeTables::parse(out(&plan).nodes.as_bytes()).unwrap();
        assert!(table.of(&baked));
    }

    /// An app with no `app.json` compiles to a plan that names no app, which is the plan a web build makes its table
    /// from. A bake names it after its data source (`contract::bake`): here the manifest's derived id, as
    /// `exact-js-bake` passes it. The table is the baked plan's as well, and another source's plan is still not.
    /// A build may also take the baked plan (`build.mjs --plan`), and its table is the unnamed plan's.
    #[test]
    fn a_table_is_also_its_plans_with_the_name_a_bake_gives_an_unnamed_app() {
        use exact_plan::Value;
        struct Named(String);
        impl exact_runner::DataSource for Named {
            fn app_id(&self) -> &str {
                &self.0
            }
            fn query(&mut self, _: &str, _: &[Value]) -> Result<Value, exact_runner::DataError> {
                Ok(Value::str(""))
            }
        }
        let dir = std::env::temp_dir().join(format!("exact-web-js-unnamed-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let compiled = |source: &str| {
            std::fs::write(dir.join("app.contract"), source).unwrap();
            contract::compile_path_all(&dir.join("app.contract"), false)
                .unwrap()
                .0
        };
        let plan = compiled("component App\n  view\n    column padding=8\n      text \"a\"\n");
        let other = compiled("component App\n  view\n    column padding=9\n      text \"a\"\n");
        let id = contract::Manifest::read(&dir).unwrap().id;
        std::fs::remove_dir_all(&dir).unwrap();
        let baked = contract::bake(plan.clone(), Named(id.clone())).unwrap();
        assert!(plan.app_id.is_empty() && !id.is_empty() && baked.app_id == id);
        let nodes = crate::emit::emit(&plan, false, false).unwrap().nodes;
        let table = exact_web::document::NodeTables::parse(nodes.as_bytes()).unwrap();
        assert!(table.of(&baked));
        let other = contract::bake(other, Named(id)).unwrap();
        assert!(!table.of(&other));
        // And a table made from the baked plan is the unnamed plan's, and not another source's.
        let nodes = |plan| crate::emit::emit(plan, false, false).unwrap().nodes;
        let table = |plan| exact_web::document::NodeTables::parse(nodes(plan).as_bytes()).unwrap();
        assert!(table(&baked).of(&plan));
        assert!(!table(&other).of(&plan));
    }
}
