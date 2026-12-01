//! FTPS backend (`FtpsFs`): FTP over Explicit / Implicit SSL/TLS.
//!
//! Design notes:
//!
//! * **Connection pool** — a [`tokio::sync::Semaphore`] caps the number of
//!   live connections (default 4). A checked-out connection holds one permit;
//!   parking returns the permit to the semaphore and queues the idle connection
//!   for reuse, so waiters blocked on the semaphore wake up, find it in the
//!   queue and reuse it instead of dialing a redundant connection.
//! * **Streaming** — [`FileSystem::open_read_stream`] / [`FileSystem::write_stream`]
//!   return buffered wrappers around suppaftp's [`TransferStream`]. The pool
//!   lease stays alive inside the wrapper so the connection cannot be handed
//!   to another caller while a transfer is in flight.
//! * **Security** — URIs are always built through [`crate::redact_uri`];
//!   TLS certificate validation is only relaxed when
//!   [`FtpsConfig::allow_invalid_certs`] is set (self-signed internal servers).
//! * **Zero panics** — no `unwrap()`/`expect()` on I/O, network or parsing
//!   paths; every failure becomes a [`VfsError`].

use std::collections::VecDeque;
use std::fmt;
use std::future::Future;
use std::io;
use std::pin::Pin;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex as StdMutex, MutexGuard as StdMutexGuard, OnceLock};
use std::task::{Context, Poll};

use suppaftp::async_native_tls::TlsConnector as NtlsConnector;
use suppaftp::list::File as ListFile;
use suppaftp::tokio::{
    AsyncNativeTlsConnector, AsyncNativeTlsFtpStream, AsyncNativeTlsStream, TransferStream,
};
use suppaftp::types::{FileType as SuppaFileType, FtpError};
use suppaftp::Status;
use tokio::io::{AsyncRead, AsyncWrite, BufReader, BufWriter, ReadBuf};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

use crate::error::{VfsError, VfsResult};
use crate::model::{EntryKind, FileEntry};
use crate::redact::redact_uri;
use crate::{FileSystem, STREAM_BUF_SIZE};

/// Temporary wire-level diagnostics for the FTPS pool/transfer flow (root-cause
/// instrumentation for the VFS-05 stall). Opt-in: `VFS_CLIENT_TRACE=1` enables
/// it, default off so library use stays silent.
fn client_trace(message: &str) {
    static ENABLED: OnceLock<bool> = OnceLock::new();
    if *ENABLED.get_or_init(|| {
        std::env::var("VFS_CLIENT_TRACE")
            .map(|v| v == "1")
            .unwrap_or(false)
    }) {
        eprintln!("[vfs-client] {message}");
    }
}

/// TLS negotiation style of an FTPS connection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FtpsMode {
    /// `AUTH TLS` on a plain control channel (RFC 4217; default port 21).
    Explicit,
    /// TLS from the first control byte (default port 990).
    Implicit,
}

/// Connection settings for [`FtpsFs`].
///
/// The [`fmt::Debug`] implementation redacts the password, so configs are
/// safe to log or embed in AI-bridge payloads.
#[derive(Clone)]
pub struct FtpsConfig {
    /// Server hostname or IP (no scheme, no port).
    pub host: String,
    /// Server control-channel port (21 explicit, 990 implicit).
    pub port: u16,
    /// Login user name.
    pub username: String,
    /// Login password (redacted in [`fmt::Debug`] output).
    pub password: String,
    /// TLS negotiation style (default [`FtpsMode::Explicit`]).
    pub mode: FtpsMode,
    /// Domain used for TLS SNI / certificate verification. Defaults to `host`.
    pub tls_domain: Option<String>,
    /// Accept self-signed / otherwise invalid certificates (internal servers).
    pub allow_invalid_certs: bool,
    /// Maximum number of pooled connections (default 4, minimum 1).
    pub max_connections: usize,
}

