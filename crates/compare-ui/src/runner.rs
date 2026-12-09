//! Background session execution — the async bridge between the egui UI and
//! the headless engines. Every long operation (folder compare, file
//! load/save, FTPS probe, row sync) runs on the shared tokio runtime and
//! reports back through [`UiEvent`]s that `app.rs` drains every frame.

use std::sync::Arc;

use compare_core::{
    apply_sync, compare_dirs, decode_lossy, plan_sync, AlignedDirRow, DirDiffEvent, DirDiffOptions,
    DirDiffSummary, Encoding, SyncDirection,
};
use compare_vfs::{redact_uri, FileSystem, FtpsConfig, FtpsFs, FtpsMode, LocalFs};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use crate::dialogs::{SideConfig, SideKind};
use crate::state::{FilePair, FolderTabState, SideFs};

/// One-way event channel capacity (progress events are dropped, never
/// back-pressured, when the UI falls behind).
const EVENT_CHANNEL: usize = 4096;

/// Events pushed from background tasks to the UI thread.
#[derive(Debug)]
pub enum UiEvent {
    /// Incremental folder progress (`completed` rows done, `current` path).
    FolderProgress {
        tab_id: String,
        completed: u64,
        current: String,
    },
    /// One aligned row became available.
    FolderRow { tab_id: String, row: AlignedDirRow },
    /// Folder comparison terminated (`None` error = success).
    FolderFinished {
        tab_id: String,
        summary: DirDiffSummary,
        error: Option<String>,
    },
    /// Both sides of a folder session were materialized (FTPS connected).
    FolderSessionReady {
        request_id: u64,
        left: SideFs,
        right: SideFs,
        error: Option<String>,
    },
    /// Both texts of a file pair were loaded and decoded.
    FileLoaded { tab_id: String, loaded: LoadedText },
    /// Loading a file pair failed.
    FileLoadFailed { tab_id: String, error: String },
    /// Saving one side finished (`None` error = success).
    FileSaved {
        tab_id: String,
        left: bool,
        error: Option<String>,
    },
    /// FTPS connection probe finished (dialog test button).
    FtpsTested {
        generation: u64,
        ok: bool,
        message: String,
    },
    /// Row-level sync (copy/delete) finished.
    RowSynced {
        tab_id: String,
        applied: usize,
        error: Option<String>,
    },
}

/// Decoded texts of one file pair (binary content is flagged, not decoded).
#[derive(Debug)]
pub struct LoadedText {
    pub left: String,
    pub right: String,
    pub left_binary: bool,
    pub right_binary: bool,
}

/// Spawns UI-bound background work on the shared tokio runtime.
#[derive(Clone)]
pub struct SessionRunner {
    events: mpsc::Sender<UiEvent>,
    handle: tokio::runtime::Handle,
}

impl SessionRunner {
    pub fn new(handle: tokio::runtime::Handle) -> (Self, mpsc::Receiver<UiEvent>) {
        let (tx, rx) = mpsc::channel(EVENT_CHANNEL);
        (Self { events: tx, handle }, rx)
    }

    /// Materializes both sides of a new folder session (FTPS dials lazily
    /// and is probed with a `list_dir`) and reports them via
    /// [`UiEvent::FolderSessionReady`]; the app then opens the tab and
    /// calls [`Self::compare_folder`].
    pub fn open_folder_session(&self, request_id: u64, left: &SideConfig, right: &SideConfig) {
        let events = self.events.clone();
        let left = left.clone();
        let right = right.clone();
        self.handle.spawn(async move {
            let result = tokio::try_join!(materialize_side(&left), materialize_side(&right));
            let (left_fs, right_fs, error) = match result {
                Ok((l, r)) => (l, r, None),
                Err(error) => {
                    let message = format!("세션 연결 실패: {error}");
                    (broken_side(&left), broken_side(&right), Some(message))
                }
            };
            let _ = events
                .send(UiEvent::FolderSessionReady {
                    request_id,
                    left: left_fs,
                    right: right_fs,
                    error,
                })
                .await;
        });
    }

    /// Starts one folder pass of `tab_id`: rows stream in as
    /// [`UiEvent::FolderRow`]s and exactly one [`UiEvent::FolderFinished`]
    /// terminates the pass (single forwarder task — the engine channel
    /// has exactly one consumer). `compare_content == false` runs the fast
    /// metadata listing pass; `true` runs content verification. The app
    /// chains them: listing first (rows appear immediately), then verify
    /// updates the same rows in place.
    pub fn compare_folder(
        &self,
        tab_id: String,
        folder: &FolderTabState,
        compare_content: bool,
    ) -> CancellationToken {
        let cancel = CancellationToken::new();
        let task = FolderTask {
            tab_id,
            left: folder.left.clone(),
            right: folder.right.clone(),
            options: DirDiffOptions {
                rules: folder.rules,
                compare_content,
            },
            cancel: cancel.clone(),
            events: self.events.clone(),
        };
        self.handle.spawn(async move { task.run().await });
        cancel
    }
}

