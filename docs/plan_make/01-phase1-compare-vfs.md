# Phase 1 — compare-vfs (가상 파일 시스템 레이어)

> 선행: 워크스페이스 스캐폴딩 · 후속: Phase 2 (compare-core)

## 1. 목표
로컬 파일시스템과 FTPS 서버를 **동일한 비동기 `FileSystem` 트레잇**으로 추상화하여, `compare-core`가 스토리지 종류를 모르고도 `Local↔Local`, `Local↔FTPS`, `FTPS↔FTPS` 비교를 수행할 수 있게 한다 (agents.md §4.A).

## 2. 산출물 (Deliverables)
- 루트 `Cargo.toml` (workspace) + `crates/{compare-vfs,compare-core,compare-ai-bridge,compare-ui}` 스캐폴딩
- `crates/compare-vfs/src/`: `lib.rs`, `error.rs`, `model.rs`, `local.rs`, `ftps.rs`, `redact.rs`

## 3. 상세 설계

### 3.1 에러 모델 (`error.rs`)
```rust
#[derive(Debug, thiserror::Error)]
pub enum CompareError {
    #[error("IO error: {0}")]
    Io(#[from] std::io::Error),
    #[error("FTPS error: {0}")]
    Ftps(String),
    #[error("TLS error: {0}")]
    Tls(String),
    #[error("invalid path: {0}")]
    InvalidPath(String),
    #[error("operation cancelled")]
    Cancelled,
    #[error("connection pool exhausted")]
    PoolExhausted,
}
pub type CompareResult<T> = Result<T, CompareError>;
```
- 라이브러리 내 `unwrap()/expect()` 절대 금지 (§5 표준 1).

### 3.2 엔트리 모델 (`model.rs`)
```rust
pub struct FileEntry {
    pub name: String,
    pub uri: String,               // file:///C:/... | ftps://host:port/path (redacted)
    pub kind: EntryKind,           // File | Dir | Symlink
    pub size: u64,
    pub modified: Option<std::time::SystemTime>,
}
```

### 3.3 `FileSystem` 트레잇 (`lib.rs`)
```rust
#[async_trait::async_trait]
pub trait FileSystem: Send + Sync {
    async fn list_dir(&self, path: &str) -> CompareResult<Vec<FileEntry>>;
    async fn stat(&self, path: &str) -> CompareResult<FileEntry>;
    async fn open_read_stream(&self, path: &str)
        -> CompareResult<Box<dyn tokio::io::AsyncRead + Send + Unpin>>;
    async fn write_stream(&self, path: &str)
        -> CompareResult<Box<dyn tokio::io::AsyncWrite + Send + Unpin>>;
    async fn exists(&self, path: &str) -> CompareResult<bool>;
}
```
- `async-trait` 사용 이유: `Box<dyn FileSystem>` 객체 안전성 (코어가 로컬/FTPS를 런타임에 혼합 보유).
- **`compare-core`는 `std::fs` 직접 호출 금지** — 모든 접근은 이 트레잇 경유.

### 3.4 LocalFs (`local.rs`)
- `walkdir`/`ignore` 기반 재귀 목록 조회, 숨김 파일 포함 옵션
- `stat`: 크기 + 수정 시각, `open_read_stream`: `tokio::fs::File` 래핑

### 3.5 FtpsFs (`ftps.rs`)
- `suppaftp` async + TLS 기능 (`native-tls` 또는 `async-rustls`)
- `FtpsConfig`:
  - `mode`: **Explicit**(기본 21, `AUTH TLS`) | **Implicit**(990)
  - `tls_verify`: Strict CA 검증 | 셀프사인 허용 (내부 서버용)
  - `credentials`: 사용자/비밀번호
  - `max_connections`: 2~4 (`tokio::sync::Semaphore` 커넥션 풀)
- 패시브 모드 `PASV`/`EPSV` 지원
- 동작 정책: 작업별 커넥션 획득→반환, 끊긴 커넥션 재연결, 타임아웃 설정
- 디렉터리 스캔 동시성 상한 준수 → 서버 커넥션 한도 보호

### 3.6 자격증명 마스킹 (`redact.rs`)
- `redact_uri("ftps://user:pass@host/path")` → `"ftps://user:***@host/path"`
- 코어·AI 브리지가 URI를 외부로 노출할 때 반드시 경유 (Phase 3에서 재사용)

## 4. 테스트 계획
| 종류 | 대상 | 내용 |
|---|---|---|
| 단위 | LocalFs | tempdir에서 list_dir/stat/읽기·쓰기 스트림 검증 |
| 통합 | FtpsFs | `libunftp`(dev-dep) 로컬 FTPS 서버 + 셀프사인 허용 모드로 list_dir/업로드/다운로드, 동시성 상한(Semaphore) 동작 확인 |
| 단위 | redact | 마스킹 정확성, 평문 패스워드 부재 확인 |

## 5. 완료 기준 (Definition of Done)
- [ ] `cargo check --workspace`, `cargo test --workspace`, `cargo clippy --workspace` 통과
- [ ] compare-vfs 내 `unwrap()/expect()` 0건
- [ ] 모든 파일 접근이 `FileSystem` 트레잇 경유 (로컬 전용 API 노출 없음)
- [ ] Explicit/Implicit FTPS 연결 및 TLS 검증 옵션 동작 확인
