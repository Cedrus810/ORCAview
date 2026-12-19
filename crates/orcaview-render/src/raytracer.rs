use std::path::Path;

use glam::Vec3;
use orcaview_core::TrackballCamera;

use crate::cartoon::RibbonVertex;
use crate::instances::{AtomInstance, BondInstance};
use crate::overlay_raster::{composite_overlays_on_rgba, ExportOverlay};
use crate::png_export::write_rgba_png;
use crate::renderer::IsoVertex;

/// Configuration for the offline publication-quality BVH ray tracer (PyMOL `ray` / Patinae style).
#[derive(Debug, Clone)]
pub struct RaytraceConfig {
    pub width: u32,
    pub height: u32,
    pub clear_color: [f64; 4],
    /// Stratified supersampling grid per pixel: 1 (1x), 2 (2x2=4 spp), 3 (3x3=9 spp), 4 (4x4=16 spp).
    pub ssaa_grid: u32,
    pub enable_shadows: bool,
    pub shadow_strength: f32,
    /// Number of hemisphere ambient-occlusion rays per hit (0 = disabled, 8..32 typical).
    pub ao_samples: u32,
    pub ao_radius: f32,
    pub ao_strength: f32,
    /// PyMOL-style publication silhouette/crease outline intensity (0.0 = off, 0.7 = crisp).
    pub outline_strength: f32,
    /// Key light azimuth angle in camera space (degrees, default 30°).
    pub light_azimuth_deg: f32,
    /// Key light elevation angle in camera space (degrees, default 40°).
    pub light_elevation_deg: f32,
    /// Specular highlight intensity (0.05 = matte chalk, 0.36 = studio, 0.65 = glossy).
    pub specular_strength: f32,
    /// Specular shininess exponent (16 = soft, 48 = standard, 96 = sharp glossy).
    pub shininess: f32,
}

