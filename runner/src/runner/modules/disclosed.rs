//! What a bound implementation discloses of its own objects under the agent
//! (LLP 1133.008 D8 item 9): a camera's tracks and photos, a model's
//! sessions. A native implementation says them through its module's
//! `changed` ([`STATED`]), since the runner cannot ask a host synchronously
//! when `state.extensions` is read; each call's fields replace the ones of
//! the same name it said before. They are listed as the extension's
//! `implementation`, as the web runtime lists the object its
//! implementation's `state()` returns.

use super::super::{DataSource, Runner};
use super::Json;
use serde_json::json;
use std::collections::BTreeMap;

/// The prefix of a `changed` topic that is an implementation's disclosure:
/// `{"extension", "state": {…}}` after it.
pub(in crate::runner) const STATED: &str = "exact-state:";

/// Each extension's disclosed fields.
#[derive(Default)]
pub(in crate::runner) struct Disclosed {
    by: BTreeMap<String, serde_json::Map<String, Json>>,
}

/// One disclosure: an extension and the fields it names.
pub(in crate::runner) struct Disclosure {
    pub(in crate::runner) extension: String,
    pub(in crate::runner) fields: serde_json::Map<String, Json>,
}

impl Disclosure {
    /// The disclosure the control word `word` says, when it is a readable one.
    pub(in crate::runner) fn read(word: &str) -> Option<Self> {
        Self::parse(word.strip_prefix(STATED)?)
    }

    /// The disclosure `body` says, when it is readable.
    pub(in crate::runner) fn parse(body: &str) -> Option<Self> {
        let Json::Object(mut said) = serde_json::from_str(body).ok()? else {
            return None;
        };
        match (said.remove("extension")?, said.remove("state")?) {
            (Json::String(extension), Json::Object(fields)) => Some(Self { extension, fields }),
            _ => None,
        }
    }

    /// The control word that says it.
    pub(in crate::runner) fn word(&self) -> String {
        let said = json!({ "extension": self.extension, "state": self.fields });
        format!("{STATED}{said}")
    }
}

impl<D: DataSource> Runner<D> {
    /// A disclosure an implementation said: its fields kept.
    pub(super) fn disclosed_told_linked(&mut self, body: &str) {
        let Some(Disclosure { extension, fields }) = Disclosure::parse(body) else {
            self.log(format!("an implementation's state is unreadable: {body}"));
            return;
        };
        let disclosed = &mut self.extensions.disclosed;
        disclosed.by.entry(extension).or_default().extend(fields);
    }

    /// `extension`'s disclosed fields, if it said any.
    pub(in crate::runner) fn disclosed_json(&self, extension: &str) -> Option<Json> {
        (self.extensions.disclosed.by.get(extension)).map(|m| Json::Object(m.clone()))
    }

    /// The extensions that disclosed anything.
    pub(in crate::runner) fn disclosed_extensions(&self) -> Vec<String> {
        self.extensions.disclosed.by.keys().cloned().collect()
    }
}
