//! Local filesystem backend.
//!
//! Every streaming operation uses 64 KiB buffered readers/writers, so large
//! files are never loaded into memory in one piece.

use std::io;
use std::path::{Path, PathBuf};

use tokio::io::{AsyncRead, AsyncWrite, BufReader, BufWriter};

use crate::error::{VfsError, VfsResult};
use crate::model::{EntryKind, FileEntry};
use crate::{FileSystem, STREAM_BUF_SIZE};

/// Local-disk implementation of [`FileSystem`].
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct LocalFs;

impl LocalFs {
    /// Creates a new local filesystem backend.
    pub fn new() -> Self {
        Self
    }
}

/// Maps an I/O error on `path` to the unified [`VfsError`], preserving
/// not-found semantics.
fn map_io(err: io::Error, path: &str) -> VfsError {
    if err.kind() == io::ErrorKind::NotFound {
        VfsError::NotFound {
            path: path.to_string(),
        }
    } else {
        VfsError::Io(err)
    }
}

/// Builds a redacted `file://` URI for a local path.
fn file_uri(path: &Path) -> String {
    let as_str = path.to_string_lossy().replace('\\', "/");
    if as_str.starts_with('/') {
        format!("file://{as_str}")
    } else {
        format!("file:///{as_str}")
    }
}

fn kind_from_file_type(ft: &std::fs::FileType) -> EntryKind {
    if ft.is_symlink() {
        EntryKind::Symlink
    } else if ft.is_dir() {
        EntryKind::Directory
    } else {
        EntryKind::File
    }
}

fn base_name(path: &str) -> String {
    let normalized = path.replace('\\', "/");
    let trimmed = normalized.trim_end_matches('/');
    match trimmed.rsplit_once('/') {
        Some((_, name)) => name.to_string(),
        None => trimmed.to_string(),
    }
}

#[async_trait::async_trait]
impl FileSystem for LocalFs {
    async fn list_dir(&self, path: &str) -> VfsResult<Vec<FileEntry>> {
        let dir = PathBuf::from(path);
        let mut reader = tokio::fs::read_dir(&dir)
            .await
            .map_err(|e| map_io(e, path))?;
        let mut entries = Vec::new();
        while let Some(entry) = reader.next_entry().await.map_err(|e| map_io(e, path))? {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name == "." || name == ".." {
                continue;
            }
            let file_type = entry.file_type().await.map_err(|e| map_io(e, path))?;
            let metadata = entry.metadata().await.map_err(|e| map_io(e, path))?;
            entries.push(FileEntry {
                name,
                uri: file_uri(&entry.path()),
                kind: kind_from_file_type(&file_type),
                size: metadata.len(),
                modified: metadata.modified().ok(),
            });
        }
        entries.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(entries)
    }

    async fn stat(&self, path: &str) -> VfsResult<FileEntry> {
        let p = PathBuf::from(path);
        // Use symlink metadata first so symlinks are reported as such, then
        // fall back to target metadata for size/modified of the link target.
        let sym = tokio::fs::symlink_metadata(&p)
            .await
            .map_err(|e| map_io(e, path))?;
        let kind = kind_from_file_type(&sym.file_type());
        let metadata = if sym.file_type().is_symlink() {
            match tokio::fs::metadata(&p).await {
                Ok(target) => target,
                Err(_) => sym.clone(),
            }
        } else {
            sym
        };
        Ok(FileEntry {
            name: base_name(path),
            uri: file_uri(&p),
            kind,
            size: metadata.len(),
            modified: metadata.modified().ok(),
        })
    }

    async fn open_read_stream(&self, path: &str) -> VfsResult<Box<dyn AsyncRead + Send + Unpin>> {
        let file = tokio::fs::File::open(Path::new(path))
            .await
            .map_err(|e| map_io(e, path))?;
        Ok(Box::new(BufReader::with_capacity(STREAM_BUF_SIZE, file))
            as Box<dyn AsyncRead + Send + Unpin>)
    }

    async fn write_stream(&self, path: &str) -> VfsResult<Box<dyn AsyncWrite + Send + Unpin>> {
        let file = tokio::fs::File::create(Path::new(path))
            .await
            .map_err(|e| map_io(e, path))?;
        Ok(Box::new(BufWriter::with_capacity(STREAM_BUF_SIZE, file))
            as Box<dyn AsyncWrite + Send + Unpin>)
    }

    async fn create_dir_all(&self, path: &str) -> VfsResult<()> {
        tokio::fs::create_dir_all(Path::new(path))
            .await
            .map_err(|e| map_io(e, path))
    }

    async fn remove_file(&self, path: &str) -> VfsResult<()> {
        tokio::fs::remove_file(Path::new(path))
            .await
            .map_err(|e| map_io(e, path))
    }
}
