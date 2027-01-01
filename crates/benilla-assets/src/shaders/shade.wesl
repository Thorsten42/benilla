// tortoise: the drawn shadows (`benilla_world::shades`), as the ground, the ground cover, walls and
// standing models read them. Imported as `benilla_assets::shaders::shade`.

import benilla_assets::shaders::water;

// The light buffer's rows (`ShadesFrame::rows`).
struct Shade {
    // xyz: a place less the centre against them = the picture's sides, -1 to 1.
    right: vec4<f32>, // w = a texel, yards
    up: vec4<f32>,    // w = a texel, of the picture's side
    // xyz: the same = the depth less a half, more toward the light; w = the bias
    toward: vec4<f32>,
    // w = 0 without a picture, else 1 and how strong the sun is (`sunlight`), 0 to 1
    centre: vec4<f32>,
    // x = trees and buildings are in it, from 1 up; above 1 a second picture of them, that many
    // times finer, lies round the centre; y = soft edges, and from 2 up the rays' own picture
    // (`traced`); z = the bodies' share of the reach; w = how far the map's baked shadows step
    // aside, by the sun's height
    kind: vec4<f32>,
}

// How far from the eye the rays' shadows reach, yards: `benilla_world::shades::rays::REACH`.
const RAYS_REACH: f32 = 500.0;
// A pixel and the four beside it.
const BESIDE: array<vec2<i32>, 5> = array<vec2<i32>, 5>(
    vec2<i32>(0, 0), vec2<i32>(1, 0), vec2<i32>(-1, 0), vec2<i32>(0, 1), vec2<i32>(0, -1),
);

// What the rays found for the fragment at `at`, its own position (`benilla_world::shades::rays`):
// x = how much of the light reaches it, y = how far that stands for it. That is 0 where their
// picture holds another surface, as it does behind a body and at a leaf's rim, and where there is
// none. A texel packs the light, in 64 steps, and the distance of the surface it was asked for.
fn traced(s: Shade, pic: texture_depth_2d_array, at: vec4<f32>) -> vec2<f32> {
    if (s.kind.y < 1.5 || textureNumLayers(pic) < 4u) {
        return vec2<f32>(1.0, 0.0);
    }
    let away = 1.0 / at.w;
    for (var i = 0; i < 5; i++) {
        let texel = 64.0 * textureLoad(pic, vec2<i32>(at.xy) + BESIDE[i], 3, 0);
        let light = floor(texel);
        let there = exp2(12.0 * (texel - light)) - 1.0;
        if (abs(there - away) < 0.01 * away) {
            return vec2<f32>(
                light / 63.0,
                1.0 - smoothstep(0.8 * RAYS_REACH, RAYS_REACH, away),
            );
        }
    }
    return vec2<f32>(1.0, 0.0);
}

// Whether the sun comes through the crowns along the ray that meets the height 0 at `at`, where
// `share` of them lets it through. The game's crowns are shells of leaves in layers, closed to the
// sun from every side, and a wood under them had one even shade; every layer along a ray is open
// here or none is, so light falls in patches of some yards with rims as ragged as leaves are, and
// in flecks beside them.
fn crown_open(at: vec2<f32>, share: f32) -> bool {
    let broad = water::wave_noise(at / 11.0).x;
    let mid = water::wave_noise(at / 3.4 + vec2<f32>(17.3, 5.1)).x;
    let fine = water::wave_noise(at / 0.8 + vec2<f32>(3.7, 9.1)).x;
    let leaf = water::wave_noise(at / 0.27 + vec2<f32>(23.1, 11.9)).x;
    let fleck = water::wave_noise(at / 1.5 + vec2<f32>(41.9, 23.7)).x + 0.1 * fine + 0.1 * leaf;
    return 0.58 * broad + 0.22 * mid + 0.12 * fine + 0.08 * leaf > 1.0 - share || fleck > 0.93;
}

fn reading(
    pic: texture_depth_2d_array,
    samp: sampler_comparison,
    uv: vec2<f32>,
    layer: i32,
    depth: f32,
    texel: f32,
    soft: bool,
) -> f32 {
    var sum = 0.0;
    if soft {
        for (var y = -1; y <= 1; y++) {
            for (var x = -1; x <= 1; x++) {
                sum += textureSampleCompareLevel(pic, samp,
                    uv + 1.3 * texel * vec2<f32>(f32(x), f32(y)), layer, depth);
            }
        }
        return sum / 9.0;
    }
    for (var i = 0; i < 4; i++) {
        let off = vec2<f32>(f32(i & 1), f32(i >> 1u)) - 0.5;
        sum += textureSampleCompareLevel(pic, samp, uv + 1.2 * texel * off, layer, depth);
    }
    return 0.25 * sum;
}