impl FtpsConfig {
    /// Creates an explicit-FTPS configuration with a pool of 4 connections.
    pub fn new(
        host: impl Into<String>,
        port: u16,
        username: impl Into<String>,
        password: impl Into<String>,
    ) -> Self {
        Self {
            host: host.into(),
            port,
            username: username.into(),
            password: password.into(),
            mode: FtpsMode::Explicit,
            tls_domain: None,
            allow_invalid_certs: false,
            max_connections: 4,
        }
    }

    /// Sets the TLS negotiation style.
    pub fn with_mode(mut self, mode: FtpsMode) -> Self {
        self.mode = mode;
        self
    }

    /// Overrides the domain used for TLS SNI / certificate verification.
    pub fn with_tls_domain(mut self, domain: impl Into<String>) -> Self {
        self.tls_domain = Some(domain.into());
        self
    }

    /// Allows self-signed / otherwise invalid certificates.
    pub fn with_allow_invalid_certs(mut self, allow: bool) -> Self {
        self.allow_invalid_certs = allow;
        self
    }

    /// Sets the maximum number of pooled connections (clamped to >= 1).
    pub fn with_max_connections(mut self, max: usize) -> Self {
        self.max_connections = max;
        self
    }

    /// Domain used for TLS SNI / verification (`tls_domain` or `host`).
    fn effective_tls_domain(&self) -> String {
        self.tls_domain.clone().unwrap_or_else(|| self.host.clone())
    }
}

impl fmt::Debug for FtpsConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FtpsConfig")
            .field("host", &self.host)
            .field("port", &self.port)
            .field("username", &self.username)
            .field("password", &"***")
            .field("mode", &self.mode)
            .field("tls_domain", &self.tls_domain)
            .field("allow_invalid_certs", &self.allow_invalid_certs)
            .field("max_connections", &self.max_connections)
            .finish()
    }
}

/// Snapshot of the internal connection-pool counters.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PoolStats {
    /// Maximum number of live connections (the semaphore cap).
    pub limit: usize,
    /// Connections currently checked out and in use.
    pub active: usize,
    /// Highest number of simultaneously checked-out connections so far.
    pub peak_active: usize,
    /// Connections currently alive (checked out + parked).
    pub live: usize,
    /// Highest number of simultaneously alive connections so far.
    pub peak_live: usize,
}

/// An idle control connection parked in the pool.
///
/// The capacity permit is NOT kept here: parking returns it to the semaphore so
/// a waiter blocked on `acquire` wakes up and reuses this connection instead of
/// dialing a redundant one. Checked-out + parked connections still can never
/// exceed the cap: every checked-out connection holds a permit, and a new
/// connection is only dialed when the idle queue is empty and a permit is free.
struct Lease {
    control: AsyncNativeTlsFtpStream,
}

/// Bounded pool of FTPS control connections with LIFO reuse.
struct Pool {
    limit: usize,
    semaphore: Arc<Semaphore>,
    idle: StdMutex<VecDeque<Lease>>,
    active: AtomicUsize,
    live: AtomicUsize,
    peak_active: AtomicUsize,
    peak_live: AtomicUsize,
}

/// Locks the idle queue, recovering the data from a poisoned mutex (a panic in
/// another thread cannot corrupt a `VecDeque`, so recovery is safe and
/// panic-free).
fn lock_idle(idle: &StdMutex<VecDeque<Lease>>) -> StdMutexGuard<'_, VecDeque<Lease>> {
    match idle.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    }
}

impl Pool {
    fn new(limit: usize) -> Self {
        Self {
            limit,
            semaphore: Arc::new(Semaphore::new(limit)),
            idle: StdMutex::new(VecDeque::new()),
            active: AtomicUsize::new(0),
            live: AtomicUsize::new(0),
            peak_active: AtomicUsize::new(0),
            peak_live: AtomicUsize::new(0),
        }
    }

    fn pop_parked(&self) -> Option<Lease> {
        lock_idle(&self.idle).pop_back()
    }

