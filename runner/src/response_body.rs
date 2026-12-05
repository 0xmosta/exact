//! A transport body handed to a data source after its response headers arrive.
use crate::{Outcome, Reply};
use std::{any::Any, fmt, sync::Arc};

/// How much a consumer needs before its next JS turn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PullMode {
    /// A stream reader can act on the first available byte.
    Available,
    /// Whole-body consumers can wait for a bounded batch or EOF.
    Collect,
}

impl PullMode {
    /// Maximum bytes returned and reserved for this pull.
    pub fn max_bytes(self) -> u32 {
        match self {
            Self::Available => 16 * 1024,
            Self::Collect => 256 * 1024,
        }
    }
}

/// The head of a streaming fetch, or the raw bytes of one pull.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BodyDelivery {
    /// The response head and its single body cursor.
    Head(crate::Response, ResponseBody),
    /// The bytes returned from a read. An empty chunk marks EOF.
    Chunk(Vec<u8>),
}
impl BodyDelivery {
    pub(crate) fn summary(&self) -> String {
        match self {
            Self::Head(head, _) => format!("HTTP {}, streaming", head.status),
            Self::Chunk(bytes) => format!("body read, {} bytes", bytes.len()),
        }
    }
}

/// A single-consumer body. Clones retain the same cursor.
pub type ResponseBody = Arc<dyn BodyReader>;

/// A read from a body the host opened, asked in process: a request carries
/// it so the executor that opened the body can tell its own pulls apart.
#[derive(Debug, Clone)]
pub struct BodyPull {
    /// The body to read.
    pub body: ResponseBody,
    /// How much the read waits for.
    pub mode: PullMode,
}
impl PartialEq for BodyPull {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.body, &other.body) && self.mode == other.mode
    }
}
impl Eq for BodyPull {}

/// One demand-driven read. Cancellation must wake a pending read.
pub trait BodyReader: Send + Sync + Any {
    /// Read here, on the caller's thread. An empty successful response marks EOF.
    fn read(&self, mode: PullMode) -> Outcome;
    /// Hand one read to the body's own thread and return at once: `reply`
    /// carries what [`BodyReader::read`] would return.
    fn pull(&self, mode: PullMode, reply: Reply);
    /// Release the transport when its reader is cancelled or abandoned.
    fn cancel(&self);
}

impl fmt::Debug for dyn BodyReader {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ResponseBody")
    }
}
impl PartialEq for dyn BodyReader {
    fn eq(&self, other: &Self) -> bool {
        std::ptr::eq(self, other)
    }
}
impl Eq for dyn BodyReader {}
