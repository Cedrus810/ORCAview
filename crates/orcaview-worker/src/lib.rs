pub mod protocol;

pub use protocol::{
    BinaryMeta, JobId, WorkerError, WorkerRequest, WorkerResponse, read_frame, write_frame,
};
