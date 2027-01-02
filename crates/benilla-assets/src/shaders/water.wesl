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
// back ([`glints`]), `image` what of the world it mirrors, a = how much of that holds.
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
    image: vec4<f32>,
) -> vec4<f32> {
    // The waves' slopes, a mean one: a rough sheet never lies as flat to the eye as a mirror, so
    // the far sea keeps some of its own colour and shows the sky from higher up. As much of it as
    // the near sheet keeps, or a deep patch before the wall stood out darker than the same nearer.
    let tilt = select(0.1, 0.12, ocean);
    let shine = select(0.3, 1.0, ocean);
    let level = clamp(v.y, 0.0, 1.0);
    let facing = min(sqrt(level * level + tilt * tilt), 1.0);
    let mirror = (0.02 + 0.98 * pow(1.0 - facing, 5.0)) * min(strength, 1.0);
    let open = mix(horizon, high, pow(min(level + tilt, 1.0), 0.5));
    let sky = mix(open, image.rgb, image.a);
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

// ── tortoise: waves, the sky's mirror image and the sun's glitter (`waterDetail`) ────────────
//
// Deviation (tortoise, `waterDetail` above 0): the reference's water is a flat sheet with one
// scrolling ripple texture and a sheen worked out at its corners, because that is all 1.12 draws;
// with the setting the sheet carries waves worked out at every pixel, mirrors the sky by the
// angle of view and glitters under the sun. At 0 none of this runs.
//
// The waves are noise, not trains of sines: a sum of sines shows a lattice from above. Each octave
// is value noise over a lattice of cells that is stretched along the crests, turned a little
// against the octave before and folded into ridges, so a crest is a line and a trough is broad.
// An octave whose cells are smaller than three pixels on screen fades out.
// What the waves read of the frame: its light, the eye, and the place of the pixel they are
// worked out for. `liquid.wesl` fills it from its own rows; this module binds nothing.
struct Sea {
    ambient: vec3<f32>,
    diffuse: vec3<f32>,
    // The specular colour and the sun's travel direction.
    spec: vec3<f32>,
    sun: vec3<f32>,
    fog: vec3<f32>,
    // The sky under its zenith.
    sky: vec3<f32>,
    // How far it is night, 0 by day; the far-clip wall in yards of eye depth, 0 for none.
    night: f32,
    wall: f32,
    eye: vec3<f32>,
    clip_from_world: mat4x4<f32>,
    // The pixel's eye depth, yards; the picture's size, pixels; the water's clock, seconds.
    eye_z: f32,
    viewport: vec2<f32>,
    t: f32,
    // The view from under the water (`air::Air::mirror`): x = the height it is mirrored in, y =
    // how much of its picture shows, 0 without one.
    mirror: vec4<f32>,
    // How the sheet runs here ([`stream`]).
    run: Stream,
};

fn wave_hash(i: vec2<i32>) -> f32 {
    var n = (bitcast<u32>(i.x) * 0x27d4eb2du) ^ (bitcast<u32>(i.y) * 0x165667b1u);
    n = (n ^ (n >> 15u)) * 0x2c1b3c6du;
    n = (n ^ (n >> 12u)) * 0x297a2d39u;
    n = n ^ (n >> 15u);
    return f32(n >> 8u) / 16777216.0;
}

// x = the noise, 0 to 1; yz = its slope along the lattice's two axes.
fn wave_noise(q: vec2<f32>) -> vec3<f32> {
    let cell = floor(q);
    let f = q - cell;
    let i = vec2<i32>(cell);
    let u = f * f * f * (f * (f * 6.0 - 15.0) + 10.0);
    let du = 30.0 * f * f * (f * (f - 2.0) + 1.0);
    let a = wave_hash(i);
    let b = wave_hash(i + vec2<i32>(1, 0));
    let c = wave_hash(i + vec2<i32>(0, 1));
    let d = wave_hash(i + vec2<i32>(1, 1));
    let k = a - b - c + d;
    return vec3<f32>(
        a + (b - a) * u.x + (c - a) * u.y + k * u.x * u.y,
        du.x * ((b - a) + k * u.y),
        du.y * ((c - a) + k * u.x),
    );
}

// The yards across an octave's cell along the wind, at sea.
const WAVE_CELLS: array<f32, 5> = array<f32, 5>(11.0, 5.6, 2.9, 1.5, 0.8);
// The turn of each octave's lattice against the wind, as cosine and sine.
const WAVE_TURNS: array<vec2<f32>, 5> = array<vec2<f32>, 5>(
    vec2<f32>(0.966, 0.259), vec2<f32>(0.906, -0.423), vec2<f32>(0.819, 0.574),
    vec2<f32>(0.985, -0.174), vec2<f32>(0.707, 0.707),
);

// The long swell that lifts the sheet itself: x = its height in yards, yz = its slope along x
// and z. Smooth noise, two octaves, travelling.
fn swell(p: vec2<f32>, t: f32, calm: f32) -> vec3<f32> {
    let q0 = p / (27.0 * calm) + vec2<f32>(0.11 * t, 0.04 * t);
    let q1 = vec2<f32>(0.8 * p.x + 0.6 * p.y, -0.6 * p.x + 0.8 * p.y) / (15.0 * calm)
        + vec2<f32>(0.17 * t, -0.05 * t);
    let n0 = wave_noise(q0);
    let n1 = wave_noise(q1);
    let a0 = 0.34 * calm;
    let a1 = 0.16 * calm;
    let g1 = vec2<f32>(0.8 * n1.y - 0.6 * n1.z, 0.6 * n1.y + 0.8 * n1.z) / (15.0 * calm);
    return vec3<f32>(
        a0 * (n0.x - 0.5) + a1 * (n1.x - 0.5),
        a0 * n0.yz / (27.0 * calm) + a1 * g1,
    );
}

// xy = the surface's slope along x and z; z = its height, -1 to 1 roughly; w = how near a
// breaking crest this is, 0 to 1.
fn waves(p: vec2<f32>, t: f32, calm: f32, footprint: f32) -> vec4<f32> {
    var slope = vec2<f32>(0.0);
    var height = 0.0;
    var crest = 1.0;
    for (var i = 0; i < 5; i++) {
        let cell = WAVE_CELLS[i] * calm;
        // An octave too fine for the picture is worked out for nothing: far out most are.
        let keep = clamp(cell / (3.0 * footprint) - 0.33, 0.0, 1.0);
        if (keep <= 0.0) {
            if i < 2 {
                crest *= 0.6;
            }
            continue;
        }
        let turn = WAVE_TURNS[i];
        // Along the wind in x, along the crest in y, where a cell is 2.4 times as long.
        let along = turn.x * p.x + turn.y * p.y;
        let across = -turn.y * p.x + turn.x * p.y;
        let q = vec2<f32>(
            along / cell - 0.9 * t / sqrt(cell) + f32(i) * 7.3,
            across / (2.4 * cell) + 0.07 * t * f32(i + 1),
        );
        let n = wave_noise(q);
        // Folded into a ridge and squared: sharp crests, broad troughs.
        // The crest is rounded, the more the less of the wave a pixel shows: a sharp one is a
        // hard line that a coarse picture breaks into steps.
        let fold = 2.0 * n.x - 1.0;
        let soft = clamp(0.1 + 0.7 * footprint / cell, 0.1, 1.0);
        let bent = sqrt(fold * fold + soft * soft);
        let r = 1.0 - (bent - soft);
        let amp = 0.055 * cell * keep;
        let dr = -2.0 * (fold / bent) * vec2<f32>(n.y / cell, n.z / (2.4 * cell));
        let dh = amp * 2.0 * r * dr;
        slope += vec2<f32>(turn.x * dh.x - turn.y * dh.y, turn.y * dh.x + turn.x * dh.y);
        height += (r * r - 0.4) * keep * 0.4;
        if i < 2 {
            // The unrounded ridge: a rounded one is broad, and its foam was a blob yards wide.
            crest *= mix(0.6, 1.0 - abs(fold), keep);
        }
    }
    return vec4<f32>(slope, height, crest);
}

// How much of a breaking crest's foam lies at a place, 0 to 1: a lace of streaks along the wind
// that tears and closes, not a sheet. Where a pixel shows more than its threads, their mean.
fn lace(p: vec2<f32>, t: f32, footprint: f32) -> f32 {
    let a = wave_noise(vec2<f32>(0.94 * p.x + 0.34 * p.y, -0.34 * p.x + 0.94 * p.y)
        / vec2<f32>(0.55, 0.95) - vec2<f32>(0.5 * t, 0.0));
    let b = wave_noise(vec2<f32>(0.77 * p.x - 0.64 * p.y, 0.64 * p.x + 0.77 * p.y) / 0.24
        + vec2<f32>(0.3 * t, 0.4 * t));
    let threads = (1.0 - abs(2.0 * a.x - 1.0)) * (0.55 + 0.45 * b.x);
    return mix(smoothstep(0.42, 0.85, threads), 0.3, clamp(3.0 * footprint, 0.0, 1.0));
}

// ── Rivers that flow ─────────────────────────────────────────────────────────────────────────
//
// A stream takes the waves along with it. A pattern carried on for good would be drawn out of all
// shape by the river's bends and its slower banks, so there are two copies: each is carried for
// CARRY seconds and set back while the other alone shows.
const CARRY: f32 = 2.0;

// The water's speed from which it counts as a stream, and from which the wind has no part in its
// waves any more, in yards a second. The first is `benilla_world::liquid::flow`'s `STILL`.
const STREAM: vec2<f32> = vec2<f32>(0.2, 1.5);

struct Stream {
    // Yards a second, east and south.
    flow: vec2<f32>,
    // The seconds each copy has been carried, counted from the middle of its way, and how much of
    // the second one shows.
    first: f32,
    second: f32,
    share: f32,
    // 0 on still water, where the wind alone moves the waves, 1 where the stream alone does.
    own: f32,
};

// How the sheet runs at `p` just now, by the way `flow` its corners carry.
fn stream(p: vec2<f32>, t: f32, flow: vec2<f32>) -> Stream {
    // The copies change at another moment a few yards on, or the whole river would seem to breathe.
    let turn = t / CARRY + 0.25 * sin(0.05 * p.x + 1.3 * sin(0.06 * p.y));
    let first = fract(turn) - 0.5;
    let second = fract(turn + 0.5) - 0.5;
    return Stream(
        flow,
        first * CARRY,
        second * CARRY,
        abs(2.0 * first),
        smoothstep(STREAM.x, STREAM.y, length(flow)),
    );
}

// The waves ([`waves`]) on a sheet that may run.
fn waves_on(run: Stream, p: vec2<f32>, t: f32, calm: f32, footprint: f32) -> vec4<f32> {
    if (run.own <= 0.0) {
        return waves(p, t, calm, footprint);
    }
    let a = waves(p - run.flow * run.first, t - run.own * run.first, calm, footprint);
    let b = waves(p - run.flow * run.second, t - run.own * run.second, calm, footprint);
    // Two patterns laid over each other are flatter than either: made up for, or the waves would
    // sink and rise with every change.
    let k = run.share;
    let even = mix(1.0, inverseSqrt(k * k + (1.0 - k) * (1.0 - k)), run.own);
    let both = mix(a, b, k);
    return vec4<f32>(both.xyz * even, both.w);
}

// The foam's threads ([`lace`]) on a sheet that may run.
fn lace_on(run: Stream, p: vec2<f32>, t: f32, footprint: f32) -> f32 {
    if (run.own <= 0.0) {
        return lace(p, t, footprint);
    }
    return mix(
        lace(p - run.flow * run.first, t - run.own * run.first, footprint),
        lace(p - run.flow * run.second, t - run.own * run.second, footprint),
        run.share,
    );
}

// Where a point of the world lies on the picture (uv, y down); z under 0 behind the eye.
fn on_picture(clip_from_world: mat4x4<f32>, p: vec3<f32>) -> vec3<f32> {
    let clip = clip_from_world * vec4<f32>(p, 1.0);
    let w = max(clip.w, 1.0e-4);
    return vec3<f32>(clip.x / w * 0.5 + 0.5, 0.5 - clip.y / w * 0.5, clip.w);
}

// The scene's distance from the eye at a place on the picture, the nearest texel's.
fn scene_far(scene: texture_2d<f32>, uv: vec2<f32>) -> f32 {
    let size = vec2<f32>(textureDimensions(scene));
    return textureLoad(scene, vec2<i32>(min(uv * size, size - vec2<f32>(1.0))), 0).a;
}

// What the water mirrors along `r` from `start`: a march through the frame before the water,
// in steps that grow with the way, until the ray passes behind a surface; then the frame's
// colour there. rgb = that colour, a = how much of it holds (0: nothing met, or the place
// lies off the picture, and the sky's colour stays). `grain` moves the start, so the steps
// show as grain and not as bands.
fn mirrored(
    scene: texture_2d<f32>,
    scene_samp: sampler,
    sea: Sea,
    start: vec3<f32>,
    r: vec3<f32>,
    grain: f32,
) -> vec4<f32> {
    let eye = sea.eye;
    var pace = 1.1;
    var before = 0.0;
    var t = pace * (0.4 + grain);
    for (var i = 0; i < 16; i = i + 1) {
        let q = start + r * t;
        let at = on_picture(sea.clip_from_world, q);
        if (at.z <= 0.01 || at.x < 0.0 || at.x > 1.0 || at.y < 0.0 || at.y > 1.0) {
            break;
        }
        let far = scene_far(scene, at.xy);
        if (far < 0.0) {
            break;
        }
        let behind = distance(q, eye) - far;
        // Behind a surface, and not by more than the step could have brought: what stands
        // far before the ray (a swimmer, a post in the foreground) is not in its way.
        if (behind > 0.0 && behind < pace * 2.5 + 0.5) {
            var near_t = before;
            var far_t = t;
            for (var k = 0; k < 4; k = k + 1) {
                let mid = (near_t + far_t) * 0.5;
                let m = start + r * mid;
                let mat = on_picture(sea.clip_from_world, m);
                if (distance(m, eye) > scene_far(scene, mat.xy)) {
                    far_t = mid;
                } else {
                    near_t = mid;
                }
            }
            let hit = on_picture(sea.clip_from_world, start + r * far_t).xy;
            // Toward the picture's sides and its top the image fades: beyond them nothing is
            // known. Over a third of the height, so that a tower leaves the water slowly as the
            // camera tips down and its top leaves the picture, and not all at once.
            let edge = smoothstep(0.0, 0.12, min(hit.x, 1.0 - hit.x))
                * smoothstep(0.0, 0.35, hit.y);
            return vec4<f32>(textureSampleLevel(scene, scene_samp, hit, 0.0).rgb, edge);
        }
        before = t;
        pace = pace * 1.42;
        t = t + pace;
    }
    return vec4<f32>(0.0);
}

// How far from the water the things it mirrors are taken to stand, in yards, where the waves lean
// their image: the picture from under the water has no distances in it. A post at the eye's feet
// sways a little too much for it, a far shore a little too little.
const IMAGE_FAR: f32 = 25.0;

// How much of the view from under the water a sheet at `height` shows: the one it was drawn for all
// that there is, one at another height nothing. `row` is `air::Air::mirror`.
fn mirror_holds(row: vec4<f32>, height: f32) -> f32 {
    return row.y * (1.0 - smoothstep(0.5, 1.5, abs(height - row.x)));
}

// What the water mirrors along `r` from `start`, out of the view from under it: that view sees at
// each place of its picture what flat water shows the eye there, left and right changed over, so
// the image is read where the leaning ray's end would lie. a = how much of it holds: water at
// another height than the mirrored one has none.
fn from_below(
    mirror: texture_2d<f32>,
    samp: sampler,
    sea: Sea,
    start: vec3<f32>,
    r: vec3<f32>,
) -> vec4<f32> {
    let holds = mirror_holds(sea.mirror, start.y);
    if (holds <= 0.0) {
        return vec4<f32>(0.0);
    }
    let end = start + vec3<f32>(r.x, -r.y, r.z) * IMAGE_FAR;
    let at = on_picture(sea.clip_from_world, end);
    let uv = vec2<f32>(1.0 - at.x, at.y);
    return vec4<f32>(textureSampleLevel(mirror, samp, uv, 0.0).rgb, holds);
}

// Bevy's interleaved gradient noise.
fn grain_at(at: vec2<f32>) -> f32 {
    return fract(52.9829189 * fract(dot(at, vec2<f32>(0.06711056, 0.00583715))));
}

// The water's colour and alpha with the waves on it: `base` is the reference's combine, `scene`
// the frame before the water (`water_scene.wesl`), `mirror_pic` the view from under it, `pixel` the
// place on the picture and `footprint` the yards a pixel covers on the sheet.
fn waved(
    scene: texture_2d<f32>,
    mirror_pic: texture_2d<f32>,
    scene_samp: sampler,
    sea: Sea,
    base: vec4<f32>,
    world_pos: vec3<f32>,
    ocean: bool,
    strength: f32,
    pixel: vec2<f32>,
    footprint: f32,
) -> vec4<f32> {
    let to_eye = sea.eye - world_pos;
    let dist = length(to_eye);
    let v = to_eye / max(dist, 0.001);
    var calm = 0.42;
    var rough = 0.45;
    var shine = 0.3;
    if ocean {
        calm = 1.0;
        rough = 1.0;
        shine = 1.0;
    }
    let t = sea.t;
    // The faster a river runs, the rougher it is; from a run on it shows white.
    let speed = length(sea.run.flow);
    rough = mix(rough, 1.0, smoothstep(0.5, 9.0, speed));
    let rapid = smoothstep(4.5, 12.0, speed);
    let wv = waves_on(sea.run, world_pos.xz, t, calm, footprint);
    let sw = swell(world_pos.xz, t, calm);
    let n = normalize(vec3<f32>(
        -(wv.x * rough + sw.y),
        1.0,
        -(wv.y * rough + sw.z),
    ));
    let ndv = clamp(dot(n, v), 0.0, 1.0);
    // Schlick's mirror share of water, 2 % straight down and all of it at a flat angle.
    let mirror = (0.02 + 0.98 * pow(1.0 - ndv, 5.0)) * min(strength, 1.0);
    var r = reflect(-v, n);
    r.y = abs(r.y);
    var sky = mix(sea.fog, sea.sky, pow(clamp(r.y, 0.0, 1.0), 0.5));
    // The far shore, the trees and the houses in the water: the mirrored ray of a calmer
    // sheet (the fine waves would scatter the image to noise), marched through the frame.
    let n_image = normalize(vec3<f32>(
        -(wv.x * rough * 0.3 + sw.y),
        1.0,
        -(wv.y * rough * 0.3 + sw.z),
    ));
    var r_image = reflect(-v, n_image);
    r_image.y = abs(r_image.y);
    // Looked down on, water mirrors a fiftieth of what stands over it: the march is left out
    // where its image would not show, and comes in softly from there.
    let shows = smoothstep(0.03, 0.06, mirror);
    if (shows > 0.0) {
        // The view from under the water knows all of it, the march what the frame shows: that one
        // is for water at another height, and for the moment the first one comes and goes.
        let whole = from_below(mirror_pic, scene_samp, sea, world_pos, r_image);
        if (whole.a < 1.0) {
            let image = mirrored(scene, scene_samp, sea, world_pos, r_image, grain_at(pixel));
            sky = mix(sky, image.rgb, image.a * shows);
        }
        sky = mix(sky, whole.rgb, whole.a * shows);
    }
    let to_light = -normalize(sea.sun);
    // A swimmer's eye is so close that the finest wave is broad as a plate, and mirrored the sun as
    // one white blob: there the ripples on it show, and break it into sparks.
    let close = 1.0 - smoothstep(2.0, 6.0, dist);
    var r_spark = r;
    if (close > 0.0) {
        let ripple = wave_noise(vec2<f32>(
            0.94 * world_pos.x + 0.34 * world_pos.z - 0.16 * t,
            0.94 * world_pos.z - 0.34 * world_pos.x + 0.05 * t,
        ) / 0.1);
        let tilt = 0.2 * close * vec2<f32>(
            0.94 * ripple.y - 0.34 * ripple.z,
            0.34 * ripple.y + 0.94 * ripple.z,
        );
        r_spark = reflect(-v, normalize(n - vec3<f32>(tilt.x, 0.0, tilt.y)));
    }
    let rl = max(dot(r_spark, to_light), 0.0);
    // Sparks where a wave's facet mirrors the sun. Where the waves are too fine for the screen
    // their sparks run together into the sun's path: narrow to the sides, long toward the eye.
    var flat_r = reflect(-v, vec3<f32>(0.0, 1.0, 0.0));
    let side = dot(normalize(flat_r.xz), normalize(to_light.xz));
    let rise = flat_r.y - to_light.y;
    let toward = max(side, 0.0);
    // The path shows on the facets that lean toward the sun, so the waves break it up.
    let lean = smoothstep(-0.02, 0.07, dot(wv.xy * rough + sw.yz, normalize(to_light.xz)));
    // Close by every facet is seen by itself, and the path would be a white stem over them.
    let path = pow(toward, 1400.0) * exp(-rise * rise * 9.0) * (0.2 + 1.5 * lean) * (1.0 - close);
    // The sparks keep to a fan about the sun's path, wider near the eye.
    let fan = pow(toward, 90.0);
    let sun_rgb = sun_colour(sea.spec, sea.diffuse, sea.night);
    let glitter = min(
        sun_rgb * (3.4 * pow(rl, mix(420.0, 1500.0, close)) * fan + 0.05 * pow(rl, 30.0) + 2.0 * shine * path),
        vec3<f32>(0.85),
    );
    // Crests a little lighter, troughs a little darker, as light gathers and thins in them.
    let body = base.rgb * (1.0 + 0.22 * wv.z * strength);
    var rgb = mix(body, sky, mirror * (0.6 + 0.3 * shine)) + glitter * strength;
    // At sea the highest crests break into flecks of foam, lit like the land, and where a river
    // runs fast lower ones too.
    if (ocean || rapid > 0.0) {
        let lit = clamp(
            sea.ambient + sea.diffuse * 0.6,
            vec3<f32>(0.0),
            vec3<f32>(1.0),
        );
        // The lace is worked out on the crests alone, the few places that show it.
        let breaking = smoothstep(0.76 - 0.3 * rapid, 0.94 - 0.2 * rapid, wv.w)
            * select(rapid, 1.0, ocean);
        if (breaking > 0.0) {
            rgb = mix(rgb, lit, breaking * lace_on(sea.run, world_pos.xz, t, footprint)
                * 0.6 * min(strength, 1.0));
        }
    }
    var alpha = mix(base.a, 1.0, mirror);
    // The shore: where the ground comes up under the sheet the water thins out over it, so the two
    // meet without an edge. At sea the swell leaves foam there, torn, here and not there, and gone
    // again: a band of one breadth was a chalk line round every pond and every rock. Near the eye
    // alone: the frame's distances are too coarse far out.
    let bed = textureSampleLevel(scene, scene_samp, pixel / sea.viewport, 0.0).a;
    if (bed >= 0.0) {
        // The ground's depth under the sheet, not the ray's way through the water: seen from
        // above a ray's way is the depth itself, and a shoal a yard under the sheet was foam
        // all over.
        let under = max(bed - dist, 0.0) * clamp(abs(v.y), 0.15, 1.0);
        let near = (1.0 - smoothstep(90.0, 220.0, dist)) * min(strength, 1.0);
        let thin = smoothstep(0.0, 0.18 + 0.27 * calm, under + 0.02);
        alpha *= mix(1.0, thin, near);
        // No swell reaches past 0.62 yards of water, and most of the sea is deeper: there, and
        // far from the eye, neither the run nor the foam's threads are worked out.
        if (ocean && near > 0.0 && under < 0.62) {
            // Where the swell runs up just now, by stretches of the shore some ten yards long.
            let run = wave_noise(world_pos.xz / 9.0 + vec2<f32>(0.21, -0.16) * t).x;
            let reach = 0.12 + 0.5 * smoothstep(0.35, 0.8, run);
            let edge = 1.0 - smoothstep(0.25 * reach, reach, under);
            var foam = 0.0;
            if (edge > 0.0 && run > 0.3) {
                foam = edge * lace(world_pos.xz, t, footprint)
                    * smoothstep(0.3, 0.65, run) * near;
            }
            if (foam > 0.0) {
                let lit = clamp(
                    sea.ambient + sea.diffuse * 0.6,
                    vec3<f32>(0.0),
                    vec3<f32>(1.0),
                );
                rgb = mix(rgb, lit, foam * 0.6);
                alpha = max(alpha, foam * 0.6);
            }
        }
    }
    // Toward the far-clip wall the sheet passes into the look a far view's water has behind it.
    let wall = sea.wall;
    let eye_z = sea.eye_z;
    if (wall > 0.0 && eye_z > 0.5 * wall) {
        let far = from_afar(
            base,
            v,
            to_light,
            sea.fog,
            sea.sky,
            sun_rgb,
            ocean,
            strength,
            glints(world_pos.xz, t, footprint),
            from_below(mirror_pic, scene_samp, sea, world_pos, flat_r),
        );
        return mix(vec4<f32>(rgb, alpha), far, smoothstep(0.5, 0.96, eye_z / wall));
    }
    return vec4<f32>(rgb, alpha);
}