    /// Checks out a connection: reuses a parked one (LIFO) or dials a new one
    /// once a capacity permit becomes available.
    /// Checks out a connection.
    ///
    /// Waits for a capacity permit first, then prefers reusing a parked
    /// connection over dialing a redundant one. Parking returns the permit to
    /// the semaphore, so a waiter blocked here wakes up, finds the freshly
    /// parked connection in the idle queue and reuses it instead of dialing.
    async fn acquire(self: &Arc<Self>, config: &FtpsConfig) -> VfsResult<PooledConn> {
        client_trace("acquire: waiting for a capacity permit");
        let permit = Arc::clone(&self.semaphore)
            .acquire_owned()
            .await
            .map_err(|_| VfsError::Cancelled)?;
        client_trace("acquire: permit acquired");

        if let Some(lease) = self.pop_parked() {
            let active = self.active.fetch_add(1, Ordering::AcqRel) + 1;
            self.peak_active.fetch_max(active, Ordering::AcqRel);
            client_trace("acquire: reusing a parked connection");
            return Ok(PooledConn {
                pool: Arc::clone(self),
                lease: Some(lease),
                permit: Some(permit),
            });
        }

        client_trace("acquire: idle queue empty; dialing a new control connection");
        match connect(config).await {
            Ok(control) => {
                let live = self.live.fetch_add(1, Ordering::AcqRel) + 1;
                self.peak_live.fetch_max(live, Ordering::AcqRel);
                let active = self.active.fetch_add(1, Ordering::AcqRel) + 1;
                self.peak_active.fetch_max(active, Ordering::AcqRel);
                client_trace("acquire: new control connection ready");
                Ok(PooledConn {
                    pool: Arc::clone(self),
                    lease: Some(Lease { control }),
                    permit: Some(permit),
                })
            }
            Err(err) => {
                drop(permit);
                Err(err)
            }
        }
    }

    fn stats(&self) -> PoolStats {
        PoolStats {
            limit: self.limit,
            active: self.active.load(Ordering::Acquire),
            peak_active: self.peak_active.load(Ordering::Acquire),
            live: self.live.load(Ordering::Acquire),
            peak_live: self.peak_live.load(Ordering::Acquire),
        }
    }
}

/// A checked-out FTPS control connection.
///
/// The capacity permit is held while the connection is checked out and returned
/// to the semaphore when the connection is parked ([`PooledConn::release`]) or
/// discarded ([`Drop::drop`]), so blocked waiters are always woken and pool
/// capacity never leaks.
struct PooledConn {
    pool: Arc<Pool>,
    lease: Option<Lease>,
    permit: Option<OwnedSemaphorePermit>,
}

impl PooledConn {
    fn control(&mut self) -> VfsResult<&mut AsyncNativeTlsFtpStream> {
        self.lease
            .as_mut()
            .map(|lease| &mut lease.control)
            .ok_or(VfsError::LeaseConsumed)
    }

    /// Returns the connection to the pool.
    ///
    /// Only call this after a fully drained command/transfer sequence: an
    /// unfinished transfer leaves its completion reply pending, which the next
    /// command on that connection drains (suppaftp keeps the control channel in
    /// sync via `drain_pending_transfer_reply`).
    fn release(mut self) {
        self.pool.active.fetch_sub(1, Ordering::AcqRel);
        if let Some(lease) = self.lease.take() {
            lock_idle(&self.pool.idle).push_back(lease);
        }
        // Return the capacity permit AFTER parking so the woken waiter finds
        // the connection in the idle queue and reuses it.
        drop(self.permit.take());
        client_trace("release: connection parked, capacity permit returned");
    }

    /// One-level `LIST` of `path`, returned as raw server lines.
    async fn list(&mut self, path: &str) -> VfsResult<Vec<String>> {
        let control = self.control()?;
        match control.list(Some(path)).await {
            Ok(lines) => Ok(lines),
            Err(err) => Err(map_ftp_err_path(err, path)),
        }
    }

