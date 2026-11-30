//! Rebuilding JavaScript source ownership across JavaScript-only replacements
//! that retain an embedded Rust data source (LLP 1030.007, amended 2026-11-30).

use super::{unavailable, Mixed};
use exact_plan::Plan;
use exact_runner::{DataError, DataSource};
use serde_json::Value as Json;
use std::collections::{BTreeMap, BTreeSet};

impl<J: DataSource, R: DataSource> Mixed<J, R> {
    pub(super) fn replacement_sources(
        &self,
        plan: &[u8],
        metadata: &Json,
    ) -> Result<BTreeMap<String, bool>, DataError> {
        if metadata["kind"] == "mixed" {
            return Ok(self.sources.clone());
        }
        let rust_owned: BTreeSet<&str> = self
            .sources
            .iter()
            .filter(|(_, &rust)| rust)
            .map(|(name, _)| name.as_str())
            .collect();
        if let Some(declared) = metadata.get("rustSources") {
            let declared = declared
                .as_array()
                .and_then(|rows| {
                    rows.iter()
                        .map(Json::as_str)
                        .collect::<Option<BTreeSet<_>>>()
                })
                .ok_or_else(|| unavailable("invalid replacement rustSources roster"))?;
            if declared != rust_owned {
                return Err(unavailable(
                    "JavaScript-only replacement cannot change Rust source ownership",
                ));
            }
        }
        let decoded = match Plan::decode(plan) {
            Ok(plan) => plan,
            Err(_) if metadata.get("plan").is_none() => return Ok(self.sources.clone()),
            Err(error) => return Err(unavailable(format!("replacement plan: {error:?}"))),
        };
        let mut sources: BTreeMap<String, bool> = rust_owned
            .iter()
            .map(|name| ((*name).to_owned(), true))
            .collect();
        for row in decoded.application_source_rows() {
            let name = decoded.str(row.name);
            if !rust_owned.contains(name) {
                sources.insert(name.to_owned(), false);
            }
        }
        Ok(sources)
    }
}
