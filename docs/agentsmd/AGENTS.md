# AGENTS.md - RustCompare (Beyond Compare Clone with FTPS & AI Bridge)

## 1. Project Overview
**RustCompare** is a high-performance, cross-platform file and directory comparison/merging tool written in Rust, inspired by Scooter Software's *Beyond Compare*.
Core goals:
1. **Local & Remote (FTPS) Comparison**: Seamless comparison and synchronization between local filesystems and remote servers via **FTP over Explicit/Implicit SSL/TLS (FTPS)**.
2. **Deep Folder & Content Comparison**: Compare directory structures and verify whether files inside folders have identical content (via streaming hashes, byte-by-byte, or text-rule diffs) even across FTPS.
3. **Tab-Based Multi-Session GUI**: Folder comparison runs in a tab; clicking a file opens a side-by-side file comparison in a new tab (or focuses an existing tab) with strict row alignment, color-coded diff semantics, and synchronized scrolling.
4. **AI-Ready GUI & Context Bridge**: Expose active GUI diff/comparison states via a structured local interface (**MCP - Model Context Protocol** or Local JSON-RPC/HTTP Server) so AI assistants can inspect the currently active tab's diffs and suggest merges.

## 2. Tech Stack & Recommended Crates
Agents MUST prefer these crates to maintain architectural consistency:
- **Language**: Rust (Edition 2021+)
- **Async Runtime**: `tokio` (Full features — required for network I/O, FTPS, and AI IPC server).
- **FTPS (FTP over SSL/TLS)**: `suppaftp` (with `async-rustls` or `native-tls` features enabled for Explicit/Implicit FTPS).
- **Core Diff Algorithm**: `similar` (Myers/Patience/Histogram diff algorithms).
- **Directory Traversal & Parallelism**: `ignore` / `walkdir` (local), `rayon` (CPU-bound diffing).
- **Large File & Stream Hashing**: `memmap2` (local memory-mapped I/O), `blake3` (streaming cryptographic hashing for fast content verification).
- **AI Integration Bridge**: `axum` or `jsonrpsee` / `rmcp` (to expose a local Model Context Protocol / REST endpoint from the GUI app).
- **Serialization**: `serde`, `serde_json` (for AI context payloads and session profiles).
- **UI Framework** *(Select one before starting)*:
  - *Option A (Native/Fast)*: `egui` / `eframe`
  - *Option B (Web-based/Modern)*: `tauri` (v2) + React/Svelte + Monaco Editor
- **Error Handling & Logging**: `thiserror`, `anyhow`, `tracing`, `tracing-subscriber`.

## 3. Architecture & Cargo Workspace Structure
The project MUST be organized as a Cargo Workspace with strict separation between VFS (Local/FTPS), Diff Engine, AI Bridge, and UI:

```text
rust-compare/
├── Cargo.toml                  # Workspace definition
├── AGENTS.md                   # This instruction file
├── crates/
│   ├── compare-vfs/            # Virtual File System abstraction (Local FS + FTPS over SSL/TLS)
│   │   └── src/
│   │       ├── lib.rs          # `FileSystem` trait (list_dir, open_read_stream, write_stream, stat)
│   │       ├── local.rs        # Local disk implementation
│   │       └── ftps.rs         # FTPS (Explicit/Implicit TLS) implementation with connection pooling
│   ├── compare-core/           # Pure diff & merge logic operating over `compare-vfs`
│   │   └── src/
│   │       ├── lib.rs
│   │       ├── text_diff.rs    # Line-level & inline character/word diffing with ghost line mapping
│   │       ├── dir_diff.rs     # Recursive folder comparison with 1:1 aligned row pairs
│   │       ├── binary_diff.rs  # Byte-level / Hex diffing
│   │       ├── merge.rs        # 2-way and 3-way merge resolution
│   │       └── models.rs       # Serializable TabSession, DiffHunk, AlignedDirRow, SyncAction
│   ├── compare-ai-bridge/      # Local API / MCP Server exposing active GUI tab state to external AI
│   │   └── src/
│   │       ├── lib.rs
│   │       └── server.rs       # Endpoints: get_active_tab, list_open_tabs, get_diff_hunks, get_dir_summary
│   └── compare-ui/             # Tabbed GUI application hosting `compare-core` and `compare-ai-bridge`
```