    /// `MKD` — create a single directory.
    async fn mkdir(&mut self, path: &str) -> VfsResult<()> {
        let control = self.control()?;
        control
            .mkdir(path)
            .await
            .map_err(|err| map_ftp_err_path(err, path))
    }

    /// `DELE` — remove a single file.
    async fn rm(&mut self, path: &str) -> VfsResult<()> {
        let control = self.control()?;
        control
            .rm(path)
            .await
            .map_err(|err| map_ftp_err_path(err, path))
    }
}

impl Drop for PooledConn {
    fn drop(&mut self) {
        if self.lease.take().is_some() {
            client_trace("drop: discarding connection (pool capacity freed)");
            self.pool.active.fetch_sub(1, Ordering::AcqRel);
            self.pool.live.fetch_sub(1, Ordering::AcqRel);
        }
        drop(self.permit.take());
    }
}

fn is_file_unavailable(err: &FtpError) -> bool {
    matches!(err, FtpError::UnexpectedResponse(resp) if resp.status == Status::FileUnavailable)
}

fn map_ftp_err(err: FtpError) -> VfsError {
    match err {
        FtpError::ConnectionError(io_err) => VfsError::Io(io_err),
        FtpError::SecureError(msg) => VfsError::Tls(msg),
        other => VfsError::Ftp(other.to_string()),
    }
}

/// Maps an FTP error, translating "550 file unavailable" into [`VfsError::NotFound`].
fn map_ftp_err_path(err: FtpError, path: &str) -> VfsError {
    if is_file_unavailable(&err) {
        VfsError::NotFound {
            path: path.to_string(),
        }
    } else {
        map_ftp_err(err)
    }
}
fn tls_connector(config: &FtpsConfig) -> NtlsConnector {
    let mut connector = NtlsConnector::new();
    if config.allow_invalid_certs {
        connector = connector
            .danger_accept_invalid_certs(true)
            .danger_accept_invalid_hostnames(true);
    }
    connector
}

/// Dials, secures (explicit `AUTH TLS` or implicit TLS) and logs into the server.
async fn connect(config: &FtpsConfig) -> VfsResult<AsyncNativeTlsFtpStream> {
    let addr = (config.host.as_str(), config.port);
    let tls = AsyncNativeTlsConnector::from(tls_connector(config));
    let domain = config.effective_tls_domain();

    let mut control = match config.mode {
        FtpsMode::Explicit => {
            let plain = AsyncNativeTlsFtpStream::connect(addr)
                .await
                .map_err(map_ftp_err)?;
            plain.into_secure(tls, &domain).await.map_err(map_ftp_err)?
        }
        FtpsMode::Implicit => AsyncNativeTlsFtpStream::connect_secure_implicit(addr, tls, &domain)
            .await
            .map_err(map_ftp_err)?,
    };

    control
        .login(&config.username, &config.password)
        .await
        .map_err(map_ftp_err)?;
    control
        .transfer_type(SuppaFileType::Binary)
        .await
        .map_err(map_ftp_err)?;
    client_trace("dial: control connection secured and logged in");
    Ok(control)
}

/// Splits `/a/b/c` into parent `/a/b` and entry name `c`; top-level entries
/// (`/c`) resolve against the root `/`.
fn split_parent(path: &str) -> (&str, &str) {
    match path.rfind('/') {
        Some(0) => ("/", &path[1..]),
        Some(idx) => (&path[..idx], &path[idx + 1..]),
        None => ("/", path),
    }
}

/// Normalizes to an absolute forward-slash path without a trailing slash
/// (the root stays `/`).
fn normalize_ftp_path(path: &str) -> String {
    let mut out = String::from("/");
    for segment in path.split(['/', '\\']) {
        if segment.is_empty() || segment == "." {
            continue;
        }
        if segment == ".." {
            if let Some(pos) = out.rfind('/') {
                out.truncate(pos.max(1));
            }
            continue;
        }
        if !out.ends_with('/') {
            out.push('/');
        }
        out.push_str(segment);
    }
    out
}

