use std::io::{Read, Write};

use orcaview_core::StructureVersion;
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
#[serde(tag = "op", rename_all = "snake_case")]
pub enum WorkerRequest {
    Ping {
        job_id: JobId,
    },
    Cancel {
        job_id: JobId,
    },
    /// Generate ORCA `.inp` preview/export via OPI (including `%qmmm` when partition is set).
    BuildOrcaInput {
        job_id: JobId,
        structure_version: StructureVersion,
        method: String,
        basis: String,
        charge: i32,
        multiplicity: u32,
        qm_indices: Vec<usize>,
        active_indices: Vec<usize>,
        orcaff_filename: Option<String>,
    },
    /// Read ORCA `.out` or property JSON directory on demand (local or over SSH tunnel).
    ParseOrcaResult {
        job_id: JobId,
        path: String,
    },
    /// Optional RDKit / xTB candidate geometry clean (never auto-overwrites if structure changed).
    CleanGeometry {
        job_id: JobId,
        structure_version: StructureVersion,
        backend: String, // "rdkit_mmff" | "xtb"
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum WorkerResponse {
    Pong {
        job_id: JobId,
        python_version: String,
        opi_version: Option<String>,
    },
    OrcaInputReady {
        job_id: JobId,
        structure_version: StructureVersion,
        input_text: String,
    },
    ResultSummary {
        job_id: JobId,
        energies_hartree: Vec<f64>,
        is_complete: bool,
        missing_items: Vec<String>,
        binary_coords: Option<BinaryMeta>,
    },
    Error {
        job_id: JobId,
        message: String,
    },
}

#[derive(Debug, Error)]
pub enum WorkerError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("JSON serialization error: {0}")]
    Json(#[from] serde_json::Error),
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
