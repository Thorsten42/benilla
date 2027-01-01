// tortoise: the air between the eye and a surface, in one place for every world shader, so that
// neighbours are fogged alike. Everything comes in as an argument, so a shader hands in the rows of
// whichever light block it binds. Imported as `benilla_assets::shaders::air`.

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

/// How much of the way `way` to a surface runs before the eye's plane, its eye-Z over its length:
/// 1 on the eye's own way, less to its sides. It turns a range from the eye into yards of eye-Z.
fn along(way: vec3<f32>, eye_z: f32) -> f32 {
    return eye_z / max(length(way), max(eye_z, 0.001));
}

/// The share left on the last of the way, easing out to nothing at the horizon. The horizon is a
/// range from the eye, whatever way the eye looks: a far tile past it is an outline in the sky's
/// colour, and what stands on that tile has to be gone with its ground, at the sides of the
/// picture as in its middle. `run` is the way's `along`.
fn closing(fog: vec4<f32>, eye_z: f32, run: f32) -> f32 {
    let bend = knee(fog);
    let t = clamp((eye_z - bend) / max(fog.z * run - bend, 0.001), 0.0, 1.0);
    return 1.0 - t * t;
}

/// `benilla_farview::ring::far_visibility`: the scene's own ramp up to the knee, the share of
/// colour it leaves there easing out to nothing at the horizon.
fn far_visibility(fog: vec4<f32>, eye_z: f32, run: f32) -> f32 {
    return ramp(fog.xy, min(eye_z, knee(fog))) * closing(fog, eye_z, run);
}

// ---- the mist ----

/// One layer of the mist.
struct Layer {
    // The light it scatters: x = 1 + g² and y = 2 g for its focus g, z = the share it scatters
    // evenly. w = the most of a surface it hides.
    scatter: vec4<f32>,
    // Its colour away from the sun. w of the far one = its exponent per yard of height; w of the
    // broad one = the yards over which it and the low sheet set in.
    shade: vec4<f32>,
    // What the light adds towards the sun. w of the far one = its exponent per yard the eye stands
    // over what it looks at.
    light: vec4<f32>,
};

/// The mist's rows of the light buffer, packed by `benilla_farview::air::Air::rows`; every exponent
/// is one to the base 2. Four layers: the broad one, the glow round the sun, the far one and the
/// low sheet. All zero, it is off.
struct Air {
    // x = on (>0.5); y = the yards before the eye's plane where the world begins to fade into the
    // sky behind it, z = the yards from the eye where it is gone; w = how far the layers' base
    // sinks to a surface that lies under it, 0 to 1.
    state: vec4<f32>,
    // xyz = the unit vector to the sun or the moon; w = the mist before the open sky as a distance.
    toward: vec4<f32>,
    // How the layers lie, the first three from one height up and the low one: x = the eye over the
    // height they are full up to; y = the yards they thin out over; z = how much of them lies under
    // the eye, in yards of their full thickness; w = the exponent per yard over that height.
    high: vec4<f32>,
    low: vec4<f32>,
    // By layer: the exponent per yard of the way, and the first yard.
    depth: vec4<f32>,
    start: vec4<f32>,
    layer: array<Layer, 4>,
    // The banks that drift through the broad layer and the low sheet, `benilla_farview::drift`:
    // four waves to four rows, their turns per yard along x, the same along z, their phases at
    // the eye and their heights. A height of 0 in the first: no banks.
    banks: array<vec4<f32>, 12>,
    // The small clouds, `benilla_farview::drift::octaves`: two rows an octave of noise, the near
    // layers' three and then the far layers' two. The first row turns yards on the map into the
    // lattice's cells, x and z to the first number by xy and to the second by zw; the second is
    // the eye's place in the lattice, the octave's height and its cells per yard of height. A
    // height of 0 in the first: none.
    clouds: array<vec4<f32>, 10>,
    // x = how much lighter a thick cloud is than the mist's own colour, and darker a thin one;
    // y = the sine of the angle over the horizon at which the mist before the open sky has
    // thinned to 1/e, 0 for the day's 0.035; z = the least of their thickness the two near layers keep in a window; w = the least the far one and the glow keep.
    puff: vec4<f32>,
    // x = the clouds' height under which a window is open; y = the height from which it is shut;
    // z = how much of a far window the glow takes part in; w = how much thicker than its own a
    // near layer is where the clouds stand shut.
    window: vec4<f32>,
    // The same two heights for the far layer and the glow; z = how far the near layers' windows
    // are shut on average, w = the far ones'.
    far_window: vec4<f32>,
    // The yards across the largest of the near layers' clouds in x, of the far layers' in y;
    // z = the yards of a way in the near layers, on the map, over which its clouds count in
    // full; w = how much the clouds count at all, 1 a field of the full spread.
    reach: vec4<f32>,
    // The view the water mirrors (`benilla_world::water_mirror`): x = the water's height, y = how
    // much of its picture the water shows, z = 1 while it is drawn.
    mirror: vec4<f32>,
};

