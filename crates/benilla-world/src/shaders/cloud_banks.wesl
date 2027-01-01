// tortoise: seas of cloud round high peaks (`crate::cloud_banks`). `fs_march` walks each pixel's ray through
// the banks at a part of the picture's size, `fs_lay` lays that over the frame, taking only the
// marched pixels that stood before the same ground, so a ridge keeps its edge.

struct FullscreenVertexOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
}

struct Bank {
    // xyz = the middle of the foot, w = half the width.
    at: vec4<f32>,
    // x = the height, y = 1 for smoke, z = how much of the bank is drawn.
    look: vec4<f32>,
    // xyz = how far the wind has carried what it is made of, w = how whole it is, 0 to 1.
    carried: vec4<f32>,
}

struct Banks {
    // From the picture to the way a pixel looks, the eye at the origin.
    ray_from_clip: mat4x4<f32>,
    // xyz = the eye, w = the near plane's distance.
    eye: vec4<f32>,
    // xyz = the way the eye looks, w = how many banks.
    toward: vec4<f32>,
    // xyz = the way to the sun or moon, w = the storm, 0 to 1.
    sun: vec4<f32>,
    // rgb = the hour's direct light.
    day: vec4<f32>,
    ambient: vec4<f32>,
    // The game's own clouds: toward the sun, and their base.
    glow: vec4<f32>,
    base: vec4<f32>,
    // The outdoor fog's colour.
    fog: vec4<f32>,
    low_sky: vec4<f32>,
    high_sky: vec4<f32>,
    // A low sun's colours (`crate::lighting::Evening`): rgb = the side to the light, w = how far the
    // hour has come to them; rgb = the shade.
    lit: vec4<f32>,
    shade: vec4<f32>,
    banks: array<Bank, 6>,
}

@group(0) @binding(0) var depth: texture_depth_2d;
@group(0) @binding(1) var<uniform> u: Banks;
@group(0) @binding(2) var noise: texture_3d<f32>;
@group(0) @binding(3) var smooth_noise: sampler;
@group(0) @binding(4) var part: texture_2d<f32>;

const STEPS: i32 = 44;

fn grain(at: vec2<f32>) -> f32 {
    return fract(52.9829189 * fract(dot(at, vec2<f32>(0.06711056, 0.00583715))));
}

fn ray_to(uv: vec2<f32>) -> vec3<f32> {
    let far = u.ray_from_clip * vec4<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, 1.0, 1.0);
    return normalize(far.xyz / far.w);
}

// How far the frame's ground stands from the eye's plane at `uv`; the open sky far beyond all.
fn ground(uv: vec2<f32>) -> f32 {
    let size = vec2<f32>(textureDimensions(depth));
    let raw = textureLoad(depth, vec2<i32>(clamp(uv * size, vec2<f32>(0.0), size - 1.0)), 0);
    return select(1.0e6, u.eye.w / max(raw, 1.0e-9), raw > 1.0e-7);
}

// How thick bank `b` is at `p`, 0 to 1. `fine` adds the small heaps.
fn thick(b: Bank, p: vec3<f32>, fine: bool) -> f32 {
    let wide = b.at.w * (1.0 + 0.25 * u.sun.w);
    let high = b.look.x * (1.0 + 0.5 * u.sun.w);
    let l = p - b.at.xyz + vec3<f32>(0.0, 0.35 * u.sun.w * b.look.x, 0.0);
    let y = l.y / high;
    if (y < -0.5 || y > 1.5) { return 0.0; }
    let wind = b.carried.xyz;
    // The outline wanders: no two sides of a bank are alike.
    let lay = textureSampleLevel(noise, smooth_noise, (p - 0.3 * wind) / (wide * 3.1) + b.at.zxy * 0.00013, 0.0).r;
    let way = length(l.xz) / wide + (lay - 0.5) * 1.05;
    // It melts from the rim inward, and what is left of it sinks and breaks up.
    let body = b.carried.w - way * way;
    if (body <= 0.0) { return 0.0; }
    let swell = textureSampleLevel(noise, smooth_noise, (p - wind) / (high * 7.0), 0.0);
    // The top: broad swells with rounded heaps on them, falling to the bank's rim.
    let top = sqrt(body) * (0.2 + 1.25 * swell.g) ;
    // The foot frays into the air.
    let foot = (0.5 - swell.r) * 0.55 + 0.12 * way;
    var f = min(top - y, (y - foot) * 1.3);
    if (fine) {
        let small = textureSampleLevel(noise, smooth_noise, (p - 1.3 * wind) / (high * 2.1), 0.0);
        f += (small.g - 0.52) * 0.75 + (small.r - 0.5) * 0.15;
    }
    return smoothstep(0.0, 0.2, f) * smoothstep(0.0, 0.35, body);
}

