//! # compare-core
//!
//! Pure diff & merge engine for RustCompare (Phase 2).
//!
//! All comparison targets are accessed exclusively through the
//! [`compare_vfs::FileSystem`] trait, so `Local <-> Local`, `Local <-> FTPS`
//! and `FTPS <-> FTPS` comparisons share the exact same code path. This crate
//! never touches `std::fs` directly and never loads whole files into memory:
//! content verification streams 64 KiB chunks into BLAKE3 hashers.
//!
//! ## Modules
//!
//! * [`models`] — serializable domain models (`AlignedDirRow`, `DiffHunk`, ...).
//! * [`text_diff`] — line diff with ghost-line 1:1 alignment, inline character
//!   spans, encoding detection and rule-based normalization (Tier 3).
//! * [`content_hash`] — streaming BLAKE3 hashing (raw + normalized).
//! * [`dir_diff`] — recursive folder comparison emitting aligned rows as
//!   incremental events with cancellation support (3-tier verification).
//! * [`binary_diff`] — streaming byte comparison + hex dump view data.
//! * [`merge`] — 2-way sync action planning/application and 3-way merge.
//!
//! ## Guarantees
//!
//! * **Zero panics**: no `unwrap()`/`expect()` on I/O, network or parsing
//!   paths — every failure is a [`CompareError`].
//! * **Streaming**: whole files are never buffered (`tokio::io` + 64 KiB).
//! * **1:1 alignment**: rows/lines missing on one side carry `None` on that
//!   side so the UI renders an empty placeholder at the same vertical index.

pub mod binary_diff;
pub mod content_hash;
pub mod dir_diff;
pub mod merge;
pub mod models;
pub mod text_diff;

pub use binary_diff::{compare_binary, hex_dump, BinaryDiffResult, HexDump, HexRow};
pub use content_hash::{hash_file, hash_file_normalized, NormalizedHash};
pub use dir_diff::compare_dirs;
pub use merge::{apply_sync, merge3, plan_sync, ConflictRegion, Merge3Result};
pub use models::*;
pub use text_diff::{
    aligned_line_diff, decode_lossy, detect_encoding, diff_hunks, split_line_entries, Encoding,
};

use compare_vfs::VfsError;
use thiserror::Error;

/// Result alias used throughout `compare-core`.
pub type CompareResult<T> = Result<T, CompareError>;

/// Unified error type for the diff engine.
///
/// Library code must never panic on I/O, network or parsing paths; every
/// failure surfaces as one of these variants.
#[derive(Debug, Error)]
pub enum CompareError {
    /// Underlying virtual filesystem failure.
    #[error("vfs error: {0}")]
    Vfs(#[from] VfsError),

    /// The operation was cancelled through a `CancellationToken` (or the
    /// event consumer disappeared).
    #[error("comparison cancelled")]
    Cancelled,

    /// Underlying stream I/O failure surfaced by a VFS read/write stream.
    #[error("stream i/o error: {0}")]
    Io(#[from] std::io::Error),

    /// Caller provided an invalid input (empty path, bad offsets, ...).
    #[error("invalid input: {0}")]
    InvalidInput(String),
}

/// Joins a parent directory path and a child entry name, reusing the
/// separator style of the parent (`\` for native Windows paths, `/` for
/// FTPS-style and plain POSIX paths). A `name` that already contains `/`
/// (a multi-segment relative path) keeps the `/` style.
///
/// Both styles are accepted verbatim by [`compare_vfs::LocalFs`], and FTPS
/// paths always use `/`, so the diff engine can address entries uniformly by
/// joining the root it was given with the logical `/`-separated relative path
/// of each row.
pub fn join_path(parent: &str, name: &str) -> String {
    if parent.is_empty() {
        return name.to_string();
    }
    if parent.ends_with('/') || parent.ends_with('\\') {
        return format!("{parent}{name}");
    }
    // Multi-segment relative paths keep the `/` style (dir_diff emits
    // `/`-separated `relative_path` values); simple names reuse the
    // separator style of the parent.
    let sep = if name.contains('/') {
        "/"
    } else if parent.contains('\\') && !parent.contains('/') {
        "\\"
    } else {
        "/"
    };
    format!("{parent}{sep}{name}")
}

#[cfg(test)]
mod tests {
    use super::join_path;

    #[test]
    fn joins_with_parent_separator_style() {
        assert_eq!(join_path("C:\\data", "sub"), "C:\\data\\sub");
        assert_eq!(join_path("C:\\data\\", "sub"), "C:\\data\\sub");
        assert_eq!(join_path("/srv/ftp", "pub"), "/srv/ftp/pub");
        assert_eq!(join_path("/srv/ftp/", "pub"), "/srv/ftp/pub");
        assert_eq!(join_path("", "file.txt"), "file.txt");
        assert_eq!(join_path("C:\\root", "a/b"), "C:\\root/a/b");
    }
}
