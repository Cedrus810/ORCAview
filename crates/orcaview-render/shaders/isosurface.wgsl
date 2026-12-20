// Translucent dual-sided molecular orbital / electron density isosurface shader.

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

struct IsoVertexInput {
    @location(0) world_pos: vec3<f32>,
    @location(1) world_normal: vec3<f32>,
    @location(2) color_alpha: vec4<f32>,
};

struct VertexOutput {
    @builtin(position) clip_pos: vec4<f32>,
    @location(0) world_pos: vec3<f32>,
    @location(1) world_normal: vec3<f32>,
    @location(2) color_alpha: vec4<f32>,
};

@vertex
fn vs_main(v: IsoVertexInput) -> VertexOutput {
    var out: VertexOutput;
    out.clip_pos = camera.view_proj * vec4<f32>(v.world_pos, 1.0);
    out.world_pos = v.world_pos;
    out.world_normal = v.world_normal;
    out.color_alpha = v.color_alpha;
    return out;
}

@fragment
fn fs_main(in: VertexOutput) -> @location(0) vec4<f32> {
    var n = normalize(in.world_normal);
    let view_dir = normalize(camera.eye_pos.xyz - in.world_pos);
    // Two-sided lighting so inner lobe walls never turn black.
    if (dot(n, view_dir) < 0.0) {
        n = -n;
    }

    let key_dir = normalize(view_dir + vec3<f32>(0.35, 0.55, 0.25));
    let fill_dir = normalize(-view_dir + vec3<f32>(-0.4, -0.2, 0.5));
    let diff_key = max(dot(n, key_dir), 0.0);
    let diff_fill = max(dot(n, fill_dir), 0.0) * 0.25;
    let half_vec = normalize(key_dir + view_dir);
    let spec = pow(max(dot(n, half_vec), 0.0), 40.0) * 0.35;

    // Subtle Fresnel rim makes translucent orbital lobes crisp and readable.
    let fresnel = pow(1.0 - max(dot(n, view_dir), 0.0), 2.2);
    let rgb = in.color_alpha.rgb * (0.28 + 0.68 * diff_key + diff_fill)
        + vec3<f32>(spec)
        + in.color_alpha.rgb * fresnel * 0.25;
    let alpha = clamp(in.color_alpha.a + fresnel * 0.18, 0.05, 0.96);

    return vec4<f32>(rgb, alpha);
}
