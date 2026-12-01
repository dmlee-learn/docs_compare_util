# Phase 2 이어하기 프롬프트 — RustCompare `compare-core`

> **용도**: 이 문서 전체를 새 Cline 채팅에 붙여넣어 Phase 2(compare-core) 작업을 이어서 수행시키기 위한 자기완결형 지시 프롬프트. (2026-11-28, 세션 반복 강제종료로 인한 인수인계용)

---

## 1. 개발 요청 사항 (무엇을 개발해달라고 요청했는가)

**프로젝트**: RustCompare — Beyond Compare에서 영감을 받은 Rust 기반 크로스플랫폼 파일/디렉터리 비교·머지 도구. Cargo Workspace 4크레이트: `compare-vfs` → `compare-core` → `compare-ai-bridge` / `compare-ui`.

**현재 단계 = Phase 2**: `crates/compare-core`에 diff/merge 코어 엔진 구현. 원문 계획: `docs/plan_make/02-phase2-compare-core.md`.

요청 산출물:
- **models.rs** (serde 직렬화): `DirRowStatus`, `AlignedDirRow{left:Option<FileEntry>, right:Option<FileEntry>, status}` (한쪽 전용이면 반대쪽 반드시 `None` → UI 빈 플레이스홀더), `ChangeType`, `InlineSpan`, `DiffHunk`, `SyncAction`, `TabSession`
- **text_diff.rs**: `similar` 라인 diff → 불일치 구간 고스트 라인 삽입 → `AlignedLine` 배열 (**불변식: 좌/우 총 렌더 길이(고스트 포함) 항상 동일**), 규칙 옵션 `ignore_whitespace`/`ignore_crlf`(Tier 3), Modified 쌍 단어/문자 인라인 스팬, 인코딩 감지(UTF-8/UTF-16LE/바이너리)
- **content_hash.rs**: `FileSystem::open_read_stream` → 64KB 청크 `blake3::Hasher` 스트리밍 (전체 파일 메모리 로드 금지), raw + 정규화 해시
- **dir_diff.rs**: 재귀 순회 → 이름 기준 1:1 페어링 → `AlignedDirRow`, **3단계 검증**(Tier1 크기+mtime → Tier2 blake3 → Tier3 규칙 정규화), `CancellationToken` → `CompareError::Cancelled`, `DirDiffEvent{Progress, RowReady, Completed, Error}` mpsc 증분 스트리밍
- **binary_diff.rs**: 스트리밍 청크 대조(최초 불일치 오프셋) + hex 덤프 뷰 데이터
- **merge.rs**: 2-way `SyncAction` 계획/적용(쓰기는 `FileSystem::write_stream` 경유) + 3-way merge(자동 병합, 충돌 표시)
- **공통 제약**: `std::fs` 직접 호출 금지(반드시 `compare_vfs::FileSystem` trait 경유), 라이브러리 내 `unwrap()/expect()` 0건, 모든 실패는 `Result<T, CompareError>`

**필수 테스트** (`docs/TEST_PLAN.md` Phase 2 + 계획 §9):
DIR-01 1:1 정렬 플레이스홀더 / DIR-02 mtime만 다른 동일 콘텐츠 → Tier2 해시로 Identical / DIR-03 크기·시각 동일+내용 다름 → ContentDiff / DIR-04 CRLF vs LF 규칙 동등성(**규칙 off면 `Modified`, whitespace 규칙만으로 CRLF≡LF 안 됨**) / TXT-01 고스트 1:1 정렬 불변식 / TXT-02 인라인 하이라이트 / TXT-03 인코딩 폴백·바이너리 라우팅 / dir05 취소 / merge01 2-way SyncAction 적용 후 재비교 Identical

## 2. 현재 진행 상태 (2026-11-28 기준, 이미 완료 — 재구현 금지)

- **Phase 1 완료**: compare-vfs (VFS-01..05), 유닛11+통합9 = 21 tests green.
- **Phase 2 구현 사실상 완료**: `crates/compare-core/src/{lib, models, text_diff, content_hash, dir_diff, binary_diff, merge}.rs` 전부 존재. 테스트 `tests/{dir01_alignment, dir02_timestamp_content, dir03_same_meta_diff_content, dir04_crlf_rules, dir05_cancellation, merge01_sync_actions, txt01_ghost_alignment, txt02_inline_highlight, txt03_encoding_binary}.rs` + `support/mod.rs` 존재.
- **검증 완료**: `cargo check --workspace` exit 0, `cargo test -p compare-core` 61개(유닛38+통합23) 전부 통과, `cargo test --workspace` 82개 전부 통과(실패 0).
- **직전 세션 완료 수정**: DIR-04 whitespace×CRLF 시맨틱(살아남은 `\r`은 리터럴 — `content_hash.rs` 공백집합에서 `\r` 제거, `collapse_whitespace`의 `cr_is_whitespace` 매개변수 삭제), txt01 테스트 기대값 산술 오류 수정(총13 = left 실10+고스트3 = right 실11+고스트2).
- **동작 변경 2건(호출처 감사 미완료)**: `lib.rs::join_path`(다중 세그먼트 이름은 `/` 유지), `models.rs::collapse_whitespace`(개행을 공백 경계로 처리).

