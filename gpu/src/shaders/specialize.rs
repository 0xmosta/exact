//! Runtime WGSL specialization for optional `SHADER_F16` and
//! `SHADER_EARLY_DEPTH_TEST` device features.
//!
//! Shares its dependency-free lexical core with `exact-gpu-reflect` so native
//! and web (`wasm32`) GPU modules never need `naga` to specialize shaders.

#[path = "../../reflect/src/specialize.rs"]
mod lexer;

use crate::wgpu;
pub(super) use lexer::optional_features;
use std::borrow::Cow;

/// Specialize a portable shader for the features granted by the device.
///
/// `SHADER_F16` promotes `alias shading = f32;` to half precision unless the
/// shader already names an `f16`. The renderer's frame prelude also caps
/// specular peaks at 2048. Keep buffers and stage interfaces in f32 and
/// convert explicitly at the edges of the shading calculation.
///
/// Without `SHADER_EARLY_DEPTH_TEST`, early depth attributes become spaces
/// so diagnostics keep their line numbers. Use `force` only with opaque
/// fragments and with alpha-to-coverage disabled.
///
/// This rewrites WGSL without validating it. Reflected shaders are checked
/// at build time and by [`super::set_shader`] on native hosts.
pub fn specialize(source: &str, features: wgpu::Features) -> Cow<'_, str> {
    lexer::specialize_wgsl(
        source,
        features.contains(wgpu::Features::SHADER_F16),
        features.contains(wgpu::Features::SHADER_EARLY_DEPTH_TEST),
    )
}

// A live edit must compile through either generated descriptor.
#[cfg(any(test, target_arch = "wasm32"))]
pub(crate) async fn check_variants(
    text: &str,
    features: wgpu::Features,
    mut check: impl AsyncFnMut(&str) -> bool,
) -> bool {
    if !optional_features(text) {
        return check(text).await;
    }
    let baseline = specialize(text, wgpu::Features::empty());
    if !check(&baseline).await {
        return false;
    }
    let granted = specialize(text, features);
    granted == baseline || check(&granted).await
}

