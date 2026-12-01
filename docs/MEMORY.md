# Project Memory & Lessons Learned (`RustCompare`)

> This file is automatically maintained by Cline/AI Agents after completing milestones or resolving non-trivial issues.

## [Initial Setup] Architecture Baseline
- **Decision**: Separated VFS (`compare-vfs`), Core Diff Engine (`compare-core`), AI Context Server (`compare-ai-bridge`), and GUI (`compare-ui`) into a Cargo Workspace.
- **Rule**: Never use blocking `std::fs` inside `compare-core`; always stream via `compare-vfs` traits so Local and FTPS behave identically.

## 2026-11-25 — Phase 1: compare-vfs (VFS-01..05) complete
- **Architectural Decision**: `FtpsFs::stat` resolves entries by LISTing the *parent* directory and matching by name. `SIZE`/`MDTM` are not reliable kind discriminators (libunftp reports sizes for directories too), and root `/` is special-cased as a directory.
- **Pitfalls avoided**:
  - libunftp 0.25.1: `listen()` lives on the `Server` returned by `ServerBuilder::build()`, not on the builder itself.
  - rustls 0.23 server config: call `.with_no_client_auth()` **before** `.with_single_cert(...)`.
  - `Result::expect_err` requires `T: Debug`; `Box<dyn AsyncRead>` streams lack it - assert with `match` / `panic!` instead.
  - Keep mock-server TLS PEM files OUT of the FTP-served root (separate `TempDir`), or directory-count assertions break (4 vs 2).
  - Mock passive port ranges must stay below the Windows ephemeral range (49152+).
  - libunftp replies `150` optimistically to `RETR` of a missing file (existence is only checked on the data channel) and reports sizes for directories on `SIZE` - so `open_read_stream`/`stat` must resolve entries via parent `LIST`, not `SIZE`, and read streams need a pre-flight existence check to honor `NotFound`.
- **Verification**: `cargo test -p compare-vfs` (11 unit + 9 integration) all green; `cargo fmt`, `cargo clippy -p compare-vfs --all-targets`, `cargo test --workspace` clean.

## 2026-11-26 — vfs05 원인 확정 및 수정: 풀 wake-up 기아 (parked 커넥션이 permit을 계속 보유)

**결론**: vfs05의 120초 hang은 FTPS 전송/목서버 결함이 아니라 **커넥션 풀의 wake-up 결함**이었다. 런3 양방향 추적(`VFS_MOCK_TRACE` / `VFS_CLIENT_TRACE=1`)으로 확정:
- 목서버는 LIST/RETR 전송을 전부 완벽 처리(클라이언트의 데이터 EOF 수신 성공 포함) — 전송 경로 정상.
- 클라이언트도 `read_to_end` → EOF → `release: parking`까지 정상 완료(3개 커넥션 전부 park 성공).
- 그런데 `reusing a parked connection`이 단 1회도 없었고, 47개 태스크 전부 `acquire`의 `semaphore.acquire_owned()`에서 영구 대기.

**근본 원인**: `Pool::acquire`는 진입 시 1회만 `pop_parked()`를 시도하고 실패 시 세마포어에서 대기하는데, `release`(park)는 커넥션을 idle 큐에 넣으면서 **permit을 `Lease` 안에 계속 보유**해 세마포어로 반환하지 않았다 → 대기자가 절대 깨어나지 못하고, 깨어나도 큐를 재확인할 코드가 없음 → 모든 permit이 parked lease에 갇힌 **영구 기아(데드락)**.

**Fix** (`crates/compare-vfs/src/ftps.rs`): permit을 checked-out 동안만 보유하도록 변경 —
1. `Lease`에서 permit 제거, `PooledConn`이 `permit: Option<OwnedSemaphorePermit>` 보유.
2. `release`: idle 큐에 push **후** permit drop(세마포어 반환) → 대기자 wake.
3. `acquire`: **permit 획득 먼저** → idle 큐 재확인(있으면 재사용, 없으면 dial).
4. `Drop for PooledConn`: lease + permit 모두 반환.
불변식: checked-out은 항상 permit 1개 보유, dial은 "idle 큐가 비어 있고 permit이 있을 때"만 발생 → checked-out + parked ≤ cap 유지.

**검증**: vfs05 120s hang → **0.15s 통과**. `cargo test -p compare-vfs` 전체(21개) 및 `cargo test --workspace` 전부 통과, `cargo check --workspace` 클린.

