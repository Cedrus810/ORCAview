use glam::Vec3;
use serde::{Deserialize, Serialize};

use crate::io::IoError;
use crate::{Atom, AtomId, Element, Structure};

/// One geometry frame from an ORCA optimization, scan, or `_trj.xyz` trajectory.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OrcaFrame {
    pub step: usize,
    pub energy_hartree: Option<f64>,
    pub structure: Structure,
}

/// One vibrational normal mode parsed from an ORCA frequency job.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VibrationalMode {
    pub index: usize,
    /// Frequency in cm^-1 (negative indicates an imaginary mode).
    pub frequency_cm1: f64,
    /// Optional IR intensity (km/mol or T^2) when present.
    pub ir_intensity: Option<f64>,
    /// Per-atom 3D Cartesian displacement vectors (same order as `Structure::atoms()`).
    pub displacements: Vec<Vec3>,
}

impl VibrationalMode {
    pub fn is_imaginary(&self) -> bool {
        self.frequency_cm1 < -1.0
    }
}

/// Excited-state absorption peak parsed from ORCA TDDFT output.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UvVisPeak {
    pub state: usize,
    pub energy_ev: f64,
    pub wavelength_nm: f64,
    pub osc_strength: f64,
}

/// Thermochemical energy breakdown parsed from ORCA frequency jobs (in Hartree).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ThermochemistrySummary {
    pub zero_point_energy_eh: Option<f64>,
    pub thermal_energy_eh: Option<f64>,
    pub enthalpy_eh: Option<f64>,
    pub gibbs_free_energy_eh: Option<f64>,
}

/// Parsed ORCA calculation result (supports complete, in-progress, or interrupted outputs).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OrcaResult {
    pub title: String,
    pub terminated_normally: bool,
    pub optimization_converged: bool,
    pub frames: Vec<OrcaFrame>,
    pub vibrations: Vec<VibrationalMode>,
    pub uv_vis_peaks: Vec<UvVisPeak>,
    pub mulliken_charges: Vec<f64>,
    pub loewdin_charges: Vec<f64>,
    /// Mayer bond orders `(atom_idx_a, atom_idx_b, bond_order)`.
    pub mayer_bonds: Vec<(usize, usize, f64)>,
    pub dipole_debye: Option<f64>,
    pub thermochemistry: Option<ThermochemistrySummary>,
    pub missing_items: Vec<String>,
}

impl OrcaResult {
    pub fn min_energy_hartree(&self) -> Option<f64> {
        self.frames
            .iter()
            .filter_map(|f| f.energy_hartree)
            .reduce(f64::min)
    }

    pub fn last_frame(&self) -> Option<&OrcaFrame> {
        self.frames.last()
    }
}

