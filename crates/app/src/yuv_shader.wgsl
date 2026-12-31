// BT.709 YUV -> RGB GPU Fragment Shader supporting both:
//   - NV12   (mode == 0u): y_tex (R8Unorm) + uv_tex (Rg8Unorm)
//   - YUV444 (mode == 1u): y_tex (R8Unorm) + u_tex (R8Unorm) + v_tex (R8Unorm)

struct Params {
    // 0u = NV12, 1u = YUV444
    mode: u32,
    // 0u = BT.709 Limited Range (16..235 / 16..240), 1u = BT.709 Full Range (0..255)
    full_range: u32,
    srgb_target: u32,
    cas: u32,
    source_size: vec2<u32>,
    output_size: vec2<u32>,
    crop: vec4<f32>,
};

@group(0) @binding(0) var y_tex: texture_2d<f32>;
@group(0) @binding(1) var uv_tex: texture_2d<f32>;
@group(0) @binding(2) var u_tex: texture_2d<f32>;
@group(0) @binding(3) var v_tex: texture_2d<f32>;
@group(0) @binding(4) var linear_sampler: sampler;
@group(0) @binding(5) var<uniform> params: Params;

struct VertexOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) vid: u32) -> VertexOut {
    // Full-screen triangle covering clip space [-1, 1] x [-1, 1]
    var positions = array<vec2<f32>, 3>(
        vec2<f32>(-1.0, -3.0),
        vec2<f32>(3.0, 1.0),
        vec2<f32>(-1.0, 1.0),
    );
    var uvs = array<vec2<f32>, 3>(
        vec2<f32>(0.0, 2.0),
        vec2<f32>(2.0, 0.0),
        vec2<f32>(0.0, 0.0),
    );

    var out: VertexOut;
    out.pos = vec4<f32>(positions[vid], 0.0, 1.0);
    out.uv = params.crop.xy + uvs[vid] * params.crop.zw;
    return out;
}

fn luma(uv: vec2<f32>) -> f32 {
    return textureSampleLevel(y_tex, linear_sampler, uv, 0.0).r;
}

// Four bilinear samples integrate the destination footprint on minification.
// Keep a single sample at native scale, on magnification and when disabled.
fn filtered_y(uv: vec2<f32>) -> f32 {
    let base = luma(uv);
    if (params.cas == 0u || all(params.source_size == params.output_size)) {
        return base;
    }
    let texel = 1.0 / vec2<f32>(params.source_size);
    let pixel = 1.0 / vec2<f32>(params.output_size);
    var center = base;
    if (any(pixel > texel)) {
        let d = min(0.25 * pixel, max(pixel - texel, vec2<f32>(0.0)) * 0.5);
        let e = vec2<f32>(d.x, -d.y);
        center = 0.25 * (luma(uv+d) + luma(uv-d) + luma(uv+e) + luma(uv-e));
    }

    // Lightweight luma CAS. Attenuate the negative lobe near clipping,
    // gate flat areas and constrain the result to the local envelope.
    let step_uv = max(texel, pixel);
    let dx = vec2<f32>(step_uv.x, 0.0);
    let dy = vec2<f32>(0.0, step_uv.y);
    let cross = vec4<f32>(luma(uv-dx), luma(uv+dx), luma(uv-dy), luma(uv+dy));
    let lo = min(center, min(min(cross.x,cross.y),min(cross.z,cross.w)));
    let hi = max(center, max(max(cross.x,cross.y),max(cross.z,cross.w)));
    let headroom = min(lo, 1.0-hi) / max(hi, 0.001);
    let weight = -0.16 * sqrt(clamp(headroom, 0.0, 1.0)) * smoothstep(0.01, 0.09, hi-lo);
    let sharp = (center + weight * dot(cross, vec4<f32>(1.0))) / (1.0 + 4.0*weight);
    let bound = min(0.055, (hi-lo)*0.16);
    return clamp(sharp, max(lo, center-bound), min(hi, center+bound));
}

@fragment
fn fs_main(in: VertexOut) -> @location(0) vec4<f32> {
    let y_sample = filtered_y(in.uv);
    var u_sample: f32;
    var v_sample: f32;

    if (params.mode == 0u) {
        let uv = textureSample(uv_tex, linear_sampler, in.uv).rg;
        u_sample = uv.r;
        v_sample = uv.g;
    } else {
        u_sample = textureSample(u_tex, linear_sampler, in.uv).r;
        v_sample = textureSample(v_tex, linear_sampler, in.uv).r;
    }

    var y: f32;
    var cb: f32;
    var cr: f32;

    if (params.full_range == 0u) {
        // ITU-R BT.709 limited/studio range
        y = (y_sample - (16.0 / 255.0)) * (255.0 / 219.0);
        cb = (u_sample - (128.0 / 255.0)) * (255.0 / 224.0);
        cr = (v_sample - (128.0 / 255.0)) * (255.0 / 224.0);
    } else {
        // ITU-R BT.709 full range
        y = y_sample;
        cb = u_sample - 0.5;
        cr = v_sample - 0.5;
    }

    let r = clamp(y + 1.5748 * cr, 0.0, 1.0);
    let g = clamp(y - 0.1873 * cb - 0.4681 * cr, 0.0, 1.0);
    let b = clamp(y + 1.8556 * cb, 0.0, 1.0);

    let rgb = vec3<f32>(r, g, b);
    if (params.srgb_target == 1u) {
        let linear = select(pow((rgb + 0.055) / 1.055, vec3<f32>(2.4)), rgb / 12.92, rgb <= vec3<f32>(0.04045));
        return vec4<f32>(linear, 1.0);
    }
    return vec4<f32>(rgb, 1.0);
}
