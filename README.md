# RustCompare

Beyond Compare 스타일의 크로스플랫폼 파일/디렉터리 비교·병합 도구 (Rust).

- **로컬 + FTPS**: 로컬 디스크와 FTP over SSL/TLS(Explicit/Implicit FTPS) 서버를 동일한 코드 경로로 비교
- **스트리밍 비교**: 파일 전체를 메모리에 올리지 않고 64 KiB 청크로 스트리밍
- **보안**: FTPS 자격 증명은 항상 마스킹(`ftps://user:***@host/path`)되어 UI/AI 브리지로 전달

## 프로젝트 구조

Cargo 워크스페이스로 구성되어 있으며, 4단계(Phase)로 개발이 진행됩니다.

```text
.
├── Cargo.toml                      # 워크스페이스 정의
├── agents.md                       # 아키텍처/코딩 규칙 (에이전트 지침)
├── docs/
│   ├── TEST_PLAN.md                # 테스트 ID 및 검증 계획
│   ├── MEMORY.md                   # 세션별 결정 사항/교훈 기록
│   └── plan_make/                  # 페이즈별 구현 계획서
└── crates/
    ├── compare-vfs/                # ✅ 완료 (Phase 1): 가상 파일시스템 (로컬 + FTPS)
    ├── compare-core/               # ⬜ 예정 (Phase 2): diff/merge 엔진
    ├── compare-ai-bridge/          # ⬜ 예정 (Phase 3): AI 컨텍스트 브리지 (로컬 HTTP/MCP)
    └── compare-ui/                 # ⬜ 예정 (Phase 4): 탭 기반 GUI (egui/eframe)
```

> **현재 상태**: Phase 1(`compare-vfs`)만 구현 완료. `compare-core`, `compare-ai-bridge`는
> 빈 플레이스홀더 크레이트이고, `compare-ui`는 자리표시자 바이너리입니다.

## 요구 사항

| 항목 | 내용 |
| :--- | :--- |
| Rust 툴체인 | **stable 최신 권장** (edition 2021, `jiff`/`rustls` 0.23 등 의존성 MSRV 고려) |
| 네트워크 | 첫 빌드 시 crates.io 다운로드 필요 (이후 오프라인 빌드 가능) |
| FTPS 테스트 | 외부 서버 불필요 — 인프로세스 목서버(`libunftp`)로 오프라인 실행 |

설치 확인:

```powershell
rustc --version   # 예: rustc 1.98.1
cargo --version
```

## 빌드

워크스페이스 루트에서 실행합니다.

```powershell
# 전체 워크스페이스 디버그 빌드
cargo build --workspace

# 릴리스 빌드 (thin LTO 적용)
cargo build --release

# 컴파일 검증만 (코드 생성 없이 빠른 확인)
cargo check --workspace
```

빌드 산출물:

| 대상 | 경로 |
| :--- | :--- |
| `compare-ui` 바이너리 | `target\debug\compare-ui.exe` / `target\release\compare-ui.exe` |
| 라이브러리 크레이트 | `target\debug\libcompare_vfs.rlib` 등 |

## 실행

### compare-ui (GUI, Phase 4 예정)

```powershell
cargo run -p compare-ui
```

현재는 구현 전이므로 아래 메시지만 출력합니다:

```text
RustCompare UI placeholder - GUI lands in Phase 4 (egui/eframe)
```

### 라이브러리 사용법 (compare-vfs)

`compare-vfs`는 완전히 사용 가능한 라이브러리입니다. `Cargo.toml`에 추가:

```toml
[dependencies]
compare-vfs = { path = "crates/compare-vfs" }   # 워크스페이스 내부 크레이트
```

#### 로컬 파일시스템 (`LocalFs`)

```rust
use compare_vfs::{FileSystem, LocalFs};
use tokio::io::AsyncReadExt;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let fs = LocalFs::new();

    // 디렉터리 나열 (1단계 깊이, 이름 정렬, . / .. 제외)
    for entry in fs.list_dir("C:/data").await? {
        println!("{} {:?} {} bytes", entry.name, entry.kind, entry.size);
    }

    // 단일 엔트리 조회 (없으면 VfsError::NotFound)
    let meta = fs.stat("C:/data/report.txt").await?;
    println!("modified: {:?}", meta.modified);

    // 파일 읽기 스트림 (64 KiB 버퍼링, 전체 로드 없음)
    let mut stream = fs.open_read_stream("C:/data/report.txt").await?;
    let mut text = String::new();
    stream.read_to_string(&mut text).await?;

    Ok(())
}
```

#### FTPS (`FtpsFs`) — Explicit / Implicit TLS

```rust
use compare_vfs::{FileSystem, FtpsConfig, FtpsFs, FtpsMode};
use tokio::io::AsyncWriteExt;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    // Explicit FTPS (기본: AUTH TLS, 포트 21, 커넥션 풀 4)
    let ftps = FtpsFs::new(FtpsConfig::new("ftp.example.com", 21, "user", "password"));

    // Implicit FTPS (포트 990, 연결 즉시 TLS) + 자체 서명 인증서 허용 예:
    // let ftps = FtpsFs::new(
    //     FtpsConfig::new("internal.local", 990, "user", "password")
    //         .with_mode(FtpsMode::Implicit)          // Implicit TLS
    //         .with_allow_invalid_certs(true)         // 내부 서버용 (기본 false)
    //         .with_tls_domain("internal.local")      // SNI/검증 도메인 (기본: host)
    //         .with_max_connections(2),               // 동시 커넥션 상한 (기본 4)
    // );

    // 원격 디렉터리 나열 — 로컬과 동일한 FileSystem 트레잇
    for entry in ftps.list_dir("/pub/files").await? {
        // entry.uri는 항상 자격 증명 마스킹됨: ftps://user:***@host:21/...
        println!("{} {:?} {} bytes [{}]", entry.name, entry.kind, entry.size, entry.uri);
    }

    // 업로드: shutdown()이 데이터 연결 종료 + 서버 완료 응답 대기를 담당 (반드시 호출)
    let mut w = ftps.write_stream("/pub/files/hello.txt").await?;
    w.write_all(b"hello from RustCompare").await?;
    w.shutdown().await?;

    Ok(())
}
```

