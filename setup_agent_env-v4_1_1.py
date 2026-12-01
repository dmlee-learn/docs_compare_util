#!/usr/bin/env python3
"""
AI 에이전트 기반 개발 환경(AGENTS.md, SKILL.md, OS별 검증 게이트) 자동 구축 마법사 (v4_1.1)
- [수정] Windows에서 .clinerules / .claude / .pi 등이 이미 파일이나 디렉터리로 존재할 때 발생하는
  FileExistsError: [WinError 183] 완벽 해결
- 기존 AGENTS.md 및 에이전트 설정 파일 보존 + 하단 마커 기반 중복 방지 병합(Append) 지원
- 에이전트만 선택하면 OS/기술스택을 자동 판별해 즉시 세팅하는 '빠른 표준 설정(추천)' 지원
- 외부 패키지 의존성 없음 (Python 3.9+ 표준 라이브러리만 사용)
"""

import argparse
import os
import platform
import shutil
from pathlib import Path

MARKER_START = "<!-- AGENT-FOUNDATION-START -->"
MARKER_END = "<!-- AGENT-FOUNDATION-END -->"


def detect_os_type() -> str:
    """현재 실행 중인 OS를 판별합니다 ('windows' 또는 'unix')."""
    return (
        "windows"
        if os.name == "nt" or platform.system().lower().startswith("win")
        else "unix"
    )


def detect_project_stack(root: Path) -> int:
    """프로젝트 루트의 설정 파일을 스캔해 주력 기술 스택을 자동 추론합니다."""
    if (
        (root / "pyproject.toml").exists()
        or (root / "requirements.txt").exists()
        or (root / "setup.py").exists()
    ):
        return 0  # Python
    if (root / "package.json").exists() or (root / "tsconfig.json").exists():
        return 1  # TypeScript / React
    if any(root.glob("*.py")):
        return 0
    if any(root.glob("*.ts")) or any(root.glob("*.tsx")):
        return 1
    return 2  # 범용


def ask_choice(question: str, options: list[str], default_idx: int = 0) -> int:
    print(f"\n📌 {question}")
    for idx, opt in enumerate(options, 1):
        default_mark = " (기본값)" if idx - 1 == default_idx else ""
        print(f"  {idx}. {opt}{default_mark}")
    while True:
        raw = input(f"선택 [1-{len(options)}] (Enter={default_idx + 1}): ").strip()
        if not raw:
            return default_idx
        if raw.isdigit() and 1 <= int(raw) <= len(options):
            return int(raw) - 1
        print("⚠️ 올바른 번호를 입력해 주세요.")


def ask_multi(question: str, options: list[str]) -> list[int]:
    print(f"\n📌 {question} (쉼표로 구분, 전체 선택은 Enter)")
    for idx, opt in enumerate(options, 1):
        print(f"  {idx}. {opt}")
    while True:
        raw = input("선택 (예: 1,2,3 / Enter=전체): ").strip()
        if not raw:
            return list(range(len(options)))
        parts = [p.strip() for p in raw.split(",") if p.strip()]
        if all(p.isdigit() and 1 <= int(p) <= len(options) for p in parts):
            return sorted({int(p) - 1 for p in parts})
        print("⚠️ 쉼표로 구분된 올바른 번호를 입력해 주세요.")


def ask_yes_no(question: str, default: bool = True) -> bool:
    hint = "Y/n" if default else "y/N"
    raw = input(f"\n❓ {question} [{hint}]: ").strip().lower()
    if not raw:
        return default
    return raw in ("y", "yes", "ㅇ")


