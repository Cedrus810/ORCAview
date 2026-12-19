use glam::Vec3;

use crate::io::IoError;
use crate::{Atom, AtomId, Element, Structure};

/// Parse a standard XYZ text payload into a `Structure` and infer covalent bonds.
pub fn parse_xyz(input: &str) -> Result<Structure, IoError> {
    let mut lines = input.lines().enumerate();
    let (_, count_line) = lines.next().ok_or_else(|| IoError::Parse {
        line: 1,
        message: "empty XYZ file".into(),
    })?;
    let expected_count: usize = count_line.trim().parse().map_err(|_| IoError::Parse {
        line: 1,
        message: format!("invalid atom count '{count_line}'"),
    })?;

    let title = lines
        .next()
        .map(|(_, s)| s.trim().to_string())
        .unwrap_or_default();

    let mut structure = Structure::new(title);
    for (idx, line) in lines.take(expected_count) {
        let parts: Vec<&str> = line.split_whitespace().collect();
        if parts.len() < 4 {
            return Err(IoError::Parse {
                line: idx + 1,
                message: "expected '<Element> <x> <y> <z>'".into(),
            });
        }
        let element =
            Element::from_symbol(parts[0]).ok_or_else(|| IoError::UnknownElement(parts[0].into()))?;
        let x: f32 = parts[1].parse().map_err(|_| IoError::Parse {
            line: idx + 1,
            message: "invalid x coordinate".into(),
        })?;
        let y: f32 = parts[2].parse().map_err(|_| IoError::Parse {
            line: idx + 1,
            message: "invalid y coordinate".into(),
        })?;
        let z: f32 = parts[3].parse().map_err(|_| IoError::Parse {
            line: idx + 1,
            message: "invalid z coordinate".into(),
        })?;

        structure.add_atom(Atom {
            id: AtomId(0),
            element,
            position: Vec3::new(x, y, z),
            name: element.symbol().to_string(),
            residue: None,
            alt_loc: None,
            occupancy: 1.0,
            temp_factor: 0.0,
            is_hetatm: false,
        });
    }

    structure.infer_covalent_bonds();
    Ok(structure)
}

pub fn write_xyz(structure: &Structure) -> String {
    let mut out = String::new();
    out.push_str(&format!("{}\n{}\n", structure.atom_count(), structure.title));
    for atom in structure.atoms() {
        out.push_str(&format!(
            "{:<2} {:>14.8} {:>14.8} {:>14.8}\n",
            atom.element.symbol(),
            atom.position.x,
            atom.position.y,
            atom.position.z
        ));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_xyz_roundtrip() {
        let xyz = "2\nH2\nH 0.0 0.0 0.0\nH 0.0 0.0 0.74\n";
        let s = parse_xyz(xyz).unwrap();
        assert_eq!(s.atom_count(), 2);
        assert_eq!(s.bonds.len(), 1);
        let serialized = write_xyz(&s);
        assert!(serialized.starts_with("2\nH2\n"));
    }
}