/// Parse an ORCA `.out` text file (robust against incomplete/running files).
pub fn parse_orca_out(input: &str, title: &str) -> Result<OrcaResult, IoError> {
    let lines: Vec<&str> = input.lines().collect();
    let mut terminated_normally = false;
    let mut optimization_converged = false;

    let mut frames: Vec<OrcaFrame> = Vec::new();
    let mut freqs: Vec<(usize, f64)> = Vec::new();
    let mut ir_intensities: std::collections::HashMap<usize, f64> =
        std::collections::HashMap::new();
    let mut normal_mode_cols: std::collections::BTreeMap<usize, Vec<f32>> =
        std::collections::BTreeMap::new();
    let mut mulliken_charges: Vec<f64> = Vec::new();
    let mut loewdin_charges: Vec<f64> = Vec::new();
    let mut mayer_bonds: Vec<(usize, usize, f64)> = Vec::new();
    let mut uv_vis_peaks: Vec<UvVisPeak> = Vec::new();
    let mut dipole_debye: Option<f64> = None;
    let mut thermo = ThermochemistrySummary::default();

    let mut i = 0;
    while i < lines.len() {
        let line = lines[i];
        let trimmed = line.trim();

        if trimmed.contains("ORCA TERMINATED NORMALLY") {
            terminated_normally = true;
            i += 1;
            continue;
        }
        if trimmed.contains("THE OPTIMIZATION HAS CONVERGED") {
            optimization_converged = true;
            i += 1;
            continue;
        }

        // 1. Cartesian coordinates block
        if trimmed == "CARTESIAN COORDINATES (ANGSTROEM)" {
            // Skip separator line `---------------------------------`
            i += 2;
            let mut s = Structure::new(format!("{title} [step {}]", frames.len() + 1));
            while i < lines.len() {
                let cl = lines[i].trim();
                if cl.is_empty() || cl.starts_with("---") {
                    break;
                }
                let parts: Vec<&str> = cl.split_whitespace().collect();
                if parts.len() >= 4 {
                    if let (Some(el), Ok(x), Ok(y), Ok(z)) = (
                        Element::from_symbol(parts[0]),
                        parts[1].parse::<f32>(),
                        parts[2].parse::<f32>(),
                        parts[3].parse::<f32>(),
                    ) {
                        s.add_atom(Atom {
                            id: AtomId(0),
                            element: el,
                            position: Vec3::new(x, y, z),
                            name: el.symbol().to_string(),
                            residue: None,
                            alt_loc: None,
                            occupancy: 1.0,
                            temp_factor: 0.0,
                            is_hetatm: false,
                        });
                    }
                }
                i += 1;
            }
            if s.atom_count() > 0 {
                s.infer_covalent_bonds();
                let step = frames.len() + 1;
                frames.push(OrcaFrame {
                    step,
                    energy_hartree: None,
                    structure: s,
                });
            }
            continue;
        }

        // 2. Final single point energy (associated with the latest geometry frame)
        if let Some(rest) = trimmed.strip_prefix("FINAL SINGLE POINT ENERGY") {
            if let Ok(e) = rest.trim().parse::<f64>() {
                if let Some(last) = frames.last_mut() {
                    last.energy_hartree = Some(e);
                }
            }
            i += 1;
            continue;
        }

        // 3. Vibrational frequencies block
        if trimmed == "VIBRATIONAL FREQUENCIES" {
            freqs.clear();
            i += 1;
            while i < lines.len() {
                let fl = lines[i].trim();
                if fl.contains("cm**-1") {
                    // Format: `  6:      123.45 cm**-1`
                    if let Some((idx_part, val_part)) = fl.split_once(':') {
                        if let Ok(mode_idx) = idx_part.trim().parse::<usize>() {
                            if let Some(num_str) = val_part.split_whitespace().next() {
                                if let Ok(freq) = num_str.parse::<f64>() {
                                    freqs.push((mode_idx, freq));
                                }
                            }
                        }
                    }
                } else if !freqs.is_empty() && fl.is_empty() {
                    break;
                }
                i += 1;
            }
            continue;
        }

        // 4. IR Spectrum intensities (optional)
        if trimmed == "IR SPECTRUM" {
            i += 1;
            while i < lines.len() {
                let il = lines[i].trim();
                if il.starts_with("Mode") || il.starts_with("---") || il.is_empty() {
                    if !ir_intensities.is_empty() && il.is_empty() {
                        break;
                    }
                    i += 1;
                    continue;
                }
                if let Some((idx_part, rest)) = il.split_once(':') {
                    if let Ok(mode_idx) = idx_part.trim().parse::<usize>() {
                        let cols: Vec<&str> = rest.split_whitespace().collect();
                        // ORCA 5/6 IR table: freq, eps, Int (km/mol), T**2, ...
                        // Use col[2] if >= 3 columns, else col[1].
                        let int_val = cols
                            .get(2)
                            .and_then(|s| s.parse::<f64>().ok())
                            .or_else(|| cols.get(1).and_then(|s| s.parse::<f64>().ok()));
                        if let Some(v) = int_val {
                            ir_intensities.insert(mode_idx, v);
                        }
                    }
                } else if !ir_intensities.is_empty() {
                    break;
                }
                i += 1;
            }
            continue;
        }

        // 5. Normal modes displacement matrix
        if trimmed == "NORMAL MODES" {
            normal_mode_cols.clear();
            i += 1;
            // Skip header comments until first column index header row (e.g. `       0       1       2`)
            while i < lines.len() {
                let nl = lines[i].trim();
                if nl.is_empty() {
                    if !normal_mode_cols.is_empty() {
                        break;
                    }
                    i += 1;
                    continue;
                }
                if nl.starts_with("---")
                    || nl.starts_with("These modes")
                    || nl.starts_with("The")
                {
                    i += 1;
                    continue;
                }

                // Try parsing a block header: all tokens are integer mode indices.
                let tokens: Vec<&str> = nl.split_whitespace().collect();
                let header_indices: Option<Vec<usize>> = tokens
                    .iter()
                    .map(|t| t.parse::<usize>().ok())
                    .collect();

                if let Some(col_ids) = header_indices {
                    if !col_ids.is_empty() {
                        i += 1;
                        while i < lines.len() {
                            let row_line = lines[i].trim();
                            if row_line.is_empty() {
                                break;
                            }
                            let row_tokens: Vec<&str> = row_line.split_whitespace().collect();
                            if row_tokens.len() == col_ids.len() + 1
                                && row_tokens[0].parse::<usize>().is_ok()
                            {
                                for (k, &mode_id) in col_ids.iter().enumerate() {
                                    if let Ok(v) = row_tokens[k + 1].parse::<f32>() {
                                        normal_mode_cols.entry(mode_id).or_default().push(v);
                                    }
                                }
                                i += 1;
                            } else {
                                break;
                            }
                        }
                        continue;
                    }
                }

                if !normal_mode_cols.is_empty() {
                    break;
                }
                i += 1;
            }
            continue;
        }

        // 6. Mulliken / Loewdin atomic charges
        if trimmed == "MULLIKEN ATOMIC CHARGES" || trimmed == "LOEWDIN ATOMIC CHARGES" {
            let is_mulliken = trimmed.starts_with("MULLIKEN");
            let target = if is_mulliken {
                &mut mulliken_charges
            } else {
                &mut loewdin_charges
            };
            target.clear();
            i += 1;
            while i < lines.len() {
                let cl = lines[i].trim();
                if cl.starts_with("Sum of atomic") || cl.is_empty() && !target.is_empty() {
                    break;
                }
                if let Some((lhs, rhs)) = cl.split_once(':') {
                    let has_idx = lhs
                        .split_whitespace()
                        .next()
                        .and_then(|s| s.parse::<usize>().ok())
                        .is_some();
                    if has_idx {
                        if let Some(val) = rhs.split_whitespace().next().and_then(|s| s.parse::<f64>().ok()) {
                            target.push(val);
                        }
                    }
                }
                i += 1;
            }
            continue;
        }

        // 7. Mayer bond orders (`B( 0-C , 1-C ) : 1.0123`)
        if trimmed.starts_with("Mayer bond orders larger than") {
            mayer_bonds.clear();
            i += 1;
            while i < lines.len() {
                let ml = lines[i].trim();
                if ml.is_empty() || !ml.contains("B(") {
                    break;
                }
                for segment in ml.split("B(").skip(1) {
                    if let Some((pair_part, val_part)) = segment.split_once(':') {
                        let pair_clean = pair_part.trim_end_matches(|c: char| c == ')' || c.is_whitespace());
                        if let Some((a_part, b_part)) = pair_clean.split_once(',') {
                            let ia = a_part
                                .trim()
                                .split('-')
                                .next()
                                .and_then(|s| s.trim().parse::<usize>().ok());
                            let ib = b_part
                                .trim()
                                .split('-')
                                .next()
                                .and_then(|s| s.trim().parse::<usize>().ok());
                            let bo = val_part
                                .split_whitespace()
                                .next()
                                .and_then(|s| s.parse::<f64>().ok());
                            if let (Some(a), Some(b), Some(v)) = (ia, ib, bo) {
                                mayer_bonds.push((a, b, v));
                            }
                        }
                    }
                }
                i += 1;
            }
            continue;
        }

        // 8. Dipole moment (Debye)
        if trimmed.starts_with("Magnitude (Debye)") {
            if let Some((_, rhs)) = trimmed.split_once(':') {
                if let Some(v) = rhs.split_whitespace().next().and_then(|s| s.parse::<f64>().ok()) {
                    dipole_debye = Some(v);
                }
            }
            i += 1;
            continue;
        }

        // 9. Thermochemistry summary lines
        if trimmed.starts_with("Zero point energy") {
            thermo.zero_point_energy_eh = parse_eh_value(trimmed);
        } else if trimmed.starts_with("Total thermal energy") {
            thermo.thermal_energy_eh = parse_eh_value(trimmed);
        } else if trimmed.starts_with("Total Enthalpy") {
            thermo.enthalpy_eh = parse_eh_value(trimmed);
        } else if trimmed.starts_with("Final Gibbs free energy") {
            thermo.gibbs_free_energy_eh = parse_eh_value(trimmed);
        }

        // 10. TDDFT UV-Vis Absorption Spectrum (supports both ORCA 5 & ORCA 6 column layouts)
        if trimmed == "ABSORPTION SPECTRUM VIA TRANSITION ELECTRIC DIPOLE MOMENTS" {
            uv_vis_peaks.clear();
            i += 1;
            let mut in_table = false;
            while i < lines.len() {
                let ul = lines[i].trim();
                if ul.starts_with("---") {
                    in_table = true;
                    i += 1;
                    continue;
                }
                if in_table && ul.is_empty() {
                    if !uv_vis_peaks.is_empty() {
                        break;
                    }
                    i += 1;
                    continue;
                }
                if in_table {
                    let cols: Vec<&str> = ul.split_whitespace().collect();
                    // ORCA 6: `0-1A -> 1-1A   4.123  33254.2  300.7  0.1234 ...`
                    // ORCA 5: `1  33254.2  300.7  0.1234 ...`
                    if cols.len() >= 4 {
                        if let Ok(state_num) = cols[0].parse::<usize>() {
                            // ORCA 5 layout: state, cm-1, nm, fosc
                            if let (Ok(cm1), Ok(nm), Ok(fosc)) = (
                                cols[1].parse::<f64>(),
                                cols[2].parse::<f64>(),
                                cols[3].parse::<f64>(),
                            ) {
                                uv_vis_peaks.push(UvVisPeak {
                                    state: state_num,
                                    energy_ev: cm1 / 8065.544,
                                    wavelength_nm: nm,
                                    osc_strength: fosc,
                                });
                            }
                        } else if cols.len() >= 7 && cols[1] == "->" {
                            // ORCA 6 layout: `0-1A -> 1-1A  eV  cm-1  nm  fosc`
                            if let (Ok(ev), Ok(nm), Ok(fosc)) = (
                                cols[3].parse::<f64>(),
                                cols[5].parse::<f64>(),
                                cols[6].parse::<f64>(),
                            ) {
                                uv_vis_peaks.push(UvVisPeak {
                                    state: uv_vis_peaks.len() + 1,
                                    energy_ev: ev,
                                    wavelength_nm: nm,
                                    osc_strength: fosc,
                                });
                            }
                        }
                    }
                }
                i += 1;
            }
            continue;
        }

        i += 1;
    }

    if frames.is_empty() {
        return Err(IoError::Parse {
            line: 1,
            message: "未在 ORCA .out 文件中找到 CARTESIAN COORDINATES (ANGSTROEM) 块".into(),
        });
    }

    let n_atoms = frames.last().map(|f| f.structure.atom_count()).unwrap_or(0);
    let mut vibrations = Vec::new();
    let mut missing_displacements = false;

    for (mode_idx, freq) in freqs {
        // Skip translational/rotational zero modes (|freq| < 0.01 cm^-1)
        if freq.abs() < 0.01 {
            continue;
        }
        let displacements = if let Some(col) = normal_mode_cols.get(&mode_idx) {
            if col.len() >= n_atoms * 3 {
                (0..n_atoms)
                    .map(|a| Vec3::new(col[3 * a], col[3 * a + 1], col[3 * a + 2]))
                    .collect()
            } else {
                missing_displacements = true;
                Vec::new()
            }
        } else {
            missing_displacements = true;
            Vec::new()
        };

        vibrations.push(VibrationalMode {
            index: mode_idx,
            frequency_cm1: freq,
            ir_intensity: ir_intensities.get(&mode_idx).copied(),
            displacements,
        });
    }

    let mut missing_items = Vec::new();
    if !terminated_normally {
        missing_items.push("任务尚未正常结束（文件可能仍在写入或中途中断，已载入最后一个完整帧）".into());
    }
    if !vibrations.is_empty() && missing_displacements {
        missing_items.push("部分或全部频率缺少 NORMAL MODES 位移向量（可查看频率表，暂无法播放动画）".into());
    }
    if frames.iter().all(|f| f.energy_hartree.is_none()) {
        missing_items.push("未检测到 FINAL SINGLE POINT ENERGY 能量记录".into());
    }

    let has_thermo = thermo.zero_point_energy_eh.is_some()
        || thermo.thermal_energy_eh.is_some()
        || thermo.enthalpy_eh.is_some()
        || thermo.gibbs_free_energy_eh.is_some();

    Ok(OrcaResult {
        title: title.to_string(),
        terminated_normally,
        optimization_converged,
        frames,
        vibrations,
        uv_vis_peaks,
        mulliken_charges,
        loewdin_charges,
        mayer_bonds,
        dipole_debye,
        thermochemistry: if has_thermo { Some(thermo) } else { None },
        missing_items,
    })
}

