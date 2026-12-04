/// Packed shader pieces (build.rs strips comments, keeping line numbers). Each
/// assembled module is a list of these, never an edited string.
macro_rules! piece {
    ($name:literal) => {
        include_str!(concat!(env!("OUT_DIR"), "/", $name, ".wgsl"))
    };
}
const FRAME: &str = piece!("frame");
/// A quad module as build.rs assembled and validated it (quads.rs): `base`
/// `particle` (dots) or `sprite` (textured quads), `kind` `plain`, `soft`,
/// `count` or `soft_count` (a look frame's probe variants), at `samples` 1 or 4.
pub(crate) fn quad_module(base: &str, kind: &str, samples: u32) -> &'static str {
    macro_rules! quads {
        ($($name:literal)*) => {
            match format!("{base}_{kind}_{samples}").as_str() {
                $($name => include_str!(concat!(env!("OUT_DIR"), "/quad/", $name, ".wgsl")),)*
                other => unreachable!("no quad module {other}"),
            }
        };
    }
    quads!(
        "particle_plain_1" "particle_soft_1" "particle_count_1" "particle_soft_count_1"
        "sprite_plain_1" "sprite_soft_1" "sprite_count_1" "sprite_soft_count_1"
        "particle_plain_4" "particle_soft_4" "particle_count_4" "particle_soft_count_4"
        "sprite_plain_4" "sprite_soft_4" "sprite_count_4" "sprite_soft_count_4"
    )
}
/// Every quad module, as the renderer compiles it.
#[cfg(test)]
fn quad_sources() -> Vec<String> {
    let mut out = Vec::new();
    for samples in [1, 4] {
        for base in ["particle", "sprite"] {
            for kind in ["plain", "soft", "count", "soft_count"] {
                out.push(quad_module(base, kind, samples).to_string());
            }
        }
    }
    out
}
pub(crate) const OCCLUSION: &str = piece!("occlusion");
pub(crate) const SHADOW_SEED: &str = piece!("shadow_seed");

/// The occlusion pass's depth-only vertex shader (occlusion.rs).
pub(crate) fn occluder_source() -> String {
    [FRAME, TRANSFORM, piece!("occluder")].concat()
}
const TRANSFORM: &str = piece!("transform");
const SHADOW_SAMPLE: &str = piece!("shadow_sample");
const NO_SHADOW_SAMPLE: &str = piece!("no_shadow_sample");
const IBL: &str = piece!("ibl");
const FORWARD: &str = piece!("forward");
const LIGHTS: &str = piece!("lights");
const FADE: &str = piece!("fade");
const TONE: &str = piece!("tone");
const MODEL: &str = piece!("model");
const CAUSTICS: &str = piece!("caustics");
/// The water's surface and its shafts (water.rs).
pub(crate) fn water_source() -> String {
    [FRAME, TONE, piece!("sky"), CAUSTICS, piece!("water")].concat()
}
pub(crate) fn shafts_source() -> String {
    [FRAME, CAUSTICS, piece!("shafts")].concat()
}
/// The environment prefilter, a standalone module (ibl.rs).
pub(crate) const ENVIRONMENT: &str = piece!("environment");

/// frame.wgsl's declaration of the surface colour's float, and its half
/// precision form, which caps a specular peak at 2048 to keep it finite.
const SHADING_F32: &str = "alias shading = f32; const SHADING_LIMIT = 3.0e38;";
const SHADING_F16: &str = "alias shading = f16; const SHADING_LIMIT = 2048.0;";
/// A forward module with its surface colour arithmetic in half precision, for
/// a device with SHADER_F16: a mobile GPU runs it at twice the rate in half the
/// registers. Positions, depth, directions and shadows stay f32 (frame.wgsl).
pub(crate) fn half_precision(source: &str) -> String {
    assert!(
        source.contains(SHADING_F32),
        "a forward module declares `shading`"
    );
    format!("enable f16;\n{}", source.replace(SHADING_F32, SHADING_F16))
}

/// `early`: with the forced-early-depth entry points (`forward_early.wgsl`), which
/// need the device's SHADER_EARLY_DEPTH_TEST.
pub(crate) fn primitive_forward_source(early: bool) -> String {
    let forward_early = if early { piece!("forward_early") } else { "" };
    [
        FRAME,
        CAUSTICS,
        TRANSFORM,
        SHADOW_SAMPLE,
        IBL,
        FADE,
        LIGHTS,
        TONE,
        FORWARD,
        forward_early,
    ]
    .concat()
}

pub(crate) fn shadow_source() -> String {
    [FRAME, TRANSFORM, FADE, piece!("shadow")].concat()
}

pub(crate) fn sky_source() -> String {
    [FRAME, TONE, piece!("sky")].concat()
}

pub(crate) fn tone_source() -> String {
    [FRAME, TONE, piece!("tonemap")].concat()
}

pub(crate) fn bloom_source() -> String {
    [FRAME, piece!("bloom")].concat()
}

/// The PBR module with the forced-early-depth entry points.
#[cfg(test)]
pub(crate) fn early_forward_source() -> String {
    primitive_forward_source(true)
}

#[cfg(test)]
pub(crate) fn shader_sources() -> Vec<String> {
    let mut all = vec![
        primitive_forward_source(false),
        shadow_source(),
        sky_source(),
        tone_source(),
        bloom_source(),
        model_source(false),
        model_source(true),
        cull_source(),
        ENVIRONMENT.into(),
        outline_source(),
        SHADOW_SEED.into(),
        water_source(),
        depth_source(&shafts_source(), 1),
        shafts_source(),
    ];
    all.extend(quad_sources());
    all
}

/// Frustum culling reuses the scene's transform bindings (0-5) in compute.
pub(crate) fn cull_source() -> String {
    [FRAME, TRANSFORM, piece!("cull")].concat()
}

#[cfg(test)]
pub(crate) fn model_source(shadow: bool) -> String {
    model_sources(shadow, false)
}

pub(crate) fn model_sources(shadow: bool, early: bool) -> String {
    // Separate entry points leave the primitive path free of texture bindings/samples.
    // Group 1 is the cascade camera in shadow passes, so sampling is stubbed there.
    let (sample, tail) = if shadow {
        (NO_SHADOW_SAMPLE, piece!("model_shadow"))
    } else {
        (SHADOW_SAMPLE, "")
    };
    [
        FRAME,
        CAUSTICS,
        TRANSFORM,
        sample,
        IBL,
        FADE,
        LIGHTS,
        TONE,
        FORWARD,
        piece!("model_vertex"),
        MODEL,
        tail,
        if early && !shadow {
            piece!("model_early")
        } else {
            ""
        },
    ]
    .concat()
}

/// A single-sample depth load uses mip zero where MSAA uses sample zero.
pub(crate) fn depth_source(source: &str, samples: u32) -> String {
    if samples == 1 {
        source
            .replace("texture_depth_multisampled_2d", "texture_depth_2d")
            .replace("textureNumSamples(depth)", "1u")
    } else {
        source.into()
    }
}

pub(crate) fn outline_source() -> String {
    [
        FRAME,
        TRANSFORM,
        FADE,
        TONE,
        piece!("model_vertex"),
        piece!("outline"),
    ]
    .concat()
    .replace(
        "const OUTLINE_OFFSET: bool = false;",
        "const OUTLINE_OFFSET: bool = true;",
    )
}