// What the pictures say of the light past trees and buildings round the place `p`, for the rays to
// go by (`rays_shade.wesl`): x = 1 where all of it comes through, 0 where none does, between them
// where the rim of a shadow or something as fine lies within two texels; y = 1 where the pictures
// reach.
fn told(
    s: Shade,
    pic: texture_depth_2d_array,
    samp: sampler_comparison,
    p: vec3<f32>,
    n: vec3<f32>,
) -> vec2<f32> {
    let q = p + n * (1.7 * s.right.w) - s.centre.xyz;
    let across = vec2<f32>(dot(s.right.xyz, q), dot(s.up.xyz, q));
    let side = max(abs(across.x), abs(across.y));
    if (side >= 0.75) {
        return vec2<f32>(0.5, 0.0);
    }
    let depth = 0.5 + dot(s.toward.xyz, q) + s.toward.w;
    let wide = vec2<f32>(0.5 + 0.5 * across.x, 0.5 - 0.5 * across.y);
    var light = block(pic, samp, wide, 0, depth, s.up.w);
    if (s.kind.x > 1.0 && side * s.kind.x < 0.97) {
        // The finer picture has flecks of light and twigs that the wide one is too coarse for.
        let close = vec2<f32>(0.5 + 0.5 * s.kind.x * across.x, 0.5 - 0.5 * s.kind.x * across.y);
        light = 0.5 * (light + block(pic, samp, close, 2, depth, s.up.w));
    }
    return vec2<f32>(light, 1.0);
}

// The mean of the sixteen texels round a place.
fn block(
    pic: texture_depth_2d_array,
    samp: sampler_comparison,
    uv: vec2<f32>,
    layer: i32,
    depth: f32,
    texel: f32,
) -> f32 {
    var sum = 0.0;
    for (var i = 0; i < 4; i++) {
        let off = vec2<f32>(f32(i & 1), f32(i >> 1u)) * 2.0 - 1.0;
        sum += dot(textureGatherCompare(pic, samp, uv + texel * off, layer, depth), vec4<f32>(1.0));
    }
    return sum / 16.0;
}

// How much of the light reaches the place `p` (1 all of it): x past bodies, y past trees and
// buildings, z = how far the picture stands for those here. `n` is the surface's own direction, and
// `at` the fragment's position, by which the rays' picture is found.
fn lit(
    s: Shade,
    pic: texture_depth_2d_array,
    samp: sampler_comparison,
    p: vec3<f32>,
    n: vec3<f32>,
    at: vec4<f32>,
) -> vec3<f32> {
    if (s.centre.w < 0.5) {
        return vec3<f32>(1.0, 1.0, 0.0);
    }
    let ray = traced(s, pic, at);
    // Off the surface by what the readings span, so it does not shade itself.
    let q = p + n * ((0.8 + 0.9 * min(s.kind.y, 1.0)) * s.right.w) - s.centre.xyz;
    let across = vec2<f32>(dot(s.right.xyz, q), dot(s.up.xyz, q));
    let side = max(abs(across.x), abs(across.y));
    if (side >= 1.0) {
        return vec3<f32>(1.0, ray);
    }
    let uv = vec2<f32>(0.5 + 0.5 * across.x, 0.5 - 0.5 * across.y);
    let depth = 0.5 + dot(s.toward.xyz, q) + s.toward.w;
    let soft = s.kind.y > 0.5;
    var light = vec3<f32>(1.0, 1.0, 0.0);
    if (side < s.kind.z) {
        let body = reading(pic, samp, uv, 1, depth, s.up.w, soft);
        light.x = mix(1.0, body, 1.0 - smoothstep(0.8, 1.0, side / s.kind.z));
    }
    let near = (1.0 - smoothstep(0.75, 0.98, side)) * min(s.kind.x, 1.0);
    if (near > 0.0 && ray.y < 1.0) {
        // Round the eye the finer picture alone, farther out the wide one, and over a few yards
        // between them both.
        let fine = select(0.0, 1.0 - smoothstep(0.8, 0.97, side * s.kind.x), s.kind.x > 1.0);
        light.y = 0.0;
        if (fine > 0.0) {
            let close = vec2<f32>(
                0.5 + 0.5 * s.kind.x * across.x,
                0.5 - 0.5 * s.kind.x * across.y,
            );
            light.y = fine * reading(pic, samp, close, 2, depth, s.up.w, soft);
        }
        if (fine < 1.0) {
            light.y += (1.0 - fine) * reading(pic, samp, uv, 0, depth, s.up.w, soft);
        }
        light.z = near;
    }
    if (ray.y > 0.0) {
        // What the rays found, in place of the light's picture.
        light.y = select(ray.x, mix(light.y, ray.x, ray.y), light.z > 0.0);
        light.z = max(light.z, ray.y);
    }
    return light;
}

