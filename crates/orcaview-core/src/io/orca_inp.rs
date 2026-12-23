use std::path::Path;

use glam::Vec3;

use crate::io::{pdb::parse_pdb, xyz::parse_xyz, IoError};
use crate::{
    Atom, AtomId, CoordMode, DispersionModel, Element, GeomConstraint, OrcaGrid, OrcaJobSpec,
    OrcaSolvation, OrcaTaskType, QmmmPartition, ScanCoordinate, ScanTarget, Structure,
};

/// Result of importing an ORCA `.inp` file: structure, parsed `OrcaJobSpec`, optional QM/MM partition,
/// and any preserved custom blocks/keywords that are not mapped to structured UI fields.
#[derive(Debug, Clone)]
pub struct ParsedOrcaInput {
    pub structure: Structure,
    pub job: OrcaJobSpec,
    pub qmmm: QmmmPartition,
    pub notes: Vec<String>,
}

/// Parse an ORCA `.inp` file, resolving inline `* xyz` (or relative `* xyzfile` / `* pdbfile`
/// when `base_dir` is provided) and preserving unrecognized custom `%blocks` in `job.extra_blocks`.
pub fn parse_orca_inp(
    input: &str,
    title: &str,
    base_dir: Option<&Path>,
) -> Result<ParsedOrcaInput, IoError> {
    let mut job = OrcaJobSpec::default();
    job.job_name = title.to_string();
    job.nprocs = 1; // what ORCA does without `%pal` or a `PALn` keyword
    let mut qmmm = QmmmPartition::new();
    let mut notes = Vec::new();

    let mut simple_tokens: Vec<String> = Vec::new();
    let mut raw_extra_blocks: Vec<String> = Vec::new();
    let mut raw_constraints: Vec<Vec<String>> = Vec::new();
    let mut raw_scans: Vec<(char, Vec<usize>, f32, f32, u32)> = Vec::new();
    let mut raw_qm_indices: Vec<usize> = Vec::new();
    let mut raw_active_indices: Vec<usize> = Vec::new();
    let mut smd_enabled = false;
    let mut smd_solvent: Option<String> = None;

    let mut structure: Option<Structure> = None;
    let mut parsed_charge: i32 = 0;
    let mut parsed_mult: u32 = 1;

    let lines: Vec<&str> = input.lines().collect();
    let mut i = 0;
    while i < lines.len() {
        let raw = lines[i];
        let trimmed = strip_comment(raw).trim();
        if trimmed.is_empty() {
            i += 1;
            continue;
        }

        // 1. Simple input line (`! ...`)
        if let Some(rest) = trimmed.strip_prefix('!') {
            for tok in rest.split_whitespace() {
                simple_tokens.push(tok.to_string());
            }
            i += 1;
            continue;
        }

        // 2. Single-line `%maxcore N`
        if trimmed.to_ascii_lowercase().starts_with("%maxcore") {
            if let Some(val) = trimmed.split_whitespace().nth(1) {
                if let Ok(mb) = val.parse::<u32>() {
                    job.maxcore_mb = mb;
                }
            }
            i += 1;
            continue;
        }

        // 3. Single-line `%pal nprocs N end`
        if trimmed.to_ascii_lowercase().starts_with("%pal")
            && trimmed.to_ascii_lowercase().contains("end")
        {
            let toks: Vec<&str> = trimmed.split_whitespace().collect();
            for w in toks.windows(2) {
                if w[0].eq_ignore_ascii_case("nprocs") {
                    if let Ok(n) = w[1].parse::<u32>() {
                        job.nprocs = n.max(1);
                    }
                }
            }
            i += 1;
            continue;
        }

        // 4. Multi-line `%block ... end`
        if trimmed.starts_with('%') {
            let block_name = trimmed
                .split_whitespace()
                .next()
                .unwrap_or("")
                .to_ascii_lowercase();
            let mut block_lines = vec![raw.to_string()];
            let mut depth = 1i32;
            // Check if single-line block already ends on the same line
            if block_line_has_standalone_end(trimmed) {
                depth = 0;
            }
            i += 1;
            while i < lines.len() && depth > 0 {
                let bl = lines[i];
                let bt = strip_comment(bl).trim();
                let lower = bt.to_ascii_lowercase();
                if lower == "constraints" || lower == "scan" || lower.starts_with("new_step") {
                    depth += 1;
                }
                if block_line_has_standalone_end(&lower)
                    && !lower.contains('{')
                    && !lower.starts_with("qmatoms")
                    && !lower.starts_with("activeatoms")
                {
                    depth -= 1;
                }
                block_lines.push(bl.to_string());
                i += 1;
            }

            match block_name.as_str() {
                "%pal" => {
                    for bl in &block_lines {
                        let toks: Vec<&str> = strip_comment(bl).split_whitespace().collect();
                        for w in toks.windows(2) {
                            if w[0].eq_ignore_ascii_case("nprocs") {
                                if let Ok(n) = w[1].parse::<u32>() {
                                    job.nprocs = n.max(1);
                                }
                            }
                        }
                    }
                }
                "%cpcm" => {
                    for bl in &block_lines {
                        let toks: Vec<&str> = strip_comment(bl).split_whitespace().collect();
                        for w in toks.windows(2) {
                            if w[0].eq_ignore_ascii_case("smd") && w[1].eq_ignore_ascii_case("true")
                            {
                                smd_enabled = true;
                            } else if w[0].eq_ignore_ascii_case("smdsolvent") {
                                smd_solvent = Some(w[1].trim_matches('"').to_string());
                            }
                        }
                    }
                }
                "%geom" => {
                    let mut in_constraints = false;
                    let mut in_scan = false;
                    for bl in &block_lines {
                        let bt = strip_comment(bl).trim();
                        let low = bt.to_ascii_lowercase();
                        if low == "constraints" {
                            in_constraints = true;
                            in_scan = false;
                            continue;
                        }
                        if low == "scan" {
                            in_scan = true;
                            in_constraints = false;
                            continue;
                        }
                        if low == "end" {
                            in_constraints = false;
                            in_scan = false;
                            continue;
                        }
                        if in_constraints && bt.starts_with('{') {
                            let inner = bt.trim_matches(|c| c == '{' || c == '}').trim();
                            let toks: Vec<String> =
                                inner.split_whitespace().map(|s| s.to_string()).collect();
                            if !toks.is_empty() {
                                raw_constraints.push(toks);
                            }
                        } else if in_scan {
                            if let Some((lhs, rhs)) = bt.split_once('=') {
                                let ltoks: Vec<&str> = lhs.split_whitespace().collect();
                                let rtoks: Vec<&str> = rhs
                                    .split(|c: char| c == ',' || c.is_whitespace())
                                    .filter(|s| !s.is_empty())
                                    .collect();
                                if let Some(kind_ch) =
                                    ltoks.first().and_then(|s| s.chars().next())
                                {
                                    let idxs: Vec<usize> = ltoks[1..]
                                        .iter()
                                        .filter_map(|s| s.parse::<usize>().ok())
                                        .collect();
                                    if rtoks.len() >= 3 {
                                        if let (Ok(s), Ok(e), Ok(n)) = (
                                            rtoks[0].parse::<f32>(),
                                            rtoks[1].parse::<f32>(),
                                            rtoks[2].parse::<u32>(),
                                        ) {
                                            raw_scans.push((
                                                kind_ch.to_ascii_uppercase(),
                                                idxs,
                                                s,
                                                e,
                                                n,
                                            ));
                                        }
                                    }
                                }
                            }
                        } else if low.starts_with("calc_hess") && low.contains("true") {
                            job.ts_calc_hess = true;
                        } else if low.starts_with("recalc_hess") {
                            if let Some(v) = bt.split_whitespace().nth(1) {
                                if let Ok(n) = v.parse::<u32>() {
                                    job.ts_recalc_hess = n;
                                }
                            }
                        }
                    }
                }
                "%qmmm" => {
                    for bl in &block_lines {
                        let bt = strip_comment(bl).trim();
                        let low = bt.to_ascii_lowercase();
                        if low.starts_with("orcafffilename") {
                            if let Some(p) = bt.split_whitespace().nth(1) {
                                qmmm.orcaff_path = Some(p.trim_matches('"').to_string());
                            }
                        } else if low.starts_with("qmatoms") {
                            raw_qm_indices.extend(parse_brace_indices(bt));
                        } else if low.starts_with("activeatoms") {
                            raw_active_indices.extend(parse_brace_indices(bt));
                        }
                    }
                }
                "%neb" => {
                    for bl in &block_lines {
                        let bt = strip_comment(bl).trim();
                        let toks: Vec<&str> = bt.split_whitespace().collect();
                        if toks.len() >= 2 {
                            if toks[0].eq_ignore_ascii_case("neb_end_xyzfile") {
                                job.neb_end_xyz = toks[1].trim_matches('"').to_string();
                            } else if toks[0].eq_ignore_ascii_case("nimages") {
                                if let Ok(n) = toks[1].parse::<u32>() {
                                    job.neb_nimages = n;
                                }
                            }
                        }
                    }
                }
                _ => {
                    // Preserve any unrecognized custom %block verbatim!
                    raw_extra_blocks.push(block_lines.join("\n"));
                }
            }
            continue;
        }

        // 5. Coordinate block: `* xyz`, `* xyzfile`, `* pdbfile`
        if trimmed.starts_with('*') {
            let toks: Vec<&str> = trimmed.split_whitespace().collect();
            if toks.len() >= 4 {
                let kind = toks[1].to_ascii_lowercase();
                parsed_charge = toks[2].parse().unwrap_or(0);
                parsed_mult = toks[3].parse().unwrap_or(1);

                if kind == "xyz" {
                    job.coord_mode = CoordMode::InlineXyz;
                    let mut s = Structure::new(title);
                    s.charge = parsed_charge;
                    s.multiplicity = parsed_mult;
                    i += 1;
                    while i < lines.len() {
                        let cl = strip_comment(lines[i]).trim();
                        if cl.starts_with('*') {
                            i += 1;
                            break;
                        }
                        let cp: Vec<&str> = cl.split_whitespace().collect();
                        if cp.len() >= 4 {
                            if let (Some(el), Ok(x), Ok(y), Ok(z)) = (
                                Element::from_symbol(cp[0]),
                                cp[1].parse::<f32>(),
                                cp[2].parse::<f32>(),
                                cp[3].parse::<f32>(),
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
                    s.infer_covalent_bonds();
                    structure = Some(s);
                    continue;
                } else if kind == "xyzfile" && toks.len() >= 5 {
                    job.coord_mode = CoordMode::ExternalXyzFile;
                    let rel = toks[4].trim_matches('"');
                    if let Some(dir) = base_dir {
                        let full = dir.join(rel);
                        if let Ok(txt) = std::fs::read_to_string(&full) {
                            if let Ok(mut s) = parse_xyz(&txt) {
                                s.charge = parsed_charge;
                                s.multiplicity = parsed_mult;
                                structure = Some(s);
                            }
                        } else {
                            notes.push(format!("未找到外部 XYZ 文件: {rel}"));
                        }
                    }
                } else if kind == "pdbfile" && toks.len() >= 5 {
                    job.coord_mode = CoordMode::ExternalPdbFile;
                    let rel = toks[4].trim_matches('"');
                    job.external_pdb_name = rel.to_string();
                    if let Some(dir) = base_dir {
                        let full = dir.join(rel);
                        if let Ok(txt) = std::fs::read_to_string(&full) {
                            if let Ok(mut s) = parse_pdb(&txt, rel) {
                                s.charge = parsed_charge;
                                s.multiplicity = parsed_mult;
                                structure = Some(s);
                            }
                        } else {
                            notes.push(format!("未找到外部 PDB 文件: {rel}"));
                        }
                    }
                }
            }
            i += 1;
            continue;
        }

        i += 1;
    }

    // Interpret `!` simple keywords while preserving unrecognized ones in `extra_keywords`.
    let mut has_opt = false;
    let mut has_freq = false;
    let mut has_qmmm = false;
    let mut extra_kw: Vec<String> = Vec::new();
    let mut method_set = false;
    let mut basis_set = false;

    for tok in simple_tokens {
        let cores = tok.get(..3).filter(|t| t.eq_ignore_ascii_case("PAL"));
        if let Some(n) = cores.and_then(|_| tok[3..].parse::<u32>().ok()) {
            job.nprocs = n.max(1);
            continue;
        }
        let up = tok.to_ascii_uppercase();
        if up == "SP" {
            job.task = OrcaTaskType::SinglePoint;
        } else if up == "OPT" || up == "TIGHTOPT" || up == "VERYTIGHTOPT" {
            has_opt = true;
            if up != "OPT" {
                extra_kw.push(tok);
            }
        } else if up == "OPTTS" {
            job.task = OrcaTaskType::OptTs;
        } else if up == "FREQ" {
            has_freq = true;
        } else if up == "NUMFREQ" {
            has_freq = true;
            job.numerical_freq = true;
        } else if up == "GOAT" {
            job.task = OrcaTaskType::Goat;
        } else if up == "GOAT-EXPLORE" {
            job.task = OrcaTaskType::Goat;
            job.goat_explore = true;
        } else if up == "NEB-TS" || up == "ZOOM-NEB-TS" {
            job.task = OrcaTaskType::NebTs;
            job.neb_zoom = up == "ZOOM-NEB-TS";
        } else if up == "QMMM" {
            has_qmmm = true;
        } else if up == "TIGHTSCF" {
            job.tight_scf = true;
        } else if up == "D3BJ" {
            job.dispersion = DispersionModel::D3BJ;
        } else if up == "D4" {
            job.dispersion = DispersionModel::D4;
        } else if up == "DEFGRID1" {
            job.grid = OrcaGrid::DefGrid1;
        } else if up == "DEFGRID2" {
            job.grid = OrcaGrid::DefGrid2;
        } else if up == "DEFGRID3" {
            job.grid = OrcaGrid::DefGrid3;
        } else if up.starts_with("CPCM(") && up.ends_with(')') {
            let solv = tok[5..tok.len() - 1].to_string();
            job.solvation = if smd_enabled {
                OrcaSolvation::Smd {
                    solvent: smd_solvent.clone().unwrap_or(solv),
                }
            } else {
                OrcaSolvation::Cpcm { solvent: solv }
            };
        } else if !method_set
            && (OrcaJobSpec::COMPOSITE_METHODS
                .iter()
                .any(|m| m.eq_ignore_ascii_case(&tok))
                || OrcaJobSpec::STANDARD_METHODS
                    .iter()
                    .any(|m| m.eq_ignore_ascii_case(&tok)))
        {
            job.method = tok;
            method_set = true;
        } else if !basis_set
            && OrcaJobSpec::COMMON_BASIS_SETS
                .iter()
                .any(|b| b.eq_ignore_ascii_case(&tok))
        {
            job.basis = tok;
            basis_set = true;
        } else if matches!(up.as_str(), "RI" | "RIJCOSX" | "RI-JK" | "DEF2/J" | "DEF2/JK" | "AUTOAUX" | "NORI") {
            // handled by RI approximation selector
        } else {
            extra_kw.push(tok);
        }
    }

    if has_qmmm {
        job.task = if has_opt {
            OrcaTaskType::QmmmOpt
        } else {
            OrcaTaskType::QmmmSp
        };
    } else if !raw_scans.is_empty() {
        job.task = OrcaTaskType::RelaxedScan;
    } else if has_opt && has_freq {
        job.task = OrcaTaskType::OptFreq;
    } else if has_opt && job.task != OrcaTaskType::OptTs {
        job.task = OrcaTaskType::Opt;
    } else if has_freq && !has_opt {
        job.task = OrcaTaskType::Freq;
    }

    if smd_enabled && matches!(job.solvation, OrcaSolvation::None) {
        job.solvation = OrcaSolvation::Smd {
            solvent: smd_solvent.unwrap_or_else(|| "Water".into()),
        };
    }

    job.extra_keywords = extra_kw.join(" ");
    job.extra_blocks = raw_extra_blocks.join("\n\n");

    let s = structure.unwrap_or_else(|| {
        let mut empty = Structure::new(title);
        empty.charge = parsed_charge;
        empty.multiplicity = parsed_mult;
        empty
    });

    // Map 0-based indices to stable AtomIds for constraints, scans, and QM/MM.
    let id_at = |idx: usize| -> Option<AtomId> { s.atoms().get(idx).map(|a| a.id) };

    for toks in raw_constraints {
        if toks.len() >= 2 {
            let kind = toks[0].to_ascii_uppercase();
            let idxs: Vec<usize> = toks[1..]
                .iter()
                .filter_map(|t| t.parse::<usize>().ok())
                .collect();
            let c = match (kind.as_str(), idxs.as_slice()) {
                ("C", &[a]) => id_at(a).map(GeomConstraint::FreezeAtom),
                ("B", &[a, b]) => id_at(a)
                    .zip(id_at(b))
                    .map(|(a, b)| GeomConstraint::FreezeBond(a, b)),
                ("A", &[a, b, c]) => match (id_at(a), id_at(b), id_at(c)) {
                    (Some(a), Some(b), Some(c)) => Some(GeomConstraint::FreezeAngle(a, b, c)),
                    _ => None,
                },
                ("D", &[a, b, c, d]) => match (id_at(a), id_at(b), id_at(c), id_at(d)) {
                    (Some(a), Some(b), Some(c), Some(d)) => {
                        Some(GeomConstraint::FreezeDihedral(a, b, c, d))
                    }
                    _ => None,
                },
                _ => None,
            };
            if let Some(c) = c {
                job.constraints.push(c);
            }
        }
    }

    for (kind, idxs, start, end, num_points) in raw_scans {
        let target = match (kind, idxs.as_slice()) {
            ('B', &[a, b]) => id_at(a).zip(id_at(b)).map(|(a, b)| ScanTarget::Bond(a, b)),
            ('A', &[a, b, c]) => match (id_at(a), id_at(b), id_at(c)) {
                (Some(a), Some(b), Some(c)) => Some(ScanTarget::Angle(a, b, c)),
                _ => None,
            },
            ('D', &[a, b, c, d]) => match (id_at(a), id_at(b), id_at(c), id_at(d)) {
                (Some(a), Some(b), Some(c), Some(d)) => Some(ScanTarget::Dihedral(a, b, c, d)),
                _ => None,
            },
            _ => None,
        };
        if let Some(target) = target {
            job.scans.push(ScanCoordinate {
                target,
                start,
                end,
                num_points,
            });
        }
    }

    if has_qmmm {
        qmmm.qm_charge = parsed_charge;
        qmmm.qm_multiplicity = parsed_mult;
        for idx in raw_qm_indices {
            if let Some(id) = id_at(idx) {
                qmmm.qm_atoms.insert(id);
            }
        }
        for idx in raw_active_indices {
            if let Some(id) = id_at(idx) {
                qmmm.active_atoms.insert(id);
            }
        }
    }

    Ok(ParsedOrcaInput {
        structure: s,
        job,
        qmmm,
        notes,
    })
}

fn strip_comment(line: &str) -> &str {
    line.split('#').next().unwrap_or(line)
}

fn block_line_has_standalone_end(lower: &str) -> bool {
    lower
        .split_whitespace()
        .any(|t| t == "end" || t == "step_end")
}

/// Parse ORCA `{ 0 1 2 5:8 }` index lists (including `a:b` ranges).
fn parse_brace_indices(line: &str) -> Vec<usize> {
    let Some(start) = line.find('{') else {
        return Vec::new();
    };
    let Some(end) = line[start + 1..].find('}') else {
        return Vec::new();
    };
    let inner = &line[start + 1..start + 1 + end];
    let mut out = Vec::new();
    for tok in inner.split_whitespace() {
        if let Some((a, b)) = tok.split_once(':') {
            if let (Ok(ia), Ok(ib)) = (a.parse::<usize>(), b.parse::<usize>()) {
                for idx in ia..=ib {
                    out.push(idx);
                }
            }
        } else if let Ok(idx) = tok.parse::<usize>() {
            out.push(idx);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parallel_setting_follows_the_file() {
        let nprocs = |head: &str| {
            let text = format!("{head}\n* xyz 0 1\nH 0 0 0\nH 0 0 0.74\n*\n");
            parse_orca_inp(&text, "t", None).unwrap().job
        };
        assert_eq!(nprocs("! HF-3c").nprocs, 1);
        assert_eq!(nprocs("!hf-3c\n%pal\n    nprocs 6\nend").nprocs, 6);
        let job = nprocs("! HF-3c PAL4");
        assert_eq!(job.nprocs, 4);
        assert!(!job.extra_keywords.to_uppercase().contains("PAL4"));
    }

    #[test]
    fn test_roundtrip_orca_inp_preserves_custom_block_and_scan() {
        let inp = "\
! Opt r2SCAN-3c TightSCF CPCM(Water) SlowConv
%pal nprocs 8 end
%maxcore 2500
%scf
  MaxIter 300
end
%geom
  Constraints
    { C 0 C }
  end
  Scan
    B 0 1 = 0.740, 1.500, 9
  end
end
* xyz 0 1
  H 0.0 0.0 0.0
  H 0.0 0.0 0.74
*
";
        let parsed = parse_orca_inp(inp, "h2", None).unwrap();
        assert_eq!(parsed.structure.atom_count(), 2);
        assert_eq!(parsed.job.nprocs, 8);
        assert_eq!(parsed.job.maxcore_mb, 2500);
        assert_eq!(parsed.job.task, OrcaTaskType::RelaxedScan);
        assert_eq!(parsed.job.constraints.len(), 1);
        assert_eq!(parsed.job.scans.len(), 1);
        assert!(parsed.job.extra_keywords.contains("SlowConv"));
        assert!(parsed.job.extra_blocks.contains("MaxIter 300"));
    }
}