struct Lit { rgb: vec3<f32>, a: f32 }

fn march(b: Bank, ray: vec3<f32>, stop: f32, jitter: f32) -> Lit {
    let wide = b.at.w * 1.6 * (1.0 + 0.25 * u.sun.w);
    let high = b.look.x * (1.0 + 0.5 * u.sun.w);
    let e = u.eye.xyz - b.at.xyz;
    // The span inside the bank's flat drum.
    let lo = -0.9 * b.look.x;
    let hi = 1.5 * high;
    let ry = select(ray.y, 1.0e-5, abs(ray.y) < 1.0e-5);
    let ya = (lo - e.y) / ry;
    let yb = (hi - e.y) / ry;
    let qa = dot(ray.xz, ray.xz);
    let qb = dot(e.xz, ray.xz);
    let qc = dot(e.xz, e.xz) - wide * wide;
    let q = qb * qb - qa * qc;
    if (q <= 0.0) { return Lit(vec3<f32>(0.0), 0.0); }
    let root = sqrt(q);
    let t0 = max(max(min(ya, yb), (-qb - root) / qa), 0.0);
    let t1 = min(min(max(ya, yb), (-qb + root) / qa), stop);
    if (t1 <= t0) { return Lit(vec3<f32>(0.0), 0.0); }
    let pace = (t1 - t0) / f32(STEPS);
    let sun = normalize(vec3<f32>(u.sun.x, max(u.sun.y, 0.12), u.sun.z));
    // How well the ray looks toward the sun: rims glow there.
    let facing = max(dot(ray, sun), 0.0);
    let smoke = b.look.y;
    var through = 1.0;
    var rgb = vec3<f32>(0.0);
    // White as bright as the hour, warmed by its light; the shade cool, with the sky's own hue.
    // Both take some of the low sky, so a bank belongs to the zone's weather.
    let hour = min(u.day.rgb + u.ambient.rgb, vec3<f32>(1.0));
    let most = max(max(hour.r, hour.g), hour.b);
    let wet = 1.0 - 0.38 * u.sun.w;
    // Never far brighter than the sky it stands in: a dark evening has a dark cloud.
    let sky = dot(0.5 * (u.low_sky.rgb + u.high_sky.rgb), vec3<f32>(0.3, 0.59, 0.11));
    // As the light goes a cloud turns to the hue of the air, as the far mountains do, and its share
    // of the sky with it: a grey one stands out from a blue night, and so does one that keeps the
    // last red of the sky.
    let night = 1.0 - smoothstep(0.68, 0.96, most);
    let air_hue = max(u.fog.rgb, vec3<f32>(0.02));
    let hue = air_hue / max(max(air_hue.r, air_hue.g), air_hue.b);
    let tint = mix(vec3<f32>(1.0), hue, 0.65 * night) * mix(1.0, 0.88, night);
    let dusk = 0.88 * sky * mix(vec3<f32>(1.0), hue / max(dot(hue, vec3<f32>(0.3, 0.59, 0.11)), 0.2), 0.9);
    let low_sky = mix(u.low_sky.rgb, dusk, 0.85 * night);
    let high_sky = mix(u.high_sky.rgb, dusk, 0.85 * night);
    let dim = mix(clamp(2.2 * sky, 0.6, 1.0), 1.0, 0.3 * smoke);
    let white = dim * mix(mix(hour, vec3<f32>(most), 0.5) * tint, mix(low_sky, high_sky, 0.3), 0.3) * wet;
    // Lit by the sun it stands out bright from the sky behind it, except as smoke or in rain.
    let shine = dot(white, vec3<f32>(0.3, 0.59, 0.11));
    let lift = clamp(1.25 * sky / max(shine, 0.05), 1.0, 1.6);
    // At sundown it has the two colours of the sky's own clouds; the lay takes its 0.78 of them.
    let evening = 0.9 * u.lit.w * (1.0 - smoke);
    // How much fair daylight there is, which makes up for the lay's share as well.
    let fair = (1.0 - night) * (1.0 - smoke) * (1.0 - u.sun.w);
    let bright = mix(min(white * mix(lift, 1.0, max(smoke, u.sun.w)), vec3<f32>(1.0)) * (1.0 + 0.2 * fair), 1.2 * u.lit.rgb, evening);
    let shade = dim * mix(most * tint * mix(vec3<f32>(0.6, 0.65, 0.73), vec3<f32>(0.5, 0.56, 0.66), smoke), high_sky, 0.35) * 0.92 * wet
        * mix(1.0, lift, 0.7 * (1.0 - max(smoke, u.sun.w)));
    // By day its shade is the sky's light, as on the sky's own clouds, and no grey of its own.
    let airy = most * mix(vec3<f32>(0.86, 0.98, 1.08), 0.6 * (u.low_sky.rgb + u.high_sky.rgb), 0.5);
    let dark = mix(mix(shade, airy, 0.75 * fair), 1.2 * u.shade.rgb, evening);
    for (var i = 0; i < STEPS; i = i + 1) {
        let t = t0 + (f32(i) + jitter) * pace;
        let p = u.eye.xyz + ray * t;
        let d = thick(b, p, true);
        if (d <= 0.004) { continue; }
        // What stands between here and the sun, in two looks.
        let s1 = thick(b, p + sun * high * 0.13, true);
        let s2 = thick(b, p + sun * high * 0.5, false);
        let shut = s1 * 0.75 + s2 * 0.85;
        var light = exp(-mix(1.05, 1.5, smoke) * shut);
        let y = clamp((p.y - b.at.y) / high, 0.0, 1.0);
        light = clamp(light * 0.85 + 0.22 * y, 0.0, 1.0);
        // Painted: the light falls in soft bands, not in one even slope.
        let bands = light * 3.0;
        let band = floor(bands) + smoothstep(0.25, 0.75, fract(bands));
        light = mix(light, band / 3.0, 0.65);
        var c = mix(dark, bright, light);
        // The rim toward the sun takes the glow's colour.
        c += u.glow.rgb * pow(facing, 6.0) * (1.0 - s1) * 0.35 * (1.0 - u.sun.w);
        if (smoke > 0.5) {
            c = c * vec3<f32>(0.5, 0.44, 0.42);
            let way = length((p - b.at.xyz).xz) / b.at.w;
            c += vec3<f32>(0.75, 0.2, 0.04) * exp(-4.0 * y) * exp(-3.5 * way * way) * 0.8;
        }
        let a = 1.0 - exp(-d * pace / (high * 0.12));
        rgb += through * a * c;
        through *= 1.0 - a;
        if (through < 0.02) { break; }
    }
    let a = 1.0 - through;
    // The air before the bank.
    let haze = (1.0 - exp(-t0 / mix(9000.0, 2600.0, u.sun.w))) * mix(0.6, 0.85, u.sun.w);
    // In rain the grey it goes into is the sky's behind it.
    let air = mix(low_sky, 0.5 * (u.high_sky.rgb + u.base.rgb), 0.85 * u.sun.w);
    return Lit(mix(rgb, air * a, haze), a);
}

