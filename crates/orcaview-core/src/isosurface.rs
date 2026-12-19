use glam::Vec3;

use crate::io::cube::CubeData;

/// Triangle mesh extracted from a 3D volumetric scalar field at a given isovalue.
#[derive(Debug, Clone, Default)]
pub struct IsosurfaceMesh {
    pub positions: Vec<Vec3>,
    pub normals: Vec<Vec3>,
    pub indices: Vec<u32>,
}

/// Extract a smooth 3D isosurface using Dual Surface Nets (zero lookup-table bloat,
/// fast, and produces clean manifold-friendly meshes for molecular orbitals & densities).
///
/// - For a positive lobe (`isovalue > 0`), the "inside" region is `val >= isovalue`.
/// - For a negative lobe (`isovalue < 0`), the "inside" region is `val <= isovalue`.
pub fn extract_isosurface(cube: &CubeData, isovalue: f32) -> IsosurfaceMesh {
    let [nx, ny, nz] = cube.dims;
    if nx < 2 || ny < 2 || nz < 2 || isovalue.abs() < 1e-9 {
        return IsosurfaceMesh::default();
    }

    let positive_lobe = isovalue > 0.0;
    let is_inside = |v: f32| -> bool {
        if positive_lobe {
            v >= isovalue
        } else {
            v <= isovalue
        }
    };

    let cx = nx - 1;
    let cy = ny - 1;
    let cz = nz - 1;
    let cell_idx = |x: usize, y: usize, z: usize| -> usize { (x * cy + y) * cz + z };

    let mut cell_vert: Vec<u32> = vec![u32::MAX; cx * cy * cz];
    let mut positions: Vec<Vec3> = Vec::new();
    let mut normals: Vec<Vec3> = Vec::new();

    const CORNERS: [(usize, usize, usize); 8] = [
        (0, 0, 0),
        (1, 0, 0),
        (0, 1, 0),
        (1, 1, 0),
        (0, 0, 1),
        (1, 0, 1),
        (0, 1, 1),
        (1, 1, 1),
    ];
    const EDGES: [(usize, usize); 12] = [
        (0, 1),
        (2, 3),
        (4, 5),
        (6, 7),
        (0, 2),
        (1, 3),
        (4, 6),
        (5, 7),
        (0, 4),
        (1, 5),
        (2, 6),
        (3, 7),
    ];

    // 1. Create one vertex per sign-changing cell at the average edge-crossing position.
    for x in 0..cx {
        for y in 0..cy {
            for z in 0..cz {
                let mut vals = [0.0_f32; 8];
                let mut mask = 0u8;
                for (c, &(dx, dy, dz)) in CORNERS.iter().enumerate() {
                    let v = cube.sample(x + dx, y + dy, z + dz);
                    vals[c] = v;
                    if is_inside(v) {
                        mask |= 1 << c;
                    }
                }
                if mask == 0 || mask == 0xFF {
                    continue;
                }

                let mut sum = Vec3::ZERO;
                let mut count = 0.0_f32;
                for &(a, b) in &EDGES {
                    let in_a = (mask & (1 << a)) != 0;
                    let in_b = (mask & (1 << b)) != 0;
                    if in_a != in_b {
                        let va = vals[a];
                        let vb = vals[b];
                        let t = ((isovalue - va) / (vb - va)).clamp(0.0, 1.0);
                        let ca = CORNERS[a];
                        let cb = CORNERS[b];
                        let fx = x as f32 + ca.0 as f32 + (cb.0 as f32 - ca.0 as f32) * t;
                        let fy = y as f32 + ca.1 as f32 + (cb.1 as f32 - ca.1 as f32) * t;
                        let fz = z as f32 + ca.2 as f32 + (cb.2 as f32 - ca.2 as f32) * t;
                        sum += Vec3::new(fx, fy, fz);
                        count += 1.0;
                    }
                }
                if count > 0.0 {
                    let avg = sum / count;
                    let world_pos = cube.grid_to_world(avg.x, avg.y, avg.z);
                    let grad = cube.gradient_at(
                        avg.x.round().clamp(0.0, (nx - 1) as f32) as usize,
                        avg.y.round().clamp(0.0, (ny - 1) as f32) as usize,
                        avg.z.round().clamp(0.0, (nz - 1) as f32) as usize,
                    );
                    // Outward normal points from inside to outside (opposite gradient for positive lobe).
                    let raw_n = if positive_lobe { -grad } else { grad };
                    let normal = if raw_n.length_squared() > 1e-10 {
                        raw_n.normalize()
                    } else {
                        Vec3::Y
                    };
                    let v_id = positions.len() as u32;
                    positions.push(world_pos);
                    normals.push(normal);
                    cell_vert[cell_idx(x, y, z)] = v_id;
                }
            }
        }
    }

    // 2. Emit quads (2 triangles) for every interior grid edge that crosses the isosurface.
    let mut indices: Vec<u32> = Vec::new();
    let mut push_quad = |v0: u32, v1: u32, v2: u32, v3: u32, flip: bool| {
        if v0 == u32::MAX || v1 == u32::MAX || v2 == u32::MAX || v3 == u32::MAX {
            return;
        }
        if flip {
            indices.extend_from_slice(&[v0, v3, v2, v0, v2, v1]);
        } else {
            indices.extend_from_slice(&[v0, v1, v2, v0, v2, v3]);
        }
    };

    for x in 1..cx {
        for y in 1..cy {
            for z in 1..cz {
                let v_base = is_inside(cube.sample(x, y, z));

                // Edge along X: (x, y, z) -> (x+1, y, z)
                if x < cx {
                    let v_x = is_inside(cube.sample(x + 1, y, z));
                    if v_base != v_x {
                        push_quad(
                            cell_vert[cell_idx(x, y - 1, z - 1)],
                            cell_vert[cell_idx(x, y, z - 1)],
                            cell_vert[cell_idx(x, y, z)],
                            cell_vert[cell_idx(x, y - 1, z)],
                            v_base,
                        );
                    }
                }
                // Edge along Y: (x, y, z) -> (x, y+1, z)
                if y < cy {
                    let v_y = is_inside(cube.sample(x, y + 1, z));
                    if v_base != v_y {
                        push_quad(
                            cell_vert[cell_idx(x - 1, y, z - 1)],
                            cell_vert[cell_idx(x - 1, y, z)],
                            cell_vert[cell_idx(x, y, z)],
                            cell_vert[cell_idx(x, y, z - 1)],
                            v_base,
                        );
                    }
                }
                // Edge along Z: (x, y, z) -> (x, y, z+1)
                if z < cz {
                    let v_z = is_inside(cube.sample(x, y, z + 1));
                    if v_base != v_z {
                        push_quad(
                            cell_vert[cell_idx(x - 1, y - 1, z)],
                            cell_vert[cell_idx(x, y - 1, z)],
                            cell_vert[cell_idx(x, y, z)],
                            cell_vert[cell_idx(x - 1, y, z)],
                            v_base,
                        );
                    }
                }
            }
        }
    }

    IsosurfaceMesh {
        positions,
        normals,
        indices,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Structure;

    #[test]
    fn test_surface_nets_extracts_sphere_lobe() {
        let dims = [11, 11, 11];
        let mut values = Vec::with_capacity(11 * 11 * 11);
        for x in 0..11 {
            for y in 0..11 {
                for z in 0..11 {
                    let dx = x as f32 - 5.0;
                    let dy = y as f32 - 5.0;
                    let dz = z as f32 - 5.0;
                    let r2 = dx * dx + dy * dy + dz * dz;
                    values.push((-r2 / 6.0).exp());
                }
            }
        }
        let cube = CubeData {
            title: "sphere".into(),
            comment: String::new(),
            structure: Structure::new("sphere"),
            origin: Vec3::splat(-2.5),
            axis_x: Vec3::new(0.5, 0.0, 0.0),
            axis_y: Vec3::new(0.0, 0.5, 0.0),
            axis_z: Vec3::new(0.0, 0.0, 0.5),
            dims,
            values,
            min_value: 0.0,
            max_value: 1.0,
        };
        let mesh = extract_isosurface(&cube, 0.3);
        assert!(mesh.positions.len() > 20);
        assert!(mesh.indices.len() >= 36);
    }
}
