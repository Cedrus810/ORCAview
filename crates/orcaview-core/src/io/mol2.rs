use std::collections::HashMap;

use glam::Vec3;

use crate::io::IoError;
use crate::{Atom, AtomId, Bond, BondOrder, BondSource, Element, ResidueKey, Structure};

/// Parse a Tripos MOL2 file (`@<TRIPOS>MOLECULE`, `@<TRIPOS>ATOM`, `@<TRIPOS>BOND`).
/// Preserves explicit bond orders (`1`, `2`, `3`, `ar`, `am`) and substructure/residue info.
pub fn parse_mol2(input: &str) -> Result<Structure, IoError> {
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Section {
        None,
        Molecule,
        Atom,
        Bond,
    }

    let mut section = Section::None;
    let mut mol_line_idx = 0usize;
    let mut structure = Structure::new("MOL2");
    let mut id_by_mol2_index: HashMap<usize, AtomId> = HashMap::new();

    for (line_idx, raw_line) in input.lines().enumerate() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line.starts_with("@<TRIPOS>") {
            section = match line {
                "@<TRIPOS>MOLECULE" => {
                    mol_line_idx = 0;
                    Section::Molecule
                }
                "@<TRIPOS>ATOM" => Section::Atom,
                "@<TRIPOS>BOND" => Section::Bond,
                _ => Section::None,
            };
            continue;
        }

        match section {
            Section::Molecule => {
                if mol_line_idx == 0 && !line.is_empty() {
                    structure.title = line.to_string();
                }
                mol_line_idx += 1;
            }
            Section::Atom => {
                let parts: Vec<&str> = line.split_whitespace().collect();
                if parts.len() < 6 {
                    return Err(IoError::Parse {
                        line: line_idx + 1,
                        message: "MOL2 ATOM line requires at least 6 columns".into(),
                    });
                }
                let mol2_id: usize = parts[0].parse().map_err(|_| IoError::Parse {
                    line: line_idx + 1,
                    message: "invalid MOL2 atom id".into(),
                })?;
                let atom_name = parts[1].to_string();
                let x: f32 = parts[2].parse().map_err(|_| IoError::Parse {
                    line: line_idx + 1,
                    message: "invalid x coordinate".into(),
                })?;
                let y: f32 = parts[3].parse().map_err(|_| IoError::Parse {
                    line: line_idx + 1,
                    message: "invalid y coordinate".into(),
                })?;
                let z: f32 = parts[4].parse().map_err(|_| IoError::Parse {
                    line: line_idx + 1,
                    message: "invalid z coordinate".into(),
                })?;

                // SYBYL atom type like "C.ar", "O.2", "N.am", "Cl", "Zn"
                let atom_type = parts[5];
                let elem_sym = atom_type.split('.').next().unwrap_or(atom_type);
                let element = Element::from_symbol(elem_sym).unwrap_or(Element::C);

                let residue = if parts.len() >= 8 {
                    let res_seq = parts[6].parse::<i32>().unwrap_or(1);
                    let res_name = parts[7].to_string();
                    Some(ResidueKey {
                        model: 1,
                        chain_id: "A".into(),
                        res_seq,
                        ins_code: None,
                        res_name,
                    })
                } else {
                    None
                };

                let partial_charge = parts.get(8).and_then(|s| s.parse::<f32>().ok()).unwrap_or(0.0);

                let id = structure.add_atom(Atom {
                    id: AtomId(0),
                    element,
                    position: Vec3::new(x, y, z),
                    name: atom_name,
                    residue,
                    alt_loc: None,
                    occupancy: 1.0,
                    temp_factor: partial_charge,
                    is_hetatm: true,
                });
                id_by_mol2_index.insert(mol2_id, id);
            }
            Section::Bond => {
                let parts: Vec<&str> = line.split_whitespace().collect();
                if parts.len() < 4 {
                    continue;
                }
                let origin: usize = parts[1].parse().map_err(|_| IoError::Parse {
                    line: line_idx + 1,
                    message: "invalid MOL2 bond origin".into(),
                })?;
                let target: usize = parts[2].parse().map_err(|_| IoError::Parse {
                    line: line_idx + 1,
                    message: "invalid MOL2 bond target".into(),
                })?;
                let order = match parts[3].to_ascii_lowercase().as_str() {
                    "1" => BondOrder::Single,
                    "2" => BondOrder::Double,
                    "3" => BondOrder::Triple,
                    "ar" | "am" => BondOrder::Aromatic,
                    _ => BondOrder::Single,
                };
                if let (Some(&a), Some(&b)) =
                    (id_by_mol2_index.get(&origin), id_by_mol2_index.get(&target))
                {
                    structure.bonds.push(Bond {
                        a,
                        b,
                        order,
                        source: BondSource::UserConfirmed,
                    });
                }
            }
            Section::None => {}
        }
    }

    if structure.bonds.is_empty() && structure.atom_count() > 1 {
        structure.infer_covalent_bonds();
    }
    Ok(structure)
}

