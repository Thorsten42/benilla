// tortoise: lamp halos. The air round a lamp catches its light, and shows it to the eye all along
// the way that passes the lamp: bright at the lamp, wide and dim round it, wider and brighter the
// thicker the mist and in its small clouds. One quad a lamp, turned to the eye and added onto the
// frame before the glow; the way ends where the frame's depth does, so a wall or the ground
// before the lamp keeps the air behind it dark. The frame is gamma bytes here, as in the glow.
// Off (`lampLight` 0) nothing is drawn. After the lamps come the sparks of the lava near the eye,
// a quad each, whose whole flight follows from the moment and a number of its own.

const MAX_HALOS: u32 = 128u;
// The places sparks rise from, and the sparks of each.
const MAX_EMBERS: u32 = 64u;
const SPARKS: u32 = 4u;
// What the strongest glow's middle adds at most.
const BRIGHTEST: f32 = 0.7;

struct Halo {
    // xyz = where the lamp hangs in the world, w = the yards from it at which its glow ends.
    place: vec4<f32>,
    // rgb = what the glow's middle adds at full strength, w = the yards its bright core takes.
    light: vec4<f32>,
}

struct Halos {
    clip_from_world: mat4x4<f32>,
    // xyz = the eye in the world, w = the near plane's distance.
    eye: vec4<f32>,
    // xyz = the picture's right in the world, w = the frame's strength.
    right: vec4<f32>,
    // xyz = the picture's up in the world, w = the yards at which a lamp's halo is gone.
    up: vec4<f32>,
    // xyz = where the eye looks, w = the share of a glow a yard of the air takes.
    toward: vec4<f32>,
    // xy = the size in pixels of the frame the halos are added onto; the depth may be smaller.
    // zw = half the view's width and height at one yard.
    frame: vec4<f32>,
    // x = the moment, seconds; y = how bright the sparks are; z = the lamps drawn before them;
    // w = the yards from the eye at which a spark is gone.
    sparks: vec4<f32>,
    lamps: array<Halo, MAX_HALOS>,
    // xyz = a place on the lava, w = how far round it, in yards, its sparks begin.
    embers: array<vec4<f32>, MAX_EMBERS>,
}

@group(0) @binding(0) var depth: texture_depth_2d;
@group(0) @binding(1) var<uniform> halos: Halos;

struct HaloOut {
    @builtin(position) position: vec4<f32>,
    // rgb = the glow's light, with the frame's strength and the distance's fade in it, w = its core.
    @location(0) @interpolate(flat) light: vec4<f32>,
    // xyz = the lamp from the eye, w = the yards from it at which its glow ends.
    @location(1) @interpolate(flat) lamp: vec4<f32>,
}

// Four numbers of 0 to 1 that follow from three whole ones.
fn chance(a: u32, b: u32, c: u32) -> vec4<f32> {
    var v = vec4<u32>(a, b, c, a ^ (b << 7u)) * 1664525u + 1013904223u;
    v.x += v.y * v.w; v.y += v.z * v.x; v.z += v.x * v.y; v.w += v.y * v.z;
    v = v ^ (v >> vec4<u32>(16u));
    v.x += v.y * v.w; v.y += v.z * v.x; v.z += v.x * v.y; v.w += v.y * v.z;
    return vec4<f32>(v >> vec4<u32>(8u)) / 16777216.0;
}

// The spark `index`: it leaves the lava, rises and sways as it slows, and dies from yellow to
// red. A third of the time it rests, so sparks come singly and in little bursts.
fn spark(index: u32, corner: vec2<f32>) -> HaloOut {
    let ember = halos.embers[index / SPARKS];
    let own = chance(index, u32(abs(ember.x) * 8.0), u32(abs(ember.z) * 8.0));
    let lives = halos.sparks.x / (1.6 + 2.2 * own.x) + own.y * 64.0;
    let life = fract(lives);
    let luck = chance(index + 977u, u32(lives), u32(own.z * 4096.0));
    let start = ember.xyz + vec3<f32>(luck.x - 0.5, 0.0, luck.y - 0.5) * (2.0 * ember.w);
    let height = (1.2 + 3.6 * luck.z * luck.z) * (1.0 - (1.0 - life) * (1.0 - life));
    let sway = life * (0.25 + 0.5 * own.w);
    let turn = 6.2831853 * luck.x + life * (3.0 + 4.0 * own.z);
    let place = start + vec3<f32>(sin(turn) * sway, height, cos(turn * 0.8) * sway);
    let to = place - halos.eye.xyz;
    let away = length(to);
    let before = dot(to, halos.toward.xyz);
    // Never smaller than a pixel or so, and dimmer instead: a point under a pixel flashes.
    let pixel = 2.0 * halos.frame.w * max(before, 0.1) / halos.frame.y;
    let size = 0.07 + 0.08 * own.w;
    let ends = max(size, 1.3 * pixel);
    let shown = min(size * size / (ends * ends) * 1.6, 1.0);
    let glows = smoothstep(0.0, 0.06, life) * pow(1.0 - life, 1.4) * step(luck.w, 0.7);
    let far = 1.0 - smoothstep(halos.sparks.w * 0.6, halos.sparks.w, away);
    let close = smoothstep(0.4, 1.2, before);
    let hue = mix(vec3<f32>(1.0, 0.8, 0.36), vec3<f32>(1.0, 0.24, 0.05), smoothstep(0.0, 0.7, life));
    var out: HaloOut;
    let at = place + (halos.right.xyz * corner.x + halos.up.xyz * corner.y) * (ends * 1.1);
    out.position = halos.clip_from_world * vec4<f32>(at, 1.0);
    // The core below 0 tells the pixel that this is a spark.
    out.light = vec4<f32>(hue * (halos.sparks.y * glows * far * close * shown), -1.0);
    out.lamp = vec4<f32>(to, ends);
    return out;
}