/// The way `way` from `eye` as the mist has it. The view the water mirrors looks from as far under
/// the water as the eye stands over it, and the mist lies over the water: its ways start at the
/// eye itself.
fn lifted(a: Air, eye: vec3<f32>, way: vec3<f32>) -> vec3<f32> {
    let under = a.mirror.z * max(a.mirror.x - eye.y, 0.0);
    return vec3<f32>(way.x, way.y - 2.0 * under, way.z);
}

/// The depth, pushed back by `push`, at which a pixel's ray meets the wall where the detailed land
/// ends: what stands beyond it is drawn no nearer. `own` is the pixel's depth, `eye_z` its distance
/// along the look and `near` the projection's own share (`clip_from_view[3][2]`). In the view the
/// water mirrors the near plane lies in the sheet and not across the look, so a depth there is
/// `near / eye_z` and a share of its ray's direction, which stays as it is.
fn at_the_wall(
    a: Air,
    eye: vec3<f32>,
    own: f32,
    eye_z: f32,
    near: f32,
    wall: f32,
    push: f32,
) -> f32 {
    let depth = near / wall * push;
    let below = a.mirror.z > 0.5 && eye.y < a.mirror.x;
    return select(depth, own - near / eye_z + depth, below);
}

/// The least a way rises for the mist: on a level one two heights' difference has no digits left.
const LEAST_RISE: f32 = 0.25;

/// How much of a layer lies under the height `y` over its base, in yards of its full thickness;
/// `lie` is `high` or `low`.
fn stacked(lie: vec4<f32>, y: f32) -> f32 {
    return min(y, 0.0) + lie.y * (1.0 - exp2(max(y, 0.0) * lie.w));
}

/// How far the layers' base sinks for a way that ends `end` yards over it: mist lies on the land,
/// so under a hill the base is the lowland one looks down on, not the valley floor at the eye.
fn sunk(a: Air, lie: vec4<f32>, rise: f32) -> f32 {
    return max(-(lie.x + rise), 0.0) * a.state.w;
}

/// The mean share of its full thickness a layer has along a way that rises by `rise` from the eye,
/// its base `down` yards lower than `lie` has it.
fn mean_share(lie: vec4<f32>, rise: f32, down: f32) -> f32 {
    let under = select(lie.z, stacked(lie, lie.x + down), down > 0.0);
    return (stacked(lie, lie.x + rise + down) - under) / rise;
}

/// A wave's height added up from a turn's start to the share `p` of a turn, for four waves at
/// once: `benilla_farview::drift::swell`. A wave is two parabolas in a sine's place, which costs a
/// fraction and three products where a sine costs a sine.
fn swell(p: vec4<f32>) -> vec4<f32> {
    let t = 2.0 * fract(p) - 1.0;
    return t * t * (1.0 - abs(t) * (2.0 / 3.0));
}

/// The shortest stretch of a wave a way's mean is taken over, in turns: a way along a crest takes
/// the hundredth of a turn round its middle.
const LEAST_SPAN: f32 = 0.01;

