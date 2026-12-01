# Phase 4 — compare-ui (egui 탭 GUI, Beyond Compare 패리티)

> 선행: Phase 1~3 전체 · 최종 통합 단계

## 1. 목표
agents.md §4.D의 UX 원칙(탭 관리, 1:1 정렬, 색상 의미론, 동기화 스크롤)을 **egui/eframe**으로 완전히 구현한다.

## 2. 앱 셸 구조
```
eframe::run_native("RustCompare")
├── TopBottomPanel (상단)   → TabBar + 툴바
├── CentralPanel (중앙)     → 활성 탭 콘텐츠 (Folder/File CompareView)
└── TopBottomPanel (하단)   → StatusBar (AI 브리지 상태, 진행률)
```
구성요소: `TabBar`, `FolderCompareView`, `FileCompareView`, `FtpsConnectDialog`, `StatusBar`, `WorkspaceController`(탭 상태 관리)

## 3. 탭 관리자 (§4.D.1)
- `TabKind`: `Folder(FolderSession)` | `File(FileSession)`
- 폴더 탭에서 파일 쌍 클릭/더블클릭 시:
  1. 동일 (left, right) 쌍의 `FileCompareTab` 존재 확인
  2. 없으면 → 신규 생성 + 즉시 포커스 / 있으면 → 포커스만 이동 (중복 생성 금지)
- 종료: `x` 버튼 / 가운데 클릭 / `Ctrl+W`
- 활성 탭 변경 → compare-ai-bridge `WorkspaceState` 실시간 갱신

## 4. FolderCompareView (§4.D.2)
- 좌/우 컬럼 + 중앙 거터, `AlignedDirRow` 순서대로 **고정 행 높이** 렌더 → 수평 정렬 보장
- `LeftOnly` → 우측 셀에 빈/대각 해칭 플레이스홀더 (egui `Painter`), `RightOnly` → 반대
- 폴더 더블클릭 → 하위 경로 탐색, 뒤로가기
- 거터/컨텍스트 메뉴 동기화 액션: `→`(우측으로 복사), `←`, 삭제 등 `SyncAction` 실행

## 5. FileCompareView (§4.D.2~4)
- `AlignedLine` 기반 좌/우 렌더 — 고스트 라인은 **대각 해칭 배경**의 비편집 빈 라인
- 인라인 하이라이트: `egui::text::LayoutJob` 세그먼트별 색상 (단어/문자 단위)
- **색상 의미론 (§4.D.3, 컬러블라인드 친화·다크/라이트 테마)**:

| 상태 | 좌측 패널 | 우측 패널 |
|---|---|---|
| LeftOnly(삭제) | 따뜻한 레드/코랄 배경 + 굵은 빨강 하이라이트 | 뮤트 회색/해칭 고스트 블록 |
| RightOnly(추가) | 뮤트 회색/해칭 고스트 블록 | 쿨 블루/에메랄드 배경 + 굵은 하이라이트 |
| Modified(수정) | 애머/소프트 옐로우 + 진한 인라인 | 애머/소프트 옐로우 + 진한 인라인 |
| Identical | 중립 기본 배경 | 중립 기본 배경 |

- **동기화 스크롤 (§4.D.4)**: 좌/우 `ScrollArea`가 단일 `scroll_y` 소스 공유 — 휠/스크롤바 드래그/트랙패드/키보드 모두 반대 패널 오프셋에 즉시 반영. 수평 오프셋도 동일 잠금.
- **Diff 미니맵 (Location Pane)**: 우측 슬림 패널에 전체 행 상태 색상 틱 렌더, 클릭/드래그로 해당 diff 즉시 점프
- **거터 복사 화살표**: diff 행 옆 `→`/`←` 원클릭 복사 (`FileSystem::write_stream` 경유)

## 6. FTPS 연결 다이얼로그
- 입력: 호스트, 포트, 모드(Explicit/Implicit), 사용자/비밀번호, TLS 검증 옵션(엄격/셀프사인 허용), 최대 커넥션(2~4)
- "연결 테스트" 버튼 → `FileSystem::list_dir`로 즉시 검증 후 탭 오픈
- 비밀번호는 메모리 보유 한정, 화면 마스킹 + 로그/AI 페이로드 마스킹

## 7. AI 브리지 인디케이터
- 상태바: 서버 실행 여부/주소·포트 표시, on/off 토글, 포트 충돌 시 자동 대체 포트 안내

## 8. 내부 구현 순서
1. 앱 셸 + TabBar (생성/전환/종료/`Ctrl+W`)
2. FolderCompareView 정렬 렌더 + 플레이스홀더
3. **동기화 스크롤 프로토타입 선행 검증** (리스크 대응 — 이 단계에서 난이도 소거)
4. FileCompareView 고스트 라인 + LayoutJob 색상 렌더
5. 미니맵 + 거터 복사 화살표
6. FTPS 다이얼로그 + AI 브리지 상태 연동
7. 세션 저장/복원 (`TabSession`, serde_json)

## 9. 수동 검증 체크리스트 (최종)
- [ ] 로컬↔로컬, 로컬↔FTPS 폴더 비교 및 동기화 실행
- [ ] 파일 더블클릭 → 탭 중복 없이 포커스 이동 확인
- [ ] 좌/우 스크롤 완전 동기화 (휠·드래그·키보드)
- [ ] 색상 구분(삭제/추가/수정) 시각 확인 + 고스트 해칭 표시
- [ ] 미니맵 클릭 점프, 거터 화살표 복사
- [ ] `curl 127.0.0.1:49152/tabs`, `/session/active`, `/session/dir-tree`, `/session/file-diff` 정상 응답 및 자격증명 마스킹 확인
- [ ] 게이트: `cargo check/test/clippy --workspace` 최종 통과
