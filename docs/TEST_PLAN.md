# TEST_PLAN.md - RustCompare Verification & Test Suite

> **Status (2026-12-01):** All four phases complete — Phase 1 (compare-vfs), Phase 2
> (compare-core), Phase 3 (compare-ai-bridge) and Phase 4 (compare-ui). Every test ID below
> is implemented: VFS-01..05 in `crates/compare-vfs/tests/` (vfs01_local, vfs02_explicit_ftps
> incl. VFS-04 TLS policy, vfs03_implicit_ftps, vfs05_pool_concurrency); DIR-01..04,
> TXT-01..03 and MRG-01 in `crates/compare-core/tests/` (dir01_alignment,
> dir02_timestamp_content, dir03_same_meta_diff_content, dir04_crlf_rules,
> dir05_cancellation, merge01_sync_actions, txt01_ghost_alignment, txt02_inline_highlight,
> txt03_encoding_binary); AI-01..04 in `crates/compare-ai-bridge/tests/` (bridge_http);
> UI-01..04 in `crates/compare-ui/tests/` (ui_state). **120 tests green / 0 failures** via
> `cargo test --workspace` (compare-vfs 21 = 12 unit + 9 integration; compare-core 61 =
> 38 unit + 23 integration; compare-ai-bridge 15 = 9 unit + 6 integration; compare-ui 23 =
> 19 unit + 4 integration; doc-tests 0); `cargo check --workspace`, `cargo test --workspace`
> and `cargo clippy --workspace --all-targets -- -D warnings` all exit 0 (clippy: 0 warnings).
> DoD greps clean: no `unwrap()`/`expect()` and no direct `std::fs` calls in production code
> of compare-vfs/compare-core/compare-ai-bridge. Full gate: `scripts/check.ps1` (6 stages
> incl. fmt/ruff) exit 0.


## 1. Test Pyramid & Strategy
- **Unit & Property Tests (`cargo test --lib`)**: Core diff algorithms, ghost-line alignment invariants, BLAKE3 streaming hashers, and tab state transitions.
- **Mock/Local Integration Tests (`cargo test --test '*'`)**: Local-to-Local folder comparison, embedded local FTPS server tests (`unftp` / `libunftp` with TLS), and AI Bridge HTTP/MCP JSON payload validation.
- **UI State & E2E Smoke Tests**: Headless state-machine tests for Tab lifecycle, scroll offset locking, and color-coded diff mapping.

---

## 2. Phase-by-Phase Test Cases

### Phase 1: Virtual File System & FTPS (`compare-vfs`)

| Test ID | Scenario | Input / Setup | Expected Result |
| :--- | :--- | :--- | :--- |
| **VFS-01** | Local FS Listing & Streaming | Temp dir with nested files & symlinks | Accurate metadata (`size`, `modified`) and 64KB chunk streaming without loading full file into RAM. |
| **VFS-02** | Explicit FTPS (`AUTH TLS`) | Local mock FTPS server with self-signed cert | Successful TLS handshake, directory listing, and passive (`EPSV`/`PASV`) file stream read. |
| **VFS-03** | Implicit FTPS (Port 990) | Local mock Implicit FTPS server | Immediate TLS connection on connect and successful file download/upload stream. |
| **VFS-04** | TLS Certificate Validation | Self-signed cert with `FtpsConfig::with_allow_invalid_certs(false)` vs `true` | Rejects untrusted cert when `false` (default); succeeds when `true`. |
| **VFS-05** | Connection Pool Concurrency | 50 concurrent file read requests with pool limit = 3 | Semaphore caps active FTP connections to `<= 3`; zero `421 Too many connections` errors. |

---

### Phase 2: Deep Folder & File Content Diff (`compare-core`)