/// Four waves' share of the banks on the part of the way `plan` that begins at the share `first`
/// of it and is the share `run` long: each wave's mean there, times its height. The rows are the
/// waves' turns per yard along x and along z, their phases at the eye and their heights.
fn quartet(
    along_x: vec4<f32>,
    along_z: vec4<f32>,
    phase: vec4<f32>,
    height: vec4<f32>,
    plan: vec2<f32>,
    first: f32,
    run: f32,
) -> f32 {
    let turn = along_x * plan.x + along_z * plan.y;
    let crossed = turn * run;
    let wide = max(abs(crossed), vec4<f32>(LEAST_SPAN));
    let low = phase + turn * first + 0.5 * (crossed - wide);
    return dot(height, (swell(low + wide) - swell(low)) / wide);
}

/// The least of their own thickness the layers keep in a gap between two banks.
const LEAST_BANK: f32 = 0.04;

/// `benilla_farview::drift::mean`: how thick the banks are along the part of `way` from the share
/// `first` of it to the share `last`, against the layers' own thickness. No stepping: the banks
/// are a sum of waves, and each wave's mean along a straight way has a closed form.
fn banks(a: Air, way: vec3<f32>, first: f32, last: f32) -> f32 {
    if (a.banks[3].x == 0.0) {
        return 1.0;
    }
    let plan = way.xz;
    let run = last - first;
    let sum = quartet(a.banks[0], a.banks[1], a.banks[2], a.banks[3], plan, first, run)
        + quartet(a.banks[4], a.banks[5], a.banks[6], a.banks[7], plan, first, run)
        + quartet(a.banks[8], a.banks[9], a.banks[10], a.banks[11], plan, first, run);
    return max(1.0 + sum, LEAST_BANK);
}

/// The part of a way that lies in a layer, as two shares of the way: from `start`, the share at
/// which the layer begins, and as far as the way stays under twice the height the layer thins out
/// over. `y` is the eye's height over the layer's base and `rise` what the way climbs.
fn within(lie: vec4<f32>, y: f32, rise: f32, start: f32) -> vec2<f32> {
    let cross = clamp((2.0 * lie.y - y) / rise, start, 1.0);
    return vec2<f32>(select(start, cross, rise < 0.0), select(1.0, cross, rise > 0.0));
}

/// `benilla_farview::air::eased`: the yards of a way `run` long that count for a layer setting in
/// over `soft` yards. What stands close keeps its colours, and the mist is a wall farther out.
fn eased(run: f32, soft: f32) -> f32 {
    return run * run / max(run + soft, 0.001);
}

/// A layer's colour where the way to the surface and the way to the sun enclose the cosine `lit`.
fn colour(l: Layer, lit: f32) -> vec3<f32> {
    let d = l.scatter.x - l.scatter.y * lit;
    return l.shade.rgb + l.light.rgb * (l.scatter.z / (l.scatter.z + d * sqrt(d)));
}

/// A layer laid over `under`, a colour already weighted and the share of the surface left in it.
fn laid(under: vec4<f32>, l: Layer, lit: f32, depth: f32) -> vec4<f32> {
    return mix(under, vec4<f32>(colour(l, lit), 0.0), l.scatter.w * (1.0 - exp2(depth)));
}

/// How thick the banks are along `way`, from the eye to a surface: in x for the broad layer and
/// in y for the low sheet, each on the part of the way that lies in it, against the layers' own
/// thickness.
fn bank_pair(a: Air, way: vec3<f32>) -> vec2<f32> {
    if (a.banks[3].x == 0.0) {
        return vec2<f32>(1.0);
    }
    let len = max(length(way), 0.001);
    let rise = select(way.y, LEAST_RISE, abs(way.y) < LEAST_RISE);
    let part_high =
        within(a.high, a.high.x + sunk(a, a.high, rise), rise, min(a.start.x / len, 1.0));
    let high = banks(a, way, part_high.x, part_high.y);
    if (a.depth.w >= 0.0) {
        return vec2<f32>(high);
    }
    let part_low =
        within(a.low, a.low.x + sunk(a, a.low, rise), rise, min(a.start.w / len, 1.0));
    return vec2<f32>(high, banks(a, way, part_low.x, part_low.y));
}

