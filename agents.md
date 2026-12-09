# AGENTS.md - RustCompare (Beyond Compare 클론 with FTPS & AI 브리지)

> **공용 규칙 참조 (필수)**: 모든 작업 시작 시 `.agents/agents.md`를 먼저 읽어 공용 에이전트 규율(코딩 표준, 자체 검증·메모리 프로토콜, 완료 기준, 도구 호출 규율)을 동일하게 적용한다. 본 문서는 RustCompare 프로젝트 특화 사양만 담는다. 두 문서가 충돌하면 본 문서가 우선한다.

## 1. 프로젝트 개요
**RustCompare**는 고성능 크로스 플랫폼 파일 및 디렉토리 비교/병합 도구로, Scooter Software의 *Beyond Compare*에서 영감을 받아 Rust로 작성되었습니다.
핵심 목표:
1. **로컬 및 원격(FTPS) 비교**: 로컬 파일 시스템과 원격 서버 간의 비교 및 동기화(Explicit/Implicit SSL/TLS 기반 FTPS)
2. **심층 폴더 및 내용 비교**: 디렉토리 구조 비교 및 폴더 내 파일 내용 동일성 검증(스트리밍 해시, 바이트 단위 비교, 텍스트 규칙 기반 diff)
3. **탭 기반 멀티 세션 GUI**: 폴더 비교는 탭에서 실행; 파일 클릭 시 새 탭에 사이드바 파일 비교 열기(기존 탭 재사용), 엄격한 행 정렬, 색상 코딩 diff 의미론, 동기화 스크롤
4. **AI 준비 GUI 및 컨텍스트 브리지**: 활성 GUI diff/비교 상태를 구조화된 로컬 인터페이스(MCP 또는 로컬 JSON-RPC/HTTP 서버)로 노출하여 AI 어시스턴트가 현재 활성 탭의 diff를 검사하고 병합 제안

## 2. 기술 스택 및 권장 크레이트
건축 일관성을 위해 에이전트는 다음 크레이트를 선호해야 합니다:
- **언어**: Rust (Edition 2021+)
- **비동기 런타임**: `tokio` (전체 기능 — 네트워크 I/O, FTPS, AI IPC 서버에 필요)
- **FTPS (FTP over SSL/TLS)**: `suppaftp` (Explicit/Implicit FTPS용 `async-rustls` 또는 `native-tls` 기능 활성화)
- **코어 diff 알고리즘**: `similar` (Myers/Patience/Histogram diff 알고리즘)
- **디렉토리 순회 및 병렬 처리**: `ignore` / `walkdir` (로컬), `rayon` (CPU 바운드 diffing)
- **대용량 파일 및 스트림 해싱**: `memmap2` (로컬 메모리 매핑 I/O), `blake3` (빠른 내용 검증을 위한 스트리밍 암호화 해싱)
- **AI 연동 브리지**: `axum` 또는 `jsonrpsee` / `rmcp` (GUI 앱에서 로컬 MCP/REST 엔드포인트 노출)
- **직렬화**: `serde`, `serde_json` (AI 컨텍스트 페이로드 및 세션 프로필용)
- **UI 프레임워크** (시작 전 하나 선택):
  - *옵션 A (네이티브/고속)*: `egui` / `eframe`
  - *옵션 B (웹 기반/모던)*: `tauri` (v2) + React/Svelte + Monaco Editor
- **오류 처리 및 로깅**: `thiserror`, `anyhow`, `tracing`, `tracing-subscriber`

## 3. 아키텍처 및 Cargo 워크스페이스 구조
프로젝트는 VFS(로컬/FTPS), diff 엔진, AI 브리지, UI 간 엄격한 분리를 가진 Cargo 워크스페이스로 구성해야 합니다:

```text
rust-compare/
├── Cargo.toml                  # 워크스페이스 정의
├── AGENTS.md                   # 본 명령 문서
├── crates/
│   ├── compare-vfs/            # 가상 파일 시스템 추상화 (로컬 FS + FTPS over SSL/TLS)
│   │   └── src/
│   │       ├── lib.rs          # `FileSystem` 트레이트 (list_dir, open_read_stream, write_stream, stat)
│   │       ├── local.rs        # 로컬 디스크 구현
│   │       └── ftps.rs         # FTPS (Explicit/Implicit TLS) 구현, 연결 풀 포함
│   ├── compare-core/           # `compare-vfs` 상에서 동작하는 순수 diff 및 병합 로직
│   │   └── src/
│   │       ├── lib.rs
│   │       ├── text_diff.rs    # 행 수준 및 인라인 문자/단어 diff, 고스트 라인 매핑
│   │       ├── dir_diff.rs     # 재귀 폴더 비교, 1:1 정렬 행 쌍
│   │       ├── binary_diff.rs  # 바이트 수준/헥스 diffing
│   │       ├── merge.rs        # 2방향 및 3방향 병합 해결
│   │       └── models.rs       # 직렬화 가능한 TabSession, DiffHunk, AlignedDirRow, SyncAction
│   ├── compare-ai-bridge/      # 활성 GUI 탭 상태를 외부에 노출하는 로컬 API/MCP 서버
│   │   └── src/
│   │       ├── lib.rs
│   │       └── server.rs       # 엔드포인트: get_active_tab, list_open_tabs, get_diff_hunks, get_dir_summary
│   └── compare-ui/             # `compare-core`와 `compare-ai-bridge`를 호스팅하는 탭형 GUI 애플리케이션
```

## 4. 핵심 도메인 규칙 및 구현 가이드라인

### A. 가상 파일 시스템 및 FTPS (`compare-vfs`)
1. **통합 `FileSystem` 트레이트**: `compare-core`는 비교 대상에 대해 `std::fs`를 직접 호출해서는 안 됩니다. 모든 파일 읽기, 디렉토리 목록 조회, 동기화 쓰기는 비동기 `FileSystem` 트레이트를 통해 이루어져야 하므로 `로컬 ↔ 로컬`, `로컬 ↔ FTPS`, `FTPS ↔ FTPS` 비교가 동일한 코드 경로로 동작합니다.
2. **FTPS 보안 및 신뢰성**:
   - **Explicit FTPS (`AUTH TLS`)** 및 **Implicit FTPS (포트 990)** 모두 지원, 수동 모드(`PASV`/`EPSV`) 포함
   - TLS 인증서 검증 옵션 지원 (엄격한 CA 검증 vs 내부 서버용 자체 서명 인증서 허용)
   - 연결 풀 또는 경계된 동시성 (예: `tokio::sync::Semaphore`, 최대 2~4 연결) 구현으로 디렉토리 스캔 시 FTP 서버 연결 한도 초과 방지

### B. 심층 폴더 및 내용 비교 (`compare-core::dir_diff`)
1. **1:1 정렬 디렉토리 행 모델 (`AlignedDirRow`)**:
   - 디렉토리 비교 결과는 짝지어진 행(`left: Option<FileEntry>`, `right: Option<FileEntry>`, `status: DiffStatus`)으로 출력되어야 합니다.
   - 한쪽만 존재하는 항목(`LeftOnly` 또는 `RightOnly`)의 경우 누락된 쪽을 명시적으로 `None`으로 설정하여 UI가 반대쪽에 빈 플레이스홀더 슬롯을 렌더링하고, 모든 일치 항목을 정확한 동일한 수직 행 인덱스에 가로로 정렬합니다.
2. **다단계 내용 검증**:
   - **Tier 1 (메타데이터)**: 파일 크기 및 수정 타임스탬프 비교
   - **Tier 2 (내용 해시 - 빠른 정확 일치)**: 전체 파일을 메모리에 로드하지 않고 `blake3::Hasher`에 파일 바이트를 스트리밍(64KB 청크)하여 해시 일치 시 `IdenticalContent`로 표시
   - **Tier 3 (규칙 기반 텍스트 내용)**: 활성화된 경우(예: "공백/줄 끝 무시"), 정규화된 스트림 또는 `text_diff`를 실행하여 타임스탬프나 `CRLF`/`LF` 차이에도 동일한 내용인지 판단
3. **진행 상황 및 취소**: 디렉토리 비교는 `CancellationToken`을 받아야 하며, 큰 원격 폴더에서도 UI 응답성을 위해 증분 `DirDiffEvent` 업데이트를 UI로 스트리밍해야 합니다.

