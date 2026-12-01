//! localhost-only HTTP JSON server exposing the shared [`WorkspaceState`].
//!
//! Endpoints (agents.md §4.C.2):
//!
//! | Route | MCP tool mapping (follow-up) | Response |
//! |---|---|---|
//! | `GET /health` | — | [`HealthResponse`] |
//! | `GET /tabs` | `list_open_tabs` | [`TabsResponse`] |
//! | `GET /session/active` | `get_active_comparison` | [`ActiveSessionResponse`] |
//! | `GET /session/dir-tree` | `list_directory_diffs` | [`DirTreeResponse`] |
//! | `GET /session/file-diff` | `get_file_diff_hunks` | [`FileDiffResponse`] |
//!
//! The bind host is a compile-time constant ([`BRIDGE_HOST`]); [`spawn`]
//! takes a port only, so the server can never be exposed beyond loopback.
//! Responses never contain raw credentials: tab URIs are redacted inside
//! [`crate::TabSnapshot`] before they can be serialized.

use std::net::SocketAddr;
use std::ops::Range;

use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Json, Response};
use axum::routing::get;
use axum::Router;
use compare_core::{AlignedDirRow, DirRowStatus};
use serde::Deserialize;
use tokio::net::TcpListener;

use crate::dto::{
    ActiveSessionResponse, DirTreeResponse, ErrorResponse, FileDiffResponse, HealthResponse,
    TabSummaryDto, TabsResponse,
};
use crate::{SharedState, TabSnapshot};

/// Host the bridge binds to — loopback by design (agents.md §4.C.3).
pub const BRIDGE_HOST: &str = "127.0.0.1";

/// Default port (agents.md §4.C.1).
pub const DEFAULT_PORT: u16 = 49152;

/// Items per page when the client sends no `size`.
pub const DEFAULT_PAGE_SIZE: u64 = 100;

/// Hard cap of items per page (protects AI context windows).
pub const MAX_PAGE_SIZE: u64 = 500;

/// Consecutive ports probed (port, +1, ...) when the requested one is busy.
pub const PORT_PROBE_COUNT: u16 = 10;

/// Server startup failure.
#[derive(Debug, thiserror::Error)]
pub enum BridgeError {
    /// Every candidate port failed to bind.
    #[error("failed to bind {host} ports {port}..{last_port}: {source}")]
    Bind {
        host: &'static str,
        port: u16,
        last_port: u16,
        #[source]
        source: std::io::Error,
    },

