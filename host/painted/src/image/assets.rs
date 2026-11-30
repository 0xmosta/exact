//! Immutable asset selection; decoded work stays in the raster workers.
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

/// Immutable named asset bytes supplied by an optional app adapter.
/// `Ok(None)` is a tombstone; an error refuses the current boot transaction.
pub type AssetResolver = Arc<dyn Fn(&str) -> Result<Option<Arc<[u8]>>, String> + Send + Sync>;

pub(super) enum ImageInput {
    /// Entry-zero files stay off the presenter thread.
    Path(PathBuf),
    /// An `app:/` file, opened through no symbolic link (`picker::open`).
    File(std::fs::File),
    /// A selected generation is verified before the boot fallback decision.
    Bytes(Arc<[u8]>),
    /// An Android entry-zero APK asset exceeded `exact_raster::MAX_ENCODED_BYTES`.
    #[cfg(target_os = "android")]
    TooLarge,
}

/// One generation's asset resolver. Entry zero reads beneath the binary's
/// root; a selected update reads through its complete, verified asset resolver.
/// An absent selected name is a tombstone and never falls through to the
/// embedded root.
#[derive(Clone)]
pub struct Assets {
    root: PathBuf,
    canonical_root: Arc<OnceLock<PathBuf>>,
    selected: Option<AssetResolver>,
    refusal: Arc<Mutex<Option<String>>>,
}

impl Assets {
    /// Resolve entry zero beneath `root`.
    pub fn embedded(root: PathBuf) -> Assets {
        Assets {
            root,
            canonical_root: Arc::new(OnceLock::new()),
            selected: None,
            refusal: Arc::new(Mutex::new(None)),
        }
    }

    /// Resolve the selected generation through its complete signed roster.
    pub fn selected(root: PathBuf, selected: AssetResolver) -> Assets {
        Assets {
            root,
            canonical_root: Arc::new(OnceLock::new()),
            selected: Some(selected),
            refusal: Arc::new(Mutex::new(None)),
        }
    }

    /// The embedded asset root, retained for diagnostics and entry zero.
    pub fn root(&self) -> &Path {
        &self.root
    }

    pub(crate) fn is_selected(&self) -> bool {
        self.selected.is_some()
    }

    /// Cache the canonicalized root once it exists; errors are not cached
    /// because callers may create the directory after constructing `Assets`.
    fn canonical_root(&self) -> Option<&Path> {
        if let Some(root) = self.canonical_root.get() {
            return Some(root.as_path());
        }
        let root = self.root.canonicalize().ok()?;
        Some(self.canonical_root.get_or_init(|| root).as_path())
    }

    /// Whether entry-zero reads come directly from the APK's `AAssetManager`
    /// rather than `filesDir/app` on disk.
    #[cfg(target_os = "android")]
    fn apk_backed(&self) -> bool {
        self.selected.is_none()
            && crate::android::assets_bound()
            && std::env::var_os("EXACT_ASSETS").is_none_or(|env| self.root == Path::new(&env))
    }

    fn relative(name: &str) -> bool {
        !name.is_empty()
            && !name.starts_with('/')
            && !name.starts_with('\\')
            && !name.contains('\\')
            && !name.contains(':')
            && name
                .split('/')
                .all(|part| !part.is_empty() && part != "." && part != "..")
    }

    /// Immutable bytes for one relative asset name. A selected generation's
    /// absent name returns `None`, even when entry zero contains that name.
    pub fn read(&self, name: &str) -> Option<Arc<[u8]>> {
        match self.image_input(name)? {
            ImageInput::Path(path) => std::fs::read(path).ok().map(Arc::from),
            ImageInput::File(mut file) => {
                let mut bytes = Vec::new();
                file.read_to_end(&mut bytes).ok()?;
                Some(Arc::from(bytes))
            }
            ImageInput::Bytes(bytes) => Some(bytes),
            #[cfg(target_os = "android")]
            ImageInput::TooLarge => None,
        }
    }

