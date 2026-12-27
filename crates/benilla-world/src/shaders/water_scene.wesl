// tortoise: the water's picture of the scene (`waterDetail`). One pass on the world view, after
// the solid scene and before the water: the frame's colour as it stands, and beside it how far
// from the eye each pixel's surface lies, into a small target the water shader reads for its
// mirror images and its shore (`liquid.wesl`). Off (`waterDetail` 0) it does not run.

import bevy_core_pipeline::fullscreen_vertex_shader::FullscreenVertexOutput;

struct Scene {
    // xyz = the eye in the world.
    eye: vec4<f32>,
    world_from_clip: mat4x4<f32>,
}

@group(0) @binding(0) var frame: texture_2d<f32>;
@group(0) @binding(1) var frame_sampler: sampler;
@group(0) @binding(2) var depth: texture_depth_2d;
@group(0) @binding(3) var<uniform> scene: Scene;

// What open sky carries as its distance: past every surface, inside a half float.
const SKY: f32 = 60000.0;

@fragment
fn fs_copy(in: FullscreenVertexOutput) -> @location(0) vec4<f32> {
    let colour = textureSampleLevel(frame, frame_sampler, in.uv, 0.0).rgb;
    let size = vec2<f32>(textureDimensions(depth));
    let d = textureLoad(depth, vec2<i32>(min(in.uv * size, size - vec2<f32>(1.0))), 0);
    var far = SKY;
    if (d > 1.0e-6) {
        let ndc = vec2<f32>(in.uv.x * 2.0 - 1.0, 1.0 - in.uv.y * 2.0);
        let p = scene.world_from_clip * vec4<f32>(ndc, d, 1.0);
        far = min(length(p.xyz / p.w - scene.eye.xyz), SKY - 1000.0);
    }
    return vec4<f32>(colour, far);
}