// Web registration is synchronous. Reject mandatory f16 even when the
// current browser grants it, since the next device may need the fallback.
#[cfg(any(test, target_arch = "wasm32"))]
pub(super) fn enables_f16(source: &str) -> bool {
    let mut tokens = lexer::Tokens(source);
    while let Some(word) = tokens.next() {
        // WGSL directives precede every declaration.
        if !matches!(word, "enable" | "requires" | "diagnostic") {
            break;
        }
        let mut directive = tokens.by_ref().take_while(|t| *t != ";");
        if directive.any(|t| word == "enable" && t == "f16") {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: wgpu::Features =
        wgpu::Features::SHADER_F16.union(wgpu::Features::SHADER_EARLY_DEPTH_TEST);

    const HOOK_SHADER: &str = r#"// exact:optional-features
// Comment mentioning alias shading = f32; const SHADING_LIMIT = 3.0e38; and @early_depth_test(force)
/* Nested /* block */ comment with @early_depth_test(force) and enable f16; */
override MATTE: bool = false;
alias shading = f32; const SHADING_LIMIT = 3.0e38;
struct Uniforms {
    view_proj: mat4x4<f32>,
    tint: vec4<f32>,
}
@group(0) @binding(0) var<uniform> u: Uniforms;
struct VsOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) color: vec3<f32>,
}
@vertex fn vs(@location(0) pos: vec3<f32>) -> VsOut {
    return VsOut(u.view_proj * vec4<f32>(pos, 1.0), u.tint.rgb);
}
@fragment @early_depth_test(force)
fn fs_opaque(v: VsOut) -> @location(0) vec4<f32> {
    let c = vec3<shading>(v.color) * shading(min(2.0, SHADING_LIMIT));
    return vec4<f32>(vec3<f32>(c), 1.0);
}
@fragment
fn fs_cutout(v: VsOut) -> @location(0) vec4<f32> {
    if u.tint.a < 0.5 { discard; }
    let c = vec3<shading>(v.color);
    return vec4<f32>(vec3<f32>(c), u.tint.a);
}
"#;

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn web_replacement_must_compile_in_the_granted_precision() {
        let body = "alias shading = f32;
            @fragment fn fs(@builtin(position) p: vec4f) -> @location(0) vec4f {
                let x: shading = p.x;
                return vec4f(f32(x));
            }";
        let opted_in = format!("// exact:optional-features\r\n{body}");
        let accepts = |text: &str, features| {
            crate::block_on(check_variants(text, features, async |wgsl| {
                exact_gpu_reflect::naga::front::wgsl::parse_str(wgsl).is_ok()
            }))
        };
        assert!(accepts(body, ALL));
        assert!(accepts(&opted_in, wgpu::Features::empty()));
        assert!(!accepts(&opted_in, wgpu::Features::SHADER_F16));
        assert!(accepts(&opted_in.replace("= p.x", "= shading(p.x)"), ALL));
    }

    #[test]
    fn web_registration_refuses_only_explicit_f16_directives() {
        assert!(enables_f16("enable /* outer /* inner */ */ f16;"));
        assert!(enables_f16(
            "diagnostic(off, derivative_uniformity); enable clip_distances, f16;"
        ));
        assert!(!enables_f16("enable clip_distances; alias f16 = u32;"));
        assert!(!enables_f16(HOOK_SHADER));
    }

    #[test]
    fn specializes_all_four_feature_combinations_preserving_lines_and_idempotence() {
        let lines = HOOK_SHADER.lines().count();
        for features in [
            wgpu::Features::empty(),
            wgpu::Features::SHADER_F16,
            wgpu::Features::SHADER_EARLY_DEPTH_TEST,
            ALL,
        ] {
            let out = specialize(HOOK_SHADER, features);
            assert_eq!(out.lines().count(), lines, "{features:?}");
            // Idempotent under repeated specialization.
            let again = specialize(&out, features);
            assert_eq!(again.as_ref(), out.as_ref(), "{features:?}");
            assert!(
                matches!(again, Cow::Borrowed(_)),
                "second specialization should not allocate: {features:?}"
            );
            // Comments are never rewritten.
            assert!(out.contains(
                "// Comment mentioning alias shading = f32; const SHADING_LIMIT = 3.0e38; and @early_depth_test(force)"
            ));
            assert!(out.contains(
                "/* Nested /* block */ comment with @early_depth_test(force) and enable f16; */"
            ));
            // Uniform struct stays f32 in every mode.
            assert!(out.contains("view_proj: mat4x4<f32>"));
            assert!(out.contains("tint: vec4<f32>"));

            let f16 = features.contains(wgpu::Features::SHADER_F16);
            let early = features.contains(wgpu::Features::SHADER_EARLY_DEPTH_TEST);
            assert_eq!(out.contains("enable f16; override MATTE"), f16, "{out}");
            assert_eq!(out.contains("alias shading = f16;"), f16, "{out}");
            assert_eq!(out.contains("const SHADING_LIMIT = 2048.0;"), f16, "{out}");
            let has_attr = out.lines().any(|l| {
                l.trim_start().starts_with("@fragment") && l.contains("@early_depth_test")
            });
            assert_eq!(has_attr, early, "{out}");
        }
        // Only SHADER_EARLY_DEPTH_TEST needs zero edits on this source.
        assert!(matches!(
            specialize(HOOK_SHADER, wgpu::Features::SHADER_EARLY_DEPTH_TEST),
            Cow::Borrowed(_)
        ));
    }

    #[test]
    fn handles_directives_comments_line_breaks_and_tight_attributes() {
        // Leading comment + diagnostic directive.
        let with_diag = "//! module doc\ndiagnostic(off, derivative_uniformity);\nalias shading = f32; const SHADING_LIMIT: f32 = 3.0e38f;\n@fragment fn fs() -> @location(0) vec4<f32> { return vec4<f32>(f32(shading(1.0))); }";
        let out = specialize(with_diag, wgpu::Features::SHADER_F16);
        assert!(out.starts_with("//! module doc\nenable f16; diagnostic(off"));
        assert!(out.contains("alias shading = f16;"));
        assert!(out.contains("const SHADING_LIMIT: f32 = 3.0e38f;"));

        // Existing `enable clip_distances, f16;` after `diagnostic` / `requires` is not duplicated.
        let already = "diagnostic(off, derivative_uniformity);\nrequires readonly_and_readwrite_storage_textures;\nenable clip_distances, f16;\nalias shading = f32;\n@fragment fn fs() -> @location(0) vec4<f32> { return vec4<f32>(1.0); }";
        let out = specialize(already, wgpu::Features::SHADER_F16);
        assert_eq!(out.matches("enable ").count(), 1, "{out}");
        assert!(matches!(out, Cow::Borrowed(_)));

        // Block comment edge boundaries: `/*/` does not close; `/*/*/` nests one level deeper.
        let tricky_comments = "/*/ alias shading = f32; */ /*/*/ alias shading = f32; */ still comment */\nalias shading = f32;\n@fragment fn fs() -> @location(0) vec4<f32> { return vec4<f32>(f32(shading(1.0))); }";
        let out = specialize(tricky_comments, wgpu::Features::SHADER_F16);
        assert!(out.starts_with("/*/ alias shading = f32; */ /*/*/ alias shading = f32; */ still comment */\nenable f16; alias shading = f16;"), "{out}");

        // Non-LF WGSL line breaks (`\r\n` and `\u{2028}`) terminate line comments and are preserved in blanking.
        let breaks = "// comment with alias shading = f32;\r\n// next\u{2028}alias shading = f32;\r\n@fragment @early_depth_test(\r\nforce\u{2028}) fn fs() -> @location(0) vec4<f32> { return vec4<f32>(f32(shading(1.0))); }";
        let out = specialize(breaks, wgpu::Features::SHADER_F16);
        assert!(out.contains("enable f16; alias shading = f16;"), "{out}");
        assert!(!out.contains("early_depth_test"), "{out}");
        assert_eq!(out.matches("\r\n").count(), breaks.matches("\r\n").count());
        assert_eq!(
            out.matches('\u{2028}').count(),
            breaks.matches('\u{2028}').count()
        );

        // Tightly adjacent tokens around @early_depth_test with internal comment and newlines.
        let tight = "@fragment@early_depth_test(/* mode */\n  force\n)fn fs() -> @location(0) vec4<f32> { return vec4<f32>(1.0); }";
        let out = specialize(tight, wgpu::Features::empty());
        assert_eq!(out.lines().count(), tight.lines().count());
        assert!(!out.contains("early_depth_test"), "{out}");
        assert!(
            out.contains("@fragment ") && out.contains(" fn fs()"),
            "{out}"
        );

        // Attribute at byte 0 alongside f16 specialization (non-overlapping edit at offset 0).
        let attr_first = "@early_depth_test(force) @fragment fn fs() -> @location(0) vec4<f32> { return vec4<f32>(f32(shading(1.0))); }\nalias shading = f32;";
        let out = specialize(attr_first, wgpu::Features::SHADER_F16);
        assert!(out.starts_with("enable f16; "));
        assert!(!out.contains("early_depth_test"), "{out}");
        assert!(out.contains("alias shading = f16;"), "{out}");

        // Plain shader without `alias shading = f32;` does not receive `enable f16;`.
        let plain = "@fragment fn fs() -> @location(0) vec4<f32> { return vec4<f32>(1.0); }";
        assert!(matches!(specialize(plain, ALL), Cow::Borrowed(_)));
    }

    #[test]
    fn only_the_frame_prelude_owns_the_specular_limit() {
        for literal in ["65504.001f", "0x10000u", "0x1p16f", "512.0"] {
            let custom = format!("const SHADING_LIMIT = {literal};");
            let src = format!("alias shading = f32; {custom}");
            let out = specialize(&src, ALL);
            assert!(out.contains("alias shading = f16;"));
            assert!(out.contains(&custom), "{out}");
        }
        for shadow in [
            "alias f16 = u32; alias shading = f32;",
            "alias shading = f32; alias f16 = u32;",
            "alias shading = f32; alias f32 = u32;",
        ] {
            assert_eq!(specialize(shadow, ALL), shadow);
        }
        let nested = "alias shading = f32; fn f() { const SHADING_LIMIT = 3.0e38; }";
        assert!(specialize(nested, ALL).contains("3.0e38"));
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn all_four_variants_validate_under_exact_naga_capabilities() {
        use exact_gpu_reflect::naga;
        let base_caps = naga::valid::Capabilities::MULTISAMPLED_SHADING
            | naga::valid::Capabilities::CUBE_ARRAY_TEXTURES
            | naga::valid::Capabilities::SHADER_FLOAT16_IN_FLOAT32;

        exact_gpu_reflect::reflect("hook", HOOK_SHADER).unwrap();
        for features in [
            wgpu::Features::empty(),
            wgpu::Features::SHADER_F16,
            wgpu::Features::SHADER_EARLY_DEPTH_TEST,
            ALL,
        ] {
            let source = specialize(HOOK_SHADER, features);
            let mut caps = base_caps;
            if features.contains(wgpu::Features::SHADER_F16) {
                caps |= naga::valid::Capabilities::SHADER_FLOAT16;
            }
            if features.contains(wgpu::Features::SHADER_EARLY_DEPTH_TEST) {
                caps |= naga::valid::Capabilities::EARLY_DEPTH_TEST;
            }
            let mut opts = naga::front::wgsl::Options::new();
            opts.capabilities = caps;
            let module = naga::front::wgsl::Frontend::new_with_options(opts)
                .parse(&source)
                .unwrap_or_else(|e| panic!("{features:?}:\n{}", e.emit_to_string(&source)));
            naga::valid::Validator::new(naga::valid::ValidationFlags::all(), caps)
                .validate(&module)
                .unwrap_or_else(|e| panic!("{features:?}:\n{}", e.emit_to_string(&source)));
        }
    }
}
