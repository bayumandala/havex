struct CameraUniform {
    view_proj: mat4x4<f32>,
    eye_rtc: vec4<f32>,
    light_dir_ambient: vec4<f32>,
};

struct LineUniform {
    // x = reverse-Z depth bias (small positive value pushing line slightly closer to near=1.0)
    params: vec4<f32>,
    // xy = viewport width/height in pixels, zw = 1.0 / viewport width/height
    viewport: vec4<f32>,
};

@group(0) @binding(0)
var<uniform> camera: CameraUniform;

@group(1) @binding(0)
var<uniform> line_uniform: LineUniform;

struct LineInstanceInput {
    @location(0) start_rtc: vec3<f32>,
    @location(1) end_rtc: vec3<f32>,
    @location(2) color: vec4<f32>,
    // x = width_px, y = dist_start_m, z = dist_end_m
    @location(3) style: vec3<f32>,
    // [dash1, gap1, dash2, gap2] in 0.5 px units; dash1 == 0 => solid
    @location(4) dash_half_px: vec4<u32>,
};

struct LineVertexOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) color: vec4<f32>,
    @location(1) dash_coord_px: f32,
    @location(2) @interpolate(flat) dash_pattern: vec4<f32>,
};

@vertex
fn vs_main(
    @builtin(vertex_index) vid: u32,
    in: LineInstanceInput,
) -> LineVertexOutput {
    var out: LineVertexOutput;
    out.color = in.color;
    out.dash_pattern = vec4<f32>(in.dash_half_px) * 0.5;
    out.dash_coord_px = 0.0;

    var c0 = camera.view_proj * vec4<f32>(in.start_rtc, 1.0);
    var c1 = camera.view_proj * vec4<f32>(in.end_rtc, 1.0);

    // Clip segment against positive w plane to avoid perspective explosion behind camera.
    let w_min = 1e-4;
    if (c0.w < w_min && c1.w < w_min) {
        out.clip_position = vec4<f32>(0.0, 0.0, 0.0, 1.0);
        return out;
    }

    var t0 = 0.0;
    var t1 = 1.0;
    if (c0.w < w_min) {
        let denom = max(c1.w - c0.w, 1e-6);
        let t = clamp((w_min - c0.w) / denom, 0.0, 1.0);
        c0 = mix(c0, c1, t);
        t0 = t;
    } else if (c1.w < w_min) {
        let denom = max(c0.w - c1.w, 1e-6);
        let t = clamp((w_min - c1.w) / denom, 0.0, 1.0);
        c1 = mix(c1, c0, t);
        t1 = 1.0 - t;
    }

    // Quad vertices for two triangles covering the line segment.
    var along = 0.0;
    var side = -1.0;
    switch (vid) {
        case 0u: { along = 0.0; side = -1.0; }
        case 1u: { along = 1.0; side = -1.0; }
        case 2u: { along = 1.0; side = 1.0; }
        case 3u: { along = 0.0; side = -1.0; }
        case 4u: { along = 1.0; side = 1.0; }
        default: { along = 0.0; side = 1.0; }
    }

    let vp = max(line_uniform.viewport.xy, vec2<f32>(1.0, 1.0));
    let ndc0 = c0.xy / c0.w;
    let ndc1 = c1.xy / c1.w;
    let s0 = (ndc0 * 0.5 + vec2<f32>(0.5, 0.5)) * vp;
    let s1 = (ndc1 * 0.5 + vec2<f32>(0.5, 0.5)) * vp;
    let delta = s1 - s0;
    let seg_len_px = length(delta);

    let dir = select(vec2<f32>(1.0, 0.0), delta / seg_len_px, seg_len_px > 1e-4);
    let perp = vec2<f32>(-dir.y, dir.x);

    let half_w = max(in.style.x, 1.0) * 0.5;
    var clip = select(c0, c1, along > 0.5);
    let offset_px = perp * (side * half_w);
    let offset_ndc = (offset_px / vp) * 2.0;
    clip.x = clip.x + offset_ndc.x * clip.w;
    clip.y = clip.y + offset_ndc.y * clip.w;

    // Reverse-Z depth bias (near=1.0, far=0.0): nudge lines slightly in front of coplanar TIN.
    clip.z = clip.z + line_uniform.params.x * clip.w;
    out.clip_position = clip;

    // Continuous screen-pixel dash coordinate along multi-segment polylines.
    let world_len = max(in.style.z - in.style.y, 1e-5);
    let clipped_world_len = max(world_len * max(t1 - t0, 1e-5), 1e-5);
    let px_per_m = seg_len_px / clipped_world_len;
    let d_start = (in.style.y + world_len * t0) * px_per_m;
    let d_end = d_start + seg_len_px;
    out.dash_coord_px = select(d_start, d_end, along > 0.5);

    return out;
}

fn srgb_channel_to_linear(c: f32) -> f32 {
    let clamped = clamp(c, 0.0, 1.0);
    if (clamped <= 0.04045) {
        return clamped / 12.92;
    }
    return pow((clamped + 0.055) / 1.055, 2.4);
}

fn srgb_to_linear(rgb: vec3<f32>) -> vec3<f32> {
    return vec3<f32>(
        srgb_channel_to_linear(rgb.x),
        srgb_channel_to_linear(rgb.y),
        srgb_channel_to_linear(rgb.z),
    );
}

@fragment
fn fs_main(in: LineVertexOutput) -> @location(0) vec4<f32> {
    let d1 = in.dash_pattern.x;
    if (d1 > 0.0) {
        let g1 = in.dash_pattern.y;
        let d2 = in.dash_pattern.z;
        let g2 = in.dash_pattern.w;
        let period = d1 + g1 + d2 + g2;
        if (period > 1e-4) {
            let pos = in.dash_coord_px - floor(in.dash_coord_px / period) * period;
            let in_first = pos <= d1;
            let in_second = (d2 > 0.0) && (pos >= (d1 + g1)) && (pos <= (d1 + g1 + d2));
            if (!in_first && !in_second) {
                discard;
            }
        }
    }
    return vec4<f32>(srgb_to_linear(in.color.rgb), in.color.a);
}
