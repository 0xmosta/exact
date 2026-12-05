//! Runtime WGSL specialization for optional `SHADER_F16` and
//! `SHADER_EARLY_DEPTH_TEST` device features.
//!
//! Shares its dependency-free lexical core with `exact-gpu-reflect` so native
//! and web (`wasm32`) GPU modules never need `naga` to specialize shaders.

#[path = "../../reflect/src/specialize.rs"]
mod lexer;

use crate::wgpu;
use std::borrow::Cow;

/// Specialize WGSL `source` for the optional features granted on a device:
///
/// - `Features::SHADER_F16`: when `source` declares module-scope
///   `alias shading = f32;` (as `exact-game-render`'s `frame.wgsl` does),
///   inserts `enable f16; ` (unless already enabled), switches
///   `alias shading = f16;`, and clamps module-scope `const SHADING_LIMIT`
///   above `f16`'s finite range (`65504.0`) to `2048.0` (or `2048` for an
///   untyped integer literal). When `SHADER_F16` is absent,
///   `alias shading = f32;` stays unchanged.
/// - `Features::SHADER_EARLY_DEPTH_TEST`: preserves `@early_depth_test(...)`
///   attributes when granted, and blanks them (preserving line numbers) when
///   absent so the shader stays valid portable WGSL on every backend.
///
/// This function performs lexical rewriting only; it does not parse or validate
/// WGSL. Shaders using `alias shading = f32;` must keep `shading` out of
/// uniform/storage buffers, stage I/O, and overrides (preserving the Android
/// Adreno `f32` uniform invariant and cross-mode layouts) and convert
/// explicitly between `shading` and `f32`. Registered shaders are verified
/// automatically by `exact-gpu-reflect` at build time and by [`set_shader`] on
/// native hosts.
///
/// Rewrites operate on WGSL tokens outside comments (including nested block
/// comments) and preserve line numbers. Returns [`Cow::Borrowed`] when no
/// rewrite is needed.
///
/// [`set_shader`]: crate::shaders::set_shader
pub fn specialize(source: &str, features: wgpu::Features) -> Cow<'_, str> {
    lexer::specialize_wgsl(
        source,
        features.contains(wgpu::Features::SHADER_F16),
        features.contains(wgpu::Features::SHADER_EARLY_DEPTH_TEST),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: wgpu::Features =
        wgpu::Features::SHADER_F16.union(wgpu::Features::SHADER_EARLY_DEPTH_TEST);

    const HOOK_SHADER: &str = r#"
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
        assert!(out.contains("const SHADING_LIMIT: f32 = 2048.0f;"));

        // Existing `enable clip_distances, f16;` after `diagnostic` / `requires` is not duplicated.
        let already = "diagnostic(off, derivative_uniformity);\nrequires readonly_and_readwrite_storage_textures;\nenable clip_distances, f16;\nalias shading = f32;\n@fragment fn fs() -> @location(0) vec4<f32> { return vec4<f32>(1.0); }";
        let out = specialize(already, wgpu::Features::SHADER_F16);
        assert_eq!(out.matches("enable ").count(), 1, "{out}");
        assert!(out.contains("alias shading = f16;"));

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
    fn clamps_shading_limit_literals_and_respects_scope_and_order() {
        // `const SHADING_LIMIT` before `alias shading = f32;` is clamped; function-scope is untouched.
        let ordered = concat!(
            "const SHADING_LIMIT = 3.0e38;\n",
            "alias shading = f32;\n",
            "@fragment fn fs() -> @location(0) vec4<f32> {\n",
            "    const SHADING_LIMIT = 3.0e38;\n",
            "    return vec4<f32>(f32(shading(min(1.0, SHADING_LIMIT))));\n",
            "}\n",
        );
        let out = specialize(ordered, wgpu::Features::SHADER_F16);
        assert!(
            out.contains("enable f16; const SHADING_LIMIT = 2048.0;"),
            "{out}"
        );
        assert!(
            out.contains("    const SHADING_LIMIT = 3.0e38;"),
            "function-scope constant must stay untouched:\n{out}"
        );

        // Custom tighter limit and non-matching alias names are untouched.
        let custom =
            "alias shading_mode = f32;\nalias shading = f32;\nconst SHADING_LIMIT = 512.0;";
        let out = specialize(custom, wgpu::Features::SHADER_F16);
        assert!(out.contains("alias shading_mode = f32;"), "{out}");
        assert!(out.contains("alias shading = f16;"), "{out}");
        assert!(out.contains("const SHADING_LIMIT = 512.0;"), "{out}");

        // Every literal form above 65504.0 (typed `: shading`, `: f32`, untyped, decimal int,
        // hex int including trailing hex digit `f`, hex float) vs values at/below 65504.0.
        let cases = [
            (
                "const SHADING_LIMIT: shading = 3.0e38f;",
                "const SHADING_LIMIT: shading = 2048.0;",
            ),
            (
                "const SHADING_LIMIT: shading = 100000;",
                "const SHADING_LIMIT: shading = 2048.0;",
            ),
            (
                "const SHADING_LIMIT: shading = 0x1p16f;",
                "const SHADING_LIMIT: shading = 2048.0;",
            ),
            (
                "const SHADING_LIMIT: f32 = 100000;",
                "const SHADING_LIMIT: f32 = 2048.0;",
            ),
            (
                "const SHADING_LIMIT: f32 = 0x1p16f;",
                "const SHADING_LIMIT: f32 = 2048.0f;",
            ),
            (
                "const SHADING_LIMIT = 100000;",
                "const SHADING_LIMIT = 2048;",
            ),
            (
                "const SHADING_LIMIT = 0x1000f;",
                "const SHADING_LIMIT = 2048;",
            ),
            (
                "const SHADING_LIMIT = 0x1ff;",
                "const SHADING_LIMIT = 0x1ff;",
            ),
            (
                "const SHADING_LIMIT = 0x1.0p20;",
                "const SHADING_LIMIT = 2048.0;",
            ),
            (
                "const SHADING_LIMIT = 0x1p16f;",
                "const SHADING_LIMIT = 2048.0f;",
            ),
            (
                "const SHADING_LIMIT = 0x1.ffcp15;",
                "const SHADING_LIMIT = 0x1.ffcp15;",
            ),
            (
                "const SHADING_LIMIT = 0x1.ffdp15;",
                "const SHADING_LIMIT = 2048.0;",
            ),
        ];
        for (decl, expected) in cases {
            let src = format!(
                "alias shading = f32;\n{decl}\n@fragment fn fs() -> @location(0) vec4<f32> {{ let v = shading(min(1.0, SHADING_LIMIT)); return vec4<f32>(f32(v)); }}"
            );
            let out = specialize(&src, wgpu::Features::SHADER_F16);
            assert!(out.contains(expected), "decl `{decl}` ->\n{out}");
            #[cfg(not(target_arch = "wasm32"))]
            {
                exact_gpu_reflect::interface_digest(&src)
                    .unwrap_or_else(|e| panic!("reflect failed for `{decl}`: {e}"));
            }
        }

        // Large abstract hex floats (valid in WGSL, `total_exp > 1020`), oversized
        // decimal/hex literals overflowing f64 to +inf, and exponentless hex floats.
        let large_cases = [
            (
                "const SHADING_LIMIT = 0x1p1021;",
                "const SHADING_LIMIT = 2048.0;",
            ),
            (
                "const SHADING_LIMIT = 0x1p2000;",
                "const SHADING_LIMIT = 2048.0;",
            ),
            (
                "const SHADING_LIMIT = 1e400;",
                "const SHADING_LIMIT = 2048.0;",
            ),
            (
                "const SHADING_LIMIT: f32 = 1e400f;",
                "const SHADING_LIMIT: f32 = 2048.0f;",
            ),
            (
                "const SHADING_LIMIT = 0x10000.0;",
                "const SHADING_LIMIT = 2048.0;",
            ),
            (
                "const SHADING_LIMIT = 0x100.f;",
                "const SHADING_LIMIT = 0x100.f;",
            ),
        ];
        for (decl, expected) in large_cases {
            let src = format!(
                "alias shading = f32;\n{decl}\n@fragment fn fs() -> @location(0) vec4<f32> {{ return vec4<f32>(f32(shading(1.0))); }}"
            );
            let out = specialize(&src, wgpu::Features::SHADER_F16);
            assert!(out.contains(expected), "decl `{decl}` ->\n{out}");
        }
        // `0x1p1021` is a valid finite WGSL abstract float (when not forced to f32) and
        // validates in both f32 and f16 modes.
        #[cfg(not(target_arch = "wasm32"))]
        {
            let valid_large = "alias shading = f32;\nconst SHADING_LIMIT = 0x1p1021;\n@fragment fn fs() -> @location(0) vec4<f32> { return vec4<f32>(f32(shading(1.0))); }";
            exact_gpu_reflect::interface_digest(valid_large).unwrap();
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn all_four_variants_validate_under_exact_naga_capabilities_with_identical_reflection() {
        use exact_gpu_reflect::naga;
        let base_caps = naga::valid::Capabilities::MULTISAMPLED_SHADING
            | naga::valid::Capabilities::CUBE_ARRAY_TEXTURES
            | naga::valid::Capabilities::SHADER_FLOAT16_IN_FLOAT32;

        let (expected_rust, expected_digest) =
            exact_gpu_reflect::reflect_with_digest("hook", HOOK_SHADER).unwrap();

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

            let (rust, digest) = exact_gpu_reflect::reflect_with_digest("hook", &source).unwrap();
            assert_eq!(digest, expected_digest, "{features:?}");
            assert_eq!(rust, expected_rust, "{features:?}");
        }
    }
}