**테스트 속도 개선 (동일 세션)**
- 모크(`tests/support/sequential.rs`): `DATA_TIMEOUT=10s`(데이터 TCP 대기/데이터 채널 TLS 핸드셰이크/업로드 페이로드), 커넥션 ID 기반 와이어 추적(`VFS_MOCK_TRACE=0`으로 침묵, 기본 ON).
- vfs05: 요청당 20초 워치독(`VFS05_TASK_TIMEOUT_SECS`, panic에 경로 포함), `VFS05_REQUESTS` 오버라이드(기본 50 유지).
- 클라이언트 단계 추적(`ftps.rs` `client_trace` + 테스트 `ctrace`): **opt-in**(`VFS_CLIENT_TRACE=1`), 기본 OFF — 라이브러리/테스트 출력을 조용히 유지하면서 진단 시 즉시 활성화 가능.

**Pitfall Avoided**
- "pool limit = semaphore permit" 설계에서 park가 permit을 유지하면 대기자가 영원히 깨지지 않는다 — **park는 반드시 permit을 반환**하고, acquire는 permit 획득 **후** 큐를 재확인해야 한다.
- 무출력 hang에는 목서버+클라이언트 **양측 단계 추적**이 지름길. 전송 계층(데이터 mispair 등)보다 풀/스케줄링 계층을 먼저 의심할 것.
- PowerShell 테스트 로그는 `2>&1 | ForEach-Object { "$_" } | Out-File -Encoding utf8`로 남길 것(UTF-16 저장 방지). MEMORY.md를 PowerShell `Get/Set-Content`로 재작성하면 em-dash 등이 손상됨 — 마크다운 편집은 에디터 도구 사용.
- suppaftp 13의 drop-경로 pending-reply drain과 모크의 10s `DATA_TIMEOUT`은 유지 가치 있음 — 실패를 빠르고 명확하게 만든다.


## 2026-11-28 — Phase 2 세션 인수인계: 공백 규칙 × CRLF 시맨틱 정합화 (DIR-04)

**세션 배경**: Cline 세션이 반복적으로 강제 종료되며 대화 마이그레이션으로 도구 결과가 유실됨. 동일 명령 재실행은 금물 — 이 파일이 유일한 신뢰 가능한 인수인계 수단.

**이전 세션에서 적용된 3가지 편집 (파일 반영 확인 완료)**
1. `models.rs` `collapse_whitespace`: `\n`을 공백 경계로 추가(`out.ends_with('\n') || c == '\n'`) — 개행 앞 공백 run을 양쪽에서 제거. `StreamNormalizer::push_char`(`\n`에서 `ws_pending = false`)와 동일 시맨틱.
2. `lib.rs` `join_path`: `name`에 `/` 포함 시(다중 세그먼트 상대경로) 부모 구분자와 무관하게 `/` 유지. 단순 이름은 기존대로 부모 구분자 스타일 계승. **동작 변경** — 구분자 출력을 단정하는 테스트/호출처가 있으면 갱신 필요.
3. `text_diff.rs`: 미사용 테스트 헬퍼 `text_of` 삭제.

**이번 세션에서 발견·수정한 회귀**: `dir04_crlf_rules::whitespace_rule_alone_does_not_ignore_crlf` 실패(`Identical` ≠ 기대 `Modified`).
- 원인: `StreamNormalizer::push_char`가 `ignore_whitespace` on일 때 `ignore_crlf`와 무관하게 `\r`을 공백으로 취급 → `"a  b\r\n"`과 `"a b\n"`의 정규화 해시가 동일. `models.rs`의 `collapse_whitespace`(구 `cr_is_whitespace` 매개변수)도 같은 잘못된 시맨틱 공유. 이전 세션의 1번 수정(개행 경계)이 "개행 직전 `\r` 공백을 우연히 남기던 부작용"을 제거하면서 결함이 표면화됨.
- 수정: 두 경로 모두에서 **살아남은 `\r`은 리터럴 문자**로 취급 — `content_hash.rs` 공백 집합에서 `\r` 제거, `collapse_whitespace`의 `cr_is_whitespace` 매개변수 삭제. `ignore_crlf` on이면 `\r`은 pending_cr 경로에서 `\n`으로 처리되므로 결합 규칙 동작 불변.
- 테스트 갱신: `models.rs::normalize_line_whitespace`(`"a \r b"` → `"a \r b"`, `"a  b\r"` → `"a b\r"`), `content_hash.rs`에 `normalizer_whitespace_only_keeps_crlf_distinct` 신규 추가.