    /// Socket-level failure (e.g. querying the bound address).
    #[error("socket error: {0}")]
    Io(#[from] std::io::Error),
}

/// Builds the bridge router for `state` (used directly by tests; [`spawn`]
/// serves it over a real listener).
pub fn router(state: SharedState) -> Router {
    Router::new()
        .route("/health", get(health))
        .route("/tabs", get(tabs))
        .route("/session/active", get(active_session))
        .route("/session/dir-tree", get(dir_tree))
        .route("/session/file-diff", get(file_diff))
        .with_state(state)
}

/// Binds `127.0.0.1:port` (probing the next [`PORT_PROBE_COUNT`] - 1 ports
/// when busy) and serves the router in a background task.
///
/// Returns the actual bound address — pass `0` to let the OS assign an
/// ephemeral port.
pub async fn spawn(state: SharedState, port: u16) -> Result<SocketAddr, BridgeError> {
    let mut last_err = None;
    let mut listener = None;
    for i in 0..PORT_PROBE_COUNT {
        let candidate = port.saturating_add(i);
        match TcpListener::bind((BRIDGE_HOST, candidate)).await {
            Ok(l) => {
                listener = Some(l);
                break;
            }
            Err(err) => last_err = Some(err),
        }
    }
    let Some(listener) = listener else {
        let Some(source) = last_err else {
            return Err(BridgeError::Io(std::io::Error::other(
                "no candidate port could be probed",
            )));
        };
        return Err(BridgeError::Bind {
            host: BRIDGE_HOST,
            port,
            last_port: port.saturating_add(PORT_PROBE_COUNT - 1),
            source,
        });
    };
    let addr = listener.local_addr()?;
    tracing::info!(%addr, "compare-ai-bridge listening");
    let app = router(state);
    tokio::spawn(async move {
        if let Err(err) = axum::serve(listener, app).await {
            tracing::error!(error = %err, "bridge server terminated");
        }
    });
    Ok(addr)
}

async fn health() -> Json<HealthResponse> {
    Json(HealthResponse {
        status: "ok",
        service: "compare-ai-bridge",
        version: env!("CARGO_PKG_VERSION"),
    })
}

fn error_response(status: StatusCode, code: &str, message: impl Into<String>) -> Response {
    (
        status,
        Json(ErrorResponse {
            error: code.to_string(),
            message: message.into(),
        }),
    )
        .into_response()
}

async fn tabs(State(state): State<SharedState>) -> Response {
    let ws = state.read().await;
    Json(TabsResponse {
        active_tab_id: ws.active_tab_id.clone(),
        tabs: ws.tabs.iter().map(TabSummaryDto::from_snapshot).collect(),
    })
    .into_response()
}

/// Clones the focused tab snapshot, or `None` when nothing is focused
/// (callers translate that into the standard `404 no_active_tab` response).
async fn active_tab_snapshot(state: &SharedState) -> Option<TabSnapshot> {
    let ws = state.read().await;
    ws.active_tab().cloned()
}

async fn active_session(State(state): State<SharedState>) -> Response {
    let Some(tab) = active_tab_snapshot(&state).await else {
        return error_response(
            StatusCode::NOT_FOUND,
            "no_active_tab",
            "no tab is currently focused",
        );
    };
    Json(ActiveSessionResponse {
        tab_id: tab.id().clone(),
        kind: tab.kind(),
        left_uri: tab.left_uri().to_string(),
        right_uri: tab.right_uri().to_string(),
        summary: *tab.summary(),
    })
    .into_response()
}

/// Query parameters shared by the paging endpoints.
#[derive(Debug, Default, Deserialize)]
pub struct PageQuery {
    /// `all` (default) / `identical` / `missing` / `differing` — dir-tree only.
    pub filter: Option<String>,
    /// 0-based page index.
    pub page: Option<u64>,
    /// Items per page (clamped to `[1, MAX_PAGE_SIZE]`).
    pub size: Option<u64>,
}

/// Row filter requested for `/session/dir-tree`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RowFilter {
    All,
    Identical,
    Missing,
    Differing,
}

impl RowFilter {
    fn parse(raw: Option<&str>) -> Result<RowFilter, String> {
        match raw.map(str::to_ascii_lowercase).as_deref() {
            None | Some("all") => Ok(RowFilter::All),
            Some("identical") => Ok(RowFilter::Identical),
            Some("missing") => Ok(RowFilter::Missing),
            Some("differing") => Ok(RowFilter::Differing),
            Some(other) => Err(other.to_string()),
        }
    }

    fn name(self) -> &'static str {
        match self {
            RowFilter::All => "all",
            RowFilter::Identical => "identical",
            RowFilter::Missing => "missing",
            RowFilter::Differing => "differing",
        }
    }

    fn matches(self, status: DirRowStatus) -> bool {
        match self {
            RowFilter::All => true,
            RowFilter::Identical => status == DirRowStatus::Identical,
            RowFilter::Missing => {
                matches!(status, DirRowStatus::LeftOnly | DirRowStatus::RightOnly)
            }
            RowFilter::Differing => matches!(
                status,
                DirRowStatus::Modified | DirRowStatus::TypeMismatch | DirRowStatus::Error
            ),
        }
    }
}

/// Normalizes page/size and resolves the `[start, end)` slice bounds for a
/// collection of `total` items (0-based pages, out-of-range pages empty).
fn page_bounds(page: Option<u64>, size: Option<u64>, total: usize) -> (u64, u64, Range<usize>) {
    let size = size.unwrap_or(DEFAULT_PAGE_SIZE).clamp(1, MAX_PAGE_SIZE);
    let page = page.unwrap_or(0);
    let total = total as u64;
    let start = page.saturating_mul(size).min(total);
    let end = start.saturating_add(size).min(total);
    (page, size, start as usize..end as usize)
}

