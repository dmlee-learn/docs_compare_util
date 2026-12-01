//! Shared scaffolding for `compare-vfs` FTPS integration tests.
//!
//! * [`spawn_mock_ftps_server`] — an in-process libunftp FTP server in
//!   explicit `AUTH TLS` mode (self-signed certificate, anonymous logins,
//!   `unftp-sbe-fs` storage rooted at a temp directory).
//! * [`spawn_implicit_tls_proxy`] — a TLS front proxy that turns that server
//!   into an Implicit-FTPS endpoint (TLS from the first control byte; data
//!   channels keep talking TLS straight to the backend's data ports).

#![allow(dead_code)]

use std::io;
use std::net::TcpListener;
use std::ops::RangeInclusive;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use tempfile::TempDir;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio_rustls::TlsAcceptor;

use compare_vfs::{FtpsConfig, FtpsMode};

mod sequential;

/// Only vfs05 pulls in the deterministic sequential-port mock; other test binaries
/// would flag the re-export as an unused import.
#[allow(unused_imports)]
pub use sequential::spawn_sequential_ftps_server_in;

/// Default passive-port range for the mock FTP server. Deliberately below the
/// Windows ephemeral range (49152+) so data-channel binds cannot collide with
/// the ephemeral source ports the OS hands out for our own client sockets.
pub const DEFAULT_MOCK_PASSIVE_PORTS: RangeInclusive<u16> = 30000..=31000;

/// Reserves a free TCP port on `127.0.0.1` (bind to port 0, read, release).
pub fn reserve_free_port() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind ephemeral port");
    listener.local_addr().expect("local addr").port()
}

/// Polls until a TCP listener accepts on `127.0.0.1:{port}` (max 10 s).
pub async fn wait_for_port(port: u16) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    loop {
        if tokio::time::Instant::now() >= deadline {
            panic!("nothing listening on 127.0.0.1:{port} within 10s");
        }
        if TcpStream::connect(("127.0.0.1", port)).await.is_ok() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// Self-signed certificate material for the mock TLS endpoints.
pub struct MockCerts {
    pub cert_pem: String,
    pub key_pem: String,
    pub cert_der: CertificateDer<'static>,
    pub key_der: PrivateKeyDer<'static>,
}

/// Generates a throwaway self-signed server certificate for `localhost` with
/// the serverAuth EKU (what TLS clients check on server certificates).
pub fn generate_self_signed_certs() -> MockCerts {
    let signing_key = rcgen::KeyPair::generate().expect("generate signing key");
    let mut params = rcgen::CertificateParams::new(vec![String::from("localhost")])
        .expect("valid certificate params");
    params.key_usages = vec![
        rcgen::KeyUsagePurpose::DigitalSignature,
        rcgen::KeyUsagePurpose::KeyEncipherment,
    ];
    params.extended_key_usages = vec![rcgen::ExtendedKeyUsagePurpose::ServerAuth];
    let cert = params
        .self_signed(&signing_key)
        .expect("self-sign certificate");
    MockCerts {
        cert_pem: cert.pem(),
        key_pem: signing_key.serialize_pem(),
        cert_der: cert.der().clone(),
        key_der: PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(signing_key.serialize_der())),
    }
}

/// A libunftp server in explicit-FTPS mode (`AUTH TLS`) rooted at a temp dir
/// with anonymous logins (the libunftp default authenticator accepts any
/// user/password pair).
pub struct MockFtpsServer {
    pub port: u16,
    pub root: PathBuf,
    _dir: TempDir,
    /// Holds the TLS material so it never pollutes the FTP root listing.
    _tls_dir: TempDir,
}

impl MockFtpsServer {
    /// Writes `contents` into the server root as `name` (host-side shortcut;
    /// `name` may contain `/` separators for nested paths).
    pub fn seed_file(&self, name: &str, contents: &[u8]) {
        let path = self.root.join(name);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).expect("create seed parent dir");
        }
        std::fs::write(path, contents).expect("write seed file");
    }
}

