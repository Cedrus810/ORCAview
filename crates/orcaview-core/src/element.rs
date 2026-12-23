use serde::{Deserialize, Serialize};

/// Basic chemical element metadata (atomic number, symbol, covalent radius in Å, CPK RGB).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Element(pub u8);

#[rustfmt::skip]
const SYMBOLS: [&str; 118] = [
    "H", "He",
    "Li", "Be", "B", "C", "N", "O", "F", "Ne",
    "Na", "Mg", "Al", "Si", "P", "S", "Cl", "Ar",
    "K", "Ca", "Sc", "Ti", "V", "Cr", "Mn", "Fe", "Co", "Ni", "Cu", "Zn", "Ga", "Ge", "As", "Se", "Br", "Kr",
    "Rb", "Sr", "Y", "Zr", "Nb", "Mo", "Tc", "Ru", "Rh", "Pd", "Ag", "Cd", "In", "Sn", "Sb", "Te", "I", "Xe",
    "Cs", "Ba",
    "La", "Ce", "Pr", "Nd", "Pm", "Sm", "Eu", "Gd", "Tb", "Dy", "Ho", "Er", "Tm", "Yb", "Lu",
    "Hf", "Ta", "W", "Re", "Os", "Ir", "Pt", "Au", "Hg", "Tl", "Pb", "Bi", "Po", "At", "Rn",
    "Fr", "Ra",
    "Ac", "Th", "Pa", "U", "Np", "Pu", "Am", "Cm", "Bk", "Cf", "Es", "Fm", "Md", "No", "Lr",
    "Rf", "Db", "Sg", "Bh", "Hs", "Mt", "Ds", "Rg", "Cn", "Nh", "Fl", "Mc", "Lv", "Ts", "Og",
];

/// Single-bond covalent radii of Cordero et al. 2008 in Å, H to Cm (low-spin Mn, Fe, Co).
#[rustfmt::skip]
const COVALENT_RADII: [f32; 96] = [
    0.31, 0.28,
    1.28, 0.96, 0.84, 0.76, 0.71, 0.66, 0.57, 0.58,
    1.66, 1.41, 1.21, 1.11, 1.07, 1.05, 1.02, 1.06,
    2.03, 1.76, 1.70, 1.60, 1.53, 1.39, 1.39, 1.32, 1.26, 1.24, 1.32, 1.22, 1.22, 1.20, 1.19, 1.20, 1.20, 1.16,
    2.20, 1.95, 1.90, 1.75, 1.64, 1.54, 1.47, 1.46, 1.42, 1.39, 1.45, 1.44, 1.42, 1.39, 1.39, 1.38, 1.39, 1.40,
    2.44, 2.15,
    2.07, 2.04, 2.03, 2.01, 1.99, 1.98, 1.98, 1.96, 1.94, 1.92, 1.92, 1.89, 1.90, 1.87, 1.87,
    1.75, 1.70, 1.62, 1.51, 1.44, 1.41, 1.36, 1.36, 1.32, 1.45, 1.46, 1.48, 1.40, 1.50, 1.50,
    2.60, 2.21,
    2.15, 2.06, 2.00, 1.96, 1.90, 1.87, 1.80, 1.69,
];

