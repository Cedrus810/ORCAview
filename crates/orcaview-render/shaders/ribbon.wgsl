// Smooth shaded protein backbone ribbon/cartoon shader.

// Kept in sync with `CameraUniform` in instances.rs and the other scene shaders.
struct CameraUniform {
    view: mat4x4<f32>,
    proj: mat4x4<f32>,
    view_proj: mat4x4<f32>,
    eye_pos: vec4<f32>,
    hover_index: i32,
    _pad0: u32,
    _pad1: u32,
    _pad2: u32,
};

@group(0) @binding(0)
var<uniform> camera: CameraUniform;

struct VertexInput {
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) color: vec3<f32>,
};

struct VertexOutput {
    @builtin(position) clip_pos: vec4<f32>,
    @location(0) world_pos: vec3<f32>,
    @location(1) world_normal: vec3<f32>,
    @location(2) color: vec3<f32>,
};

@vertex
fn vs_main(v: VertexInput) -> VertexOutput {
    var out: VertexOutput;
    out.clip_pos = camera.view_proj * vec4<f32>(v.position, 1.0);
    out.world_pos = v.position;
    out.world_normal = normalize(v.normal);
    out.color = v.color;
    return out;
}

@fragment
fn fs_main(in: VertexOutput) -> @location(0) vec4<f32> {
    var n = normalize(in.world_normal);
    let view_dir = normalize(camera.eye_pos.xyz - in.world_pos);
    if (dot(n, view_dir) < 0.0) {
        n = -n;
    }
    let key_dir = normalize(view_dir + vec3<f32>(0.35, 0.55, 0.25));
    let fill_dir = normalize(-view_dir + vec3<f32>(-0.4, -0.2, 0.5));

    let diff_key = max(dot(n, key_dir), 0.0);
    let diff_fill = max(dot(n, fill_dir), 0.0) * 0.22;
    let half_vec = normalize(key_dir + view_dir);
    let spec = pow(max(dot(n, half_vec), 0.0), 48.0) * 0.36;

    // Subtle PyMOL-style depth cueing so distant helices recede cleanly behind the active site.
    let dist = length(camera.eye_pos.xyz - in.world_pos);
    let fog = clamp((dist - 55.0) / 85.0, 0.0, 0.55);
    let bg = vec3<f32>(0.08, 0.09, 0.11);

    let lit = in.color * (0.20 + 0.78 * diff_key + diff_fill) + vec3<f32>(spec);
    return vec4<f32>(mix(lit, bg, fog), 1.0);
}