fn parse_eh_value(line: &str) -> Option<f64> {
    // Handles `Final Gibbs free energy ... -158.123456 Eh`
    let tokens: Vec<&str> = line.split_whitespace().collect();
    for (idx, &t) in tokens.iter().enumerate() {
        if t.eq_ignore_ascii_case("Eh") && idx > 0 {
            if let Ok(v) = tokens[idx - 1].parse::<f64>() {
                return Some(v);
            }
        }
    }
    None
}

/// Parse an ORCA multi-frame trajectory XYZ file (e.g. `job_trj.xyz` or scan trajectory).
pub fn parse_orca_trj_xyz(input: &str, title: &str) -> Result<OrcaResult, IoError> {
    let lines: Vec<&str> = input.lines().collect();
    let mut frames = Vec::new();
    let mut i = 0;

    while i < lines.len() {
        let count_str = lines[i].trim();
        if count_str.is_empty() {
            i += 1;
            continue;
        }
        let n_atoms: usize = count_str.parse().map_err(|_| IoError::Parse {
            line: i + 1,
            message: format!("invalid atom count '{count_str}' in trajectory XYZ"),
        })?;
        if i + 1 + n_atoms >= lines.len() + 1 {
            // Incomplete trailing frame (e.g., file still being written) -> stop gracefully.
            break;
        }
        let comment = lines[i + 1].trim();
        let energy_hartree = extract_energy_from_comment(comment);

        let step = frames.len() + 1;
        let mut s = Structure::new(format!("{title} [frame {step}]"));
        let mut ok_frame = true;
        for a in 0..n_atoms {
            let parts: Vec<&str> = lines[i + 2 + a].split_whitespace().collect();
            if parts.len() < 4 {
                ok_frame = false;
                break;
            }
            let Some(el) = Element::from_symbol(parts[0]) else {
                ok_frame = false;
                break;
            };
            let (Ok(x), Ok(y), Ok(z)) = (
                parts[1].parse::<f32>(),
                parts[2].parse::<f32>(),
                parts[3].parse::<f32>(),
            ) else {
                ok_frame = false;
                break;
            };
            s.add_atom(Atom {
                id: AtomId(0),
                element: el,
                position: Vec3::new(x, y, z),
                name: el.symbol().to_string(),
                residue: None,
                alt_loc: None,
                occupancy: 1.0,
                temp_factor: 0.0,
                is_hetatm: false,
            });
        }
        if ok_frame && s.atom_count() == n_atoms {
            s.infer_covalent_bonds();
            frames.push(OrcaFrame {
                step,
                energy_hartree,
                structure: s,
            });
        }
        i += 2 + n_atoms;
    }

    if frames.is_empty() {
        return Err(IoError::Parse {
            line: 1,
            message: "未在轨迹文件中解析到任何完整构型帧".into(),
        });
    }

    Ok(OrcaResult {
        title: title.to_string(),
        terminated_normally: true,
        optimization_converged: false,
        frames,
        vibrations: Vec::new(),
        uv_vis_peaks: Vec::new(),
        mulliken_charges: Vec::new(),
        loewdin_charges: Vec::new(),
        mayer_bonds: Vec::new(),
        dipole_debye: None,
        thermochemistry: None,
        missing_items: Vec::new(),
    })
}