/// Jmol element colours, H to Mt.
#[rustfmt::skip]
const JMOL_COLORS: [u32; 109] = [
    0xFFFFFF, 0xD9FFFF,
    0xCC80FF, 0xC2FF00, 0xFFB5B5, 0x909090, 0x3050F8, 0xFF0D0D, 0x90E050, 0xB3E3F5,
    0xAB5CF2, 0x8AFF00, 0xBFA6A6, 0xF0C8A0, 0xFF8000, 0xFFFF30, 0x1FF01F, 0x80D1E3,
    0x8F40D4, 0x3DFF00, 0xE6E6E6, 0xBFC2C7, 0xA6A6AB, 0x8A99C7, 0x9C7AC7, 0xE06633, 0xF090A0, 0x50D050, 0xC88033,
    0x7D80B0, 0xC28F8F, 0x668F8F, 0xBD80E3, 0xFFA100, 0xA62929, 0x5CB8D1,
    0x702EB0, 0x00FF00, 0x94FFFF, 0x94E0E0, 0x73C2C9, 0x54B5B5, 0x3B9E9E, 0x248F8F, 0x0A7D8C, 0x006985, 0xC0C0C0,
    0xFFD98F, 0xA67573, 0x668080, 0x9E63B5, 0xD47A00, 0x940094, 0x429EB0,
    0x57178F, 0x00C900,
    0x70D4FF, 0xFFFFC7, 0xD9FFC7, 0xC7FFC7, 0xA3FFC7, 0x8FFFC7, 0x61FFC7, 0x45FFC7, 0x30FFC7, 0x1FFFC7, 0x00FF9C,
    0x00E675, 0x00D452, 0x00BF38, 0x00AB24,
    0x4DC2FF, 0x4DA6FF, 0x2194D6, 0x267DAB, 0x266696, 0x175487, 0xD0D0E0, 0xFFD123, 0xB8B8D0, 0xA6544D, 0x575961,
    0x9E4FB5, 0xAB5C00, 0x754F45, 0x428296,
    0x420066, 0x007D00,
    0x70ABFA, 0x00BAFF, 0x00A1FF, 0x008FFF, 0x0080FF, 0x006BFF, 0x545CF2, 0x785CE3, 0x8A4FE3, 0xA136D4, 0xB31FD4,
    0xB31FBA, 0xB30DA6, 0xBD0D87, 0xC70066,
    0xCC0059, 0xD1004F, 0xD90045, 0xE00038, 0xE6002E, 0xEB0026,
];

impl Element {
    pub const H: Self = Self(1);
    pub const C: Self = Self(6);
    pub const N: Self = Self(7);
    pub const O: Self = Self(8);
    pub const F: Self = Self(9);
    pub const NA: Self = Self(11);
    pub const MG: Self = Self(12);
    pub const P: Self = Self(15);
    pub const S: Self = Self(16);
    pub const CL: Self = Self(17);
    pub const K: Self = Self(19);
    pub const CA: Self = Self(20);
    pub const FE: Self = Self(26);
    pub const CU: Self = Self(29);
    pub const ZN: Self = Self(30);
    pub const BR: Self = Self(35);
    pub const I: Self = Self(53);

    /// All elements in order of atomic number.
    pub fn all() -> impl Iterator<Item = Self> {
        (1..=SYMBOLS.len() as u8).map(Self)
    }

    /// Case-insensitive; deuterium and tritium (`D`, `T`) are hydrogen.
    pub fn from_symbol(sym: &str) -> Option<Self> {
        let sym = sym.trim();
        if sym.eq_ignore_ascii_case("D") || sym.eq_ignore_ascii_case("T") {
            return Some(Self::H);
        }
        SYMBOLS
            .iter()
            .position(|known| known.eq_ignore_ascii_case(sym))
            .map(|index| Self(index as u8 + 1))
    }

    fn lookup<T: Copy>(self, table: &[T]) -> Option<T> {
        table.get((self.0 as usize).checked_sub(1)?).copied()
    }

