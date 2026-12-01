//! Mirrors the UI workspace state into the `compare-ai-bridge`
//! [`compare_ai_bridge::SharedState`] so external AI agents can inspect the
//! live GUI state (agents.md §4.C).
//!
//! The UI thread builds a plain [`WorkspaceState`] snapshot synchronously
//! (URIs are already redacted in [`crate::state::SideFs::display_uri`]) and
//! hands it to a dedicated worker task — no `block_on` on the UI thread.

use compare_ai_bridge::{SharedState, TabKind, TabSnapshot, WorkspaceState};
use compare_core::{diff_hunks, TextDiffOptions};
use tokio::sync::mpsc;

use crate::state::{TabContent, WorkspaceController};

/// Handle to the running bridge plus its worker channel.
pub struct BridgeLink {
    state: SharedState,
    tx: mpsc::Sender<WorkspaceState>,
}

impl BridgeLink {
    /// Spawns the bridge HTTP server and the snapshot worker.
    pub fn spawn(handle: &tokio::runtime::Handle, port: u16) -> Self {
        let state = compare_ai_bridge::shared_state();
        let (tx, mut rx) = mpsc::channel::<WorkspaceState>(32);
        let server_state = state.clone();
        handle.spawn(async move {
            match compare_ai_bridge::server::spawn(server_state, port).await {
                Ok(addr) => tracing::info!("AI bridge listening on {addr}"),
                Err(error) => tracing::error!("AI bridge failed to start: {error}"),
            }
        });
        let worker_state = state.clone();
        handle.spawn(async move {
            while let Some(snapshot) = rx.recv().await {
                *worker_state.write().await = snapshot;
            }
        });
        Self { state, tx }
    }

    /// Bound `SharedState` (for tests / status display).
    pub fn shared(&self) -> &SharedState {
        &self.state
    }

    /// Pushes the current workspace snapshot (non-blocking; drops the frame
    /// when the worker is busy rather than stalling the UI).
    pub fn publish(&self, controller: &WorkspaceController) {
        let snapshot = build_workspace_state(controller);
        let _ = self.tx.try_send(snapshot);
    }
}

/// Builds the bridge-visible state: every tab becomes a redacted
/// [`TabSnapshot`]; the focused tab becomes `active_tab_id`.
pub fn build_workspace_state(controller: &WorkspaceController) -> WorkspaceState {
    let mut ws = WorkspaceState::new();
    for tab in controller.tabs() {
        let snapshot = match &tab.content {
            TabContent::Folder(folder) => TabSnapshot::new(
                tab.id.clone(),
                TabKind::Folder,
                folder.left.display_uri.clone(),
                folder.right.display_uri.clone(),
                folder.summary,
                Some(folder.rows.clone()),
                None,
            ),
            TabContent::File(file) => {
                let options = TextDiffOptions {
                    rules: file.rules,
                    ..TextDiffOptions::default()
                };
                let hunks = diff_hunks(&file.left_text, &file.right_text, &options, 3);
                TabSnapshot::new(
                    tab.id.clone(),
                    TabKind::File,
                    file.left.display_uri.clone(),
                    file.right.display_uri.clone(),
                    compare_core::DirDiffSummary::default(),
                    None,
                    Some(hunks),
                )
            }
        };
        ws.tabs.push(snapshot);
    }
    ws.active_tab_id = controller.active_id().cloned();
    ws
}