/// Spawns the mock explicit-FTPS server on a reserved port with the given
/// passive-port range and waits until it accepts connections.
pub async fn spawn_mock_ftps_server_in(passive_ports: RangeInclusive<u16>) -> MockFtpsServer {
    let dir = TempDir::new().expect("create temp dir");
    let root = dir.path().to_path_buf();
    let certs = generate_self_signed_certs();

    // libunftp reads its TLS material from PEM files on disk. Keep it OUT of
    // the FTP root so directory listings contain only the seeded files.
    let tls_dir = TempDir::new().expect("create temp tls dir");
    let cert_path = tls_dir.path().join("mock-server-cert.pem");
    let key_path = tls_dir.path().join("mock-server-key.pem");
    std::fs::write(&cert_path, certs.cert_pem).expect("write cert pem");
    std::fs::write(&key_path, certs.key_pem).expect("write key pem");

    let port = reserve_free_port();
    let root_for_closure = root.clone();
    let server = libunftp::ServerBuilder::new(Box::new(move || {
        unftp_sbe_fs::Filesystem::new(root_for_closure.clone()).expect("filesystem root")
    }))
    .ftps(cert_path, key_path)
    .passive_ports(passive_ports)
    // Fail protocol stalls fast: libunftp's default idle timeout is 600 s,
    // which turns a desynced mock exchange into a ten-minute hang per test.
    // 30 s is orders of magnitude above any healthy local transfer.
    .idle_session_timeout(30);

    tokio::spawn(async move {
        let bind = format!("127.0.0.1:{port}");
        if let Err(err) = server
            .build()
            .expect("build mock ftp server")
            .listen(bind)
            .await
        {
            eprintln!("mock FTP server terminated: {err}");
        }
    });

    wait_for_port(port).await;
    MockFtpsServer {
        port,
        root,
        _dir: dir,
        _tls_dir: tls_dir,
    }
}

/// Spawns the mock explicit-FTPS server with the default passive-port range.
pub async fn spawn_mock_ftps_server() -> MockFtpsServer {
    spawn_mock_ftps_server_in(DEFAULT_MOCK_PASSIVE_PORTS).await
}

/// Explicit-FTPS client config aimed at the mock server (anonymous login,
/// self-signed certificates accepted unless the test overrides the policy).
pub fn client_config(port: u16, max_connections: usize) -> FtpsConfig {
    FtpsConfig::new("127.0.0.1", port, "anonymous", "rustcompare-test")
        .with_mode(FtpsMode::Explicit)
        .with_allow_invalid_certs(true)
        .with_max_connections(max_connections)
}

/// Wraps the mock server's control channel in a front TLS listener, producing
/// an Implicit-FTPS endpoint (TLS from the first control byte).
///
/// * Data connections are NOT proxied: EPSV/PASV replies advertise the
///   backend's data ports, which are directly reachable on localhost.
/// * suppaftp's implicit mode wraps every data connection in TLS but never
///   sends `PROT P`, so the proxy injects `PBSZ 0` + `PROT P` into the
///   backend control stream (libunftp answers both with `200` when TLS is
///   configured) and swallows those two replies before relaying the greeting,
///   so the client only sees the greeting plus replies to its own commands.
pub async fn spawn_implicit_tls_proxy(backend_port: u16) -> u16 {
    let certs = generate_self_signed_certs();
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let tls_config = rustls::ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .expect("safe default protocol versions")
        .with_no_client_auth()
        .with_single_cert(vec![certs.cert_der], certs.key_der)
        .expect("valid TLS server config");
    let acceptor = TlsAcceptor::from(Arc::new(tls_config));

    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
        .await
        .expect("bind implicit proxy listener");
    let front_port = listener.local_addr().expect("proxy local addr").port();

    tokio::spawn(async move {
        loop {
            let (client, _) = match listener.accept().await {
                Ok(accepted) => accepted,
                Err(_) => continue,
            };
            let acceptor = acceptor.clone();
            tokio::spawn(async move {
                let mut tls_stream = match acceptor.accept(client).await {
                    Ok(stream) => stream,
                    // Readiness probes connect without TLS; ignore them.
                    Err(_) => return,
                };
                let mut backend = match TcpStream::connect(("127.0.0.1", backend_port)).await {
                    Ok(stream) => stream,
                    Err(_) => return,
                };
                let greeting = match secure_backend_control(&mut backend).await {
                    Ok(greeting) => greeting,
                    Err(_) => return,
                };
                if tls_stream.write_all(&greeting).await.is_err() {
                    return;
                }
                let _ = tokio::io::copy_bidirectional(&mut tls_stream, &mut backend).await;
            });
        }
    });

    front_port
}

