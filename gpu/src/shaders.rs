//! The shader registry (LLP 1030 D8): the WGSL a surface compiles against,
//! by name, handed to the module at run time — never a string in the binary.
//!
//! A shader travels as an asset beside the plan: `<app>/gpu/shaders/<name>.wgsl`
//! at build, `shaders/<name>.wgsl` in a bundle or a `dist/`. Before the
//! module creates a surface, the host registers each file's text under its
//! stem; the module refuses to create a surface while any shader its
//! registry names has no text, by name, and a surface's `module()` (the
//! generated Rust, `exact-gpu-reflect`) reads the registered text when it
//! builds its pipeline.
//!
//! **A candidate is admitted only if it validates and its interface is the
//! one the binary binds.** On native hosts [`set_shader`] checks the portable
//! f32 shader. A first line of `// exact:optional-features` also checks
//! `alias shading = f32;` in half precision and permits early depth tests
//! with a validated fallback. An explicit
//! `enable f16;` has no portable baseline and is refused.
//! The interface digest covers entry points, bindings, layouts, vertex inputs,
//! outputs and overrides. A mismatch names the shader and both digests.
//! A color edit keeps the digest, is admitted, and bumps the shader generation;
//! a surface that caches a pipeline keyed by [`Frame::shader_generation`]
//! rebuilds it at its next frame, which is how a `.wgsl` edit in the dev loop
//! becomes a new picture with no rebuild.
//!
//! [`shader_module`] returns the portable baseline (stripping
//! `@early_depth_test(...)` and keeping `alias shading = f32;`), so reflected
//! shaders that use those optional features compile on every backend.
//! [`shader_module_for`] opts into `SHADER_F16` and `SHADER_EARLY_DEPTH_TEST`
//! when the device grants them.
//!
//! The registry is global within each GPU artifact. A host with several
//! sessions loading the same artifact shares its registry.
//!
//! On the web the digest is not computed: the browser compiles WGSL itself
//! and naga would cost the GPU module 740 KiB; the wasm and its shader
//! files are one build, checked by the bake, and the dev loop rebuilds the
//! wasm on a shader edit. Web registration checks for mandatory f16 and
//! uses the expected digest. Before a live swap, the browser compiles the
//! portable and device variants.
//!
//! [`Frame::shader_generation`]: crate::Frame::shader_generation

mod specialize;
#[cfg(target_arch = "wasm32")]
pub(crate) use specialize::check_variants;
pub use specialize::specialize;

#[cfg(not(target_arch = "wasm32"))]
pub use exact_gpu_reflect::{inspect, interface_digest};

use crate::wgpu;
use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{LazyLock, Mutex, RwLock};

struct Entry {
    text: String,
    digest: u64,
}

static SHADERS: LazyLock<RwLock<HashMap<String, Entry>>> =
    LazyLock::new(|| RwLock::new(HashMap::new()));
static GENERATION: AtomicU32 = AtomicU32::new(0);
/// The names [`shader_module`] has already said have no text.
static UNREGISTERED: Mutex<Vec<&'static str>> = Mutex::new(Vec::new());

/// Check a candidate without publishing it. Native hosts validate the shader
/// and compare the interface digest with `expected` when supplied. On the web
/// the bake checks the interface and the browser validates a live replacement.
pub fn validate_shader(name: &str, text: &str, expected: Option<u64>) -> Result<u64, String> {
    #[cfg(not(target_arch = "wasm32"))]
    let digest = {
        let digest = interface_digest(text)
            .map_err(|e| format!("shader `{name}` does not validate: {e}"))?;
        if let Some(expected) = expected {
            if expected != digest {
                return Err(format!(
                    "shader `{name}` is not the interface this binary binds: its interface digest is {digest:#018x}, the binary's {expected:#018x} — a bindings, layout, input, or output change needs a rebuild of the native host"
                ));
            }
        }
        digest
    };
    // The web: the bake's check stands in (see the module docs).
    #[cfg(target_arch = "wasm32")]
    let digest = {
        if specialize::enables_f16(text) {
            return Err(format!("shader `{name}` requires f16. Start the shader with `// exact:optional-features` and use `alias shading = f32;` for optional half precision."));
        }
        expected.unwrap_or(0)
    };
    Ok(digest)
}

/// Register one shader after validating its source and interface.
pub fn set_shader(name: &str, text: String, expected: Option<u64>) -> Result<(), String> {
    let digest = validate_shader(name, &text, expected)?;
    let mut map = SHADERS.write().unwrap_or_else(|e| e.into_inner());
    map.insert(name.to_string(), Entry { text, digest });
    GENERATION.fetch_add(1, Ordering::SeqCst);
    Ok(())
}