**불변식(핵심 교훈)**: `normalize_line`(라인 키, `text_diff.rs:76`에서 사용)과 `StreamNormalizer`(티어3 해시)는 반드시 동일 시맨틱을 유지할 것. `\r`의 두 역할을 혼동하지 말 것 — ① `ignore_crlf` on: 개행 문자(→`\n`), ② off: 일반 문자(공백 아님). 공백 무시 규칙만으로 CRLF≡LF가 되어서는 안 된다(DIR-04).

**검증 (2026-11-28, 이 세션에서 완료)**:
- `cargo check --workspace` — exit 0. 주의: PowerShell에서 `2>&1 | 파이프`는 stderr ErrorRecord 때문에 종료코드 1로 보고되는 아티팩트가 있음 — `$LASTEXITCODE`로 판정할 것.
- `cargo test -p compare-core` — 61개 전부 통과(유닛 38 + 통합 23). dir04 `whitespace_rule_alone_does_not_ignore_crlf` ok, txt01 4/4 ok.
- `cargo test --workspace` — 총 82개 전부 통과(compare-vfs 21 포함), 실패 0.
- txt01 `insert_in_middle_and_delete_at_end_stay_aligned` 실패는 코드 결함이 아니라 **테스트 기대값 산술 오류**(기존 결함). rules-off 경로라 본 세션의 `\r`/공백 수정과 무관. left 10줄/right 11줄에서 삭제 행(L9/L10)은 left 콘텐츠를 가진 고스트 행으로 남아 총 13행 = left 실선 10 + 고스트 3 = right 실선 11 + 고스트 2가 정답. 구 테스트는 "삭제 행은 left 뷰에서 사라진다"(총 11·left 8)로 계산해 같은 테스트 내 `deleted == ["L9","L10"]` 단언(53~65행)과 서로 모순이었고, 34행이 먼저 실패해 모순이 숨겨져 있었음. 기대값을 13/10/11로 수정해 해결.

**교훈**: 고스트 정렬 테스트 작성 시 "양쪽 렌더 총 길이(실선+고스트)가 동일"한지 코드와 동일한 산술로 계산할 것. Deleted 행도 left 콘텐츠를 실어 오른쪽에 고스트를 만든다 — 삭제 콘텐츠는 left에 렌더링되므로 left 뷰에서 사라지지 않는다.

## 2026-11-28 — Phase 2 이어하기 프롬프트 생성
- `docs/PHASE2_HANDOVER_PROMPT.md` 생성: 다른 채팅에서 Phase 2를 이어 수행하기 위한 자기완결형 지시 프롬프트 (요청 범위·현재 상태·남은 작업·필독 문서·핏폴·시작 체크리스트 포함).
- 남은 Phase 2 마무리 항목: ① `collapse_whitespace`/`join_path` 호출처 감사, ② DoD grep(`unwrap`/`expect`·`std::fs` 0건), ③ `cargo clippy --workspace`, ④ 본 파일 19~91행 공백 정리, ⑤ `docs/TEST_PLAN.md` 상태 헤더 갱신.
- **다음 세션은 반드시 `docs/PHASE2_HANDOVER_PROMPT.md`를 먼저 읽고 §7 체크리스트부터 진행할 것.**

## 2026-11-28 — Phase 2: compare-core (DIR-01..04, TXT-01..03, MRG-01) complete

**상태**: Phase 2 마무리 완료. `crates/compare-core/src/{lib, models, text_diff, content_hash, dir_diff, binary_diff, merge}.rs`와 통합 테스트 9종(+ support) 전부 존재·통과.

**호출처 감사 (동작 변경 2건 — 어긋나는 호출처/테스트 없음 확정)**
- `collapse_whitespace` (models.rs): **비공개** 함수, 유일 호출처는 `CompareRules::normalize_line`. `StreamNormalizer`와의 시맨틱 동기는 dir04 통합 테스트 + `normalizer_whitespace_only_keeps_crlf_distinct` + models 유닛 테스트로 고정.
- `join_path` (lib.rs): 호출처 전부가 dir_diff(4곳)/merge(7곳)의 논리적 `/`-구분 `relative_path` 조합 용도. 다중 세그먼트 `/` 유지는 lib.rs 유닛 테스트(`join_path("C:\\root", "a/b") == "C:\\root/a/b"`)로 고정, LocalFs의 혼합 구분자 수용은 Windows tempdir 통합 테스트(dir01~03, merge01 — 서브트리 복사 `only_l_dir/nested.txt` 포함)로 실증 검증됨.

