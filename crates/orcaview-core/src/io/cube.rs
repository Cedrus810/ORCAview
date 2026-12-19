use glam::Vec3;
use serde::{Deserialize, Serialize};

use crate::io::IoError;
use crate::{Atom, AtomId, Element, Structure};

const BOHR_TO_ANGSTROM: f32 = 0.529_177_24;

/// Volumetric scalar field parsed from an ORCA / Gaussian `.cube` file (coordinates in Angstroms).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CubeData {
    pub title: String,
    pub comment: String,
    pub structure: Structure,
    /// Grid origin in Angstroms.
    pub origin: Vec3,
    /// Step vectors along X, Y, Z grid axes in Angstroms.
    pub axis_x: Vec3,
    pub axis_y: Vec3,
    pub axis_z: Vec3,
    pub dims: [usize; 3],
    /// Scalar field stored in standard Cube order: `index = (ix * ny + iy) * nz + iz`.
    pub values: Vec<f32>,
    pub min_value: f32,
    pub max_value: f32,
}

impl CubeData {
    #[inline]
    pub fn sample(&self, ix: usize, iy: usize, iz: usize) -> f32 {
        let [_, ny, nz] = self.dims;
        self.values[(ix * ny + iy) * nz + iz]
    }

    #[inline]
    pub fn grid_to_world(&self, fx: f32, fy: f32, fz: f32) -> Vec3 {
        self.origin + self.axis_x * fx + self.axis_y * fy + self.axis_z * fz
    }

    /// Central-difference gradient in world space (used for smooth analytical vertex normals).
    pub fn gradient_at(&self, ix: usize, iy: usize, iz: usize) -> Vec3 {
        let [nx, ny, nz] = self.dims;
        let xm = ix.saturating_sub(1);
        let xp = (ix + 1).min(nx - 1);
        let ym = iy.saturating_sub(1);
        let yp = (iy + 1).min(ny - 1);
        let zm = iz.saturating_sub(1);
        let zp = (iz + 1).min(nz - 1);

        let dx = (self.sample(xp, iy, iz) - self.sample(xm, iy, iz)) / ((xp - xm).max(1) as f32);
        let dy = (self.sample(ix, yp, iz) - self.sample(ix, ym, iz)) / ((yp - ym).max(1) as f32);
        let dz = (self.sample(ix, iy, zp) - self.sample(ix, iy, zm)) / ((zp - zm).max(1) as f32);

        let ax = self.axis_x.normalize_or_zero();
        let ay = self.axis_y.normalize_or_zero();
        let az = self.axis_z.normalize_or_zero();
        ax * dx + ay * dy + az * dz
    }

    /// Whether the field has both positive and negative lobes (e.g., molecular orbital / spin density).
    pub fn is_bipolar(&self) -> bool {
        self.min_value < -1e-4 && self.max_value > 1e-4
    }

    /// Trilinearly sample this scalar field at an arbitrary 3D world position (in Angstroms).
    /// Used for dual-Cube surface color mapping (e.g., ESP mapped on electron density,
    /// or sign(lambda2)*rho mapped on RDG/IGM isosurfaces from openMTF).
    pub fn sample_trilinear_world(&self, world_pos: Vec3) -> Option<f32> {
        let [nx, ny, nz] = self.dims;
        if nx < 2 || ny < 2 || nz < 2 {
            return None;
        }
        let basis = glam::Mat3::from_cols(self.axis_x, self.axis_y, self.axis_z);
        if basis.determinant().abs() < 1e-10 {
            return None;
        }
        let grid = basis.inverse() * (world_pos - self.origin);
        let fx = grid.x.clamp(0.0, (nx - 1) as f32);
        let fy = grid.y.clamp(0.0, (ny - 1) as f32);
        let fz = grid.z.clamp(0.0, (nz - 1) as f32);

        let x0 = (fx.floor() as usize).min(nx - 2);
        let y0 = (fy.floor() as usize).min(ny - 2);
        let z0 = (fz.floor() as usize).min(nz - 2);
        let tx = fx - x0 as f32;
        let ty = fy - y0 as f32;
        let tz = fz - z0 as f32;

        let c000 = self.sample(x0, y0, z0);
        let c100 = self.sample(x0 + 1, y0, z0);
        let c010 = self.sample(x0, y0 + 1, z0);
        let c110 = self.sample(x0 + 1, y0 + 1, z0);
        let c001 = self.sample(x0, y0, z0 + 1);
        let c101 = self.sample(x0 + 1, y0, z0 + 1);
        let c011 = self.sample(x0, y0 + 1, z0 + 1);
        let c111 = self.sample(x0 + 1, y0 + 1, z0 + 1);

        let c00 = c000 + (c100 - c000) * tx;
        let c10 = c010 + (c110 - c010) * tx;
        let c01 = c001 + (c101 - c001) * tx;
        let c11 = c011 + (c111 - c011) * tx;
        let c0 = c00 + (c10 - c00) * ty;
        let c1 = c01 + (c11 - c01) * ty;
        Some(c0 + (c1 - c0) * tz)
    }
}

