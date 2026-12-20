use std::collections::{BTreeMap, HashMap};

use bytemuck::{Pod, Zeroable};
use glam::Vec3;
use orcaview_core::{query::is_protein, ResidueKey, SecondaryStructure, Structure};

use crate::style::{chain_color, ColorMode, DisplaySettings, QmmmViewScope, RenderPreset, SceneColors};

#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
pub struct RibbonVertex {
    pub position: [f32; 3],
    pub normal: [f32; 3],
    pub color: [f32; 3],
}

impl RibbonVertex {
    pub const LAYOUT: wgpu::VertexBufferLayout<'static> = wgpu::VertexBufferLayout {
        array_stride: std::mem::size_of::<RibbonVertex>() as wgpu::BufferAddress,
        step_mode: wgpu::VertexStepMode::Vertex,
        attributes: &wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3, 2 => Float32x3],
    };
}

#[derive(Clone)]
struct ResNode {
    pos: Vec3,
    /// Peptide-plane carbonyl guide vector (`O - CA`, or curvature fallback).
    guide: Option<Vec3>,
    ss: SecondaryStructure,
    /// Kept for residue numbering, but the chain is cut around it.
    hidden: bool,
    res: ResidueKey,
    color: [f32; 3],
}

/// Build PyMOL-style protein cartoon geometry:
/// - **α-Helix**: crisp sharp-edged rectangular spiral ribbon aligned with peptide `O - CA` (parallel to helix axis)
/// - **β-Sheet**: smoothed flat sharp-edged rectangular ribbon with alternating pleated `O - CA` flipped + flared arrowhead
/// - **Coil / Loop**: sleek slim round tube (`radius = 0.20 Å`)
///
/// Residues whose `CA` is hidden (`DisplaySettings::is_shown`) leave a break in the chain.
pub fn build_cartoon_mesh(
    structure: &Structure,
    settings: &DisplaySettings,
) -> (Vec<RibbonVertex>, Vec<u32>) {
    if !settings.show_cartoon
        || settings.scope == QmmmViewScope::QmOnly
        || settings.preset != RenderPreset::QmmmLayered
    {
        return (Vec::new(), Vec::new());
    }
    let colors = SceneColors::build(structure, settings.color_mode);

    // Collect carbonyl oxygen `O` positions per `(model, chain_id, res_seq)` for peptide-plane orientation.
    let mut carbonyl_o: HashMap<(u32, String, i32), Vec3> = HashMap::new();
    for atom in structure.atoms() {
        if !is_protein(atom) {
            continue;
        }
        if atom.alt_loc.is_some_and(|c| c != 'A') {
            continue;
        }
        if atom.name.eq_ignore_ascii_case("O") {
            if let Some(res) = &atom.residue {
                carbonyl_o
                    .entry((res.model, res.chain_id.clone(), res.res_seq))
                    .or_insert(atom.position);
            }
        }
    }

    // Collect CA trace per `(model, chain_id)` (deduplicating altLocs).
    let mut chains: BTreeMap<(u32, String), Vec<ResNode>> = BTreeMap::new();
    let mut seen_res: HashMap<(u32, String, i32), ()> = HashMap::new();
    for atom in structure.atoms() {
        if !is_protein(atom) || !atom.name.eq_ignore_ascii_case("CA") {
            continue;
        }
        if atom.alt_loc.is_some_and(|c| c != 'A') {
            continue;
        }
        if let Some(res) = &atom.residue {
            let key = (res.model, res.chain_id.clone(), res.res_seq);
            if seen_res.contains_key(&key) {
                continue;
            }
            seen_res.insert(key.clone(), ());

            let guide = carbonyl_o
                .get(&key)
                .map(|&o_pos| (o_pos - atom.position).normalize_or_zero())
                .filter(|v| v.length_squared() > 0.1);
            let ss = structure.residue_ss(&res.chain_id, res.res_seq);

            chains
                .entry((res.model, res.chain_id.clone()))
                .or_default()
                .push(ResNode {
                    pos: atom.position,
                    guide,
                    ss,
                    hidden: !settings.is_shown(atom),
                    res: res.clone(),
                    color: [0.0; 3],
                });
        }
    }

    let mut vertices = Vec::new();
    let mut indices = Vec::new();

    for (chain_idx, (_key, mut nodes)) in chains.into_iter().enumerate() {
        if nodes.len() < 2 {
            continue;
        }
        for node in &mut nodes {
            node.color = match settings.color_mode {
                ColorMode::Residue | ColorMode::SecondaryStructure => colors
                    .residue_color(&node.res)
                    .unwrap_or_else(|| chain_color(chain_idx)),
                ColorMode::Element | ColorMode::Chain => chain_color(chain_idx),
            };
        }

        // One run of consecutive visible residues: a hidden residue or a chain break
        // (> 4.6 Å between consecutive CA atoms) ends the run.
        let mut segment: Vec<&ResNode> = Vec::new();
        for node in &nodes {
            let breaks_chain = node.hidden
                || segment
                    .last()
                    .is_some_and(|prev| node.pos.distance(prev.pos) > 4.6);
            if breaks_chain {
                build_segment(&segment, &mut vertices, &mut indices);
                segment.clear();
            }
            if !node.hidden {
                segment.push(node);
            }
        }
        build_segment(&segment, &mut vertices, &mut indices);
    }

    (vertices, indices)
}

