$ErrorActionPreference = "Stop"

$Source = "$HOME\.agents\skills\pstack"
$Cline = "$HOME\.cline\skills"
$OldLink = "$Cline\pstack"

# 원본 확인
if (!(Test-Path "$Source\poteto-mode\SKILL.md")) {
    throw "pstack 원본을 찾을 수 없습니다."
}

New-Item -ItemType Directory -Force -Path $Cline | Out-Null

# 기존 pstack 통합 Junction 제거 (원본은 삭제하지 않음)
if (Test-Path $OldLink) {
    $Item = Get-Item $OldLink -Force

    if ($Item.LinkType -eq "Junction") {
        cmd.exe /c rmdir "$OldLink"
    }
    else {
        throw "기존 pstack 경로가 Junction이 아닙니다. 수동 확인이 필요합니다."
    }
}

# 개별 Skill을 Cline 경로에 연결
$Skills = Get-ChildItem $Source -Directory |
    Where-Object {
        Test-Path (Join-Path $_.FullName "SKILL.md")
    }

foreach ($Skill in $Skills) {
    $Target = Join-Path $Cline $Skill.Name

    if (Test-Path $Target) {
        Write-Host "건너뜀: $($Skill.Name)" -ForegroundColor Yellow
        continue
    }

    New-Item -ItemType Junction `
        -Path $Target `
        -Target $Skill.FullName | Out-Null

    Write-Host "연결: $($Skill.Name)" -ForegroundColor Green
}

Write-Host "`n총 연결된 pstack Skills: $($Skills.Count)"