### C. AI 컨텍스트 브리지 (`compare-ai-bridge`)
1. **라이브 활성 탭 상태 노출**: GUI는 모든 열린 탭과 현재 포커스된 탭을 추적하는 `Arc<RwLock<WorkspaceState>>`를 유지하며, 백그라운드 서버(`compare-ai-bridge`)와 공유 (`127.0.0.1`, 구성 가능 포트 예: `127.0.0.1:49152`, 또는 stdio MCP 모드).
2. **AI 쿼리 기능**: 외부 AI 에이전트는 다음을 질의할 수 있어야 합니다:
   - `GET /tabs` (또는 MCP 도구 `list_open_tabs`): 모든 열린 폴더/파일 비교 탭 반환 및 활성 탭 식별
   - `GET /session/active` (또는 MCP 도구 `get_active_comparison`): 활성 탭의 왼쪽/오른쪽 경로(로컬 또는 FTPS URI), 비교 모드, 요약 통계 반환
   - `GET /session/dir-tree` (또는 MCP 도구 `list_directory_diffs`): 폴더 탭에서 다름/누락/동일한 정렬 행 필터링된 목록 반환
   - `GET /session/file-diff` (또는 MCP 도구 `get_file_diff_hunks`): 파일 비교 탭의 구조화된 diff hunk 반환(행 번호, 컨텍스트 행, 변경 유형 포함, 큰 diff에 대해 페이지 안전하게)
3. **보안**: 엄격하게 `localhost` (`127.0.0.1`)에 바인딩하며, 자격 증명(FTPS 비밀번호)을 AI 컨텍스트 페이로드에 절대 노출하지 않음(URI의 자격 증명은 `ftps://user:***@host/path`로 마스킹).

### D. 탭형 UI / UX 원칙 (Strict Beyond Compare 동등성)
1. **윈도우 탭 관리 (`TabBar`)**:
   - 메인 애플리케이션 창은 상단에 여러 동시 비교 세션(`FolderCompareTab` 및 `FileCompareTab`)을 지원하는 탭 바를 가져야 합니다.
   - 폴더 비교 열기는 `FolderCompareTab`을 엽니다.
   - `FolderCompareTab` 내부에서 파일 쌍을 클릭/더블클릭 시:
     - 정확한 왼쪽/오른쪽 파일 쌍에 대해 `FileCompareTab`이 이미 열려 있는지 확인
     - 열려 있지 않으면 새 `FileCompareTab`을 만들고 즉시 포커스 전환, 사이드바 비교 렌더링
     - 이미 열려 있으면 기존 탭으로 바로 포커스 전환(중복 생성 안 함)
   - 사용자는 폴더 탭과 열린 파일 탭 간에 자유롭게 전환하거나 개별 탭을 닫을 수 있습니다(`x` 버튼 / 중간 클릭 / `Ctrl+W`).
2. **1:1 수평 정렬 및 빈 플레이스홀더 (폴더 및 파일 뷰)**:
   - **폴더 뷰**: 왼쪽 및 오른쪽 트리 pane 분할. 한쪽만 존재하는 파일/폴더의 경우 반대쪽 pane에 정확한 동일한 수직 위치에 빈/해치 처리된 빈 플레이스홀더 행을 렌더링하여 해당 항목들이 절대 수평으로 어긋나지 않도록 합니다.
   - **파일 뷰**: 한쪽에서 추가되거나 누락된 줄이 있을 경우 반대쪽에 비편집 가능한 **고스트/팬텀 빈 줄** (미세한 대각선 해치 또는 음소거 배경)을 삽입하여 동일한 섹션이 항상 정확한 동일한 수평 Y 좌표에 정렬되도록 합니다.
3. **색상 코딩 diff 의미론 (존재 vs 부재 및 수정)**:
   - 사용자가 즉시 콘텐츠가 있는지 없는지, 수정되었는지 알 수 있도록 색맹 친화적인 뚜렷하고 높은 대비의 색상 패밀리 사용:
     - **왼쪽 전용 / 삭제된 콘텐츠**: 왼쪽 pane에 따뜻한 빨강/코럴 배경(특정 누락 문자에 진한 빨강 하이라이트), 오른쪽 pane에 음소거된 회색/해치 처리된 빈 고스트 블록
     - **오른쪽 전용 / 추가된 콘텐츠**: 오른쪽 pane에 시원한 파랑/에메랄드 녹색 배경(특정 추가 문자에 진한 하이라이트), 왼쪽 pane에 음소거된 회색/해치 처리된 빈 고스트 블록
     - **수정된 콘텐츠 (양쪽 모두 존재하지만 다름)**: 양쪽 pane에 엠버/부드러운 노랑 배경, 정확한 차이 나는 단어/문자를 표시하는 더 어두운/채도 높은 인라인 하이라이트
     - **동일한 콘텐츠**: 중립적인 기본 에디터 배경