/// Serialize a `Structure` to Tripos MOL2 format, preserving explicit bond orders.
pub fn write_mol2(structure: &Structure) -> String {
    let mut out = String::new();
    let title = if structure.title.trim().is_empty() {
        "ORCAview_Molecule"
    } else {
        structure.title.trim()
    };
    out.push_str("@<TRIPOS>MOLECULE\n");
    out.push_str(&format!("{title}\n"));
    out.push_str(&format!(
        " {} {} 0 0 0\n",
        structure.atom_count(),
        structure.bonds.len()
    ));
    out.push_str("SMALL\nUSER_CHARGES\n\n");

    out.push_str("@<TRIPOS>ATOM\n");
    for (idx, atom) in structure.atoms().iter().enumerate() {
        let (res_seq, res_name) = match &atom.residue {
            Some(r) => (r.res_seq, r.res_name.as_str()),
            None => (1, "MOL"),
        };
        let atom_name = if atom.name.trim().is_empty() {
            format!("{}{}", atom.element.symbol(), idx + 1)
        } else {
            atom.name.trim().to_string()
        };
        out.push_str(&format!(
            "{:>7} {:<8} {:>10.4} {:>10.4} {:>10.4} {:<6} {:>4} {:<6} {:>8.4}\n",
            idx + 1,
            atom_name,
            atom.position.x,
            atom.position.y,
            atom.position.z,
            atom.element.symbol(),
            res_seq,
            res_name,
            atom.temp_factor
        ));
    }

    out.push_str("@<TRIPOS>BOND\n");
    for (b_idx, bond) in structure.bonds.iter().enumerate() {
        let (Some(ia), Some(ib)) = (structure.orca_index(bond.a), structure.orca_index(bond.b))
        else {
            continue;
        };
        let order_str = match bond.order {
            BondOrder::Single => "1",
            BondOrder::Double => "2",
            BondOrder::Triple => "3",
            BondOrder::Aromatic => "ar",
            BondOrder::Coordination => "nc",
        };
        out.push_str(&format!(
            "{:>6} {:>5} {:>5} {}\n",
            b_idx + 1,
            ia + 1,
            ib + 1,
            order_str
        ));
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_mol2_benzene_fragment() {
        let mol2 = r#"
@<TRIPOS>MOLECULE
formaldehyde
 4 3 0 0 0
SMALL
GASTEIGER

@<TRIPOS>ATOM
  1 C1   0.0000  0.0000  0.0000 C.2   1 LIG  0.2500
  2 O1   1.2100  0.0000  0.0000 O.2   1 LIG -0.3500
  3 H1  -0.5800  0.9400  0.0000 H     1 LIG  0.0500
  4 H2  -0.5800 -0.9400  0.0000 H     1 LIG  0.0500
@<TRIPOS>BOND
  1  1  2  2
  2  1  3  1
  3  1  4  1
"#;
        let s = parse_mol2(mol2).unwrap();
        assert_eq!(s.title, "formaldehyde");
        assert_eq!(s.atom_count(), 4);
        assert_eq!(s.bonds.len(), 3);
        assert_eq!(s.bonds[0].order, BondOrder::Double);
        assert_eq!(s.atoms()[1].element, Element::O);
    }
}
