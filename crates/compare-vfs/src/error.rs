//! Error types for the `compare-vfs` crate.

use thiserror::Error;

/// Result alias used throughout `compare-vfs`.
pub type VfsResult<T> = Result<T, VfsError>;

/// Unified error type for every virtual filesystem backend.
///
/// Library code must never panic on I/O, network or parsing paths; every
/// failure surfaces as one of these variants.
#[derive(Debug, Error)]
pub enum VfsError {
    /// Underlying local I/O failure.
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),

    /// FTP protocol failure (unexpected reply, transfer failure, login error, ...).
    #[error("ftp error: {0}")]
    Ftp(String),

    /// TLS handshake / certificate validation failure.
    #[error("tls error: {0}")]
    Tls(String),

    /// The requested path does not exist.
    #[error("path not found: {path}")]
    NotFound { path: String },

    /// Malformed path or URI.
    #[error("invalid path or uri: {0}")]
    InvalidPath(String),

    /// The operation was cancelled (e.g. pool closed while waiting).
    #[error("vfs operation cancelled")]
    Cancelled,

    /// A pooled connection lease was used after it had already been consumed.
    #[error("connection lease already consumed")]
    LeaseConsumed,
}