## 3. 남은 작업 (이어서 실행할 것 — Phase 2 마무리)

1. **호출처 감사**: `collapse_whitespace`, `join_path` 사용처 전수 검색 → 동작 변경과 어긋나는 호출처/테스트가 없는지 확인(현재 82테스트 전부 통과라 대규모 문제 가능성은 낮음). 결과를 `docs/MEMORY.md`에 기록.
2. **DoD grep 검증** (계획 §10): compare-core 내 `unwrap(`/`expect(` 0건, `std::fs` 직접 호출 0건 확인.
3. **`cargo clippy --workspace`** 게이트 통과 확인(아직 core에 대해 미확인).
4. **`docs/MEMORY.md` 정리**: 19~91행 공백 블록 제거(에디터 도구만 사용), Phase 2 완료 마일스톤 항목 추가.
5. **`docs/TEST_PLAN.md` 상태 헤더 갱신**: 현재 "Phase 1 complete" 표기 → Phase 2 완료(테스트 수·날짜 명기)로 갱신.
6. 완료 후 사용자에게 **Phase 3(compare-ai-bridge) 착수 여부** 확인. Phase 3 계획: `docs/plan_make/03-phase3-compare-ai-bridge.md`.

## 4. 작업 시작 전 필독 참조 문서 (이 순서로 읽을 것)

1. `AGENTS.md` (프로젝트 루트) — 아키텍처·코딩 표준·테스트 규칙
2. `docs/MEMORY.md` — 전체, 특히 2026-11-26(vfs05 풀 wake-up)과 2026-11-28(DIR-04, txt01, 세션 인수인계) 항목. **세션 중단 이력 때문에 이 파일이 유일하게 신뢰 가능한 상태 기록**
3. `docs/TEST_PLAN.md` — 페이즈별 테스트 ID 정의
4. `docs/plan_make/00-overview.md`, `docs/plan_make/02-phase2-compare-core.md` — 원계획(요청 사항 원문)
5. `crates/compare-core/src/` 각 모듈 + `crates/compare-core/tests/`

## 5. 필수 프로토콜 & 코딩 규칙

- **자가검증 루프**: Rust 파일 생성/수정 시마다 `cargo check --workspace`, 로직 변경 시 `cargo test --workspace` 실행 후 종료. 실패 시 수정·재실행해 exit 0 확인.
- **MEMORY.md 관리**: 마일스톤마다 요약 추가. **반드시 에디터 도구로 편집** (PowerShell `Get/Set-Content` 재작성 시 em-dash 등이 손상됨).
- **테스트 ID 준수**: TEST_PLAN.md의 DIR-01..04, TXT-01..03에 대응하는 테스트가 전부 통과해야 Phase 2 완료 선언 가능.
- **스타일**: 라이브러리 제로 패닉 / 스트리밍 우선 / VFS trait 경유 / `similar`·`blake3` 등 계획 문서가 지정한 크레이트만 사용.

## 6. 알려진 함정 (재발 방지)

- **PowerShell 종료코드 아티팩트**: `cargo ... 2>&1 | 파이프`는 stderr ErrorRecord 때문에 성공해도 exit 1로 보일 수 있음 → `$LASTEXITCODE`로 판정.
- **고스트 정렬 산술**: 양쪽 렌더 총 길이(실선+고스트)가 동일해야 함. Deleted 행은 left 콘텐츠를 실어 오른쪽에 고스트를 만듦 → left 뷰에서 사라지지 않음. (txt01 사례: 총13 = left 실10+고스트3 = right 실11+고스트2)
- **`\r` 이중 역할**: `ignore_crlf` on이면 개행 문자(→`\n`), off면 일반 문자(공백 아님). `normalize_line`(라인 키)과 `StreamNormalizer`(티어3 해시)의 시맨틱을 항상 동기 유지.
- **세션 중단 대응**: 이 프로젝트는 Cline 세션이 반복 강제종료된 이력이 있음. 도구 호출은 **한 번에 하나씩**만 발행하고 결과를 확인한 뒤 다음 진행. 중단된 배치 명령의 **동일 재실행 금지** — 먼저 파일을 다시 읽어 실제 디스크 상태를 확인할 것.

## 7. 세션 시작 시 첫 행동 (체크리스트)

- [ ] `docs/MEMORY.md` 읽기 (공백 블록 19~91행 존재 여부 확인)
- [ ] 위 §3 남은 작업 1→5 순서대로 수행 (각 단계마다 결과 검증)
- [ ] 전체 게이트: `cargo check/test/clippy --workspace` → `$LASTEXITCODE` 확인
- [ ] MEMORY.md·TEST_PLAN.md 갱신 → Phase 2 완료 보고
