use std::collections::BTreeMap;

use glam::Vec3;

use crate::io::IoError;
use crate::{Atom, AtomId, Element, ResidueKey, SecondaryStructure, Structure};

/// Minimal fixed-column PDB parser that preserves model, chain, resSeq, iCode,
/// altLoc, occupancy, and B-factor (tempFactor).
pub fn parse_pdb(input: &str, title: impl Into<String>) -> Result<Structure, IoError> {
    let mut structure = Structure::new(title);
    let mut current_model: u32 = 1;

    for (line_idx, line) in input.lines().enumerate() {
        if line.starts_with("MODEL") {
            if let Ok(m) = line[5..].trim().parse::<u32>() {
                current_model = m;
            }
            continue;
        }
        // Standard PDB HELIX record: initChainID (col 20), initSeqNum (22..25), endSeqNum (34..37).
        if line.starts_with("HELIX ") && line.len() >= 37 {
            let chain = slice_trim(line, 19, 20);
            if let (Ok(start), Ok(end)) = (
                slice_trim(line, 21, 25).parse::<i32>(),
                slice_trim(line, 33, 37).parse::<i32>(),
            ) {
                for r in start..=end {
                    structure
                        .secondary_structure
                        .insert((chain.to_string(), r), SecondaryStructure::Helix);
                }
            }
            continue;
        }
        // Standard PDB SHEET record: initChainID (col 22), initSeqNum (23..26), endSeqNum (34..37).
        if line.starts_with("SHEET ") && line.len() >= 37 {
            let chain = slice_trim(line, 21, 22);
            if let (Ok(start), Ok(end)) = (
                slice_trim(line, 22, 26).parse::<i32>(),
                slice_trim(line, 33, 37).parse::<i32>(),
            ) {
                for r in start..=end {
                    structure
                        .secondary_structure
                        .insert((chain.to_string(), r), SecondaryStructure::Sheet);
                }
            }
            continue;
        }
        let is_atom = line.starts_with("ATOM  ");
        let is_hetatm = line.starts_with("HETATM");
        if !is_atom && !is_hetatm {
            continue;
        }
        if line.len() < 54 {
            return Err(IoError::Parse {
                line: line_idx + 1,
                message: "ATOM/HETATM record shorter than 54 columns".into(),
            });
        }

        let name = slice_trim(line, 12, 16).to_string();
        let alt_loc = slice_char(line, 16);
        let res_name = slice_trim(line, 17, 20).to_string();
        let chain_id = slice_trim(line, 21, 22).to_string();
        let res_seq: i32 = slice_trim(line, 22, 26).parse().unwrap_or(0);
        let ins_code = slice_char(line, 26);

        let x = parse_f32(line, 30, 38, line_idx + 1)?;
        let y = parse_f32(line, 38, 46, line_idx + 1)?;
        let z = parse_f32(line, 46, 54, line_idx + 1)?;
        let occupancy = parse_f32_opt(line, 54, 60).unwrap_or(1.0);
        let temp_factor = parse_f32_opt(line, 60, 66).unwrap_or(0.0);

        let elem_str = slice_trim(line, 76, 78);
        let element = if !elem_str.is_empty() {
            Element::from_symbol(elem_str)
        } else {
            element_from_atom_name(&line[12..16], &res_name, is_hetatm)
        }
        .unwrap_or(Element::C);

        structure.add_atom(Atom {
            id: AtomId(0),
            element,
            position: Vec3::new(x, y, z),
            name,
            residue: Some(ResidueKey {
                model: current_model,
                chain_id,
                res_seq,
                ins_code,
                res_name,
            }),
            alt_loc,
            occupancy,
            temp_factor,
            is_hetatm,
        });
    }

    if structure.bonds.is_empty() && structure.atom_count() > 1 {
        structure.infer_covalent_bonds();
    }
    if structure.secondary_structure.is_empty() {
        assign_secondary_structure_from_ca(&mut structure);
    }

    Ok(structure)
}

/// Lightweight CA-geometry fallback for PDBs without HELIX/SHEET header records.
fn assign_secondary_structure_from_ca(structure: &mut Structure) {
    let mut chains: BTreeMap<String, Vec<(i32, Vec3)>> = BTreeMap::new();
    for atom in structure.atoms() {
        if !atom.is_hetatm && atom.name.eq_ignore_ascii_case("CA") {
            if let Some(res) = &atom.residue {
                chains
                    .entry(res.chain_id.clone())
                    .or_default()
                    .push((res.res_seq, atom.position));
            }
        }
    }

    for (chain, pts) in chains {
        if pts.len() < 4 {
            continue;
        }
        for i in 0..(pts.len() - 3) {
            let d13 = pts[i].1.distance(pts[i + 2].1);
            let d14 = pts[i].1.distance(pts[i + 3].1);
            if (4.5..=6.2).contains(&d13) && (4.5..=6.6).contains(&d14) {
                for &(r, _) in &pts[i..=i + 3] {
                    structure
                        .secondary_structure
                        .insert((chain.clone(), r), SecondaryStructure::Helix);
                }
            } else if d13 > 6.3 && d14 > 8.8 {
                for &(r, _) in &pts[i..=i + 3] {
                    structure
                        .secondary_structure
                        .entry((chain.clone(), r))
                        .or_insert(SecondaryStructure::Sheet);
                }
            }
        }
    }
}

