//! VFS-03: Implicit FTPS — TLS from the first control byte (default port 990
//! in production; here an ephemeral port).
//!
//! The test fronts an explicit-FTPS libunftp server with a TLS proxy
//! ([`support::spawn_implicit_tls_proxy`]) and connects `FtpsFs` in
//! [`compare_vfs::FtpsMode::Implicit`]: the control channel is TLS on the
//! front leg, data channels talk TLS directly to the backend's data ports.

mod support;

use compare_vfs::{FileSystem, FtpsFs, FtpsMode};
use support::{client_config, read_stream_to_vec, write_stream_all};

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn vfs03_implicit_tls_list_read_and_write() {
    let server = support::spawn_mock_ftps_server_in(30200..=30300).await;
    server.seed_file("seed.txt", b"implicit ftps seed");

    let front_port = support::spawn_implicit_tls_proxy(server.port).await;
    let config = client_config(front_port, 2).with_mode(FtpsMode::Implicit);
    let fs = FtpsFs::new(config);

    // --- directory listing over implicit TLS --------------------------------
    let entries = fs.list_dir("/").await.expect("list over implicit TLS");
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].name, "seed.txt");
    assert_eq!(entries[0].size, 18);
    assert!(
        entries[0]
            .uri
            .starts_with("ftps://anonymous:***@127.0.0.1:"),
        "credentials must be redacted, got: {}",
        entries[0].uri
    );

    // --- download stream -----------------------------------------------------
    let content = read_stream_to_vec(fs.open_read_stream("/seed.txt").await.expect("open read"))
        .await
        .expect("read seed file");
    assert_eq!(content, b"implicit ftps seed");

    // --- upload stream -------------------------------------------------------
    write_stream_all(
        fs.write_stream("/out.txt").await.expect("open write"),
        b"uploaded via implicit ftps",
    )
    .await
    .expect("upload over implicit TLS");
    assert_eq!(
        std::fs::read(server.root.join("out.txt")).expect("uploaded file exists"),
        b"uploaded via implicit ftps"
    );

    // --- second transfer reuses a pooled connection cleanly ------------------
    let again = read_stream_to_vec(fs.open_read_stream("/out.txt").await.expect("open read 2"))
        .await
        .expect("read uploaded file");
    assert_eq!(again, b"uploaded via implicit ftps");

    let stats = fs.pool_stats();
    assert_eq!(stats.active, 0, "all connections returned after completion");
}
