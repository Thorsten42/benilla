// Night-sky stars (`Stars.m2`): the `Stars.blp` texels blended premultiplied in gamma space, as
// the reference blends them. The stock texture is white dots, so its colour is the alpha alone; a
// replacement texture keeps its colours. Depth is the far pin in `sky_vertex.wgsl`.

#import bevy_pbr::{
    pbr_fragment::pbr_input_from_standard_material,
    forward_io::VertexOutput,
}

@fragment
fn fragment(in: VertexOutput, @builtin(front_facing) is_front: bool) -> @location(0) vec4<f32> {
    let pbr_input = pbr_input_from_standard_material(in, is_front);
    // The texel × the per-frame `base_color` (white, its alpha the star curve's fade).
    let c = pbr_input.material.base_color;
    return vec4<f32>(c.rgb * c.a, c.a); // premultiplied, raw gamma
}
