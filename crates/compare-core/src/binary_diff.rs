//! Binary diffing: streaming 64 KiB byte comparison with first-mismatch
//! offset detection, plus hex dump view data for the UI.

use compare_vfs::{FileSystem, STREAM_BUF_SIZE};
use tokio::io::{AsyncRead, AsyncReadExt};
use tokio_util::sync::CancellationToken;

use crate::{CompareError, CompareResult};

/// Result of [`compare_binary`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BinaryDiffResult {
    /// `true` when both files have identical byte content.
    pub identical: bool,
    /// Offset of the first differing byte. When one file is a strict prefix
    /// of the other, this is the smaller file's size (the position where the
    /// shorter one ends).
    pub first_mismatch_offset: Option<u64>,
    /// Number of bytes successfully compared before stopping.
    pub compared_bytes: u64,
}

/// Compares two files byte-by-byte, streaming 64 KiB chunks from both sides
/// in lockstep. Stops at the first mismatch (or EOF).
pub async fn compare_binary(
    left: &dyn FileSystem,
    left_path: &str,
    right: &dyn FileSystem,
    right_path: &str,
    cancel: &CancellationToken,
) -> CompareResult<BinaryDiffResult> {
    let mut left_reader = left.open_read_stream(left_path).await?;
    let mut right_reader = right.open_read_stream(right_path).await?;
    let mut left_buffer = vec![0u8; STREAM_BUF_SIZE];
    let mut right_buffer = vec![0u8; STREAM_BUF_SIZE];
    let mut offset: u64 = 0;
    loop {
        if cancel.is_cancelled() {
            return Err(CompareError::Cancelled);
        }
        // Full-chunk reads make `left_read != right_read` a reliable EOF
        // signal (plain `read` may return short buffers mid-file).
        let left_read = read_full(&mut left_reader, &mut left_buffer).await?;
        let right_read = read_full(&mut right_reader, &mut right_buffer).await?;
        let common = left_read.min(right_read);
        let mut mismatch: Option<usize> = None;
        for i in 0..common {
            if left_buffer[i] != right_buffer[i] {
                mismatch = Some(i);
                break;
            }
        }
        if let Some(i) = mismatch {
            return Ok(BinaryDiffResult {
                identical: false,
                first_mismatch_offset: Some(offset + i as u64),
                compared_bytes: offset + i as u64,
            });
        }
        offset += common as u64;
        if left_read != right_read {
            // One side ended while prefixes matched.
            return Ok(BinaryDiffResult {
                identical: false,
                first_mismatch_offset: Some(offset),
                compared_bytes: offset,
            });
        }
        if left_read == 0 {
            return Ok(BinaryDiffResult {
                identical: true,
                first_mismatch_offset: None,
                compared_bytes: offset,
            });
        }
    }
}

/// Reads until the buffer is full or EOF, returning the total read count.
async fn read_full<R: AsyncRead + Unpin + ?Sized>(
    reader: &mut R,
    buffer: &mut [u8],
) -> std::io::Result<usize> {
    let mut total = 0usize;
    while total < buffer.len() {
        let read = reader.read(&mut buffer[total..]).await?;
        if read == 0 {
            break;
        }
        total += read;
    }
    Ok(total)
}

/// One 16-byte row of a hex dump.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HexRow {
    /// Byte offset of the row start in the file.
    pub offset: u64,
    /// Up to 16 raw bytes.
    pub bytes: Vec<u8>,
    /// ASCII rendering (`.` for non-printable bytes).
    pub ascii: String,
}

/// Hex dump of a file region (UI "binary view" data).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HexDump {
    /// Offset the dump started at.
    pub start_offset: u64,
    /// Rows (≤ 16 bytes each). The final row may be shorter at EOF.
    pub rows: Vec<HexRow>,
}

const HEX_ROW_BYTES: usize = 16;

/// Reads up to `row_count` 16-byte rows starting at byte offset `start`.
///
/// Streams from the beginning of the file (the VFS read streams are
/// forward-only). Reading past EOF yields fewer rows; a final partial row
/// is emitted for the file tail.
pub async fn hex_dump(
    fs: &dyn FileSystem,
    path: &str,
    start: u64,
    row_count: usize,
) -> CompareResult<HexDump> {
    if start == 0 && row_count == 0 {
        return Ok(HexDump {
            start_offset: start,
            rows: Vec::new(),
        });
    }
    let mut reader = fs.open_read_stream(path).await?;
    // Forward-skip `start` bytes.
    let mut remaining_skip = start;
    let mut skip_buffer = vec![0u8; STREAM_BUF_SIZE];
    while remaining_skip > 0 {
        let want = (skip_buffer.len() as u64).min(remaining_skip) as usize;
        let read = read_full(&mut reader, &mut skip_buffer[..want]).await?;
        if read == 0 {
            // File shorter than `start` — empty dump.
            return Ok(HexDump {
                start_offset: start,
                rows: Vec::new(),
            });
        }
        remaining_skip -= read as u64;
    }

    let mut rows = Vec::with_capacity(row_count);
    let mut pending: Vec<u8> = Vec::with_capacity(HEX_ROW_BYTES * 2);
    let mut chunk_buffer = vec![0u8; STREAM_BUF_SIZE];
    let mut offset = start;
    while rows.len() < row_count {
        let read = reader.read(&mut chunk_buffer).await?;
        if read == 0 {
            break;
        }
        pending.extend_from_slice(&chunk_buffer[..read]);
        while pending.len() >= HEX_ROW_BYTES && rows.len() < row_count {
            let row_bytes: Vec<u8> = pending.drain(..HEX_ROW_BYTES).collect();
            rows.push(HexRow {
                offset,
                ascii: ascii_render(&row_bytes),
                bytes: row_bytes,
            });
            offset += HEX_ROW_BYTES as u64;
        }
    }
    if rows.len() < row_count && !pending.is_empty() {
        rows.push(HexRow {
            offset,
            ascii: ascii_render(&pending),
            bytes: std::mem::take(&mut pending),
        });
    }
    Ok(HexDump {
        start_offset: start,
        rows,
    })
}

/// Renders bytes as printable ASCII (`.` for non-printables).
fn ascii_render(bytes: &[u8]) -> String {
    bytes
        .iter()
        .map(|b| {
            if b.is_ascii_graphic() || *b == b' ' {
                *b as char
            } else {
                '.'
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ascii_render_printables_and_dots() {
        assert_eq!(ascii_render(b"Hi!\x00\xff"), "Hi!..");
        assert_eq!(ascii_render(b"ab\tcd"), "ab.cd");
    }

    #[test]
    fn binary_result_shape() {
        let result = BinaryDiffResult {
            identical: false,
            first_mismatch_offset: Some(7),
            compared_bytes: 7,
        };
        assert_eq!(result.first_mismatch_offset, Some(7));
        assert!(!result.identical);
    }
}
