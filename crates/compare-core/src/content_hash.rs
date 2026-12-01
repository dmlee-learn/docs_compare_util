//! Streaming BLAKE3 content hashing (Tier 2) and rule-normalized text
//! hashing (Tier 3).
//!
//! Files are read through [`compare_vfs::FileSystem::open_read_stream`] in
//! 64 KiB chunks — whole files are never loaded into memory, so a
//! multi-hundred-MB comparison uses constant memory.

use blake3::Hasher;
use compare_vfs::{FileSystem, STREAM_BUF_SIZE};
use tokio::io::AsyncReadExt;
use tokio_util::sync::CancellationToken;

use crate::models::CompareRules;
use crate::text_diff::{detect_encoding, Encoding};
use crate::{CompareError, CompareResult};

/// Computes the raw BLAKE3 hash of a file by streaming 64 KiB chunks.
///
/// Honours `cancel` between chunks; cancellation surfaces as
/// [`CompareError::Cancelled`].
pub async fn hash_file(
    fs: &dyn FileSystem,
    path: &str,
    cancel: &CancellationToken,
) -> CompareResult<[u8; 32]> {
    let mut reader = fs.open_read_stream(path).await?;
    let mut buffer = vec![0u8; STREAM_BUF_SIZE];
    let mut hasher = Hasher::new();
    loop {
        if cancel.is_cancelled() {
            return Err(CompareError::Cancelled);
        }
        let read = reader.read(&mut buffer).await?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(*hasher.finalize().as_bytes())
}

/// Result of [`hash_file_normalized`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NormalizedHash {
    /// BLAKE3 hash of the (possibly normalized) content. For binary files
    /// this is the raw content hash.
    pub hash: [u8; 32],
    /// `false` when the file was classified as binary (raw hash, no
    /// normalization applied).
    pub is_text: bool,
}

/// Computes the BLAKE3 hash of a file after Tier 3 normalization.
///
/// Text files (per [`crate::text_diff::detect_encoding`]) are decoded
/// (UTF-8 / UTF-16LE / UTF-16BE, BOM stripped) and normalized per `rules`
/// while streaming; binary files hash raw bytes.
pub async fn hash_file_normalized(
    fs: &dyn FileSystem,
    path: &str,
    rules: &CompareRules,
    cancel: &CancellationToken,
) -> CompareResult<NormalizedHash> {
    let mut reader = fs.open_read_stream(path).await?;
    let mut normalizer = StreamNormalizer::new(*rules);
    let mut buffer = vec![0u8; STREAM_BUF_SIZE];
    loop {
        if cancel.is_cancelled() {
            return Err(CompareError::Cancelled);
        }
        let read = reader.read(&mut buffer).await?;
        if read == 0 {
            break;
        }
        normalizer.update(&buffer[..read]);
    }
    let (hash, is_text) = normalizer.finish();
    Ok(NormalizedHash { hash, is_text })
}

/// Incremental text normalizer + BLAKE3 hasher.
///
/// Feeds raw bytes in arbitrary chunk boundaries and emits the normalized
/// text into the hasher:
///
/// * Encoding is detected from the head bytes (up to
///   [`crate::text_diff::DETECT_SAMPLE`] or EOF) and the BOM is skipped.
/// * Binary files hash raw bytes untouched (`is_text = false`).
/// * UTF-8/UTF-16 sequences split across chunk boundaries are buffered in a
///   small carry buffer, so chunking never changes the hash.
/// * Normalization semantics match
///   [`CompareRules::normalize_line`](crate::models::CompareRules::normalize_line):
///   with `ignore_crlf` every `\r` collapses to `\n`; with `ignore_whitespace`
///   runs of spaces/tabs collapse to one space and line-adjacent whitespace
///   is trimmed. A `\r` that survives (`ignore_crlf == false`) is hashed
///   literally, so CRLF vs LF stays `Modified` under whitespace-only rules.
#[derive(Debug)]
pub struct StreamNormalizer {
    rules: CompareRules,
    encoding: Option<Encoding>,
    head: Vec<u8>,
    carry: Vec<u8>,
    pending_cr: bool,
    ws_pending: bool,
    at_line_start: bool,
    hasher: Hasher,
}

impl StreamNormalizer {
    /// Creates a normalizer for the given rules.
    pub fn new(rules: CompareRules) -> Self {
        Self {
            rules,
            encoding: None,
            head: Vec::new(),
            carry: Vec::new(),
            pending_cr: false,
            ws_pending: false,
            at_line_start: true,
            hasher: Hasher::new(),
        }
    }

    /// Feeds the next raw chunk of the stream.
    pub fn update(&mut self, chunk: &[u8]) {
        match self.encoding {
            None => {
                self.head.extend_from_slice(chunk);
                if self.head.len() >= crate::text_diff::DETECT_SAMPLE {
                    self.detect_and_flush_head();
                }
            }
            Some(encoding) => self.feed(chunk, encoding),
        }
    }