## 4. Core Domain Rules & Implementation Guidelines

### A. Virtual File System & FTPS (`compare-vfs`)
1. **Unified `FileSystem` Trait**: `compare-core` MUST NOT call `std::fs` directly for comparison targets. All file reads, directory listings, and sync writes must go through an async `FileSystem` trait so `Local <-> Local`, `Local <-> FTPS`, and `FTPS <-> FTPS` work identically.
2. **FTPS Security & Reliability**:
   - Support both **Explicit FTPS (`AUTH TLS`)** and **Implicit FTPS (Port 990)**, plus passive mode (`PASV`/`EPSV`).
   - Support TLS certificate verification options (Strict CA validation vs. Allow self-signed certificates for internal servers).
   - Implement connection pooling or bounded concurrency (e.g., `tokio::sync::Semaphore` with 2–4 max connections) so directory scans do not overwhelm the FTP server's connection limit.

### B. Deep Folder & Content Comparison (`compare-core::dir_diff`)
1. **1:1 Aligned Directory Row Model (`AlignedDirRow`)**:
   - Directory comparison results MUST be emitted as paired rows (`left: Option<FileEntry>`, `right: Option<FileEntry>`, `status: DiffStatus`).
   - When an item exists only on one side (`LeftOnly` or `RightOnly`), the missing side MUST explicitly be `None` so the UI renders an empty placeholder slot on the opposite side, keeping all matching items horizontally aligned at the exact same vertical row index.
2. **Multi-Tier Content Verification**:
   - **Tier 1 (Metadata)**: Compare file size and modification timestamp.
   - **Tier 2 (Content Hash - Fast Exact Match)**: Stream file bytes from `compare-vfs` into a `blake3::Hasher` (using 64KB chunks) without loading entire files into RAM. If hashes match, mark as `IdenticalContent`.
   - **Tier 3 (Rules-Based Text Content)**: When enabled (e.g., "Ignore whitespace/line-endings"), normalize streams or run `text_diff` to determine if files have identical content despite timestamp or `CRLF`/`LF` differences.
3. **Progress & Cancellation**: Directory comparisons must accept a `CancellationToken` and stream incremental `DirDiffEvent` updates to the UI so large remote folders remain responsive.

### C. AI Context Bridge (`compare-ai-bridge`)
1. **Live Active-Tab State Exposure**: The GUI must maintain an `Arc<RwLock<WorkspaceState>>` (tracking all open tabs and which tab is currently focused) shared with a background server (`compare-ai-bridge`) on `127.0.0.1` (configurable port, e.g., `127.0.0.1:49152`, or stdio MCP mode).
2. **AI Query Capabilities**: External AI agents must be able to query:
   - `GET /tabs` (or MCP tool `list_open_tabs`): Returns all open folder/file comparison tabs and identifies the active tab.
   - `GET /session/active` (or MCP tool `get_active_comparison`): Returns active tab's left/right paths (local or FTPS URI), comparison mode, and summary stats.
   - `GET /session/dir-tree` (or MCP tool `list_directory_diffs`): Returns filtered list of differing/missing/identical aligned rows in a folder tab.
   - `GET /session/file-diff` (or MCP tool `get_file_diff_hunks`): Returns structured diff hunks (with line numbers, context lines, and change types) for a file comparison tab, paginated safely for large diffs.
3. **Security**: Bind strictly to `localhost` (`127.0.0.1`) and NEVER expose raw FTPS passwords/credentials in AI context payloads (redact credentials in URIs as `ftps://user:***@host/path`).