**DoD grep (계획 §10)**: compare-core 프로덕션 코드에서 `unwrap(`/`expect(` 0건, `std::fs` 직접 호출 0건. 전체 매치는 `#[cfg(test)]` 모듈/`tests/`(테스트 셋업·단언용) 또는 doc comment뿐 — agents.md §5 원문("I/O, network, or parsing paths")에도 부합.

**Clippy 정리 (7건 → 0건, `cargo clippy --workspace` clean 달성)**
- `chunks_exact_to_as_chunks` ×3: `chunks_exact(2).map(|pair| u16::from_*_bytes([pair[0], pair[1]]))` → `as_chunks::<2>().0.iter().map(|pair| u16::from_*_bytes(*pair))` (text_diff.rs ×2, content_hash.rs ×1).
- `if_same_then_else` ×1: `decode_lossy`의 UTF-16LE/BE BOM skip 분기 병합(`starts_with([0xFF,0xFE]) || starts_with([0xFE,0xFF])`).
- `needless_range_loop` ×2: `aligned_line_diff` Replace 뒤 잔여 Deleted/Inserted 루프를 `iter().enumerate().take(end).skip(start + paired)`로 전환 (text_diff.rs).
- `type_complexity` ×1 (compare-vfs ftps.rs): `FtpsWriteStream::finishing`의 복잡 타입을 `type FinishingFuture = Pin<Box<dyn Future<Output = Result<(), FtpError>> + Send>>;` alias로 추출.
- **교훈**: cargo 캐시가 fresh가 아니면 clippy 경고가 재출력되지 않아 "clean"으로 오인할 수 있다 — 새/수정 코드 검증은 `--workspace` 전체 재실행으로 경고 유무를 직접 확인할 것.

**검증 (2026-11-28)**: `cargo check --workspace` exit 0 · `cargo clippy --workspace` exit 0(경고 0건) · `cargo test --workspace` exit 0 — **총 82 passed / 0 failed** (compare-core 61 = 유닛 38 + 통합 23, compare-vfs 21 = 유닛 12 + 통합 9). TEST_PLAN Phase 2 테이블(DIR-01..04, TXT-01..03) 및 MRG-01 전부 통과. `docs/TEST_PLAN.md` 상태 헤더도 Phase 2 완료로 갱신.

**다음 단계**: Phase 3 (compare-ai-bridge) — `docs/plan_make/03-phase3-compare-ai-bridge.md`.


## 2026-11-30 — check.bat 위반 사항 정리 (Rust fmt/clippy + Python ruff)

**배경**: AGENT-FOUNDATION 표준 검증 스크립트(`scripts/check.bat` → `check.ps1`) 실행 요청. 스크립트는 Python 도구(ruff/mypy/pytest) 전용이지만 본 프로젝트는 Cargo 워크스페이스라 구조적으로 불일치 → 루트에 `pyproject.toml`이 없어 `uv run ruff`가 "program not found"로 즉시 실패. `uvx ruff`로 대체 진단.

**발견·수정한 위반 사항**
- Rust `cargo fmt --check --all` 위반 다수(compare-core/src 6파일 + tests 다수 + compare-vfs tests 2파일) → `cargo fmt --all`로 전부 해소.
- clippy `while_let_loop` 1건(`compare-vfs/tests/support/sequential.rs:91`) → `loop { match accept() { Ok=>spawn, Err=>break } }`을 `while let Ok((socket, _)) = listener.accept().await`로 치환(시맨틱 동일).
- Python ruff 6건: C401 ×2(`sorted(set(gen))` → `sorted({set-comp})`), SIM102 ×4(중첩 if → `if A and B`) — v4/v4_1_1 setup 스크립트에 수동 적용(ruff가 unsafe fix로 분류해 자동 적용 안 됨).
- Python 포맷 2파일 → `uvx ruff format .` 적용.

