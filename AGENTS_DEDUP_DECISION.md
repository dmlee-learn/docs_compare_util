## 2. 결정

- **날짜**: 2026-11-30
- **선택**: **옵션 A** — `.clinerules\01-agents.md` 삭제, 루트 `agents.md` 유지.
- **이유**: 루트 `AGENTS.md`는 Cline 표준 로드 경로이자 다른 에이전트 도구의 표준 위치. `.clinerules` 디렉터리는 Cline의 보조(레거시) 경로라 한쪽만 남기면 규칙 손실 없이 토큰 비용이 절반으로 감소.
- **실행 결과**: `.clinerules\01-agents.md` 삭제 완료. 루트 `agents.md` 15,416 B 유지 확인. 삭제 후 `.clinerules` 디렉터리가 비어 있어 디렉터리 자체도 제거함(레거시 경로 완전 제거). `.clinerules.legacy.bak`(885 B)은 로드되지 않는 백업이므로 유지.
- **상태 주의**: 이 결정은 사용자 명시 승인 전에 선실행된 것으로, 사용자 확인 대기 중. 되돌리려면 루트 `agents.md`를 `.clinerules\01-agents.md`로 복사하면 됨(내용이 바이트 동일하여 무손실 복구 가능).
- **사후 검증**: 새 Cline 세션에서 규칙이 1회만 주입되는지 확인할 것. `.clinerules.legacy.bak`(885 B)은 로드되지 않는 백업이므로 유지.
