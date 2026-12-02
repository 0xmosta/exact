//! The build's node table (`.gen/nodes.json`): what the runtime gives each plan node's element when it builds it, for
//! a renderer that writes the element without running the runtime (`host/render`, through `exact_web::document`
//! `NodeTables`). Its served element then has the class and marks adoption would have written (LLP 1048.000 D6).

use exact_plan::Plan;
use std::collections::BTreeMap;

#[derive(Default)]
pub(crate) struct Table(BTreeMap<u32, serde_json::Value>);

impl Table {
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
    /// node. `plan` is the plan it was built from, which a reader checks against its own.
    pub(crate) fn json(&self, plan: &Plan, media: &BTreeMap<u32, usize>, sites: bool) -> String {
        serde_json::json!({
            "plan": exact_web::document::plan_shape(plan),
            "sites": sites,
            "media": media,
            "nodes": self.0,
        })
        .to_string()
    }
}

#[cfg(test)]
mod tests {
    /// A node's entry holds what `h` gives its element: the class of its static rows and its `data-` attributes, the
    /// safe-area mark of those rows and the look set among them; a development build says its elements name their
    /// nodes; a node with neither a class nor a mark has no entry.
    #[test]
    fn the_table_holds_each_nodes_class_and_marks() {
        let plan = contract::compile(
            "component App\n  action go\n  view\n    column overflow-y=\"auto\" height=300 press=go testId=\"scroller\"\n      :hover\n        opacity = 0.5\n      text \"x\"\n",
        )
        .unwrap();
        let out = crate::emit::emit(&plan, false, false).unwrap();
        let table: serde_json::Value = serde_json::from_str(&out.nodes).unwrap();
        assert_eq!(table["plan"], exact_web::document::plan_shape(&plan));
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
        assert_eq!(attr("data-exact-safe-area"), Some("scroller"), "{column}");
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
}