/// Appends `name` to directory `dir`, keeping exactly one slash between them.
fn join_ftp_path(dir: &str, name: &str) -> String {
    if dir.ends_with('/') {
        format!("{dir}{name}")
    } else {
        format!("{dir}/{name}")
    }
}

/// FTPS backend over a bounded pool of TLS-secured control connections.
pub struct FtpsFs {
    config: Arc<FtpsConfig>,
    pool: Arc<Pool>,
}

impl FtpsFs {
    /// Creates a backend; the pool is sized from `config.max_connections`
    /// (connection dialing is lazy, on first use).
    pub fn new(config: FtpsConfig) -> Self {
        let max_connections = config.max_connections.max(1);
        Self {
            config: Arc::new(config),
            pool: Arc::new(Pool::new(max_connections)),
        }
    }

    /// Connection settings in use.
    pub fn config(&self) -> &FtpsConfig {
        &self.config
    }

    /// Current connection-pool counters.
    pub fn pool_stats(&self) -> PoolStats {
        self.pool.stats()
    }

    /// Redacted absolute URI for `path` — the password never survives this call.
    fn uri_for(&self, path: &str) -> String {
        let clean = path.trim_start_matches('/');
        redact_uri(&format!(
            "ftps://{}:{}@{}:{}/{}",
            self.config.username, self.config.password, self.config.host, self.config.port, clean
        ))
    }
}

impl fmt::Debug for FtpsFs {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FtpsFs")
            .field("config", &self.config)
            .field("pool", &self.pool_stats())
            .finish()
    }
}

/// Buffered read side of a `RETR` transfer.
///
/// The pooled connection stays leased inside the wrapper so it cannot be handed
/// to another caller mid-transfer. When the caller reads to EOF (or drops the
/// stream) the data socket is closed and the connection returns to the pool;
/// the server's completion reply is drained by the next command on that
/// connection (suppaftp keeps the control channel in sync).
pub struct FtpsReadStream {
    /// `Some` while the transfer is live; taken and dropped first inside
    /// [`Drop::drop`] so the completion reply is flagged before the lease can
    /// ever be observed by another pool user.
    inner: Option<BufReader<TransferStream<AsyncNativeTlsStream>>>,
    conn: Option<PooledConn>,
}

impl AsyncRead for FtpsReadStream {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        match this.inner.as_mut() {
            Some(inner) => Pin::new(inner).poll_read(cx, buf),
            // Only reachable after `drop` already finalized the transfer.
            None => Poll::Ready(Ok(())),
        }
    }
}

impl Drop for FtpsReadStream {
    fn drop(&mut self) {
        // Finalize the transfer BEFORE the connection re-enters the pool:
        // dropping the TransferStream closes the data socket and flags the
        // pending completion reply, which the next pooled command then drains
        // (suppaftp's `drain_pending_transfer_reply`). Recycling first could
        // let another task send a command while the reply is still in flight.
        drop(self.inner.take());
        client_trace("read stream dropped: data socket closed, completion reply pending");
        if let Some(conn) = self.conn.take() {
            conn.release();
        }
    }
}

/// Buffered write side of a `STOR` transfer.
///
/// Callers **must** finish with [`tokio::io::AsyncWriteExt::shutdown`] (as
/// promised by [`FileSystem::write_stream`]): `poll_shutdown` flushes the
/// buffer, shuts the data socket down (TLS `close_notify` included) and
/// recycles the connection. Dropping without shutting down discards the
/// connection because the upload never completed.
/// Boxed future that drives `TransferStream::finish()` to completion
/// (closes the data socket and awaits the server's completion reply).
type FinishingFuture = Pin<Box<dyn Future<Output = Result<(), FtpError>> + Send>>;

