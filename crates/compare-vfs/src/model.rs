//! Serializable data models shared by all VFS backends.

use std::time::SystemTime;

use serde::{Deserialize, Serialize};

/// Kind of a filesystem entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EntryKind {
    /// Regular file.
    File,
    /// Directory.
    Directory,
    /// Symbolic link.
    Symlink,
}

/// A single filesystem entry, as returned by [`crate::FileSystem::list_dir`]
/// and [`crate::FileSystem::stat`].
///
/// `uri` is ALWAYS redacted: credentials (FTPS passwords) never appear in
/// entry payloads that could reach the AI bridge or be logged.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileEntry {
    /// Bare file/directory name (no path components).
    pub name: String,
    /// Redacted absolute URI of the entry (e.g. `ftps://user:***@host:21/dir/file.txt`).
    pub uri: String,
    /// Entry kind (file / directory / symlink).
    pub kind: EntryKind,
    /// Size in bytes (0 when unknown, e.g. for directories on some servers).
    pub size: u64,
    /// Last modification timestamp when the backend can provide one.
    pub modified: Option<SystemTime>,
}