async fn dir_tree(State(state): State<SharedState>, Query(query): Query<PageQuery>) -> Response {
    let Some(tab) = active_tab_snapshot(&state).await else {
        return error_response(
            StatusCode::NOT_FOUND,
            "no_active_tab",
            "no tab is currently focused",
        );
    };
    let Some(rows) = tab.dir_rows() else {
        return error_response(
            StatusCode::BAD_REQUEST,
            "not_folder_tab",
            "the active tab is a file comparison; /session/dir-tree needs a folder tab",
        );
    };
    let filter = match RowFilter::parse(query.filter.as_deref()) {
        Ok(filter) => filter,
        Err(bad) => {
            return error_response(
                StatusCode::BAD_REQUEST,
                "invalid_filter",
                format!("unknown filter '{bad}' (expected all|identical|missing|differing)"),
            )
        }
    };
    let filtered: Vec<&AlignedDirRow> = rows
        .iter()
        .filter(|row| filter.matches(row.status))
        .collect();
    let (page, size, range) = page_bounds(query.page, query.size, filtered.len());
    Json(DirTreeResponse {
        tab_id: tab.id().clone(),
        filter: filter.name().to_string(),
        page,
        page_size: size,
        total_matches: filtered.len() as u64,
        rows: filtered[range].iter().map(|row| (*row).clone()).collect(),
    })
    .into_response()
}

async fn file_diff(State(state): State<SharedState>, Query(query): Query<PageQuery>) -> Response {
    let Some(tab) = active_tab_snapshot(&state).await else {
        return error_response(
            StatusCode::NOT_FOUND,
            "no_active_tab",
            "no tab is currently focused",
        );
    };
    let Some(hunks) = tab.file_hunks() else {
        return error_response(
            StatusCode::BAD_REQUEST,
            "not_file_tab",
            "the active tab is a folder comparison; /session/file-diff needs a file tab",
        );
    };
    let (page, size, range) = page_bounds(query.page, query.size, hunks.len());
    Json(FileDiffResponse {
        tab_id: tab.id().clone(),
        page,
        page_size: size,
        total_hunks: hunks.len(),
        hunks: hunks[range].to_vec(),
    })
    .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filter_parse_accepts_known_names_and_rejects_others() {
        assert_eq!(RowFilter::parse(None), Ok(RowFilter::All));
        assert_eq!(RowFilter::parse(Some("ALL")), Ok(RowFilter::All));
        assert_eq!(
            RowFilter::parse(Some("identical")),
            Ok(RowFilter::Identical)
        );
        assert_eq!(RowFilter::parse(Some("Missing")), Ok(RowFilter::Missing));
        assert_eq!(
            RowFilter::parse(Some("differing")),
            Ok(RowFilter::Differing)
        );
        assert!(RowFilter::parse(Some("weird")).is_err());
        assert!(RowFilter::parse(Some("")).is_err());
    }

    #[test]
    fn filter_matches_status_families() {
        let statuses = [
            DirRowStatus::Identical,
            DirRowStatus::Modified,
            DirRowStatus::LeftOnly,
            DirRowStatus::RightOnly,
            DirRowStatus::TypeMismatch,
            DirRowStatus::Error,
        ];
        let matching = |f: RowFilter| statuses.iter().filter(|s| f.matches(**s)).count();
        assert_eq!(matching(RowFilter::All), 6);
        assert_eq!(matching(RowFilter::Identical), 1);
        assert_eq!(matching(RowFilter::Missing), 2);
        assert_eq!(matching(RowFilter::Differing), 3);
    }

    #[test]
    fn page_bounds_defaults_clamps_and_slices() {
        let (page, size, range) = page_bounds(None, None, 25);
        assert_eq!((page, size), (0, 100));
        assert_eq!(range, 0..25);

        let (_, size, range) = page_bounds(Some(1), Some(10), 25);
        assert_eq!(size, 10);
        assert_eq!(range, 10..20);

        let (_, _, range) = page_bounds(Some(2), Some(10), 25);
        assert_eq!(range, 20..25);

        let (_, _, range) = page_bounds(Some(3), Some(10), 25);
        assert_eq!(range, 25..25);

        let (_, size, _) = page_bounds(Some(0), Some(1_000), 25);
        assert_eq!(size, MAX_PAGE_SIZE);

        let (_, size, _) = page_bounds(Some(0), Some(0), 25);
        assert_eq!(size, 1);

        let (_, _, range) = page_bounds(Some(7), Some(1_000), 25);
        assert_eq!(range, 25..25);
    }
}
