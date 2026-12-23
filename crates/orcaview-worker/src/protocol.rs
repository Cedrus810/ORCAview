use std::io::{Read, Write};

use orcaview_core::{BondOrder, QmmmInputFields, StructureVersion};
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Unique request ID for async background cancellation and correlation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct JobId(pub u64);

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BinaryMeta {
    pub dtype: String,     // e.g. "f32", "f64"
    pub shape: Vec<usize>, // e.g. [n_atoms, 3] or [nx, ny, nz]
    pub unit: String,      // e.g. "angstrom", "bohr", "hartree"
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CleanBond {
    pub a: usize,
    pub b: usize,
    pub order: BondOrder,
    /// Guessed from distances, so `order` carries no chemical information yet.
    pub inferred: bool,
    pub a_is_metal: bool,
}

/// There is no cancel message: the host cancels by closing the worker's stdin, which stops
/// the worker and every program it started (see `WorkerClient::cancel_all`).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum WorkerRequest {
    Ping {
        job_id: JobId,
    },
    /// Locate ORCA / xTB (configured paths first) and report package versions.
    DetectEnv {
        job_id: JobId,
        orca_path: Option<String>,
        xtb_path: Option<String>,
    },
    /// Generate a complete multiscale `.inp` via OPI.
    BuildOrcaInput {
        job_id: JobId,
        #[serde(flatten)]
        fields: QmmmInputFields,
    },
    /// Read atomic charges from the property file next to an ORCA `.out` (through OPI).
    ReadProperties {
        job_id: JobId,
        output_path: String,
        orca_path: String,
    },
    /// Compute one orbital from the `.gbw` next to an ORCA `.out`.
    PlotOrbital {
        job_id: JobId,
        output_path: String,
        orca_path: String,
        index: usize,
        beta: bool,
        resolution: u32,
    },
    /// RDKit / xTB candidate geometry clean; coordinates follow as f64 `[n, 3]` in Å.
    CleanGeometry {
        job_id: JobId,
        structure_version: StructureVersion,
        backend: String, // "rdkit" (MMFF94, else UFF) | "rdkit_uff" | "xtb"
        symbols: Vec<String>,
        bonds: Vec<CleanBond>,
        charge: i32,
        multiplicity: u32,
        /// Atoms that must not move (RDKit only).
        fixed: Vec<usize>,
        xtb_path: Option<String>,
    },
}

