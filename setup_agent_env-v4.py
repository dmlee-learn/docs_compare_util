#!/usr/bin/env python3
"""
AI 에이전트 기반 개발 환경(AGENTS.md, SKILL.md, OS별 검증 게이트) 자동 구축 마법사 (v4)
- 에이전트만 선택하면 프로젝트 스택/OS를 자동 감지해 표준 추천으로 즉시 세팅하는 '빠른 설정' 지원
- 기존 AGENTS.md / CLAUDE.md 등이 있을 때 내용을 보존하고 하단에 규칙을 안전하게 추가(Append)하는 병합 기능 지원
- 전용 마커(<!-- AGENT-FOUNDATION-START/END -->)를 통해 재실행 시에도 중복 없이 규칙 블록만 갱신(멱등성 보장)
- Cursor, Claude Code, Codex CLI, Cline, Pi(pi.dev), GitHub Copilot, Windsurf 지원
- 외부 패키지 의존성 없음 (Python 3.9+ 표준 라이브러리만 사용)
"""

import argparse
import os
import platform
import re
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


def detect_project_stack(root: Path) -> tuple[int, str]:
    """프로젝트 루트의 파일을 스캔해 주력 기술 스택을 자동 판별합니다."""
    if (
        (root / "pyproject.toml").exists()
        or (root / "requirements.txt").exists()
        or (root / "setup.py").exists()
    ):
        return 0, "Python (pyproject.toml / requirements.txt 감지됨)"
    if (root / "package.json").exists() or (root / "tsconfig.json").exists():
        return 1, "TypeScript / React / Node (package.json 감지됨)"
    return 2, "범용 / 기타 언어 (표준 검증 뼈대)"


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
        raw = input("선택 (예: 1,2,4,5 / Enter=전체): ").strip()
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


def merge_markdown_content(existing_text: str, new_block: str) -> str:
    """기존 마크다운 문서 내용을 유지하면서 마커 블록만 안전하게 추가 또는 갱신합니다."""
    wrapped_block = f"{MARKER_START}\n{new_block.strip()}\n{MARKER_END}"
    pattern = re.compile(
        rf"{re.escape(MARKER_START)}.*?{re.escape(MARKER_END)}",
        flags=re.DOTALL,
    )
    if pattern.search(existing_text):
        return pattern.sub(wrapped_block, existing_text).rstrip() + "\n"

    base = existing_text.rstrip()
    if not base:
        return wrapped_block + "\n"
    return f"{base}\n\n---\n\n{wrapped_block}\n"


def write_markdown_with_policy(
    path: Path,
    content: str,
    conflict_mode: str,
    is_primary_agents_md: bool = False,
) -> None:
    """
    마크다운 규칙 파일을 정책에 따라 생성/추가/덮어쓰기 합니다.
    conflict_mode: 'append' | 'overwrite' | 'skip' | 'ask'
    """
    path.parent.mkdir(parents=True, exist_ok=True)
    wrapped_new = f"{MARKER_START}\n{content.strip()}\n{MARKER_END}\n"

    if not path.exists() and not path.is_symlink():
        final_text = wrapped_new if is_primary_agents_md else content.strip() + "\n"
        path.write_text(final_text, encoding="utf-8")
        print(f"  ✅ 신규 생성됨: {path}")
        return

    mode = conflict_mode
    if mode == "ask":
        choice = ask_choice(
            f"'{path}' 파일이 이미 존재합니다. 어떻게 처리할까요?",
            [
                "기존 내용 유지 + 하단에 규칙 추가 (Append - 추천)",
                "전체 덮어쓰기 (Overwrite)",
                "건너뛰기 (Skip)",
            ],
            default_idx=0,
        )
        mode = ["append", "overwrite", "skip"][choice]

    if mode == "skip":
        print(f"  ⏭️ 건너뜀 (기존 파일 유지): {path}")
        return

    if mode == "append":
        if path.is_symlink():
            existing_text = path.resolve().read_text(encoding="utf-8")
            path.unlink()
        else:
            existing_text = path.read_text(encoding="utf-8")
        merged = merge_markdown_content(existing_text, content)
        path.write_text(merged, encoding="utf-8")
        print(f"  ➕ 기존 내용 유지 및 하단 추가(병합) 완료: {path}")
    else:  # overwrite
        if path.is_symlink():
            path.unlink()
        final_text = wrapped_new if is_primary_agents_md else content.strip() + "\n"
        path.write_text(final_text, encoding="utf-8")
        print(f"  🔄 덮어쓰기 완료: {path}")