impl Default for RaytraceConfig {
    fn default() -> Self {
        Self {
            width: 1920,
            height: 1080,
            clear_color: [0.0, 0.0, 0.0, 0.0],
            ssaa_grid: 2,
            enable_shadows: true,
            shadow_strength: 0.65,
            ao_samples: 12,
            ao_radius: 4.5,
            ao_strength: 0.60,
            outline_strength: 0.55,
            light_azimuth_deg: 28.0,
            light_elevation_deg: 36.0,
            specular_strength: 0.36,
            shininess: 48.0,
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct Aabb {
    min: Vec3,
    max: Vec3,
}

impl Aabb {
    const EMPTY: Self = Self {
        min: Vec3::splat(f32::INFINITY),
        max: Vec3::splat(f32::NEG_INFINITY),
    };

    #[inline]
    fn union(self, other: Self) -> Self {
        Self {
            min: self.min.min(other.min),
            max: self.max.max(other.max),
        }
    }

    #[inline]
    fn centroid(self) -> Vec3 {
        (self.min + self.max) * 0.5
    }

    #[inline]
    fn hit(&self, ro: Vec3, inv_rd: Vec3, t_min: f32, t_max: f32) -> bool {
        let t0 = (self.min - ro) * inv_rd;
        let t1 = (self.max - ro) * inv_rd;
        let tmin = t0.min(t1).max_element().max(t_min);
        let tmax = t0.max(t1).min_element().min(t_max);
        tmax >= tmin
    }
}

#[derive(Debug, Clone)]
enum RtPrimitive {
    Sphere {
        center: Vec3,
        radius: f32,
        color: Vec3,
        obj_id: u32,
    },
    Cylinder {
        a: Vec3,
        b: Vec3,
        axis: Vec3,
        len: f32,
        radius: f32,
        color: Vec3,
        obj_id: u32,
    },
    Triangle {
        v0: Vec3,
        v1: Vec3,
        v2: Vec3,
        n0: Vec3,
        n1: Vec3,
        n2: Vec3,
        color: Vec3,
        alpha: f32,
        obj_id: u32,
    },
}

impl RtPrimitive {
    fn bounds(&self) -> Aabb {
        match *self {
            Self::Sphere { center, radius, .. } => Aabb {
                min: center - Vec3::splat(radius),
                max: center + Vec3::splat(radius),
            },
            Self::Cylinder { a, b, radius, .. } => Aabb {
                min: a.min(b) - Vec3::splat(radius),
                max: a.max(b) + Vec3::splat(radius),
            },
            Self::Triangle { v0, v1, v2, .. } => Aabb {
                min: v0.min(v1).min(v2) - Vec3::splat(1e-4),
                max: v0.max(v1).max(v2) + Vec3::splat(1e-4),
            },
        }
    }

    fn is_opaque(&self) -> bool {
        match *self {
            Self::Triangle { alpha, .. } => alpha >= 0.98,
            _ => true,
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct Hit {
    t: f32,
    pos: Vec3,
    normal: Vec3,
    color: Vec3,
    alpha: f32,
    obj_id: u32,
}

#[derive(Debug, Clone)]
struct BvhNode {
    bounds: Aabb,
    left: u32,
    right: u32,
    /// If `count > 0`, this is a leaf covering `prim_indices[start..start+count]`.
    start: u32,
    count: u32,
}

struct Bvh {
    nodes: Vec<BvhNode>,
    prims: Vec<RtPrimitive>,
    indices: Vec<usize>,
}

impl Bvh {
    fn build(prims: Vec<RtPrimitive>) -> Self {
        let n = prims.len();
        let mut indices: Vec<usize> = (0..n).collect();
        let prim_bounds: Vec<Aabb> = prims.iter().map(RtPrimitive::bounds).collect();
        let mut nodes = Vec::with_capacity(n * 2);

        if n > 0 {
            build_node(&mut nodes, &mut indices, &prim_bounds, 0, n);
        }

        Self {
            nodes,
            prims,
            indices,
        }
    }

    fn intersect(&self, ro: Vec3, rd: Vec3, t_min: f32, mut t_max: f32, opaque_only: bool) -> Option<Hit> {
        if self.nodes.is_empty() {
            return None;
        }
        let inv_rd = Vec3::new(
            if rd.x.abs() > 1e-12 { 1.0 / rd.x } else { 1e12 },
            if rd.y.abs() > 1e-12 { 1.0 / rd.y } else { 1e12 },
            if rd.z.abs() > 1e-12 { 1.0 / rd.z } else { 1e12 },
        );

        let mut stack = [0u32; 64];
        let mut sp = 0usize;
        stack[sp] = 0;
        sp += 1;

        let mut best: Option<Hit> = None;

        while sp > 0 {
            sp -= 1;
            let node = &self.nodes[stack[sp] as usize];
            if !node.bounds.hit(ro, inv_rd, t_min, t_max) {
                continue;
            }
            if node.count > 0 {
                let start = node.start as usize;
                let end = start + node.count as usize;
                for &idx in &self.indices[start..end] {
                    let prim = &self.prims[idx];
                    if opaque_only && !prim.is_opaque() {
                        continue;
                    }
                    if let Some(hit) = intersect_prim(prim, ro, rd, t_min, t_max) {
                        t_max = hit.t;
                        best = Some(hit);
                    }
                }
            } else if sp + 2 <= stack.len() {
                stack[sp] = node.left;
                stack[sp + 1] = node.right;
                sp += 2;
            }
        }

        best
    }

    fn any_opaque_hit(&self, ro: Vec3, rd: Vec3, t_min: f32, t_max: f32) -> bool {
        if self.nodes.is_empty() {
            return false;
        }
        let inv_rd = Vec3::new(
            if rd.x.abs() > 1e-12 { 1.0 / rd.x } else { 1e12 },
            if rd.y.abs() > 1e-12 { 1.0 / rd.y } else { 1e12 },
            if rd.z.abs() > 1e-12 { 1.0 / rd.z } else { 1e12 },
        );
        let mut stack = [0u32; 64];
        let mut sp = 0usize;
        stack[sp] = 0;
        sp += 1;

        while sp > 0 {
            sp -= 1;
            let node = &self.nodes[stack[sp] as usize];
            if !node.bounds.hit(ro, inv_rd, t_min, t_max) {
                continue;
            }
            if node.count > 0 {
                let start = node.start as usize;
                let end = start + node.count as usize;
                for &idx in &self.indices[start..end] {
                    let prim = &self.prims[idx];
                    if !prim.is_opaque() {
                        continue;
                    }
                    if intersect_prim(prim, ro, rd, t_min, t_max).is_some() {
                        return true;
                    }
                }
            } else if sp + 2 <= stack.len() {
                stack[sp] = node.left;
                stack[sp + 1] = node.right;
                sp += 2;
            }
        }
        false
    }
}

fn build_node(
    nodes: &mut Vec<BvhNode>,
    indices: &mut [usize],
    bounds: &[Aabb],
    start: usize,
    end: usize,
) -> u32 {
    let node_idx = nodes.len() as u32;
    let mut node_aabb = Aabb::EMPTY;
    let mut cent_aabb = Aabb::EMPTY;
    for &i in &indices[start..end] {
        node_aabb = node_aabb.union(bounds[i]);
        let c = bounds[i].centroid();
        cent_aabb.min = cent_aabb.min.min(c);
        cent_aabb.max = cent_aabb.max.max(c);
    }

    let count = end - start;
    if count <= 4 {
        nodes.push(BvhNode {
            bounds: node_aabb,
            left: 0,
            right: 0,
            start: start as u32,
            count: count as u32,
        });
        return node_idx;
    }

    let extent = cent_aabb.max - cent_aabb.min;
    let axis = if extent.x >= extent.y && extent.x >= extent.z {
        0
    } else if extent.y >= extent.z {
        1
    } else {
        2
    };

    let mid = (start + end) / 2;
    indices[start..end].select_nth_unstable_by(mid - start, |&a, &b| {
        let ca = bounds[a].centroid()[axis];
        let cb = bounds[b].centroid()[axis];
        ca.total_cmp(&cb)
    });

    nodes.push(BvhNode {
        bounds: node_aabb,
        left: 0,
        right: 0,
        start: 0,
        count: 0,
    });
    let left = build_node(nodes, indices, bounds, start, mid);
    let right = build_node(nodes, indices, bounds, mid, end);
    nodes[node_idx as usize].left = left;
    nodes[node_idx as usize].right = right;
    node_idx
}

fn intersect_prim(prim: &RtPrimitive, ro: Vec3, rd: Vec3, t_min: f32, t_max: f32) -> Option<Hit> {
    match *prim {
        RtPrimitive::Sphere {
            center,
            radius,
            color,
            obj_id,
        } => {
            let oc = ro - center;
            let b = oc.dot(rd);
            let c = oc.dot(oc) - radius * radius;
            let disc = b * b - c;
            if disc < 0.0 {
                return None;
            }
            let sqrt_d = disc.sqrt();
            let mut t = -b - sqrt_d;
            if t < t_min || t > t_max {
                t = -b + sqrt_d;
                if t < t_min || t > t_max {
                    return None;
                }
            }
            let pos = ro + rd * t;
            let normal = (pos - center) / radius;
            Some(Hit {
                t,
                pos,
                normal,
                color,
                alpha: 1.0,
                obj_id,
            })
        }
        RtPrimitive::Cylinder {
            a,
            axis,
            len,
            radius,
            color,
            obj_id,
            ..
        } => {
            let oc = ro - a;
            let d_dot_u = rd.dot(axis);
            let oc_dot_u = oc.dot(axis);
            let d_perp = rd - axis * d_dot_u;
            let oc_perp = oc - axis * oc_dot_u;

            let qa = d_perp.dot(d_perp);
            if qa < 1e-10 {
                return None;
            }
            let qb = d_perp.dot(oc_perp);
            let qc = oc_perp.dot(oc_perp) - radius * radius;
            let disc = qb * qb - qa * qc;
            if disc < 0.0 {
                return None;
            }
            let sqrt_d = disc.sqrt();
            for t in [(-qb - sqrt_d) / qa, (-qb + sqrt_d) / qa] {
                if t >= t_min && t <= t_max {
                    let h = oc_dot_u + t * d_dot_u;
                    if h >= 0.0 && h <= len {
                        let pos = ro + rd * t;
                        let proj = a + axis * h;
                        let normal = (pos - proj).normalize_or_zero();
                        return Some(Hit {
                            t,
                            pos,
                            normal,
                            color,
                            alpha: 1.0,
                            obj_id,
                        });
                    }
                }
            }
            None
        }
        RtPrimitive::Triangle {
            v0,
            v1,
            v2,
            n0,
            n1,
            n2,
            color,
            alpha,
            obj_id,
        } => {
            // Möller–Trumbore ray-triangle intersection
            let e1 = v1 - v0;
            let e2 = v2 - v0;
            let h = rd.cross(e2);
            let det = e1.dot(h);
            if det.abs() < 1e-9 {
                return None;
            }
            let inv_det = 1.0 / det;
            let s = ro - v0;
            let u = inv_det * s.dot(h);
            if !(0.0..=1.0).contains(&u) {
                return None;
            }
            let q = s.cross(e1);
            let v = inv_det * rd.dot(q);
            if v < 0.0 || u + v > 1.0 {
                return None;
            }
            let t = inv_det * e2.dot(q);
            if t < t_min || t > t_max {
                return None;
            }
            let w = 1.0 - u - v;
            let mut normal = (n0 * w + n1 * u + n2 * v).normalize_or_zero();
            if normal.dot(rd) > 0.0 {
                normal = -normal;
            }
            Some(Hit {
                t,
                pos: ro + rd * t,
                normal,
                color,
                alpha,
                obj_id,
            })
        }
    }
}

/// Snapshot of scene geometry passed to the background ray tracer thread.
pub struct RaytraceScene {
    pub atoms: Vec<AtomInstance>,
    pub bonds: Vec<BondInstance>,
    pub ribbon: (Vec<RibbonVertex>, Vec<u32>),
    pub isosurface: (Vec<IsoVertex>, Vec<u32>),
}

impl RaytraceScene {
    fn build_bvh(&self) -> Bvh {
        let mut prims = Vec::with_capacity(
            self.atoms.len()
                + self.bonds.len()
                + self.ribbon.1.len() / 3
                + self.isosurface.1.len() / 3,
        );
        let mut next_id = 1u32;

        for a in &self.atoms {
            prims.push(RtPrimitive::Sphere {
                center: Vec3::from_array(a.position),
                radius: a.radius,
                color: Vec3::from_array(a.color),
                obj_id: next_id,
            });
            next_id = next_id.wrapping_add(1);
        }

        for b in &self.bonds {
            let p0 = Vec3::from_array(b.start);
            let p1 = Vec3::from_array(b.end);
            let diff = p1 - p0;
            let len = diff.length();
            if len > 1e-4 {
                prims.push(RtPrimitive::Cylinder {
                    a: p0,
                    b: p1,
                    axis: diff / len,
                    len,
                    radius: b.radius,
                    color: Vec3::from_array(b.color),
                    obj_id: next_id,
                });
                next_id = next_id.wrapping_add(1);
            }
        }

        let (r_verts, r_idxs) = &self.ribbon;
        for tri in r_idxs.chunks_exact(3) {
            let (i0, i1, i2) = (tri[0] as usize, tri[1] as usize, tri[2] as usize);
            if let (Some(v0), Some(v1), Some(v2)) =
                (r_verts.get(i0), r_verts.get(i1), r_verts.get(i2))
            {
                prims.push(RtPrimitive::Triangle {
                    v0: Vec3::from_array(v0.position),
                    v1: Vec3::from_array(v1.position),
                    v2: Vec3::from_array(v2.position),
                    n0: Vec3::from_array(v0.normal),
                    n1: Vec3::from_array(v1.normal),
                    n2: Vec3::from_array(v2.normal),
                    color: Vec3::from_array(v0.color),
                    alpha: 1.0,
                    obj_id: 0x8000_0000, // shared ribbon group for smooth silhouette
                });
            }
        }

        let (i_verts, i_idxs) = &self.isosurface;
        for tri in i_idxs.chunks_exact(3) {
            let (i0, i1, i2) = (tri[0] as usize, tri[1] as usize, tri[2] as usize);
            if let (Some(v0), Some(v1), Some(v2)) =
                (i_verts.get(i0), i_verts.get(i1), i_verts.get(i2))
            {
                prims.push(RtPrimitive::Triangle {
                    v0: Vec3::from_array(v0.position),
                    v1: Vec3::from_array(v1.position),
                    v2: Vec3::from_array(v2.position),
                    n0: Vec3::from_array(v0.normal),
                    n1: Vec3::from_array(v1.normal),
                    n2: Vec3::from_array(v2.normal),
                    color: Vec3::new(v0.color[0], v0.color[1], v0.color[2]),
                    alpha: v0.color[3],
                    obj_id: 0x9000_0000,
                });
            }
        }

        Bvh::build(prims)
    }
}

#[derive(Clone, Copy, Default)]
struct PixelGBuffer {
    rgba: [f32; 4],
    depth: f32,
    normal: Vec3,
    obj_id: u32,
}

/// Multi-threaded publication ray tracer rendering directly into an RGBA8 buffer and saving PNG.
pub fn raytrace_to_png(
    scene: &RaytraceScene,
    camera: &TrackballCamera,
    config: &RaytraceConfig,
    overlays: &[ExportOverlay],
    output_path: &Path,
) -> Result<(), String> {
    let mut rgba = raytrace_to_rgba(scene, camera, config);
    if !overlays.is_empty() {
        composite_overlays_on_rgba(&mut rgba, config.width, config.height, camera, overlays);
    }
    write_rgba_png(output_path, config.width, config.height, &rgba)
        .map_err(|e| format!("PNG 写入失败: {e}"))
}

pub fn raytrace_to_rgba(
    scene: &RaytraceScene,
    camera: &TrackballCamera,
    config: &RaytraceConfig,
) -> Vec<u8> {
    let w = config.width.clamp(16, 8192) as usize;
    let h = config.height.clamp(16, 8192) as usize;
    let aspect = (w as f32) / (h as f32).max(1.0);

    let bvh = scene.build_bvh();
    let eye = camera.eye_position();
    let forward = (camera.target - eye).normalize_or_zero();
    let up_world = camera.orientation * Vec3::Y;
    let right = forward.cross(up_world).normalize_or_zero();
    let up = right.cross(forward).normalize_or_zero();
    let half_h = (camera.fov_y_radians * 0.5).tan();
    let half_w = half_h * aspect;
    let ortho = camera.orthographic;
    let ortho_half_h = camera.distance * half_h;
    let ortho_half_w = ortho_half_h * aspect;

    // Camera-attached studio key & fill lights driven by user azimuth / elevation
    let az = config.light_azimuth_deg.to_radians();
    let el = config.light_elevation_deg.to_radians();
    let key_dir = (right * (az.sin() * el.cos())
        + up * el.sin()
        - forward * (az.cos() * el.cos()))
    .normalize_or_zero();
    let fill_dir = (-right * 0.45 - up * 0.25 - forward * 0.50).normalize_or_zero();

    let ssaa = config.ssaa_grid.clamp(1, 4) as usize;
    let inv_spp = 1.0 / ((ssaa * ssaa) as f32);
    let bg = [
        config.clear_color[0] as f32,
        config.clear_color[1] as f32,
        config.clear_color[2] as f32,
        config.clear_color[3] as f32,
    ];

    let mut gbuf = vec![PixelGBuffer::default(); w * h];
    let n_threads = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4)
        .min(h.max(1));
    let rows_per_chunk = h.div_ceil(n_threads);

    std::thread::scope(|scope| {
        for (chunk_idx, chunk) in gbuf.chunks_mut(rows_per_chunk * w).enumerate() {
            let y_start = chunk_idx * rows_per_chunk;
            let bvh_ref = &bvh;
            scope.spawn(move || {
                let chunk_rows = chunk.len() / w;
                for local_y in 0..chunk_rows {
                    let y = y_start + local_y;
                    for x in 0..w {
                        let mut acc = [0.0_f32; 4];
                        let mut primary_depth = f32::INFINITY;
                        let mut primary_normal = Vec3::ZERO;
                        let mut primary_id = 0u32;

                        for sy in 0..ssaa {
                            for sx in 0..ssaa {
                                let u = ((x as f32 + (sx as f32 + 0.5) / ssaa as f32) / w as f32)
                                    * 2.0
                                    - 1.0;
                                let v = 1.0
                                    - ((y as f32 + (sy as f32 + 0.5) / ssaa as f32) / h as f32)
                                        * 2.0;
                                let (ro, rd) = if ortho {
                                    (
                                        eye + right * (u * ortho_half_w) + up * (v * ortho_half_h),
                                        forward,
                                    )
                                } else {
                                    (
                                        eye,
                                        (forward + right * (u * half_w) + up * (v * half_h))
                                            .normalize_or_zero(),
                                    )
                                };

                                let (sample_rgba, first_hit) =
                                    trace_primary(bvh_ref, ro, rd, key_dir, fill_dir, bg, config, x * 73856093 ^ y * 19349663 ^ (sx * 17 + sy));

                                acc[0] += sample_rgba[0];
                                acc[1] += sample_rgba[1];
                                acc[2] += sample_rgba[2];
                                acc[3] += sample_rgba[3];

                                if sx == ssaa / 2 && sy == ssaa / 2 {
                                    if let Some(hit) = first_hit {
                                        primary_depth = hit.t;
                                        primary_normal = hit.normal;
                                        primary_id = hit.obj_id;
                                    }
                                }
                            }
                        }

                        chunk[local_y * w + x] = PixelGBuffer {
                            rgba: [
                                acc[0] * inv_spp,
                                acc[1] * inv_spp,
                                acc[2] * inv_spp,
                                acc[3] * inv_spp,
                            ],
                            depth: primary_depth,
                            normal: primary_normal,
                            obj_id: primary_id,
                        };
                    }
                }
            });
        }
    });

    // Optional PyMOL-style publication outline pass (depth + normal + silhouette edge detection)
    let mut out = vec![0u8; w * h * 4];
    let outline_k = config.outline_strength.clamp(0.0, 1.0);
    for y in 0..h {
        for x in 0..w {
            let p = gbuf[y * w + x];
            let mut rgb = Vec3::new(p.rgba[0], p.rgba[1], p.rgba[2]);
            let a = p.rgba[3].clamp(0.0, 1.0);

            if outline_k > 0.01 && p.depth.is_finite() && x > 0 && x + 1 < w && y > 0 && y + 1 < h {
                let mut edge = 0.0_f32;
                for (nx, ny) in [(x - 1, y), (x + 1, y), (x, y - 1), (x, y + 1)] {
                    let q = gbuf[ny * w + nx];
                    if !q.depth.is_finite() {
                        edge = edge.max(1.0);
                    } else {
                        let depth_diff = (q.depth - p.depth).abs() / p.depth.max(0.5);
                        if depth_diff > 0.035 {
                            edge = edge.max(0.95);
                        } else if p.obj_id != q.obj_id && p.normal.dot(q.normal) < 0.65 {
                            edge = edge.max(0.65);
                        }
                    }
                }
                if edge > 0.0 {
                    let darken = 1.0 - edge * outline_k * 0.85;
                    rgb *= darken;
                }
            }

            // Linear -> sRGB gamma encoding for crisp publication PNG output
            let idx = (y * w + x) * 4;
            out[idx] = linear_to_srgb_u8(rgb.x);
            out[idx + 1] = linear_to_srgb_u8(rgb.y);
            out[idx + 2] = linear_to_srgb_u8(rgb.z);
            out[idx + 3] = (a * 255.0).round().clamp(0.0, 255.0) as u8;
        }
    }

    out
}

fn trace_primary(
    bvh: &Bvh,
    mut ro: Vec3,
    rd: Vec3,
    key_dir: Vec3,
    fill_dir: Vec3,
    bg: [f32; 4],
    config: &RaytraceConfig,
    seed: usize,
) -> ([f32; 4], Option<Hit>) {
    let mut accum_rgb = Vec3::ZERO;
    let mut accum_alpha = 0.0_f32;
    let mut first_hit: Option<Hit> = None;

    // Front-to-back compositing allows up to 4 transparent orbital layers over opaque atoms.
    for bounce in 0..5 {
        let Some(hit) = bvh.intersect(ro, rd, 1e-4, 1e6, false) else {
            break;
        };
        if bounce == 0 {
            first_hit = Some(hit);
        }

        let shaded = shade_hit(bvh, &hit, -rd, key_dir, fill_dir, config, seed + bounce * 31);
        let a = hit.alpha.clamp(0.0, 1.0);
        let remain = 1.0 - accum_alpha;
        accum_rgb += shaded * (a * remain);
        accum_alpha += a * remain;

        if accum_alpha >= 0.995 {
            break;
        }
        ro = hit.pos + rd * 2e-3;
    }

    if accum_alpha < 0.999 {
        let remain = 1.0 - accum_alpha;
        let bg_rgb = Vec3::new(bg[0], bg[1], bg[2]);
        let out_a = accum_alpha + bg[3] * remain;
        let out_rgb = if out_a > 1e-5 {
            (accum_rgb + bg_rgb * (bg[3] * remain)) / out_a
        } else {
            Vec3::ZERO
        };
        return ([out_rgb.x, out_rgb.y, out_rgb.z, out_a], first_hit);
    }

    ([accum_rgb.x, accum_rgb.y, accum_rgb.z, 1.0], first_hit)
}

fn shade_hit(
    bvh: &Bvh,
    hit: &Hit,
    view_dir: Vec3,
    key_dir: Vec3,
    fill_dir: Vec3,
    config: &RaytraceConfig,
    seed: usize,
) -> Vec3 {
    let n = hit.normal;
    let diff_key = n.dot(key_dir).max(0.0);
    let diff_fill = n.dot(fill_dir).max(0.0) * 0.24;
    let half_vec = (key_dir + view_dir).normalize_or_zero();
    let spec = n
        .dot(half_vec)
        .max(0.0)
        .powf(config.shininess.clamp(4.0, 160.0))
        * config.specular_strength.clamp(0.0, 1.2);

    // 1. Ray-traced direct shadow
    let mut shadow_factor = 1.0_f32;
    if config.enable_shadows && diff_key > 0.01 && hit.alpha >= 0.98 {
        let shadow_origin = hit.pos + n * 2e-3;
        if bvh.any_opaque_hit(shadow_origin, key_dir, 1e-3, 1e4) {
            shadow_factor = 1.0 - config.shadow_strength.clamp(0.0, 0.95);
        }
    }

    // 2. Hemisphere Ambient Occlusion (Fibonacci cosine-weighted hemisphere probes)
    let mut ao = 1.0_f32;
    if config.ao_samples > 0 && hit.alpha >= 0.98 {
        let (t1, t2) = orthonormal_basis(n);
        let origin = hit.pos + n * 3e-3;
        let n_samp = config.ao_samples.min(32);
        let angle_offset = ((seed.wrapping_mul(2654435761) & 0xFFFF) as f32) / 65536.0 * std::f32::consts::TAU;
        let mut occluded = 0u32;

        for i in 0..n_samp {
            let fi = (i as f32 + 0.5) / (n_samp as f32);
            let r = fi.sqrt();
            let phi = angle_offset + (i as f32) * 2.399_963_1; // golden angle
            let z = (1.0 - fi).max(0.0).sqrt();
            let dir = (t1 * (r * phi.cos()) + t2 * (r * phi.sin()) + n * z).normalize_or_zero();
            if bvh.any_opaque_hit(origin, dir, 1e-3, config.ao_radius) {
                occluded += 1;
            }
        }
        let occ_ratio = (occluded as f32) / (n_samp as f32);
        ao = 1.0 - occ_ratio * config.ao_strength.clamp(0.0, 0.95);
    }

    let ambient = 0.24 * ao;
    let direct = (0.72 * diff_key * shadow_factor + diff_fill * ao).max(0.0);
    let specular = spec * shadow_factor;
    hit.color * (ambient + direct) + Vec3::splat(specular)
}

fn orthonormal_basis(n: Vec3) -> (Vec3, Vec3) {
    let ref_v = if n.y.abs() < 0.9 { Vec3::Y } else { Vec3::X };
    let t1 = n.cross(ref_v).normalize_or_zero();
    let t2 = n.cross(t1);
    (t1, t2)
}

#[inline]
fn linear_to_srgb_u8(v: f32) -> u8 {
    let c = v.clamp(0.0, 1.0);
    let srgb = if c <= 0.003_130_8 {
        12.92 * c
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    };
    (srgb * 255.0).round().clamp(0.0, 255.0) as u8
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_raytrace_single_atom_transparent_png() {
        let scene = RaytraceScene {
            atoms: vec![AtomInstance {
                position: [0.0, 0.0, 0.0],
                radius: 1.0,
                color: [0.2, 0.5, 0.9],
                flags: 0,
            }],
            bonds: Vec::new(),
            ribbon: (Vec::new(), Vec::new()),
            isosurface: (Vec::new(), Vec::new()),
        };
        let cam = TrackballCamera::default();
        let cfg = RaytraceConfig {
            width: 32,
            height: 32,
            ssaa_grid: 1,
            ao_samples: 4,
            ..Default::default()
        };
        let rgba = raytrace_to_rgba(&scene, &cam, &cfg);
        assert_eq!(rgba.len(), 32 * 32 * 4);
        // Center pixel hits the sphere (alpha == 255), corner pixel is transparent (alpha == 0).
        let center_a = rgba[(16 * 32 + 16) * 4 + 3];
        let corner_a = rgba[3];
        assert_eq!(center_a, 255);
        assert_eq!(corner_a, 0);
    }
}