@fragment
fn fs_march(in: FullscreenVertexOutput) -> @location(0) vec4<f32> {
    let ray = ray_to(in.uv);
    let stop = ground(in.uv) / max(dot(ray, u.toward.xyz), 0.05);
    let jitter = grain(in.position.xy);
    var rgb = vec3<f32>(0.0);
    var a = 0.0;
    for (var i = 0; i < i32(u.toward.w); i = i + 1) {
        let one = march(u.banks[i], ray, stop, jitter);
        let share = (1.0 - a) * u.banks[i].look.z;
        rgb += share * one.rgb;
        a += share * one.a;
    }
    // Rain takes a cloud's own colour: its grey is then that of the air round it.
    let grey = vec3<f32>(0.3, 0.59, 0.11);
    let air = u.fog.rgb / max(dot(u.fog.rgb, grey), 0.05);
    rgb = mix(rgb, dot(rgb, grey) * air, 0.8 * u.sun.w);
    return vec4<f32>(rgb, a);
}

@fragment
fn fs_lay(in: FullscreenVertexOutput) -> @location(0) vec4<f32> {
    let size = vec2<f32>(textureDimensions(part));
    let here = ground(in.uv);
    let at = in.uv * size - 0.5;
    let mid = floor(at + 0.5);
    var sum = vec4<f32>(0.0);
    var weight = 1.0e-5;
    for (var y = -1; y <= 1; y = y + 1) {
        for (var x = -1; x <= 1; x = x + 1) {
            let q = clamp(mid + vec2<f32>(f32(x), f32(y)), vec2<f32>(0.0), size - 1.0);
            let off = q - at;
            let there = ground((q + 0.5) / size);
            let same = abs(there - here) / min(there, here);
            let w = exp(-dot(off, off) * 1.1) * (1.0 / (1.0 + 60.0 * same * same * same) + 1.0e-4);
            sum += textureLoad(part, vec2<i32>(q), 0) * w;
            weight += w;
        }
    }
    let c = sum / weight;
    return vec4<f32>(c.rgb * 0.78, c.a);
}
