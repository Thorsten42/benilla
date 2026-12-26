// tortoise: lamp halos. The air round a lamp catches its light: a soft ball of the lamp's colour,
// larger and brighter the thicker the mist. One quad a lamp, turned to the eye and added onto
// the frame before the glow; the frame's depth cuts it where a wall or the ground stands before
// the lamp. The frame is gamma bytes here, as in the glow. Off (`lampLight` 0) nothing is drawn.

const MAX_HALOS: u32 = 64u;

struct Halo {
    // xyz = where the lamp hangs in the world, w = the ball's radius in yards.
    place: vec4<f32>,
    // rgb = what the ball's middle adds at full strength.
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
    // xyz = where the eye looks, w unused.
    toward: vec4<f32>,
    // xy = the size in pixels of the frame the halos are added onto; the depth may be smaller.
    frame: vec4<f32>,
    lamps: array<Halo, MAX_HALOS>,
}

@group(0) @binding(0) var depth: texture_depth_2d;
@group(0) @binding(1) var<uniform> halos: Halos;

struct HaloOut {
    @builtin(position) position: vec4<f32>,
    // The place on the quad, -1 to 1 either way.
    @location(0) local: vec2<f32>,
    // rgb = the ball's light, with the frame's strength and the distance's fade in it.
    @location(1) @interpolate(flat) light: vec3<f32>,
    // x = the lamp's distance before the eye's plane, y = the ball's radius.
    @location(2) @interpolate(flat) ball: vec2<f32>,
}

@vertex
fn vs_halo(@builtin(vertex_index) vertex: u32, @builtin(instance_index) instance: u32) -> HaloOut {
    // Two triangles: (-1,-1) (1,-1) (1,1), (-1,-1) (1,1) (-1,1).
    var corners = array<vec2<f32>, 6>(
        vec2<f32>(-1.0, -1.0), vec2<f32>(1.0, -1.0), vec2<f32>(1.0, 1.0),
        vec2<f32>(-1.0, -1.0), vec2<f32>(1.0, 1.0), vec2<f32>(-1.0, 1.0),
    );
    let lamp = halos.lamps[instance];
    let corner = corners[vertex];
    let radius = lamp.place.w;
    let at = lamp.place.xyz + (halos.right.xyz * corner.x + halos.up.xyz * corner.y) * radius;
    let away = distance(lamp.place.xyz, halos.eye.xyz);
    // Gone at the far end, so none comes on at once as the eye travels, and gone as the eye
    // comes into the ball, where the quad would fill the picture.
    let far = 1.0 - smoothstep(halos.up.w * 0.7, halos.up.w, away);
    let close = smoothstep(radius * 0.6, radius * 2.5, away);
    var out: HaloOut;
    out.position = halos.clip_from_world * vec4<f32>(at, 1.0);
    out.local = corner;
    out.light = lamp.light.rgb * (halos.right.w * far * close);
    out.ball = vec2<f32>(dot(lamp.place.xyz - halos.eye.xyz, halos.toward.xyz), radius);
    return out;
}

@fragment
fn fs_halo(in: HaloOut) -> @location(0) vec4<f32> {
    let off = length(in.local);
    if (off >= 1.0) {
        discard;
    }
    // Brightest at the lamp, gone at the ball's rim.
    let fall = (1.0 - off) * (1.0 - off);
    // How much of the ball stands before what the frame shows at this pixel: all of it before a
    // far wall, none of it behind a near one, and a soft cut where the ball meets the ground.
    // The depth is reversed and has no far end: a pixel of open sky reads 0.
    let size = vec2<f32>(textureDimensions(depth));
    let at = min(in.position.xy * (size / halos.frame.xy), size - vec2<f32>(1.0));
    let raw = textureLoad(depth, vec2<i32>(at), 0);
    var scene = 1.0e9;
    if (raw > 1.0e-7) {
        scene = halos.eye.w / raw;
    }
    let before = clamp((scene - (in.ball.x - in.ball.y)) / (2.0 * in.ball.y), 0.0, 1.0);
    return vec4<f32>(in.light * (fall * before), 0.0);
}
