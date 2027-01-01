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

/// The reach and the strength of a light of a model in the open, and how far round a surface turned
/// away its light still comes: `benilla_world::lighting::lamps::open_lamp`'s.
const OPEN_END: f32 = 16.0;
const OPEN_STRENGTH: f32 = 0.8;
const OPEN_WRAP: f32 = 0.35;

/// One of the models' own lights that moves, a torch in a walking hand or a spell in flight: no
/// lamp of the grid, and lit by the law of one that stands. `own` is its light as the game has it.
fn carried(place: vec3<f32>, own: vec3<f32>, at: vec3<f32>, n: vec3<f32>) -> vec3<f32> {
    let most = max(max(own.r, own.g), own.b);
    if (most <= 0.02) {
        return vec3<f32>(0.0);
    }
    let hue = vec3<f32>(own.r, select(own.g, min(own.g, 0.78 * own.r), own.b < 0.6 * own.r), own.b);
    return glow(
        vec4<f32>(0.0, 1.0, OPEN_WRAP, 0.0),
        vec4<f32>(place, OPEN_END),
        vec4<f32>(hue * (OPEN_STRENGTH * min(most, 1.0) / most), 0.0),
        at,
        n,
    );
}

/// How much of a lamp's light counts at the moment `clock` (seconds; 0, every lamp is steady): 1
/// for a lantern, and wavering round 1 by up to `amount` for a lamp whose colour is a fire's,
/// orange or red, each fire on a beat of its own. A light that starts below 0 is lava's and swells
/// slowly. `benilla_world::lighting::lamps`' `waver` and `heave` are the same sums for the halos.
fn waver(place: vec4<f32>, light: vec4<f32>, amount: f32, clock: f32) -> f32 {
    if (amount <= 0.0 || clock <= 0.0) {
        return 1.0;
    }
    let seed = fract(place.x * 0.137 + place.z * 0.291) * 6.2831853;
    if (light.w < 0.0) {
        return 1.0 + amount * (0.6 * sin(clock * 0.9 + seed) + 0.4 * sin(clock * 0.53 + seed * 2.3));
    }
    let fire = smoothstep(0.2, 0.45, (light.r - light.g) / max(light.r, 1e-4));
    if (fire <= 0.0) {
        return 1.0;
    }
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

/// What a model's point light `own` changes by so that, past full, it keeps its hue as it does on
/// the ground (terrain.wesl's `fire_light`): a campfire's stones are orange like the snow round
/// them. Nothing without Lamp Light (`clock` 0).
fn mellowed(clock: f32, own: vec3<f32>) -> vec3<f32> {
    if (clock <= 0.0) {
        return vec3<f32>(0.0);
    }
    let most = max(max(own.r, own.g), own.b);
    return own * (1.0 / sqrt(1.0 + most * most) - 1.0);
}

/// A room's baked colour (a building's MOCV) under Lamp Light. The game paints a hall's dark
/// stretches between its torches a deep blue (Ironforge: 10/10/23 beside 136/77/51), which lamps
/// that light every pixel turn into patches like blue mist. A dark blue goes toward the grey of
/// its own brightness; a bright one, a light that is meant blue, stays, and so does every other
/// hue. `strength` is how much of the colour the draw takes. Without Lamp Light (`clock` 0) it is
/// the game's own.
fn unblued(clock: f32, baked: vec3<f32>, strength: f32) -> vec3<f32> {
    let most = max(max(baked.r, baked.g), baked.b);
    if (clock <= 0.0 || most <= 0.0) {
        return baked;
    }
    let blue = smoothstep(0.08, 0.32, (baked.b - max(baked.r, baked.g)) / most);
    let dark = 1.0 - smoothstep(0.24, 0.5, most * strength);
    let grey = vec3<f32>(dot(baked, vec3<f32>(0.3, 0.59, 0.11)));
    return mix(baked, grey, 0.8 * blue * dark);
}

/// The light of several lamps together: as it adds up to two fifths of full, and slower and slower
/// from there on, never past three quarters, each hue as it is. Added up plainly the ten torches of
/// a camp made its floor one yellow sheet, red and green both past full.
fn gathered(sum: vec3<f32>) -> vec3<f32> {
    let most = max(max(sum.r, sum.g), max(sum.b, 1e-4));
    return sum * ((min(most, 0.4) + 0.35 * (1.0 - exp(-max(most - 0.4, 0.0) / 0.35))) / most);
}

/// What a surface lit `primary` already takes of the lamps' light `sum`. The frame is a byte a
/// channel, so a lamp fills what the light already there leaves: all of it in a dark night,
/// nothing in full daylight. Lava's deep orange stops with its red: on a wall that is red to the
/// full already its green alone would be left, as a green patch. With no lamp it is nothing, and
/// adding it changes no bit.
fn rest(primary: vec3<f32>, sum: vec3<f32>) -> vec3<f32> {
    let lamp = gathered(sum);
    let room = clamp(vec3<f32>(1.0) - primary, vec3<f32>(0.0), vec3<f32>(1.0));
    let deep = smoothstep(0.4, 0.58, (lamp.r - lamp.g) / max(lamp.r, 1e-4));
    return lamp * mix(room, min(room, vec3<f32>(room.r)), deep);
}
