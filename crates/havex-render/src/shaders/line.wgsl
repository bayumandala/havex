struct CameraUniform {
    view_proj: mat4x4<f32>,
    eye_rtc: vec4<f32>,
    light_dir_ambient: vec4<f32>,
};

struct LineUniform {
    // x = reverse-Z depth bias (small positive value pushing line slightly closer to near=1.0)
    params: vec4<f32>,
};

@group(0) @binding(0)
var<uniform> camera: CameraUniform;

@group(1) @binding(0)
var<uniform> line_uniform: LineUniform;

struct LineVertexInput {
    @location(0) position_rtc: vec3<f32>,
    @location(1) color: vec4<f32>,
};

struct LineVertexOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) color: vec4<f32>,
};

@vertex
fn vs_main(in: LineVertexInput) -> LineVertexOutput {
    var out: LineVertexOutput;
    var clip = camera.view_proj * vec4<f32>(in.position_rtc, 1.0);
    // In reverse-Z (near=1.0, far=0.0), adding a small bias proportional to clip.w nudges
    // lines slightly in front of coplanar filled TIN triangles without Z-fighting.
    clip.z = clip.z + line_uniform.params.x * clip.w;
    out.clip_position = clip;
    out.color = in.color;
    return out;
}

@fragment
fn fs_main(in: LineVertexOutput) -> @location(0) vec4<f32> {
    return in.color;
}
