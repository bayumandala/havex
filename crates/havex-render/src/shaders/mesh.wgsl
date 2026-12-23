struct CameraUniform {
    view_proj: mat4x4<f32>,
    eye_rtc: vec4<f32>,
    light_dir_ambient: vec4<f32>,
};

struct MeshMaterialUniform {
    solid_color: vec4<f32>,
    chunk_offset_rtc: vec4<f32>,
    // x = z_min_rtc, y = z_max_rtc, z = tolerance_m, w = max_abs_dev_m
    params: vec4<f32>,
    // x = color_mode (0=Solid, 1=Hypsometric, 2=Overdig), y = shading_mode (0=Flat, 1=Smooth)
    flags: vec4<u32>,
};

@group(0) @binding(0)
var<uniform> camera: CameraUniform;

@group(1) @binding(0)
var<uniform> material: MeshMaterialUniform;

struct VertexInput {
    @location(0) position_rtc: vec3<f32>,
    @location(1) normal: vec4<f32>,
    @location(2) deviation: f32,
};

struct VertexOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) world_rtc: vec3<f32>,
    @location(1) smooth_normal: vec3<f32>,
    @location(2) deviation: f32,
};

@vertex
fn vs_main(in: VertexInput) -> VertexOutput {
    var out: VertexOutput;
    let world_rtc = in.position_rtc + material.chunk_offset_rtc.xyz;
    var clip = camera.view_proj * vec4<f32>(world_rtc, 1.0);
    // Reverse-Z micro depth bias (near=1.0, far=0.0): breaks coplanar TIN ties per display order.
    // `camera.eye_rtc.w` scales the bias for linear Orthographic depth so offsets stay ~mm.
    clip.z = clip.z + material.chunk_offset_rtc.w * camera.eye_rtc.w * clip.w;
    out.clip_position = clip;
    out.world_rtc = world_rtc;
    out.smooth_normal = in.normal.xyz;
    out.deviation = in.deviation;
    return out;
}

fn hypsometric_color(t_in: f32) -> vec3<f32> {
    let t = clamp(t_in, 0.0, 1.0);
    // 5-stop topographic elevation ramp: deep blue -> teal/green -> yellow -> orange -> brown/light
    let c0 = vec3<f32>(0.13, 0.30, 0.58);
    let c1 = vec3<f32>(0.20, 0.62, 0.45);
    let c2 = vec3<f32>(0.85, 0.84, 0.34);
    let c3 = vec3<f32>(0.82, 0.46, 0.22);
    let c4 = vec3<f32>(0.90, 0.86, 0.82);

    if (t < 0.25) {
        return mix(c0, c1, t / 0.25);
    } else if (t < 0.50) {
        return mix(c1, c2, (t - 0.25) / 0.25);
    } else if (t < 0.75) {
        return mix(c2, c3, (t - 0.50) / 0.25);
    } else {
        return mix(c3, c4, (t - 0.75) / 0.25);
    }
}

fn overdig_deviation_color(dev: f32, tol: f32, max_abs_dev: f32) -> vec3<f32> {
    // Convention (DEC-007): dz = Z_actual - Z_design
    //   dz < -tol : Overdig (blue -> deep purple)
    //   |dz| <= tol : On-Grade / In-Tolerance (green)
    //   dz > +tol : Underdig (orange -> deep red)
    let safe_max = max(max_abs_dev, tol + 0.01);
    let span = max(safe_max - tol, 0.01);

    if (dev < -tol) {
        let s = clamp((-dev - tol) / span, 0.0, 1.0);
        return mix(vec3<f32>(0.20, 0.52, 0.92), vec3<f32>(0.36, 0.12, 0.68), s);
    } else if (dev > tol) {
        let s = clamp((dev - tol) / span, 0.0, 1.0);
        return mix(vec3<f32>(0.95, 0.58, 0.14), vec3<f32>(0.78, 0.10, 0.10), s);
    } else {
        return vec3<f32>(0.22, 0.74, 0.36);
    }
}

@fragment
fn fs_main(in: VertexOutput) -> @location(0) vec4<f32> {
    var n: vec3<f32>;
    if (material.flags.y == 0u) {
        // Flat normal via screen-space derivatives (dpdx/dpdy) for crisp terrain facets.
        let dx = dpdx(in.world_rtc);
        let dy = dpdy(in.world_rtc);
        let raw_n = cross(dx, dy);
        let len_sq = dot(raw_n, raw_n);
        if (len_sq > 1e-12) {
            n = normalize(raw_n);
        } else {
            n = vec3<f32>(0.0, 0.0, 1.0);
        }
    } else {
        let len_sq = dot(in.smooth_normal, in.smooth_normal);
        if (len_sq > 1e-12) {
            n = normalize(in.smooth_normal);
        } else {
            n = vec3<f32>(0.0, 0.0, 1.0);
        }
    }

    // Orient normal toward viewer so underside triangles remain readable.
    let view_dir = normalize(camera.eye_rtc.xyz - in.world_rtc);
    if (dot(n, view_dir) < 0.0) {
        n = -n;
    }

    var base_rgb: vec3<f32>;
    var alpha: f32 = material.solid_color.a;
    if (material.flags.x == 1u) {
        let z_min = material.params.x;
        let z_max = material.params.y;
        let z_span = max(z_max - z_min, 1e-4);
        let t = (in.world_rtc.z - z_min) / z_span;
        base_rgb = hypsometric_color(t);
    } else if (material.flags.x == 2u) {
        base_rgb = overdig_deviation_color(in.deviation, material.params.z, material.params.w);
    } else {
        base_rgb = material.solid_color.rgb;
    }

    let light_dir = normalize(camera.light_dir_ambient.xyz);
    let ambient = camera.light_dir_ambient.w;
    let ndotl = max(dot(n, light_dir), 0.0);
    let hemi = 0.12 * (0.5 * n.z + 0.5);
    let shade = clamp(ambient + hemi + (1.0 - ambient) * ndotl, 0.0, 1.0);

    return vec4<f32>(base_rgb * shade, alpha);
}
