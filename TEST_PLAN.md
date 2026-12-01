# Test Plan — Phase 3 compare-ai-bridge

## Unit tests (`cargo test -p compare-ai-bridge --lib`)
- `lib.rs::tests` (4)
  - `snapshot_constructor_redacts_both_uris`: FTPS credentials masked to `ftps://user:***@host`.
  - `snapshot_deserialize_reredacts_credentials`: Deserialize path re-masks too.
  - `workspace_open_focus_close_and_activate`: open focuses; unknown activate=false; closing focused tab clears focus.
  - `workspace_state_serde_roundtrip_preserves_rows_and_hunks`.
  - `snapshot_deserialize_reredacts_credentials`: Deserialize path re-masks too.
  - `workspace_open_focus_close_and_activate`: open focuses; unknown activate=false; closing focused tab clears focus.
  - `workspace_state_serde_roundtrip_preserves_rows_and_hunks`.
- `server.rs::tests` (3)
  - `filter_parse_accepts_known_names_and_rejects_others`
  - `filter_matches_status_families` (All=6, Identical=1, Missing=2, Differing=3)
  - `page_bounds_defaults_clamps_and_slices` (default 100, clamp [1,500], empty pages)
- `dto.rs::tests` (2)
  - `health_response_serializes_snake_case`
  - `tab_summary_flattens_summary_counters` (masking preserved)

## Integration tests (`tests/bridge_http.rs`, tower oneshot)
- `tabs_and_active_session_serialize_snake_case`: `/tabs`, `/session/active`, `/health` field checks.
- `ftps_credentials_never_reach_responses`: no raw `s3cret` anywhere; `alice:***@...` mask kept.
- `dir_tree_filters_and_pages`: all/differing/missing/identical counts, page/size slicing, `invalid_filter` 400.
- `file_diff_pagination_and_kind_guards`: 25 hunks pagination (default/p1/last/empty), size clamp 500, bad query 400 (status-only assertion — Query rejection body is not JSON).
- `session_endpoints_guard_tab_kinds_and_empty_state`: empty state → 404 `no_active_tab`; file tab + dir-tree → 400 `not_folder_tab`; folder tab + file-diff → 400 `not_file_tab`.
- `live_server_serves_http_on_loopback`: real `spawn(port=0)`, loopback assertion, raw TCP `/health` 200, no raw credential on the wire.

## Gate
`powershell -ExecutionPolicy Bypass -File .\scripts\check.ps1` (fmt + check + test + clippy)


## 단위 테스트 (`cargo test -p compare-ai-bridge --lib`)
- `lib.rs::tests` (4건)
  - `snapshot_constructor_redacts_both_uris`: `TabSnapshot::new`가 FTPS 자격증명을 `ftps://user:***@host`로 마스킹.
  - `snapshot_deserialize_reredacts_credentials`: Deserialize 경로도 재마스킹(역직렬화 우회 방지).
  - `workspace_open_focus_close_and_activate`: open→활성화, activate(없는 id)=false, 포커스된 탭 닫으면 active 해제.
  - `workspace_state_serde_roundtrip_preserves_rows_and_hunks`: rows/hunks가 직렬화 왕복에서 보존되고 재마스킹은 등가.
- `server.rs::tests` (3건)
  - `filter_parse_accepts_known_names_and_rejects_others`
  - `filter_matches_status_families` (All=6, Identical=1, Missing=2, Differing=3)
  - `page_bounds_defaults_clamps_and_slices` (기본 100, 클램프 [1,500], 빈 페이지)
- `dto.rs::tests` (2건)
  - `health_response_serializes_snake_case`
  - `tab_summary_flattens_summary_counters` + 자격증명 마스킹 유지

## 통합 테스트 (`tests/bridge_http.rs`, tower oneshot)
- `tabs_and_active_session_serialize_snake_case`: `/tabs`, `/session/active`, `/health` 응답 필드 검증.
- `ftps_credentials_never_reach_responses`: `/tabs`·`/session/active`·`/session/dir-tree` 어디에도 `s3cret` 원문 없음, `alice:***@...` 마스킹 유지.
- `dir_tree_filters_and_pages`: 필터 4종(all/differing/missing/identical) 카운트, page/size 슬라이싱, `invalid_filter` 400.
- `file_diff_pagination_and_kind_guards`: 25 hunks 페이지네이션(기본/1페이지/마지막/빈 페이지), size 클램프 500, 잘못된 쿼리 400.
- `session_endpoints_guard_tab_kinds_and_empty_state`: 빈 상태→404 `no_active_tab`, 파일 탭에서 dir-tree→400 `not_folder_tab`, 폴더 탭에서 file-diff→400 `not_file_tab`.
- `live_server_serves_http_on_loopback`: 실제 `spawn(port=0)` → loopback 바인딩 단언 → raw TCP로 `/health` 200 + 응답에 원문 자격증명 없음.

## 실행 게이트
`powershell -ExecutionPolicy Bypass -File .\scripts\check.ps1` (fmt + clippy -D warnings + check + test + ruff 2단계) — 6단계 전부 통과해야 완료.
