//! A Linux launch can name a location (LLP 1038 D8) and documents for
//! the app's `open-file` field (LLP 1069.010 D1).
use super::{compat_inputs, incoming_location_at, Config, IncomingLinks};
use std::path::{Path, PathBuf};
use url::Url;

/// What a launch argument names.
#[derive(Debug, PartialEq, Eq)]
pub enum LaunchArgument {
    /// An absolute document path.
    Document(String),
    /// A location as it was given.
    Location(String),
}

impl LaunchArgument {
    /// A local `file:` URL from `org.freedesktop.Application.Open` names a
    /// document. The launching process resolves paths in its own directory.
    pub fn from_uri(uri: String) -> Self {
        let document = Url::parse(&uri)
            .ok()
            .and_then(|url| local_file_document(&url));
        document.map_or_else(|| Self::Location(uri), Self::Document)
    }

    /// An argument of this process, started in `cwd`: a local `file:` URL,
    /// which is what a desktop passes for a file (`%u`), or a path
    /// `handlers` accept, is a document. Another URL is never read as a path.
    fn from_process(argument: String, cwd: &Path, handlers: &FileHandlers) -> Self {
        let document = match Url::parse(&argument) {
            Ok(url) => local_file_document(&url),
            Err(_) => handlers.document_path(cwd, &argument),
        };
        document.map_or_else(|| Self::Location(argument), Self::Document)
    }
}

/// The document a local `file:` URL names: its path, canonical where it
/// exists, so a launch and a hand-off name one file alike.
fn local_file_document(url: &Url) -> Option<String> {
    if url.scheme() != "file" || !matches!(url.host_str(), None | Some("localhost")) {
        return None;
    }
    let path = url.to_file_path().ok()?;
    named_path(path.canonicalize().unwrap_or(path))
}

/// `path` as a document's, unless it has no final name: `/` is the root
/// route, and `open_route` mints nothing for it.
fn named_path(path: PathBuf) -> Option<String> {
    path.file_name()?;
    path.into_os_string().into_string().ok()
}

/// Which paths the manifest's `file_handlers` make documents, as the
/// compatibility record carries them. An app that declares none takes no
/// path as a document, so its route `/home` is never the folder.
#[derive(Default)]
struct FileHandlers {
    suffixes: Vec<String>,
    directories: bool,
}

impl FileHandlers {
    fn from_inputs(inputs: &serde_json::Value) -> Self {
        let mut handlers = Self::default();
        for (mime, extensions) in inputs["fileHandlers"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|handler| handler["accept"].as_object())
            .flatten()
        {
            if mime == "inode/directory" {
                handlers.directories = true;
            } else {
                handlers.suffixes.extend(
                    extensions
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(serde_json::Value::as_str)
                        .filter(|suffix| crate::presenter::file_dialog::canonical_suffix(suffix))
                        .map(str::to_owned),
                );
            }
        }
        handlers
    }

    /// The canonical path `argument` names from `cwd`, when it is a folder
    /// and a handler accepts folders, or a regular file whose name as given
    /// ends, whatever its case, with a declared suffix. Canonical, so the
    /// file is the same one after a hand-off's URL has dropped its `..`.
    fn document_path(&self, cwd: &Path, argument: &str) -> Option<String> {
        if argument.is_empty() || (self.suffixes.is_empty() && !self.directories) {
            return None;
        }
        let path = cwd.join(argument).canonicalize().ok()?;
        let metadata = path.metadata().ok()?;
        let accepted = if metadata.is_dir() {
            self.directories
        } else {
            let name = Path::new(argument).file_name()?.to_str()?;
            let name = name.to_ascii_lowercase();
            metadata.is_file() && self.suffixes.iter().any(|suffix| name.ends_with(suffix))
        };
        accepted.then(|| named_path(path)).flatten()
    }
}

pub(super) fn positional_arguments(
    args: impl IntoIterator<Item = String>,
) -> impl Iterator<Item = String> {
    let mut after_login = false;
    args.into_iter().filter(move |arg| {
        let login_word = after_login && arg == "hidden";
        after_login = arg == "--login";
        !arg.starts_with('-') && !login_word
    })
}

/// The documents the arguments name, each once, and the launch's location:
/// the first argument that is one, else `EXACT_LAUNCH_URL`.
fn read_arguments(
    args: impl IntoIterator<Item = String>,
    launch_url: Option<String>,
    cwd: &Path,
    handlers: &FileHandlers,
) -> (Vec<String>, Option<String>) {
    let mut documents = Vec::new();
    let mut location = None;
    // The driver also passes its URL in argv. A duplicate has already been
    // classified there, and the environment can supply only a location.
    let mut launch_url = launch_url.filter(|url| !url.is_empty());
    let args = args.into_iter().inspect(|arg| {
        if launch_url.as_ref() == Some(arg) {
            launch_url = None;
        }
    });
    for arg in positional_arguments(args).filter(|arg| !arg.is_empty()) {
        match LaunchArgument::from_process(arg, cwd, handlers) {
            LaunchArgument::Document(path) if !documents.contains(&path) => documents.push(path),
            LaunchArgument::Location(href) if location.is_none() => location = Some(href),
            _ => {}
        }
    }
    (documents, location.or(launch_url))
}