/// One kind of atomic charges, with spin populations if there are any.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChargeSet {
    pub name: String,
    pub charges: Vec<f64>,
    pub spins: Vec<f64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolInfo {
    pub path: String,
    pub version: String,
    /// Where the path came from, e.g. "PATH" or "设置".
    pub source: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RejectedTool {
    pub path: String,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EnvInfo {
    pub python_version: String,
    pub python_executable: String,
    pub platform: String,
    pub orca: Option<ToolInfo>,
    #[serde(default)]
    pub orca_rejected: Vec<RejectedTool>,
    pub xtb: Option<ToolInfo>,
    pub opi_version: Option<String>,
    pub opi_minimum_orca: Option<String>,
    pub rdkit_version: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum WorkerResponse {
    Pong {
        job_id: JobId,
        python_version: String,
        opi_version: Option<String>,
    },
    EnvInfo {
        job_id: JobId,
        #[serde(flatten)]
        env: EnvInfo,
    },
    OrcaInputReady {
        job_id: JobId,
        /// "opi" or "builtin_fallback" when OPI is not installed.
        backend: String,
        input_text: String,
    },
    GeometryCleaned {
        job_id: JobId,
        structure_version: StructureVersion,
        method: String,
        energy_before: Option<f64>,
        energy_after: Option<f64>,
        energy_unit: String,
        converged: bool,
        binary_coords: BinaryMeta,
    },
    PropertiesRead {
        job_id: JobId,
        charge_sets: Vec<ChargeSet>,
    },
    /// The binary part is the text of the cube file.
    OrbitalPlotted {
        job_id: JobId,
    },
    Error {
        job_id: JobId,
        message: String,
    },
}

impl WorkerResponse {
    pub fn job_id(&self) -> JobId {
        match self {
            Self::Pong { job_id, .. }
            | Self::EnvInfo { job_id, .. }
            | Self::OrcaInputReady { job_id, .. }
            | Self::GeometryCleaned { job_id, .. }
            | Self::PropertiesRead { job_id, .. }
            | Self::OrbitalPlotted { job_id }
            | Self::Error { job_id, .. } => *job_id,
        }
    }
}

/// Coordinates as the little-endian f64 triples used on the wire.
pub fn encode_coords(coords: impl IntoIterator<Item = [f64; 3]>) -> Vec<u8> {
    coords
        .into_iter()
        .flatten()
        .flat_map(f64::to_le_bytes)
        .collect()
}

/// Inverse of `encode_coords`; `None` when the payload does not match `meta`.
pub fn decode_coords(meta: &BinaryMeta, bytes: &[u8]) -> Option<Vec<[f64; 3]>> {
    let &[n, 3] = meta.shape.as_slice() else {
        return None;
    };
    if meta.dtype != "f64" || bytes.len() != n * 24 {
        return None;
    }
    let value = |chunk: &[u8]| f64::from_le_bytes(chunk.try_into().unwrap());
    Some(
        bytes
            .chunks_exact(24)
            .map(|row| [value(&row[..8]), value(&row[8..16]), value(&row[16..])])
            .collect(),
    )
}

#[derive(Debug, Error)]
pub enum WorkerError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("JSON serialization error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("无法启动 Python（{python}）: {source}")]
    Launch {
        python: String,
        source: std::io::Error,
    },
}

/// Wire framing over stdio:
/// `[u32_le header_len][u32_le binary_len][header_json_bytes][binary_payload_bytes]`
/// Logs are written exclusively to stderr so stdout remains strictly framed.
pub fn write_frame<W: Write, T: Serialize>(
    writer: &mut W,
    header: &T,
    binary: &[u8],
) -> Result<(), WorkerError> {
    let header_bytes = serde_json::to_vec(header)?;
    writer.write_all(&(header_bytes.len() as u32).to_le_bytes())?;
    writer.write_all(&(binary.len() as u32).to_le_bytes())?;
    writer.write_all(&header_bytes)?;
    if !binary.is_empty() {
        writer.write_all(binary)?;
    }
    writer.flush()?;
    Ok(())
}

pub fn read_frame<R: Read, T: for<'de> Deserialize<'de>>(
    reader: &mut R,
) -> Result<(T, Vec<u8>), WorkerError> {
    let mut len_buf = [0u8; 8];
    reader.read_exact(&mut len_buf)?;
    let header_len = u32::from_le_bytes(len_buf[0..4].try_into().unwrap()) as usize;
    let binary_len = u32::from_le_bytes(len_buf[4..8].try_into().unwrap()) as usize;

    let mut header_bytes = vec![0u8; header_len];
    reader.read_exact(&mut header_bytes)?;
    let mut binary_bytes = vec![0u8; binary_len];
    if binary_len > 0 {
        reader.read_exact(&mut binary_bytes)?;
    }

    let header = serde_json::from_slice(&header_bytes)?;
    Ok((header, binary_bytes))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn test_frame_roundtrip_in_memory() {
        let req = WorkerRequest::Ping { job_id: JobId(7) };
        let mut buf = Vec::new();
        write_frame(&mut buf, &req, &[10, 20, 30]).unwrap();

        let mut cursor = Cursor::new(buf);
        let (decoded, bin): (WorkerRequest, Vec<u8>) = read_frame(&mut cursor).unwrap();
        assert!(matches!(decoded, WorkerRequest::Ping { job_id: JobId(7) }));
        assert_eq!(bin, vec![10, 20, 30]);
    }
}