/// `benilla_farview::drift::lattice`: a lattice point's own number, 0 to 1.
fn lattice(p: vec2<u32>) -> f32 {
    var h = (p.x * 0x9E3779B1u) ^ (p.y * 0x85EBCA77u);
    h = h ^ (h >> 15u);
    h = h * 0x2C1B3C6Du;
    h = h ^ (h >> 12u);
    h = h * 0x297A2D39u;
    h = h ^ (h >> 15u);
    return f32(h >> 8u) * (1.0 / 16777216.0);
}

/// `benilla_farview::drift::noise`: the lattice's numbers eased between its points, about a mean
/// of nothing. A function and no texture, as every world shader reads the mist and none has a
/// binding to spare for it.
fn noise(p: vec2<f32>) -> f32 {
    let cell = floor(p);
    let f = p - cell;
    let s = f * f * (3.0 - 2.0 * f);
    let wrap = vec2<u32>(1023u, 1023u);
    let i = vec2<u32>(vec2<i32>(cell)) & wrap;
    let j = (i + vec2<u32>(1u, 1u)) & wrap;
    let low = mix(lattice(i), lattice(vec2<u32>(j.x, i.y)), s.x);
    let high = mix(lattice(vec2<u32>(i.x, j.y)), lattice(j), s.x);
    return mix(low, high, s.y) - 0.5;
}

/// One octave of the small clouds at `at` from the eye; `cells` and `own` are its two rows.
fn octave(cells: vec4<f32>, own: vec4<f32>, at: vec3<f32>) -> f32 {
    let lean = at.y * own.w;
    let p = own.xy + vec2<f32>(dot(cells.xy, at.xz) + lean, dot(cells.zw, at.xz) + 0.6 * lean);
    return own.z * noise(p);
}

/// The spread of the near layers' three octaves against their largest alone
/// (`benilla_farview::drift`'s heights 1, 0.7 and 0.45).
const WIDEST: f32 = 1.3;

/// The largest octave of the near layers' clouds alone, scaled to the spread of all three: what
/// a place far along a way is read by, where the finer ones would cost more than they show.
fn widest_cloud(a: Air, at: vec3<f32>) -> f32 {
    return WIDEST * octave(a.clouds[0], a.clouds[1], at);
}

/// The two large octaves of the near layers' clouds at `at` from the eye: how thick they are
/// there, about their mean of nothing. A way's mean would even a cloud out, so the field is read
/// at a few places of the way ([`clouded`]).
fn coarse_cloud(a: Air, at: vec3<f32>) -> f32 {
    return octave(a.clouds[0], a.clouds[1], at) + octave(a.clouds[2], a.clouds[3], at);
}

/// `benilla_farview::drift::cloud_at` of the near layers' three: the ragged edges too.
fn cloud(a: Air, at: vec3<f32>) -> f32 {
    return coarse_cloud(a, at) + octave(a.clouds[4], a.clouds[5], at);
}

/// The far layers' clouds over the land a way ends at, on the map alone, so a cliff stands in
/// one cloud from foot to top.
fn far_clouds(a: Air, way: vec3<f32>) -> f32 {
    return octave(a.clouds[6], a.clouds[7], way) + octave(a.clouds[8], a.clouds[9], way);
}

/// The angle a cloud takes up from top to bottom, in radians, under which it counts for nothing
/// and from which for all it is.
const UPRIGHT: vec2<f32> = vec2<f32>(0.008, 0.03);

/// How much of itself a cloud `cell` yards across shows where `way` ends, 0 to 1. Clouds lie on
/// the land, and land seen flat from afar draws each of them out into a line: there they even
/// out into the mist's mean, as the many a long look crosses do.
fn upright(cell: f32, way: vec3<f32>, len: f32) -> f32 {
    return smoothstep(UPRIGHT.x, UPRIGHT.y, cell * abs(way.y) / (len * len));
}

/// How far a window is shut where the small clouds are `height` thick: 0 is open, 1 shut.
fn shut(a: Air, height: f32) -> f32 {
    return smoothstep(a.window.x, a.window.y, height);
}