impl Config {
    /// Read this process's arguments as a Linux desktop's command line: the
    /// documents and the location they name. The Linux hosts call it; a
    /// carrier whose platform brings documents another way does not.
    pub fn read_linux_launch(&mut self) {
        let inputs = compat_inputs(&self.compat);
        let cwd = std::env::current_dir().unwrap_or_default();
        let (documents, href) = read_arguments(
            std::env::args().skip(1),
            std::env::var("EXACT_LAUNCH_URL").ok(),
            &cwd,
            &FileHandlers::from_inputs(&inputs),
        );
        let location =
            href.and_then(|href| incoming_location_at(&href, &IncomingLinks::from_inputs(&inputs)));
        self.launch_external = location.is_some();
        self.launch = location.unwrap_or_else(|| "/".into());
        self.launch_documents = documents;
    }

    /// What this launch hands a running instance: the location it would
    /// boot at, then each document as its `file:` URL.
    pub fn handoff_uris(&self) -> Vec<String> {
        handoff_uris(
            self.launch_external.then_some(self.launch.as_str()),
            &self.launch_documents,
        )
    }
}

fn handoff_uris(location: Option<&str>, documents: &[String]) -> Vec<String> {
    let documents = documents
        .iter()
        .filter_map(|path| Url::from_file_path(path).ok().map(String::from));
    location
        .into_iter()
        .map(str::to_owned)
        .chain(documents)
        .collect()
}