4. **동기화 스크롤 및 뷰포트 잠금**:
   - 폴더 뷰와 파일 뷰의 왼쪽/오른쪽 pane 모두 잠긴 수직 및 수평 스크롤 오프셋(`ScrollSync`) 공유
   - 한쪽 pane을 스크롤(마우스 휠, 스크롤바 드래그, 트랙패드, 키보드)하면 반대쪽 pane도 동시에 스크롤되어 동일한 비교 영역이 항상 수평으로 정렬
   - Diff Minimap (위치 pane): 문서 전체의 모든 diff를 색상 코딩된 틱으로 표시하여 즉시 diff로 이동, 중앙 가터의 원클릭 복사 화살표(`->`, `<-`)

## 5. 프로젝트 코딩 표준 및 관례
- **라이브러리 내 0 패닉**: `compare-vfs`, `compare-core`, `compare-ai-bridge`는 I/O, 네트워크, 파싱 경로에서 `.unwrap()` 또는 `.expect()`를 절대 사용하지 않음. `Result<T, CompareError>` 사용
- **버퍼링보다 스트리밍**: 폴더 내용 확인 시 전체 파일을 `Vec<u8>`로 읽지 않음. 항상 `tokio::io::BufReader` 기반 비동기 스트리밍 사용
- **테스트**:
  - `dir_diff`에 대한 단위 테스트: 한쪽만 존재하는 파일일 때 `AlignedDirRow` 플레이스홀더 생성, 타임스탬프가 다르지만 동일한 내용, CRLF vs LF 규칙 기반 동일성
  - `text_diff`에 대한 단위 테스트: 고스트 라인 정렬 개수(왼쪽/오른쪽 시각적 라인 배열의 총 라인 길이 항상 동일)
  - `compare-ai-bridge`에 대한 통합 테스트: 탭 상태 직렬화 및 자격 증명 마스킹 검증

## 6. 프로젝트 검증 명령 및 빌드 순서
- **검증 명령**: Rust 파일을 생성/수정할 때마다 `cargo check --workspace`를, 로직/알고리즘 추가·변경 시 `cargo test --workspace`를 실행해 전부 통과를 확인한다(절차는 공용 문서 `.agents/agents.md`의 자체 검증 루프를 따른다). 실패 시 컴파일러/테스트 출력을 분석·수정하고 종료 코드가 0이 될 때까지 재실행한다.

### 점진적 빌드 순서
- Phase 1: `compare-vfs` (`FileSystem` 트레이트 + `LocalFs` + `FtpsFs` Explicit/Implicit TLS)
- Phase 2: `compare-core` (고스트 라인 동일 길이 정렬이 있는 `text_diff`, 스트리밍 blake3 내용 비교, `AlignedDirRow`를 방출하는 재귀 `dir_diff`)
- Phase 3: `compare-ai-bridge` (MCP / 로컬 HTTP JSON 엔드포인트, `WorkspaceState`와 활성 탭 diff 읽기)
- Phase 4: `compare-ui` (탭 창 관리자, 빈 플레이스홀더가 있는 정렬 폴더 diff 뷰, 색상 코딩 diff 영역이 있는 동기화 스크롤 파일 diff 뷰어, FTPS 연결 대화 상자, AI 브리지 상태 표시기)

---

**참고**: 공용 AI 에이전트 규율(코딩 표준, 핵심 원칙, 자체 검증·메모리 프로토콜, 완료 기준, 도구 호출 규율 전문 및 사고 이력)은 `.agents/agents.md`로 분리되어 있으며, 운영 핵심은 매 요청 시 `.clinerules`를 통해 주입됩니다. 원본 영문 사양은 `docs/agentsmd/AGENTS.md`에 보존되어 있습니다.