pub struct FtpsWriteStream {
    /// `Some` until `poll_shutdown` hands the live transfer stream to
    /// suppaftp's `finish()` (which closes the data socket and awaits the
    /// server's completion reply).
    inner: Option<BufWriter<TransferStream<AsyncNativeTlsStream>>>,
    /// Drives `TransferStream::finish()` to completion once shutdown starts.
    finishing: Option<FinishingFuture>,
    conn: Option<PooledConn>,
    completed: bool,
}

impl AsyncWrite for FtpsWriteStream {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        match self.get_mut().inner.as_mut() {
            Some(inner) => Pin::new(inner).poll_write(cx, buf),
            None => Poll::Ready(Err(io::Error::new(
                io::ErrorKind::BrokenPipe,
                "write stream already finalized",
            ))),
        }
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        match self.get_mut().inner.as_mut() {
            Some(inner) => Pin::new(inner).poll_flush(cx),
            None => Poll::Ready(Ok(())),
        }
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        loop {
            if let Some(finishing) = this.finishing.as_mut() {
                return match finishing.as_mut().poll(cx) {
                    Poll::Ready(Ok(())) => {
                        // The completion reply was consumed by `finish()`; the
                        // connection is protocol-clean and may be recycled.
                        this.completed = true;
                        if let Some(conn) = this.conn.take() {
                            conn.release();
                        }
                        Poll::Ready(Ok(()))
                    }
                    Poll::Ready(Err(_)) => {
                        // The server rejected the upload: discard the connection.
                        if let Some(conn) = this.conn.take() {
                            drop(conn);
                        }
                        Poll::Ready(Err(io::Error::other(
                            "ftp upload was not accepted by the server",
                        )))
                    }
                    Poll::Pending => Poll::Pending,
                };
            }

            // 1) Flush any buffered bytes into the live transfer stream.
            if let Some(inner) = this.inner.as_mut() {
                match Pin::new(inner).poll_flush(cx) {
                    Poll::Ready(Ok(())) => {}
                    Poll::Ready(Err(err)) => return Poll::Ready(Err(err)),
                    Poll::Pending => return Poll::Pending,
                }
            }

            // 2) Hand the live transfer stream to `finish()`, which closes the
            //    data socket and awaits the server's completion reply.
            let Some(inner) = this.inner.take() else {
                // A previous shutdown call already finalized the stream.
                return Poll::Ready(Ok(()));
            };
            let transfer = inner.into_inner();
            this.finishing = Some(Box::pin(transfer.finish()));
        }
    }
}

impl Drop for FtpsWriteStream {
    fn drop(&mut self) {
        // If shutdown never completed (abandoned mid-upload or dropped while
        // the completion reply was in flight), the in-flight `finish()` future
        // is dropped here; suppaftp's TransferStream drop closes the socket and
        // flags the reply — but this connection is discarded, so nothing reuses
        // it while the reply is pending.
        if let Some(conn) = self.conn.take() {
            if self.completed {
                conn.release();
            }
        }
    }
}

#[async_trait::async_trait]
impl FileSystem for FtpsFs {
    async fn list_dir(&self, path: &str) -> VfsResult<Vec<FileEntry>> {
        let dir = normalize_ftp_path(path);
        let mut conn = self.pool.acquire(&self.config).await?;
        let lines = conn.list(&dir).await?;

        let mut entries = Vec::new();
        for line in lines {
            // Unparseable lines (e.g. "total 12") are skipped silently.
            let Ok(file) = ListFile::try_from(line.as_str()) else {
                continue;
            };
            let name = file.name().to_string();
            if name.is_empty() || name == "." || name == ".." {
                continue;
            }
            let kind = if file.is_directory() {
                EntryKind::Directory
            } else if file.is_symlink() {
                EntryKind::Symlink
            } else {
                EntryKind::File
            };
            let size = if kind == EntryKind::Directory {
                0
            } else {
                file.size() as u64
            };
            entries.push(FileEntry {
                name,
                uri: self.uri_for(&join_ftp_path(&dir, file.name())),
                kind,
                size,
                modified: Some(file.modified()),
            });
        }
        entries.sort_by(|a, b| a.name.cmp(&b.name));
        conn.release();
        Ok(entries)
    }