def ensure_directory(dir_path: Path, conflict_mode: str = "append") -> bool:
    """
    디렉터리 생성 전, 동일 이름의 일반 파일이나 깨진 심볼릭 링크가 존재하는 경우(WinError 183 원인)를
    안전하게 처리합니다. (예: 구버전 Cline의 단일 파일 '.clinerules'가 존재하는 경우)
    """
    if dir_path.is_symlink():
        # 디렉터리 심볼릭 링크가 이미 가리키고 있다면 그대로 사용하거나 해제
        if dir_path.exists() and dir_path.is_dir():
            return True
        dir_path.unlink()
    elif dir_path.exists() and not dir_path.is_dir():
        # 동일 이름의 일반 파일이 존재하는 경우 (WinError 183 유발 지점)
        print(
            f"  ⚠️ 안내: '{dir_path}' 경로에 디렉터리가 아닌 일반 파일이 이미 존재합니다."
        )
        if conflict_mode == "skip":
            print(f"  ⏭️ 건너뜀: {dir_path}")
            return False
        backup_path = dir_path.with_name(f"{dir_path.name}.legacy.bak")
        if backup_path.exists():
            backup_path.unlink()
        dir_path.rename(backup_path)
        print(
            f"  📦 기존 파일을 '{backup_path.name}'(으)로 안전하게 백업하고 디렉터리를 생성합니다."
        )

    dir_path.mkdir(parents=True, exist_ok=True)
    return True


def merge_markdown_content(existing: str, generated_block: str) -> str:
    """기존 마크다운 내용을 유지하면서 마커 영역만 추가하거나 멱등적으로 갱신합니다."""
    wrapped_block = f"{MARKER_START}\n{generated_block.strip()}\n{MARKER_END}"
    if MARKER_START in existing and MARKER_END in existing:
        before = existing.split(MARKER_START, 1)[0].rstrip()
        after = existing.split(MARKER_END, 1)[1].lstrip()
        parts = [p for p in (before, wrapped_block, after) if p]
        return "\n\n".join(parts).strip() + "\n"
    base = existing.rstrip()
    if not base:
        return wrapped_block + "\n"
    return f"{base}\n\n---\n\n{wrapped_block}\n"


def safe_write(
    path: Path,
    content: str,
    conflict_mode: str,
    newline: str = "\n",
    is_markdown_mergeable: bool = False,
) -> None:
    if not ensure_directory(path.parent, conflict_mode):
        return

    exists = path.exists() or path.is_symlink()
    final_content = content.strip() + newline

    if exists:
        if conflict_mode == "skip":
            print(f"  ⏭️ 건너뜀 (기존 파일 유지): {path}")
            return
        if (
            conflict_mode == "append"
            and is_markdown_mergeable
            and not path.is_symlink()
        ):
            existing_text = path.read_text(encoding="utf-8", errors="replace")
            merged = merge_markdown_content(existing_text, content)
            final_content = merged.replace("\r\n", "\n").replace("\n", newline)
            with path.open("w", encoding="utf-8", newline="") as f:
                f.write(final_content)
            print(f"  ➕ 기존 내용 유지 및 규칙 블록 추가/갱신됨: {path}")
            return
        if path.is_symlink():
            path.unlink()

    with path.open("w", encoding="utf-8", newline="") as f:
        f.write(final_content)
    action = "덮어씀" if exists else "생성됨"
    print(f"  ✅ {action}: {path}")


def safe_link_or_copy(
    target: Path,
    link_path: Path,
    conflict_mode: str,
    generated_md_body: str | None = None,
) -> None:
    if not ensure_directory(link_path.parent, conflict_mode):
        return

    exists = link_path.exists() or link_path.is_symlink()

    if exists and not link_path.is_symlink():
        if conflict_mode == "skip":
            print(f"  ⏭️ 건너뜀 (기존 항목 유지): {link_path}")
            return
        if (
            conflict_mode == "append"
            and link_path.is_file()
            and generated_md_body is not None
        ):
            existing_text = link_path.read_text(encoding="utf-8", errors="replace")
            merged = merge_markdown_content(existing_text, generated_md_body)
            link_path.write_text(merged, encoding="utf-8")
            print(f"  ➕ 기존 에이전트 파일 보존 및 규칙 추가/갱신됨: {link_path}")
            return
        if link_path.is_dir():
            if conflict_mode == "append":
                for item in target.iterdir():
                    dest_item = link_path / item.name
                    if item.is_dir():
                        if not dest_item.exists():
                            shutil.copytree(item, dest_item)
                    elif not dest_item.exists():
                        shutil.copy2(item, dest_item)
                print(f"  ➕ 기존 스킬 폴더에 새 스킬 병합됨: {link_path}")
                return
            shutil.rmtree(link_path)
        else:
            link_path.unlink()
    elif link_path.is_symlink():
        if conflict_mode == "skip":
            print(f"  ⏭️ 건너뜀 (기존 링크 유지): {link_path}")
            return
        link_path.unlink()

    try:
        rel_target = os.path.relpath(target, start=link_path.parent)
        os.symlink(rel_target, link_path, target_is_directory=target.is_dir())
        print(f"  🔗 심볼릭 링크 연결: {link_path} -> {rel_target}")
    except OSError:
        if target.is_dir():
            shutil.copytree(target, link_path)
        else:
            shutil.copy2(target, link_path)
        print(f"  📄 파일 복사 완료 (심볼릭 링크 미지원 환경): {link_path}")


