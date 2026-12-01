//! Integration tests for the compare-ai-bridge HTTP API.
//!
//! Requests run through `tower::ServiceExt::oneshot` against
//! [`compare_ai_bridge::server::router`] — no socket, no flaky ports. A
//! separate test drives the real listener via raw TCP to prove
//! `spawn` + loopback binding works end to end.

use axum::body::Body;
use axum::http::{Request, StatusCode};
use compare_ai_bridge::dto::ErrorResponse;
use compare_ai_bridge::server::router;
use compare_ai_bridge::{shared_state, SharedState, TabKind, TabSnapshot, WorkspaceState};
use compare_core::{AlignedDirRow, ChangeType, DiffHunk, DirDiffSummary, DirRowStatus};
use compare_vfs::{EntryKind, FileEntry};
use http_body_util::BodyExt;
use serde_json::Value;
use tower::ServiceExt;

// ---------------------------------------------------------------- helpers

fn file_entry(name: &str, uri: &str) -> FileEntry {
    FileEntry {
        name: name.to_string(),
        uri: uri.to_string(),
        kind: EntryKind::File,
        size: 12,
        modified: None,
    }
}

fn row(path: &str, status: DirRowStatus) -> AlignedDirRow {
    AlignedDirRow {
        relative_path: path.to_string(),
        left: Some(file_entry("a.txt", "file:///L/a.txt")),
        right: None,
        status,
    }
}

fn hunk(left: &str, right: &str) -> DiffHunk {
    DiffHunk {
        left_start: Some(1),
        left_lines: vec![left.to_string()],
        right_start: Some(1),
        right_lines: vec![right.to_string()],
        change: ChangeType::Modified,
        left_inline: vec![],
        right_inline: vec![],
    }
}

fn summary() -> DirDiffSummary {
    DirDiffSummary {
        total_rows: 3,
        identical: 1,
        modified: 1,
        left_only: 1,
        right_only: 0,
        type_mismatch: 0,
        errors: 0,
    }
}

/// Folder tab (left side FTPS with credentials, right side local) plus a
/// file tab with three hunks; the file tab is focused.
fn dummy_workspace() -> WorkspaceState {
    let mut ws = WorkspaceState::new();
    ws.open_tab(TabSnapshot::new(
        "folder-1",
        TabKind::Folder,
        "ftps://alice:s3cret@ftp.example.com:2121/srv",
        "C:\\data",
        summary(),
        Some(vec![
            row("same.txt", DirRowStatus::Identical),
            row("changed.txt", DirRowStatus::Modified),
            row("left-only.txt", DirRowStatus::LeftOnly),
        ]),
        None,
    ));
    ws.open_tab(TabSnapshot::new(
        "file-1",
        TabKind::File,
        "file:///L/changed.txt",
        "file:///R/changed.txt",
        DirDiffSummary::default(),
        None,
        Some(vec![hunk("old", "new"), hunk("a", "b"), hunk("x", "y")]),
    ));
    ws
}

async fn state_with(ws: WorkspaceState) -> SharedState {
    let state = shared_state();
    *state.write().await = ws;
    state
}

async fn get(app: axum::Router, uri: &str) -> (StatusCode, Value) {
    let response = app
        .oneshot(Request::builder().uri(uri).body(Body::empty()).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    let json = if bytes.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&bytes).unwrap()
    };
    (status, json)
}