    async fn stat(&self, path: &str) -> VfsResult<FileEntry> {
        let path = normalize_ftp_path(path);

        // The FTP root is always a directory.
        if path == "/" {
            return Ok(FileEntry {
                name: String::new(),
                uri: self.uri_for(&path),
                kind: EntryKind::Directory,
                size: 0,
                modified: None,
            });
        }

        let mut conn = self.pool.acquire(&self.config).await?;

        // `SIZE`/`MDTM` are NOT reliable kind discriminators: some servers
        // (e.g. libunftp) happily report sizes for directories as well, so the
        // parent directory listing is the authoritative source for the entry's
        // kind, size and timestamp. A missing entry maps cleanly to `NotFound`.
        let (parent, name) = split_parent(&path);
        let lines = conn.list(parent).await?;
        conn.release();

        let file = lines
            .iter()
            .filter_map(|line| ListFile::try_from(line.as_str()).ok())
            .find(|file| file.name() == name)
            .ok_or(VfsError::NotFound { path: path.clone() })?;

        let kind = if file.is_directory() {
            EntryKind::Directory
        } else if file.is_symlink() {
            EntryKind::Symlink
        } else {
            EntryKind::File
        };
        let size = if kind == EntryKind::Directory {
            0
        } else {
            file.size() as u64
        };

        Ok(FileEntry {
            name: name.to_string(),
            uri: self.uri_for(&path),
            kind,
            size,
            modified: Some(file.modified()),
        })
    }

    async fn open_read_stream(&self, path: &str) -> VfsResult<Box<dyn AsyncRead + Send + Unpin>> {
        let path = normalize_ftp_path(path);
        let mut conn = self.pool.acquire(&self.config).await?;
        client_trace("open_read_stream: connection checked out; pre-flight LIST begin");

        // Pre-flight existence check on the same connection. Some servers
        // (e.g. libunftp) answer `RETR` of a missing path with an optimistic
        // `150` and only surface the failure on the data channel, which would
        // turn a missing path into an instantly-empty stream instead of a
        // deterministic [`VfsError::NotFound`].
        let (parent, name) = split_parent(&path);
        let lines = conn.list(parent).await?;
        client_trace("open_read_stream: pre-flight LIST ok");
        let target = lines
            .iter()
            .filter_map(|line| ListFile::try_from(line.as_str()).ok())
            .find(|file| file.name() == name)
            .ok_or(VfsError::NotFound { path: path.clone() })?;
        if target.is_directory() {
            return Err(VfsError::InvalidPath(format!(
                "cannot open a directory as a read stream: {path}"
            )));
        }

        let transfer = {
            let control = conn.control()?;
            client_trace("open_read_stream: RETR begin");
            match control.retr_as_stream(&path).await {
                Ok(transfer) => transfer,
                Err(err) => return Err(map_ftp_err_path(err, &path)),
            }
        };
        client_trace("open_read_stream: RETR stream ready");
        Ok(Box::new(FtpsReadStream {
            inner: Some(BufReader::with_capacity(STREAM_BUF_SIZE, transfer)),
            conn: Some(conn),
        }))
    }

    async fn write_stream(&self, path: &str) -> VfsResult<Box<dyn AsyncWrite + Send + Unpin>> {
        let path = normalize_ftp_path(path);
        let mut conn = self.pool.acquire(&self.config).await?;
        let transfer = {
            let control = conn.control()?;
            match control.put_with_stream(&path).await {
                Ok(transfer) => transfer,
                Err(err) => return Err(map_ftp_err_path(err, &path)),
            }
        };
        Ok(Box::new(FtpsWriteStream {
            inner: Some(BufWriter::with_capacity(STREAM_BUF_SIZE, transfer)),
            finishing: None,
            conn: Some(conn),
            completed: false,
        }))
    }