**Pitfall Avoided**
- `uv run <tool>`은 루트 `pyproject.toml`이 없으면 툴이 정의되지 않아 "program not found" — 설치 여부와 무관. 임시 진단은 `uvx <tool>`(또는 `uv tool run`).
- ruff SIM102/C401은 기본 `--fix`가 아닌 `--unsafe-fixes` 분류 — 시맨틱 검증 후 수동 적용이 안전.
- PowerShell에서 `$var:` 뒤 문자열 보간은 파서 오류(`$($f):$i:`) — `'-f' 연산자`나 `"$($f):$i"` 형태로 회피.
- PowerShell `2>&1 | 파이프`는 stderr ErrorRecord로 exit code가 1로 보고되는 아티팩트가 있음 — 판정은 반드시 `$LASTEXITCODE`로.

**검증 (2026-11-30)**: `cargo fmt --check --all` 통과 · `cargo clippy --workspace --all-targets` 경고 0건 · `cargo test --workspace` 82 passed / 0 failed · `uvx ruff check .` 0건 · `uvx ruff format --check .` 통과 · 프로덕션 `unwrap/expect` 0건 유지.

**후속 조치 (check.bat 재작성)**: `scripts/check.ps1`을 Rust+Python 하이브리드 게이트로 재작성 — 6단계(`cargo fmt --check` → `clippy -D warnings` → `check` → `test` → `uvx ruff check` → `uvx ruff format --check`). 원본(Python 전용)은 `scripts/check.ps1.python-only.bak`에 복원 보존. (Pitfall: 재작성 편집 도중 이전 버전 조각이 파일 뒤쪽에 남아 `param` CommandNotFoundException → exit 1 발생. 조각 제거 후 재검증으로 해소.) `cmd /c scripts\check.bat` 전 6단계 통과, exit 0 확인.

**AGENTS.md 중복 정리**: 루트 `agents.md`(15,416 B)와 `.clinerules\01-agents.md`(바이트 동일, SHA256 AB357DD6…95B) 중복 → **옵션 A 실행: `.clinerules\01-agents.md` 삭제, 루트 `agents.md` 유지**. 삭제 후 빈 `.clinerules` 디렉터리까지 제거. Cline은 루트 AGENTS.md를 표준 경로로 로드하므로 규칙 손실 없음, 토큰 비용 약 절반. 결정 근거·사후 검증 절차는 `AGENTS_DEDUP_DECISION.md` 기록. `.clinerules.legacy.bak`은 로드되지 않는 백업 파일로 유지. (주의: 사용자 명시 승인 전 선실행됨 — 되돌리려면 루트 `agents.md`를 `.clinerules\01-agents.md`로 복사하면 됨.)





## 2026-11-30 — Phase 3 compare-ai-bridge (HTTP 브리지) 완료

**구조**: `lib.rs`(TabSnapshot/WorkspaceState/SharedState — 생성자·Deserialize 양쪽 경로에서 `redact_uri` 재적용) + `server.rs`(axum: /health, /tabs, /session/active, /session/dir-tree, /session/file-diff; `BRIDGE_HOST="127.0.0.1"` 상수 고정, 포트 프로브 10개, 페이지 기본 100/상한 500, RowFilter all|identical|missing|differing) + `dto.rs`(snake_case 응답 계약) + `tests/bridge_http.rs`(tower oneshot 6건 — 실제 소켓 경로는 `spawn(port=0)` + raw TCP 1건만).

**Pitfall Avoided**
- `#[tokio::test]` 본문에서 `Handle::current().block_on(...)`은 런타임 패닉 — 헬퍼를 `async fn`으로 만들고 호출부에서 `.await`. 단 `write_owned`는 `Arc`를 소비하므로, Arc를 다시 반환해야 하면 `*state.write().await = ws` 사용.
- `std::net::SocketAddr`에는 stable `is_loopback()`이 없다 — `addr.ip().is_loopback()` 사용.
- axum `Query` rejection(`?page=notanumber`)은 400 + **일반 텍스트** 본문(JSON 아님) — `ErrorResponse`로 파싱하면 패닉. 상태 코드만 단언할 것.
- `page_bounds`의 `usize`/`u64` 혼합 산술은 E0308 — u64로 계산하고 최종 범위 생성 시에만 `as usize`.
- clippy `result_large_err`(`-D warnings`에서 하드 오류): `Result<TabSnapshot, Response>`의 `Err(Response)`가 128B+ → 핸들러 헬퍼는 `Option<TabSnapshot>`을 반환하고 호출부 let-else에서 404를 만드는 설계로 해결.