| Test ID | Scenario | Input / Setup | Expected Result |
| :--- | :--- | :--- | :--- |
| **DIR-01** | 1:1 Horizontal Alignment (`AlignedDirRow`) | Left has `[a.txt, b.txt]`, Right has `[b.txt, c.txt]` | Emits 3 aligned rows: `(Some(a), None)`, `(Some(b), Some(b))`, `(None, Some(c))`. Row indices match 1:1. |
| **DIR-02** | Content Match Despite Timestamp Diff | Same content (`hello`), Left mtime = `10:00`, Right mtime = `12:00` | Tier 1 (Metadata) flags difference, Tier 2 (BLAKE3 stream) marks status as `IdenticalContent`. |
| **DIR-03** | Content Diff with Identical Size/Time | Left: `abc\n`, Right: `abd\n` (same byte length & timestamp) | BLAKE3 streaming comparison detects mismatch and marks status as `ContentDiff`. |
| **DIR-04** | Rules-Based Text Equality (`CRLF` vs `LF`) | Left uses `\r\n`, Right uses `\n` with identical text | With "Ignore line endings" enabled, folder status resolves to `IdenticalContent`. |
| **TXT-01** | Ghost Line 1:1 Alignment Invariant | Left has 10 lines, Right inserts 3 lines in middle & deletes 2 at end | `left_visual_lines.len() == right_visual_lines.len()` (exact equal length); opposite sides contain `GhostLine` placeholders. |
| **TXT-02** | Inline Character Diff Highlighting | Left: `let x = 10;`, Right: `let x = 20;` | Marked as `Modified` (Yellow/Amber family) with inline diff spans isolating `"10"` vs `"20"`. |
| **TXT-03** | Encoding Fallback & Binary Detection | UTF-8, UTF-16LE, and `.bin` (null-byte) files | Text files decode cleanly; binary files automatically route to `BinaryDiff` without UTF-8 panic. |
| **MRG-01** | 2-Way SyncAction Planning & Application | Trees with `Modified` / `LeftOnly` (+subtree) / `RightOnly` entries | `plan_sync` emits copies + delete per `SyncDirection`; after `apply_sync`, re-comparison yields all rows `Identical` (subtree content copied, right-only deleted). |

---

### Phase 3: AI Context Bridge (`compare-ai-bridge`)

| Test ID | Scenario | Input / Setup | Expected Result |
| :--- | :--- | :--- | :--- |
| **AI-01** | Active Tab & Open Tabs Query | Open 1 folder tab + 2 file tabs; focus file tab #2 | `GET /tabs` returns all 3 tabs and top-level `active_tab_id` points to file tab #2 (per-tab entries carry `kind`, redacted URIs and summary counters). |
| **AI-02** | Diff Hunk Extraction & Pagination | Active file tab with 5,000 diff hunks | `GET /session/file-diff?page=0&size=50` returns a paged slice (`page`, `page_size`, `total_hunks`) of structured hunks with context lines without OOM/timeout (`size` clamped to 1..=500). |
| **AI-03** | Credential Redaction Security | Active session connected to `ftps://admin:secret123@10.0.0.5/app` | AI JSON payload masks password as `ftps://admin:***@10.0.0.5/app`. Raw password never appears in response. |
| **AI-04** | Localhost-Only Binding | Start `compare-ai-bridge` server | Socket binds strictly to `127.0.0.1`; external network interfaces cannot connect. |

---

### Phase 4: Tabbed UI & Viewport Behavior (`compare-ui`)

| Test ID | Scenario | Input / Setup | Expected Result |
| :--- | :--- | :--- | :--- |
| **UI-01** | Tab Creation & Deduplication | Double-click `main.rs` in Folder Tab twice | First click opens new `FileCompareTab` and focuses it; second click switches to existing tab without duplicating. |
| **UI-02** | Color-Coded Presence / Absence | File with Left-only, Right-only, and Modified blocks | Left-only renders Red/Coral + Right Ghost; Right-only renders Blue/Green + Left Ghost; Modified renders Yellow/Amber. |
| **UI-03** | Synchronized Scroll Lock | Scroll Left pane down by 120 lines / 40px horizontally | Right pane's vertical and horizontal scroll offsets update to exact identical values (`left.scroll == right.scroll`). |
| **UI-04** | Actionable Gutter Merge | Click `->` (Copy to Right) on Hunk #1 | Right buffer updates with Left hunk content, recalculates diff, and marks Right file tab as dirty (`*`). |
