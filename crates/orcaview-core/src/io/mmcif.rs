use std::collections::HashMap;

use glam::Vec3;

use crate::io::IoError;
use crate::{Atom, AtomId, Element, ResidueKey, SecondaryStructure, Structure};

/// Parse a standard RCSB mmCIF (`.cif`) file, extracting:
/// - `_atom_site` (ATOM/HETATM, chain, resSeq, iCode, altLoc, occupancy, B-factor)
/// - `_struct_conf` (helices)
/// - `_struct_sheet_range` (beta-sheets)
pub fn parse_mmcif(input: &str, title: impl Into<String>) -> Result<Structure, IoError> {
    let mut structure = Structure::new(title);
    let lines: Vec<&str> = input.lines().collect();
    let mut i = 0;

    while i < lines.len() {
        let trimmed = lines[i].trim();
        if trimmed != "loop_" {
            i += 1;
            continue;
        }
        i += 1;

        // Collect column headers for this loop_ block.
        let mut columns: Vec<&str> = Vec::new();
        while i < lines.len() {
            let h = lines[i].trim();
            if h.starts_with('_') {
                columns.push(h);
                i += 1;
            } else {
                break;
            }
        }
        if columns.is_empty() {
            continue;
        }

        let is_atom_site = columns[0].starts_with("_atom_site.");
        let is_struct_conf = columns[0].starts_with("_struct_conf.");
        let is_sheet_range = columns[0].starts_with("_struct_sheet_range.");

        if !is_atom_site && !is_struct_conf && !is_sheet_range {
            // Fast-skip unrelated loop_ blocks.
            while i < lines.len() {
                let l = lines[i].trim();
                if l.is_empty() || l.starts_with('#') || l == "loop_" || l.starts_with('_') {
                    break;
                }
                i += 1;
            }
            continue;
        }

        let col_idx: HashMap<&str, usize> = columns
            .iter()
            .enumerate()
            .map(|(idx, &name)| (name, idx))
            .collect();

        // Parse rows of this loop_ block.
        let mut row_tokens: Vec<String> = Vec::with_capacity(columns.len());
        while i < lines.len() {
            let raw = lines[i];
            let l = raw.trim();
            if l.is_empty() || l.starts_with('#') || l == "loop_" || l.starts_with('_') {
                break;
            }
            if l.starts_with(';') {
                // Multi-line text field: skip until closing ';' line.
                i += 1;
                while i < lines.len() && !lines[i].starts_with(';') {
                    i += 1;
                }
                row_tokens.push(String::new());
                i += 1;
            } else {
                tokenize_cif_line(l, &mut row_tokens);
                i += 1;
            }

            if row_tokens.len() >= columns.len() {
                if is_atom_site {
                    parse_atom_site_row(&row_tokens, &col_idx, &mut structure);
                } else if is_struct_conf {
                    parse_struct_conf_row(&row_tokens, &col_idx, &mut structure);
                } else if is_sheet_range {
                    parse_sheet_range_row(&row_tokens, &col_idx, &mut structure);
                }
                row_tokens.clear();
            }
        }
    }

    if structure.atom_count() == 0 {
        return Err(IoError::Parse {
            line: 1,
            message: "no _atom_site records found in mmCIF".into(),
        });
    }

    structure.infer_covalent_bonds();
    Ok(structure)
}

fn tokenize_cif_line(line: &str, out: &mut Vec<String>) {
    let bytes = line.as_bytes();
    let mut idx = 0;
    while idx < bytes.len() {
        while idx < bytes.len() && bytes[idx].is_ascii_whitespace() {
            idx += 1;
        }
        if idx >= bytes.len() {
            break;
        }
        let quote = bytes[idx];
        if quote == b'\'' || quote == b'"' {
            idx += 1;
            let start = idx;
            while idx < bytes.len()
                && !(bytes[idx] == quote
                    && (idx + 1 >= bytes.len() || bytes[idx + 1].is_ascii_whitespace()))
            {
                idx += 1;
            }
            out.push(line[start..idx].to_string());
            if idx < bytes.len() {
                idx += 1;
            }
        } else {
            let start = idx;
            while idx < bytes.len() && !bytes[idx].is_ascii_whitespace() {
                idx += 1;
            }
            out.push(line[start..idx].to_string());
        }
    }
}

fn get_col<'a>(row: &'a [String], cols: &HashMap<&str, usize>, key: &str) -> Option<&'a str> {
    cols.get(key)
        .and_then(|&i| row.get(i))
        .map(|s| s.as_str())
        .filter(|&s| s != "." && s != "?")
}

