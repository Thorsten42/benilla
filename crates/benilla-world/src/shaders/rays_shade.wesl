// tortoise: the drawn shadows asked of the world itself with rays (`benilla_world::shades::rays`).
// `fs_trace` sends two from each pixel of what the eye sees toward the sun's disc, sixteen pixels
// together spread over the whole of it, where the light's pictures leave a doubt; `fs_smooth` takes
// those sixteen together where the rim of a shadow is that wide, and packs the light with the
// surface's distance into the layer that `shade.wesl`'s `traced` reads.

import benilla_assets::shaders::shade;
import bevy_core_pipeline::fullscreen_vertex_shader::FullscreenVertexOutput;

enable wgpu_ray_query;

struct Rays {
    // The way from the eye to a pixel for a yard of depth: the picture's corner, a pixel's step
    // along each of its sides. w of the last two: the projection's two numbers for the depth.
    corner: vec4<f32>,
    across: vec4<f32>,
    down: vec4<f32>,
    // xyz = the eye in the scene's own space, w = how far the rays' shadows reach, yards
    eye: vec4<f32>,
    // xyz = the way to the sun, w = how wide its disc is: the radius for a yard of distance
    to: vec4<f32>,
    // Two ways across the disc.
    side: vec4<f32>,
    over: vec4<f32>,
    // xy = what a yard of height moves a ray of light by, z = the share of the crowns that lets
    // the sun through (`shades_cast.wesl`)
    gaps: vec4<f32>,
    // xyz = where the scene's own space begins in the world
    origin: vec4<f32>,
    // The light's pictures, as the materials have them.
    shade: shade::Shade,
}

@group(0) @binding(0) var<uniform> rays: Rays;
@group(0) @binding(1) var seen_depth: texture_depth_2d;
@group(0) @binding(2) var seen_normal: texture_2d<f32>;
@group(0) @binding(3) var scene: acceleration_structure;
// A triangle with holes each (`rays_scene.wesl`'s `cs_holes`).
@group(0) @binding(4) var<storage, read> holes: array<vec4<u32>>;
@group(0) @binding(5) var masks: texture_2d_array<f32>;
@group(0) @binding(6) var masks_samp: sampler;
@group(0) @binding(7) var traced: texture_2d<f32>;
@group(0) @binding(8) var pictures: texture_depth_2d_array;
@group(0) @binding(9) var pictures_samp: sampler_comparison;

// Between the kinds of surface `rays_seen.wesl` tells: a room's, leaves, what stands, the land.
const UNDER_LEAVES: f32 = 0.2;
const UNDER_STANDS: f32 = 0.55;
const UNDER_LAND: f32 = 0.85;

// The way from the eye to the middle of a pixel, for a yard of depth.
fn way(px: vec2<i32>) -> vec3<f32> {
    let at = vec2<f32>(px) + 0.5;
    return rays.corner.xyz + rays.across.xyz * at.x + rays.down.xyz * at.y;
}

// How deep into the picture the surface at a pixel lies, yards; 0 for the sky.
fn deep(px: vec2<i32>) -> f32 {
    let depth = textureLoad(seen_depth, px, 0);
    return select(0.0, rays.down.w / (depth + rays.across.w), depth > 0.0);
}

// Whether the texture of a triangle with holes is closed where a ray meets it, and whether that is
// a crown's.
fn closed(c: RayIntersection) -> vec2<bool> {
    let hole = holes[c.instance_custom_data + c.primitive_index];
    let b = c.barycentrics;
    var uv = (1.0 - b.x - b.y) * unpack2x16float(hole.x)
        + b.x * unpack2x16float(hole.y)
        + b.y * unpack2x16float(hole.z);
    let rim = vec2<bool>((hole.w & 65536u) != 0u, (hole.w & 131072u) != 0u);
    uv = select(uv, clamp(uv, vec2<f32>(0.002), vec2<f32>(0.998)), rim);
    let a = textureSampleLevel(masks, masks_samp, uv, i32(hole.w & 0xffffu), 0.0).r;
    return vec2<bool>(a >= 0.5, (hole.w & 262144u) != 0u);
}

// How far along the ray from `foot` something stands that blocks the sun; 0 when nothing does.
fn blocked(foot: vec3<f32>, dir: vec3<f32>, skip: f32) -> f32 {
    var rq: ray_query;
    rayQueryInitialize(
        &rq,
        scene,
        RayDesc(RAY_FLAG_TERMINATE_ON_FIRST_HIT, 0xffu, skip, 600.0, foot, dir),
    );
    // Whether the crowns are open along this ray: asked once, at the first leaf that would close
    // it, as every layer of a crown opens together.
    var asked = false;
    var open = false;
    while (rayQueryProceed(&rq)) {
        let c = rayQueryGetCandidateIntersection(&rq);
        let shut = closed(c);
        if (!shut.x) {
            continue;
        }
        if (shut.y && rays.gaps.z > 0.0) {
            if (!asked) {
                asked = true;
                let place = foot + dir * c.t + rays.origin.xyz;
                open = shade::crown_open(place.xz - rays.gaps.xy * place.y, rays.gaps.z);
            }
            if (open) {
                continue;
            }
        }
        rayQueryConfirmIntersection(&rq);
    }
    let hit = rayQueryGetCommittedIntersection(&rq);
    return select(max(hit.t, 1e-3), 0.0, hit.kind == RAY_QUERY_INTERSECTION_NONE);
}

// From here on a pixel sends one ray in place of two, yards from the eye: a pixel is wider there
// than the rim of most shadows, and sixteen of them together still see all of the disc.
const ONE_RAY: f32 = 90.0;