/// The map distances from the eye of the three places a way reads the small clouds at, in the
/// yards the mist takes to hide a thing at the eye's height, and the least and most yards one
/// such unit is.
const NEAR_MARKS: vec3<f32> = vec3<f32>(0.5, 1.2, 2.6);
const NEAR_SPAN: vec2<f32> = vec2<f32>(120.0, 350.0);

/// What the small clouds make of the mist along `way`: in x how thick the two near layers are
/// against their own, in y how much lighter than the mist's own colour its first depth is (and
/// darker, below 0), in z how much the far layer and the glow keep. The mean of x and of z is 1,
/// so a mist with clouds is no thinner on the whole.
fn clouded(a: Air, way: vec3<f32>) -> vec3<f32> {
    let len = max(length(way), 0.001);
    let rise = select(way.y, LEAST_RISE, abs(way.y) < LEAST_RISE);
    let down = sunk(a, a.high, rise);
    // A corner that can show no cloud reads none: most of a far view lies flat before the eye
    // or far below it, and the noise is the costly part.
    var kept = 1.0;
    if (len > min(a.start.y, a.start.z)) {
        // From a height one looks down through all of the haze wherever it is thin, and a
        // window there is a dark slab of land before pale mountains: none from above.
        let level = 1.0 - smoothstep(0.03, 0.12, -way.y / len);
        let told = upright(a.reach.y, way, len) * level * a.reach.w;
        if (told > 0.02) {
            // Thin where the far layers' clouds are thin on the way to that land.
            let thin = smoothstep(a.far_window.x, a.far_window.y, far_clouds(a, 0.8 * way));
            // What the windows take away the haze between them carries: no thinner on the whole.
            kept = mix(a.puff.w, 1.0, mix(a.far_window.w, thin, told))
                / mix(a.puff.w, 1.0, a.far_window.w);
        }
    }
    // The small clouds are read at places that do not move as the eye looks up or down: a
    // place that slid along the way with its slope would draw every cloud out into a line.
    let plan = max(length(way.xz), 0.001);
    // The part of the way that lies in the layer, as two shares of it.
    let part = within(a.high, a.high.x + down, rise, min(a.start.x / len, 1.0));
    // A long way through the layer crosses many clouds and meets their mean: from a height
    // the far land lies in an even mist, and the patches show on the land below. The clouds
    // count in full over `reach` yards of it and not at all from three times that.
    let span = (part.y - part.x) * plan;
    let few = clamp(1.5 - 0.5 * span / a.reach.z, 0.0, 1.0) * a.reach.w;
    if (few <= 0.0) {
        return vec3<f32>(1.0, 0.0, kept);
    }
    // Three places at set distances from the eye on the map: half the yards the mist takes to
    // hide a thing at the eye's height, a little more than them, and well beyond.
    let level = -1.0 / min(a.depth.x * exp2(max(a.high.x, 0.0) * a.high.w), -0.000001);
    let out_at = clamp(NEAR_MARKS * level, NEAR_MARKS * NEAR_SPAN.x, NEAR_MARKS * NEAR_SPAN.y);
    let s = out_at / plan;
    // Each counts as far as the way is in the layer there.
    let edge = plan / (0.3 * out_at);
    let w = clamp((part.y - s) * edge, vec3<f32>(0.0), vec3<f32>(1.0))
        * clamp((s - part.x) * edge + 1.0, vec3<f32>(0.0), vec3<f32>(1.0));
    // A window through the two near layers: the way is clear as far as the clouds are thin
    // at the places that count; one that does not count is the mist's mean. The tone is told
    // by the places before the eye alone: told from where a way ends, a view from a height
    // paints every far slope light or dark.
    var shuts = 0.0;
    var seen = 0.0;
    if (w.x > 0.0) {
        let c = cloud(a, way * min(s.x, 1.0));
        shuts += w.x * shut(a, c);
        seen += w.x * c;
    }
    if (w.y > 0.0) {
        let c = coarse_cloud(a, way * min(s.y, 1.0));
        shuts += w.y * shut(a, c);
        seen += 0.6 * w.y * c;
    }
    if (w.z > 0.0) {
        shuts += w.z * shut(a, widest_cloud(a, way * min(s.z, 1.0)));
    }
    // And two where a way ends in the layer, on the land it lies on: there and a step back.
    let ended = smoothstep(0.8, 1.0, part.y) * upright(a.reach.x, way, len);
    if (ended > 0.0) {
        let back = min(0.5 * (part.y - part.x), 600.0 / plan);
        shuts += ended
            * (shut(a, coarse_cloud(a, way * part.y))
                + shut(a, widest_cloud(a, way * (part.y - back))));
    }
    let counted = w.x + w.y + w.z + 2.0 * ended;
    let closed = mix(a.far_window.z, (shuts + (5.0 - counted) * a.far_window.z) / 5.0, few);
    return vec3<f32>(mix(a.puff.z, a.window.w, closed), few * seen, kept);
}

