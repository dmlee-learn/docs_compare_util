//! VFS-01: Local filesystem listing & streaming.
//!
//! Covers accurate metadata (`size`, `modified`, kind), redacted `file://`
//! URIs, 64 KiB chunked streaming in both directions, and the mutation
//! helpers (`create_dir_all`, `remove_file`).

use std::path::Path;

use tokio::io::AsyncReadExt;

use compare_vfs::{EntryKind, FileSystem, LocalFs, VfsError, STREAM_BUF_SIZE};

fn write_test_file(dir: &Path, name: &str, contents: &[u8]) {
    std::fs::write(dir.join(name), contents).expect("write test file");
}

#[tokio::test]
async fn lists_and_stats_a_nested_tree() {
    let dir = tempfile::tempdir().expect("temp dir");
    std::fs::create_dir(dir.path().join("sub")).expect("mkdir sub");
    write_test_file(dir.path(), "alpha.txt", b"hello");
    write_test_file(&dir.path().join("sub"), "beta.bin", &[7u8; 4096]);

    let fs = LocalFs::new();

    let entries = fs
        .list_dir(dir.path().to_str().expect("utf-8 path"))
        .await
        .expect("list root");
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0].name, "alpha.txt");
    assert_eq!(entries[0].kind, EntryKind::File);
    assert_eq!(entries[0].size, 5);
    assert!(entries[0].uri.ends_with("/alpha.txt"));
    assert_eq!(entries[1].name, "sub");
    assert_eq!(entries[1].kind, EntryKind::Directory);
    assert!(entries[1].uri.starts_with("file:///"));

    let sub_entries = fs
        .list_dir(dir.path().join("sub").to_str().expect("utf-8 path"))
        .await
        .expect("list sub");
    assert_eq!(sub_entries.len(), 1);
    assert_eq!(sub_entries[0].name, "beta.bin");
    assert_eq!(sub_entries[0].kind, EntryKind::File);
    assert_eq!(sub_entries[0].size, 4096);

    let file_stat = fs
        .stat(dir.path().join("alpha.txt").to_str().expect("utf-8 path"))
        .await
        .expect("stat file");
    assert_eq!(file_stat.kind, EntryKind::File);
    assert_eq!(file_stat.size, 5);
    assert!(file_stat.modified.is_some());

    let dir_stat = fs
        .stat(dir.path().join("sub").to_str().expect("utf-8 path"))
        .await
        .expect("stat dir");
    assert_eq!(dir_stat.kind, EntryKind::Directory);

    match fs
        .stat(dir.path().join("missing.txt").to_str().expect("utf-8 path"))
        .await
    {
        Err(VfsError::NotFound { .. }) => {}
        other => panic!("stat of a missing path must fail, got {:?}", other.err()),
    }
}

#[tokio::test]
async fn streams_a_large_file_in_chunks() {
    let dir = tempfile::tempdir().expect("temp dir");
    // Three full 64 KiB chunks plus a one-byte tail: more than one buffer, odd
    // size, so chunk-crossing logic is exercised.
    let expected: Vec<u8> = (0..(STREAM_BUF_SIZE * 3 + 1))
        .map(|i| (i % 251) as u8)
        .collect();
    write_test_file(dir.path(), "big.bin", &expected);

    let fs = LocalFs::new();
    let mut stream = fs
        .open_read_stream(dir.path().join("big.bin").to_str().expect("utf-8 path"))
        .await
        .expect("open read stream");

    // Read with a small buffer to cross the 64 KiB internal chunks many times.
    let mut got = Vec::new();
    let mut buf = [0u8; 8192];
    loop {
        let read = stream.read(&mut buf).await.expect("read chunk");
        if read == 0 {
            break;
        }
        got.extend_from_slice(&buf[..read]);
    }
    assert_eq!(got.len(), expected.len());
    assert_eq!(got, expected);
}

#[tokio::test]
async fn writes_and_removes_files_and_creates_directories() {
    use tokio::io::AsyncWriteExt;

    let dir = tempfile::tempdir().expect("temp dir");
    let fs = LocalFs::new();
    let root = dir.path().to_str().expect("utf-8 path");

    fs.create_dir_all(&format!("{root}/nested/deeper"))
        .await
        .expect("create_dir_all");
    assert!(dir.path().join("nested/deeper").is_dir());

    let payload: Vec<u8> = (0..(100 * 1024)).map(|i| (i % 249) as u8).collect();
    let mut stream = fs
        .write_stream(&format!("{root}/nested/out.bin"))
        .await
        .expect("open write stream");
    for chunk in payload.chunks(16 * 1024) {
        stream.write_all(chunk).await.expect("write chunk");
    }
    stream.flush().await.expect("flush");
    stream
        .shutdown()
        .await
        .expect("shutdown finalizes the upload");
    assert_eq!(
        std::fs::read(dir.path().join("nested/out.bin")).expect("read written file"),
        payload
    );

    fs.remove_file(&format!("{root}/nested/out.bin"))
        .await
        .expect("remove file");
    match fs.stat(&format!("{root}/nested/out.bin")).await {
        Err(VfsError::NotFound { .. }) => {}
        other => panic!("removed file must be gone, got {:?}", other.err()),
    }
}

#[cfg(windows)]
fn try_create_file_symlink(target: &Path, link: &Path) -> std::io::Result<()> {
    std::os::windows::fs::symlink_file(target, link)
}

#[cfg(unix)]
fn try_create_file_symlink(target: &Path, link: &Path) -> std::io::Result<()> {
    std::os::unix::fs::symlink(target, link)
}

#[tokio::test]
async fn reports_symlinks_when_the_platform_allows_creating_them() {
    let dir = tempfile::tempdir().expect("temp dir");
    write_test_file(dir.path(), "target.txt", b"x");
    let link = dir.path().join("link.txt");
    if try_create_file_symlink(&dir.path().join("target.txt"), &link).is_err() {
        // Creating symlinks on Windows needs developer mode / privileges.
        eprintln!("skipping symlink assertions: symlink creation not permitted here");
        return;
    }

    let fs = LocalFs::new();
    let entries = fs
        .list_dir(dir.path().to_str().expect("utf-8 path"))
        .await
        .expect("list dir with symlink");
    let link_entry = entries
        .iter()
        .find(|entry| entry.name == "link.txt")
        .expect("symlink must be listed");
    assert_eq!(link_entry.kind, EntryKind::Symlink);

    let stat = fs
        .stat(link.to_str().expect("utf-8 path"))
        .await
        .expect("stat symlink");
    assert_eq!(stat.kind, EntryKind::Symlink);
    // Size falls back to the link target's metadata.
    assert_eq!(stat.size, 1);
}
