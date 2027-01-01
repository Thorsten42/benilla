// tortoise: what the eye sees, drawn before the world itself so that the rays of the drawn shadows
// know where to start (`benilla_world::shades::rays`): the depth, and in the colour which way a
// surface faces. `still` draws `static_gx`'s trees, buildings and props, `ground` the land.

import bevy_render::view::View;

@group(0) @binding(0) var<uniform> view: View;

// The same way from the world to the picture as the passes this goes before.
fn to_clip(p_cam: vec3<f32>) -> vec4<f32> {
    let view_rot = mat3x3<f32>(
        view.view_from_world[0].xyz,
        view.view_from_world[1].xyz,
        view.view_from_world[2].xyz,
    );
    return view.clip_from_view * vec4<f32>(view_rot * p_cam, 1.0);
}

// What a surface is to the rays, in the colour's alpha: a room's wall, which has no sunlight to
// lose; leaves, whose neighbours on the picture are other leaves, near or far; what stands; or the
// land. `rays_shade.wesl` has the same numbers' middles.
const KIND_ROOM: f32 = 0.0;
const KIND_LEAVES: f32 = 0.4;
const KIND_STANDS: f32 = 0.7;
const KIND_LAND: f32 = 1.0;

struct SeenOut {
    @builtin(position) position: vec4<f32>,
    @location(0) normal: vec3<f32>,
    @location(1) @interpolate(flat) kind: f32,
    @if(!RAYS_GROUND)
    @location(2) uv: vec2<f32>,
    @if(!RAYS_GROUND)
    @location(3) @interpolate(flat) word: u32,
}

@if(RAYS_GROUND)
@vertex
fn ground(@location(0) position: vec3<f32>, @location(1) normal: vec3<f32>) -> SeenOut {
    var out: SeenOut;
    out.position = to_clip(position - view.world_position);
    out.normal = normal;
    out.kind = KIND_LAND;
    return out;
}

@if(!RAYS_GROUND)
struct Cell {
    origin: vec4<f32>,
}
@if(!RAYS_GROUND)
@group(1) @binding(0) var<uniform> cell: Cell;
@if(!RAYS_GROUND)
@group(1) @binding(1) var<storage, read> recs: array<vec4<u32>>;
@if(!RAYS_GROUND)
@group(1) @binding(2) var tex_array: texture_2d_array<f32>;
@if(!RAYS_GROUND)
@group(1) @binding(3) var samp_repeat: sampler;
@if(!RAYS_GROUND)
@group(1) @binding(4) var samp_clamp: sampler;

@if(!RAYS_GROUND)
struct StillIn {
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) word: u32,
}

// `static_gx.wesl`'s own vertex, as far as its depth goes.
@if(!RAYS_GROUND)
@vertex
fn still(v: StillIn) -> SeenOut {
    var out: SeenOut;
    out.normal = v.normal;
    out.uv = v.uv;
    out.word = v.word;
    let rec = recs[v.word & 0xffffu];
    if ((rec.w & 1u) != 0u) {
        out.position = vec4<f32>(0.0, 0.0, 2.0, 1.0);
        return out;
    }
    out.position = to_clip(v.position + (cell.origin.xyz - view.world_position));
    out.position.z *= 1.0 + f32(rec.y) * 1.1920929e-7;
    out.kind = KIND_STANDS;
    @if(GX_CUTOUT)
    out.kind = select(KIND_LEAVES, KIND_STANDS, (v.word & 4194304u) != 0u);
    if ((v.word & 8388608u) != 0u) {
        out.kind = KIND_ROOM;
    }
    return out;
}

@fragment
fn seen(in: SeenOut) -> @location(0) vec4<f32> {
    @if(GX_CUTOUT)
    {
        // The key and the wraps of `static_gx.wesl`'s fragment.
        let wrap = vec2<bool>((in.word & 65536u) != 0u, (in.word & 131072u) != 0u);
        let layer = select(0, i32(recs[in.word & 0xffffu].x), (in.word & 2097152u) != 0u);
        let inset = 0.5 / vec2<f32>(textureDimensions(tex_array).xy);
        let within = select(clamp(in.uv, inset, 1.0 - inset), in.uv, wrap);
        let repeated = textureSampleBias(tex_array, samp_repeat, within, layer, view.mip_bias).a;
        let clamped = textureSampleBias(tex_array, samp_clamp, in.uv, layer, view.mip_bias).a;
        let a = select(repeated, clamped, !wrap.x && !wrap.y);
        if ((in.word & 2097152u) != 0u && a < 0.8784314) {
            discard;
        }
    }
    let n = in.normal / max(length(in.normal), 1e-4);
    return vec4<f32>(0.5 + 0.5 * n, in.kind);
}