fn catmull_rom(p0: Vec3, p1: Vec3, p2: Vec3, p3: Vec3, t: f32) -> Vec3 {
    let t2 = t * t;
    let t3 = t2 * t;
    0.5 * ((2.0 * p1)
        + (-p0 + p2) * t
        + (2.0 * p0 - 5.0 * p1 + 4.0 * p2 - p3) * t2
        + (-p0 + 3.0 * p1 - 3.0 * p2 + p3) * t3)
}

struct FrameSample {
    pos: Vec3,
    tangent: Vec3,
    width_dir: Vec3,
    thick_dir: Vec3,
    half_width: f32,
    half_thick: f32,
    ss: SecondaryStructure,
    color: [f32; 3],
}

fn build_segment(
    raw_nodes: &[&ResNode],
    vertices: &mut Vec<RibbonVertex>,
    indices: &mut Vec<u32>,
) {
    let n = raw_nodes.len();
    if n < 2 {
        return;
    }

    // 1. Smooth CA positions on β-sheets (removes pleat zig-zag so strands look razor-straight like PyMOL).
    let mut positions: Vec<Vec3> = raw_nodes.iter().map(|r| r.pos).collect();
    for i in 1..(n - 1) {
        if raw_nodes[i].ss == SecondaryStructure::Sheet {
            positions[i] = raw_nodes[i - 1].pos * 0.25
                + raw_nodes[i].pos * 0.50
                + raw_nodes[i + 1].pos * 0.25;
        }
    }

    // 2. Compute consistent per-residue ribbon width-axis guide vectors.
    //    - In α-helices, `O - CA` points parallel to the helix axis -> ribbon wraps cleanly around the cylinder!
    //    - In β-sheets, consecutive `O - CA` alternate by ~180° -> flip sign to keep ribbon flat!
    let mut guides: Vec<Vec3> = Vec::with_capacity(n);
    let mut prev_guide = Vec3::Y;
    for i in 0..n {
        let mut g = if let Some(o_vec) = raw_nodes[i].guide {
            o_vec
        } else if i > 0 && i + 1 < n {
            // Curvature binormal fallback when carbonyl O is absent.
            let v1 = (positions[i] - positions[i - 1]).normalize_or_zero();
            let v2 = (positions[i + 1] - positions[i]).normalize_or_zero();
            let b = v1.cross(v2);
            if b.length_squared() > 1e-4 {
                b.normalize()
            } else {
                prev_guide
            }
        } else {
            prev_guide
        };

        if g.dot(prev_guide) < 0.0 {
            g = -g;
        }
        if g.length_squared() < 1e-4 {
            g = prev_guide;
        }
        prev_guide = g;
        guides.push(g);
    }

    // 2b. Smooth guide vectors along helices and sheets so ribbons sweep in silky-smooth curves.
    if n >= 3 {
        let orig_guides = guides.clone();
        for i in 1..(n - 1) {
            if raw_nodes[i].ss != SecondaryStructure::Coil {
                guides[i] = (orig_guides[i - 1] * 0.25
                    + orig_guides[i] * 0.50
                    + orig_guides[i + 1] * 0.25)
                    .normalize_or_zero();
            }
        }
    }

    // 3. Subdivide into dense spline samples with orthonormal frames.
    const SUBDIV: usize = 10;
    let mut samples: Vec<FrameSample> = Vec::with_capacity((n - 1) * SUBDIV + 1);

    for i in 0..(n - 1) {
        let p0 = if i == 0 {
            positions[0] + (positions[0] - positions[1])
        } else {
            positions[i - 1]
        };
        let p1 = positions[i];
        let p2 = positions[i + 1];
        let p3 = if i + 2 >= n {
            positions[n - 1] + (positions[n - 1] - positions[n - 2])
        } else {
            positions[i + 2]
        };

        let ss = raw_nodes[i].ss;
        let next_ss = raw_nodes[i + 1].ss;
        let is_sheet_tip =
            ss == SecondaryStructure::Sheet && (i + 1 == n - 1 || next_ss != SecondaryStructure::Sheet);

        for s in 0..SUBDIV {
            let t = (s as f32) / (SUBDIV as f32);
            let pos = catmull_rom(p0, p1, p2, p3, t);
            let g_interp = guides[i].lerp(guides[i + 1], t).normalize_or_zero();

            let (half_width, half_thick) = match ss {
                SecondaryStructure::Helix => (1.02, 0.16),
                SecondaryStructure::Sheet => {
                    if is_sheet_tip {
                        if t < 0.15 {
                            (1.18, 0.15) // crisp arrow barb
                        } else {
                            let u = (t - 0.15) / 0.85;
                            (1.18 * (1.0 - u) + 0.06 * u, 0.15 * (1.0 - u) + 0.12 * u)
                        }
                    } else {
                        (0.72, 0.14)
                    }
                }
                SecondaryStructure::Coil => (0.20, 0.20),
            };

            samples.push(FrameSample {
                pos,
                tangent: Vec3::Z,
                width_dir: g_interp,
                thick_dir: Vec3::X,
                half_width,
                half_thick,
                ss,
                // One colour per residue: the stretch towards the next residue keeps this one.
                color: raw_nodes[i].color,
            });
        }
    }

    // Final endpoint sample
    let last_ss = raw_nodes[n - 1].ss;
    let (lw, lh) = match last_ss {
        SecondaryStructure::Helix => (1.02, 0.16),
        SecondaryStructure::Sheet => (0.06, 0.12),
        SecondaryStructure::Coil => (0.20, 0.20),
    };
    samples.push(FrameSample {
        pos: positions[n - 1],
        tangent: Vec3::Z,
        width_dir: guides[n - 1],
        thick_dir: Vec3::X,
        half_width: lw,
        half_thick: lh,
        ss: last_ss,
        color: raw_nodes[n - 1].color,
    });

    // Compute tangents & orthogonalize `(width_dir, thick_dir)` per sample.
    let m = samples.len();
    for k in 0..m {
        let t = if k == 0 {
            (samples[1].pos - samples[0].pos).normalize_or_zero()
        } else if k + 1 == m {
            (samples[k].pos - samples[k - 1].pos).normalize_or_zero()
        } else {
            (samples[k + 1].pos - samples[k - 1].pos).normalize_or_zero()
        };
        samples[k].tangent = if t.length_squared() > 1e-6 { t } else { Vec3::Z };

        // Project guide orthogonal to tangent to get exact ribbon width axis.
        let g = samples[k].width_dir;
        let mut w = g - samples[k].tangent * g.dot(samples[k].tangent);
        if w.length_squared() < 1e-5 {
            let fallback = if samples[k].tangent.y.abs() > 0.9 {
                Vec3::X
            } else {
                Vec3::Y
            };
            w = samples[k].tangent.cross(fallback);
        }
        w = w.normalize();
        if k > 0 && w.dot(samples[k - 1].width_dir) < 0.0 {
            w = -w;
        }
        samples[k].width_dir = w;
        samples[k].thick_dir = samples[k].tangent.cross(w).normalize_or_zero();
    }

    // 4. Emit geometry per contiguous secondary-structure run:
    //    - Helix / Sheet => sharp-edged rectangular box ribbon with hard face normals + end caps!
    //    - Coil          => sleek smooth cylindrical tube!
    let mut run_start = 0;
    while run_start + 1 < m {
        let run_ss = samples[run_start].ss;
        let mut run_end = run_start + 1;
        while run_end + 1 < m && samples[run_end].ss == run_ss {
            run_end += 1;
        }
        let slice = &samples[run_start..=run_end];
        match run_ss {
            SecondaryStructure::Helix | SecondaryStructure::Sheet => {
                emit_sharp_ribbon(slice, vertices, indices);
            }
            SecondaryStructure::Coil => {
                emit_round_coil(slice, vertices, indices);
            }
        }
        run_start = run_end;
    }
}