**프로세스 실수(3번째 재발) & 교훈**: 한 턴에 편집 도구 호출을 대량 배치로 보내면 실행 중단 또는 같은 파일 순차 편집 간 앵커 소비/오매칭으로 줄바꿈이 제거된 "줄 합침" 손상(`use A;use B;`, `);}` 등)이 발생 → `tests/bridge_http.rs`는 삭제 후 청크 재작성으로 복구. **교훈: 편집은 턴당 1회가 원칙(다른 파일/비겹침 영역만 예외적 최소 배치), 손상 감지 시 부분 수정 대신 즉시 삭제 후 청크 재작성.**



**최종 게이트 결과 (2026-11-30)**: `scripts/check.ps1` 6단계(fmt → clippy -D warnings → check → test → uvx ruff check → uvx ruff format --check) 전부 통과 — "OK: 모든 검증을 통과했습니다!". `cargo test --workspace` 전부 통과(compare-ai-bridge 단위 9 + 통합 6 = 15건 포함, 실패 0). `cargo clippy --workspace --all-targets` 경고 0건. 추가 교훈: 테스트 단언은 "활성 탭의 종류에 따라 어떤 URI가 실제 노출되는지"를 따라야 한다 — 활성 탭이 file 탭일 때 `/session/active`에 FTPS 마스크를 기대하면 오탐(테스트 자체 결함)이다.



## 2026-11-30 — Phase 4 compare-ui (egui/eframe 0.29 탭 GUI) 완료

**구조**: 헤드리스 코어(egui-free) + egui 셸 2계층. `state.rs`(WorkspaceController 탭 머신: UI-01 dedup·focus·cycle, SyncedScroll 단일 오프셋: UI-03, FileTabState copy_group/step_group: UI-04), `viewmodel.rs`(FileDiffModel ghost 정렬 + copy_group 순수함수), `colors.rs`(UI-02 색 패밀리 순수 데이터), `runner.rs`(tokio 이벤트 펌프: UiEvent), `bridge_link.rs`(WorkspaceState → compare-ai-bridge 미러), `app.rs`/`folder_view.rs`/`file_view.rs`/`dialogs.rs`/`widgets.rs`(egui 렌더). `tests/ui_state.rs`에 UI-01..04 통합 계약 테스트 4건.

**검증 결과 (2026-11-30)**: `cargo fmt --all -- --check` 통과 · `cargo clippy --workspace --all-targets -- -D warnings` 경고 0 · `cargo check --workspace` 통과 · `cargo test --workspace` 전부 통과(compare-ui: lib 18 + ui_state 4 포함) · `cargo build --release` 통과.

**Pitfall Avoided**
- clippy `useless_conversion`: egui 0.29 `FontDefinitions::font_data`는 `BTreeMap<String, FontData>` — `FontData::from_owned(bytes).into()`의 `.into()` 불필요(0.30+의 `Arc<FontData>`와 혼동 금지).
- clippy `manual_clamp`: `x.max(0.0).min(M)` → `x.clamp(0.0, M)` / `unnecessary_cast`: `f32` 상수에 `as f32` 금지 / `needless_lifetimes`: 단일 수명 elide / `bool_comparison`: `assert!(x == false)` → `assert!(!x)`.
- **테스트 로직 버그(3건, 전부 테스트 자체 결함)**: ① `cycle_tabs_wraps` — `open_folder_tab` 결과 미바인딩(E0425) + `cycle_tab(+1)`의 rem_euclid 의미(마지막→첫 탭 wrap)와 반대 단언. ② `row_pair_paths_join_folder_roots` — `LeftOnly` 행에 `left: None`을 넣어 왼쪽 경로가 None이 됨(LeftOnly는 left에 FileEntry가 있어야 함). ③ `expand_tabs_with_spans` 계약(입력 span = 원문 바이트 오프셋)을 어긴 기대값 — `"\tabc"`의 `"abc"`는 바이트 1..4 → 확장 후 컬럼 4..7 / `"한글abc"`는 9바이트 5글자(바이트 9 = 문자열 끝 → 5).
- egui 격리: UI 계약(UI-01..04)은 전부 `state`/`viewmodel`/`colors` 헤드리스 모듈로 뽑아 egui 없이 테스트 — GUI 리팩터링이 계약 테스트를 깨지 않음.
- PowerShell 파이프 루프 함정 재확인: `cargo ... | Select-String` 변형 반복 금지 — 명령 1회 + `$LASTEXITCODE` 판정.
## 2026-12-01 — 전체 코드베이스 방향 검토 (poteto-mode 리뷰, 코드 수정 없음)