    /// Flushes pending state and returns the final hash plus whether the
    /// content was classified as text.
    pub fn finish(mut self) -> ([u8; 32], bool) {
        if self.encoding.is_none() {
            self.detect_and_flush_head();
        }
        if self.rules.ignore_crlf && self.pending_cr {
            // A trailing lone `\r` still counts as a line terminator.
            self.emit_newline();
        }
        if let Some(Encoding::Utf8) = self.encoding {
            if !self.carry.is_empty() {
                // Truncated UTF-8 tail: lossy replacement, matching
                // `String::from_utf8_lossy` on the whole buffer.
                self.push_char('\u{FFFD}');
                self.carry.clear();
            }
        }
        let is_text = self.encoding != Some(Encoding::Binary);
        (*self.hasher.finalize().as_bytes(), is_text)
    }

    fn detect_and_flush_head(&mut self) {
        let head = std::mem::take(&mut self.head);
        let encoding = detect_encoding(&head);
        self.encoding = Some(encoding);
        let skip = match encoding {
            Encoding::Utf8 if head.starts_with(&[0xEF, 0xBB, 0xBF]) => 3,
            Encoding::Utf16Le if head.starts_with(&[0xFF, 0xFE]) => 2,
            Encoding::Utf16Be if head.starts_with(&[0xFE, 0xFF]) => 2,
            _ => 0,
        };
        self.feed(&head[skip..], encoding);
    }

    fn feed(&mut self, chunk: &[u8], encoding: Encoding) {
        match encoding {
            Encoding::Binary => {
                self.hasher.update(chunk);
            }
            Encoding::Utf8 => self.feed_utf8(chunk),
            Encoding::Utf16Le => self.feed_utf16(chunk, true),
            Encoding::Utf16Be => self.feed_utf16(chunk, false),
        }
    }

    fn feed_utf8(&mut self, chunk: &[u8]) {
        let mut buffer = std::mem::take(&mut self.carry);
        buffer.extend_from_slice(chunk);
        let mut pos = 0usize;
        loop {
            match std::str::from_utf8(&buffer[pos..]) {
                Ok(valid) => {
                    self.push_str(valid);
                    pos = buffer.len();
                    break;
                }
                Err(error) => {
                    let valid_up_to = error.valid_up_to();
                    if valid_up_to > 0 {
                        let valid =
                            String::from_utf8_lossy(&buffer[pos..pos + valid_up_to]).into_owned();
                        self.push_str(&valid);
                    }
                    pos += valid_up_to;
                    match error.error_len() {
                        // Complete but invalid sequence → one replacement char.
                        Some(len) => {
                            self.push_char('\u{FFFD}');
                            pos += len;
                        }
                        // Incomplete tail → carry over to the next chunk.
                        None => break,
                    }
                }
            }
        }
        self.carry = buffer[pos.min(buffer.len())..].to_vec();
    }

    fn feed_utf16(&mut self, chunk: &[u8], little: bool) {
        let mut buffer = std::mem::take(&mut self.carry);
        buffer.extend_from_slice(chunk);
        let even_len = buffer.len() - (buffer.len() & 1);
        let units = buffer[..even_len].as_chunks::<2>().0.iter().map(|pair| {
            if little {
                u16::from_le_bytes(*pair)
            } else {
                u16::from_be_bytes(*pair)
            }
        });
        for decoded in char::decode_utf16(units) {
            self.push_char(decoded.unwrap_or('\u{FFFD}'));
        }
        self.carry = buffer[even_len..].to_vec();
    }

    fn push_str(&mut self, text: &str) {
        for c in text.chars() {
            self.push_char(c);
        }
    }

    fn push_char(&mut self, c: char) {
        if self.rules.ignore_crlf {
            if self.pending_cr {
                self.pending_cr = false;
                self.emit_newline();
                if c == '\n' {
                    return;
                }
                if c == '\r' {
                    self.pending_cr = true;
                    return;
                }
            } else if c == '\r' {
                self.pending_cr = true;
                return;
            }
        }
        if c == '\n' {
            if self.rules.ignore_whitespace {
                self.ws_pending = false;
            }
            self.emit_newline();
            return;
        }
        // A surviving `\r` (ignore_crlf == false) is hashed literally so
        // whitespace-only rules do not equate CRLF with LF (DIR-04).
        if self.rules.ignore_whitespace && (c == ' ' || c == '\t') {
            self.ws_pending = true;
            return;
        }
        if self.rules.ignore_whitespace && self.ws_pending {
            if !self.at_line_start {
                self.hasher.update(b" ");
            }
            self.ws_pending = false;
        }
        let mut buf = [0u8; 4];
        self.hasher.update(c.encode_utf8(&mut buf).as_bytes());
        self.at_line_start = false;
    }