/// One running folder comparison: owns the single event forwarder.
struct FolderTask {
    tab_id: String,
    left: SideFs,
    right: SideFs,
    options: DirDiffOptions,
    cancel: CancellationToken,
    events: mpsc::Sender<UiEvent>,
}

impl FolderTask {
    async fn run(self) {
        let Self {
            tab_id,
            left,
            right,
            options,
            cancel,
            events,
        } = self;
        let (engine_tx, mut engine_rx) = mpsc::channel::<DirDiffEvent>(256);
        let engine = {
            let cancel = cancel.clone();
            tokio::spawn(async move {
                compare_dirs(
                    left.fs, left.root, right.fs, right.root, options, cancel, engine_tx,
                )
                .await
            })
        };
        let mut summary = DirDiffSummary::default();
        let mut failure: Option<String> = None;
        while let Some(event) = engine_rx.recv().await {
            match event {
                DirDiffEvent::Progress { completed, current } => {
                    let _ = events
                        .send(UiEvent::FolderProgress {
                            tab_id: tab_id.clone(),
                            completed,
                            current,
                        })
                        .await;
                }
                DirDiffEvent::RowReady(row) => {
                    let _ = events
                        .send(UiEvent::FolderRow {
                            tab_id: tab_id.clone(),
                            row,
                        })
                        .await;
                }
                DirDiffEvent::Completed(done) => summary = done,
                DirDiffEvent::Error { .. } => {}
            }
        }
        match engine.await {
            Ok(Ok(_)) => {}
            Ok(Err(error)) => failure = Some(describe_error(&cancel, &error.to_string())),
            Err(join) => failure = Some(format!("비교 작업 실패: {join}")),
        }
        let _ = events
            .send(UiEvent::FolderFinished {
                tab_id,
                summary,
                error: failure,
            })
            .await;
    }
}

fn describe_error(cancel: &CancellationToken, message: &str) -> String {
    if cancel.is_cancelled() {
        "비교가 취소되었습니다".to_string()
    } else {
        message.to_string()
    }
}

impl SessionRunner {
    /// Probes an FTPS endpoint for the new-session dialog's "연결 테스트"
    /// button: constructs the backend and lists the root directory.
    pub fn test_ftps(&self, generation: u64, config: &SideConfig) {
        let events = self.events.clone();
        let config = config.clone();
        self.handle.spawn(async move {
            let (ok, message) = match probe_side(&config).await {
                Ok(detail) => (true, format!("연결 성공: {detail}")),
                Err(error) => (false, format!("연결 실패: {error}")),
            };
            let _ = events
                .send(UiEvent::FtpsTested {
                    generation,
                    ok,
                    message,
                })
                .await;
        });
    }

    /// Loads and decodes both texts of a file pair (whole-file in memory is
    /// acceptable here: text diffing needs both sides anyway).
    pub fn load_file(&self, tab_id: String, pair: FilePair, left: &SideFs, right: &SideFs) {
        let events = self.events.clone();
        let left = left.clone();
        let right = right.clone();
        self.handle.spawn(async move {
            match load_pair(&left, &pair.left_path, &right, &pair.right_path).await {
                Ok(loaded) => {
                    let _ = events.send(UiEvent::FileLoaded { tab_id, loaded }).await;
                }
                Err(error) => {
                    let _ = events.send(UiEvent::FileLoadFailed { tab_id, error }).await;
                }
            }
        });
    }

    /// Writes one side's edited text back through the VFS.
    pub fn save_side(&self, tab_id: String, side: &SideFs, path: &str, text: String, left: bool) {
        let events = self.events.clone();
        let side = side.clone();
        let path = path.to_string();
        self.handle.spawn(async move {
            let error = write_text(&side, &path, &text)
                .await
                .err()
                .map(|e| e.to_string());
            let _ = events
                .send(UiEvent::FileSaved {
                    tab_id,
                    left,
                    error,
                })
                .await;
        });
    }

    /// Plans and applies a 2-way sync (copy/delete) for `rows`, then the
    /// app re-runs the comparison to refresh statuses.
    pub fn apply_row_sync(
        &self,
        tab_id: String,
        folder: &FolderTabState,
        rows: Vec<AlignedDirRow>,
        direction: SyncDirection,
    ) {
        let events = self.events.clone();
        let left = folder.left.clone();
        let right = folder.right.clone();
        let cancel = CancellationToken::new();
        self.handle.spawn(async move {
            let actions = plan_sync(&rows, direction);
            let result =
                apply_sync(left.fs, left.root, right.fs, right.root, &actions, &cancel).await;
            let (applied, error) = match result {
                Ok(applied) => (applied, None),
                Err(error) => (0, Some(error.to_string())),
            };
            let _ = events
                .send(UiEvent::RowSynced {
                    tab_id,
                    applied,
                    error,
                })
                .await;
        });
    }
}