def get_check_command_label(os_type: str) -> str:
    if os_type == "windows":
        return "`powershell -ExecutionPolicy Bypass -File .\\scripts\\check.ps1` (또는 `.\\scripts\\check.bat`)"
    return "`./scripts/check.sh`"


def build_agents_md(
    stack_idx: int,
    ban_comments: bool,
    strict_boundary: bool,
    use_feature_map: bool,
    os_type: str,
) -> str:
    check_cmd = get_check_command_label(os_type)

    stack_rules = {
        0: """- **경계 규율 (Boundary Discipline):** 외부 입력(API 요청, CLI 인자, 환경변수, JSON)은 진입점 경계에서 `Pydantic` 또는 타입 파서로 검증하고, 내부 비즈니스 로직(`domain/`)은 순수 함수와 엄격한 타입만 신뢰한다.
- **땜질 금지:** `except Exception: pass`, 임의의 `time.sleep()`, `# type: ignore`로 증상을 덮지 말고 근본 원인을 해결한다.""",
        1: """- **경계 규율 (Boundary Discipline):** 외부 API 응답 및 사용자 입력은 진입점에서 스키마 검증(Zod 등)을 거치며, 내부 로직은 엄격한 타입만 신뢰한다.
- **오용 API 차단:** 제품 코드에서 `useEffect` 및 임의의 타이머(`setTimeout`, `requestAnimationFrame`)로 상태 동기화 문제를 덮지 않는다.""",
        2: """- **경계 규율 (Boundary Discipline):** 외부 입력은 시스템 경계에서 파싱 및 검증하고, 핵심 도메인 로직은 부수 효과가 없는 순수 함수로 유지한다.
- **땜질 금지:** 에러 무시, 임의의 지연(sleep), 정적 분석 우회 주석으로 문제를 덮지 말고 근본 원인을 수정한다.""",
    }[stack_idx]

    comment_rule = (
        "- **주석 99% 금지:** 코드를 설명하거나 임시방편을 정당화하는 주석은 금지한다. 명확한 함수명과 타입으로 의도를 표현한다."
        if ban_comments
        else "- **주석 최소화:** 불필요한 설명 주석을 피하고, 규칙 예외를 정당화하는 주석을 남기지 않는다."
    )

    boundary_rule = (
        "- **아키텍처 격리:** 코어/도메인 레이어는 UI나 인프라 레이어를 절대 역참조(import)할 수 없다."
        if strict_boundary
        else "- **의존성 방향 유지:** 하위 모듈이 상위 진입점 모듈을 참조하지 않도록 계층 구조를 지킨다."
    )

    verify_step = (
        "- 기능 탐색 시 추측하지 말고 `.agents/skills/verify/feature-map.md`에 정의된 공식 명칭과 검증 절차를 따른다.\n"
        if use_feature_map
        else ""
    )

    return f"""# AGENTS.md (AI 에이전트 엔지니어링 표준)

## 1. 작업 전 핵심 원칙 (Core Principles)
- **기반 우선 (Subtract Before You Add):** 새 코드를 작성하기 전에 불필요한 죽은 코드와 중복 검증 로직부터 제거한다.
- **규칙의 코드화 (Encode Lessons in Structure):** 동일한 실수를 교정받았다면 이 문서에 줄을 추가하는 대신 린트 규칙, 타입 제약, 테스트 케이스로 먼저 구현한다.
{comment_rule}
- **자율 진행 (Never Block on Human):** 되돌릴 수 없는 파괴적 작업(DB 삭제, 강제 푸시 등)이 아니면 질문으로 멈추지 말고 끝까지 구현·검증한 뒤 보고한다.

## 2. 아키텍처 및 코드 규율
{stack_rules}
{boundary_rule}

## 3. 완료 기준 및 검증 의무 (Prove It Works)
- "작성했습니다" 또는 "컴파일됩니다"로 작업을 끝내지 않는다.
- 모든 작업 완료 전 반드시 {check_cmd}를 실행해 정적 분석·타입·아키텍처·테스트가 모두 통과함을 증명한다.
{verify_step}- PR 또는 최종 보고 시 다음 **실행 증거(Artifacts)**를 함께 제시한다:
  1. 검증 스크립트 통과 결과 요약
  2. 실제 실행을 통해 확인한 테스트 로그, CLI/API 출력, 또는 상태 변화 요약"""