/// Element of a record without an element column. Two-letter symbols start in column 13, so
/// ` CA ` is an alpha carbon and `CA  ` calcium. Names in ATOM records are often shifted left,
/// and protein and nucleic acid atoms there are all one-letter elements.
fn element_from_atom_name(raw: &str, res_name: &str, is_hetatm: bool) -> Option<Element> {
    let letters: String = raw.chars().filter(|c| c.is_ascii_alphabetic()).collect();
    if letters.eq_ignore_ascii_case(res_name) {
        // Single-atom ions such as ZN / ZN.
        if let Some(element) = Element::from_symbol(&letters) {
            return Some(element);
        }
    }
    // Four-character hydrogen names (`HG11`) also fill column 13.
    let long_hydrogen = raw.trim().len() == 4 && raw.starts_with(['H', 'h']);
    if is_hetatm && !long_hydrogen && raw.starts_with(|c: char| c.is_ascii_alphabetic()) {
        let symbol: String = raw.chars().take(2).collect();
        if let Some(element) = Element::from_symbol(&symbol) {
            return Some(element);
        }
    }
    Element::from_symbol(letters.get(..1)?)
}

fn slice_trim(s: &str, start: usize, end: usize) -> &str {
    if start >= s.len() {
        ""
    } else {
        s[start..end.min(s.len())].trim()
    }
}

/// Serialize a `Structure` to fixed-column PDB format, preserving chain IDs, residue numbers,
/// insertion codes, atom names, altLoc, occupancy, and B-factor.
pub fn write_pdb(structure: &Structure) -> String {
    let mut out = String::new();
    out.push_str(&format!("TITLE     {}\n", structure.title));
    for (idx, atom) in structure.atoms().iter().enumerate() {
        let serial = (idx + 1).min(99999);
        let record = if atom.is_hetatm { "HETATM" } else { "ATOM  " };
        let name_field = if atom.name.len() >= 4 {
            format!("{:<4}", &atom.name[..4])
        } else {
            format!(" {:<3}", atom.name)
        };
        let alt = atom.alt_loc.unwrap_or(' ');
        let (res_name, chain_char, res_seq, ins_code) = match &atom.residue {
            Some(r) => (
                r.res_name.as_str(),
                r.chain_id.chars().next().unwrap_or('A'),
                r.res_seq,
                r.ins_code.unwrap_or(' '),
            ),
            None => ("MOL", 'A', 1, ' '),
        };
        out.push_str(&format!(
            "{record}{serial:>5} {name_field}{alt}{res_name:>3} {chain_char}{res_seq:>4}{ins_code}   {:>8.3}{:>8.3}{:>8.3}{:>6.2}{:>6.2}          {:>2}\n",
            atom.position.x,
            atom.position.y,
            atom.position.z,
            atom.occupancy,
            atom.temp_factor,
            atom.element.symbol()
        ));
    }
    out.push_str("END\n");
    out
}

fn slice_char(s: &str, idx: usize) -> Option<char> {
    s.as_bytes()
        .get(idx)
        .map(|&b| b as char)
        .filter(|&c| c != ' ')
}

fn parse_f32(s: &str, start: usize, end: usize, line: usize) -> Result<f32, IoError> {
    slice_trim(s, start, end)
        .parse::<f32>()
        .map_err(|_| IoError::Parse {
            line,
            message: format!("invalid float in columns {}..{}", start + 1, end),
        })
}

fn parse_f32_opt(s: &str, start: usize, end: usize) -> Option<f32> {
    slice_trim(s, start, end).parse::<f32>().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn element_is_inferred_from_name_columns() {
        for (raw, res, hetatm, symbol) in [
            (" CA ", "ALA", false, "C"),
            ("CA  ", "ALA", false, "C"),
            ("CA  ", " CA", true, "Ca"),
            (" CD1", "LEU", false, "C"),
            (" NE2", "HIS", false, "N"),
            ("HG11", "VAL", false, "H"),
            ("HO2'", "LIG", true, "H"),
            ("1HB ", "ALA", false, "H"),
            ("FE  ", "HEM", true, "Fe"),
            ("CL1 ", "LIG", true, "Cl"),
            ("PD  ", "LIG", true, "Pd"),
            (" C1 ", "LIG", true, "C"),
            ("ZN  ", "ZN", false, "Zn"),
        ] {
            let element = element_from_atom_name(raw, res.trim(), hetatm);
            assert_eq!(element.map(Element::symbol), Some(symbol), "{raw:?} {res}");
        }
    }

    #[test]
    fn test_parse_mini_pocket_preserves_chains_and_bfactor() {
        let pdb = include_str!("../../../../samples/mini_pocket.pdb");
        let s = parse_pdb(pdb, "mini_pocket").unwrap();
        assert_eq!(s.atom_count(), 9);

        // Chain A res 57 (HIS) vs Chain B res 57 (ASP) must stay distinct.
        let his_ca = &s.atoms()[0];
        let asp_ca = &s.atoms()[3];
        assert_eq!(his_ca.residue.as_ref().unwrap().chain_id, "A");
        assert_eq!(his_ca.residue.as_ref().unwrap().res_seq, 57);
        assert_eq!(asp_ca.residue.as_ref().unwrap().chain_id, "B");
        assert_eq!(asp_ca.residue.as_ref().unwrap().res_seq, 57);

        // Zn and water HETATM + B-factor preserved.
        let zn = &s.atoms()[5];
        assert!(zn.is_hetatm);
        assert_eq!(zn.element, Element::ZN);
        assert!((zn.temp_factor - 1.0).abs() < 1e-4);

        let hoh = &s.atoms()[8];
        assert!((hoh.temp_factor - 0.0).abs() < 1e-4);
    }
}
