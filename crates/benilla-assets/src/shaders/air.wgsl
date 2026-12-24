// tortoise: the air between the eye and a surface, in one place for every world shader, so that
// neighbours are fogged alike. Everything comes in as an argument, because naga_oil cannot import a
// function that reads another module's bindings.

#define_import_path benilla::air

/// The share of a surface's colour the reference's fog leaves: GL_LINEAR over `span`, its start and
/// end in yards of planar eye-Z.
fn ramp(span: vec2<f32>, eye_z: f32) -> f32 {
    let denom = max(span.y - span.x, 0.001);
    return clamp((span.y - eye_z) / denom, 0.0, 1.0);
}

const HAZE_KNEE: f32 = 1277.0;

/// Where a far view leaves the scene's own ramp, `benilla_farview::ring::knee`. `fog` is the light
/// buffer's `fog_params`: x = start yd; y = end yd; z = horizon yd; w = farclip wall.
fn knee(fog: vec4<f32>) -> f32 {
    return max(min(HAZE_KNEE, fog.z * 0.5), fog.w);
}

/// The share left on the last of the way, easing out to nothing at the horizon.
fn closing(fog: vec4<f32>, eye_z: f32) -> f32 {
    let bend = knee(fog);
    let t = clamp((eye_z - bend) / max(fog.z - bend, 0.001), 0.0, 1.0);
    return 1.0 - t * t;
}

/// `benilla_farview::ring::far_visibility`: the scene's own ramp up to the knee, the share of
/// colour it leaves there easing out to nothing at the horizon.
fn far_visibility(fog: vec4<f32>, eye_z: f32) -> f32 {
    return ramp(fog.xy, min(eye_z, knee(fog))) * closing(fog, eye_z);
}