/// Replace a complete namespace: omitted shaders must not survive a bundle.
/// The host validates all replacement sources before invoking this commit.
pub fn clear_shaders() {
    SHADERS.write().unwrap_or_else(|e| e.into_inner()).clear();
    GENERATION.fetch_add(1, Ordering::SeqCst);
}

/// The registered text of shader `name`, if any.
pub fn shader_source(name: &str) -> Option<String> {
    SHADERS
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .get(name)
        .map(|e| e.text.clone())
}

/// The interface digest of the registered text of shader `name`, if any.
pub fn shader_digest(name: &str) -> Option<u64> {
    SHADERS
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .get(name)
        .map(|e| e.digest)
}

/// How many times a shader has been registered: a surface keys its cached
/// pipeline by this beside the target format (`Frame::shader_generation`).
pub fn shader_generation() -> u32 {
    GENERATION.load(Ordering::SeqCst)
}

/// The registered shader in f32 with no early depth attribute, returned by
/// the generated `module()`. A host checks for missing shaders before creating
/// a surface. A fixture should call [`load_dir`] first.
pub fn shader_module(name: &'static str) -> wgpu::ShaderModuleDescriptor<'static> {
    shader_module_for(name, wgpu::Features::empty())
}

/// Like [`shader_module`], specializing the registered WGSL for optional
/// `SHADER_F16` and `SHADER_EARLY_DEPTH_TEST` features via [`specialize`].
pub fn shader_module_for(
    name: &'static str,
    features: wgpu::Features,
) -> wgpu::ShaderModuleDescriptor<'static> {
    let map = SHADERS.read().unwrap_or_else(|e| e.into_inner());
    let source = if let Some(entry) = map.get(name) {
        if specialize::optional_features(&entry.text) {
            specialize(&entry.text, features).into_owned()
        } else {
            entry.text.clone()
        }
    } else {
        let mut named = UNREGISTERED.lock().unwrap_or_else(|e| e.into_inner());
        if !named.contains(&name) {
            named.push(name);
            eprintln!("exact gpu: shader `{name}` has no registered source; its pipeline compiles empty text (register it first: exact_gpu::shaders::load_dir, or set_shader)");
        }
        String::new()
    };
    wgpu::ShaderModuleDescriptor {
        label: Some(name),
        source: wgpu::ShaderSource::Wgsl(Cow::Owned(source)),
    }
}

/// The first of `shaders` (name, expected digest) with no registered text,
/// or whose registered text's digest is not the expected one; `None` when
/// every shader the registry names is in place.
pub fn missing(shaders: &[(&str, u64)]) -> Option<String> {
    let map = SHADERS.read().unwrap_or_else(|e| e.into_inner());
    shaders.iter().find_map(|(name, expected)| match map.get(*name) {
        None => Some(format!(
            "shader `{name}` has no source: register it (gpu_shader) before creating a surface"
        )),
        Some(e) if e.digest != *expected => Some(format!(
            "shader `{name}` is registered at interface {:#018x}, not the binary's {expected:#018x}",
            e.digest
        )),
        Some(_) => None,
    })
}

/// Register every shader `registry` names from `dir/<name>.wgsl`, each
/// checked against its expected interface (a fixture's and a native host's
/// way in); the first refusal, by name.
#[cfg(not(target_arch = "wasm32"))]
pub fn load_dir(dir: &std::path::Path, registry: &crate::Registry) -> Result<(), String> {
    for (name, expected) in registry.shaders {
        let path = dir.join(format!("{name}.wgsl"));
        let text =
            std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        set_shader(name, text, Some(*expected))?;
    }
    Ok(())
}

/// Compose flat, reusable shader inventories at compile time. Duplicate names
/// are refused even when their digests match. No Registry ABI change is needed.
/// @ref llp/1046.006.000-render-hooks.rfc.md#d5-shaders-that-live-with-the-game
#[macro_export]
macro_rules! shader_packs {
    ($($pack:expr),* $(,)?) => {{
        const N: usize = 0 $(+ $pack.len())*;
        const PACK: [(&str,u64);N] = {
            let mut out = [("",0);N];
            let mut at = 0;
            $(let pack = $pack;
              let mut i=0;
              while i<pack.len() { out[at]=pack[i]; at+=1; i+=1; })*
            let mut i=0;
            while i<N { let mut j=0; while j<i {
                assert!(!$crate::shaders::same_name(out[i].0,out[j].0), "duplicate shader in shader_packs!");
                j+=1;
            } i+=1; }
            out
        };
        &PACK
    }};
}
/// Const string comparison used by shader_packs!'s duplicate-name check.
#[doc(hidden)]
pub const fn same_name(a: &str, b: &str) -> bool {
    let a = a.as_bytes();
    let b = b.as_bytes();
    if a.len() != b.len() {
        return false;
    }
    let mut i = 0;
    while i < a.len() {
        if a[i] != b[i] {
            return false;
        }
        i += 1;
    }
    true
}