/// What a surface asks of the mist at its corners and hands its pixels, as banks and clouds are
/// far wider than a triangle and a pixel has time neither for twelve waves nor for the clouds'
/// noise: in xy how thick the broad layer and the low sheet are along `from_eye`, the way from
/// `eye`, against their own, by the banks ([`bank_pair`]) and the small clouds' windows; in z the
/// clouds' tone; in w how much the far layer and the glow keep ([`clouded`]).
fn banked(a: Air, eye: vec3<f32>, from_eye: vec3<f32>) -> vec4<f32> {
    let way = lifted(a, eye, from_eye);
    let pair = bank_pair(a, way);
    if (a.clouds[1].z == 0.0) {
        return vec4<f32>(pair, 0.0, 1.0);
    }
    let c = clouded(a, way);
    return vec4<f32>(pair * c.x, c.y, c.z);
}

/// The same with the small clouds at their mean, for what has no corners of its own and asks at
/// every pixel: the open sky's rim, a particle.
fn even(a: Air, way: vec3<f32>) -> vec4<f32> {
    return vec4<f32>(bank_pair(a, way), 0.0, 1.0);
}

/// The mist along `way` over `behind`, which is such a pair. `corners` is [`banked`] of the way,
/// or [`even`] of it.
fn layers(a: Air, behind: vec4<f32>, way: vec3<f32>, corners: vec4<f32>) -> vec4<f32> {
    let len = max(length(way), 0.001);
    let bank = max(corners.xy, vec2<f32>(LEAST_BANK));
    let lit = dot(way, a.toward.xyz) / len;
    let rise = select(way.y, LEAST_RISE, abs(way.y) < LEAST_RISE);
    let down = sunk(a, a.high, rise);
    let share = mean_share(a.high, rise, down);
    var out = behind;
    // The two that begin farther out: the far one, and the glow before it.
    if (len > min(a.start.y, a.start.z)) {
        // A window in them is wide-edged: far haze thins out, it does not end ([`clouded`]).
        let kept = corners.w;
        // The far one thins out so slowly that the middle of its way stands for the whole.
        let beyond = max(len - a.start.z, 0.0);
        let middle = max(a.high.x + down + way.y * (1.0 - 0.5 * beyond / len), 0.0);
        // It also thins the higher the eye stands over what it looks at: from a hill one sees the
        // land below, while a level way and one up to the mountains keep all of it.
        let over = max(-way.y, 0.0) * a.layer[2].light.w;
        let far = a.depth.z * beyond * exp2(middle * a.layer[2].shade.w + over) * kept;
        let glow = a.depth.y * max(len - a.start.y, 0.0) * share * mix(1.0, kept, a.window.z);
        out = laid(out, a.layer[2], lit, far);
        out = laid(out, a.layer[1], lit, glow);
    }
    // The broad layer and the low sheet lie in one another, so they count by their depths. Banks
    // drift through both: each is as thick as the banks are on its part of the way.
    let soft = a.layer[0].shade.w;
    var depth = a.depth.x * eased(max(len - a.start.x, 0.0), soft) * share * bank.x;
    var near = colour(a.layer[0], lit);
    var limit = a.layer[0].scatter.w;
    if (a.depth.w < 0.0) {
        let low_down = sunk(a, a.low, rise);
        let sheet = a.depth.w
            * eased(max(len - a.start.w, 0.0), soft)
            * mean_share(a.low, rise, low_down)
            * bank.y;
        depth += sheet;
        let part = sheet / min(depth, -0.000001);
        near = mix(near, colour(a.layer[3], lit), part);
        limit = mix(limit, a.layer[3].scatter.w, part);
    }
    // What the eye sees of a mist is its first depth: there a thick cloud is lighter than the
    // mist's own colour and a thin one darker ([`clouded`]), by the share of the mist's light
    // that comes from before the places that tell it: from a height the mist at the eye is thin,
    // and what one sees is the mist on the land far below.
    if (corners.z != 0.0) {
        let level = -1.0 / min(a.depth.x * exp2(max(a.high.x, 0.0) * a.high.w), -0.000001);
        let told = clamp(NEAR_MARKS.y * level, NEAR_MARKS.y * NEAR_SPAN.x, NEAR_MARKS.y * NEAR_SPAN.y);
        let first = min((1.0 - exp2(-told / level)) / max(1.0 - exp2(depth), 0.001), 1.0);
        near *= 1.0 + a.puff.x * first * clamp(corners.z, -1.5, 1.5);
    }
    return mix(out, vec4<f32>(near, 0.0), limit * (1.0 - exp2(depth)));
}

