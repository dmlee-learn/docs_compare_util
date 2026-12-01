# Phase 3 — compare-ai-bridge (AI 컨텍스트 브리지)

> 선행: Phase 2 (compare-core) · 후속: Phase 4 (compare-ui가 상태를 공급)

## 1. 목표
GUI의 활성 탭 비교 상태를 외부 AI 어시스턴트가 조회할 수 있도록 **localhost 전용 로컬 API**로 노출한다 (agents.md §4.C). 1차는 HTTP JSON(axum)으로 구현하고, MCP(stdio)는 격리된 후속 작업으로 확장한다.

## 2. 산출물 (Deliverables)
`crates/compare-ai-bridge/src/`: `lib.rs` (WorkspaceState), `server.rs` (axum 라우팅), `dto.rs` (응답 DTO)

## 3. WorkspaceState 설계 (`lib.rs`)
```rust
pub struct WorkspaceState {
    pub tabs: Vec<TabSnapshot>,
    pub active_tab_id: Option<TabId>,
}

pub struct TabSnapshot {
    pub id: TabId,
    pub kind: TabKind,             // Folder | File
    pub left_uri: String,          // 반드시 redact 경유: ftps://user:***@host/path
    pub right_uri: String,
    pub summary: SummaryStats,     // identical/modified/left_only/right_only 카운트
    pub dir_rows: Option<Vec<AlignedDirRow>>,   // Folder 탭
    pub file_hunks: Option<Vec<DiffHunk>>,      // File 탭
}

pub type SharedState = std::sync::Arc<tokio::sync::RwLock<WorkspaceState>>;
```
- UI(egui)가 쓰기, 브리지 서버가 읽기 — `tokio::sync::RwLock` 공유
- **보안 (§4.C.3)**: 바인딩은 `127.0.0.1` 고정, 모든 URI는 `redact_uri` 경유, 평문 자격증명은 상태에 절대 저장 금지

## 4. HTTP 서버 (`server.rs`, axum)
- 기본 주소: `127.0.0.1:49152` (설정 가능, 포트 충돌 시 대체 포트 탐색)
- 엔드포인트:

| 메서드/경로 | MCP 툴 매핑(후속) | 응답 |
|---|---|---|
| `GET /health` | — | 서버 상태/버전 |
| `GET /tabs` | `list_open_tabs` | 전체 탭 + 활성 탭 식별자 |
| `GET /session/active` | `get_active_comparison` | 활성 탭 좌/우 URI(마스킹), 모드, 요약 통계 |
| `GET /session/dir-tree?filter=differing\|missing\|identical&page=N&size=M` | `list_directory_diffs` | 필터된 AlignedDirRow 목록(페이징) |
| `GET /session/file-diff?page=N&size=M` | `get_file_diff_hunks` | 활성 파일 탭의 DiffHunk (대형 diff 안전 페이징) |

- JSON 필드: serde 기반 snake_case 고정 → AI 소비 안정성
- 향후 확장: `rmcp` stdio MCP 모드로 동일 DTO 재사용

## 5. 테스트 계획 (agents.md §5 필수)
| 대상 | 케이스 |
|---|---|
| 통합 | axum test client로 `/tabs`, `/session/active` 조회 — 탭 상태 직렬화 검증 |
| 통합 | FTPS URI 탭에서 응답에 `user:***` 마스킹 적용, 패스워드 필드 부재 확인 |
| 통합 | `/session/file-diff` 페이징 — page/size 파라미터 잘림 검증 |
| 단위 | redact 경유 강제 — 평문 URI 입력 시 빌드 타임 회피(생성자에서만 원본 보유) |

## 6. 완료 기준 (Definition of Done)
- [ ] 게이트 통과: `cargo check/test/clippy --workspace`
- [ ] 모든 응답 페이로드에서 자격증명 평문 0건 (테스트로 검증)
- [ ] `127.0.0.1` 외 바인딩 불가 (설계상 고정)
- [ ] UI 없이도 더미 WorkspaceState로 서버 단독 구동·조회 가능 (Phase 4 연결 전 검증)