// The hosts that read a launch this way run on unix, and the cases spell unix paths.
#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::app::incoming_location;
    use std::fs;

    fn handlers(mime: &str, suffixes: &[&str]) -> FileHandlers {
        FileHandlers::from_inputs(
            &serde_json::json!({"fileHandlers": [{"accept": {mime: suffixes}}]}),
        )
    }

    /// A test's own directory, removed when dropped, and its canonical path.
    fn launch_directory(case: &str) -> (crate::TestDir, PathBuf) {
        let dir = crate::TestDir::new(&format!("exact-launch-{case}"));
        let cwd = dir.canonicalize().unwrap();
        (dir, cwd)
    }

    #[test]
    fn named_local_file_urls_open_and_paths_require_a_matching_handler_at_launch() {
        use LaunchArgument::{Document, Location};
        let (_dir, cwd) = launch_directory("paths");
        let folder = cwd.join("my notes");
        for path in ["my notes", "post"] {
            fs::create_dir_all(cwd.join(path)).unwrap();
        }
        for path in ["s2b://post/42", "https://example.com/x"] {
            fs::create_dir_all(cwd.join(path)).unwrap();
        }
        for path in ["notes.md", "UPPER.MD", "photo.png", "LICENSE", "post/42"] {
            fs::write(cwd.join(path), "").unwrap();
        }
        std::os::unix::fs::symlink("/dev/null", cwd.join("null.md")).unwrap();
        let file = folder.join("notes.md");
        fs::write(&file, "notes").unwrap();
        let missing = folder.join("missing.md");
        let file_url = Url::from_file_path(&file).unwrap().to_string();
        let localhost = file_url.replacen("file://", "file://localhost", 1);
        let missing_url = Url::from_file_path(&missing).unwrap().to_string();
        let file = file.to_str().unwrap();
        let folder = folder.to_str().unwrap();
        let received_file = Url::parse(&file_url).unwrap().to_file_path().unwrap();
        let received_missing = Url::parse(&missing_url).unwrap().to_file_path().unwrap();
        let none = FileHandlers::default();
        let notes = cwd.join("notes.md").canonicalize().unwrap();
        let uppercase = cwd.join("UPPER.MD").canonicalize().unwrap();
        let files = handlers("text/markdown", &[".md"]);
        let directories = handlers("inode/directory", &[]);
        assert!(file_url.contains("my%20notes"));
        let cases = [
            (file_url.as_str(), &none, Some(file), received_file.to_str()),
            (&localhost, &none, Some(file), received_file.to_str()),
            (
                &missing_url,
                &none,
                received_missing.to_str(),
                received_missing.to_str(),
            ),
            ("file://server/share/x", &files, None, None),
            ("file:///", &directories, None, None),
            ("/", &directories, None, None),
            (".", &directories, cwd.to_str(), None),
            (file, &files, Some(file), None),
            ("my notes/notes.md", &none, None, None),
            ("my notes/notes.md", &directories, None, None),
            ("my notes", &files, None, None),
            ("my notes", &directories, Some(folder), None),
            ("my notes/notes.md", &files, Some(file), None),
            ("notes.md", &files, notes.to_str(), None),
            ("UPPER.MD", &files, uppercase.to_str(), None),
            ("photo.png", &files, None, None),
            ("LICENSE", &files, None, None),
            ("/dev/null", &files, None, None),
            ("null.md", &files, None, None),
            ("/add", &none, None, None),
            ("post/42", &files, None, None),
            ("s2b://post/42", &directories, None, None),
            ("https://example.com/x", &directories, None, None),
        ];
        for (arg, handlers, launched, handed) in cases {
            let expected = |path: Option<&str>| {
                path.map_or_else(|| Location(arg.into()), |path| Document(path.into()))
            };
            assert_eq!(
                LaunchArgument::from_process(arg.into(), &cwd, handlers),
                expected(launched),
                "launch: {arg}",
            );
            assert_eq!(
                LaunchArgument::from_uri(arg.into()),
                expected(handed),
                "handoff: {arg}",
            );
        }
    }

    #[test]
    fn handoff_sends_the_first_location_then_each_document_once() {
        let (_dir, cwd) = launch_directory("handoff");
        let first = cwd.join("my notes.md");
        let second = cwd.join("second.md");
        fs::write(&first, "").unwrap();
        fs::write(&second, "").unwrap();
        let first_url = Url::from_file_path(&first).unwrap();
        let second_url = Url::from_file_path(&second).unwrap();
        let args = [
            "--login",
            "hidden",
            "my notes.md",
            "",
            "/draft/../add",
            "/later",
            "second.md",
            first_url.as_str(),
        ];
        let handlers = handlers("text/markdown", &[".md"]);
        let (documents, location) = read_arguments(args.map(str::to_owned), None, &cwd, &handlers);
        assert_eq!(location.as_deref(), Some("/draft/../add"));
        let location = incoming_location(&location.unwrap(), "{}");
        let uris = handoff_uris(Some(&location), &documents);
        assert_eq!(uris, ["/add", first_url.as_str(), second_url.as_str()]);
        let mut arguments = uris.into_iter().map(LaunchArgument::from_uri);
        assert_eq!(
            arguments.next(),
            Some(LaunchArgument::Location("/add".into()))
        );
        for (argument, url) in arguments.zip([first_url, second_url]) {
            assert_eq!(
                argument,
                LaunchArgument::Document(
                    url.to_file_path()
                        .unwrap()
                        .into_os_string()
                        .into_string()
                        .unwrap()
                )
            );
        }
    }

    #[test]
    fn the_launch_environment_supplies_only_a_fallback_location() {
        let (_dir, cwd) = launch_directory("environment");
        let path = cwd.join("notes.md");
        fs::write(&path, "").unwrap();
        let url = Url::from_file_path(&path).unwrap().to_string();
        let path = path.to_str().unwrap();
        let handlers = handlers("text/markdown", &[".md"]);
        type LaunchCase<'a> = (&'a [&'a str], &'a str, &'a [&'a str], Option<&'a str>);
        let cases: &[LaunchCase<'_>] = &[
            (&[], &url, &[], Some(&url)),
            (&[], path, &[], Some(path)),
            (&["notes.md"], &url, &[path], Some(&url)),
            (&["notes.md", "/add"], &url, &[path], Some("/add")),
            (&[&url], &url, &[path], None),
            (&["notes.md"], "notes.md", &[path], None),
            (&["--login", "hidden"], "hidden", &[], None),
            (&[], "", &[], None),
        ];
        for &(args, value, documents, location) in cases {
            let (opened, href) = read_arguments(
                args.iter().map(|arg| (*arg).to_owned()),
                Some(value.to_owned()),
                &cwd,
                &handlers,
            );
            assert_eq!(
                opened, documents,
                "arguments {args:?}, environment {value:?}"
            );
            assert_eq!(
                href.as_deref(),
                location,
                "arguments {args:?}, environment {value:?}"
            );
        }
        let (documents, href) = read_arguments([], Some("file:///add".into()), &cwd, &handlers);
        let location = incoming_location(&href.unwrap(), "{}");
        let uris = handoff_uris(Some(&location), &documents);
        assert_eq!(uris, ["/add"]);
        assert_eq!(
            LaunchArgument::from_uri(uris.into_iter().next().unwrap()),
            LaunchArgument::Location("/add".into())
        );
    }

    #[test]
    fn relative_document_paths_resolve_links_before_parent_segments() {
        let (_dir, cwd) = launch_directory("links");
        fs::create_dir_all(cwd.join("other/folder")).unwrap();
        std::os::unix::fs::symlink("other/folder", cwd.join("link")).unwrap();
        fs::write(cwd.join("notes.md"), "").unwrap();
        let file = cwd.join("other/notes.md");
        fs::write(&file, "").unwrap();
        let args = ["link/../notes.md", "other/notes.md"];
        let handlers = handlers("text/markdown", &[".md"]);
        let expected = file.to_str().unwrap().to_owned();
        let (documents, location) = read_arguments(args.map(str::to_owned), None, &cwd, &handlers);
        assert_eq!(documents, [expected]);
        assert_eq!(location, None);
        assert_eq!(
            handoff_uris(location.as_deref(), &documents),
            [Url::from_file_path(file).unwrap().to_string()]
        );
    }
}