주요 `FtpsConfig` 빌더:

| 빌더 | 기본값 | 설명 |
| :--- | :--- | :--- |
| `with_mode(FtpsMode)` | `Explicit` | `Explicit`(AUTH TLS, 21) / `Implicit`(990) |
| `with_tls_domain(domain)` | `host` | TLS SNI / 인증서 검증에 쓸 도메인 |
| `with_allow_invalid_certs(bool)` | `false` | 자체 서명/내부 인증서 허용 |
| `with_max_connections(usize)` | `4` | 풀 최대 커넥션 수 (최소 1) |

- **경로 규칙**: `LocalFs`는 OS 네이티브 경로(`C:\data`, `/home/user`), `FtpsFs`는 서버 절대 경로(`/pub/files`).
- **에러 처리**: 라이브러리는 I/O·네트워크 경로에서 절대 panic하지 않으며, 모든 실패는
  `VfsError`(`Io`/`Ftp`/`Tls`/`NotFound`/`InvalidPath`/`Cancelled`/`LeaseConsumed`)로 반환됩니다.

## 테스트

```powershell
# 전체 워크스페이스
cargo test --workspace

# compare-vfs만 (단위 12 + 통합 9 = 21개, 전체 약 1.5초)
cargo test -p compare-vfs

# 개별 통합 테스트 파일 실행
cargo test -p compare-vfs --test vfs05_pool_concurrency

# 특정 테스트 함수만
cargo test -p compare-vfs --lib
```

FTPS 통합 테스트는 인프로세스 목서버(자체 서명 인증서 포함)를 띄우므로
**외부 FTP 서버나 네트워크 없이** 실행됩니다.

### 테스트 파일 구성 (Phase 1 — TEST_PLAN 기준)

| 파일 | 커버 항목 | 내용 |
| :--- | :--- | :--- |
| `tests/vfs01_local.rs` | VFS-01 | 로컬 FS 나열·메타데이터·64 KiB 스트리밍 (4개) |
| `tests/vfs02_explicit_ftps.rs` | VFS-02, VFS-04 | Explicit FTPS + TLS 정책(strict vs self-signed) (3개) |
| `tests/vfs03_implicit_ftps.rs` | VFS-03 | Implicit FTPS(포트 990) 즉시 TLS (1개) |
| `tests/vfs05_pool_concurrency.rs` | VFS-05 | 풀 동시성: 50개 동시 읽기, 커넥션 수 상한 검증 (1개) |

### 테스트 환경변수 (빠른 반복/진단용)

| 변수 | 기본값 | 설명 |
| :--- | :--- | :--- |
| `VFS05_REQUESTS` | `50` | vfs05 동시 읽기 요청 수 |
| `VFS05_TASK_TIMEOUT_SECS` | `20` | 요청당 워치독(초) — 대기 시 panic으로 즉시 실패 (hang 방지) |
| `VFS_MOCK_TRACE` | ON | 목서버 명령 단위 와이어 추적(stderr) — `0`으로 침묵 |
| `VFS_CLIENT_TRACE` | OFF | 클라이언트 단계 추적(풀 acquire/park, RETR, EOF 등) — `1`로 활성화 |

예시 (PowerShell):

```powershell
# 요청 수를 줄여 빠르게 실행
$env:VFS05_REQUESTS = "10"
cargo test -p compare-vfs --test vfs05_pool_concurrency

# 스톨 진단: 클라이언트 + 목서버 양방향 추적
$env:VFS_CLIENT_TRACE = "1"
cargo test -p compare-vfs --test vfs05_pool_concurrency
Remove-Item Env:VFS_CLIENT_TRACE; Remove-Item Env:VFS05_REQUESTS
```

## 코드 품질 도구

```powershell
cargo fmt --all                          # 포맷
cargo clippy --workspace --all-targets   # 린트 (경고 확인)
cargo clippy -p compare-vfs --all-targets
```

## 문제 해결

- **테스트가 hang처럼 보임**: `VFS05_TASK_TIMEOUT_SECS` 워치독이 있어 기본 20초 내에
  경로와 함께 실패합니다. 더 빠른 반복이 필요하면 `VFS05_REQUESTS`를 낮추세요.
- **자체 서명 인증서 서버에 연결 실패**: `FtpsConfig::with_allow_invalid_certs(true)` 사용.
- **목서버 관련 이슈**(인증서 파일을 FTP 루트에 두면 안 됨 등): `docs/MEMORY.md`의 pitfalls 참고.

## 참고 문서

| 문서 | 내용 |
| :--- | :--- |
| [`agents.md`](agents.md) | 아키텍처 규칙, 코딩 표준, 페이즈별 구현 지침 |
| [`docs/TEST_PLAN.md`](docs/TEST_PLAN.md) | 테스트 ID(VFS/DIR/TXT/AI/UI)와 검증 시나리오 |
| [`docs/MEMORY.md`](docs/MEMORY.md) | 세션별 아키텍처 결정, 해결된 pitfalls 기록 |
| [`docs/plan_make/`](docs/plan_make/) | 페이즈별 상세 구현 계획서 |

## 라이선스

MIT

