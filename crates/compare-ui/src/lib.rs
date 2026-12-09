//! # compare-ui
//!
//! Tabbed GUI application for RustCompare (Phase 4, `egui`/`eframe`).
//!
//! Layering (headless core ← egui shell):
//!
//! * [`state`] — workspace/tab state machine (UI-01, UI-03), egui-free.
//! * [`viewmodel`] — changed-group arithmetic + copy-merge (UI-04), egui-free.
//! * [`colors`] — diff color semantics (UI-02), egui-free.
//! * [`runner`] — tokio glue: folder compares, file loads, saves, FTPS
//!   probes, streaming events back to the UI thread.
//! * [`bridge_link`] — mirrors [`state::WorkspaceController`] into the
//!   `compare-ai-bridge` [`compare_ai_bridge::SharedState`].
//! * [`settings`] — persisted look-&-feel preferences (theme, editor font,
//!   editor text color) plus the egui glue that applies them live.
//! * [`history`] — persisted recent-session list for the new-session dialog
//!   (FTPS passwords are never written to disk).
//! * [`settings_dialog`]/[`app`]/[`folder_view`]/[`file_view`]/[`dialogs`]/
//!   [`widgets`] — the egui rendering layer.

pub mod app;
pub mod bridge_link;
pub mod colors;
pub mod dialogs;
pub mod file_view;
pub mod folder_view;
pub mod history;
pub mod runner;
pub mod settings;
pub mod settings_dialog;
pub mod state;
pub mod viewmodel;
pub mod widgets;

use std::time::Duration;

/// Native window default size.
const WINDOW_SIZE: [f32; 2] = [1500.0, 950.0];

/// Entry point: initializes logging + the tokio runtime, spawns the AI
/// bridge and runs the egui app until the window closes.
pub fn run() -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .compact()
        .init();

    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    let handle = runtime.handle().clone();

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("RustCompare")
            .with_inner_size(WINDOW_SIZE),
        ..Default::default()
    };
    let result = eframe::run_native(
        "RustCompare",
        options,
        Box::new(move |cc| {
            Ok(Box::new(app::RustCompareApp::new(cc, handle)) as Box<dyn eframe::App>)
        }),
    );

    // Give in-flight VFS writes a short grace period, then stop the runtime.
    runtime.shutdown_timeout(Duration::from_millis(800));
    result.map_err(Into::into)
}
