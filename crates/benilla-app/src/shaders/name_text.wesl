// Overhead names. The sheet holds each letter's coverage at one raster size, read here by texel
// loads, so no sampler state decides how a name looks. A pixel smaller than a texel gets the
// letter's edge rebuilt one pixel wide; a larger one takes the mean of the texels it covers.

import bevy_pbr::render::{
    forward_io::VertexOutput,
    pbr_bindings,
};

// The glyph sheet (`NameExt::sheet`), coverage in alpha.
@group(constants::MATERIAL_BIND_GROUP) @binding(100) var sheet: texture_2d<f32>;

// How steeply `splined` rises across a straight edge, per texel: the cubic B-spline over the
// raster's own one-texel box, `115/192` at the middle.
const EDGE_SLOPE: f32 = 0.6;
// The widest box `averaged` walks, in texels a side; a name past it is a few pixels tall.
const BOX_MAX: f32 = 12.0;

// One texel's coverage, none outside `cell`: the next letter's ink starts a texel past it.
fn coverage(texel: vec2<i32>, cell: vec4<i32>) -> f32 {
    if any(texel < cell.xy) || any(texel >= cell.zw) {
        return 0.0;
    }
    return textureLoad(sheet, texel, 0).a;
}

// The cubic B-spline's weights for the four texels around a point `f` past the second.
fn spline(f: f32) -> vec4<f32> {
    let r = 1.0 - f;
    return vec4<f32>(
        r * r * r,
        (3.0 * f - 6.0) * f * f + 4.0,
        (3.0 * r - 6.0) * r * r + 4.0,
        f * f * f,
    ) / 6.0;
}

// The coverage at `p` through the spline, which turns the texels' steps into one contour.
fn splined(p: vec2<f32>, cell: vec4<i32>) -> f32 {
    let q = p - 0.5;
    let base = floor(q);
    let corner = vec2<i32>(base) - 1;
    var across = spline(q.x - base.x);
    var down = spline(q.y - base.y);
    var ink = 0.0;
    for (var y = 0; y < 4; y++) {
        for (var x = 0; x < 4; x++) {
            ink += across[x] * down[y] * coverage(corner + vec2<i32>(x, y), cell);
        }
    }
    return ink;
}

// The mean coverage of the box reaching `reach` to each side of `p`, each texel by its share in it.
fn averaged(p: vec2<f32>, reach: vec2<f32>, cell: vec4<i32>) -> f32 {
    let lo = p - reach;
    let hi = p + reach;
    let first = vec2<i32>(floor(lo));
    let last = vec2<i32>(ceil(hi));
    var ink = 0.0;
    for (var y = first.y; y < last.y; y++) {
        let down = min(hi.y, f32(y + 1)) - max(lo.y, f32(y));
        for (var x = first.x; x < last.x; x++) {
            let across = min(hi.x, f32(x + 1)) - max(lo.x, f32(x));
            ink += across * down * coverage(vec2<i32>(x, y), cell);
        }
    }
    return ink / (4.0 * reach.x * reach.y);
}

@fragment
fn fragment(in: VertexOutput) -> @location(0) vec4<f32> {
    let p = in.uv * vec2<f32>(textureDimensions(sheet));
    // The letter's cell in texels, the same on its quad's four corners (`build_name_mesh`).
    let cell = vec4<i32>(round(in.color));
    // The pixel's size in texels on each axis of the sheet.
    let size = abs(dpdx(p)) + abs(dpdy(p));
    let texels = max(size.x, size.y);

    // Near: the contour at half coverage, blended over one pixel. Far: the mean. Both in between.
    var ink = 0.0;
    if texels < 2.0 {
        let edge = (splined(p, cell) - 0.5) / (EDGE_SLOPE * max(texels, 0.001));
        ink = clamp(edge + 0.5, 0.0, 1.0);
    }
    if texels > 1.0 {
        let reach = 0.5 * clamp(size, vec2<f32>(1.0), vec2<f32>(BOX_MAX));
        ink = mix(ink, averaged(p, reach, cell), smoothstep(1.0, 2.0, texels));
    }
    let color = pbr_bindings::material.base_color;
    return vec4<f32>(color.rgb, color.a * ink);
}