def build_check_sh(stack_idx: int) -> str:
    if stack_idx == 0:
        return """#!/usr/bin/env bash
set -euo pipefail

run_tool() {
    if command -v uv >/dev/null 2>&1 && [ -f "uv.lock" -o -f "pyproject.toml" ]; then
        uv run "$@"
    else
        "$@"
    fi
}

echo "1/4 [Lint & Format] Ruff 검사 중..."
run_tool ruff check .
run_tool ruff format --check .

echo "2/4 [Type Check] Mypy 엄격 타입 검사 중..."
run_tool mypy src tests

echo "3/4 [Architecture] Import-Linter 경계 검사 중..."
if command -v lint-imports >/dev/null 2>&1 || (command -v uv >/dev/null 2>&1 && uv run lint-imports --version >/dev/null 2>&1); then
    run_tool lint-imports
else
    echo "  (import-linter 미설치 - 건너뜀)"
fi

echo "4/4 [Verification] Pytest 실행 중..."
run_tool pytest -v"""
    elif stack_idx == 1:
        return """#!/usr/bin/env bash
set -euo pipefail

echo "1/3 [Lint] 린트 검사 중..."
npm run lint

echo "2/3 [Type Check] TypeScript 타입 검사 중..."
npx tsc --noEmit

echo "3/3 [Verification] 테스트 실행 중..."
npm test -- --watchAll=false"""
    else:
        return """#!/usr/bin/env bash
set -euo pipefail

echo "1/2 [Static Analysis] 정적 분석 및 린트 실행..."
# TODO: 프로젝트의 린터 및 타입 체커 명령어를 연결하세요.

echo "2/2 [Verification] 테스트 스위트 실행..."
# TODO: 프로젝트의 단위/통합 테스트 명령어를 연결하세요.
echo "✅ 검증 스크립트 뼈대 실행 완료" """


def build_check_ps1(stack_idx: int) -> str:
    if stack_idx == 0:
        return """$ErrorActionPreference = "Stop"

function Invoke-Tool {
    param([string]$Cmd, [string[]]$ArgsList)
    if (Get-Command uv -ErrorAction SilentlyContinue) {
        uv run $Cmd @ArgsList
    } else {
        & $Cmd @ArgsList
    }
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
}

Write-Host "1/4 [Lint & Format] Ruff 검사 중..." -ForegroundColor Cyan
Invoke-Tool "ruff" @("check", ".")
Invoke-Tool "ruff" @("format", "--check", ".")

Write-Host "2/4 [Type Check] Mypy 엄격 타입 검사 중..." -ForegroundColor Cyan
Invoke-Tool "mypy" @("src", "tests")

Write-Host "3/4 [Architecture] Import-Linter 경계 검사 중..." -ForegroundColor Cyan
try {
    Invoke-Tool "lint-imports" @()
} catch {
    Write-Host "  (import-linter 미설치 또는 미설정 - 건너뜀)" -ForegroundColor Yellow
}

Write-Host "4/4 [Verification] Pytest 실행 중..." -ForegroundColor Cyan
Invoke-Tool "pytest" @("-v")

Write-Host "✅ 모든 검증을 통과했습니다!" -ForegroundColor Green"""
    elif stack_idx == 1:
        return """$ErrorActionPreference = "Stop"

Write-Host "1/3 [Lint] 린트 검사 중..." -ForegroundColor Cyan
npm run lint
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

Write-Host "2/3 [Type Check] TypeScript 타입 검사 중..." -ForegroundColor Cyan
npx tsc --noEmit
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

Write-Host "3/3 [Verification] 테스트 실행 중..." -ForegroundColor Cyan
npm test -- --watchAll=false
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

Write-Host "✅ 모든 검증을 통과했습니다!" -ForegroundColor Green"""
    else:
        return """$ErrorActionPreference = "Stop"

Write-Host "1/2 [Static Analysis] 정적 분석 및 린트 실행..." -ForegroundColor Cyan
# TODO: 프로젝트의 린터 및 타입 체커 명령어를 연결하세요.

Write-Host "2/2 [Verification] 테스트 스위트 실행..." -ForegroundColor Cyan
# TODO: 프로젝트의 단위/통합 테스트 명령어를 연결하세요.

Write-Host "✅ 검증 스크립트 뼈대 실행 완료" -ForegroundColor Green"""


