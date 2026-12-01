$ErrorActionPreference = "Stop"

$Shared = Join-Path $HOME ".agents\skills"
$Cline = Join-Path $HOME ".cline\skills"

$Source = Join-Path $Shared "pstack"
$Target = Join-Path $Cline "pstack"

Write-Host "=== Cline pstack 연결 ==="

# 원본 확인
if (!(Test-Path "$Source\poteto-mode\SKILL.md")) {
    throw "pstack 원본을 찾을 수 없습니다: $Source"
}

# Cline 디렉터리 생성
New-Item -ItemType Directory -Force -Path $Cline | Out-Null

# 기존 경로 확인
if (Test-Path $Target) {
    $Existing = Get-Item $Target -Force

    if ($Existing.LinkType -eq "Junction" -and
        $Existing.Target -eq $Source) {
        Write-Host "이미 정상적으로 연결되어 있습니다."
    }
    else {
        throw "기존 경로가 존재합니다. 수동 확인이 필요합니다: $Target"
    }
}
else {
    New-Item -ItemType Junction `
        -Path $Target `
        -Target $Source | Out-Null

    Write-Host "Junction 연결 완료!"
}

# 결과 확인
Get-Item $Target -Force |
    Format-List FullName, LinkType, Target

Write-Host "=== 작업 완료 ==="