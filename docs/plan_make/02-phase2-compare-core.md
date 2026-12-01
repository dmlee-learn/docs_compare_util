# Phase 2 — compare-core (diff 엔진)

> 선행: Phase 1 (compare-vfs) · 후속: Phase 3 (compare-ai-bridge), Phase 4 (compare-ui)

## 1. 목표
`compare-vfs` 위에서 순수 diff/merge 로직을 수행하는 코어 엔진을 구현한다. 좌/우 행 1:1 정렬 모델, 스트리밍 해시 검증, 규칙 기반 텍스트 비교, 증분 이벤트 스트리밍이 핵심이다 (agents.md §4.B).

## 2. 산출물 (Deliverables)
`crates/compare-core/src/`: `lib.rs`, `models.rs`, `text_diff.rs`, `content_hash.rs`, `dir_diff.rs`, `binary_diff.rs`, `merge.rs`

## 3. 모델 설계 (`models.rs`, 전부 serde 직렬화)
```rust
pub enum DirRowStatus { Identical, Modified, LeftOnly, RightOnly, TypeMismatch, Error }

/// 1:1 정렬 행 — 한쪽에만 있으면 반대쪽은 반드시 None (UI가 빈 플레이스홀더 렌더)
pub struct AlignedDirRow {
    pub left: Option<FileEntry>,
    pub right: Option<FileEntry>,
    pub status: DirRowStatus,
}

pub enum ChangeType { Equal, Inserted, Deleted, Modified }

pub struct InlineSpan { pub start: usize, pub end: usize }  // 단어/문자 하이라이트 구간

pub struct DiffHunk {
    pub left_start: Option<usize>, pub left_lines: Vec<String>,
    pub right_start: Option<usize>, pub right_lines: Vec<String>,
    pub change: ChangeType,
    pub left_inline: Vec<InlineSpan>, pub right_inline: Vec<InlineSpan>,
}

pub enum SyncAction { CopyLeftToRight, CopyRightToLeft, DeleteLeft, DeleteRight }

pub struct TabSession { /* 비교 경로, 규칙, 결과 스냅샷 — 저장/복원용 */ }
```

## 4. text_diff (`text_diff.rs`)
1. `similar` 크레이트로 라인 단위 diff 수행
2. 정렬 확장 알고리즘: diff ops → 좌/우 시퀀스 → **불일치 구간에 고스트 라인 삽입**
3. 출력:
```rust
pub struct AlignedLine {
    pub left: Option<LineView>,    // None = 고스트(우 전용)
    pub right: Option<LineView>,   // None = 고스트(좌 전용)
    pub change: ChangeType,
    pub left_inline: Vec<InlineSpan>,  // Modified 시 단어/문자 단위 하이라이트
    pub right_inline: Vec<InlineSpan>,
}
// 불변식: aligned.iter().filter(l.is_some()).count() 등 실제 렌더 배열에서
// 좌/우 총 라인 길이(고스트 포함)가 항상 동일
```
4. 규칙 옵션: `ignore_whitespace`, `ignore_crlf` (정규화 후 diff — Tier 3)
5. 인라인 diff: Modified 라인 쌍에 대해 단어/문자 단위 `similar` 재적용

## 5. 콘텐츠 해시 (`content_hash.rs`)
- `FileSystem::open_read_stream` → `tokio::io::BufReader`로 **64KB 청크** 단위 `blake3::Hasher` 갱신
- 전체 파일을 메모리에 로드하지 않음 (§5 표준 2)
- `memmap2`는 로컬 전용 선택적 최적화 (선택 사항)

## 6. dir_diff (`dir_diff.rs`)
- 양측 재귀 순회 → 이름 기준 병합 정렬식 1:1 페어링 → `AlignedDirRow` 생성
- **3단계 콘텐츠 검증 파이프라인**:
  - Tier 1: 크기 + 수정 시각 비교 (동일 → 메타데이터 기준 판정)
  - Tier 2: blake3 스트리밍 해시 비교 (동일 → `Identical` — 타임스탬프 무관)
  - Tier 3: 규칙 활성화 시 텍스트 정규화/text_diff로 CRLF·공백 차이 무시 판정
- `tokio_util::sync::CancellationToken` 수용 → 즉시 `CompareError::Cancelled`
- 증분 이벤트: `DirDiffEvent { Progress, RowReady(AlignedDirRow), Completed, Error }` → mpsc 채널로 UI 전달

## 7. binary_diff (`binary_diff.rs`)
- 스트리밍 64KB 청크 대조로 최초 불일치 오프셋 탐지, hex 덤프 뷰 데이터 생성

## 8. merge (`merge.rs`)
- 2-way: `SyncAction` 목록 생성 + 적용 (모든 쓰기는 `FileSystem::write_stream` 경유)
- 3-way: base/ours/theirs 훅 비교 → 자동 병합 가능 부분 적용, 충돌 훅은 표시 (1차 범위: 충돌 감지·표시)

## 9. 테스트 계획 (agents.md §5 필수)
| 대상 | 케이스 |
|---|---|
| dir_diff | 좌 전용 파일 → `left: Some, right: None` placeholder 행 생성 |
| dir_diff | 크기 동일 + mtime만 다른 동일 콘텐츠 → Tier 2 해시로 `Identical` |
| dir_diff | CRLF vs LF → 규칙 활성화 시 `Identical`, 비활성화 시 `Modified` |
| text_diff | 임의 입력에서 좌/우 정렬 라인 배열 총 길이 항상 동일 (고스트 포함) |
| text_diff | 인라인 하이라이트 구간이 Modified 쌍에서만 생성 |
| dir_diff | CancellationToken 중간 취소 → `Cancelled` 에러 및 이벤트 스트림 종료 |
| merge | 2-way SyncAction 적용 후 재비교 시 `Identical` |

## 10. 완료 기준 (Definition of Done)
- [ ] 게이트 통과: `cargo check/test/clippy --workspace`
- [ ] compare-core 내 `unwrap()/expect()` 0건, `std::fs` 직접 호출 0건
- [ ] 위 테스트 표 전부 통과
- [ ] 대형 파일(수백 MB) 해시 비교 시 메모리 사용량 일정 (스트리밍 확인)