def safe_write_script(
    path: Path, content: str, conflict_mode: str, newline: str = "\n"
) -> None:
    """실행 스크립트 및 스킬 파일 생성."""
    path.parent.mkdir(parents=True, exist_ok=True)
    if path.exists() or path.is_symlink():
        if conflict_mode == "skip":
            print(f"  ⏭️ 건너뜀: {path}")
            return
        if conflict_mode == "ask" and not ask_yes_no(
            f"'{path}' 파일이 이미 존재합니다. 덮어쓸까요?", default=False
        ):
            print(f"  ⏭️ 건너뜀: {path}")
            return
        if path.is_symlink():
            path.unlink()
    with path.open("w", encoding="utf-8", newline=newline) as f:
        f.write(content.strip() + newline)
    print(f"  ✅ 생성됨: {path}")


def sync_agent_markdown(
    agents_md_path: Path, target_path: Path, conflict_mode: str
) -> None:
    """
    개별 에이전트 설정 파일(CLAUDE.md 등)을 동기화합니다.
    - 대상 파일이 없으면 AGENTS.md로 심볼릭 링크(실패 시 복사) 연결
    - 대상 파일이 이미 독립 파일로 존재하면 기존 내용을 잃지 않도록 conflict_mode 정책 적용
    """
    target_path.parent.mkdir(parents=True, exist_ok=True)

    if target_path.exists() and not target_path.is_symlink():
        raw_agents = agents_md_path.read_text(encoding="utf-8")
        raw_agents = (
            raw_agents.replace(MARKER_START, "").replace(MARKER_END, "").strip()
        )
        write_markdown_with_policy(
            target_path, raw_agents, conflict_mode, is_primary_agents_md=False
        )
        return

    if target_path.is_symlink():
        target_path.unlink()

    try:
        rel_target = os.path.relpath(agents_md_path, start=target_path.parent)
        os.symlink(rel_target, target_path, target_is_directory=False)
        print(f"  🔗 심볼릭 링크 연결: {target_path} -> {rel_target}")
    except OSError:
        shutil.copy2(agents_md_path, target_path)
        print(f"  📄 파일 복사 완료 (심볼릭 링크 미지원 환경): {target_path}")


def sync_agent_dir(source_dir: Path, target_dir: Path, conflict_mode: str) -> None:
    """스킬 디렉터리(.agents/skills)를 각 에이전트 경로에 연결합니다."""
    target_dir.parent.mkdir(parents=True, exist_ok=True)
    if target_dir.is_symlink():
        target_dir.unlink()
    elif target_dir.exists():
        if conflict_mode == "skip":
            print(f"  ⏭️ 기존 스킬 폴더 유지: {target_dir}")
            return
        if conflict_mode == "ask" and not ask_yes_no(
            f"'{target_dir}' 폴더가 이미 존재합니다. 덮어쓸까요?", default=False
        ):
            print(f"  ⏭️ 건너뜀: {target_dir}")
            return
        shutil.rmtree(target_dir)

    try:
        rel_target = os.path.relpath(source_dir, start=target_dir.parent)
        os.symlink(rel_target, target_dir, target_is_directory=True)
        print(f"  🔗 스킬 디렉터리 링크: {target_dir} -> {rel_target}")
    except OSError:
        shutil.copytree(source_dir, target_dir)
        print(f"  📁 스킬 디렉터리 복사 완료: {target_dir}")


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

    return f"""# AI 에이전트 엔지니어링 표준 규칙 (Engineering Foundations)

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
run_tool pytest -v
"""
    elif stack_idx == 1:
        return """#!/usr/bin/env bash
set -euo pipefail

echo "1/3 [Lint] 린트 검사 중..."
npm run lint

echo "2/3 [Type Check] TypeScript 타입 검사 중..."
npx tsc --noEmit

echo "3/3 [Verification] 테스트 실행 중..."
npm test -- --watchAll=false
"""
    else:
        return """#!/usr/bin/env bash
set -euo pipefail

echo "1/2 [Static Analysis] 정적 분석 및 린트 실행..."
# TODO: 프로젝트의 린터 및 타입 체커 명령어를 연결하세요.

echo "2/2 [Verification] 테스트 스위트 실행..."
# TODO: 프로젝트의 단위/통합 테스트 명령어를 연결하세요.
echo "✅ 검증 스크립트 뼈대 실행 완료"
"""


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

Write-Host "✅ 모든 검증을 통과했습니다!" -ForegroundColor Green
"""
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

Write-Host "✅ 모든 검증을 통과했습니다!" -ForegroundColor Green
"""
    else:
        return """$ErrorActionPreference = "Stop"

Write-Host "1/2 [Static Analysis] 정적 분석 및 린트 실행..." -ForegroundColor Cyan
# TODO: 프로젝트의 린터 및 타입 체커 명령어를 연결하세요.

Write-Host "2/2 [Verification] 테스트 스위트 실행..." -ForegroundColor Cyan
# TODO: 프로젝트의 단위/통합 테스트 명령어를 연결하세요.

Write-Host "✅ 검증 스크립트 뼈대 실행 완료" -ForegroundColor Green
"""


