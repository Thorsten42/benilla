// The cloud dome. Its colour is CPU-side as in the reference: the kernel's `0x6cfb00` port builds
// the image the reference binds as its texture (`0x58ac70`). This stage applies the dome's rim
// fade (`0x6d0530`) and blends the raw gamma texels premultiplied. Depth is the far pin in
// `sky_vertex.wesl`.

import bevy_pbr::render::forward_io::VertexOutput;

// tortoise: `crate::clouds::fine`; all nought is the reference.
struct Fine {
    lit: vec4<f32>,
    shade: vec4<f32>,
    wind: vec4<f32>,
}

@group(constants::MATERIAL_BIND_GROUP) @binding(100) var cloud_tex: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(101) var cloud_samp: sampler;
@group(constants::MATERIAL_BIND_GROUP) @binding(102) var<uniform> fine: Fine;

fn dot_hash(at: vec2<i32>, seed: i32) -> f32 {
    var h = u32(at.x) * 374761393u + u32(at.y) * 668265263u + u32(seed) * 1274126177u;
    h = (h ^ (h >> 13u)) * 1274126177u;
    return f32((h ^ (h >> 16u)) & 0xffffffu) / 16777216.0;
}

fn soft_noise(p: vec2<f32>, seed: i32) -> f32 {
    let c = vec2<i32>(floor(p));
    let f = fract(p);
    let s = f * f * f * (f * (f * 6.0 - 15.0) + 10.0);
    let low = mix(dot_hash(c, seed), dot_hash(c + vec2<i32>(1, 0), seed), s.x);
    let top = mix(dot_hash(c + vec2<i32>(0, 1), seed), dot_hash(c + vec2<i32>(1, 1), seed), s.x);
    return mix(low, top, s.y);
}

// Soft noise of `sizes` sizes, each turned against the one before, 0 to 1.
fn heaps(at: vec2<f32>, sizes: i32, first: i32) -> f32 {
    var p = at;
    var sum = 0.0;
    var all = 0.0;
    var w = 1.0;
    for (var i = 0; i < sizes; i = i + 1) {
        sum += w * soft_noise(p, first + i);
        all += w;
        w *= 0.52;
        p = vec2<f32>(0.7961 * p.x - 0.6052 * p.y, 0.6052 * p.x + 0.7961 * p.y) * 2.03
            + vec2<f32>(17.3, 9.1);
    }
    return sum / all;
}

// [`heaps`] of three sizes in x and of five in y, whose first three are the same ones: worked out
// once for both.
fn heaps_both(at: vec2<f32>, first: i32) -> vec2<f32> {
    var p = at;
    var sum = 0.0;
    var all = 0.0;
    var w = 1.0;
    var three = 0.0;
    for (var i = 0; i < 5; i = i + 1) {
        sum += w * soft_noise(p, first + i);
        all += w;
        if (i == 2) {
            three = sum / all;
        }
        w *= 0.52;
        p = vec2<f32>(0.7961 * p.x - 0.6052 * p.y, 0.6052 * p.x + 0.7961 * p.y) * 2.03
            + vec2<f32>(17.3, 9.1);
    }
    return vec2<f32>(three, sum / all);
}

// The sheet's texel at `uv` broken up into heaps, lit from the light's side.
fn heaped(texel: vec4<f32>, uv: vec2<f32>) -> vec4<f32> {
    // So thin a sheet reaches no heap's edge (0.12), whatever the noise: the most is 3.5 times it.
    if (texel.a * 3.5 < 0.119) {
        return vec4<f32>(0.0);
    }
    let p = (uv + fine.wind.xy) * 22.0;
    let bend = vec2<f32>(heaps(p * 0.5 + vec2<f32>(3.0, 8.0), 2, 50), heaps(p * 0.5 + vec2<f32>(31.0, 18.0), 2, 60));
    let q = p + (bend - 0.5) * 1.4;
    let both = heaps_both(q, 20);
    let n = both.y;
    let body = texel.a + (n - 0.5) * 1.25 * min(texel.a * 4.0, 1.0);
    let a = smoothstep(0.12, 0.62, body);
    // A gap between the heaps: nothing is drawn there, so its light is not asked for.
    if (a <= 0.0) {
        return vec4<f32>(0.0);
    }
    let toward = both.x - heaps(q + 0.154 * fine.wind.zw, 3, 20);
    let light = clamp(0.62 + 2.4 * toward - 0.5 * max(body - 0.45, 0.0) + 0.35 * (n - 0.5), 0.0, 1.0);
    let own = min(texel.rgb * (0.8 + 0.36 * light), vec3<f32>(1.0));
    let hour = mix(fine.shade.rgb, fine.lit.rgb, light);
    return vec4<f32>(mix(own, hour, fine.lit.w), a * mix(1.0, 0.86, fine.lit.w));
}

@fragment
fn fragment(in: VertexOutput) -> @location(0) vec4<f32> {
    var texel = textureSample(cloud_tex, cloud_samp, in.uv);
    if (fine.shade.w > 0.5 && texel.a > 0.0) {
        texel = heaped(texel, in.uv);
    }
    var a = texel.a;
    @if(VERTEX_COLORS)
    a *= in.color.a; // the dome's rim fade (ring alphas)
    // Premultiplied gamma blend; the RGB is already the reference's byte math.
    return vec4<f32>(texel.rgb * a, a);
}