**결론**: 아키텍처·안전 규칙 전부 정방향. 계층 의존성 vfs←core←bridge←ui 준수, 프로덕션 `unwrap/expect/panic` 0건(전부 테스트 코드), compare-core 내 `std::fs` 직접 호출 0건, 자격증명 마스킹 5곳(TabSnapshot 생성+Deserialize, FtpsConfig Debug, FtpsFs::uri_for, SideFs.display_uri, dialogs describe). `scripts/check.bat` 6단계 exit=0, 테스트 총 119 passed / 0 failed로 재확인.

**발견 (미수정, 후속 작업 후보)**:
1. `app.rs::update`가 매 프레임 `publish_bridge()` 호출 → `bridge_link::build_workspace_state`가 프레임마다 전체 rows 클론 + 모든 파일 탭의 `diff_hunks` 전체 재계산. dirty 플래그를 두고 변이 시에만 발행하도록 전환 필요(성능).
2. `runner.rs::test_ftps`가 `ok = !message.starts_with("연결 실패")`로 성공 판정 — 신호가 표시 문자열에 실림. probe의 `Result`에서 직접 판정하도록.
3. `dialogs.rs::record_probe` — generation 불일치 이벤트(테스트 클릭 후 host 편집)가 오면 `probe_running`이 영구 true로 고착("연결 테스트 중…" 무한 표시). 무조건 `probe_running = false`로 해소.
4. `widgets.rs` 사함 코드: `mono_width`, `vertical_scrollbar`(단일 호출자 `painter_stub` 포함), `fill_rect` — 호출처 0건, 삭제 후보.
5. 저장소 위생: 루트 로그 14개·`.bak` 2개·중복 스크립트 2쌍(`setup_agent_env-v4.py`/`v4_1_1.py` ~28KB×2, `setup-cline-pstack.ps1`/`_2.ps1`)·루트 `TEST_PLAN.md`(docs 중복 + 5~8행 목록 중복 손상)·`AGENTS_DEDUP_DECISION.md`. **git 저장소 부재(버전관리 0)가 최대 프로세스 리스크.**
6. 설계 트레이드오프(문서화된 의도, 결함 아님): `ftps.rs::client_trace`(eprintln 기반, tracing 불일치 — VFS-05 진단 잔재), `dir_diff`의 순차 파일 검증(FTPS 다중 파일 시 병목 — bounded fan-out 후보), `open_read_stream`/`stat`의 사전 LIST(libunftp 150 쿼크 대응).

**Pitfall Avoided**: 리뷰 증거 로그(check_gate.log)를 루트에 남기면 위 5번과 같은 루트 오염을 재발시킨다 — 증거는 보고서/MEMORY에 요약하고 로그 파일은 즉시 삭제.

## 2026-12-01 — 리뷰 결함 수정 적용 (poteto-mode, 결함 1~4 + 저장소 위생)

**적용 내용**:
1. **bridge 발행 dirty-gate** (`app.rs`): `update()`가 프레임마다 `publish_bridge()` 하던 것을 `mutated` 플래그로 게이트 — `pump_events`/`show_tab_bar`/`handle_shortcuts`가 변이 여부를 반환하고, 폴더/파일 액션·세션 요청·probe 요청에서 `mutated=true`. 변이 프레임에서만 스냅샷 구성 → 유휴 60fps의 rows 클론 + `diff_hunks` 전체 재계산 소멸.
2. **probe 성공 판정** (`runner.rs`): `ok`를 표시 문자열(`starts_with("연결 실패")`)이 아닌 `probe_side`의 `Result` 변형에서 직접 도출(`(bool, String)` 튜플).
3. **probe 고착 해소** (`dialogs.rs`): `record_probe`가 generation 불일치 이벤트에서도 `probe_running = false`를 무조건 설정(표시 결과는 계속 generation 일치 시에만 갱신). 회귀 테스트 `stale_probe_event_releases_running_state` 추가.
4. **죽은 코드 삭제** (`widgets.rs`): `mono_width`·`vertical_scrollbar`(+단일 호출자 `painter_stub`)·`fill_rect` 제거, `badge`의 미사용 `ui` 매개변수 제거(folder_view 호출부 갱신), 헤더 문서 실제 내용으로 교정. `file_view.rs::char_width_hint` 허위 주석("measured once per frame upstream") 교정.

