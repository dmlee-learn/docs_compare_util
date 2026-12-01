//! Deterministic sequential-port mock FTPS server for the pool-concurrency test (VFS-05).
//!
//! Why not the libunftp-based mock: libunftp selects each passive data port at RANDOM and binds
//! it with `SO_REUSEADDR` (`passive_common::try_port_range`). On Windows `SO_REUSEADDR` allows
//! two listeners to bind one port simultaneously, so under concurrent sessions a client's data
//! connection can be delivered to the wrong session's listener (or dropped with the backlog of
//! a listener that already served its single accept) — surfacing as an abrupt reset during the
//! data-channel TLS handshake (`os error 10054`) or a transfer that never completes. vfs05 runs
//! 3 sessions doing ~100 PASV round-trips over a 201-port range, which makes that collision
//! likely; the sequential tests never overlap two listeners and stay on libunftp.
//!
//! This mock speaks the same wire protocol (`AUTH TLS`, `USER`/`PASS`, `TYPE`, `PBSZ`/`PROT`,
//! `PASV`/`EPSV`, `LIST`, `RETR`, `STOR`; TLS on control + data channels) but allocates passive
//! ports sequentially with an EXCLUSIVE bind, making a collision impossible by construction.

use std::io;
use std::net::{Ipv4Addr, SocketAddr};
use std::ops::RangeInclusive;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU16, AtomicU64, Ordering};
use std::sync::Arc;
use std::sync::OnceLock;
use std::time::Duration;

use tempfile::TempDir;
use tokio::io::{
    AsyncBufRead, AsyncBufReadExt, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader,
};
use tokio::net::{TcpSocket, TcpStream};
use tokio::sync::oneshot;
use tokio_rustls::TlsAcceptor;

use super::{generate_self_signed_certs, reserve_free_port, wait_for_port, MockFtpsServer};

/// How long the mock waits for the client's TCP data connection, the data-channel
/// TLS handshake or an upload's payload before giving up on the transfer and
/// replying `425`/`426`. A short bound turns a lost or mispaired data connection
/// into a fast, loud test failure instead of a silent 30-120 s stall.
const DATA_TIMEOUT: Duration = Duration::from_secs(10);

/// Monotonic id used in trace lines, one per accepted control connection.
static CONN_SEQ: AtomicU64 = AtomicU64::new(0);

/// Per-command wire trace on stderr. On by default so a failing run's log shows
/// the exact exchange; `VFS_MOCK_TRACE=0` silences it.
fn trace(id: u64, message: &str) {
    static ENABLED: OnceLock<bool> = OnceLock::new();
    if *ENABLED.get_or_init(|| {
        std::env::var("VFS_MOCK_TRACE")
            .map(|v| v != "0")
            .unwrap_or(true)
    }) {
        eprintln!("[seq-mock #{id}] {message}");
    }
}

/// Shared state of one sequential mock server instance.
struct SequentialMockState {
    /// FTP-served root directory.
    root: Arc<PathBuf>,
    /// TLS configuration reused for the control channel and every data channel.
    tls: Arc<tokio_rustls::rustls::ServerConfig>,
    /// Monotonic counter for deterministic passive-port selection.
    next_data_port: AtomicU16,
    /// Allowed passive-port range (wrapped around when exhausted).
    data_ports: RangeInclusive<u16>,
}

/// Spawns an in-process explicit-FTPS mock server that allocates its passive data ports
/// sequentially with an exclusive bind, then waits until the control port accepts connections.
pub async fn spawn_sequential_ftps_server_in(passive_ports: RangeInclusive<u16>) -> MockFtpsServer {
    let dir = TempDir::new().expect("create temp dir");
    let root = dir.path().to_path_buf();
    let certs = generate_self_signed_certs();

    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let tls_config = rustls::ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .expect("safe default protocol versions")
        .with_no_client_auth()
        .with_single_cert(vec![certs.cert_der], certs.key_der)
        .expect("valid TLS server config");

    let port = reserve_free_port();
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", port))
        .await
        .expect("bind sequential mock control listener");

    let state = Arc::new(SequentialMockState {
        root: Arc::new(root.clone()),
        tls: Arc::new(tls_config),
        next_data_port: AtomicU16::new(*passive_ports.start()),
        data_ports: passive_ports,
    });

    tokio::spawn(async move {
        while let Ok((socket, _)) = listener.accept().await {
            let state = Arc::clone(&state);
            tokio::spawn(serve_sequential_control(state, socket));
        }
    });

    wait_for_port(port).await;
    // The TLS material lives in memory; `_tls_dir` only keeps the handle type uniform with the
    // libunftp-based mock (whose PEM files must stay out of the FTP root).
    let tls_dir = TempDir::new().expect("create temp tls dir");
    MockFtpsServer {
        port,
        root,
        _dir: dir,
        _tls_dir: tls_dir,
    }
}

