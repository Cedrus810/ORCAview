// GPU Analytical Sphere Impostor shader (inspired by Patinae / PyMOL-RS).
// Draws 2 triangles (1 camera-facing quad) per atom instead of 768+ sphere triangles,
// solving exact ray-sphere intersection in view space and writing exact `@builtin(frag_depth)`.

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

struct InstanceInput {
    @location(2) atom_pos: vec3<f32>,
    @location(3) radius: f32,
    @location(4) color: vec3<f32>,
    @location(5) flags: u32,
};

struct VertexOutput {
    @builtin(position) clip_pos: vec4<f32>,
    @location(0) view_center: vec3<f32>,
    @location(1) view_pos: vec3<f32>,
    @location(2) radius: f32,
    @location(3) color: vec3<f32>,
    @location(4) flags: u32,
};

@vertex
fn vs_main(@builtin(vertex_index) v_idx: u32, inst: InstanceInput) -> VertexOutput {
    // 2 triangles (6 vertices) forming a unit quad in [-1, 1]^2.
    var quad = array<vec2<f32>, 6>(
        vec2<f32>(-1.0, -1.0),
        vec2<f32>( 1.0, -1.0),
        vec2<f32>( 1.0,  1.0),
        vec2<f32>(-1.0, -1.0),
        vec2<f32>( 1.0,  1.0),
        vec2<f32>(-1.0,  1.0),
    );
    let corner = quad[v_idx];

    let view_center = (camera.view * vec4<f32>(inst.atom_pos, 1.0)).xyz;
    // Slight 1.15x margin prevents perspective silhouette clipping at wide FOVs.
    let half_size = inst.radius * 1.15;
    // Place billboard at the front-most tangent plane (z + radius) so it never clips behind itself.
    let view_pos = vec3<f32>(
        view_center.x + corner.x * half_size,
        view_center.y + corner.y * half_size,
        view_center.z + inst.radius,
    );

    var out: VertexOutput;
    out.clip_pos = camera.proj * vec4<f32>(view_pos, 1.0);
    out.view_center = view_center;
    out.view_pos = view_pos;
    out.radius = inst.radius;
    out.color = inst.color;
    // The low bits are the per-atom flags; the high bits carry the atom's index, matched
    // against the hover uniform so moving the pointer never rebuilds the instance buffer.
    var flags = inst.flags & 31u;
    if (i32(inst.flags >> 5u) == camera.hover_index) {
        flags |= 2u; // FLAG_HOVERED
    }
    out.flags = flags;
    return out;
}

struct FragmentOutput {
    @location(0) color: vec4<f32>,
    @builtin(frag_depth) depth: f32,
};

@fragment
fn fs_main(in: VertexOutput) -> FragmentOutput {
    // Ray from eye (0,0,0 in view space) through `in.view_pos`.
    let ray_dir = normalize(in.view_pos);
    let oc = -in.view_center; // eye - center
    let b = dot(oc, ray_dir);
    let c = dot(oc, oc) - in.radius * in.radius;
    let disc = b * b - c;

    if (disc < 0.0) {
        discard;
    }

    let t = -b - sqrt(disc);
    if (t <= 0.0) {
        discard;
    }

    let hit_view = ray_dir * t;
    let n = normalize(hit_view - in.view_center);
    let view_dir = -ray_dir;

    // Exact perspective depth for correct sphere-bond intersection.
    let clip = camera.proj * vec4<f32>(hit_view, 1.0);
    let frag_depth = clamp(clip.z / clip.w, 0.0, 1.0);

    // Studio key + fill + specular in view space (light moves with camera, like GaussView/PyMOL).
    let key_dir = normalize(vec3<f32>(0.35, 0.55, 0.75));
    let fill_dir = normalize(vec3<f32>(-0.50, -0.25, 0.40));
    let diff_key = max(dot(n, key_dir), 0.0);
    let diff_fill = max(dot(n, fill_dir), 0.0) * 0.22;
    let half_vec = normalize(key_dir + view_dir);
    let spec = pow(max(dot(n, half_vec), 0.0), 56.0) * 0.38;

    var base = in.color;
    // FLAG_SELECTED = 1u << 0u
    if ((in.flags & 1u) != 0u) {
        base = mix(base, vec3<f32>(1.0, 0.84, 0.12), 0.50);
    }
    // FLAG_HOVERED = 1u << 1u
    if ((in.flags & 2u) != 0u) {
        base = mix(base, vec3<f32>(1.0, 1.0, 1.0), 0.22);
    }
    // FLAG_QM_REGION = 1u << 2u (crisp cyan outline rim)
    if ((in.flags & 4u) != 0u) {
        let rim = pow(1.0 - max(dot(n, view_dir), 0.0), 2.2);
        base = base + vec3<f32>(0.10, 0.88, 0.98) * rim * 0.90;
    }
    // FLAG_PREVIEW = 1u << 4u (soft mint tint for movable / pocket preview atoms)
    if ((in.flags & 16u) != 0u) {
        base = mix(base, vec3<f32>(0.25, 0.92, 0.65), 0.38);
    }

    let lit = base * (0.24 + 0.74 * diff_key + diff_fill) + vec3<f32>(spec);

    var out: FragmentOutput;
    out.color = vec4<f32>(lit, 1.0);
    out.depth = frag_depth;
    return out;
}