async fn get_err(app: axum::Router, uri: &str) -> (StatusCode, ErrorResponse) {
    let response = app
        .oneshot(Request::builder().uri(uri).body(Body::empty()).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    (status, serde_json::from_slice(&bytes).unwrap())
}

// ------------------------------------------------------------------ tests

#[tokio::test]
async fn tabs_and_active_session_serialize_snake_case() {
    let app = router(state_with(dummy_workspace()).await);

    let (status, tabs) = get(app.clone(), "/tabs").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(tabs["active_tab_id"], "file-1");
    let list = tabs["tabs"].as_array().unwrap();
    assert_eq!(list.len(), 2);
    assert_eq!(list[0]["id"], "folder-1");
    assert_eq!(list[0]["kind"], "folder");
    assert_eq!(list[1]["kind"], "file");
    assert_eq!(list[0]["total_rows"], 3);
    assert_eq!(list[0]["identical"], 1);
    assert_eq!(list[0]["has_file_hunks"], false);
    assert_eq!(list[1]["has_file_hunks"], true);

    let (status, active) = get(app.clone(), "/session/active").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(active["tab_id"], "file-1");
    assert_eq!(active["kind"], "file");
    assert_eq!(active["left_uri"], "file:///L/changed.txt");
    assert_eq!(active["right_uri"], "file:///R/changed.txt");
    assert!(active["summary"].is_object());

    let (status, health) = get(app, "/health").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(health["status"], "ok");
    assert_eq!(health["service"], "compare-ai-bridge");
}

#[tokio::test]
async fn ftps_credentials_never_reach_responses() {
    let app = router(state_with(dummy_workspace()).await);

    let (status, tabs) = get(app.clone(), "/tabs").await;
    assert_eq!(status, StatusCode::OK);
    let body = tabs.to_string();
    assert!(!body.contains("s3cret"), "/tabs leaked password: {body}");
    assert!(
        body.contains("alice:***@ftp.example.com:2121"),
        "/tabs lost masked user: {body}"
    );

    let (status, active) = get(app.clone(), "/session/active").await;
    assert_eq!(status, StatusCode::OK);
    let body = active.to_string();
    assert!(
        !body.contains("s3cret"),
        "/session/active leaked password: {body}"
    );

    let (status, err) = get_err(app, "/session/dir-tree").await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(
        !err.message.contains("s3cret"),
        "/session/dir-tree leaked password: {}",
        err.message
    );
}

#[tokio::test]
async fn dir_tree_filters_and_pages() {
    let mut ws = WorkspaceState::new();
    ws.open_tab(TabSnapshot::new(
        "folder-1",
        TabKind::Folder,
        "file:///L",
        "file:///R",
        DirDiffSummary::default(),
        Some(vec![
            row("a", DirRowStatus::Identical),
            row("b", DirRowStatus::Identical),
            row("c", DirRowStatus::Identical),
            row("d", DirRowStatus::LeftOnly),
            row("e", DirRowStatus::LeftOnly),
            row("f", DirRowStatus::RightOnly),
            row("g", DirRowStatus::Modified),
            row("h", DirRowStatus::Modified),
            row("i", DirRowStatus::TypeMismatch),
            row("j", DirRowStatus::Error),
        ]),
        None,
    ));
    let app = router(state_with(ws).await);

    let (status, all) = get(app.clone(), "/session/dir-tree").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(all["filter"], "all");
    assert_eq!(all["total_matches"], 10);
    assert_eq!(all["rows"].as_array().unwrap().len(), 10);

    let (_, differing) = get(app.clone(), "/session/dir-tree?filter=differing").await;
    assert_eq!(differing["total_matches"], 4);

    let (_, missing) = get(app.clone(), "/session/dir-tree?filter=missing").await;
    assert_eq!(missing["total_matches"], 3);

    let (_, identical) = get(app.clone(), "/session/dir-tree?filter=identical").await;
    assert_eq!(identical["total_matches"], 3);

    let (_, page) = get(
        app.clone(),
        "/session/dir-tree?filter=identical&page=1&size=2",
    )
    .await;
    assert_eq!(page["page"], 1);
    assert_eq!(page["page_size"], 2);
    assert_eq!(page["total_matches"], 3);
    assert_eq!(page["rows"].as_array().unwrap().len(), 1);

    let (status, err) = get_err(app, "/session/dir-tree?filter=bogus").await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(err.error, "invalid_filter");
}

#[tokio::test]
async fn file_diff_pagination_and_kind_guards() {
    let mut ws = WorkspaceState::new();
    ws.open_tab(TabSnapshot::new(
        "file-1",
        TabKind::File,
        "file:///L/a.txt",
        "file:///R/a.txt",
        DirDiffSummary::default(),
        None,
        Some(
            (0..25)
                .map(|i| hunk(&format!("l{i}"), &format!("r{i}")))
                .collect(),
        ),
    ));
    let app = router(state_with(ws).await);

    let (status, all) = get(app.clone(), "/session/file-diff").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(all["total_hunks"], 25);
    assert_eq!(all["hunks"].as_array().unwrap().len(), 25);
    assert_eq!(all["page_size"], 100);

    let (_, p1) = get(app.clone(), "/session/file-diff?page=1&size=10").await;
    assert_eq!(p1["page"], 1);
    assert_eq!(p1["page_size"], 10);
    assert_eq!(p1["total_hunks"], 25);
    let h = p1["hunks"].as_array().unwrap();
    assert_eq!(h.len(), 10);
    assert_eq!(h[0]["left_lines"][0], "l10");

    let (_, p3) = get(app.clone(), "/session/file-diff?page=2&size=10").await;
    assert_eq!(p3["hunks"].as_array().unwrap().len(), 5);

    let (_, p4) = get(app.clone(), "/session/file-diff?page=3&size=10").await;
    assert_eq!(p4["hunks"].as_array().unwrap().len(), 0);

    let (_, clamped) = get(app.clone(), "/session/file-diff?size=1000").await;
    assert_eq!(clamped["page_size"], 500);

    let response = app
        .oneshot(
            Request::builder()
                .uri("/session/file-diff?page=notanumber")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn session_endpoints_guard_tab_kinds_and_empty_state() {
    let empty = router(state_with(WorkspaceState::new()).await);
    for uri in ["/session/active", "/session/dir-tree", "/session/file-diff"] {
        let (status, err) = get_err(empty.clone(), uri).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{uri}");
        assert_eq!(err.error, "no_active_tab", "{uri}");
    }

    let mut ws = WorkspaceState::new();
    ws.open_tab(TabSnapshot::new(
        "file-only",
        TabKind::File,
        "file:///L",
        "file:///R",
        DirDiffSummary::default(),
        None,
        Some(vec![hunk("a", "b")]),
    ));
    let file_app = router(state_with(ws).await);
    let (status, err) = get_err(file_app, "/session/dir-tree").await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(err.error, "not_folder_tab");

    let mut ws = WorkspaceState::new();
    ws.open_tab(TabSnapshot::new(
        "folder-only",
        TabKind::Folder,
        "file:///L",
        "file:///R",
        summary(),
        Some(vec![row("a", DirRowStatus::Identical)]),
        None,
    ));
    let folder_app = router(state_with(ws).await);
    let (status, err) = get_err(folder_app, "/session/file-diff").await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(err.error, "not_file_tab");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn live_server_serves_http_on_loopback() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let addr = compare_ai_bridge::server::spawn(state_with(dummy_workspace()).await, 0)
        .await
        .unwrap();
    assert!(
        addr.ip().is_loopback(),
        "spawn must bind loopback only: {addr}"
    );

    let mut stream = tokio::net::TcpStream::connect(addr).await.unwrap();
    stream
        .write_all(b"GET /health HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n")
        .await
        .unwrap();
    let mut buf = Vec::new();
    stream.read_to_end(&mut buf).await.unwrap();
    let text = String::from_utf8_lossy(&buf);
    assert!(text.starts_with("HTTP/1.1 200 OK"), "response: {text}");
    assert!(text.contains("\"status\":\"ok\""), "response: {text}");
    assert!(
        !text.contains("s3cret"),
        "raw credential leaked over the wire"
    );
}
