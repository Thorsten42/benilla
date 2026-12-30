// tortoise: lava with the setting `waterDetail` on: rivers of open lava between fields of crust,
// with the glow in the cracks between its plates, which heat and cool again. Imported as
// `benilla_assets::shaders::lava`.
//
// Deviation (tortoise, `waterDetail` above 0): the reference draws lava as its animated texture
// alone, one flat orange, because its program has no second layer for it. Slime stays the
// texture's.

import benilla_assets::shaders::water;

// The plates a place lies among: x = the way to the nearest crack in cells, y = the plate's own
// number, 0 to 1.
fn plates(q: vec2<f32>) -> vec2<f32> {
    let cell = floor(q);
    let f = q - cell;
    var first = 9.0;
    var second = 9.0;
    var own = 0.0;
    for (var y = -1; y <= 1; y++) {
        for (var x = -1; x <= 1; x++) {
            let i = vec2<i32>(cell) + vec2<i32>(x, y);
            let h = water::wave_hash(i);
            let k = water::wave_hash(i + vec2<i32>(151, 67));
            let d = vec2<f32>(f32(x), f32(y)) + 0.05 + 0.9 * vec2<f32>(h, k) - f;
            let way = dot(d, d);
            if (way < first) {
                second = first;
                first = way;
                own = h;
            } else if (way < second) {
                second = way;
            }
        }
    }
    return vec2<f32>(sqrt(second) - sqrt(first), own);
}

// The colour of lava at a heat, 0 (a crack's rim) to 1 (its middle).
fn glowing(heat: f32) -> vec3<f32> {
    let low = mix(vec3<f32>(0.42, 0.05, 0.01), vec3<f32>(1.0, 0.36, 0.05), smoothstep(0.0, 0.55, heat));
    return mix(low, vec3<f32>(1.0, 0.84, 0.42), smoothstep(0.55, 1.0, heat));
}

// The sheet's colour at the place `p` (yards, along x and z). `stock` is the texture's, `t` the
// time and `footprint` the yards a pixel covers: where that is more than a crack the texture has
// the sheet back, so lava far off looks as it always did.
fn body(stock: vec3<f32>, p: vec2<f32>, t: f32, footprint: f32, strength: f32) -> vec3<f32> {
    let near = (1.0 - smoothstep(0.35, 1.6, footprint)) * clamp(strength, 0.0, 1.0);
    if (near <= 0.0) {
        return stock;
    }
    // The whole crust drifts, a yard in eight seconds, and is bent as it goes: straight cracks
    // read as tiles.
    let at = p + vec2<f32>(0.11, -0.06) * t;
    let broad = water::wave_noise(at / 15.0 + vec2<f32>(0.017, 0.011) * t);
    let mid = water::wave_noise(at / 4.3 + vec2<f32>(5.1, -2.3) - vec2<f32>(0.02, 0.013) * t);
    let fine = water::wave_noise(at / 1.1 + vec2<f32>(3.7, 9.1));
    let q = at + 2.6 * broad.yz + mid.yz + 0.16 * fine.yz;
    let plate = plates(q / 5.2);
    // Every plate has a breath of its own, between six and fifteen seconds long.
    let breath = 0.5 + 0.5 * sin(t * (0.42 + 0.6 * plate.y) + 40.0 * plate.y);
    // Rivers of open lava, where the plates are floes, between fields of closed crust.
    let melt = smoothstep(0.38, 0.74, 0.72 * broad.x + 0.28 * mid.x + 0.1 * (breath - 0.5)
        + 0.16 * (plate.y - 0.5));
    let width = 0.05 + 0.09 * mid.x + 0.55 * melt * melt;
    let soft = 0.6 * footprint / 5.2;
    let crack = 1.0 - smoothstep(0.2 * width, width + soft, plate.x);
    // The texture's own light and dark are the grain of both.
    let grain = smoothstep(0.05, 0.4, dot(stock, vec3<f32>(0.3, 0.5, 0.2)));
    // A plate glows through toward its rim, and all over where the stretch is hot.
    let rim = clamp(1.0 - plate.x / (0.34 + 0.5 * melt), 0.0, 1.0);
    let crust = vec3<f32>(0.17, 0.058, 0.034) * (0.55 + 0.75 * grain) * (0.8 + 0.4 * plate.y)
        + vec3<f32>(0.62, 0.085, 0.008) * rim * rim * (0.35 + 0.4 * breath + 0.5 * melt)
            * (0.55 + 0.6 * grain);
    let heat = clamp(crack * (0.64 + 0.2 * breath - 0.16 * melt) * (0.72 + 0.42 * grain), 0.0, 1.0);
    let sheet = mix(crust, glowing(heat), smoothstep(0.03, 0.45, heat));
    // Open lava is the game's own, a little brighter.
    let rgb = mix(sheet, stock * vec3<f32>(1.05, 1.1, 1.0), 0.7 * melt * crack);
    return mix(stock, rgb, near);
}
