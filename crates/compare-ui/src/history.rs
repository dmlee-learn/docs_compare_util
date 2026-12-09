//! Persisted recent-session history for the new-session dialog.
//!
//! Pure data + JSON persistence (same pattern as [`crate::settings`], no
//! `egui` dependency). The app records every confirmed session request and
//! saves immediately; the dialog renders the list and refills its fields on
//! selection. FTPS passwords are NEVER written to disk — entries are stored
//! with empty password fields and the user re-enters credentials on reuse.

use std::path::{Path, PathBuf};
use std::time::SystemTime;

use compare_core::CompareRules;
use serde::{Deserialize, Serialize};

use crate::dialogs::{SessionRequest, SideConfig};

/// Maximum number of remembered sessions (most recent first).
const MAX_ENTRIES: usize = 10;

/// One remembered comparison session (credentials stripped).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HistoryEntry {
    pub left: SideConfig,
    pub right: SideConfig,
    pub rules: CompareRules,
    pub compare_content: bool,
    pub last_used: SystemTime,
}

impl HistoryEntry {
    /// Credential-redacted display label (`left ↔ right`).
    pub fn label(&self) -> String {
        format!("{} ↔ {}", self.left.describe(), self.right.describe())
    }

    /// Captures a confirmed request; passwords are dropped before persisting.
    fn from_request(request: &SessionRequest, at: SystemTime) -> Self {
        let mut left = request.left.clone();
        let mut right = request.right.clone();
        left.password = String::new();
        right.password = String::new();
        Self {
            left,
            right,
            rules: request.rules,
            compare_content: request.compare_content,
            last_used: at,
        }
    }

    /// Stable identity of one side (kind + addressing, no credentials).
    fn side_key(side: &SideConfig) -> String {
        format!(
            "{:?}|{}|{}|{}|{}",
            side.kind, side.path, side.host, side.port, side.username
        )
    }

    /// Stable identity used to dedupe repeated sessions.
    fn key(&self) -> String {
        format!(
            "{}⇄{}",
            Self::side_key(&self.left),
            Self::side_key(&self.right)
        )
    }
}

/// Recently used comparison sessions, persisted as JSON (most recent first).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RecentSessions {
    entries: Vec<HistoryEntry>,
}

impl RecentSessions {
    /// Loads persisted history; a missing or corrupt file falls back to
    /// empty (never panics).
    pub fn load() -> Self {
        Self::read_from(&history_path())
    }

    /// Persists the history (creates parent directories as needed).
    pub fn save(&self) -> std::io::Result<()> {
        self.write_to(&history_path())
    }

    pub fn entries(&self) -> &[HistoryEntry] {
        &self.entries
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Records a confirmed session: dedupes by side identity, moves the
    /// match to the front and caps the list length.
    pub fn record(&mut self, request: &SessionRequest) {
        let entry = HistoryEntry::from_request(request, SystemTime::now());
        let key = entry.key();
        self.entries.retain(|existing| existing.key() != key);
        self.entries.insert(0, entry);
        self.entries.truncate(MAX_ENTRIES);
    }

    /// Drops every entry (dialog "히스토리 지우기" button).
    pub fn clear(&mut self) {
        self.entries.clear();
    }

    fn write_to(&self, path: &Path) -> std::io::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let json = serde_json::to_vec_pretty(&self.entries)
            .map_err(|error| std::io::Error::other(error.to_string()))?;
        std::fs::write(path, json)
    }

    fn read_from(path: &Path) -> Self {
        match std::fs::read(path) {
            Ok(bytes) => Self {
                entries: serde_json::from_slice(&bytes).unwrap_or_else(|error| {
                    tracing::warn!("히스토리 파일 손상({error}) — 비우고 복구: {path:?}");
                    Vec::new()
                }),
            },
            Err(_) => Self::default(),
        }
    }
}

