# RustCompare 개발 실행 계획 — 개요 (Overview)

| 항목 | 내용 |
|---|---|
| 작성일 | 2026-11-25 |
| 기반 문서 | `agents.md` (프로젝트 루트) |
| UI 프레임워크 | **egui/eframe (Option A)** — 확정 |
| 문서 구성 | 본 개요 + 페이즈별 상세 계획 4종 (01~04) |

## 1. 프로젝트 개요
**RustCompare**는 Beyond Compare에서 영감을 받은 Rust 기반의 고성능 크로스플랫폼 파일/디렉터리 비교·머지 도구이다.

핵심 목표 4가지 (agents.md §1):
1. **로컬 & 원격(FTPS) 비교** — 로컬 FS와 FTPS(Explicit/Implicit SSL/TLS) 서버 간 비교·동기화
2. **심층 폴더/콘텐츠 비교** — 스트리밍 해시, 바이트 비교, 규칙 기반 텍스트 diff
3. **탭 기반 다중 세션 GUI** — 폴더 탭에서 파일 클릭 시 사이드바이사이드 파일 탭 오픈
4. **AI 컨텍스트 브리지** — 활성 탭의 diff 상태를 로컬 HTTP/MCP로 외부 AI에 노출

## 2. 전제 조건 / 개발 환경
- Windows (작업 루트: `c:\Users\USER\Desktop\관리\기타\비욘드컴페어`)
- **Rust 1.98.1 / cargo 1.98.1** 확인 완료
- git 2.39.2 확인 완료
- egui(Option A) 선택 → Node/npm 불필요

## 3. 최종 기술 스택 (agents.md §2 준수)

| 용도 | 크레이트 |
|---|---|
| 언어/에디션 | Rust 2021+ |
| 비동기 런타임 | `tokio` (full), `tokio-util` (CancellationToken) |
| FTPS | `suppaftp` (+ TLS 기능: Explicit `AUTH TLS` / Implicit 990) |
| 코어 diff | `similar` (Myers/Patience/Histogram) |
| 디렉터리 순회/병렬 | `ignore`/`walkdir`, `rayon` |
| 스트리밍 해시 | `blake3` (64KB 청크), `memmap2` (로컬 옵션) |
| 트레잇 비동기 | `async-trait` (dyn `FileSystem` 객체 안전성 확보) |
| AI 브리지 | `axum` (HTTP JSON 우선, MCP는 후속) |
| 직렬화 | `serde`, `serde_json` |
| 에러/로깅 | `thiserror`, `anyhow`, `tracing`, `tracing-subscriber` |
| UI | `egui`, `eframe` |
| 테스트 보조 (dev-dep) | `libunftp` — 로컬 FTPS 테스트 서버, `tempfile` — 임시 디렉터리 |

## 4. 워크스페이스 구조 (agents.md §3)

```text
rust-compare/  (작업 루트에 생성)
├── Cargo.toml                  # workspace 정의
├── AGENTS.md
├── doc/plan_make/              # 본 계획 문서
└── crates/
    ├── compare-vfs/            # FileSystem trait + LocalFs + FtpsFs
    ├── compare-core/           # text_diff / dir_diff / binary_diff / merge / models
    ├── compare-ai-bridge/      # WorkspaceState + localhost HTTP/MCP 서버
    └── compare-ui/             # egui 탭 기반 GUI
```

## 5. 모듈 의존성 및 빌드 순서
```
compare-ui ──▶ compare-core ──▶ compare-vfs
     └────────▶ compare-ai-bridge ──▶ compare-core
```
빌드 순서(agents.md §6.1): **Phase 1 (vfs) → Phase 2 (core) → Phase 3 (ai-bridge) → Phase 4 (ui)**
각 페이즈 완료 시마다 검증 게이트 통과 후 다음 페이즈 진행.

## 6. 공통 검증 게이트 (각 페이즈 종료 시 필수)
```powershell
cargo check --workspace
cargo test --workspace
cargo clippy --workspace
```
- 라이브러리 크레이트(vfs/core/ai-bridge) 내 `unwrap()`/`expect()` 0건 확인 (grep 검증)
- 최종 수동 시나리오: 로컬↔로컬, 로컬↔FTPS 비교/동기화, 탭 전환, 스크롤 동기화, AI 브리지 `curl` 조회

## 7. 공통 코딩 표준 (agents.md §5)
1. **라이브러리 제로 패닉**: vfs/core/ai-bridge는 I/O·네트워크·파싱 경로에서 `unwrap()/expect()` 금지 → `Result<T, CompareError>`
2. **스트리밍 우선**: 폴더 콘텐츠 검사 시 전체 파일을 `Vec<u8>`로 로드 금지 → `tokio::io::BufReader` 비동기 스트리밍
3. **테스트 필수 항목**:
   - dir_diff: 한쪽 전용 파일의 AlignedDirRow placeholder, 타임스탬프만 다른 동일 콘텐츠, CRLF vs LF 규칙 동등성
   - text_diff: 고스트 라인 정렬로 좌/우 라인 배열 총 길이 항상 동일
   - ai-bridge: 탭 상태 직렬화 + 자격증명 마스킹 통합 테스트

## 8. 리스크 및 대응

| 리스크 | 대응 |
|---|---|
| FTPS 통합 테스트용 서버 부재 | `libunftp`(dev-dep)로 테스트 내 로컬 FTPS 서버 구동 |
| egui 동기 스크롤·커스텀 페인팅 난이도 | Phase 4 초기에 동기화 스크롤 프로토타입 선행 검증 |
| 대형 원격 폴더 탐색 지연 | `DirDiffEvent` 증분 스트리밍 + 취소 토큰 + 커넥션 풀(2~4) |
| MCP 표준 변동 | 1차 HTTP JSON 구현, MCP는 격리된 후속 작업 |
| Windows CRLF 기본 환경 | Phase 2 규칙 기반 정규화 테스트 필수 포함 |

## 9. 페이즈별 문서 인덱스
| 파일 | 내용 |
|---|---|
| `01-phase1-compare-vfs.md` | 가상 파일 시스템 (LocalFs + FtpsFs) |
| `02-phase2-compare-core.md` | diff 엔진 (text/dir/binary/merge) |
| `03-phase3-compare-ai-bridge.md` | AI 컨텍스트 브리지 서버 |
| `04-phase4-compare-ui.md` | egui 탭 GUI (Beyond Compare 패리티) |
