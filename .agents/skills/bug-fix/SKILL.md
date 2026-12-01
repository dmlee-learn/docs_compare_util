---
name: bug-fix
description: 버그를 재현하고 근본 원인을 찾아 수정한 뒤 재발 방지 테스트까지 추가하는 플레이북
---

# 버그 수정 절차 (Bug Fix Playbook)

1. **실패 재현 먼저 (Repro First):** 코드를 수정하기 전에 버그를 재현하는 실패 테스트(TDD) 또는 재현 스크립트를 먼저 작성하고 실패를 확인한다.
2. **근본 원인 추적 (Fix Root Causes):** 증상이 나타난 곳이 아니라 잘못된 상태가 처음 생성된 지점을 찾아 수정한다.
3. **재발 방지 규칙화:** 동일한 유형의 실수가 반복될 수 있다면 린트 규칙이나 타입 제약으로 승격할 수 있는지 검토한다.
4. **검증 완료:** 1단계에서 만든 재현 테스트와 `powershell -ExecutionPolicy Bypass -File .\scripts\check.ps1` (또는 `.\scripts\check.bat`)가 모두 통과함을 확인한 뒤 보고한다.

---

<!-- AGENT-FOUNDATION-START -->
---
name: bug-fix
description: 버그를 재현하고 근본 원인을 찾아 수정한 뒤 재발 방지 테스트까지 추가하는 플레이북
---

# 버그 수정 절차 (Bug Fix Playbook)

1. **실패 재현 먼저 (Repro First):** 코드를 수정하기 전에 버그를 재현하는 실패 테스트(TDD) 또는 재현 스크립트를 먼저 작성하고 실패를 확인한다.
2. **근본 원인 추적 (Fix Root Causes):** 증상이 나타난 곳이 아니라 잘못된 상태가 처음 생성된 지점을 찾아 수정한다.
3. **재발 방지 규칙화:** 동일한 유형의 실수가 반복될 수 있다면 린트 규칙이나 타입 제약으로 승격할 수 있는지 검토한다.
4. **검증 완료:** 1단계에서 만든 재현 테스트와 `powershell -ExecutionPolicy Bypass -File .\scripts\check.ps1` (또는 `.\scripts\check.bat`)가 모두 통과함을 확인한 뒤 보고한다.
<!-- AGENT-FOUNDATION-END -->