/// Platform history file location (Windows: `%APPDATA%\RustCompare\history.json`).
pub fn history_path() -> PathBuf {
    if let Ok(appdata) = std::env::var("APPDATA") {
        return PathBuf::from(appdata)
            .join("RustCompare")
            .join("history.json");
    }
    if let Ok(home) = std::env::var("USERPROFILE").or_else(|_| std::env::var("HOME")) {
        return PathBuf::from(home)
            .join(".config")
            .join("rustcompare")
            .join("history.json");
    }
    PathBuf::from("rustcompare-history.json")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dialogs::SideKind;

    fn request(left_path: &str, right_path: &str, password: &str) -> SessionRequest {
        let left = SideConfig {
            path: left_path.to_string(),
            ..Default::default()
        };
        let right = SideConfig {
            path: right_path.to_string(),
            password: password.to_string(),
            ..Default::default()
        };
        SessionRequest {
            left,
            right,
            rules: CompareRules::default(),
            compare_content: true,
        }
    }

    #[test]
    fn record_strips_passwords_and_labels_redacted() {
        let mut history = RecentSessions::default();
        history.record(&request("C:/l", "C:/r", "secret"));
        let entry = &history.entries()[0];
        assert_eq!(entry.left.password, "");
        assert_eq!(entry.right.password, "");
        assert_eq!(entry.label(), "C:/l ↔ C:/r");
    }

    #[test]
    fn record_dedupes_moves_to_front_and_caps() {
        let mut history = RecentSessions::default();
        for i in 0..(MAX_ENTRIES + 2) {
            history.record(&request(&format!("C:/l{i}"), "C:/r", ""));
        }
        assert_eq!(history.entries().len(), MAX_ENTRIES);
        assert_eq!(history.entries()[0].left.path, "C:/l11", "newest first");

        history.record(&request("C:/l12", "C:/r", ""));
        assert_eq!(history.entries().len(), MAX_ENTRIES);
        assert_eq!(
            history.entries()[0].left.path,
            "C:/l12",
            "re-record keeps newest"
        );
        assert!(
            history.entries()[1..]
                .iter()
                .all(|entry| entry.left.path != "C:/l12"),
            "duplicate removed from the older position"
        );
    }

    #[test]
    fn clear_empties_entries() {
        let mut history = RecentSessions::default();
        history.record(&request("C:/l", "C:/r", ""));
        assert!(!history.is_empty());
        history.clear();
        assert!(history.is_empty());
    }

    #[test]
    fn file_round_trip_and_corrupt_or_missing_fall_back() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("nested").join("history.json");

        let mut history = RecentSessions::default();
        history.record(&request("C:/l", "C:/r", "secret"));
        history.write_to(&path).expect("write history");
        assert_eq!(RecentSessions::read_from(&path), history);

        std::fs::write(&path, b"{not json").expect("corrupt file");
        assert!(
            RecentSessions::read_from(&path).is_empty(),
            "corrupt → empty"
        );
        assert!(RecentSessions::read_from(&dir.path().join("missing.json")).is_empty());
    }

    #[test]
    fn entries_survive_json_round_trip() {
        let ftps = SideConfig {
            kind: SideKind::Ftps,
            host: "srv".to_string(),
            username: "u".to_string(),
            ..Default::default()
        };
        let request = SessionRequest {
            left: SideConfig::default(),
            right: ftps,
            rules: CompareRules {
                ignore_crlf: true,
                ignore_whitespace: false,
            },
            compare_content: false,
        };
        let entry = HistoryEntry::from_request(&request, SystemTime::UNIX_EPOCH);
        let json = serde_json::to_string(&entry).expect("serialize entry");
        let back: HistoryEntry = serde_json::from_str(&json).expect("deserialize entry");
        assert_eq!(back, entry);
        assert_eq!(back.right.kind, SideKind::Ftps);
        assert!(back.rules.ignore_crlf);
        assert!(!back.compare_content);
    }
}