fn parse_atom_site_row(row: &[String], cols: &HashMap<&str, usize>, structure: &mut Structure) {
    let x = get_col(row, cols, "_atom_site.Cartn_x").and_then(|s| s.parse::<f32>().ok());
    let y = get_col(row, cols, "_atom_site.Cartn_y").and_then(|s| s.parse::<f32>().ok());
    let z = get_col(row, cols, "_atom_site.Cartn_z").and_then(|s| s.parse::<f32>().ok());
    let (Some(x), Some(y), Some(z)) = (x, y, z) else {
        return;
    };

    let group_pdb = get_col(row, cols, "_atom_site.group_PDB").unwrap_or("ATOM");
    let is_hetatm = group_pdb.eq_ignore_ascii_case("HETATM");

    let elem_sym = get_col(row, cols, "_atom_site.type_symbol").unwrap_or("C");
    let element = Element::from_symbol(elem_sym).unwrap_or(Element::C);

    let name = get_col(row, cols, "_atom_site.auth_atom_id")
        .or_else(|| get_col(row, cols, "_atom_site.label_atom_id"))
        .unwrap_or(elem_sym)
        .to_string();

    let alt_loc = get_col(row, cols, "_atom_site.label_alt_id").and_then(|s| s.chars().next());

    let res_name = get_col(row, cols, "_atom_site.auth_comp_id")
        .or_else(|| get_col(row, cols, "_atom_site.label_comp_id"))
        .unwrap_or("UNK")
        .to_string();

    let chain_id = get_col(row, cols, "_atom_site.auth_asym_id")
        .or_else(|| get_col(row, cols, "_atom_site.label_asym_id"))
        .unwrap_or("A")
        .to_string();

    let res_seq = get_col(row, cols, "_atom_site.auth_seq_id")
        .or_else(|| get_col(row, cols, "_atom_site.label_seq_id"))
        .and_then(|s| s.parse::<i32>().ok())
        .unwrap_or(0);

    let ins_code =
        get_col(row, cols, "_atom_site.pdbx_PDB_ins_code").and_then(|s| s.chars().next());

    let model = get_col(row, cols, "_atom_site.pdbx_PDB_model_num")
        .and_then(|s| s.parse::<u32>().ok())
        .unwrap_or(1);

    let occupancy = get_col(row, cols, "_atom_site.occupancy")
        .and_then(|s| s.parse::<f32>().ok())
        .unwrap_or(1.0);

    let temp_factor = get_col(row, cols, "_atom_site.B_iso_or_equiv")
        .and_then(|s| s.parse::<f32>().ok())
        .unwrap_or(0.0);

    structure.add_atom(Atom {
        id: AtomId(0),
        element,
        position: Vec3::new(x, y, z),
        name,
        residue: Some(ResidueKey {
            model,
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

fn parse_struct_conf_row(row: &[String], cols: &HashMap<&str, usize>, structure: &mut Structure) {
    let conf_type = get_col(row, cols, "_struct_conf.conf_type_id").unwrap_or("");
    if !conf_type.to_ascii_uppercase().starts_with("HELX") {
        return;
    }
    let chain = get_col(row, cols, "_struct_conf.beg_auth_asym_id")
        .or_else(|| get_col(row, cols, "_struct_conf.beg_label_asym_id"))
        .unwrap_or("A");
    let start = get_col(row, cols, "_struct_conf.beg_auth_seq_id")
        .or_else(|| get_col(row, cols, "_struct_conf.beg_label_seq_id"))
        .and_then(|s| s.parse::<i32>().ok());
    let end = get_col(row, cols, "_struct_conf.end_auth_seq_id")
        .or_else(|| get_col(row, cols, "_struct_conf.end_label_seq_id"))
        .and_then(|s| s.parse::<i32>().ok());

    if let (Some(s), Some(e)) = (start, end) {
        for r in s..=e {
            structure
                .secondary_structure
                .insert((chain.to_string(), r), SecondaryStructure::Helix);
        }
    }
}

fn parse_sheet_range_row(row: &[String], cols: &HashMap<&str, usize>, structure: &mut Structure) {
    let chain = get_col(row, cols, "_struct_sheet_range.beg_auth_asym_id")
        .or_else(|| get_col(row, cols, "_struct_sheet_range.beg_label_asym_id"))
        .unwrap_or("A");
    let start = get_col(row, cols, "_struct_sheet_range.beg_auth_seq_id")
        .or_else(|| get_col(row, cols, "_struct_sheet_range.beg_label_seq_id"))
        .and_then(|s| s.parse::<i32>().ok());
    let end = get_col(row, cols, "_struct_sheet_range.end_auth_seq_id")
        .or_else(|| get_col(row, cols, "_struct_sheet_range.end_label_seq_id"))
        .and_then(|s| s.parse::<i32>().ok());

    if let (Some(s), Some(e)) = (start, end) {
        for r in s..=e {
            structure
                .secondary_structure
                .insert((chain.to_string(), r), SecondaryStructure::Sheet);
        }
    }
}
