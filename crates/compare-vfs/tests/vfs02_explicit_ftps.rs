//! VFS-02: Explicit FTPS (`AUTH TLS`) against an in-process mock server.
//! VFS-04: TLS certificate validation policy (strict vs. self-signed allowed).
//!
//! The mock server is libunftp configured with `.ftps(cert, key)` and a
//! self-signed rcgen certificate; the client is `FtpsFs` (suppaftp +
//! native-tls), exercising the real handshake, passive data channels and
//! streaming paths end to end.

mod support;

use compare_vfs::{EntryKind, FileSystem, FtpsFs, VfsError};
use support::{client_config, deterministic_pattern, read_stream_to_vec, write_stream_all};

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn vfs02_explicit_tls_list_stat_and_streams() {
    let server = support::spawn_mock_ftps_server_in(30000..=30100).await;
    server.seed_file("hello.txt", b"hello ftps");
    server.seed_file("big.bin", &deterministic_pattern(200 * 1024));

    let fs = FtpsFs::new(client_config(server.port, 4));

    // --- directory listing -------------------------------------------------
    let entries = fs.list_dir("/").await.expect("list root over AUTH TLS");
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0].name, "big.bin");
    assert_eq!(entries[0].kind, EntryKind::File);
    assert_eq!(entries[0].size, 200 * 1024u64);
    assert_eq!(entries[1].name, "hello.txt");
    for entry in &entries {
        assert!(
            entry.uri.starts_with("ftps://anonymous:***@127.0.0.1:"),
            "credentials must be redacted, got: {}",
            entry.uri
        );
        assert!(
            !entry.uri.contains("rustcompare-test"),
            "raw password leaked"
        );
    }

    // --- stat file & directory --------------------------------------------
    let file_stat = fs.stat("/hello.txt").await.expect("stat file");
    assert_eq!(file_stat.kind, EntryKind::File);
    assert_eq!(file_stat.size, 10);

    let dir_stat = fs.stat("/").await.expect("stat root directory");
    assert_eq!(dir_stat.kind, EntryKind::Directory);

    // --- read streams ------------------------------------------------------
    let small = read_stream_to_vec(fs.open_read_stream("/hello.txt").await.expect("open read"))
        .await
        .expect("read small file");
    assert_eq!(small, b"hello ftps");

    let big = read_stream_to_vec(fs.open_read_stream("/big.bin").await.expect("open read"))
        .await
        .expect("read big file");
    assert_eq!(big, deterministic_pattern(200 * 1024));

    // --- write stream (uploaded content must land on the server root) ------
    write_stream_all(
        fs.write_stream("/uploaded.txt").await.expect("open write"),
        b"uploaded via explicit ftps",
    )
    .await
    .expect("upload file");
    assert_eq!(
        std::fs::read(server.root.join("uploaded.txt")).expect("uploaded file exists"),
        b"uploaded via explicit ftps"
    );

    // --- create_dir_all ----------------------------------------------------
    fs.create_dir_all("/nested/deeper/dir")
        .await
        .expect("mkdirs over ftps");
    assert!(server.root.join("nested/deeper/dir").is_dir());

    // --- remove_file & NotFound semantics ----------------------------------
    fs.remove_file("/uploaded.txt").await.expect("remove file");
    match fs.open_read_stream("/uploaded.txt").await {
        Err(VfsError::NotFound { .. }) => {}
        other => panic!("removed file must be gone, got {:?}", other.err()),
    }

    let err = fs.list_dir("/does-not-exist").await;
    assert!(
        matches!(err, Err(VfsError::NotFound { .. })),
        "missing directory must yield NotFound, got {err:?}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn vfs04_strict_tls_rejects_self_signed_certificate() {
    let server = support::spawn_mock_ftps_server_in(30700..=30800).await;
    let config = client_config(server.port, 1).with_allow_invalid_certs(false);
    let fs = FtpsFs::new(config);

    let err = fs.list_dir("/").await;
    assert!(
        matches!(err, Err(VfsError::Tls(_))),
        "strict TLS must reject the self-signed certificate, got {err:?}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn vfs04_allow_invalid_certs_accepts_self_signed_certificate() {
    let server = support::spawn_mock_ftps_server_in(30900..=31000).await;
    server.seed_file("hello.txt", b"x");
    let config = client_config(server.port, 1).with_allow_invalid_certs(true);
    let fs = FtpsFs::new(config);

    let entries = fs
        .list_dir("/")
        .await
        .expect("relaxed TLS policy must accept the self-signed certificate");
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].name, "hello.txt");
}