/// Handles one control connection: plain greeting → `AUTH TLS` → TLS command loop.
async fn serve_sequential_control(state: Arc<SequentialMockState>, socket: TcpStream) {
    let id = CONN_SEQ.fetch_add(1, Ordering::Relaxed) + 1;
    trace(id, "control connection opened");
    let mut plain = BufReader::new(socket);
    if write_control_line(plain.get_mut(), "220 sequential mock FTPS ready")
        .await
        .is_err()
    {
        return;
    }
    loop {
        match read_control_line(&mut plain).await {
            Some(line) if line.starts_with("AUTH") => break,
            Some(_) => {
                if write_control_line(plain.get_mut(), "502 authenticate first")
                    .await
                    .is_err()
                {
                    return;
                }
            }
            // Readiness probes connect without TLS and never authenticate.
            None => return,
        }
    }
    if write_control_line(plain.get_mut(), "234 proceeding with TLS")
        .await
        .is_err()
    {
        return;
    }

    let acceptor = TlsAcceptor::from(Arc::clone(&state.tls));
    let tls = match acceptor.accept(plain.into_inner()).await {
        Ok(tls) => tls,
        Err(_) => {
            trace(id, "control TLS handshake failed");
            return;
        }
    };
    trace(id, "control TLS handshake complete");

    // TLS phase: strictly sequential command loop (one data connection at a time).
    let mut conn = BufReader::new(tls);
    let mut pending_data: Option<oneshot::Receiver<io::Result<TcpStream>>> = None;
    let mut accept_task: Option<tokio::task::JoinHandle<()>> = None;

    loop {
        let Some(line) = read_control_line(&mut conn).await else {
            break;
        };
        let mut words = line.split_whitespace();
        let verb = words.next().unwrap_or("").to_ascii_uppercase();
        let argument = words.next().unwrap_or("").to_string();
        trace(id, &format!(">> {verb} {argument}"));
        let ok = match verb.as_str() {
            "USER" => write_control_line(conn.get_mut(), "331 need password").await,
            "PASS" => write_control_line(conn.get_mut(), "230 logged in").await,
            "TYPE" | "PBSZ" | "PROT" | "NOOP" => write_control_line(conn.get_mut(), "200 OK").await,
            "PASV" | "EPSV" => {
                // A stale accept task can only exist if the client abandoned a PASV; abort it
                // and hand out a fresh port.
                if let Some(task) = accept_task.take() {
                    task.abort();
                }
                pending_data = None;
                match bind_next_data_listener(&state).await {
                    Some(listener) => {
                        let data_port = listener
                            .local_addr()
                            .expect("data listener local addr")
                            .port();
                        trace(id, &format!("data listener on {data_port}"));
                        let (tx, rx) = oneshot::channel();
                        accept_task = Some(tokio::spawn(async move {
                            let accepted =
                                tokio::time::timeout(DATA_TIMEOUT, listener.accept()).await;
                            match accepted {
                                Ok(Ok((socket, _))) => {
                                    trace(id, "data TCP connection accepted");
                                    let _ = tx.send(Ok(socket));
                                }
                                Ok(Err(err)) => {
                                    trace(id, &format!("data listener accept failed: {err}"))
                                }
                                Err(_) => {
                                    trace(id, "no data TCP connection arrived (accept timeout)")
                                }
                            }
                        }));
                        pending_data = Some(rx);
                        let reply = if verb == "PASV" {
                            let (hi, lo) = (data_port >> 8, data_port & 0xff);
                            format!("227 Entering Passive Mode (127,0,0,1,{hi},{lo})")
                        } else {
                            format!("229 Entering Extended Passive Mode (|||{data_port}|)")
                        };
                        write_control_line(conn.get_mut(), &reply).await
                    }
                    None => {
                        write_control_line(conn.get_mut(), "425 no passive port available").await
                    }
                }
            }
            "LIST" => {
                if write_control_line(conn.get_mut(), "150 opening data connection")
                    .await
                    .is_err()
                {
                    break;
                }
                let Some(data) = take_data_connection(&mut pending_data).await else {
                    trace(id, "no data connection arrived in time");
                    if write_control_line(conn.get_mut(), "425 no data connection")
                        .await
                        .is_err()
                    {
                        break;
                    }
                    continue;
                };
                let listing = build_unix_listing(&state.root, &argument);
                match timed_tls_accept(&acceptor, data, id).await {
                    Ok(mut tls_data) => match listing {
                        Ok(listing) => {
                            let sent = tls_data.write_all(listing.as_bytes()).await.is_ok()
                                && tls_data.shutdown().await.is_ok();
                            drop(tls_data);
                            let reply = if sent {
                                "226 transfer complete"
                            } else {
                                "451 transfer failed"
                            };
                            trace(id, &format!("LIST sent {} bytes -> {reply}", listing.len()));
                            write_control_line(conn.get_mut(), reply).await
                        }
                        Err(_) => {
                            let _ = tls_data.shutdown().await;
                            drop(tls_data);
                            write_control_line(conn.get_mut(), "550 no such file or directory")
                                .await
                        }
                    },
                    Err(_) => write_control_line(conn.get_mut(), "426 transfer aborted").await,
                }
            }
            "RETR" => {
                if write_control_line(conn.get_mut(), "150 opening data connection")
                    .await
                    .is_err()
                {
                    break;
                }
                let Some(data) = take_data_connection(&mut pending_data).await else {
                    trace(id, "no data connection arrived in time");
                    if write_control_line(conn.get_mut(), "425 no data connection")
                        .await
                        .is_err()
                    {
                        break;
                    }
                    continue;
                };
                let bytes =
                    resolve_mock_path(&state.root, &argument).and_then(|p| std::fs::read(p).ok());
                match timed_tls_accept(&acceptor, data, id).await {
                    Ok(mut tls_data) => match bytes {
                        Some(bytes) => {
                            let sent = tls_data.write_all(&bytes).await.is_ok()
                                && tls_data.shutdown().await.is_ok();
                            drop(tls_data);
                            let reply = if sent {
                                "226 transfer complete"
                            } else {
                                "451 transfer failed"
                            };
                            trace(
                                id,
                                &format!("RETR {argument} sent {} bytes -> {reply}", bytes.len()),
                            );
                            write_control_line(conn.get_mut(), reply).await
                        }
                        None => {
                            let _ = tls_data.shutdown().await;
                            drop(tls_data);
                            write_control_line(conn.get_mut(), "550 no such file or directory")
                                .await
                        }
                    },
                    Err(_) => write_control_line(conn.get_mut(), "426 transfer aborted").await,
                }
            }
            "STOR" => {
                if write_control_line(conn.get_mut(), "150 opening data connection")
                    .await
                    .is_err()
                {
                    break;
                }
                let Some(data) = take_data_connection(&mut pending_data).await else {
                    trace(id, "no data connection arrived in time");
                    if write_control_line(conn.get_mut(), "425 no data connection")
                        .await
                        .is_err()
                    {
                        break;
                    }
                    continue;
                };
                match timed_tls_accept(&acceptor, data, id).await {
                    Ok(mut tls_data) => {
                        let mut payload = Vec::new();
                        let received = match tokio::time::timeout(
                            DATA_TIMEOUT,
                            tls_data.read_to_end(&mut payload),
                        )
                        .await
                        {
                            Ok(result) => result.is_ok(),
                            Err(_) => {
                                trace(id, "upload payload did not arrive in time");
                                false
                            }
                        };
                        drop(tls_data);
                        let stored = received
                            && resolve_mock_path(&state.root, &argument)
                                .is_some_and(|path| std::fs::write(path, &payload).is_ok());
                        let reply = if stored {
                            "226 transfer complete"
                        } else {
                            "451 transfer failed"
                        };
                        trace(
                            id,
                            &format!(
                                "STOR {argument} received {} bytes -> {reply}",
                                payload.len()
                            ),
                        );
                        write_control_line(conn.get_mut(), reply).await
                    }
                    Err(_) => write_control_line(conn.get_mut(), "426 transfer aborted").await,
                }
            }
            "QUIT" => {
                let _ = write_control_line(conn.get_mut(), "221 bye").await;
                break;
            }
            _ => write_control_line(conn.get_mut(), "502 command not implemented").await,
        };
        if ok.is_err() {
            break;
        }
    }
    trace(id, "control connection closed");
}
/// Reads one `\r\n`-terminated control line; `None` on EOF or a read error.
async fn read_control_line<S: AsyncBufRead + Unpin>(reader: &mut S) -> Option<String> {
    let mut line = Vec::new();
    let read = reader.read_until(b'\n', &mut line).await.ok()?;
    if read == 0 {
        return None;
    }
    Some(
        String::from_utf8_lossy(&line)
            .trim_end_matches(['\r', '\n'])
            .to_string(),
    )
}

