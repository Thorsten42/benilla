// tortoise: what the detailed water (`liquid.wesl`) and a far view's (`far_water.wesl`) have in
// common once the setting `waterDetail` is on, so the two meet at the far-clip wall without a line.
// Imported as `benilla_assets::shaders::water`.
//
// Deviation (tortoise, `waterDetail` above 0): the reference's sea turns opaque and a tenth darker
// within the last 64th of its depth, a hard edge round every shoal, because its swatch has one row
// for it; and its water shows no sky, so there was nothing to go on with past the wall.

import benilla_assets::shaders::air;

// The ocean's depth swatch without that edge: the same shallow and deep ends, the passage to the
// opaque open sea spread over the deeper two thirds of the way. `swatch` is the reference's.
fn shelving(
    swatch: vec4<f32>,
    shallow: vec4<f32>,
    deep: vec4<f32>,
    v: f32,
    strength: f32,
) -> vec4<f32> {
    let plain = mix(shallow, deep, v);
    let down = smoothstep(0.3, 1.0, v);
    let soft = vec4<f32>(plain.rgb * (1.0 - 0.1 * down), mix(plain.a, 1.0, down));
    return mix(swatch, soft, clamp(strength, 0.0, 1.0));
}

// The sun's glints on water too far off for its waves, 0 to 1 about a mean of a quarter: patches of
// the sheet that lie right for the sun, drawn out along the wind, wandering with it. `p` is the
// place, `t` the time and `grain` the yards a pixel covers; a patch finer than that is its mean.
fn glints(p: vec2<f32>, t: f32, grain: f32) -> f32 {
    let q = vec2<f32>(0.8 * p.x + 0.6 * p.y, -0.6 * p.x + 0.8 * p.y);
    let fine = air::noise(q * vec2<f32>(0.09, 0.22) + vec2<f32>(0.31, 0.12) * t);
    let broad = air::noise(q * vec2<f32>(0.022, 0.054) - vec2<f32>(0.05, 0.08) * t);
    let n = 0.5 + 0.9 * fine * (1.0 - smoothstep(2.0, 7.0, grain))
        + 0.7 * broad * (1.0 - smoothstep(8.0, 28.0, grain));
    return mix(0.25, smoothstep(0.42, 0.95, n), 1.0 - smoothstep(8.0, 28.0, grain));
}

// Water too far off for its waves to be seen one by one: what they come to together. `base` is the
// reference's combine, `v` the way to the eye, `horizon` and `high` the sky's colours low and
// under its zenith, `sun` the glitter's colour, `glint` how much of the sheet here throws the sun
// back ([`glints`]).
fn from_afar(
    base: vec4<f32>,
    v: vec3<f32>,
    to_light: vec3<f32>,
    horizon: vec3<f32>,
    high: vec3<f32>,
    sun: vec3<f32>,
    ocean: bool,
    strength: f32,
    glint: f32,
) -> vec4<f32> {
    // The waves' slopes, a mean one: a rough sheet never lies as flat to the eye as a mirror, so
    // the far sea keeps some of its own colour and shows the sky from higher up. As much of it as
    // the near sheet keeps, or a deep patch before the wall stood out darker than the same nearer.
    let tilt = select(0.1, 0.12, ocean);
    let shine = select(0.3, 1.0, ocean);
    let level = clamp(v.y, 0.0, 1.0);
    let facing = min(sqrt(level * level + tilt * tilt), 1.0);
    let mirror = (0.02 + 0.98 * pow(1.0 - facing, 5.0)) * min(strength, 1.0);
    let sky = mix(horizon, high, pow(min(level + tilt, 1.0), 0.5));
    // The sun's path, as `liquid.wesl`'s: wider and dimmer, as many facets share a pixel, and in
    // glints. As bright as the near one it was a white bar down a lake seen from a mountain.
    let flat_r = vec3<f32>(-v.x, v.y, -v.z);
    let toward = max(dot(normalize(flat_r.xz), normalize(to_light.xz)), 0.0);
    let rise = flat_r.y - to_light.y;
    let path = pow(toward, 420.0) * exp(-rise * rise * 9.0) * (0.03 + 0.42 * glint);
    let glitter = min(sun * 2.0 * shine * path, vec3<f32>(0.85)) * strength;
    return vec4<f32>(
        mix(base.rgb, sky, mirror * (0.6 + 0.3 * shine)) + glitter,
        mix(base.a, 1.0, mirror),
    );
}

// The glitter's colour. The game's light never sets and its highlight is white all night, so a
// pond shone like snow at four in the morning: the sun's sparks go with the sun, and a gleam is
// left. `night` is 0 by day and 1 at night.
fn sun_colour(spec: vec3<f32>, diffuse: vec3<f32>, night: f32) -> vec3<f32> {
    return max(spec, diffuse * 0.8) * mix(1.0, 0.07, clamp(night, 0.0, 1.0));
}
