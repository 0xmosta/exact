@group(0) @binding(0) var color: texture_2d<f32>;
@group(0) @binding(1) var depth: texture_2d<f32>;
@group(0) @binding(2) var opaque_depth: texture_2d<f32>;

@vertex fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4f {
    let p = vec2f(f32((i << 1u) & 2u), f32(i & 2u));
    return vec4f(p * 2.0 - 1.0, 0.3, 1.0);
}

@fragment fn surface(@builtin(position) p: vec4f) -> @location(0) vec4f {
    let c = textureLoad(color, vec2i(p.xy), 0);
    let d = textureLoad(depth, vec2i(p.xy), 0).r;
    // The glass dims the glow below the bloom threshold.
    return vec4f(c.r * 0.2, select(0.0, 0.2, d > 0.0), 0.6, 1.0);
}

@fragment fn post(@builtin(position) p: vec4f) -> @location(0) vec4f {
    let xy = vec2u(p.xy);
    let c = textureLoad(color, xy, 0);
    // A missing depth input binds a single zero texel.
    let d = textureLoad(depth, min(xy, textureDimensions(depth) - 1u), 0).r;
    let od = textureLoad(opaque_depth, min(xy, textureDimensions(opaque_depth) - 1u), 0).r;
    return vec4f(c.r, c.g + select(0.25, 0.5, d > 0.0), c.b + select(0.0, 0.35, od > 0.0), 1.0);
}
