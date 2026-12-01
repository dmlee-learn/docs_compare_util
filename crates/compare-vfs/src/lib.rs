//! # compare-vfs
//!
//! Virtual File System abstraction for RustCompare.
//!
//! Provides the async [`FileSystem`] trait implemented by [`LocalFs`] (local
//! disk) and [`FtpsFs`] (FTP over Explicit/Implicit SSL/TLS), so the diff
//! engine (`compare-core`) never touches `std::fs` directly and works
//! identically with `Local <-> Local`, `Local <-> FTPS`, `FTPS <-> FTPS`.
//!
//! ## Guarantees
//!
//! * **Zero panics**: library code never calls `unwrap()`/`expect()` on
//!   I/O, network or parsing paths — every failure is a [`VfsError`].
//! * **Streaming**: file contents are transferred with 64 KiB buffered
//!   chunks ([`STREAM_BUF_SIZE`]); whole files are never loaded into memory.
//! * **Credential redaction**: every [`FileEntry::uri`] is redacted via
//!   [`redact_uri`] before it can reach the UI or AI bridge.

pub mod error;
pub mod ftps;
pub mod local;
pub mod model;
pub mod redact;

pub use error::{VfsError, VfsResult};
pub use ftps::{FtpsConfig, FtpsFs, FtpsMode, PoolStats};
pub use local::LocalFs;
pub use model::{EntryKind, FileEntry};
pub use redact::redact_uri;

use tokio::io::{AsyncRead, AsyncWrite};

/// Default chunk/buffer size (64 KiB) for streaming I/O across all backends.
pub const STREAM_BUF_SIZE: usize = 64 * 1024;

/// Backend-agnostic asynchronous virtual filesystem.
///
/// All comparison targets in RustCompare are accessed exclusively through
/// this trait, so `Local <-> Local`, `Local <-> FTPS` and `FTPS <-> FTPS`
/// comparisons share the exact same code path.
///
/// # Path convention
///
/// * [`LocalFs`]: native filesystem paths (e.g. `C:\data` on Windows,
///   `/home/user/data` on Unix).
/// * [`FtpsFs`]: absolute server paths with forward slashes
///   (e.g. `/pub/files`).
///
/// # Streaming semantics
///
/// * `open_read_stream` returns a stream that can be read to EOF; after the
///   final read the underlying FTP data connection finalizes itself.
/// * `write_stream` returns a stream whose caller **must** call
///   `shutdown().await` (see [`tokio::io::AsyncWriteExt::shutdown`]) when
///   done — this is what closes the FTP data connection and awaits the
///   server's completion reply.
#[async_trait::async_trait]
pub trait FileSystem: Send + Sync + 'static {
    /// List the direct children of `path` (one level deep).
    ///
    /// Entries are sorted by name; `.` / `..` are excluded. Missing paths
    /// yield [`VfsError::NotFound`].
    async fn list_dir(&self, path: &str) -> VfsResult<Vec<FileEntry>>;

    /// Stat a single file or directory. Missing paths yield
    /// [`VfsError::NotFound`].
    async fn stat(&self, path: &str) -> VfsResult<FileEntry>;

    /// Open a buffered read stream (64 KiB chunks — never buffers the whole
    /// file in memory).
    async fn open_read_stream(&self, path: &str) -> VfsResult<Box<dyn AsyncRead + Send + Unpin>>;

    /// Open a write stream that creates (or truncates) the target file.
    async fn write_stream(&self, path: &str) -> VfsResult<Box<dyn AsyncWrite + Send + Unpin>>;

    /// Create `path` and all of its missing parents.
    async fn create_dir_all(&self, path: &str) -> VfsResult<()>;

    /// Remove the file at `path`.
    async fn remove_file(&self, path: &str) -> VfsResult<()>;
}