/// Parse an ORCA (`orca_plot`) or Gaussian `.cube` file.
pub fn parse_cube(input: &str, fallback_title: &str) -> Result<CubeData, IoError> {
    let mut lines = input.lines();
    let title_line = lines.next().unwrap_or(fallback_title).trim().to_string();
    let comment_line = lines.next().unwrap_or("").trim().to_string();

    let header3 = lines.next().ok_or_else(|| IoError::Parse {
        line: 3,
        message: "missing atom count / origin line in .cube".into(),
    })?;
    let h3: Vec<&str> = header3.split_whitespace().collect();
    if h3.len() < 4 {
        return Err(IoError::Parse {
            line: 3,
            message: "expected '<natoms> <ox> <oy> <oz>'".into(),
        });
    }
    let raw_natoms: i32 = h3[0].parse().map_err(|_| IoError::Parse {
        line: 3,
        message: "invalid atom count".into(),
    })?;
    let has_mo_header = raw_natoms < 0;
    let natoms = raw_natoms.unsigned_abs() as usize;

    let parse_f32 = |s: &str, line: usize| -> Result<f32, IoError> {
        s.parse::<f32>().map_err(|_| IoError::Parse {
            line,
            message: format!("invalid float '{s}'"),
        })
    };

    let ox = parse_f32(h3[1], 3)?;
    let oy = parse_f32(h3[2], 3)?;
    let oz = parse_f32(h3[3], 3)?;

    let mut dims = [0usize; 3];
    let mut raw_axes = [Vec3::ZERO; 3];
    let mut in_angstroms = false;
    for axis_idx in 0..3 {
        let line_no = 4 + axis_idx;
        let l = lines.next().ok_or_else(|| IoError::Parse {
            line: line_no,
            message: "missing grid axis line in .cube".into(),
        })?;
        let p: Vec<&str> = l.split_whitespace().collect();
        if p.len() < 4 {
            return Err(IoError::Parse {
                line: line_no,
                message: "expected '<n> <vx> <vy> <vz>'".into(),
            });
        }
        let n_raw: i32 = p[0].parse().map_err(|_| IoError::Parse {
            line: line_no,
            message: "invalid grid dimension".into(),
        })?;
        if n_raw < 0 {
            in_angstroms = true;
        }
        dims[axis_idx] = n_raw.unsigned_abs() as usize;
        raw_axes[axis_idx] = Vec3::new(
            parse_f32(p[1], line_no)?,
            parse_f32(p[2], line_no)?,
            parse_f32(p[3], line_no)?,
        );
    }

    let unit_scale = if in_angstroms { 1.0 } else { BOHR_TO_ANGSTROM };
    let origin = Vec3::new(ox, oy, oz) * unit_scale;
    let axis_x = raw_axes[0] * unit_scale;
    let axis_y = raw_axes[1] * unit_scale;
    let axis_z = raw_axes[2] * unit_scale;

    let title = if title_line.is_empty() {
        fallback_title.to_string()
    } else {
        title_line
    };
    let mut structure = Structure::new(&title);
    for a_idx in 0..natoms {
        let line_no = 7 + a_idx;
        let l = lines.next().ok_or_else(|| IoError::Parse {
            line: line_no,
            message: "unexpected EOF while reading cube atoms".into(),
        })?;
        let p: Vec<&str> = l.split_whitespace().collect();
        if p.len() < 5 {
            return Err(IoError::Parse {
                line: line_no,
                message: "expected '<Z> <charge> <x> <y> <z>'".into(),
            });
        }
        let z_num: u8 = p[0].parse::<i32>().unwrap_or(6).clamp(1, 118) as u8;
        let el = Element(z_num);
        let pos = Vec3::new(
            parse_f32(p[2], line_no)?,
            parse_f32(p[3], line_no)?,
            parse_f32(p[4], line_no)?,
        ) * unit_scale;
        structure.add_atom(Atom {
            id: AtomId(0),
            element: el,
            position: pos,
            name: el.symbol().to_string(),
            residue: None,
            alt_loc: None,
            occupancy: 1.0,
            temp_factor: 0.0,
            is_hetatm: false,
        });
    }
    structure.infer_covalent_bonds();

    // Collect remaining whitespace-separated tokens for volumetric grid values.
    let mut rest_tokens = lines.flat_map(|l| l.split_whitespace());
    if has_mo_header {
        // Format: `<n_mo> <mo_idx_1> ... <mo_idx_n>`
        if let Some(n_mo_str) = rest_tokens.next() {
            if let Ok(n_mo) = n_mo_str.parse::<usize>() {
                for _ in 0..n_mo {
                    let _ = rest_tokens.next();
                }
            }
        }
    }

    let expected = dims[0] * dims[1] * dims[2];
    if expected == 0 {
        return Err(IoError::Parse {
            line: 4,
            message: "cube grid dimensions must be non-zero".into(),
        });
    }
    let mut values = Vec::with_capacity(expected);
    let mut min_value = f32::INFINITY;
    let mut max_value = f32::NEG_INFINITY;

    for tok in rest_tokens.take(expected) {
        let v: f32 = tok.parse().unwrap_or(0.0);
        if v < min_value {
            min_value = v;
        }
        if v > max_value {
            max_value = v;
        }
        values.push(v);
    }

    if values.len() != expected {
        return Err(IoError::Parse {
            line: 7 + natoms,
            message: format!(
                "cube volumetric data truncated: got {} values, expected {} ({}x{}x{})",
                values.len(),
                expected,
                dims[0],
                dims[1],
                dims[2]
            ),
        });
    }

    Ok(CubeData {
        title,
        comment: comment_line,
        structure,
        origin,
        axis_x,
        axis_y,
        axis_z,
        dims,
        values,
        min_value,
        max_value,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_tiny_cube() {
        let cube_txt = "\
Tiny test cube
Orbitals
1 0.0 0.0 0.0
2 1.0 0.0 0.0
2 0.0 1.0 0.0
2 0.0 0.0 1.0
8 8.0 0.0 0.0 0.0
-0.1 0.2 0.3 -0.4 0.5 0.1 -0.2 0.4
";
        let c = parse_cube(cube_txt, "test").unwrap();
        assert_eq!(c.structure.atom_count(), 1);
        assert_eq!(c.dims, [2, 2, 2]);
        assert!(c.is_bipolar());
        assert!((c.max_value - 0.5).abs() < 1e-6);
    }
}