    fn emit_newline(&mut self) {
        self.hasher.update(b"\n");
        self.at_line_start = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use compare_vfs::LocalFs;
    use std::path::Path;

    fn write(root: &Path, name: &str, bytes: &[u8]) {
        let path = root.join(name);
        std::fs::write(path, bytes).expect("test setup write");
    }

    #[tokio::test]
    async fn raw_hash_matches_blake3_of_content() {
        let dir = tempfile::tempdir().expect("tempdir");
        write(dir.path(), "f.bin", b"hello world");
        let cancel = CancellationToken::new();
        let hash = hash_file(
            &LocalFs::new(),
            &dir.path().join("f.bin").to_string_lossy(),
            &cancel,
        )
        .await
        .expect("hash");
        let expected = *blake3::hash(b"hello world").as_bytes();
        assert_eq!(hash, expected);
    }

    #[tokio::test]
    async fn pre_cancelled_hash_returns_cancelled() {
        let dir = tempfile::tempdir().expect("tempdir");
        write(dir.path(), "f.bin", b"data");
        let cancel = CancellationToken::new();
        cancel.cancel();
        let result = hash_file(
            &LocalFs::new(),
            &dir.path().join("f.bin").to_string_lossy(),
            &cancel,
        )
        .await;
        assert!(matches!(result, Err(CompareError::Cancelled)));
    }

    #[test]
    fn normalizer_hash_is_chunk_size_independent() {
        let rules = CompareRules {
            ignore_crlf: true,
            ignore_whitespace: true,
        };
        let content: Vec<u8> = b"hello  world\r\nsecond\t\tline\r\n\xed\xa0\x80tail".to_vec();
        let reference = {
            let mut n = StreamNormalizer::new(rules);
            n.update(&content);
            n.finish().0
        };
        for chunk in 1..=7usize {
            let mut n = StreamNormalizer::new(rules);
            for piece in content.chunks(chunk) {
                n.update(piece);
            }
            let (hash, is_text) = n.finish();
            assert_eq!(hash, reference, "chunk size {chunk}");
            assert!(is_text);
        }
    }

    #[test]
    fn normalizer_ignores_crlf_and_whitespace() {
        let rules = CompareRules {
            ignore_crlf: true,
            ignore_whitespace: true,
        };
        let hash = |bytes: &[u8]| {
            let mut n = StreamNormalizer::new(rules);
            n.update(bytes);
            n.finish().0
        };
        assert_eq!(hash(b"a  b\r\nc\r\n"), hash(b"a b\nc\n"));
        assert_ne!(hash(b"a  b\r\nc\r\n"), hash(b"a  b\r\nd\r\n"));
    }

    #[test]
    fn normalizer_whitespace_only_keeps_crlf_distinct() {
        let rules = CompareRules {
            ignore_crlf: false,
            ignore_whitespace: true,
        };
        let hash = |bytes: &[u8]| {
            let mut n = StreamNormalizer::new(rules);
            n.update(bytes);
            n.finish().0
        };
        // Whitespace runs still collapse ...
        assert_eq!(hash(b"a  b\n"), hash(b"a b\n"));
        // ... but CRLF vs LF must remain distinguishable (DIR-04).
        assert_ne!(hash(b"a  b\r\n"), hash(b"a b\n"));
    }

    #[test]
    fn normalizer_without_rules_preserves_bytes() {
        let rules = CompareRules::default();
        let hash = |bytes: &[u8]| {
            let mut n = StreamNormalizer::new(rules);
            n.update(bytes);
            n.finish().0
        };
        assert_ne!(hash(b"a\r\nb\r\n"), hash(b"a\nb\n"));
        assert_eq!(hash(b"a\r\nb\r\n"), *blake3::hash(b"a\r\nb\r\n").as_bytes());
    }

    #[test]
    fn binary_content_hashes_raw() {
        let rules = CompareRules {
            ignore_crlf: true,
            ignore_whitespace: false,
        };
        let bytes: Vec<u8> = vec![0x00, 0x01, 0x02, 0x00, 0xFF, 0x7F];
        let mut n = StreamNormalizer::new(rules);
        n.update(&bytes);
        let (hash, is_text) = n.finish();
        assert!(!is_text);
        assert_eq!(hash, *blake3::hash(&bytes).as_bytes());
    }

    #[tokio::test]
    async fn normalized_hash_of_utf16_file() {
        let dir = tempfile::tempdir().expect("tempdir");
        // "hi\r\n" in UTF-16LE with BOM.
        let mut bytes = vec![0xFF, 0xFE];
        for unit in [0x0068u16, 0x0069, 0x000D, 0x000A] {
            bytes.extend_from_slice(&unit.to_le_bytes());
        }
        write(dir.path(), "u16.txt", &bytes);
        let rules = CompareRules {
            ignore_crlf: true,
            ignore_whitespace: false,
        };
        let cancel = CancellationToken::new();
        let normalized = hash_file_normalized(
            &LocalFs::new(),
            &dir.path().join("u16.txt").to_string_lossy(),
            &rules,
            &cancel,
        )
        .await
        .expect("hash");
        assert!(normalized.is_text);
        // UTF-16LE "hi\r\n" with ignore_crlf == UTF-8 "hi\n".
        assert_eq!(normalized.hash, *blake3::hash(b"hi\n").as_bytes());
    }
}
