// tortoise: draws the shadows' picture (`benilla_world::shades`): only depths, seen from the light.
// `still` is `static_gx`'s vertex, trees and buildings; `body` a model part, posed by the skin
// palette as `wow_model.wesl` poses it.

import benilla_assets::shaders::water;

struct Frame {
    right: vec4<f32>,
    up: vec4<f32>,
    toward: vec4<f32>,
    centre: vec4<f32>,
    // Where the light buffer's rig tables and palettes begin, in rows.
    regions: vec4<u32>, // x = slot -> first bone, y = slot -> origin, z = the palettes
    // xy = what a yard of height moves a ray of light by, x and z; z = the share of the crowns that
    // lets the sun through, 0 for none
    gaps: vec4<f32>,
}
@group(0) @binding(0) var<uniform> frame: Frame;
@group(0) @binding(1) var<storage, read> light: array<vec4<f32>>;

fn seen(q: vec3<f32>) -> vec4<f32> {
    // What stands nearer the light than the picture reaches is pressed onto its near side.
    let z = clamp(0.5 + dot(frame.toward.xyz, q), 0.0, 1.0);
    return vec4<f32>(dot(frame.right.xyz, q), dot(frame.up.xyz, q), z, 1.0);
}

// The rig slot of each part drawn.
@if(SHADE_BODY)
@group(1) @binding(0) var<storage, read> slots: array<u32>;

@if(SHADE_BODY)
struct BodyIn {
    @builtin(instance_index) index: u32,
    @location(0) position: vec3<f32>,
    @location(1) joints: vec4<u32>,
    @location(2) weights: vec4<f32>,
}

@if(SHADE_BODY)
@vertex
fn body(in: BodyIn) -> @builtin(position) vec4<f32> {
    let slot = slots[in.index];
    let p = vec4<f32>(in.position, 1.0);
    let base = bitcast<u32>(light[frame.regions.x + slot / 4u][slot % 4u]);
    var posed = vec3<f32>(0.0);
    for (var k = 0u; k < 4u; k++) {
        let first = frame.regions.z + 3u * (base + in.joints[k]);
        posed += in.weights[k] * vec3<f32>(
            dot(light[first], p),
            dot(light[first + 1u], p),
            dot(light[first + 2u], p),
        );
    }
    return seen(posed + (light[frame.regions.y + slot].xyz - frame.centre.xyz));
}

@if(!SHADE_BODY)
struct Cell {
    origin: vec4<f32>,
}
@if(!SHADE_BODY)
@group(1) @binding(0) var<uniform> cell: Cell;
@if(!SHADE_BODY)
@group(1) @binding(1) var<storage, read> recs: array<vec4<u32>>;
@if(!SHADE_BODY)
@group(1) @binding(2) var tex_array: texture_2d_array<f32>;
@if(!SHADE_BODY)
@group(1) @binding(3) var samp_repeat: sampler;
@if(!SHADE_BODY)
@group(1) @binding(4) var samp_clamp: sampler;

@if(!SHADE_BODY)
struct StillIn {
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) word: u32,
    @location(4) anchor: vec3<f32>,
    @location(5) color: vec4<f32>,
}
@if(!SHADE_BODY)
struct StillOut {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) @interpolate(flat) word: u32,
    // Where the ray of light through this place meets the height 0, world x and z.
    @location(2) ground: vec2<f32>,
}

@if(!SHADE_BODY)
@vertex
fn still(in: StillIn) -> StillOut {
    var out: StillOut;
    out.uv = in.uv;
    out.word = in.word;
    if ((recs[in.word & 0xffffu].w & 1u) != 0u) {
        out.position = vec4<f32>(0.0, 0.0, 2.0, 1.0);
        out.ground = vec2<f32>(0.0);
        return out;
    }
    out.position = seen(in.position + (cell.origin.xyz - frame.centre.xyz));
    let place = in.position + cell.origin.xyz;
    out.ground = place.xz - frame.gaps.xy * place.y;
    return out;
}

// Whether the sun comes through the crowns along the ray that meets the ground at `at`. The game's
// crowns are shells of leaves in layers, closed to the sun from every side, and a wood under them
// had one even shade; every layer along a ray is open here or none is, so light falls in patches of
// some yards with rims as ragged as leaves are, and in flecks beside them.
@if(!SHADE_BODY)
fn open(at: vec2<f32>) -> bool {
    let broad = water::wave_noise(at / 11.0).x;
    let mid = water::wave_noise(at / 3.4 + vec2<f32>(17.3, 5.1)).x;
    let fine = water::wave_noise(at / 0.8 + vec2<f32>(3.7, 9.1)).x;
    let leaf = water::wave_noise(at / 0.27 + vec2<f32>(23.1, 11.9)).x;
    let fleck = water::wave_noise(at / 1.5 + vec2<f32>(41.9, 23.7)).x + 0.1 * fine + 0.1 * leaf;
    return 0.58 * broad + 0.22 * mid + 0.12 * fine + 0.08 * leaf > 1.0 - frame.gaps.z || fleck > 0.93;
}

// Leaves and railings: the texture's holes let the light through.
@if(!SHADE_BODY)
@fragment
fn holes(in: StillOut) {
    let layer = i32(recs[in.word & 0xffffu].x);
    let a = textureSample(tex_array, samp_repeat, in.uv, layer).a;
    if ((in.word & 2097152u) == 0u) {
        return;
    }
    // A building's railings have no gaps but their own.
    let crown = (in.word & 4194304u) == 0u && frame.gaps.z > 0.0;
    if (a < 0.5 || (crown && open(in.ground))) {
        discard;
    }
}