async fn write_control_line<S: AsyncWrite + Unpin>(writer: &mut S, reply: &str) -> io::Result<()> {
    writer.write_all(format!("{reply}\r\n").as_bytes()).await
}

/// Takes the accepted TCP data connection for the current transfer.
async fn take_data_connection(
    pending_data: &mut Option<oneshot::Receiver<io::Result<TcpStream>>>,
) -> Option<TcpStream> {
    let receiver = pending_data.take()?;
    match tokio::time::timeout(DATA_TIMEOUT, receiver).await {
        Ok(Ok(Ok(socket))) => Some(socket),
        _ => None,
    }
}

/// Accepts the data connection's TLS handshake with a [`DATA_TIMEOUT`] bound so a
/// stalled or mispaired handshake cannot wedge the sequential control loop (the
/// half-open socket is dropped together with the timed-out future).
async fn timed_tls_accept(
    acceptor: &TlsAcceptor,
    data: TcpStream,
    id: u64,
) -> io::Result<tokio_rustls::server::TlsStream<TcpStream>> {
    match tokio::time::timeout(DATA_TIMEOUT, acceptor.accept(data)).await {
        Ok(Ok(stream)) => {
            trace(id, "data TLS handshake complete");
            Ok(stream)
        }
        Ok(Err(err)) => {
            trace(id, &format!("data TLS handshake failed: {err}"));
            Err(err)
        }
        Err(_) => {
            trace(id, "data TLS handshake timed out");
            Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "data-channel TLS handshake timed out",
            ))
        }
    }
}

