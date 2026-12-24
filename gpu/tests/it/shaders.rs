//! The shader registry (LLP 1030 D8): a shader is admitted at the interface
//! the binary binds and refused off it, by name, with the registry left as
//! it was; the generation moves on every admission; the module names what
//! is missing.

use exact_gpu::shaders::{missing, set_shader, shader_generation, shader_module, shader_source};
use exact_gpu::wgpu;

const FS: &str = "@fragment fn fs() -> @location(0) vec4<f32> { return vec4<f32>(1.0); }";

#[test]
fn a_shader_is_registered_at_its_interface_and_refused_off_it() {
    let digest = exact_gpu::shaders::interface_digest(FS).unwrap();
    let before = shader_generation();
    set_shader("t_ok", FS.into(), Some(digest)).unwrap();
    assert!(
        shader_generation() > before,
        "an admission moves the generation"
    );
    assert_eq!(shader_source("t_ok").as_deref(), Some(FS));
    let generation = shader_generation();
    // A body-only edit can require f16 without changing the interface.
    let half_only = "enable f16; @fragment fn fs() -> @location(0) vec4f {
        let c: f16 = 0.5h;
        return vec4f(f32(c));
    }";
    let e = set_shader("t_ok", half_only.into(), Some(digest)).unwrap_err();
    assert!(e.contains("t_ok") && e.contains("f16"), "{e}");
    assert_eq!(shader_source("t_ok").as_deref(), Some(FS));
    assert_eq!(shader_generation(), generation);
    // Another output location is another interface.
    let e = set_shader(
        "t_ok",
        "@fragment fn fs() -> @location(1) vec4<f32> { return vec4<f32>(1.0); }".into(),
        Some(digest),
    )
    .unwrap_err();
    assert!(e.contains("`t_ok`") && e.contains("interface"), "{e}");
    assert_eq!(
        shader_source("t_ok").as_deref(),
        Some(FS),
        "the refusal left the registry as it was"
    );
    assert_eq!(shader_generation(), generation, "and moved nothing");
    // A shader that does not validate names its line.
    let e = set_shader(
        "t_bad",
        "@fragment fn fs() -> @location(0) vec4<f32> {\n    return 1;\n}".into(),
        None,
    )
    .unwrap_err();
    assert!(e.contains("does not validate") && e.contains(":2:"), "{e}");
    assert!(shader_source("t_bad").is_none());
    // With no expectation, any valid text is admitted.
    set_shader("t_free", FS.into(), None).unwrap();
    // What a module refuses to create surfaces over.
    assert!(missing(&[("t_ok", digest)]).is_none());
    assert!(missing(&[("t_ok", digest), ("t_none", 1)])
        .unwrap()
        .contains("`t_none`"));
    assert!(missing(&[("t_ok", digest ^ 1)]).unwrap().contains("`t_ok`"));
    // The descriptor a generated `module()` returns is the registered text.
    match shader_module("t_ok").source {
        wgpu::ShaderSource::Wgsl(text) => assert_eq!(&*text, FS),
        _ => panic!("WGSL"),
    }
    match shader_module("t_never").source {
        wgpu::ShaderSource::Wgsl(text) => assert_eq!(&*text, "", "empty until registered"),
        _ => panic!("WGSL"),
    }
    // Preparation validates without publishing; complete replacement evicts
    // omitted sources, including a source that was previously registered.
    let before = shader_generation();
    exact_gpu::shaders::validate_shader("t_next", FS, Some(digest)).unwrap();
    assert_eq!(shader_generation(), before);
    assert!(shader_source("t_next").is_none());
    exact_gpu::shaders::clear_shaders();
    assert!(shader_source("t_ok").is_none());
    assert!(missing(&[("t_ok", digest)]).is_some());
    set_shader("t_ok", FS.replace("1.0", "0.5"), Some(digest)).unwrap();
    assert!(shader_source("t_ok").unwrap().contains("0.5"));

    // A prelude can define shading in a shader that only ever uses f32.
    let plain = "alias shading = f32;
        @fragment fn fs(@builtin(position) p: vec4f) -> @location(0) vec4f {
            let x: shading = p.x;
            return vec4f(x);
        }";
    set_shader("t_plain", plain.into(), None).unwrap();
    let desc = exact_gpu::shaders::shader_module_for("t_plain", wgpu::Features::SHADER_F16);
    let wgpu::ShaderSource::Wgsl(text) = desc.source else {
        panic!("WGSL")
    };
    assert_eq!(text, plain);

    // Compiling any of the four variants leaves the registered interface intact.
    let hook = concat!(
        "// exact:optional-features\n",
        "alias shading = f32; const SHADING_LIMIT = 3.0e38;\n",
        "struct Params { tint: vec4<f32> }\n",
        "@group(0) @binding(0) var<uniform> params: Params;\n",
        "@fragment @early_depth_test(force)\n",
        "fn fs() -> @location(0) vec4<f32> {\n",
        "    let c = vec3<shading>(params.tint.rgb) * shading(min(1.0, SHADING_LIMIT));\n",
        "    return vec4<f32>(vec3<f32>(c), params.tint.a);\n",
        "}\n",
    );
    let hook_digest = exact_gpu::shaders::interface_digest(hook).unwrap();
    set_shader("t_opt", hook.into(), Some(hook_digest)).unwrap();
    // Baseline `shader_module` strips `@early_depth_test` and keeps `f32` shading.
    match shader_module("t_opt").source {
        wgpu::ShaderSource::Wgsl(text) => {
            assert!(!text.contains("enable f16;"), "{text}");
            assert!(!text.contains("@early_depth_test"), "{text}");
            assert!(text.contains("alias shading = f32;"), "{text}");
        }
        _ => panic!("WGSL"),
    }
    for features in [
        wgpu::Features::empty(),
        wgpu::Features::SHADER_F16,
        wgpu::Features::SHADER_EARLY_DEPTH_TEST,
        wgpu::Features::SHADER_F16 | wgpu::Features::SHADER_EARLY_DEPTH_TEST,
    ] {
        let desc = exact_gpu::shaders::shader_module_for("t_opt", features);
        let wgpu::ShaderSource::Wgsl(text) = desc.source else {
            panic!("WGSL");
        };
        assert_eq!(
            text.contains("enable f16;"),
            features.contains(wgpu::Features::SHADER_F16),
            "{features:?}: {text}"
        );
        assert_eq!(
            text.contains("@early_depth_test(force)"),
            features.contains(wgpu::Features::SHADER_EARLY_DEPTH_TEST),
            "{features:?}: {text}"
        );
        assert_eq!(
            exact_gpu::shaders::shader_digest("t_opt"),
            Some(hook_digest)
        );
    }

    // `alias shading = f32;` leaking into a uniform or failing under f16 is refused at admission.
    let bad_shading_uniform = "// exact:optional-features\nalias shading = f32;\nstruct U { c: vec4<shading> }\n@group(0) @binding(0) var<uniform> u: U;\n@fragment fn fs() -> @location(0) vec4<f32> { return vec4<f32>(u.c); }";
    let err = set_shader("t_bad_shading_uniform", bad_shading_uniform.into(), None).unwrap_err();
    assert!(
        err.contains("SHADER_F16") && err.contains("uniform"),
        "{err}"
    );
    let bad_shading_type = "// exact:optional-features\nalias shading = f32;\n@fragment fn fs() -> @location(0) vec4<f32> { let x: vec3<shading> = vec3<f32>(1.0); return vec4<f32>(vec3<f32>(x), 1.0); }";
    let err = set_shader("t_bad_shading_type", bad_shading_type.into(), None).unwrap_err();
    assert!(err.contains("SHADER_F16"), "{err}");
}