// A body's shadow (`body`, 1 none) on what has `rest` of the light left: deeper than a tree's, so
// that the body stands on its ground as the reference's oval has it, and faint where there is
// shade already. Below 0 is darker than the maps' baked shadow.
fn under_body(rest: f32, body: f32) -> f32 {
    return rest - (1.0 - body) * (0.15 + 1.25 * rest);
}

// The ground, whose map has shadows of its own, `baked` (1 lit; below 0 there is no such map here):
// near the height of the sun they were baked in they stand, and as it sinks the drawn ones take
// their place.
fn on_ground(
    s: Shade,
    pic: texture_depth_2d_array,
    samp: sampler_comparison,
    p: vec3<f32>,
    baked: f32,
    at: vec4<f32>,
) -> f32 {
    let drawn = lit(s, pic, samp, p, vec3<f32>(0.0, 1.0, 0.0), at);
    let aside = select(1.0, s.kind.w, baked >= 0.0);
    return under_body(mix(abs(baked), drawn.y, drawn.z * aside), drawn.x);
}

// What the light `rest` ([`on_ground`]) leaves of the colour at `p`. By the reference's law shade is
// a flat three tenths darker. With a sun in the picture its light is warm and strong and the shade
// deeper and cool, as under Forever's trees; far off the reference's law comes back, so the ground
// meets the far view as it always did.
fn sunlight(s: Shade, p: vec3<f32>, rest: f32) -> vec3<f32> {
    let flat_law = vec3<f32>(0.3 * rest + 0.7);
    let sun = (s.centre.w - 1.0) * (1.0 - smoothstep(250.0, 700.0, distance(p, s.centre.xyz)));
    if (sun <= 0.0) {
        return flat_law;
    }
    let law = mix(vec3<f32>(0.5, 0.54, 0.6), vec3<f32>(1.38, 1.22, 0.98), rest);
    return mix(flat_law, max(law, vec3<f32>(0.34)), sun);
}

// The colour `lit` in the light `sun` ([`sunlight`]). What shade takes it takes; what a strong sun
// adds eases out toward white, so it lifts dark stone and leaves bright sand as it was.
fn shone(lit: vec3<f32>, sun: vec3<f32>) -> vec3<f32> {
    let more = max(sun - 1.0, vec3<f32>(0.0));
    return lit * sun / (1.0 + more * clamp(lit * 1.6, vec3<f32>(0.0), vec3<f32>(1.0)));
}

// The same for a wall or a model with a lit side of its own: what is turned from the light has none
// to lose, and what faces it takes half the sun's gain, for its own light already tells its sides.
fn on_model(
    s: Shade,
    pic: texture_depth_2d_array,
    samp: sampler_comparison,
    p: vec3<f32>,
    n: vec3<f32>,
    at: vec4<f32>,
) -> vec3<f32> {
    if (s.centre.w < 0.5) {
        return vec3<f32>(1.0);
    }
    let to = normalize(s.toward.xyz);
    let faces = smoothstep(0.02, 0.3, dot(n, to));
    if (faces <= 0.0) {
        return vec3<f32>(1.0);
    }
    let drawn = lit(s, pic, samp, p, n, at);
    let light = sunlight(s, p, under_body(mix(1.0, drawn.y, drawn.z), drawn.x));
    return mix(vec3<f32>(1.0), select(light, 0.5 + 0.5 * light, light > vec3<f32>(1.0)), faces);
}

// What the sun's own light leaves of a tree's or a building's side turned from it: by the
// reference's law such a side has the full ambient light, so a wood at noon stood as bright on its
// shady side as in the open.
const TURNED: vec3<f32> = vec3<f32>(0.52, 0.58, 0.74);

// [`on_model`] for what stands, trees and buildings: with a sun in the picture the side turned from
// it lies in shade of its own.
fn on_still(
    s: Shade,
    pic: texture_depth_2d_array,
    samp: sampler_comparison,
    p: vec3<f32>,
    n: vec3<f32>,
    at: vec4<f32>,
) -> vec3<f32> {
    let light = on_model(s, pic, samp, p, n, at);
    let sun = (s.centre.w - 1.0) * (1.0 - smoothstep(250.0, 700.0, distance(p, s.centre.xyz)));
    if (sun <= 0.0) {
        return light;
    }
    let away = 1.0 - smoothstep(-0.1, 0.3, dot(n, normalize(s.toward.xyz)));
    return light * mix(vec3<f32>(1.0), TURNED, sun * away);
}