def build_check_bat() -> str:
    return """@echo off
setlocal
powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0check.ps1"
exit /b %ERRORLEVEL%
"""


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
4. **증거 산출물 정리:** 최종 응답에 실행 명령어, 실제 출력 로그, 검증된 시나리오 목록을 포함한다.
"""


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
4. **검증 완료:** 1단계에서 만든 재현 테스트와 {check_cmd}가 모두 통과함을 확인한 뒤 보고한다.
"""


def build_feature_map() -> str:
    return """# Feature Map (에이전트 공유 어휘 및 시스템 지도)

> 에이전트가 UI 요소나 API 경로를 추측하지 않도록 공식 명칭과 진입점을 정의합니다.

| 기능 영역 | 공식 명칭 | 진입점 (파일/경로) | 핵심 불변성 (절대 깨지면 안 되는 규칙) |
| :--- | :--- | :--- | :--- |
| 예시: 인증 | `AuthSession` | `src/domain/auth.py` | 만료된 토큰은 어떠한 경우에도 통과되지 않는다 |
| 예시: 결제 | `PaymentFlow` | `src/api/payment.py` | 동일 요청 ID로 중복 결제가 발생하지 않는다 |
"""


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
forbidden_modules = ["app.infra", "app.api"]
"""


def parse_args() -> argparse.Namespace:
    parser = argparse.ArgumentParser(
        description="AI 에이전트 기반 환경 자동 구축 마법사"
    )
    parser.add_argument(
        "--path", default="", help="설정을 적용할 프로젝트 경로 (기본값: 현재 디렉터리)"
    )
    parser.add_argument(
        "--conflict",
        choices=["append", "overwrite", "skip", "ask"],
        default="",
        help="기존 파일 충돌 시 처리 방식 (append: 하단 추가, overwrite: 덮어쓰기, skip: 건너뛰기, ask: 매번 질문)",
    )
    return parser.parse_args()


def main() -> None:
    args = parse_args()
    detected_os = detect_os_type()
    os_label = (
        f"Windows ({platform.system()})"
        if detected_os == "windows"
        else f"Unix/Linux/macOS ({platform.system()})"
    )

    print("=" * 68)
    print("🛠️  AI 에이전트 기반 환경(AGENTS.md & Skills) 설정 마법사 v4")
    print(f"💻 감지된 운영체제: {os_label}")
    print("=" * 68)

    if args.path:
        root = Path(args.path).resolve()
    else:
        target_dir_raw = input(
            "\n📁 설정을 적용할 프로젝트 경로 (Enter=현재 디렉터리 '.'): "
        ).strip()
        root = Path(target_dir_raw or ".").resolve()

    detected_stack_idx, detected_stack_label = detect_project_stack(root)
    print(f"   대상 경로: {root}")
    print(f"   감지된 스택: {detected_stack_label}")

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
        "빠른 표준 설정 (추천 — 감지된 OS·스택에 맞춰 표준 규칙 및 스킬 일괄 적용)",
        "상세 맞춤 설정 (크로스 플랫폼 스크립트, 주석/경계 규칙, 스킬 생성 여부 직접 선택)",
    ]
    setup_mode = ask_choice("설정 방식을 선택하세요:", mode_options, default_idx=0)

    if setup_mode == 0:
        stack_idx = detected_stack_idx
        os_mode_idx = 0
        ban_comments = True
        strict_boundary = True
        use_feature_map = True
        print(
            f"\n⚡ 빠른 표준 설정 적용: [{detected_stack_label}] + [{os_label}] + [표준 검증 스킬 세트]"
        )
    else:
        stack_options = [
            "Python (Ruff + Mypy + Import-Linter + Pytest)",
            "TypeScript / React (ESLint + TSC + useEffect 금지 규칙)",
            "범용 / 기타 언어 (표준 검증 뼈대)",
        ]
        stack_idx = ask_choice(
            "프로젝트의 주력 기술 스택은 무엇인가요?",
            stack_options,
            default_idx=detected_stack_idx,
        )

        os_options = [
            f"자동 감지된 환경만 생성 ({'Windows: .ps1 + .bat' if detected_os == 'windows' else 'Linux/macOS: .sh'})",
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

    # 기존 파일 충돌 처리 정책 결정
    if args.conflict:
        conflict_mode = args.conflict
    else:
        existing_targets = [
            p
            for p in [root / "AGENTS.md", root / "CLAUDE.md", root / ".windsurfrules"]
            if p.exists()
        ]
        if existing_targets:
            names = ", ".join(p.name for p in existing_targets)
            conflict_idx = ask_choice(
                f"기존 규칙 파일({names})이 감지되었습니다. 어떻게 처리할까요?",
                [
                    "기존 내용 유지 + 하단에 규칙 추가 (Append - 추천, 재실행 시 중복 방지)",
                    "전체 덮어쓰기 (Overwrite)",
                    "기존 파일마다 개별 확인 (Ask)",
                    "기존 파일 건너뛰기 (Skip)",
                ],
                default_idx=0,
            )
            conflict_mode = ["append", "overwrite", "ask", "skip"][conflict_idx]
        else:
            conflict_mode = "append"

    print("\n🚀 파일 및 심볼릭 링크 배치를 시작합니다...\n")

    # 1. 단일 진실 공급원(SSOT): AGENTS.md 생성 또는 하단 병합
    agents_md_path = root / "AGENTS.md"
    agents_content = build_agents_md(
        stack_idx, ban_comments, strict_boundary, use_feature_map, detected_os
    )
    write_markdown_with_policy(
        agents_md_path, agents_content, conflict_mode, is_primary_agents_md=True
    )

    # 2. OS 맞춤형 검증 스크립트 생성
    create_win = detected_os == "windows" or os_mode_idx == 1
    create_unix = detected_os == "unix" or os_mode_idx == 1

    if create_win:
        safe_write_script(
            root / "scripts" / "check.ps1",
            build_check_ps1(stack_idx),
            conflict_mode,
            newline="\r\n",
        )
        safe_write_script(
            root / "scripts" / "check.bat",
            build_check_bat(),
            conflict_mode,
            newline="\r\n",
        )

    if create_unix:
        check_sh_path = root / "scripts" / "check.sh"
        safe_write_script(
            check_sh_path, build_check_sh(stack_idx), conflict_mode, newline="\n"
        )
        try:
            check_sh_path.chmod(0o755)
        except OSError:
            pass

    # 3. 공통 스킬(.agents/skills) 및 Feature Map 생성
    skills_root = root / ".agents" / "skills"
    if use_feature_map:
        safe_write_script(
            skills_root / "verify" / "SKILL.md",
            build_verify_skill(detected_os),
            conflict_mode,
        )
        safe_write_script(
            skills_root / "verify" / "feature-map.md",
            build_feature_map(),
            conflict_mode,
        )
        safe_write_script(
            skills_root / "bug-fix" / "SKILL.md",
            build_bugfix_skill(detected_os),
            conflict_mode,
        )

    # 4. Python 선택 시 참고용 린트 스니펫 제공
    if stack_idx == 0:
        safe_write_script(
            root / "scripts" / "recommended_pyproject_rules.toml",
            build_python_lint_snippet(),
            conflict_mode,
        )

    # 5. 선택한 에이전트별 호환 링크/파일 배치 (기존 독립 파일이 있을 경우 안전 병합 보호)
    if 0 in selected_agents:  # Cursor
        sync_agent_markdown(
            agents_md_path, root / ".cursor" / "rules" / "agents.mdc", conflict_mode
        )
    if 1 in selected_agents:  # Claude Code
        sync_agent_markdown(agents_md_path, root / "CLAUDE.md", conflict_mode)
        if use_feature_map:
            sync_agent_dir(skills_root, root / ".claude" / "skills", conflict_mode)
    if 3 in selected_agents:  # Cline
        sync_agent_markdown(
            agents_md_path, root / ".clinerules" / "01-agents.md", conflict_mode
        )
        if use_feature_map:
            sync_agent_dir(skills_root, root / ".cline" / "skills", conflict_mode)
    if 4 in selected_agents and use_feature_map:  # Pi (pi.dev)
        sync_agent_dir(skills_root, root / ".pi" / "skills", conflict_mode)
    if 5 in selected_agents:  # GitHub Copilot
        sync_agent_markdown(
            agents_md_path, root / ".github" / "copilot-instructions.md", conflict_mode
        )
    if 6 in selected_agents:  # Windsurf
        sync_agent_markdown(agents_md_path, root / ".windsurfrules", conflict_mode)

    print("\n🎉 모든 설정이 완료되었습니다!")
    next_cmd = (
        ".\\scripts\\check.bat" if detected_os == "windows" else "./scripts/check.sh"
    )
    print(
        f"👉 다음 단계: 에이전트에게 '{next_cmd}를 실행하고 기존 코드의 위반 사항부터 정리해 줘'라고 지시해 보세요."
    )


if __name__ == "__main__":
    main()
