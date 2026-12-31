// tortoise: the drawn shadows (`benilla_world::shades`), as the ground, the ground cover, walls and
// standing models read them. Imported as `benilla_assets::shaders::shade`.

// The light buffer's rows (`ShadesFrame::rows`).
struct Shade {
    // xyz: a place less the centre against them = the picture's sides, -1 to 1.
    right: vec4<f32>, // w = a texel, yards
    up: vec4<f32>,    // w = a texel, of the picture's side
    // xyz: the same = the depth less a half, more toward the light; w = the bias
    toward: vec4<f32>,
    centre: vec4<f32>, // w = whether there is a picture
    // x = trees and buildings are in it; y = soft edges; z = the bodies' share of the reach; w = how
    // far the map's baked shadows step aside, by the sun's height
    kind: vec4<f32>,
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

// How much of the light reaches the place `p` (1 all of it): x past bodies, y past trees and
// buildings, z = how far the picture stands for those here. `n` is the surface's own direction.
fn lit(
    s: Shade,
    pic: texture_depth_2d_array,
    samp: sampler_comparison,
    p: vec3<f32>,
    n: vec3<f32>,
) -> vec3<f32> {
    if (s.centre.w < 0.5) {
        return vec3<f32>(1.0, 1.0, 0.0);
    }
    // Off the surface by what the readings span, so it does not shade itself.
    let q = p + n * ((0.8 + 0.9 * s.kind.y) * s.right.w) - s.centre.xyz;
    let at = vec2<f32>(dot(s.right.xyz, q), dot(s.up.xyz, q));
    let side = max(abs(at.x), abs(at.y));
    if (side >= 1.0) {
        return vec3<f32>(1.0, 1.0, 0.0);
    }
    let uv = vec2<f32>(0.5 + 0.5 * at.x, 0.5 - 0.5 * at.y);
    let depth = 0.5 + dot(s.toward.xyz, q) + s.toward.w;
    let soft = s.kind.y > 0.5;
    var light = vec3<f32>(1.0, 1.0, 0.0);
    if (side < s.kind.z) {
        let body = reading(pic, samp, uv, 1, depth, s.up.w, soft);
        light.x = mix(1.0, body, 1.0 - smoothstep(0.8, 1.0, side / s.kind.z));
    }
    let near = (1.0 - smoothstep(0.75, 0.98, side)) * s.kind.x;
    if (near > 0.0) {
        light.y = reading(pic, samp, uv, 0, depth, s.up.w, soft);
        light.z = near;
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
) -> f32 {
    let drawn = lit(s, pic, samp, p, vec3<f32>(0.0, 1.0, 0.0));
    let aside = select(1.0, s.kind.w, baked >= 0.0);
    return under_body(mix(abs(baked), drawn.y, drawn.z * aside), drawn.x);
}

// The same for a wall or a model with a lit side of its own: what is turned from the light has none
// to lose.
fn on_model(
    s: Shade,
    pic: texture_depth_2d_array,
    samp: sampler_comparison,
    p: vec3<f32>,
    n: vec3<f32>,
) -> f32 {
    if (s.centre.w < 0.5) {
        return 1.0;
    }
    let to = normalize(s.toward.xyz);
    let faces = smoothstep(0.02, 0.3, dot(n, to));
    if (faces <= 0.0) {
        return 1.0;
    }
    let drawn = lit(s, pic, samp, p, n);
    return mix(1.0, under_body(mix(1.0, drawn.y, drawn.z), drawn.x), faces);
}
