// tortoise: the mist before the open sky (`mist::sky`). The mesh is one triangle in clip space,
// drawn at the far depth: reverse-Z's 0.0, where only what no surface covers passes the test.

import bevy_pbr::render::{forward_io::Vertex, mesh_view_bindings::view};
import benilla_assets::shaders::air;

// The shared global light (`lighting::global_light`), of which this reads the mist.
struct WowLight {
    _rows: array<vec4<f32>, 21>,
    _points: array<vec4<f32>, 512>,
    mist: air::Air,
};
@group(constants::MATERIAL_BIND_GROUP) @binding(90) var<storage, read> w: WowLight;

struct Out {
    @builtin(position) position: vec4<f32>,
    // From the eye through this pixel, unnormalized: linear over the screen.
    @location(0) way: vec3<f32>,
};

@vertex
fn vertex(in: Vertex) -> Out {
    let corner = in.position.xy;
    let near = view.view_from_clip * vec4<f32>(corner, 1.0, 1.0);
    var out: Out;
    out.position = vec4<f32>(corner, 0.0, 1.0);
    out.way = (view.world_from_view * vec4<f32>(near.xyz / near.w, 0.0)).xyz;
    return out;
}

@fragment
fn fragment(in: Out) -> @location(0) vec4<f32> {
    return air::sky(w.mist, normalize(in.way));
}
