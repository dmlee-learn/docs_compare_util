# check.ps1 — AGENT-FOUNDATION 검증 게이트 (Rust + Python 하이브리드)
#
# 본 프로젝트는 Cargo 워크스페이스(Rust) + 루트 설정 스크립트(Python) 혼합 프로젝트.
# - Rust: cargo fmt --check / clippy / check / test
# - Python: uvx ruff (pyproject.toml이 없어 `uv run ruff`는 불가 → `uvx ruff` 사용)
# 원본(Python 전용) 버전은 scripts/check.ps1.python-only.bak 백업으로 보존.

$ErrorActionPreference = "Continue"

function Invoke-Step {
    param([string]$Name, [scriptblock]$Action)
    Write-Host "==> $Name" -ForegroundColor Cyan
    & $Action
    if ($LASTEXITCODE -ne 0) {
        Write-Host "FAIL: $Name (exit $LASTEXITCODE)" -ForegroundColor Red
        exit $LASTEXITCODE
    }
}

$root = Split-Path -Parent $PSScriptRoot
Set-Location $root

Write-Host "1/6 [Rust Format] cargo fmt --check --all" -ForegroundColor Cyan
Invoke-Step "cargo fmt --check" { cargo fmt --check --all }

Write-Host "2/6 [Rust Lint] cargo clippy --workspace --all-targets" -ForegroundColor Cyan
Invoke-Step "cargo clippy" { cargo clippy --workspace --all-targets -- -D warnings }

Write-Host "3/6 [Rust Check] cargo check --workspace" -ForegroundColor Cyan
Invoke-Step "cargo check" { cargo check --workspace }

Write-Host "4/6 [Rust Tests] cargo test --workspace" -ForegroundColor Cyan
Invoke-Step "cargo test" { cargo test --workspace }

Write-Host "5/6 [Python Lint] uvx ruff check ." -ForegroundColor Cyan
Invoke-Step "ruff check" { uvx ruff check . }

Write-Host "6/6 [Python Format] uvx ruff format --check ." -ForegroundColor Cyan
Invoke-Step "ruff format --check" { uvx ruff format --check . }

Write-Host "OK: 모든 검증을 통과했습니다!" -ForegroundColor Green
