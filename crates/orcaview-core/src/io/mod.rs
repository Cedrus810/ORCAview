pub mod cube;
pub mod mmcif;
pub mod mol2;
pub mod orca_inp;
pub mod orca_out;
pub mod pdb;
pub mod xyz;

use thiserror::Error;

#[derive(Debug, Error)]
pub enum IoError {
    #[error("invalid format at line {line}: {message}")]
    Parse { line: usize, message: String },
    #[error("unsupported element symbol '{0}'")]
    UnknownElement(String),
}
