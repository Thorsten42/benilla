// tortoise: what the scene of the shadows' rays is made from on the graphics chip
// (`benilla_world::shades::ray_scene`): `fs_mask` draws a texture's alpha into the layer the rays
// read it from, `cs_holes` packs each triangle that has holes, its corners' places on the texture
// and the texture's layer, into sixteen bytes.

import bevy_core_pipeline::fullscreen_vertex_shader::FullscreenVertexOutput;

@group(0) @binding(0) var picture: texture_2d<f32>;
@group(0) @binding(1) var picture_samp: sampler;

@fragment
fn fs_mask(in: FullscreenVertexOutput) -> @location(0) vec4<f32> {
    // The layer's side is 256: the texture's own smaller picture of that size, where it is larger.
    let size = vec2<f32>(textureDimensions(picture));
    let level = max(log2(max(size.x, size.y) / 256.0), 0.0);
    return vec4<f32>(textureSampleLevel(picture, picture_samp, in.uv, level).a);
}

struct Job {
    first_index: u32,
    triangles: u32,
    first_vertex: u32,
    first_hole: u32,
}
@group(0) @binding(0) var<uniform> job: Job;
// `static_gx`'s corners, sixteen words each: the place on the texture at 6 and 7, the word at 12.
@group(0) @binding(1) var<storage, read> corners: array<u32>;
@group(0) @binding(2) var<storage, read> indices: array<u32>;
// The texture's layer by the word's item.
@group(0) @binding(3) var<storage, read> layers: array<u32>;
@group(0) @binding(4) var<storage, read_write> holes: array<vec4<u32>>;

@compute @workgroup_size(64)
fn cs_holes(@builtin(global_invocation_id) id: vec3<u32>) {
    if (id.x >= job.triangles) {
        return;
    }
    var uv: array<vec2<f32>, 3>;
    var word = 0u;
    for (var k = 0u; k < 3u; k++) {
        let corner = 16u * (job.first_vertex + indices[job.first_index + 3u * id.x + k]);
        uv[k] = bitcast<vec2<f32>>(vec2<u32>(corners[corner + 6u], corners[corner + 7u]));
        word = corners[corner + 12u];
    }
    // Whole repeats off, so that the sixteen bits a number has go to the place within the texture.
    let wraps = vec2<bool>((word & 65536u) != 0u, (word & 131072u) != 0u);
    let whole = select(vec2<f32>(0.0), floor(min(uv[0], min(uv[1], uv[2]))), wraps);
    // Bits 16 and 17: the texture's rim goes on along u and v; 18: a crown, which the sun comes
    // through in places. A building's railings have no gaps but their own.
    let marks = u32(!wraps.x) | (u32(!wraps.y) << 1u) | (u32((word & 4194304u) == 0u) << 2u);
    holes[job.first_hole + id.x] = vec4<u32>(
        pack2x16float(uv[0] - whole),
        pack2x16float(uv[1] - whole),
        pack2x16float(uv[2] - whole),
        layers[word & 0xffffu] | (marks << 16u),
    );
}
