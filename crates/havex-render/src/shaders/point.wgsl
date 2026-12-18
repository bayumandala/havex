struct CameraUniform {
    view_proj: mat4x4<f32>,
    eye_rtc: vec4<f32>,
    light_dir_ambient: vec4<f32>,
};

struct LineUniform {
    // x = reverse-Z depth bias (nudge markers slightly closer to near=1.0)
    params: vec4<f32>,
    // xy = viewport width/height in pixels, zw = 1.0 / viewport width/height
    viewport: vec4<f32>,
};

@group(0) @binding(0)
var<uniform> camera: CameraUniform;

@group(1) @binding(0)
var<uniform> line_uniform: LineUniform;

struct PointInstanceInput {
    @location(0) pos_rtc: vec3<f32>,
    @location(1) color: vec4<f32>,
};

struct PointVertexOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) color: vec4<f32>,
    @location(1) local_uv: vec2<f32>,
    @location(2) @interpolate(flat) half_px: f32,
};

@vertex
fn vs_main(
    @builtin(vertex_index) vid: u32,
    in: PointInstanceInput,
) -> PointVertexOutput {
    var out: PointVertexOutput;
    out.color = in.color;
    out.local_uv = vec2<f32>(0.0, 0.0);
    out.half_px = 1.15;

    var clip = camera.view_proj * vec4<f32>(in.pos_rtc, 1.0);
    if (clip.w < 1e-4) {
        out.clip_position = vec4<f32>(0.0, 0.0, 0.0, 1.0);
        return out;
    }

    var uv = vec2<f32>(-1.0, -1.0);
    switch (vid) {
        case 0u: { uv = vec2<f32>(-1.0, -1.0); }
        case 1u: { uv = vec2<f32>(1.0, -1.0); }
        case 2u: { uv = vec2<f32>(1.0, 1.0); }
        case 3u: { uv = vec2<f32>(-1.0, -1.0); }
        case 4u: { uv = vec2<f32>(1.0, 1.0); }
        default: { uv = vec2<f32>(-1.0, 1.0); }
    }

    // Hybrid world-to-screen size: project 0.35 m world radius to pixels and clamp to [1.15, 3.2] px.
    // Zoomed out -> compact anti-aliased dot (~1.5 px); zoomed in -> thin anti-aliased '+' cross.
    let vp = max(line_uniform.viewport.xy, vec2<f32>(1.0, 1.0));
    let fy = length(vec3<f32>(
        camera.view_proj[0].y,
        camera.view_proj[1].y,
        camera.view_proj[2].y,
    ));
    let world_half_px = (0.35 * fy / max(clip.w, 1e-4)) * (vp.y * 0.5);
    let half_px = clamp(world_half_px, 1.15, 3.2);

    let offset_ndc = (uv * half_px / vp) * 2.0;
    clip.x = clip.x + offset_ndc.x * clip.w;
    clip.y = clip.y + offset_ndc.y * clip.w;
    clip.z = clip.z + line_uniform.params.x * clip.w;

    out.clip_position = clip;
    out.local_uv = uv;
    out.half_px = half_px;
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
fn fs_main(in: PointVertexOutput) -> @location(0) vec4<f32> {
    let p = abs(in.local_uv) * in.half_px;

    // Far view: smooth anti-aliased circular dot.
    let r_dot = min(in.half_px * 0.65, 1.05);
    let sd_dot = length(p) - r_dot;

    // Close view: thin anti-aliased '+' survey cross.
    let arm = max(in.half_px - 0.6, 0.8);
    let d_horiz = max(p.y - 0.45, p.x - arm);
    let d_vert = max(p.x - 0.45, p.y - arm);
    let sd_cross = min(d_horiz, d_vert);

    let blend = smoothstep(1.6, 2.4, in.half_px);
    let sd = mix(sd_dot, sd_cross, blend);
    let alpha = 1.0 - smoothstep(-0.5, 0.5, sd);
    if (alpha <= 0.01) {
        discard;
    }
    return vec4<f32>(srgb_to_linear(in.color.rgb), in.color.a * alpha);
}