    /// A module's one-shot asset delivery; errors remain distinct from tombstones.
    pub fn read_asset(&self, name: &str) -> Result<Option<Arc<[u8]>>, String> {
        self.read_asset_bounded(name, usize::MAX, "asset exceeds size limit")
    }

    /// Read one relative asset bounded to at most `limit` bytes, returning
    /// `Err(over_limit)` if the entry-zero source exceeds `limit`. A selected
    /// generation never falls through to entry zero.
    pub(crate) fn read_asset_bounded(
        &self,
        name: &str,
        limit: usize,
        over_limit: &str,
    ) -> Result<Option<Arc<[u8]>>, String> {
        if !Self::relative(name) {
            return Err("invalid asset name".into());
        }
        if let Some(selected) = &self.selected {
            return selected(name);
        }
        #[cfg(target_os = "android")]
        if self.apk_backed() {
            return crate::android::read_asset(name, limit, over_limit);
        }
        if let Some(path) = self.path(name) {
            let mut file = std::fs::File::open(path).map_err(|e| e.to_string())?;
            if limit < usize::MAX {
                if file.metadata().map_err(|e| e.to_string())?.len() > limit as u64 {
                    return Err(over_limit.into());
                }
                let mut bytes = Vec::new();
                file.take(limit as u64 + 1)
                    .read_to_end(&mut bytes)
                    .map_err(|e| e.to_string())?;
                if bytes.len() > limit {
                    return Err(over_limit.into());
                }
                return Ok(Some(Arc::from(bytes)));
            }
            let mut bytes = Vec::new();
            file.read_to_end(&mut bytes).map_err(|e| e.to_string())?;
            return Ok(Some(Arc::from(bytes)));
        }
        Ok(None)
    }

    pub(super) fn image_input(&self, name: &str) -> Option<ImageInput> {
        let file;
        let name = match super::file_icon(name) {
            Some(svg) => {
                file = format!("assets/{svg}");
                file.as_str()
            }
            None => name,
        };
        // An `app:/tmp`, `app:/cache` or `app:/data` source is the app's own
        // file, read by the host (LLP 1069.002 D7): a picked photo's preview.
        if name.starts_with("app:/") {
            return crate::picker::open(name).map(ImageInput::File);
        }
        // A `data:` URL, as a page's `<img>` takes one, to its bound (LLP 1011 §2).
        if name.starts_with("data:") {
            return data_url(name).map(|bytes| ImageInput::Bytes(Arc::from(bytes)));
        }
        if !Self::relative(name) {
            return None;
        }
        if let Some(selected) = &self.selected {
            return match selected(name) {
                Ok(Some(bytes)) => Some(ImageInput::Bytes(bytes)),
                Ok(None) => None,
                Err(reason) => {
                    let mut refusal = self.refusal.lock().unwrap_or_else(|e| e.into_inner());
                    refusal.get_or_insert(reason);
                    None
                }
            };
        }
        #[cfg(target_os = "android")]
        if self.apk_backed() {
            const OVER: &str = "encoded limit";
            return match crate::android::read_asset(
                name,
                exact_raster::MAX_ENCODED_BYTES as usize,
                OVER,
            ) {
                Ok(Some(bytes)) => Some(ImageInput::Bytes(bytes)),
                Err(reason) if reason == OVER => Some(ImageInput::TooLarge),
                _ => None,
            };
        }
        if let Some(path) = self.path(name) {
            return Some(ImageInput::Path(path));
        }
        None
    }

    /// Location a reader's animated decoder plays `name` from without reading
    /// its bytes: an `app:/` file, an entry-zero disk path, or on Android an
    /// `apk:app/<name>` handle played through `ImageDecoder` directly from
    /// `AssetManager`. Selected generations return `None`.
    pub(super) fn animation_source(&self, name: &str) -> Option<PathBuf> {
        if name.starts_with("app:/") {
            return crate::picker::file(name);
        }
        if name.starts_with("data:") || self.selected.is_some() || !Self::relative(name) {
            return None;
        }
        #[cfg(target_os = "android")]
        if self.apk_backed() {
            return crate::android::has_asset(name)
                .then(|| PathBuf::from(format!("apk:app/{name}")));
        }
        self.path(name)
    }