/// The mist before what is the horizon's own colour already: the far mountains' outline.
fn before(a: Air, rgb: vec3<f32>, eye: vec3<f32>, at: vec3<f32>, bank: vec4<f32>) -> vec3<f32> {
    return layers(a, vec4<f32>(rgb, 0.0), lifted(a, eye, at - eye), bank).rgb;
}

/// The mist before the open sky along the unit vector `way`, to lay over it: its colour, already
/// weighted, and how much of the sky it hides. By day that is the lowest two degrees, where the
/// ground ends in it: above them the sky keeps its glow, and the mountains stand dark before it.
/// By night it stands higher (`puff.y`), so a night's clouds end in it and not at an edge.
fn sky(a: Air, way: vec3<f32>) -> vec4<f32> {
    let span = select(0.035, a.puff.y, a.puff.y > 0.0);
    if (way.y > span * 2.857) {
        return vec4<f32>(0.0);
    }
    let rise = max(way.y, 0.0) / span;
    let far = way * a.toward.w;
    let out = layers(a, vec4<f32>(0.0, 0.0, 0.0, 1.0), far, even(a, far));
    return vec4<f32>(out.rgb, 1.0 - out.w) * exp(-rise * rise);
}

/// The mist between the eye and a surface at `at`, `eye_z` yards before the eye's plane: its
/// colour, already weighted, and in w the share of the surface's own that stays. `fog` is the
/// scene's fog colour, the sky's own at the horizon, and `bank` [`banked`] of the way there.
fn through(
    a: Air,
    fog: vec3<f32>,
    eye: vec3<f32>,
    at: vec3<f32>,
    eye_z: f32,
    bank: vec4<f32>,
) -> vec4<f32> {
    // The world ends into the sky behind it, at the far view's horizon or at the wall: a range
    // from the eye, as in `closing`.
    let gone = a.state.z * along(at - eye, eye_z);
    let t = clamp((eye_z - a.state.y) / max(gone - a.state.y, 0.001), 0.0, 1.0);
    return layers(a, vec4<f32>(fog * (t * t), 1.0 - t * t), lifted(a, eye, at - eye), bank);
}

/// `rgb`, the colour of a surface there, as the eye sees it.
fn seen(
    a: Air,
    fog: vec3<f32>,
    eye: vec3<f32>,
    at: vec3<f32>,
    eye_z: f32,
    rgb: vec3<f32>,
    bank: vec4<f32>,
) -> vec3<f32> {
    let haze = through(a, fog, eye, at, eye_z, bank);
    return haze.rgb + rgb * haze.w;
}
