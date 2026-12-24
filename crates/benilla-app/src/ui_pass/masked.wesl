// A UI quad cut by its masks (`ui_pass/masked.rs`): `ui_quad.wesl`'s colours and blend modes, whose
// notes hold here too, with up to four further images laid over the screen. A `MaskTexture`
// multiplies the texel, colour and alpha; the file of `SetMask` puts its alpha in the place of the
// texel's.

import bevy_sprite_render::mesh2d::vertex_output::VertexOutput;

struct Masked {
    uv_clamp: vec4<f32>,
    // Each mask's image coordinates as rows over the pixel's position, and its colour.
    u: array<vec4<f32>, 4>,
    v: array<vec4<f32>, 4>,
    tints: array<vec4<f32>, 4>,
    blend: u32,
    circular: u32,
    desaturate: u32,
    premultiplied: u32,
    count: u32,
    // The first mask is `SetMask`'s.
    file: u32,
}

@group(2) @binding(0) var<uniform> quad: Masked;
@group(2) @binding(1) var quad_texture: texture_2d<f32>;
@group(2) @binding(2) var quad_sampler: sampler;
@group(2) @binding(3) var mask_0: texture_2d<f32>;
@group(2) @binding(4) var mask_sampler_0: sampler;
@group(2) @binding(5) var mask_1: texture_2d<f32>;
@group(2) @binding(6) var mask_sampler_1: sampler;
@group(2) @binding(7) var mask_2: texture_2d<f32>;
@group(2) @binding(8) var mask_sampler_2: sampler;
@group(2) @binding(9) var mask_3: texture_2d<f32>;
@group(2) @binding(10) var mask_sampler_3: sampler;

const LUMA: vec3<f32> = vec3<f32>(0.299, 0.587, 0.114);
const ALPHAKEY_REF: f32 = 223.5 / 255.0;
const MOD_REF: f32 = 0.5 / 255.0;

fn linear_to_srgb(c: vec3<f32>) -> vec3<f32> {
    let higher = 1.055 * pow(max(c, vec3<f32>(0.0)), vec3<f32>(1.0 / 2.4)) - 0.055;
    let lower = c * 12.92;
    return select(higher, lower, c <= vec3<f32>(0.0031308));
}

fn mask_uv(i: u32, pixel: vec2<f32>) -> vec2<f32> {
    let p = vec3<f32>(pixel, 1.0);
    return vec2<f32>(dot(quad.u[i].xyz, p), dot(quad.v[i].xyz, p));
}

@fragment
fn fragment(in: VertexOutput) -> @location(0) vec4<f32> {
    let lo = min(quad.uv_clamp.xy, quad.uv_clamp.zw);
    let hi = max(quad.uv_clamp.xy, quad.uv_clamp.zw);
    let uv = select(in.uv, clamp(in.uv, lo, hi), quad.uv_clamp.xy <= quad.uv_clamp.zw);
    let t = textureSample(quad_texture, quad_sampler, uv);
    // All four in every fragment, for the implicit derivatives; a slot past the count is white.
    let p = in.position.xy;
    var masks = array<vec4<f32>, 4>(
        textureSample(mask_0, mask_sampler_0, mask_uv(0u, p)),
        textureSample(mask_1, mask_sampler_1, mask_uv(1u, p)),
        textureSample(mask_2, mask_sampler_2, mask_uv(2u, p)),
        textureSample(mask_3, mask_sampler_3, mask_uv(3u, p)),
    );
    @if(VERTEX_COLORS)
    let c = in.color;
    @else
    let c = vec4<f32>(1.0);
    let texel = linear_to_srgb(t.rgb);
    var rgb = texel * c.rgb;
    if quad.desaturate != 0u {
        rgb = vec3<f32>(dot(texel, LUMA));
    }
    // `cut`, what the masks leave of the alpha, stays apart from the texel's own, which a
    // premultiplied source has in its colour already.
    let own = select(t.a, 1.0, quad.file != 0u);
    var cut = 1.0;
    for (var i = 0u; i < quad.count; i++) {
        let mask = vec4<f32>(linear_to_srgb(masks[i].rgb), masks[i].a) * quad.tints[i];
        cut *= mask.a;
        if i > 0u || quad.file == 0u {
            rgb *= mask.rgb;
        }
    }
    var m = 1.0;
    if quad.circular != 0u {
        m = 1.0 - smoothstep(0.48, 0.5, distance(in.uv, vec2<f32>(0.5)));
    }
    switch quad.blend {
        // DISABLE blends nothing, so the masks leave their colour alone.
        case 0u: {
            return vec4<f32>(rgb * m, m);
        }
        case 1u: {
            if own * cut < ALPHAKEY_REF {
                discard;
            }
            return vec4<f32>(rgb * m, m);
        }
        case 4u: {
            if own * cut * c.a < MOD_REF {
                discard;
            }
            return vec4<f32>(mix(vec3<f32>(1.0), rgb, m), 1.0);
        }
        default: {}
    }
    let k = c.a * m * cut;
    let a = own * k;
    let weight = select(a, k, quad.premultiplied != 0u);
    if quad.blend == 3u {
        return vec4<f32>(rgb * weight, 0.0);
    }
    return vec4<f32>(rgb * weight, a);
}
