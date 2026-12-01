---
name: verify
description: 작업 완료 전 앱의 실제 동작과 불변성(Invariants)을 검증하고 증거를 수집하는 스킬
---

# 검증 실행 절차 (Verification Playbook)

1. **사전 정적 검증:** `powershell -ExecutionPolicy Bypass -File .\scripts\check.ps1` (또는 `.\scripts\check.bat`)를 실행하여 린트, 타입, 아키텍처 규칙 위반이 0건인지 확인한다.
2. **Feature Map 대조:** `feature-map.md`를 읽어 변경 사항이 영향을 미치는 사용자 흐름(Blast Radius)을 식별한다.
3. **런타임 및 속성 검증:**
   - 변경된 엔드포인트/함수/UI를 실제로 실행하여 정상 입력 및 엣지 케이스(빈 값, 잘못된 타입, 동시성 등)를 테스트한다.
   - 임시방편(`sleep`, 예외 삼키기 등) 없이 상태가 일관되게 전이되는지 확인한다.
4. **증거 산출물 정리:** 최종 응답에 실행 명령어, 실제 출력 로그, 검증된 시나리오 목록을 포함한다.

---

<!-- AGENT-FOUNDATION-START -->
---
name: verify
description: 작업 완료 전 앱의 실제 동작과 불변성(Invariants)을 검증하고 증거를 수집하는 스킬
---

# 검증 실행 절차 (Verification Playbook)

1. **사전 정적 검증:** `powershell -ExecutionPolicy Bypass -File .\scripts\check.ps1` (또는 `.\scripts\check.bat`)를 실행하여 린트, 타입, 아키텍처 규칙 위반이 0건인지 확인한다.
2. **Feature Map 대조:** `feature-map.md`를 읽어 변경 사항이 영향을 미치는 사용자 흐름(Blast Radius)을 식별한다.
3. **런타임 및 속성 검증:**
   - 변경된 엔드포인트/함수/UI를 실제로 실행하여 정상 입력 및 엣지 케이스(빈 값, 잘못된 타입, 동시성 등)를 테스트한다.
   - 임시방편(`sleep`, 예외 삼키기 등) 없이 상태가 일관되게 전이되는지 확인한다.
4. **증거 산출물 정리:** 최종 응답에 실행 명령어, 실제 출력 로그, 검증된 시나리오 목록을 포함한다.
<!-- AGENT-FOUNDATION-END -->
