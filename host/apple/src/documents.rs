//! The documents a person chose, as the Swift host asks for them (@ref LLP
//! 1069.010 D1; LLP 1069.010.000 D3–D6): minted for the session that asks,
//! and, for an app granted `doc.keep`, kept across launches in a set beside
//! its `app:/` roots (`kept-documents.json`), never inside them. Under the
//! agent that is the drive's scratch store, and a drive with none keeps
//! nothing.
//!
//! The Swift host makes and resolves the security-scoped bookmarks and
//! reads `NSDocumentController`'s recents, the list that decides what stays
//! kept (D6); what a bookmark found is checked here against the object
//! recorded ([`kept::restore`]).

use exact_data::documents::{self, kept};
use exact_runner::json::{error, field_num, field_str, quote};
use serde_json::Value;
use std::path::PathBuf;
use std::sync::Arc;

/// The calls [`answer`] answers.
const OPS: [&str; 9] = [
    "openDocument",
    "documentPermission",
    "documentFolder",
    "mintDocument",
    "forgetDocuments",
    "keptDocuments",
    "keptResolved",
    "keepDocument",
    "keptRecents",
];

/// Whether an app keeps the documents a person chooses (D7): on a Mac; iOS
/// keeps nothing until an iOS document app asks (the LLP's Rulings).
pub(crate) fn keeps(grants: &str) -> bool {
    cfg!(target_os = "macos") && grants.lines().any(|line| line.trim() == "doc.keep")
}

/// Where `app_id` keeps its set: beside its `app:/` roots, or a drive's
/// scratch store's; `None` where it has none.
fn store_file(app_id: &str) -> Option<PathBuf> {
    let ([data, ..], _) = crate::picker::app_dirs(app_id).ok().flatten()?;
    Some(data.parent()?.join("kept-documents.json"))
}

/// The session's document calls, `owner` its number:
///
/// - `openDocument` (`{"path"}`: a host route — Finder, the command line,
///   ⌘O, Open Recent, a path typed into `open-file`) answers `{"path":
///   "doc:/…"}` for an app granted `fs.read doc:/`, and the path unchanged
///   for one that reads its files itself; `mintDocument` (`{"path"}`: what
///   a picker returned, exactly) answers `{"doc"}`; `forgetDocuments` drops
///   every handle the session minted that its app does not keep.
/// - `documentPermission` (`{"path"}`): `{"granted": true}` when the path
///   resolves for the session, what a native host answers to
///   `requestPermission` (LLP 1069.010.000 D7). `documentFolder`
///   (`{"path"}`): `{"folder": "/…"}`, where a picker's `startIn` opens
///   (LLP 1173 D2), or `{}` when the session holds no such document.
/// - `keptDocuments`, as the session's data activates: `{"keep": false}`
///   for an app that keeps nothing; else the records this launch has yet to
///   find (`restore`: `n`, `bookmark`, `device`, `inode`), which the host
///   resolves and answers with `keptResolved` (`found`: `n`, `path`, a
///   refreshed `bookmark`; `recent`: the paths the platform's list holds).
/// - `keepDocument` (`{"path", "bookmark", "recent"}`): what the person
///   chose, kept; `{"doc"}` names it. `keptRecents` (`{"recent"}`): the
///   platform's list changed.
///
/// `None` for any other call.
pub fn answer<D: exact_runner::DataSource>(
    op: Option<&str>,
    request: &str,
    runner: &exact_runner::Runner<D>,
) -> Option<String> {
    let op = op.filter(|op| OPS.contains(op))?;
    Some(documents(
        op,
        request,
        runner.data_ref(),
        &runner.native_slot(),
        runner.covers("fs.read", "doc:/"),
    ))
}