/// Performs the backend-side half of the implicit handshake: reads the
/// greeting, injects `PBSZ 0` + `PROT P` (answered `200`/`200` by libunftp
/// when TLS is configured) and swallows those two replies, so the client never
/// sees replies for commands it did not send.
///
/// Every backend byte accumulates in one shared receive buffer: replies that
/// arrive coalesced in a single TCP segment are consumed block by block and
/// any bytes beyond the block stay buffered, never discarded. The function
/// finally returns the greeting *plus* whatever the backend sent past it
/// (normally nothing), so the front relay stays byte-faithful.
async fn secure_backend_control(backend: &mut TcpStream) -> io::Result<Vec<u8>> {
    let mut buf = Vec::with_capacity(256);

    let mut greeting = consume_reply_block(backend, &mut buf).await?;
    if !greeting.starts_with(b"220") {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!(
                "unexpected greeting from mock server: {}",
                String::from_utf8_lossy(&greeting)
            ),
        ));
    }

    backend.write_all(b"PBSZ 0\r\nPROT P\r\n").await?;
    for _ in 0..2 {
        let reply = consume_reply_block(backend, &mut buf).await?;
        if !reply.starts_with(b"200") {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!(
                    "unexpected security-sequence reply: {}",
                    String::from_utf8_lossy(&reply)
                ),
            ));
        }
    }

    greeting.extend_from_slice(&buf);
    Ok(greeting)
}

/// Consumes the next complete FTP reply block from `buf`, reading more bytes
/// from `stream` as needed. Bytes beyond the block remain in `buf` for the
/// next call — dropping them would desynchronize the relayed protocol (the
/// `PROT P` reply routinely arrives coalesced with the `PBSZ 0` reply).
async fn consume_reply_block(stream: &mut TcpStream, buf: &mut Vec<u8>) -> io::Result<Vec<u8>> {
    loop {
        if let Some(end) = reply_block_len(buf) {
            return Ok(buf.drain(..end).collect());
        }
        let mut chunk = [0u8; 512];
        let read = stream.read(&mut chunk).await?;
        if read == 0 {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "backend closed the control connection mid-reply",
            ));
        }
        buf.extend_from_slice(&chunk[..read]);
    }
}

/// Length in bytes of the first complete FTP reply block in `buf`.
///
/// A block is a sequence of `\r\n`-terminated lines that starts with a
/// `ddd-` continuation and ends with the matching `ddd ` line (or is a single
/// `ddd ` / `ddd` line).
fn reply_block_len(buf: &[u8]) -> Option<usize> {
    let mut consumed = 0usize;
    let mut continuation: Option<[u8; 3]> = None;
    while consumed < buf.len() {
        let newline = buf[consumed..].iter().position(|&b| b == b'\n')?;
        let line = &buf[consumed..consumed + newline];
        let text = strip_cr(line);
        consumed += newline + 1;
        if text.len() >= 3
            && text[0].is_ascii_digit()
            && text[1].is_ascii_digit()
            && text[2].is_ascii_digit()
        {
            let code = [text[0], text[1], text[2]];
            match text.get(3) {
                Some(b'-') => continuation = Some(code),
                // A `ddd ` line terminates the block only when it closes a
                // pending `ddd-` continuation (or starts no continuation).
                Some(b' ') if continuation.is_none_or(|pending| pending == code) => {
                    return Some(consumed);
                }
                _ => {}
            }
        }
    }
    None
}

fn strip_cr(line: &[u8]) -> &[u8] {
    match line.last() {
        Some(b'\r') => &line[..line.len() - 1],
        _ => line,
    }
}

/// Reads an open [`compare_vfs::FileSystem::open_read_stream`] stream to EOF.
pub async fn read_stream_to_vec(mut stream: impl AsyncRead + Unpin) -> io::Result<Vec<u8>> {
    let mut buf = Vec::new();
    stream.read_to_end(&mut buf).await?;
    Ok(buf)
}

/// Writes `data` through [`compare_vfs::FileSystem::write_stream`] and
/// finalizes the upload (flush + shutdown, which awaits the completion reply).
pub async fn write_stream_all(mut stream: impl AsyncWrite + Unpin, data: &[u8]) -> io::Result<()> {
    stream.write_all(data).await?;
    stream.flush().await?;
    stream.shutdown().await
}

/// Deterministic byte pattern of `len` bytes.
pub fn deterministic_pattern(len: usize) -> Vec<u8> {
    (0..len).map(|i| (i % 251) as u8).collect()
}