    pub fn symbol(self) -> &'static str {
        self.lookup(&SYMBOLS).unwrap_or("X")
    }

    /// Approximate single-bond covalent radius in Angstroms.
    pub fn covalent_radius(self) -> f32 {
        match self.0 {
            // No published value beyond curium.
            97..=118 => COVALENT_RADII[95],
            _ => self.lookup(&COVALENT_RADII).unwrap_or(1.00),
        }
    }

    /// Elements that coordinate instead of forming ordinary covalent bonds, so no bonds are
    /// inferred for them: s, d and f block, Al, Ga, In, Tl, Pb and Bi. Ge and Sn are left out
    /// because their organic compounds have normal covalent bonds.
    pub fn is_metal(self) -> bool {
        matches!(self.0,
            3 | 4 | 11..=13 | 19..=31 | 37..=49 | 55..=83 | 87..=116)
    }

    /// `(row, column)` in the 18-column periodic table, both from 0. Lanthanides and actinides
    /// are in rows 7 and 8.
    pub fn table_position(self) -> (usize, usize) {
        let z = self.0 as usize;
        match z {
            0 | 1 => (0, 0),
            2 => (0, 17),
            3..=4 => (1, z - 3),
            5..=10 => (1, z + 7),
            11..=12 => (2, z - 11),
            13..=18 => (2, z - 1),
            19..=36 => (3, z - 19),
            37..=54 => (4, z - 37),
            55..=56 => (5, z - 55),
            57..=71 => (7, z - 55),
            72..=86 => (5, z - 69),
            87..=88 => (6, z - 87),
            89..=103 => (8, z - 87),
            _ => (6, z - 101),
        }
    }

    /// Standard CPK RGB color in linear-ish [0.0, 1.0].
    pub fn cpk_color(self) -> [f32; 3] {
        match self.0 {
            1 => [0.95, 0.95, 0.95],  // H: white
            6 => [0.30, 0.30, 0.30],  // C: dark grey
            7 => [0.19, 0.31, 0.97],  // N: blue
            8 => [0.95, 0.15, 0.15],  // O: red
            9 => [0.56, 0.88, 0.31],  // F: light green
            11 => [0.67, 0.36, 0.95], // Na: violet
            12 => [0.48, 0.92, 0.10], // Mg: PyMOL lime green
            15 => [1.00, 0.50, 0.00], // P: orange
            16 => [0.95, 0.85, 0.20], // S: yellow
            17 => [0.12, 0.94, 0.12], // Cl: green
            19 => [0.56, 0.25, 0.83], // K: purple
            20 => [0.24, 0.90, 0.12], // Ca: bright green
            26 => [0.88, 0.40, 0.20], // Fe: rust
            29 => [0.78, 0.50, 0.20], // Cu: copper
            30 => [0.49, 0.50, 0.69], // Zn: slate blue
            _ => match self.lookup(&JMOL_COLORS) {
                Some(rgb) => [16, 8, 0].map(|shift| ((rgb >> shift) & 0xFF) as f32 / 255.0),
                None => [0.80, 0.40, 0.80], // fallback magenta
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn symbols_round_trip_and_named_constants_match() {
        for el in Element::all() {
            assert_eq!(Element::from_symbol(&el.symbol().to_uppercase()), Some(el));
        }
        for (el, symbol) in [
            (Element::CL, "Cl"),
            (Element::ZN, "Zn"),
            (Element::BR, "Br"),
            (Element::I, "I"),
            (Element(46), "Pd"),
            (Element(78), "Pt"),
            (Element(92), "U"),
            (Element(118), "Og"),
        ] {
            assert_eq!(el.symbol(), symbol);
        }
        assert_eq!(Element::from_symbol("D"), Some(Element::H));
        assert_eq!(Element::from_symbol("X"), None);
        assert_eq!(Element(0).symbol(), "X");
    }

    #[test]
    fn periodic_table_cells_are_unique() {
        let cells: HashSet<_> = Element::all().map(Element::table_position).collect();
        assert_eq!(cells.len(), 118);
        assert!(cells.iter().all(|&(row, col)| row < 9 && col < 18));
        // Group 18 and group 10 line up.
        for z in [2, 10, 18, 36, 54, 86, 118] {
            assert_eq!(Element(z).table_position().1, 17, "Z = {z}");
        }
        for z in [28, 46, 78, 110] {
            assert_eq!(Element(z).table_position().1, 9, "Z = {z}");
        }
    }
}