@vertex
fn vs_halo(@builtin(vertex_index) vertex: u32, @builtin(instance_index) instance: u32) -> HaloOut {
    // Two triangles: (-1,-1) (1,-1) (1,1), (-1,-1) (1,1) (-1,1).
    var corners = array<vec2<f32>, 6>(
        vec2<f32>(-1.0, -1.0), vec2<f32>(1.0, -1.0), vec2<f32>(1.0, 1.0),
        vec2<f32>(-1.0, -1.0), vec2<f32>(1.0, 1.0), vec2<f32>(-1.0, 1.0),
    );
    let lamps = u32(halos.sparks.z);
    if (instance >= lamps) {
        return spark(instance - lamps, corners[vertex]);
    }
    let lamp = halos.lamps[instance];
    let to = lamp.place.xyz - halos.eye.xyz;
    let ends = lamp.place.w;
    // A little wider than the glow: seen aslant its rim lies outside a quad through its middle.
    let at = lamp.place.xyz
        + (halos.right.xyz * corners[vertex].x + halos.up.xyz * corners[vertex].y) * (ends * 1.2);
    let away = length(to);
    let before = dot(to, halos.toward.xyz);
    // Gone at the far end, so none comes on at once as the eye travels, and gone as the eye comes
    // up to the lamp or past it, where the quad would fill the picture and then leave it.
    let far = 1.0 - smoothstep(halos.up.w * 0.7, halos.up.w, away);
    let close = smoothstep(ends * 0.15, ends * 0.7, before);
    var out: HaloOut;
    out.position = halos.clip_from_world * vec4<f32>(at, 1.0);
    let air = exp(-halos.toward.w * away);
    out.light = vec4<f32>(lamp.light.rgb * (halos.right.w * far * close * air), lamp.light.w);
    out.lamp = vec4<f32>(to, ends);
    return out;
}

@fragment
fn fs_halo(in: HaloOut) -> @location(0) vec4<f32> {
    // The pixel's place in the picture, -1 to 1 either way, y up.
    let screen = in.position.xy / halos.frame.xy * vec2<f32>(2.0, -2.0) + vec2<f32>(-1.0, 1.0);
    let aim = halos.toward.xyz
        + halos.right.xyz * (screen.x * halos.frame.z)
        + halos.up.xyz * (screen.y * halos.frame.w);
    let a_yard = length(aim);
    let way = aim / a_yard;
    // The way passes the lamp `off` yards from it, `by` yards from the eye.
    let by = dot(in.lamp.xyz, way);
    let off = length(in.lamp.xyz - way * by);
    if (off >= in.lamp.w) {
        discard;
    }
    // Where the way ends. The depth is reversed and has no far end: a pixel of open sky reads 0.
    let size = vec2<f32>(textureDimensions(depth));
    let at = min(in.position.xy * (size / halos.frame.xy), size - vec2<f32>(1.0));
    let raw = textureLoad(depth, vec2<i32>(at), 0);
    var scene = 1.0e6;
    if (raw > 1.0e-7) {
        scene = min(halos.eye.w / raw * a_yard, scene);
    }
    if (in.light.w < 0.0) {
        // A spark is a thing, not air: whole before what the frame shows there, none behind it.
        let round = smoothstep(0.0, 0.7, 1.0 - off / in.lamp.w);
        return vec4<f32>(in.light.rgb * (1.5 * round * step(by, scene)), 0.0);
    }
    // The light the air sends to the eye from all along the way, each yard of it by the lamp's
    // distance squared: a closed form, 1 for an endless way through the lamp itself. Behind a
    // wall that stands well before the lamp there is none, as the lamp lights the wall's far side.
    let core = in.light.w;
    let wide = sqrt(off * off + core * core);
    let along = (atan((scene - by) / wide) + atan(by / wide)) * (0.31830989 * core / wide);
    let hidden = smoothstep(-0.5 * in.lamp.w, 0.0, scene - by);
    let rim = 1.0 - off / in.lamp.w;
    let sent = in.light.rgb * (along * hidden * rim * rim);
    // The nearer its middle the slower it brightens, so the glow has no flat disc in it.
    let most = max(sent.r, max(sent.g, sent.b));
    return vec4<f32>(sent / (1.0 + most / BRIGHTEST), 0.0);
}