/// Constructs the backend for one side. `FtpsFs::new` dials lazily, so the
/// FTPS path probes with a `list_dir` on the root to fail fast.
async fn materialize_side(config: &SideConfig) -> Result<SideFs, String> {
    match config.kind {
        SideKind::Local => Ok(SideFs {
            fs: Arc::new(LocalFs::new()),
            root: config.path.clone(),
            display_uri: config.path.clone(),
        }),
        SideKind::Ftps => {
            let fs = ftps_backend(config);
            let root = ftps_root(&config.path);
            fs.list_dir(&root)
                .await
                .map_err(|e| format!("{}:{} — {}", config.host, config.port, e))?;
            let display_uri = redact_uri(&format!(
                "ftps://{}@{}:{}/{}",
                config.username,
                config.host,
                config.port,
                config.path.trim_matches('/')
            ));
            Ok(SideFs {
                fs: Arc::new(fs),
                root,
                display_uri,
            })
        }
    }
}

/// Connection test for the dialog: reports what the server answered.
async fn probe_side(config: &SideConfig) -> Result<String, String> {
    match config.kind {
        SideKind::Local => {
            let fs = LocalFs::new();
            let entries = fs.list_dir(&config.path).await.map_err(|e| e.to_string())?;
            Ok(format!("로컬 폴더 (항목 {}개)", entries.len()))
        }
        SideKind::Ftps => {
            let fs = ftps_backend(config);
            let root = ftps_root(&config.path);
            let entries = fs.list_dir(&root).await.map_err(|e| e.to_string())?;
            Ok(format!(
                "{}:{} {} (항목 {}개)",
                config.host,
                config.port,
                if config.implicit_tls {
                    "암시적 TLS"
                } else {
                    "명시적 TLS"
                },
                entries.len()
            ))
        }
    }
}

fn ftps_backend(config: &SideConfig) -> FtpsFs {
    FtpsFs::new(
        FtpsConfig::new(
            &config.host,
            config.port,
            &config.username,
            &config.password,
        )
        .with_mode(if config.implicit_tls {
            FtpsMode::Implicit
        } else {
            FtpsMode::Explicit
        })
        .with_allow_invalid_certs(config.allow_invalid_certs)
        .with_max_connections(3),
    )
}

/// Normalizes the user-entered remote path to a `/`-prefixed absolute path.
fn ftps_root(path: &str) -> String {
    let trimmed = path.trim().trim_matches(['/', '\\']);
    if trimmed.is_empty() {
        "/".to_string()
    } else {
        format!("/{trimmed}")
    }
}

/// Placeholder side used when a session handshake fails — keeps the tab
/// addressable; the tab immediately shows the error instead.
fn broken_side(config: &SideConfig) -> SideFs {
    SideFs {
        fs: Arc::new(LocalFs::new()),
        root: config.path.clone(),
        display_uri: config.path.clone(),
    }
}

async fn load_pair(
    left: &SideFs,
    left_path: &str,
    right: &SideFs,
    right_path: &str,
) -> Result<LoadedText, String> {
    let (left_bytes, right_bytes) = tokio::try_join!(
        read_file(&left.fs, left_path),
        read_file(&right.fs, right_path)
    )?;
    let (left_encoding, left_text) = decode_lossy(&left_bytes);
    let (right_encoding, right_text) = decode_lossy(&right_bytes);
    Ok(LoadedText {
        left: left_text,
        right: right_text,
        left_binary: matches!(left_encoding, Encoding::Binary),
        right_binary: matches!(right_encoding, Encoding::Binary),
    })
}

async fn read_file(fs: &Arc<dyn FileSystem>, path: &str) -> Result<Vec<u8>, String> {
    let mut reader = fs.open_read_stream(path).await.map_err(|e| e.to_string())?;
    let mut bytes = Vec::new();
    reader
        .read_to_end(&mut bytes)
        .await
        .map_err(|e| format!("{path}: {e}"))?;
    Ok(bytes)
}

async fn write_text(side: &SideFs, path: &str, text: &str) -> Result<(), String> {
    let mut writer = side
        .fs
        .write_stream(path)
        .await
        .map_err(|e| e.to_string())?;
    writer
        .write_all(text.as_bytes())
        .await
        .map_err(|e| format!("{path}: {e}"))?;
    writer.flush().await.map_err(|e| format!("{path}: {e}"))?;
    writer
        .shutdown()
        .await
        .map_err(|e| format!("{path}: {e}"))?;
    Ok(())
}