    async fn create_dir_all(&self, path: &str) -> VfsResult<()> {
        let path = normalize_ftp_path(path);
        if path == "/" {
            return Ok(());
        }
        let mut conn = self.pool.acquire(&self.config).await?;

        let mut current = String::new();
        for segment in path.split('/').filter(|segment| !segment.is_empty()) {
            if current.is_empty() {
                current = format!("/{segment}");
            } else {
                current.push('/');
                current.push_str(segment);
            }
            match conn.mkdir(&current).await {
                Ok(()) => {}
                Err(err) => {
                    // MKD also fails when the directory already exists (e.g. 550);
                    // verify with a listing before giving up.
                    if conn.list(&current).await.is_ok() {
                        continue;
                    }
                    return Err(err);
                }
            }
        }
        conn.release();
        Ok(())
    }

    async fn remove_file(&self, path: &str) -> VfsResult<()> {
        let path = normalize_ftp_path(path);
        let mut conn = self.pool.acquire(&self.config).await?;
        conn.rm(&path).await?;
        conn.release();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debug_config_redacts_password() {
        let config = FtpsConfig::new("ftp.example.com", 21, "alice", "s3cret!");
        let rendered = format!("{config:?}");
        assert!(!rendered.contains("s3cret!"));
        assert!(rendered.contains("***"));
    }

    #[test]
    fn fs_uri_redacts_password_even_with_at_sign() {
        let fs = FtpsFs::new(FtpsConfig::new("ftp.example.com", 21, "bob", "p@ss:word"));
        assert_eq!(
            fs.uri_for("/pub/f.txt"),
            "ftps://bob:***@ftp.example.com:21/pub/f.txt"
        );
        assert_eq!(fs.uri_for("/"), "ftps://bob:***@ftp.example.com:21/");
    }

    #[test]
    fn normalize_ftp_path_variants() {
        assert_eq!(normalize_ftp_path(""), "/");
        assert_eq!(normalize_ftp_path("/"), "/");
        assert_eq!(normalize_ftp_path("a/b"), "/a/b");
        assert_eq!(normalize_ftp_path("/a//b/"), "/a/b");
        assert_eq!(normalize_ftp_path("/a/./b/../c"), "/a/c");
        assert_eq!(normalize_ftp_path("/a/b/../.."), "/");
        assert_eq!(normalize_ftp_path("C:\\data\\sub"), "/C:/data/sub");
    }

    #[test]
    fn split_parent_variants() {
        assert_eq!(split_parent("/pub/files/a.txt"), ("/pub/files", "a.txt"));
        assert_eq!(split_parent("/a.txt"), ("/", "a.txt"));
        assert_eq!(split_parent("a.txt"), ("/", "a.txt"));
    }

    #[test]
    fn join_ftp_path_variants() {
        assert_eq!(join_ftp_path("/", "a.txt"), "/a.txt");
        assert_eq!(join_ftp_path("/pub", "a.txt"), "/pub/a.txt");
        assert_eq!(join_ftp_path("/pub/", "a.txt"), "/pub/a.txt");
    }

    #[test]
    fn map_ftp_err_translates_variants() {
        let secure = FtpError::SecureError(String::from("bad certificate"));
        assert!(matches!(map_ftp_err(secure), VfsError::Tls(_)));

        let io = FtpError::ConnectionError(io::Error::other("reset"));
        assert!(matches!(map_ftp_err(io), VfsError::Io(_)));

        let response = suppaftp::types::Response::new(Status::FileUnavailable, Vec::new());
        let mapped = map_ftp_err_path(FtpError::UnexpectedResponse(response), "/pub/missing");
        assert!(matches!(mapped, VfsError::NotFound { .. }));
    }

    #[test]
    fn pool_stats_start_at_zero() {
        let pool = Pool::new(2);
        let stats = pool.stats();
        assert_eq!(stats.limit, 2);
        assert_eq!(stats.active, 0);
        assert_eq!(stats.live, 0);
        assert_eq!(stats.peak_active, 0);
        assert_eq!(stats.peak_live, 0);
    }
}