def build_check_bat() -> str:
    return """@echo off
setlocal
powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0check.ps1"
exit /b %ERRORLEVEL%"""


def build_verify_skill(os_type: str) -> str:
    check_cmd = get_check_command_label(os_type)
    return f"""---
name: verify
description: 작업 완료 전 앱의 실제 동작과 불변성(Invariants)을 검증하고 증거를 수집하는 스킬
---

# 검증 실행 절차 (Verification Playbook)

1. **사전 정적 검증:** {check_cmd}를 실행하여 린트, 타입, 아키텍처 규칙 위반이 0건인지 확인한다.
2. **Feature Map 대조:** `feature-map.md`를 읽어 변경 사항이 영향을 미치는 사용자 흐름(Blast Radius)을 식별한다.
3. **런타임 및 속성 검증:**
   - 변경된 엔드포인트/함수/UI를 실제로 실행하여 정상 입력 및 엣지 케이스(빈 값, 잘못된 타입, 동시성 등)를 테스트한다.
   - 임시방편(`sleep`, 예외 삼키기 등) 없이 상태가 일관되게 전이되는지 확인한다.
4. **증거 산출물 정리:** 최종 응답에 실행 명령어, 실제 출력 로그, 검증된 시나리오 목록을 포함한다."""


def build_bugfix_skill(os_type: str) -> str:
    check_cmd = get_check_command_label(os_type)
    return f"""---
name: bug-fix
description: 버그를 재현하고 근본 원인을 찾아 수정한 뒤 재발 방지 테스트까지 추가하는 플레이북
---

# 버그 수정 절차 (Bug Fix Playbook)

1. **실패 재현 먼저 (Repro First):** 코드를 수정하기 전에 버그를 재현하는 실패 테스트(TDD) 또는 재현 스크립트를 먼저 작성하고 실패를 확인한다.
2. **근본 원인 추적 (Fix Root Causes):** 증상이 나타난 곳이 아니라 잘못된 상태가 처음 생성된 지점을 찾아 수정한다.
3. **재발 방지 규칙화:** 동일한 유형의 실수가 반복될 수 있다면 린트 규칙이나 타입 제약으로 승격할 수 있는지 검토한다.
4. **검증 완료:** 1단계에서 만든 재현 테스트와 {check_cmd}가 모두 통과함을 확인한 뒤 보고한다."""


def build_feature_map() -> str:
    return """# Feature Map (에이전트 공유 어휘 및 시스템 지도)

> 에이전트가 UI 요소나 API 경로를 추측하지 않도록 공식 명칭과 진입점을 정의합니다.

| 기능 영역 | 공식 명칭 | 진입점 (파일/경로) | 핵심 불변성 (절대 깨지면 안 되는 규칙) |
| :--- | :--- | :--- | :--- |
| 예시: 인증 | `AuthSession` | `src/domain/auth.py` | 만료된 토큰은 어떠한 경우에도 통과되지 않는다 |
| 예시: 결제 | `PaymentFlow` | `src/api/payment.py` | 동일 요청 ID로 중복 결제가 발생하지 않는다 |"""


def build_python_lint_snippet() -> str:
    return """# ============================================================
# [참고용] pyproject.toml 에 추가할 결정론적 통제 설정 예시
# ============================================================
[tool.ruff]
line-length = 100

[tool.ruff.lint]
select = ["E", "F", "I", "B", "ANN", "BLE", "ERA", "FIX", "S", "SIM"]

[tool.mypy]
strict = true
warn_unreachable = true

[tool.importlinter]
root_package = "app"

[[tool.importlinter.contracts]]
name = "Domain isolation"
type = "forbidden"
source_modules = ["app.domain"]
forbidden_modules = ["app.infra", "app.api"]"""


