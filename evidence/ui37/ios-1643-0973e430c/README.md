# #1643 · iOS 3탭 기존 증거 재검토

**시각 검증은 보류합니다.** 홈 3탭과 서랍 폭을 확인했습니다. 현재 자료로 모든 화면이 시안과 같다고 볼 수 없습니다.

- [제품 0973e430c](https://github.com/chonamdoo/agentflow-desk/commit/0973e430c8f67d33070f884e4ecc7e9c325021ac) · [기기와 시험 기록](build.md) · [26개 PNG 해시](captures.csv). iPhone 14 시뮬레이터 iOS 26.5, 390×844pt, 3배. 원본과 증거 브랜치 67ca80ef4의 SHA-256을 대조했습니다. 양 테마에서 home과 home-tools, menu와 drawer가 중복이므로 총 22장이 고유합니다.
- [기존 갤러리](https://github.com/chonamdoo/agentflow-desk/tree/b9dbcf1a3058c186c1ddf217eedce4bb896d22bb/evidence/desktop-final/gallery)에서 3탭 홈, 메뉴, 입력 도구를 골랐습니다. 각 화면은 d-start, base-menu, base-tools에 대응하는 후보입니다. 제품과 같은 조건에서 새로 렌더한 자료는 없습니다.
- [#1042의 옛 기준](https://github.com/chonamdoo/agentflow-desk/tree/e810204d4c0d640e86d1f7592b4f6ed264067d93/design/ui/agentflow/journeys)에서 390pt JPG와 PNG 6종씩 양 테마를 [legacy](legacy/)에 추출했습니다. [기존 홈](legacy/390-light-home.png)은 보라색 4탭이라 3탭과 같은 기준으로 쓰지 않았습니다. [현재 HTML](https://github.com/chonamdoo/agentflow-desk/blob/ec5375e0528cdf55fde2f811fbb58a07119988f1/design/ui/agentflow/index.html)의 Git blob 49eececfa와 제품 브랜치의 ff58362e1도 다릅니다.

## 진단용 비교

실앱 캡처를 원본 그대로 보존했습니다. 비교 전용으로 갤러리의 1픽셀을 3×3으로 반복해 정렬했습니다. 마스킹 없이 RGB 채널 평균을 반올림하고 절대 차이를 계산했습니다. 원본 배율과 글꼴, 계정, 가상 데이터, 시스템 영역 차이가 있어 이 픽셀 수를 합격 판정에 쓰지 않습니다.

| 장면 | 갤러리 | 실앱 | 겹침 | 차이 | RGB가 다른 픽셀 |
|---|---|---|---|---|---|
| home-light | [갤러리](iOS-light-home.png) | [앱](iOS-home-light.png) | [50%](home-light-overlay.png) | [차이](home-light-diff.png) | 2150496 / 2962440 |
| menu-light | [갤러리](iOS-light-menu.png) | [앱](iOS-menu-light.png) | [50%](menu-light-overlay.png) | [차이](menu-light-diff.png) | 2962416 / 2962440 |
| input-tools-light | [갤러리](iOS-light-tools.png) | [앱](iOS-input-tools-light.png) | [50%](input-tools-light-overlay.png) | [차이](input-tools-light-diff.png) | 2962430 / 2962440 |
| home-dark | [갤러리](iOS-dark-home.png) | [앱](iOS-home-dark.png) | [50%](home-dark-overlay.png) | [차이](home-dark-diff.png) | 2961954 / 2962440 |
| menu-dark | [갤러리](iOS-dark-menu.png) | [앱](iOS-menu-dark.png) | [50%](menu-dark-overlay.png) | [차이](menu-dark-diff.png) | 2962440 / 2962440 |
| input-tools-dark | [갤러리](iOS-dark-tools.png) | [앱](iOS-input-tools-dark.png) | [50%](input-tools-dark-overlay.png) | [차이](input-tools-dark-diff.png) | 2962440 / 2962440 |

## [실측 36건](geometry.csv)

- 홈 하단 여백은 갤러리 12pt, 앱 46pt입니다. 기기의 하단 안전 영역 34pt를 빼면 12pt입니다. 입력창 높이는 111→108pt, 탭과 간격은 11→16pt입니다.
- 메뉴 폭은 모두 336pt입니다. 배경은 라이트 #F6F8FB→#F6F7FA, 다크 #161C26→#07090F입니다.
- 키보드와 프로젝트 시작은 제품 측정만 있습니다. 프로젝트 선택·목록·상세·새 세션 및 봇 목록·대화까지 총 8종 16장에 같은 상태의 현행 기준 렌더가 없습니다.
- R3 Neon과 Opus는 승인했습니다. 다만 작은 화면, VoiceOver, 제한 권한, 현행 기준 JPG·HTML과 동일 배율·동일 데이터의 대조, 모든 요소의 글꼴·터치·여백 확인 및 남은 차이의 승인은 확인되지 않았습니다. 기기와 브라우저는 새로 실행하지 않았습니다.
