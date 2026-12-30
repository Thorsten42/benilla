// tortoise: lamp light, the part every shader of the near world shares. The lamps round the eye
// lie in a grid of cells in a region of the light buffer (`benilla_world::lighting::lamps::pack_with`);
// a shader that binds it declares the region after the mist's rows and loops over its pixel's cell
// itself (`lamp_light` there), since a function here cannot take the buffer by reference.
// Imported as `benilla_assets::shaders::lamps`.

/// The lamps' region of the light buffer. All zero, there are none.
struct Lamps {
    // x = on (>0.5); y, z = the grid's corner, world x and z; w = cells a yard.
    state: vec4<f32>,
    // x = the grid's cells a side, y = the power a lamp's easing-out is raised to, z = how far
    // round a surface turned away its light still comes, w = how far a fire's light wavers.
    grid: vec4<f32>,
    // Two rows a lamp: xyz = where it hangs, w = the yards its light ends at; then rgb = its
    // colour as it counts here, w = the yards its light is full to.
    table: array<vec4<f32>, 1024>,
    // A row a cell: its lamps, two to a number, counted from 1 (one, and 1024 times the other);
    // 0 ends them.
    cells: array<vec4<f32>, 1600>,
};

/// The cell of the grid a world point lies in, or -1 outside it.
fn cell(state: vec4<f32>, grid: vec4<f32>, at: vec3<f32>) -> i32 {
    let c = floor((at.xz - state.yz) * state.w);
    if (c.x < 0.0 || c.y < 0.0 || c.x >= grid.x || c.y >= grid.x) {
        return -1;
    }
    return i32(c.y * grid.x + c.x);
}

/// One lamp's light on a surface at `at` that faces `n` (any length): full to its first range,
/// easing out to nothing at its second, by the grid row's power. A surface turned a little away
/// still takes some, as a wall beside a lamp does from the ground it lights.
fn glow(grid: vec4<f32>, place: vec4<f32>, light: vec4<f32>, at: vec3<f32>, n: vec3<f32>) -> vec3<f32> {
    let to = place.xyz - at;
    let d = length(to);
    let fall = pow(1.0 - smoothstep(light.w, place.w, d), grid.y);
    let facing = clamp(
        (dot(n / max(length(n), 1e-4), to / max(d, 1e-3)) + grid.z) / (1.0 + grid.z),
        0.0,
        1.0,
    );
    return light.rgb * (fall * facing);
}

/// How much of a lamp's light counts at the moment `clock` (seconds; 0, every lamp is steady): 1
/// for a lantern, and wavering round 1 by up to `amount` for a lamp whose colour is a fire's,
/// orange or red, each fire on a beat of its own. `benilla_world::lighting::lamps::waver` is the
/// same sum for the halos.
fn waver(place: vec4<f32>, light: vec4<f32>, amount: f32, clock: f32) -> f32 {
    if (amount <= 0.0 || clock <= 0.0) {
        return 1.0;
    }
    let fire = smoothstep(0.2, 0.45, (light.r - light.g) / max(light.r, 1e-4));
    if (fire <= 0.0) {
        return 1.0;
    }
    let seed = fract(place.x * 0.137 + place.z * 0.291) * 6.2831853;
    let beat = 0.5 * sin(clock * 9.1 + seed)
        + 0.3 * sin(clock * 14.7 + seed * 2.3)
        + 0.2 * sin(clock * 23.3 + seed * 3.7);
    return 1.0 + amount * fire * beat;
}

/// How bright the ground's gleam is under Lamp Light. The game gives it the colour white at every
/// hour, and in the darker night it stood out from the land as if the sun were on it, so it goes
/// down with the light that falls: whole by day, about half of it by the moon. Without Lamp Light
/// (`clock` 0) it is the game's own.
fn gleam(clock: f32, diffuse: vec3<f32>) -> f32 {
    if (clock <= 0.0) {
        return 1.0;
    }
    return sqrt(clamp(max(max(diffuse.r, diffuse.g), diffuse.b), 0.0, 1.0));
}

/// What a surface lit `primary` already takes of the lamps' light `lamp`. The frame is a byte a
/// channel, so a lamp fills what the light already there leaves: all of it in a dark night,
/// nothing in full daylight. With no lamp it is nothing, and adding it changes no bit.
fn rest(primary: vec3<f32>, lamp: vec3<f32>) -> vec3<f32> {
    return lamp * clamp(vec3<f32>(1.0) - primary, vec3<f32>(0.0), vec3<f32>(1.0));
}
