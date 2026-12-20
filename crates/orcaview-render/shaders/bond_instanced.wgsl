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
    @location(0) local_pos: vec3<f32>,
    @location(1) local_normal: vec3<f32>,
};

struct BondInstanceInput {
    @location(2) start_pos: vec3<f32>,
    @location(3) radius: f32,
    @location(4) end_pos: vec3<f32>,
    @location(5) flags: u32,
    @location(6) color: vec3<f32>,
};

struct VertexOutput {
    @builtin(position) clip_pos: vec4<f32>,
    @location(0) world_pos: vec3<f32>,
    @location(1) world_normal: vec3<f32>,
    @location(2) color: vec3<f32>,
};

@vertex
fn vs_main(v: VertexInput, inst: BondInstanceInput) -> VertexOutput {
    var out: VertexOutput;
    let axis = inst.end_pos - inst.start_pos;
    let len = max(length(axis), 1e-5);
    let y_dir = axis / len;

    // Right-handed orthonormal basis (x_dir x y_dir = z_dir).
    let ref_vec = select(vec3<f32>(0.0, 1.0, 0.0), vec3<f32>(1.0, 0.0, 0.0), abs(y_dir.y) > 0.9);
    let x_dir = normalize(cross(y_dir, ref_vec));
    let z_dir = cross(x_dir, y_dir);

    let world_pos = inst.start_pos
        + x_dir * (v.local_pos.x * inst.radius)
        + y_dir * (v.local_pos.y * len)
        + z_dir * (v.local_pos.z * inst.radius);

    let world_normal = normalize(
        x_dir * v.local_normal.x
        + y_dir * v.local_normal.y
        + z_dir * v.local_normal.z
    );

    out.clip_pos = camera.view_proj * vec4<f32>(world_pos, 1.0);
    out.world_pos = world_pos;
    out.world_normal = world_normal;
    out.color = inst.color;
    return out;
}

@fragment
fn fs_main(in: VertexOutput) -> @location(0) vec4<f32> {
    let n = normalize(in.world_normal);
    let view_dir = normalize(camera.eye_pos.xyz - in.world_pos);
    let key_dir = normalize(view_dir + vec3<f32>(0.35, 0.55, 0.25));
    let fill_dir = normalize(-view_dir + vec3<f32>(-0.4, -0.2, 0.5));

    let diff_key = max(dot(n, key_dir), 0.0);
    let diff_fill = max(dot(n, fill_dir), 0.0) * 0.22;
    let half_vec = normalize(key_dir + view_dir);
    let spec = pow(max(dot(n, half_vec), 0.0), 32.0) * 0.20;

    let lit = in.color * (0.24 + 0.72 * diff_key + diff_fill) + vec3<f32>(spec);
    return vec4<f32>(lit, 1.0);
}
