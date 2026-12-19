use serde::{Deserialize, Serialize};

/// Basic chemical element metadata (atomic number, symbol, covalent radius in Å, CPK RGB).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Element(pub u8);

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

    pub fn from_symbol(sym: &str) -> Option<Self> {
        match sym.trim().to_ascii_uppercase().as_str() {
            "H" => Some(Self::H),
            "C" => Some(Self::C),
            "N" => Some(Self::N),
            "O" => Some(Self::O),
            "F" => Some(Self::F),
            "NA" => Some(Self::NA),
            "MG" => Some(Self::MG),
            "P" => Some(Self::P),
            "S" => Some(Self::S),
            "CL" => Some(Self::CL),
            "K" => Some(Self::K),
            "CA" => Some(Self::CA),
            "FE" => Some(Self::FE),
            "CU" => Some(Self::CU),
            "ZN" => Some(Self::ZN),
            "BR" => Some(Self::BR),
            "I" => Some(Self::I),
            _ => None,
        }
    }

    pub fn symbol(self) -> &'static str {
        match self.0 {
            1 => "H",
            6 => "C",
            7 => "N",
            8 => "O",
            9 => "F",
            11 => "Na",
            12 => "Mg",
            15 => "P",
            16 => "S",
            17 => "Cl",
            19 => "K",
            20 => "Ca",
            26 => "Fe",
            29 => "Cu",
            30 => "Zn",
            35 => "Br",
            53 => "I",
            _ => "X",
        }
    }

    /// Approximate single-bond covalent radius in Angstroms.
    pub fn covalent_radius(self) -> f32 {
        match self.0 {
            1 => 0.31,
            6 => 0.76,
            7 => 0.71,
            8 => 0.66,
            9 => 0.57,
            11 => 1.66,
            12 => 1.41,
            15 => 1.07,
            16 => 1.05,
            17 => 1.02,
            19 => 2.03,
            20 => 1.76,
            26 => 1.32,
            29 => 1.32,
            30 => 1.22,
            35 => 1.20,
            53 => 1.39,
            _ => 1.00,
        }
    }

    pub fn is_metal(self) -> bool {
        matches!(self.0, 11 | 12 | 19 | 20 | 26 | 29 | 30)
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
            _ => [0.80, 0.40, 0.80],  // fallback magenta
        }
    }
}