    /// Take the first selected-file integrity refusal observed by this
    /// resolver. Hosts use a boot-time refusal to fall back transactionally;
    /// a later one is surfaced without retitling an already-running session.
    pub fn take_refusal(&self) -> Option<String> {
        self.refusal
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
    }

    /// Where an entry-zero source resolves, for diagnostics and tests. A
    /// selected generation deliberately exposes bytes rather than raw paths.
    pub fn path(&self, name: &str) -> Option<PathBuf> {
        if self.selected.is_some() || !Self::relative(name) {
            return None;
        }
        #[cfg(target_os = "android")]
        if self.apk_backed() {
            return None;
        }
        let root = self.canonical_root()?;
        let path = root.join(name).canonicalize().ok()?;
        path.starts_with(root).then_some(path)
    }
}

/// A `data:` URL's bytes (RFC 2397): base64 after `;base64`, else
/// percent-decoded; whitespace and escapes in base64 are forgiven, as
/// browsers forgive them. `None` past `exact_raster::MAX_DATA_URL_BYTES`.
pub(super) fn data_url(name: &str) -> Option<Vec<u8>> {
    use base64::Engine;
    if name.len() > exact_raster::MAX_DATA_URL_BYTES {
        return None;
    }
    let (meta, body) = name.strip_prefix("data:")?.split_once(',')?;
    let (body, mut bytes, mut i) = (body.as_bytes(), Vec::new(), 0);
    while i < body.len() {
        let hex = body
            .get(i + 1..i + 3)
            .and_then(|h| std::str::from_utf8(h).ok());
        match hex
            .filter(|_| body[i] == b'%')
            .and_then(|h| u8::from_str_radix(h, 16).ok())
        {
            Some(byte) => (bytes.push(byte), i += 3),
            None => (bytes.push(body[i]), i += 1),
        };
    }
    if !meta.to_ascii_lowercase().ends_with(";base64") {
        return Some(bytes);
    }
    bytes.retain(|b| !b.is_ascii_whitespace() && *b != b'=');
    base64::engine::general_purpose::STANDARD_NO_PAD
        .decode(bytes)
        .ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A page's `<img>` takes these; so does every native host, to its bound.
    #[test]
    fn data_urls_decode_to_their_bytes_within_the_bound() {
        let assets = Assets::embedded(PathBuf::from("/nonexistent"));
        let png = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==";
        let Some(ImageInput::Bytes(bytes)) = assets.image_input(png) else {
            panic!("a base64 PNG is bytes")
        };
        assert!(bytes.starts_with(b"\x89PNG") && bytes.len() == 70);
        // Unpadded, wrapped and escaped base64; a percent-encoded SVG.
        assert_eq!(data_url("data:;base64,aGk%3D"), Some(b"hi".to_vec()));
        assert_eq!(data_url("data:;BASE64,aG\n k"), Some(b"hi".to_vec()));
        assert_eq!(
            data_url("data:image/svg+xml,%3Csvg%3E <"),
            Some(b"<svg> <".to_vec())
        );
        assert_eq!(data_url("data:image/png;base64"), None);
        let over = format!("data:,{}", "a".repeat(exact_raster::MAX_DATA_URL_BYTES));
        assert!(assets.image_input(&over).is_none());
    }

    fn unique_dir(label: &str) -> PathBuf {
        use std::sync::atomic::{AtomicU64, Ordering};
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "exact-assets-{label}-{}-{}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn canonical_root_is_cached_shared_across_clones_and_rejects_escapes() {
        let base = unique_dir("cache-and-escapes");
        let root = base.join("app");
        let outside = base.join("outside");
        std::fs::create_dir_all(root.join("assets/sub")).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::write(root.join("assets/logo.png"), b"logo").unwrap();
        std::fs::write(root.join("assets/sub/icon.png"), b"icon").unwrap();
        std::fs::write(outside.join("secret.txt"), b"secret").unwrap();

        let assets = Assets::embedded(root.clone());
        let cloned = assets.clone();
        assert!(assets.canonical_root.get().is_none());

        let expected_logo = root.join("assets/logo.png").canonicalize().unwrap();
        assert_eq!(assets.path("assets/logo.png"), Some(expected_logo.clone()));
        assert!(assets.canonical_root.get().is_some());
        assert!(Arc::ptr_eq(&assets.canonical_root, &cloned.canonical_root));
        assert_eq!(
            cloned.path("assets/sub/icon.png"),
            Some(root.join("assets/sub/icon.png").canonicalize().unwrap())
        );

        for bad in [
            "",
            ".",
            "..",
            "../outside/secret.txt",
            "assets/../../outside/secret.txt",
            "/etc/passwd",
            "assets\\logo.png",
            "assets:logo.png",
        ] {
            assert!(assets.path(bad).is_none(), "must refuse {bad:?}");
            assert!(assets.read(bad).is_none(), "must not read {bad:?}");
            assert!(assets.read_asset(bad).is_err(), "must reject {bad:?}");
        }

        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;
            symlink(outside.join("secret.txt"), root.join("assets/leak.txt")).unwrap();
            symlink(&outside, root.join("assets/linkdir")).unwrap();
            symlink(root.join("assets/logo.png"), root.join("assets/alias.png")).unwrap();

            assert!(assets.path("assets/leak.txt").is_none());
            assert!(assets.read("assets/leak.txt").is_none());
            assert_eq!(assets.read_asset("assets/leak.txt"), Ok(None));
            assert!(assets.path("assets/linkdir/secret.txt").is_none());
            assert!(assets.read("assets/linkdir/secret.txt").is_none());
            assert_eq!(assets.path("assets/alias.png"), Some(expected_logo));
        }

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn canonical_root_does_not_cache_missing_root_error() {
        let base = unique_dir("late-root");
        let root = base.join("created-later");
        let assets = Assets::embedded(root.clone());

        assert!(assets.path("assets/a.png").is_none());
        assert!(assets.canonical_root.get().is_none());

        std::fs::create_dir_all(root.join("assets")).unwrap();
        std::fs::write(root.join("assets/a.png"), b"png").unwrap();

        let resolved = assets.path("assets/a.png");
        assert_eq!(
            resolved,
            Some(root.join("assets/a.png").canonicalize().unwrap())
        );
        assert!(assets.canonical_root.get().is_some());

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn read_asset_bounded_and_selected_isolation() {
        let base = unique_dir("bounded-selected");
        let root = base.join("app");
        std::fs::create_dir_all(root.join("shaders")).unwrap();
        std::fs::write(root.join("shaders/main.wgsl"), b"0123456789").unwrap();

        let embedded = Assets::embedded(root.clone());
        assert_eq!(
            embedded
                .read_asset_bounded("shaders/main.wgsl", 10, "too big")
                .unwrap()
                .as_deref(),
            Some(b"0123456789".as_slice())
        );
        assert_eq!(
            embedded.read_asset_bounded("shaders/main.wgsl", 9, "too big"),
            Err("too big".into())
        );
        assert_eq!(
            embedded.animation_source("shaders/main.wgsl"),
            Some(root.join("shaders/main.wgsl").canonicalize().unwrap())
        );

        let selected = Assets::selected(root, Arc::new(|_| Ok(None)));
        assert_eq!(
            selected.read_asset_bounded("shaders/main.wgsl", 10, "too big"),
            Ok(None)
        );
        assert!(selected.path("shaders/main.wgsl").is_none());
        assert!(selected.animation_source("shaders/main.wgsl").is_none());

        let _ = std::fs::remove_dir_all(&base);
    }
}