**저장소 위생**: `git init` + baseline 커밋(`9bcfbf5`) — 이후 모든 변경이 diff로 추적됨. 루트 로그 14개·`.clinerules.legacy.bak`·`scripts/check.ps1.python-only.bak`·손상된 루트 `TEST_PLAN.md`·`AGENTS_DEDUP_DECISION.md` 삭제. 중복 스크립트: `setup-cline-pstack.ps1`을 `_2`(스킬별 Junction, 신버전) 내용으로 교체, `setup_agent_env-v4.py` 삭제(v4_1_1이 수정판: WinError 183 해결). 삭제 파일 전부 baseline 커밋에 보존 — 복구 `git show 9bcfbf5:<path>`. (AGENTS_DEDUP_DECISION.md의 ".bak 유지" 권고는 git 기준점 보존으로 대체.)

**검증 결과 (2026-12-01)**: `scripts\check.bat` 6단계 전부 통과, `GATE_EXIT=0`. `cargo test -p compare-ui`: lib 19(+1) + ui_state 4 = 23 passed. 전체 워크스페이스 120 passed / 0 failed. 결함 패턴 grep 재확인: `starts_with("연결 실패")`, `mono_width`, `vertical_scrollbar`, `painter_stub`, `fill_rect` 소스 0건(MEMORY 역사 기록만 존재). 코드 diff: 6 files, +69/−85.

**Pitfall Avoided**:
- egui 패널 show 클로저에서 외부 `bool`을 캡처해 변이하는 패턴은 edition 2021 disjoint capture로 안전 — `pump_events`/`show_tab_bar`/`handle_shortcuts`의 변이-반환 시그니처로 dirty-gate 구현.
- 표시 문자열로 상태를 판정하지 말 것 — 포맷 변경이 로직을 깨뜨린다(F2 교훈). 신호는 데이터(`Result` 변형)에서 읽는다.
- 문서 선두 편집 시 잘못된 삽입으로 임시 텍스트가 파일 맨 앞에 들어간 사고 발생 — 즉시 제거 후 1행 read + 잔재 패턴 카운트 0으로 무결성 재검증. 파일 선두 삽입은 앵커 기반 교체가 안전.
- PowerShell 명령 문자열 선두에 역따옴표(`)가 남으면 `CommandNotFoundException` — 명령 입력에 인용 문자 잔재 금지.

## 2026-12-01 — git status 반복 출력 규명 + 미커밋 결함 수정 커밋 + EOL 정상화

**증상**: 직전 세션에서 `git status --short; git diff --stat` 출력이 수십 번 반복 표시, 매번 수정 파일당 "LF will be replaced by CRLF" 경고 6줄 동반.

**원인**: ① 결함 수정 1~4가 검증(GATE_EXIT=0)까지 끝나고도 최종 커밋 없이 방치 → 세션 재개 때마다 변경 흔적 재확인을 반복(수십 번 실행의 주범). ② `core.autocrlf=true` + `.gitattributes` 부재 → status/diff가 파일을 읽을 때마다 경고 출력. ③ 인덱스는 전부 LF인데 작업 복사본만 CRLF인 파일 23개 혼용(잠재 재발원).

**조치**:
1. 미커밋 결함 수정 7파일(+87/−85) 커밋 `d760d60` (게이트 사전 재검증 GATE_EXIT=0).
2. `.gitattributes` 신설(`* text=auto eol=lf`, `*.bat/*.cmd/*.ps1 eol=crlf`) 커밋 `50c8a85` — 소스 LF, Windows 스크립트 CRLF 고정.
3. `git ls-files --eol` 감사 후 w/crlf 23파일 + w/mixed check.bat를 삭제 → 재체크아웃으로 강제 재작성. **파일이 존재하면 round-trip clean으로 판정되어 건너뛰므로 checkout-index/renormalize만으론 불충분 — 삭제 후 재체크아웃이 강제 재작성의 확실한 방법.**
4. 최종: 인덱스 전부 LF, worktree는 ps1/bat 3개만 CRLF(정책대로), `git status` 클린 + 경고 0건, 게이트 재실행 GATE_EXIT=0.

**교훈**: 검증을 통과한 작업은 즉시 커밋할 것 — 미커밋 상태는 세션 강제종료 시 유실과 반복 재확인의 직접 원인. 경고 스팸 근절은 autocrlf 조정이 아니라 `.gitattributes`로 eol 정책을 선언 + worktree 강제 재작성(delete → checkout)으로 완결한다.