def main() -> None:
    parser = argparse.ArgumentParser(
        description="AI 에이전트 기반 개발 환경(AGENTS.md & Skills) 설정 마법사 v4_1.1"
    )
    parser.add_argument("--path", default="", help="설정을 적용할 프로젝트 경로")
    parser.add_argument(
        "--conflict",
        choices=["append", "overwrite", "skip"],
        default="",
        help="기존 파일 충돌 시 처리 방식 (append: 하단 추가, overwrite: 덮어쓰기, skip: 건너뛰기)",
    )
    args = parser.parse_args()

    detected_os = detect_os_type()
    os_label = (
        f"Windows ({platform.system()})"
        if detected_os == "windows"
        else f"Unix/Linux/macOS ({platform.system()})"
    )

    print("=" * 68)
    print("🛠️  AI 에이전트 기반 환경(AGENTS.md & Skills) 설정 마법사 v4_1.1")
    print(f"💻 감지된 운영체제: {os_label}")
    print("=" * 68)

    target_dir_raw = (
        args.path
        or input("\n📁 설정을 적용할 프로젝트 경로 (Enter=현재 디렉터리 '.'): ").strip()
    )
    root = Path(target_dir_raw or ".").resolve()
    auto_stack_idx = detect_project_stack(root)
    stack_names = ["Python", "TypeScript / React", "범용 / 기타 언어"]
    print(f"   대상 경로: {root}")
    print(f"🔍 자동 감지된 프로젝트 스택: {stack_names[auto_stack_idx]}")

    agent_options = [
        "Cursor (.cursor/rules/agents.mdc)",
        "Claude Code (CLAUDE.md & .claude/skills)",
        "OpenAI Codex CLI / 범용 표준 (AGENTS.md & .agents/skills)",
        "Cline (.clinerules/01-agents.md & .cline/skills)",
        "Pi / pi.dev (AGENTS.md & .pi/skills)",
        "GitHub Copilot (.github/copilot-instructions.md)",
        "Windsurf (.windsurfrules)",
    ]
    selected_agents = ask_multi("어떤 AI 에이전트 도구를 사용하시나요?", agent_options)

    mode_options = [
        f"빠른 표준 설정 (추천 — 감지된 {stack_names[auto_stack_idx]} 및 {detected_os.upper()} 권장 규칙으로 즉시 배치)",
        "상세 맞춤 설정 (스택, 주석 금지 강도, 크로스 플랫폼 스크립트 직접 선택)",
    ]
    mode_idx = ask_choice("설정 진행 방식을 선택하세요:", mode_options, default_idx=0)

    if mode_idx == 0:
        stack_idx = auto_stack_idx
        os_mode_idx = 0
        ban_comments = True
        strict_boundary = True
        use_feature_map = True
    else:
        stack_options = [
            "Python (Ruff + Mypy + Import-Linter + Pytest)",
            "TypeScript / React (ESLint + TSC + useEffect 금지 규칙)",
            "범용 / 기타 언어 (표준 검증 뼈대)",
        ]
        stack_idx = ask_choice(
            "프로젝트의 주력 기술 스택은 무엇인가요?",
            stack_options,
            default_idx=auto_stack_idx,
        )

        os_options = [
            f"자동 감지된 환경 사용 ({'Windows: .ps1 + .bat' if detected_os == 'windows' else 'Linux/macOS: .sh'})",
            "크로스 플랫폼 모두 생성 (.ps1 + .bat + .sh 전부 생성)",
        ]
        os_mode_idx = ask_choice(
            "검증 스크립트 생성 방식을 선택하세요:", os_options, default_idx=0
        )

        ban_comments = ask_yes_no(
            "에이전트의 변명·땜질 방지를 위해 '주석 99% 금지' 규칙을 넣을까요?",
            default=True,
        )
        strict_boundary = ask_yes_no(
            "폴더 간 의존성 격리(아키텍처 경계 강제) 규칙을 포함할까요?", default=True
        )
        use_feature_map = ask_yes_no(
            "에이전트용 'Feature Map' 및 검증 스킬(verify, bug-fix)을 생성할까요?",
            default=True,
        )

    if args.conflict:
        conflict_mode = args.conflict
    else:
        conflict_options = [
            "기존 내용 유지 + 하단에 규칙 추가 (Append — 기존 AGENTS.md가 있을 때 추천)",
            "전체 덮어쓰기 (Overwrite — 기존 파일을 새 표준으로 교체)",
            "건너뛰기 (Skip — 기존 파일은 손대지 않고 없는 파일만 생성)",
        ]
        conflict_idx = ask_choice(
            "기존 설정 파일(AGENTS.md 등)이 이미 존재할 때 어떻게 처리할까요?",
            conflict_options,
            default_idx=0,
        )
        conflict_mode = ["append", "overwrite", "skip"][conflict_idx]

    print("\n🚀 파일 및 심볼릭 링크 배치를 시작합니다...\n")

    agents_md_path = root / "AGENTS.md"
    agents_content = build_agents_md(
        stack_idx, ban_comments, strict_boundary, use_feature_map, detected_os
    )
    safe_write(
        agents_md_path, agents_content, conflict_mode, is_markdown_mergeable=True
    )

    create_win = detected_os == "windows" or os_mode_idx == 1
    create_unix = detected_os == "unix" or os_mode_idx == 1

    if create_win:
        safe_write(
            root / "scripts" / "check.ps1",
            build_check_ps1(stack_idx),
            conflict_mode,
            newline="\r\n",
        )
        safe_write(
            root / "scripts" / "check.bat",
            build_check_bat(),
            conflict_mode,
            newline="\r\n",
        )

    if create_unix:
        check_sh_path = root / "scripts" / "check.sh"
        safe_write(
            check_sh_path, build_check_sh(stack_idx), conflict_mode, newline="\n"
        )
        try:
            check_sh_path.chmod(0o755)
        except OSError:
            pass

    skills_root = root / ".agents" / "skills"
    if use_feature_map:
        safe_write(
            skills_root / "verify" / "SKILL.md",
            build_verify_skill(detected_os),
            conflict_mode,
            is_markdown_mergeable=True,
        )
        safe_write(
            skills_root / "verify" / "feature-map.md",
            build_feature_map(),
            conflict_mode,
        )
        safe_write(
            skills_root / "bug-fix" / "SKILL.md",
            build_bugfix_skill(detected_os),
            conflict_mode,
            is_markdown_mergeable=True,
        )

    if stack_idx == 0:
        safe_write(
            root / "scripts" / "recommended_pyproject_rules.toml",
            build_python_lint_snippet(),
            conflict_mode,
        )

    if 0 in selected_agents:  # Cursor
        safe_link_or_copy(
            agents_md_path,
            root / ".cursor" / "rules" / "agents.mdc",
            conflict_mode,
            agents_content,
        )
    if 1 in selected_agents:  # Claude Code
        safe_link_or_copy(
            agents_md_path, root / "CLAUDE.md", conflict_mode, agents_content
        )
        if use_feature_map:
            safe_link_or_copy(skills_root, root / ".claude" / "skills", conflict_mode)
    if 3 in selected_agents:  # Cline
        safe_link_or_copy(
            agents_md_path,
            root / ".clinerules" / "01-agents.md",
            conflict_mode,
            agents_content,
        )
        if use_feature_map:
            safe_link_or_copy(skills_root, root / ".cline" / "skills", conflict_mode)
    if 4 in selected_agents and use_feature_map:  # Pi (pi.dev)
        safe_link_or_copy(skills_root, root / ".pi" / "skills", conflict_mode)
    if 5 in selected_agents:  # GitHub Copilot
        safe_link_or_copy(
            agents_md_path,
            root / ".github" / "copilot-instructions.md",
            conflict_mode,
            agents_content,
        )
    if 6 in selected_agents:  # Windsurf
        safe_link_or_copy(
            agents_md_path, root / ".windsurfrules", conflict_mode, agents_content
        )

    print("\n🎉 모든 설정이 완료되었습니다!")
    next_cmd = (
        ".\\scripts\\check.bat" if detected_os == "windows" else "./scripts/check.sh"
    )
    print(
        f"👉 다음 단계: 에이전트에게 '{next_cmd}를 실행하고 기존 코드의 위반 사항부터 정리해 줘'라고 지시해 보세요."
    )


if __name__ == "__main__":
    main()