### D. Tabbed UI / UX Principles (Strict Beyond Compare Parity)
1. **Window Tab Management (`TabBar`)**:
   - The main application window MUST feature a top tab bar supporting multiple concurrent comparison sessions (`FolderCompareTab` and `FileCompareTab`).
   - Opening a folder comparison opens a `FolderCompareTab`.
   - Clicking/double-clicking a file pair inside a `FolderCompareTab`:
     - Checks if a `FileCompareTab` for that exact left/right file pair is already open.
     - If **not open**, creates and appends a new `FileCompareTab` and immediately switches focus to it, rendering the side-by-side comparison.
     - If **already open**, switches focus directly to that existing tab without duplicating it.
   - Users can freely switch between the folder tab and opened file tabs, or close individual tabs (`x` button / middle-click / `Ctrl+W`).
2. **1:1 Horizontal Alignment & Empty Placeholders (Folder & File Views)**:
   - **In Folder View**: Split Left and Right tree panes. If a file/folder exists only on the Left, the Right pane MUST render a blank/hatched empty placeholder row at that exact vertical position (and vice versa) so corresponding items never drift out of horizontal alignment.
   - **In File View**: When lines are added on one side or missing on the other, insert non-editable **ghost/phantom blank lines** (with subtle diagonal hatching or muted background) on the opposite side so identical sections always stay aligned on the exact same horizontal Y-coordinate.
3. **Color-Coded Diff Semantics (Presence vs. Absence & Modification)**:
   - Use distinct, high-contrast, color-blind-friendly color families so users immediately see where content exists vs. where it is missing:
     - **Left-Only / Deleted Content**: Warm Red / Coral tint background on the Left pane (with bold red highlight on specific missing characters), paired with a muted grey/hatched empty ghost block on the Right pane.
     - **Right-Only / Added Content**: Cool Blue or Emerald Green tint background on the Right pane (with bold highlight on specific added characters), paired with a muted grey/hatched empty ghost block on the Left pane.
     - **Modified Content (Both Sides Present, Different)**: Amber / Soft Yellow tint background on both sides, with darker/saturated inline highlights marking the exact differing words/characters.
     - **Identical Content**: Neutral default editor background.
4. **Synchronized Scrolling & Viewport Lock**:
   - Both Left and Right panes in Folder View and File View MUST share a **locked vertical and horizontal scroll offset** (`ScrollSync`).
   - Scrolling either pane (via mouse wheel, scrollbar drag, trackpad, or keyboard) MUST simultaneously scroll the opposite pane so the exact same comparison region remains aligned side-by-side at all times.
   - Include a Diff Minimap (Location Pane) showing color-coded ticks for all diffs across the document for instant jump-to-diff navigation, plus center-gutter one-click copy arrows (->, <-).

5. Coding Standards & Conventions

   - Zero Panics in Libraries: compare-vfs, compare-core, and compare-ai-bridge must NEVER use .unwrap() or .expect() on I/O, network, or parsing paths. Use Result<T, CompareError>.
   - Streaming Over Buffering: Never read entire files into Vec<u8> during folder content checks; always use AsyncRead buffered streaming (tokio::io::BufReader).
   - Testing:
	   - Write unit tests for dir_diff covering 1:1 AlignedDirRow placeholder generation when files exist only on one side, identical content with different timestamps, and CRLF vs LF rules-based equality.
	   - Write unit tests for text_diff verifying ghost-line alignment counts so Left and Right visual line arrays always have the exact same total line length.
	   - Write integration tests for compare-ai-bridge verifying tab state serialization and credential redaction.


