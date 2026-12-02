//! The build's node table (`.gen/nodes.json`, written by `host/web-js`
//! `node_table.rs`): what the JavaScript runtime gives each plan node's
//! element when it builds it. A document written with it carries the same
//! class and marks, so adopting it writes neither (LLP 1048.000 D6).

use super::NodeTables;
use exact_plan::Plan;
use std::collections::HashMap;

/// One plan node's element as the runtime builds it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NodeMarks {
    /// Its static class `c<n>`; 0 for none.
    pub class: u32,
    /// Its static `data-` attributes.
    pub attrs: Vec<(String, String)>,
}

/// A plan's node structure as a short text: each node's type, parent, arm
/// and order. A node table names nodes by their index, so it is another
/// plan's when this differs.
pub fn plan_shape(plan: &Plan) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    let mut put = |value: u32| {
        for byte in value.to_le_bytes() {
            hash = (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3);
        }
    };
    put(plan.nodes.len() as u32);
    for node in plan.nodes.iter() {
        put(u32::from(node.node_type));
        put(node.parent.map_or(u32::MAX, |parent| parent.0));
        put(node.arm.map_or(u32::MAX, |arm| arm.0));
        put(node.order);
    }
    format!("{hash:016x}")
}

impl NodeTables {
    /// The table `.gen/nodes.json` holds, without its media asset hashes;
    /// `None` when the text is not one.
    pub fn parse(json: &[u8]) -> Option<NodeTables> {
        let table: serde_json::Value = serde_json::from_slice(json).ok()?;
        let media = table
            .get("media")?
            .as_object()?
            .iter()
            .map(|(node, id)| Some((node.parse().ok()?, usize::try_from(id.as_u64()?).ok()?)))
            .collect::<Option<HashMap<u32, usize>>>()?;
        let nodes = table
            .get("nodes")?
            .as_object()?
            .iter()
            .map(|(node, marks)| {
                let attrs = marks
                    .get("attrs")?
                    .as_array()?
                    .iter()
                    .map(|pair| {
                        Some((pair.get(0)?.as_str()?.into(), pair.get(1)?.as_str()?.into()))
                    })
                    .collect::<Option<Vec<(String, String)>>>()?;
                let class = u32::try_from(marks.get("class")?.as_u64()?).ok()?;
                Some((node.parse().ok()?, NodeMarks { class, attrs }))
            })
            .collect::<Option<HashMap<u32, NodeMarks>>>()?;
        Some(NodeTables {
            media,
            nodes,
            sites: table.get("sites")?.as_bool()?,
            plan: table.get("plan")?.as_str()?.into(),
            media_assets: HashMap::new(),
        })
    }

    /// Whether the table was built from `plan`. One that puts nothing on an
    /// element is any plan's.
    pub fn of(&self, plan: &Plan) -> bool {
        let nothing = self.nodes.is_empty() && self.media.is_empty() && !self.sites;
        nothing || self.plan == plan_shape(plan)
    }

    /// Adds to `attrs`, the attributes of the element written for plan
    /// node `site`, the class and marks the runtime gives that element
    /// and the document did not write. An authored `class` stays the
    /// element's only one, as the runtime leaves it.
    pub fn mark(&self, site: u32, attrs: &mut Vec<(String, Option<String>)>) {
        let has =
            |attrs: &[(String, Option<String>)], name: &str| attrs.iter().any(|(n, _)| n == name);
        // A development build's elements name their plan node (LLP 1012.001.000 D6).
        if self.sites {
            attrs.push(("data-site".into(), Some(site.to_string())));
        }
        let Some(marks) = self.nodes.get(&site) else {
            return;
        };
        if marks.class != 0 && !has(attrs, "class") {
            attrs.push(("class".into(), Some(format!("c{}", marks.class))));
        }
        for (name, value) in &marks.attrs {
            if !has(attrs, name) {
                attrs.push((name.clone(), Some(value.clone())));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_table_parses_and_marks_what_the_document_left_out() {
        let table = NodeTables::parse(
            br#"{"plan":"00","sites":true,"media":{"4":2},"nodes":{"4":{"class":7,"attrs":[["data-exact-f","2050"],["data-testid","built"]]}}}"#,
        )
        .unwrap();
        assert_eq!(table.media.get(&4), Some(&2));
        let mut attrs = vec![("data-testid".into(), Some("live".into()))];
        table.mark(4, &mut attrs);
        let text = |attrs: &[(String, Option<String>)]| {
            attrs
                .iter()
                .map(|(name, value)| format!("{name}={}", value.as_deref().unwrap_or("")))
                .collect::<Vec<_>>()
                .join(" ")
        };
        assert_eq!(
            text(&attrs),
            "data-testid=live data-site=4 class=c7 data-exact-f=2050"
        );
        // An authored class is the element's own, and a node the table lacks gets only its site.
        let mut authored = vec![("class".into(), Some("mine".into()))];
        table.mark(4, &mut authored);
        assert_eq!(
            text(&authored),
            "class=mine data-site=4 data-exact-f=2050 data-testid=built"
        );
        let mut other = Vec::new();
        table.mark(5, &mut other);
        assert_eq!(text(&other), "data-site=5");
        assert!(NodeTables::parse(br#"{"media":{}}"#).is_none());
    }
}