fn documents<D: exact_runner::DataSource>(
    op: &str,
    request: &str,
    data: &D,
    native: &exact_runner::Native,
    reads_documents: bool,
) -> String {
    let owner = field_num(request, "owner").unwrap_or(0.0) as u64;
    let path = field_str(request, "path").unwrap_or_default();
    let reply = |key: &str, value: &str| {
        let mut s = format!("{{\"{key}\":");
        quote(value, &mut s);
        s.push('}');
        s
    };
    // Read the kept set before the session mints anything, so no `<n>` is
    // one an earlier launch gave (D4).
    if keeps(data.grants()) && op != "forgetDocuments" {
        if let Some(file) = store_file(data.app_id()) {
            kept::open(owner, &crate::install_id(data.app_id()), &file);
        }
    }
    let fields: Value = serde_json::from_str(request).unwrap_or(Value::Null);
    let recent = || -> Vec<PathBuf> {
        fields["recent"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(PathBuf::from)
            .collect()
    };
    match op {
        "forgetDocuments" => {
            kept::end(owner);
            documents::forget(owner);
            "{}".into()
        }
        "openDocument" if !reads_documents => reply("path", &path),
        "openDocument" => match documents::open_route(&path, owner) {
            Some(doc) => reply("path", &doc),
            None => reply("path", &path),
        },
        "documentPermission" => {
            serde_json::json!({ "granted": documents::resolve(&path, owner).is_ok() }).to_string()
        }
        "documentFolder" => match documents::folder(&path, owner) {
            Some(folder) => reply("folder", &folder.to_string_lossy()),
            None => "{}".into(),
        },
        "mintDocument" => match documents::mint(std::path::Path::new(&path), owner) {
            Some(doc) => reply("doc", &doc),
            None => error(&format!("{path} is not a file or folder")),
        },
        "keptDocuments" if kept::list(owner).is_none() => "{\"keep\":false}".into(),
        "keptDocuments" => {
            let native = native.clone();
            kept::listen(
                owner,
                Some(Arc::new(move || native.changed(kept::LIST_TOPIC))),
            );
            let restore: Vec<Value> = kept::to_restore(owner)
                .into_iter()
                .map(|r| {
                    serde_json::json!({
                        "n": r.n, "bookmark": r.bookmark,
                        "device": r.identity.device, "inode": r.identity.inode,
                    })
                })
                .collect();
            serde_json::json!({ "keep": true, "restore": restore }).to_string()
        }
        "keptResolved" => {
            let found: Vec<(u64, PathBuf, Option<String>)> = fields["found"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|f| {
                    Some((
                        f["n"].as_u64()?,
                        PathBuf::from(f["path"].as_str()?),
                        f["bookmark"].as_str().map(str::to_owned),
                    ))
                })
                .collect();
            // What the list no longer holds is never restored (D6).
            kept::held(owner, &recent());
            kept::restore(owner, &found);
            "{}".into()
        }
        // What the panels and Finder grant on a Mac is reading and writing.
        "keepDocument" => {
            let bookmark = field_str(request, "bookmark").unwrap_or_default();
            let doc = kept::keep(owner, std::path::Path::new(&path), &bookmark, "readwrite");
            kept::held(owner, &recent());
            doc.map_or_else(|| "{}".into(), |doc| reply("doc", &doc))
        }
        _ => {
            kept::held(owner, &recent());
            "{}".into()
        }
    }
}

/// Populate each dropped or pasted document's size and folder flag for `owner`.
pub(crate) fn size_event(event: &mut exact_runner::Event, owner: u64) {
    debug_assert!(!matches!(event, exact_runner::Event::Act(_)));
    let files = match event {
        exact_runner::Event::Drop(drop) => &mut drop.files,
        exact_runner::Event::Clipboard(exact_plan::EventKind::Paste, _, files) => files,
        _ => return,
    };
    for file in files {
        if let Ok(sized) = documents::size(&file.path, owner) {
            file.apply_document_size(sized.bytes, sized.folder);
        }
    }
}

/// The Swift host's hook for a document the app forgot (`forgetDocument`):
/// it takes the object off `NSDocumentController`'s recents.
pub fn on_forgotten(forgotten: extern "C" fn(u64, u64)) {
    kept::on_forgotten(Arc::new(move |identity, _| {
        forgotten(identity.device, identity.inode)
    }));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::abi::{Hooks, Registry};
    use exact_plan::{EventKind, Value};
    use exact_runner::Event;

    struct TempDir(PathBuf);
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn dropped_and_pasted_handles_carry_disk_sizes_and_keep_contract_record() {
        let dir = TempDir(
            std::env::temp_dir().join(format!("exact-apple-docs-size-{}", std::process::id())),
        );
        let _ = std::fs::remove_dir_all(&dir.0);
        let folder = dir.0.join("photos.txt");
        std::fs::create_dir_all(&folder).unwrap();
        let alpha = dir.0.join("alpha.txt");
        let beta = dir.0.join("beta.png");
        let other = dir.0.join("other.txt");
        std::fs::write(&alpha, b"hello world").unwrap();
        std::fs::write(&beta, [1u8, 2, 3, 4]).unwrap();
        std::fs::write(&other, b"unowned").unwrap();

        let source = r#"component App
  state dropped = ""
  state pasted = ""
  state pastedText = ""
  action onDrop(e: DragEvent)
    dropped = e.files.join("|")
  action onPaste(e: ClipboardEvent)
    pasted = e.files.join("|")
    pastedText = e.text
  view
    column drop=onDrop paste=onPaste
      text dropped
"#;
        let plan = contract::compile(source).unwrap().encode();
        let mut registry = Registry::<()>::default();
        let rt = registry.create();
        let owner = u64::from(rt);
        let other_owner = owner + 9_999;
        let entry = registry.get(rt).unwrap();
        let mut entry = entry.borrow_mut();
        let bridge = &mut entry.bridge;
        let boot_len = bridge.boot(&plan, (), Hooks::none(), 400.0, 300.0);
        let boot_batch = String::from_utf8_lossy(bridge.output_bytes(boot_len as usize));
        assert!(!boot_batch.contains("\"error\":\""), "{boot_batch}");

        let root = bridge.host.as_ref().unwrap().runner().kernel().roots()[0];
        let mint = |bridge: &mut crate::abi::Bridge<()>, path: &std::path::Path| -> String {
            let req = serde_json::json!({
                "op": "mintDocument",
                "owner": owner,
                "path": path.to_str().unwrap(),
            })
            .to_string();
            let reply = bridge.host.as_mut().unwrap().answer_hold(&req).unwrap();
            let parsed: serde_json::Value = serde_json::from_str(&reply).unwrap();
            parsed["doc"].as_str().unwrap().to_owned()
        };
        let alpha_doc = mint(bridge, &alpha);
        let beta_doc = mint(bridge, &beta);
        let folder_doc = mint(bridge, &folder);
        let other_doc = documents::mint(&other, other_owner).unwrap();

        // Kind 38 (drop): two files, one folder, and one handle owned by another session.
        let drop_payload = format!(
            "10,20,30,40\n{}",
            serde_json::json!([
                [alpha_doc, beta_doc, folder_doc, other_doc],
                "",
                "",
                ["files"],
                []
            ])
        );
        let len = bridge.input_write(drop_payload.as_bytes());
        let out_len = bridge.dispatch(root, 38 | Event::ACT_KIND, len, 10.0);
        let batch = String::from_utf8_lossy(bridge.output_bytes(out_len as usize));
        assert!(!batch.contains("\"error\":\""), "{batch}");

        let host = bridge.host.as_ref().unwrap();
        let Some(Event::Drop(drop)) = host.last_event.as_ref().map(Event::bare) else {
            panic!("expected drop event, got {:?}", host.last_event);
        };
        assert_eq!(drop.files.len(), 4);
        assert_eq!(
            (
                drop.files[0].path.as_str(),
                drop.files[0].name.as_str(),
                drop.files[0].mime.as_str(),
                drop.files[0].size,
                drop.files[0].width,
                drop.files[0].height,
                drop.files[0].duration,
            ),
            (
                alpha_doc.as_str(),
                "alpha.txt",
                "text/plain",
                11.0,
                None,
                None,
                None
            )
        );
        assert_eq!(
            (
                drop.files[1].path.as_str(),
                drop.files[1].name.as_str(),
                drop.files[1].mime.as_str(),
                drop.files[1].size,
            ),
            (beta_doc.as_str(), "beta.png", "image/png", 4.0)
        );
        assert_eq!(
            (
                drop.files[2].path.as_str(),
                drop.files[2].name.as_str(),
                drop.files[2].mime.as_str(),
                drop.files[2].size,
                drop.files[2].size_unread(),
            ),
            (folder_doc.as_str(), "photos.txt", "", 0.0, false)
        );
        assert_eq!(
            (
                drop.files[3].path.as_str(),
                drop.files[3].name.as_str(),
                drop.files[3].mime.as_str(),
                drop.files[3].size_unread(),
            ),
            (other_doc.as_str(), "other.txt", "text/plain", true)
        );
        assert_eq!(
            host.runner().slot("dropped"),
            Some(&Value::str(&format!(
                "{alpha_doc}|{beta_doc}|{folder_doc}|{other_doc}"
            )))
        );

        // Kind 57 (paste with files): one temporary file and text.
        let paste_payload = format!("1\n{alpha_doc}\npasted line");
        let len = bridge.input_write(paste_payload.as_bytes());
        let out_len = bridge.dispatch(root, 57, len, 20.0);
        let batch = String::from_utf8_lossy(bridge.output_bytes(out_len as usize));
        assert!(!batch.contains("\"error\":\""), "{batch}");

        let host = bridge.host.as_ref().unwrap();
        let Some(Event::Clipboard(EventKind::Paste, text, files)) =
            host.last_event.as_ref().map(Event::bare)
        else {
            panic!("expected paste event, got {:?}", host.last_event);
        };
        assert_eq!(text, "pasted line");
        assert_eq!(files.len(), 1);
        assert_eq!(
            (
                files[0].path.as_str(),
                files[0].name.as_str(),
                files[0].mime.as_str(),
                files[0].size,
                files[0].width,
                files[0].height,
                files[0].duration,
            ),
            (
                alpha_doc.as_str(),
                "alpha.txt",
                "text/plain",
                11.0,
                None,
                None,
                None
            )
        );
        assert_eq!(host.runner().slot("pasted"), Some(&Value::str(&alpha_doc)));
        assert_eq!(
            host.runner().slot("pastedText"),
            Some(&Value::str("pasted line"))
        );

        // A filename with comma, tab and newline survives kind 38 (JSON) and sizes cleanly,
        // while kind 57's frozen newline-delimited wire splits the handle at the newline
        // (`PastedFiles.swift` / `Event::paste_files_payload`), leaving its size unread.
        #[cfg(unix)]
        {
            let tabbed = dir.0.join("b, c\t.txt");
            let newline = dir.0.join("b, c\t\n.txt");
            std::fs::write(&tabbed, b"tabbed").unwrap();
            std::fs::write(&newline, b"hello").unwrap();
            let tabbed_doc = mint(bridge, &tabbed);
            let newline_doc = mint(bridge, &newline);

            let drop_nl = format!(
                "10,20,30,40\n{}",
                serde_json::json!([[newline_doc], "", "", ["files"], []])
            );
            let len = bridge.input_write(drop_nl.as_bytes());
            let out_len = bridge.dispatch(root, 38 | Event::ACT_KIND, len, 30.0);
            let batch = String::from_utf8_lossy(bridge.output_bytes(out_len as usize));
            assert!(!batch.contains("\"error\":\""), "{batch}");
            let host = bridge.host.as_ref().unwrap();
            let Some(Event::Drop(drop)) = host.last_event.as_ref().map(Event::bare) else {
                panic!("expected drop event, got {:?}", host.last_event);
            };
            assert_eq!(
                (
                    drop.files[0].name.as_str(),
                    drop.files[0].mime.as_str(),
                    drop.files[0].size,
                    drop.files[0].size_unread(),
                ),
                ("b, c\t\n.txt", "text/plain", 5.0, false)
            );

            let paste_tab = format!("1\n{tabbed_doc}\ncaption");
            let len = bridge.input_write(paste_tab.as_bytes());
            let out_len = bridge.dispatch(root, 57, len, 40.0);
            let batch = String::from_utf8_lossy(bridge.output_bytes(out_len as usize));
            assert!(!batch.contains("\"error\":\""), "{batch}");
            let host = bridge.host.as_ref().unwrap();
            let Some(Event::Clipboard(EventKind::Paste, text, files)) =
                host.last_event.as_ref().map(Event::bare)
            else {
                panic!("expected paste event, got {:?}", host.last_event);
            };
            assert_eq!(text, "caption");
            assert_eq!(
                (
                    files[0].name.as_str(),
                    files[0].mime.as_str(),
                    files[0].size,
                    files[0].size_unread(),
                ),
                ("b, c\t.txt", "text/plain", 6.0, false)
            );

            let paste_nl = format!("1\n{newline_doc}\ncaption");
            let len = bridge.input_write(paste_nl.as_bytes());
            let out_len = bridge.dispatch(root, 57, len, 50.0);
            let batch = String::from_utf8_lossy(bridge.output_bytes(out_len as usize));
            assert!(!batch.contains("\"error\":\""), "{batch}");
            let host = bridge.host.as_ref().unwrap();
            let Some(Event::Clipboard(EventKind::Paste, text, files)) =
                host.last_event.as_ref().map(Event::bare)
            else {
                panic!("expected paste event, got {:?}", host.last_event);
            };
            assert_eq!(text, ".txt\ncaption");
            assert_eq!(files.len(), 1);
            assert_eq!(
                (
                    files[0].name.as_str(),
                    files[0].mime.as_str(),
                    files[0].size_unread(),
                ),
                ("b, c\t", "application/octet-stream", true)
            );
        }

        documents::forget(owner);
        documents::forget(other_owner);
    }
}