6. Cline Self-Verification & Persistent Memory Protocol (Mandatory)
To ensure continuous improvement across tasks (inspired by recursive agent harnessing):
    1. Context Loading: At the start of any non-trivial task, read docs/MEMORY.md (if it exists) to review past architectural decisions, crate-specific workarounds (e.g., suppaftp TLS quirks), and resolved pitfalls.
    2. Self-Verification Loop:
        - Every time you create or modify Rust files, you MUST run cargo check --workspace using the terminal tool before finishing your turn.
        - Whenever logic or algorithms are added/changed, run cargo test --workspace and verify all tests pass.
        - If cargo check or cargo test fails, analyze the compiler/test output, fix the issue, and re-run until the exit code is 0.
    3. Experience Accumulation (docs/MEMORY.md):
        - After completing each milestone or resolving a tricky compiler/async/protocol issue, append a concise entry to docs/MEMORY.md containing:
            - Date & Phase/Task
            - Architectural Decision or Fix
            - Pitfall Avoided (so future sessions do not repeat the same mistake).
    4. Incremental Build Order:
        - Phase 1: compare-vfs (FileSystem trait + LocalFs + FtpsFs with Explicit/Implicit TLS).
        - Phase 2: compare-core (text_diff with equal-length ghost-line alignment, streaming blake3 content comparison, and recursive dir_diff emitting AlignedDirRow).
        - Phase 3: compare-ai-bridge (MCP / local HTTP JSON endpoints reading WorkspaceState and active tab diffs).
        - Phase 4: compare-ui (Tabbed window manager, aligned folder diff view with empty placeholders, synchronized-scroll file diff viewer with color-coded diff regions, FTPS connection dialog, and AI bridge status indicator).

---

<!-- AGENT-FOUNDATION-START -->
# AGENTS.md (AI 에이전트 엔지니어링 표준)

## 1. 작업 전 핵심 원칙 (Core Principles)
- **기반 우선 (Subtract Before You Add):** 새 코드를 작성하기 전에 불필요한 죽은 코드와 중복 검증 로직부터 제거한다.
- **규칙의 코드화 (Encode Lessons in Structure):** 동일한 실수를 교정받았다면 이 문서에 줄을 추가하는 대신 린트 규칙, 타입 제약, 테스트 케이스로 먼저 구현한다.
- **주석 99% 금지:** 코드를 설명하거나 임시방편을 정당화하는 주석은 금지한다. 명확한 함수명과 타입으로 의도를 표현한다.
- **자율 진행 (Never Block on Human):** 되돌릴 수 없는 파괴적 작업(DB 삭제, 강제 푸시 등)이 아니면 질문으로 멈추지 말고 끝까지 구현·검증한 뒤 보고한다.

## 2. 아키텍처 및 코드 규율
- **경계 규율 (Boundary Discipline):** 외부 입력(API 요청, CLI 인자, 환경변수, JSON)은 진입점 경계에서 `Pydantic` 또는 타입 파서로 검증하고, 내부 비즈니스 로직(`domain/`)은 순수 함수와 엄격한 타입만 신뢰한다.
- **땜질 금지:** `except Exception: pass`, 임의의 `time.sleep()`, `# type: ignore`로 증상을 덮지 말고 근본 원인을 해결한다.
- **아키텍처 격리:** 코어/도메인 레이어는 UI나 인프라 레이어를 절대 역참조(import)할 수 없다.

## 3. 완료 기준 및 검증 의무 (Prove It Works)
- "작성했습니다" 또는 "컴파일됩니다"로 작업을 끝내지 않는다.
- 모든 작업 완료 전 반드시 `powershell -ExecutionPolicy Bypass -File .\scripts\check.ps1` (또는 `.\scripts\check.bat`)를 실행해 정적 분석·타입·아키텍처·테스트가 모두 통과함을 증명한다.
- 기능 탐색 시 추측하지 말고 `.agents/skills/verify/feature-map.md`에 정의된 공식 명칭과 검증 절차를 따른다.
- PR 또는 최종 보고 시 다음 **실행 증거(Artifacts)**를 함께 제시한다:
  1. 검증 스크립트 통과 결과 요약
  2. 실제 실행을 통해 확인한 테스트 로그, CLI/API 출력, 또는 상태 변화 요약
<!-- AGENT-FOUNDATION-END -->
