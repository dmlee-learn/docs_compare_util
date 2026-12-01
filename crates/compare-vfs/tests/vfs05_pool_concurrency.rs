//! VFS-05: Connection-pool concurrency.
//!
//! 50 concurrent file-read requests against a deterministic sequential-port mock FTPS server
//! with the pool limited to 3 connections: the semaphore must cap concurrently checked-out
//! connections at 3, every transfer must return the exact expected bytes, and all connections
//! must be handed back afterwards.
//!
//! The libunftp-based mock (`support::spawn_mock_ftps_server_in`) is deliberately NOT used
//! here: it selects passive data ports at random and binds them with `SO_REUSEADDR`, which on
//! Windows lets two concurrent listeners share one port — with ~100 overlapping PASV
//! round-trips a data connection then gets misrouted, surfacing as `os error 10054` during the
//! data-channel TLS handshake or as a transfer that never completes (see
//! `support/sequential.rs`). The sequential mock makes a collision impossible.
//!
//! Fast-iteration knobs (defaults keep the VFS-05 spec values):
//! * `VFS05_REQUESTS` — number of concurrent read requests (default 50).
//! * `VFS05_TASK_TIMEOUT_SECS` — per-request watchdog (default 20 s): a request that does
//!   not finish panics with its path, failing the test in seconds instead of hanging
//!   until the 120 s outer bound.
//! * `VFS_MOCK_TRACE=0` — silence the mock server's per-command wire trace (stderr).
//! * `VFS_CLIENT_TRACE=1` — enable client-side step traces (pool acquire/park,
//!   pre-flight LIST, RETR, EOF, release) on stderr for diagnosing stalls.

mod support;

use std::sync::Arc;
use std::time::Duration;

use compare_vfs::{FileSystem, FtpsFs};
use support::{client_config, deterministic_pattern, read_stream_to_vec};

const REQUESTS: usize = 50;
const POOL_LIMIT: usize = 3;

/// Per-request watchdog bound (see the header for the env override).
fn task_timeout() -> Duration {
    let secs = std::env::var("VFS05_TASK_TIMEOUT_SECS")
        .ok()
        .and_then(|raw| raw.parse().ok())
        .unwrap_or(20);
    Duration::from_secs(secs)
}

/// Number of concurrent read requests (see the header for the env override).
fn request_count() -> usize {
    std::env::var("VFS05_REQUESTS")
        .ok()
        .and_then(|raw| raw.parse().ok())
        .unwrap_or(REQUESTS)
        .max(1)
}

/// Client-side step trace, keyed on the same env switch as the library's
/// `client_trace` (`VFS_CLIENT_TRACE=1` enables both; default off).
fn ctrace(message: &str) {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if *ENABLED.get_or_init(|| {
        std::env::var("VFS_CLIENT_TRACE")
            .map(|v| v == "1")
            .unwrap_or(false)
    }) {
        eprintln!("[vfs-test] {message}");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn vfs05_pool_caps_concurrent_connections_at_the_limit() {
    let requests = request_count();
    let server = support::spawn_sequential_ftps_server_in(30400..=30600).await;
    let expected: Vec<Vec<u8>> = (0..requests)
        .map(|i| deterministic_pattern(2048 + i))
        .collect();
    for (i, data) in expected.iter().enumerate() {
        server.seed_file(&format!("f{i:02}.txt"), data);
    }

    let fs = Arc::new(FtpsFs::new(client_config(server.port, POOL_LIMIT)));

    let run = async {
        let mut set = tokio::task::JoinSet::new();
        for (i, data) in expected.iter().enumerate() {
            let fs = Arc::clone(&fs);
            let path = format!("/f{i:02}.txt");
            let expected = data.clone();
            set.spawn(async move {
                tokio::time::timeout(task_timeout(), async {
                    ctrace(&format!("{path}: open_read_stream begin"));
                    let stream = fs.open_read_stream(&path).await.expect("open read stream");
                    // Sample while the lease is still checked out.
                    let active_sample = fs.pool_stats().active;
                    ctrace(&format!(
                        "{path}: stream ready (active={active_sample}); reading to EOF"
                    ));
                    let content = read_stream_to_vec(stream).await.expect("read to end");
                    ctrace(&format!("{path}: read {} bytes; verifying", content.len()));
                    assert_eq!(content, expected, "content mismatch for {path}");
                    ctrace(&format!("{path}: verified; releasing connection"));
                    active_sample
                })
                .await
                .unwrap_or_else(|_| {
                    panic!(
                        "request for {path} did not complete within {:?}",
                        task_timeout()
                    )
                })
            });
        }

        let mut max_observed_active = 0usize;
        while let Some(joined) = set.join_next().await {
            let active_sample = joined.expect("task completes");
            max_observed_active = max_observed_active.max(active_sample);
        }
        max_observed_active
    };

    // Fail fast instead of hanging forever: a timeout here means a data connection was lost or
    // mispaired (the exact regression the sequential-port mock rules out).
    let max_observed_active = tokio::time::timeout(Duration::from_secs(120), run)
        .await
        .expect("vfs05 must complete: a data connection was lost or mispaired");

    let stats = fs.pool_stats();
    assert!(
        max_observed_active <= POOL_LIMIT,
        "observed {max_observed_active} concurrent connections, limit is {POOL_LIMIT}"
    );
    assert!(
        stats.peak_active <= POOL_LIMIT,
        "peak active exceeds the limit: {stats:?}"
    );
    assert!(
        stats.peak_live <= POOL_LIMIT,
        "peak live exceeds the limit: {stats:?}"
    );
    assert_eq!(stats.active, 0, "all leases returned after completion");
    assert!(
        stats.live <= POOL_LIMIT,
        "parked connections leaked: {stats:?}"
    );
}