// The sun's disc is spread over sixteen pixels: each has two of its 32 places, one of the inner and
// one of the outer half, or one of every second, and what lies beside it on the picture lies far
// from it on the disc.
const SPREAD: array<u32, 16> = array<u32, 16>(
    0u, 8u, 2u, 10u, 12u, 4u, 14u, 6u, 3u, 11u, 1u, 9u, 15u, 7u, 13u, 5u,
);

// x = how much of the light comes through, under 0 where the pictures have the say; y = how far off
// what blocks it stands, 0 for nothing and where no ray was sent.
@fragment
fn fs_trace(in: FullscreenVertexOutput) -> @location(0) vec2<f32> {
    let px = vec2<i32>(in.position.xy);
    let away = deep(px);
    let facing = textureLoad(seen_normal, px, 0);
    if (away <= 0.0 || away > rays.eye.w || facing.w < UNDER_LEAVES) {
        return vec2<f32>(1.0, 0.0);
    }
    let n = normalize(facing.xyz * 2.0 - 1.0);
    // A wall or a leaf turned from the sun has no light to lose (`shade.wesl`'s `on_model`); the
    // land takes its shade whichever way it faces.
    if (facing.w < UNDER_LAND && dot(n, rays.to.xyz) <= 0.0) {
        return vec2<f32>(1.0, 0.0);
    }
    // Off the surface, and past what it is made of itself.
    let foot = rays.eye.xyz + way(px) * away + n * (0.03 + 0.0008 * away);
    // Nothing can differ from the pictures where all their texels round a place agree. A crown's
    // leaves share their light, which takes no ray at all.
    let told = shade::told(rays.shade, pictures, pictures_samp, foot + rays.origin.xyz, n);
    if (told.y > 0.5) {
        if (facing.w < UNDER_STANDS) {
            return vec2<f32>(-1.0, 0.0);
        }
        if (told.x <= 0.0 || told.x >= 1.0) {
            return vec2<f32>(told.x, 0.0);
        }
    }
    let skip = 0.05 + 0.001 * away;
    let place = SPREAD[u32(px.x & 3) + 4u * u32(px.y & 3)];
    var light = 0.0;
    var far = 0.0;
    let count = select(2u, 1u, away > ONE_RAY);
    for (var i = 0u; i < count; i++) {
        let k = select(f32(2u * place) + 0.5, f32(place + 16u * i), count == 2u);
        let r = rays.to.w * sqrt((k + 0.5) / 32.0);
        let turn = 2.3999632 * k;
        let dir = normalize(
            rays.to.xyz + r * (cos(turn) * rays.side.xyz + sin(turn) * rays.over.xyz),
        );
        let t = blocked(foot, dir, skip);
        light += select(0.0, 1.0 / f32(count), t <= 0.0);
        far += t;
    }
    // The blockers' mean distance, over those rays that met one.
    return vec2<f32>(light, far / max(f32(count) * (1.0 - light), 1.0));
}

@fragment
fn fs_smooth(in: FullscreenVertexOutput) -> @builtin(frag_depth) f32 {
    let px = vec2<i32>(in.position.xy);
    let away = deep(px);
    if (away <= 0.0) {
        return 0.0;
    }
    let size = vec2<i32>(textureDimensions(seen_depth));
    let facing = textureLoad(seen_normal, px, 0);
    let n = normalize(facing.xyz * 2.0 - 1.0);
    let leaves = facing.w < UNDER_STANDS;
    let here = way(px) * away;
    // A pixel's own width there, yards, and how far off the surface's plane a neighbour may lie:
    // a leaf's neighbours are other leaves of its crown, and share their light with it.
    let wide = away * length(rays.across.xyz);
    let slack = select(0.03 + 1.5 * wide, 1.5, leaves);
    let own = textureLoad(traced, px, 0).xy;
    if (own.x < 0.0) {
        return 0.0;
    }
    var all = vec2<f32>(0.0);
    var nine = vec2<f32>(0.0);
    var far = vec2<f32>(0.0);
    for (var y = -1; y <= 2; y++) {
        for (var x = -1; x <= 2; x++) {
            let at = px + vec2<i32>(x, y);
            if (any(at < vec2<i32>(0)) || any(at >= size)) {
                continue;
            }
            let d = deep(at);
            if (d <= 0.0 || abs(dot(n, way(at) * d - here)) > slack) {
                continue;
            }
            let t = textureLoad(traced, at, 0).xy;
            if (t.x < 0.0) {
                continue;
            }
            all += vec2<f32>(t.x, 1.0);
            if (x < 2 && y < 2) {
                nine += vec2<f32>(t.x, 1.0);
            }
            if (t.y > 0.0) {
                far += (1.0 - t.x) * vec2<f32>(t.y, 1.0);
            }
        }
    }
    var light = own.x;
    if (all.y > 0.0 && nine.y > 0.0) {
        // How many pixels the rim is wide: what blocks the sun stands that far off, and its disc is
        // that wide. All sixteen pixels where it is wider than they are; a rim sharper than a pixel
        // keeps its own two rays, but for a little.
        let rim = select(
            2.0 * rays.to.w * far.x / max(far.y, 1e-3) / wide,
            8.0,
            leaves,
        );
        light = mix(own.x, nine.x / nine.y, clamp(0.4 + 0.6 * rim, 0.0, 1.0));
        light = mix(light, all.x / all.y, smoothstep(1.5, 3.5, rim));
    }
    let level = floor(clamp(light, 0.0, 1.0) * 63.0 + 0.5);
    return (level + clamp(log2(1.0 + away) / 12.0, 0.0, 0.9999)) / 64.0;
}
