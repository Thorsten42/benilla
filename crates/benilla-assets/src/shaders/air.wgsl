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
};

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
/// thickness. A surface works this out at its corners and hands its pixels what lies between
/// them, as banks are hundreds of yards wide and a pixel has no time for twelve waves; what has
/// no corners of its own asks for it at the pixel.
fn banked(a: Air, way: vec3<f32>) -> vec2<f32> {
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

/// The mist along `way` over `behind`, which is such a pair. `bank` is [`banked`] of the way.
fn layers(a: Air, behind: vec4<f32>, way: vec3<f32>, bank: vec2<f32>) -> vec4<f32> {
    let len = max(length(way), 0.001);
    let lit = dot(way, a.toward.xyz) / len;
    let rise = select(way.y, LEAST_RISE, abs(way.y) < LEAST_RISE);
    let down = sunk(a, a.high, rise);
    let share = mean_share(a.high, rise, down);
    var out = behind;
    // The two that begin farther out: the far one, and the glow before it.
    if (len > min(a.start.y, a.start.z)) {
        // The far one thins out so slowly that the middle of its way stands for the whole.
        let beyond = max(len - a.start.z, 0.0);
        let middle = max(a.high.x + down + way.y * (1.0 - 0.5 * beyond / len), 0.0);
        // It also thins the higher the eye stands over what it looks at: from a hill one sees the
        // land below, while a level way and one up to the mountains keep all of it.
        let over = max(-way.y, 0.0) * a.layer[2].light.w;
        let far = a.depth.z * beyond * exp2(middle * a.layer[2].shade.w + over);
        let glow = a.depth.y * max(len - a.start.y, 0.0) * share;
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
    return mix(out, vec4<f32>(near, 0.0), limit * (1.0 - exp2(depth)));
}

/// The mist before what is the horizon's own colour already: the far mountains' outline.
fn before(a: Air, rgb: vec3<f32>, eye: vec3<f32>, at: vec3<f32>, bank: vec2<f32>) -> vec3<f32> {
    return layers(a, vec4<f32>(rgb, 0.0), at - eye, bank).rgb;
}

/// The mist before the open sky along the unit vector `way`, to lay over it: its colour, already
/// weighted, and how much of the sky it hides. That is the lowest two degrees, where the ground
/// ends in it: above them the sky keeps its glow, and the mountains stand dark before it.
fn sky(a: Air, way: vec3<f32>) -> vec4<f32> {
    if (way.y > 0.1) {
        return vec4<f32>(0.0);
    }
    let rise = max(way.y, 0.0) / 0.035;
    let far = way * a.toward.w;
    let out = layers(a, vec4<f32>(0.0, 0.0, 0.0, 1.0), far, banked(a, far));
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
    bank: vec2<f32>,
) -> vec4<f32> {
    // The world ends into the sky behind it, at the far view's horizon or at the wall: a range
    // from the eye, as in `closing`.
    let gone = a.state.z * along(at - eye, eye_z);
    let t = clamp((eye_z - a.state.y) / max(gone - a.state.y, 0.001), 0.0, 1.0);
    return layers(a, vec4<f32>(fog * (t * t), 1.0 - t * t), at - eye, bank);
}

/// `rgb`, the colour of a surface there, as the eye sees it.
fn seen(
    a: Air,
    fog: vec3<f32>,
    eye: vec3<f32>,
    at: vec3<f32>,
    eye_z: f32,
    rgb: vec3<f32>,
    bank: vec2<f32>,
) -> vec3<f32> {
    let haze = through(a, fog, eye, at, eye_z, bank);
    return haze.rgb + rgb * haze.w;
}