/// Binds the next passive data listener. Ports are handed out sequentially with an EXCLUSIVE
/// bind (no `SO_REUSEADDR`), so two listeners can never share a port and a client's data
/// connection can never be delivered to the wrong session. A port still occupied (e.g. by a
/// TIME_WAIT data connection after a wrapped-around range) falls through to the next candidate.
async fn bind_next_data_listener(state: &SequentialMockState) -> Option<tokio::net::TcpListener> {
    let span = state.data_ports.end() - state.data_ports.start() + 1;
    for _ in 0..span {
        let offset = state.next_data_port.fetch_add(1, Ordering::Relaxed);
        let port = state.data_ports.start() + (offset % span);
        let socket = TcpSocket::new_v4().ok()?;
        if socket
            .bind(SocketAddr::from((Ipv4Addr::LOCALHOST, port)))
            .is_err()
        {
            continue;
        }
        return socket.listen(1).ok();
    }
    None
}

/// Resolves an FTP argument (`/`, `/f00.txt`) inside the mock root, rejecting `..` traversal.
fn resolve_mock_path(root: &Path, argument: &str) -> Option<PathBuf> {
    let relative = argument.trim().trim_start_matches('/');
    if relative.split('/').any(|segment| segment == "..") {
        return None;
    }
    if relative.is_empty() {
        return Some(root.to_path_buf());
    }
    Some(root.join(relative))
}

/// Builds a UNIX `ls -l`-style listing (parseable by suppaftp's POSIX parser). The mtime is a
/// fixed date: the concurrency test only matches names, kinds and sizes.
fn build_unix_listing(root: &Path, argument: &str) -> io::Result<String> {
    let dir = resolve_mock_path(root, argument)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "invalid path argument"))?;
    let mut entries: Vec<(String, bool, u64)> = Vec::new();
    for entry in std::fs::read_dir(&dir)? {
        let entry = entry?;
        let metadata = entry.metadata()?;
        let is_dir = metadata.is_dir();
        let size = if is_dir { 0 } else { metadata.len() };
        entries.push((
            entry.file_name().to_string_lossy().into_owned(),
            is_dir,
            size,
        ));
    }
    entries.sort_by(|a, b| a.0.cmp(&b.0));
    let mut listing = String::new();
    for (name, is_dir, size) in entries {
        let type_char = if is_dir { 'd' } else { '-' };
        listing.push_str(&format!(
            "{type_char}rw-r--r-- 1 mock mock {size} Nov 25 2025 {name}\r\n"
        ));
    }
    Ok(listing)
}
