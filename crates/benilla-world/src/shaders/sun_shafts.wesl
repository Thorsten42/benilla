// tortoise: sunbeams. Where land, trees and houses stand before the sun, its light falls past
// them in shafts. Three passes on the world view, after the upscaler and before the glow: a march
// at a quarter of the size that asks, for each pixel, how much open sky lies on the way to the
// sun (`fs_march`), a softening of that at the same size (`fs_soft`), and an add of it onto the
// frame in the sun's colour (`fs_add`). The frame is gamma bytes here, as in the glow. Off
// (`sunShafts` 0) none runs.

import bevy_core_pipeline::fullscreen_vertex_shader::FullscreenVertexOutput;

struct Shafts {
    // xy = the sun on the screen (uv), z = strength, w = the picture's width over its height.
    sun: vec4<f32>,
    // rgb = the beams' colour.
    colour: vec4<f32>,
    // xyz = the eye in the world, w = how far above the horizon a ray counts as sky (its sine).
    eye: vec4<f32>,
    // x = how much of the way to the sun a pixel looks along, y = what each step further on
    // counts, z = how far from the sun the beams reach, in picture heights, w = what bare sky
    // takes of the beams.
    tune: vec4<f32>,
    world_from_clip: mat4x4<f32>,
}

@group(0) @binding(0) var depth: texture_depth_2d;
@group(0) @binding(1) var<uniform> shafts: Shafts;

const STEPS: i32 = 28;

// Bevy's interleaved gradient noise, for where a pixel's march starts: banding becomes grain.
fn grain(at: vec2<f32>) -> f32 {
    return fract(52.9829189 * fract(dot(at, vec2<f32>(0.06711056, 0.00583715))));
}

// 1 where the frame shows open sky at `uv`: nothing drawn there (depth 0, the far end of a
// reversed depth) and the eye looking above the horizon, since water writes no depth and a far
// sea would count as sky.
fn sky(uv: vec2<f32>) -> f32 {
    let c = clamp(uv, vec2<f32>(0.0), vec2<f32>(1.0));
    let size = vec2<f32>(textureDimensions(depth));
    let d = textureLoad(depth, vec2<i32>(min(c * size, size - vec2<f32>(1.0))), 0);
    if (d > 1.0e-6) {
        return 0.0;
    }
    let ndc = vec2<f32>(c.x * 2.0 - 1.0, 1.0 - c.y * 2.0);
    let far = shafts.world_from_clip * vec4<f32>(ndc, 1.0, 1.0);
    let ray = normalize(far.xyz / far.w - shafts.eye.xyz);
    return step(shafts.eye.w, ray.y);
}

// r = the beams' light, g = whether the frame shows open sky here, for the add's share.
@fragment
fn fs_march(in: FullscreenVertexOutput) -> @location(0) vec4<f32> {
    // The beams fade with the distance from the sun on the screen, a circle on any picture;
    // past it there is nothing to march for.
    let off = (in.uv - shafts.sun.xy) * vec2<f32>(shafts.sun.w, 1.0);
    let near = 1.0 - clamp(length(off) / shafts.tune.z, 0.0, 1.0);
    let open = sky(in.uv);
    if (near <= 0.0) {
        return vec4<f32>(0.0, open, 0.0, 1.0);
    }
    let pace = (shafts.sun.xy - in.uv) * (shafts.tune.x / f32(STEPS));
    var uv = in.uv + pace * grain(in.position.xy);
    var weight = 1.0;
    var light = 0.0;
    var sum = 0.0;
    for (var i = 0; i < STEPS; i = i + 1) {
        light += sky(uv) * weight;
        sum += weight;
        weight *= shafts.tune.y;
        uv += pace;
    }
    return vec4<f32>(light / sum * near * near * shafts.sun.z, open, 0.0, 1.0);
}

// The softening's and the add's own two, beside the depth and the uniform above; the march
// binds neither. The softening reads the march's picture, the add the softened one.
@group(0) @binding(2) var rays: texture_2d<f32>;
@group(0) @binding(3) var rays_sampler: sampler;

// The march's picture read over a small ring, so a beam's edge at a trunk or a roof is soft and
// its coarse texels do not show: r = the beams, the middle and the ring; g = the ring's share of
// open sky. At the march's own size: the add reads it once a pixel of the frame, where reading
// the ring there cost seven looks at the picture and seven at the depth for each of them.
@fragment
fn fs_soft(in: FullscreenVertexOutput) -> @location(0) vec4<f32> {
    let texel = 1.0 / vec2<f32>(textureDimensions(rays));
    var r = textureSampleLevel(rays, rays_sampler, in.uv, 0.0).r * 0.28;
    var open = 0.0;
    for (var i = 0; i < 6; i = i + 1) {
        let turn = f32(i) * 1.0471976;
        let off = vec2<f32>(cos(turn), sin(turn)) * texel * 1.6;
        let ring = textureSampleLevel(rays, rays_sampler, in.uv + off, 0.0);
        r += ring.r * 0.12;
        open += ring.g * (1.0 / 6.0);
    }
    return vec4<f32>(r, open, 0.0, 1.0);
}

// Added to the frame by the pipeline's blend, which gives a pixel the less the brighter it
// is already (one minus the frame, and one): a sky bright round the sun stays a sky and does
// not run out into one white patch that ends at a tree's outline.
@fragment
fn fs_add(in: FullscreenVertexOutput) -> @location(0) vec4<f32> {
    let soft = textureSampleLevel(rays, rays_sampler, in.uv, 0.0);
    // The beams show on what stands before the sun; bare sky takes a share. The pixel's own
    // word on that counts beside the ring's, so an outline keeps a little of its edge.
    let open = 0.28 * sky(in.uv) + 0.72 * soft.g;
    let share = mix(1.0, shafts.tune.w, open);
    return vec4<f32>(shafts.colour.rgb * (soft.r * share), 0.0);
}