fn extract_energy_from_comment(comment: &str) -> Option<f64> {
    // Typical ORCA _trj.xyz comment: `Coordinates from ORCA-job butane E -158.123456789`
    let tokens: Vec<&str> = comment.split_whitespace().collect();
    for w in tokens.windows(2) {
        if w[0] == "E" || w[0] == "E=" || w[0].eq_ignore_ascii_case("energy") {
            if let Ok(v) = w[1].trim_start_matches('=').parse::<f64>() {
                return Some(v);
            }
        }
    }
    // Fallback: last float token if negative (Hartree energy)
    tokens
        .iter()
        .rev()
        .find_map(|t| t.parse::<f64>().ok().filter(|&v| v < -0.5))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_mini_orca_out_and_normal_modes() {
        let sample = "\
CARTESIAN COORDINATES (ANGSTROEM)
---------------------------------
  H     0.000000    0.000000    0.000000
  H     0.000000    0.000000    0.800000

FINAL SINGLE POINT ENERGY        -1.160000000000

CARTESIAN COORDINATES (ANGSTROEM)
---------------------------------
  H     0.000000    0.000000    0.000000
  H     0.000000    0.000000    0.740000

FINAL SINGLE POINT ENERGY        -1.175000000000
*** THE OPTIMIZATION HAS CONVERGED ***

VIBRATIONAL FREQUENCIES
-----------------------
   0:       0.00 cm**-1
   5:    4321.50 cm**-1

NORMAL MODES
------------
                  0          5
      0       0.000000   0.000000
      1       0.000000   0.000000
      2       0.000000  -0.707107
      3       0.000000   0.000000
      4       0.000000   0.000000
      5       0.000000   0.707107

****ORCA TERMINATED NORMALLY****
";
        let res = parse_orca_out(sample, "h2").unwrap();
        assert!(res.terminated_normally);
        assert!(res.optimization_converged);
        assert_eq!(res.frames.len(), 2);
        assert!((res.frames[0].energy_hartree.unwrap() + 1.16).abs() < 1e-9);
        assert!((res.frames[1].energy_hartree.unwrap() + 1.175).abs() < 1e-9);
        assert_eq!(res.vibrations.len(), 1);
        assert!((res.vibrations[0].frequency_cm1 - 4321.5).abs() < 1e-3);
        assert_eq!(res.vibrations[0].displacements.len(), 2);
        assert!((res.vibrations[0].displacements[1].z - 0.707107).abs() < 1e-5);
    }
}