/// Slightly darkened tone for the thin side edges and the caps (crisp contrast like PyMOL).
fn edge_color(color: [f32; 3]) -> [f32; 3] {
    [color[0] * 0.85, color[1] * 0.85, color[2] * 0.85]
}

/// Emit a crisp PyMOL-style rectangular ribbon (4 flat faces with hard normals + start/end caps).
fn emit_sharp_ribbon(
    samples: &[FrameSample],
    vertices: &mut Vec<RibbonVertex>,
    indices: &mut Vec<u32>,
) {
    if samples.len() < 2 {
        return;
    }

    // Helper to compute the 4 corners of the rectangular cross-section at sample `s`:
    // c0: (-w, +h), c1: (+w, +h), c2: (+w, -h), c3: (-w, -h)
    let corners = |s: &FrameSample| -> [Vec3; 4] {
        let w = s.width_dir * s.half_width;
        let h = s.thick_dir * s.half_thick;
        [
            s.pos - w + h,
            s.pos + w + h,
            s.pos + w - h,
            s.pos - w - h,
        ]
    };

    for k in 0..(samples.len() - 1) {
        let s0 = &samples[k];
        let s1 = &samples[k + 1];
        let c0 = corners(s0);
        let c1 = corners(s1);

        // Sharp creases ACROSS the 4 box edges, but SMOOTH normals ALONG the spline length
        // (c0 uses s0's normal, c1 uses s1's normal) — the exact secret of PyMOL's silky ribbons!
        // Every quad lists its two `s0` vertices first, so colours blend from residue to residue.
        let faces: [([Vec3; 4], [Vec3; 4], bool); 4] = [
            (
                [c0[0], c0[1], c1[1], c1[0]],
                [s0.thick_dir, s0.thick_dir, s1.thick_dir, s1.thick_dir],
                false,
            ),
            (
                [c0[2], c0[3], c1[3], c1[2]],
                [-s0.thick_dir, -s0.thick_dir, -s1.thick_dir, -s1.thick_dir],
                false,
            ),
            (
                [c0[1], c0[2], c1[2], c1[1]],
                [s0.width_dir, s0.width_dir, s1.width_dir, s1.width_dir],
                true,
            ),
            (
                [c0[3], c0[0], c1[0], c1[3]],
                [-s0.width_dir, -s0.width_dir, -s1.width_dir, -s1.width_dir],
                true,
            ),
        ];
        let face_colors = [s0.color, s0.color, s1.color, s1.color];
        let edge_colors = [
            edge_color(s0.color),
            edge_color(s0.color),
            edge_color(s1.color),
            edge_color(s1.color),
        ];

        for (quad, normals, is_edge) in faces {
            let colors = if is_edge { edge_colors } else { face_colors };
            let base = vertices.len() as u32;
            for idx in 0..4 {
                vertices.push(RibbonVertex {
                    position: quad[idx].to_array(),
                    normal: normals[idx].to_array(),
                    color: colors[idx],
                });
            }
            indices.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
        }
    }

    // Start cap and end cap so rectangular ribbons look solid where they meet coil tubes.
    let first = &samples[0];
    let fc = corners(first);
    let base_s = vertices.len() as u32;
    let ns = (-first.tangent).to_array();
    for p in fc {
        vertices.push(RibbonVertex {
            position: p.to_array(),
            normal: ns,
            color: edge_color(first.color),
        });
    }
    indices.extend_from_slice(&[
        base_s,
        base_s + 2,
        base_s + 1,
        base_s,
        base_s + 3,
        base_s + 2,
    ]);

    let last = &samples[samples.len() - 1];
    let lc = corners(last);
    let base_e = vertices.len() as u32;
    let ne = last.tangent.to_array();
    for p in lc {
        vertices.push(RibbonVertex {
            position: p.to_array(),
            normal: ne,
            color: edge_color(last.color),
        });
    }
    indices.extend_from_slice(&[
        base_e,
        base_e + 1,
        base_e + 2,
        base_e,
        base_e + 2,
        base_e + 3,
    ]);
}

/// Emit a sleek slim cylindrical tube for coil/loop regions.
fn emit_round_coil(
    samples: &[FrameSample],
    vertices: &mut Vec<RibbonVertex>,
    indices: &mut Vec<u32>,
) {
    const SIDES: usize = 10;
    const R: f32 = 0.21;
    let ring_stride = (SIDES + 1) as u32;
    let base_vertex = vertices.len() as u32;

    for s in samples {
        for j in 0..=SIDES {
            let theta = 2.0 * std::f32::consts::PI * (j as f32) / (SIDES as f32);
            let ct = theta.cos();
            let st = theta.sin();
            let n = (s.width_dir * ct + s.thick_dir * st).normalize_or_zero();
            vertices.push(RibbonVertex {
                position: (s.pos + n * R).to_array(),
                normal: n.to_array(),
                color: s.color,
            });
        }
    }

    for k in 0..(samples.len() - 1) {
        let r0 = base_vertex + (k as u32) * ring_stride;
        let r1 = r0 + ring_stride;
        for j in 0..(SIDES as u32) {
            let a = r0 + j;
            let b = r0 + j + 1;
            let c = r1 + j;
            let d = r1 + j + 1;
            indices.extend_from_slice(&[a, c, b, b, c, d]);
        }
    }
}
