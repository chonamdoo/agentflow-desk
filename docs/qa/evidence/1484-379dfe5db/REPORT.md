# #1484 Mac 시작 화면 검수

**전체 디자인 일치 판정은 보류합니다.** 제품 68장의 공통 입력창과 주요 조작 영역을 검사했습니다. 좌표 검사에서 문제가 나온 캡처는 0장입니다. [원본·제품·겹쳐 보기](index.html)에서 각 화면의 수치를 확인할 수 있습니다.

- 제품 검수 시점의 체크아웃은 `379dfe5db7b1e9b2ac9c712dfe9fe53220e21f1a`입니다. 캡처 자체의 커밋은 파일에서 확인할 수 없습니다.
- 최신 디자인 기준은 `5e54ea154673e019a7039bb9d5a8540ddbef2a42`의 `docs/design/agentflow-1215/wireframes.html?embed&device=Mac`입니다. 두 크기 모두 Mac 화면입니다.
- 1280×800과 1440×900의 라이트·다크 40장을 시안과 대조했습니다. 나머지 28장은 제품 좌표만 확인했습니다.
- [실측 JSON](measurements.json)에 파일 해시, 원본 경로, 수정 시각, 시안 좌표와 제품 좌표를 보존했습니다. 제품 PNG는 원본과 바이트가 같습니다.
- 제품의 2배율 PNG를 절반 크기로 표시하고 1배율 시안과 좌상단을 맞췄습니다. 겹쳐 보기 이미지는 제품 불투명도 50%입니다. 위치 보정은 하지 않았습니다.

## 홈과 프로젝트

시안은 `d-start`에 이전 작업이 없습니다. 제품에는 이어서 하기가 있어 `d-return`으로도 확인했습니다. 프로젝트는 최근 항목이 하나인 `d-writing`과 비교했습니다. 시안과 제품의 프로젝트명, 이력, 모델 상태가 다릅니다. 아래 좌표는 왼쪽 위를 원점으로 삼습니다. Δ는 제품에서 시안 값을 뺀 수치입니다.

|화면|크기와 테마|시안 입력창 x, y|제품 입력창 x, y|입력창 Δx, Δy|첫 카드 Δx, Δy|겹쳐 보기|
|---|---|---|---|---|---|---|
|d-start|1280 dark|385, 639|365.5, 638|-19.50, -1.00|-19.50, -7.08|[PNG](overlay/start-1280x800-dark.png)|
|d-return|1280 dark|385, 639|365.5, 638|-19.50, -1.00|-19.50, -66.88|[PNG](overlay/home-1280x800-dark.png)|
|d-writing|1280 dark|385, 639|365.5, 638|-19.50, -1.00|-19.50, -51.47|[PNG](overlay/project-1280x800-dark.png)|
|d-start|1280 light|385, 639|365.5, 638|-19.50, -1.00|-19.50, -7.08|[PNG](overlay/start-1280x800-light.png)|
|d-return|1280 light|385, 639|365.5, 638|-19.50, -1.00|-19.50, -66.88|[PNG](overlay/home-1280x800-light.png)|
|d-writing|1280 light|385, 639|365.5, 638|-19.50, -1.00|-19.50, -51.47|[PNG](overlay/project-1280x800-light.png)|
|d-start|1440 dark|481.19, 739|459.5, 738|-21.69, -1.00|-21.69, -57.08|[PNG](overlay/start-1440x900-dark.png)|
|d-return|1440 dark|481.19, 739|459.5, 738|-21.69, -1.00|-21.69, -116.88|[PNG](overlay/home-1440x900-dark.png)|
|d-writing|1440 dark|481.19, 739|459.5, 738|-21.69, -1.00|-21.69, -101.47|[PNG](overlay/project-1440x900-dark.png)|
|d-start|1440 light|481.19, 739|459.5, 738|-21.69, -1.00|-21.69, -57.08|[PNG](overlay/start-1440x900-light.png)|
|d-return|1440 light|481.19, 739|459.5, 738|-21.69, -1.00|-21.69, -116.88|[PNG](overlay/home-1440x900-light.png)|
|d-writing|1440 light|481.19, 739|459.5, 738|-21.69, -1.00|-21.69, -101.47|[PNG](overlay/project-1440x900-light.png)|

## 검수자가 확인한 차이

아래 시각 관찰은 최초 검수 후보 e2e8b3cfc에 해당합니다. 재실행하면 표와 캡처는 갱신되지만 아래 관찰은 재확인해야 합니다.

1. **홈과 프로젝트의 위치**. 1280에서 시안의 왼쪽 패널 폭은 269, 제품은 230.5입니다. 1440에서는 301.39와 259입니다. 제품 입력창이 약 20pt 왼쪽에 놓입니다. 홈과 프로젝트의 입력창 자체는 모두 780×108입니다. 제품의 추가와 전송 버튼은 36×36입니다. 외곽에서 전송 버튼까지 오른쪽 여백은 시안 14, 제품 15입니다.
2. **예시 카드**. 세 열의 첫 카드가 252×112입니다. 제품 홈은 1280과 1440 모두 y=356입니다. 시안은 창이 커질 때 카드도 아래로 이동합니다. 제품의 앞 두 화살표는 ↑이고 시안은 ↗입니다. 첫 카드 아이콘도 다릅니다. 시안의 화살표는 20×20에 우측 여백 16입니다. 제품 JSON에 화살표 자체 좌표가 없어 이미지로 규격 일치를 단정하지 않습니다. 제품 소스의 `project_home_starters.rs:1008–1041`과 `tests/project_home_layout_real_server_journey.rs:478–486`에서 방향과 아이콘 크기, 테두리 1을 포함한 여백 검사 규칙을 확인할 수 있습니다.
3. **프로젝트 선택**. 제품 홈에는 프로젝트 선택·추가 행이 더 있습니다. `d-project`는 별도 선택 화면입니다. 제품은 입력창을 유지하고 위에 후보를 보여 줍니다. 1280×800에서는 아래 예시 카드가 일부 보입니다. 900×640에서는 예시 카드가 스크롤 아래에 있습니다. 프로젝트 후보와 전송 버튼은 두 크기에서 모두 화면 안에 있습니다. 실제 스크롤과 버튼 동작은 재실행하지 않았습니다.
4. **초안 보호**. 시안은 약 440×183에 취소·이어 쓰기가 보입니다. 제품은 480×326으로 첨부 경고와 덮어쓰기가 있습니다. 대화상자가 열려 있을 때 뒤쪽의 전송 버튼은 조작 가능 판정에서 제외합니다.
5. **봇과 그룹**. `flow-personal`, `flow-addressed`, `flow-session`에는 최신 `.af-box`가 없습니다. 이 화면은 흐름 참고용입니다. 제품은 모델, 사용량, 전송 순서입니다. 봇에는 딥 드릴과 코딩 세션, 그룹에는 답장 대상과 딥 드릴이 더 있습니다. 시안의 32%는 예시입니다. 제품에 사용량이 없을 때 —로 표시하는 상태는 데이터 차이로 분리했습니다.
6. **연결 전환**. A의 프로젝트 초안, B의 봇 초안과 복귀 후 A의 초안을 비교했습니다. 서로 다른 대화 유형을 사용했습니다. 동일 대화 ID의 소유권 격리나 전송 성공을 증명하지 않습니다. A에 보인 응답 오류와 그룹의 실패 메시지는 원본에서 유지했습니다.

## 이전 D안과 기준 분리

`#1404 93f464af18`의 `design/ui/agentflow/supplements/project-home/home.html`과 해당 커밋의 로컬 의존 파일을 읽어 원래 시안을 별도로 렌더링했습니다. 같은 경로의 현재 파일도 별도로 렌더링했습니다. 참고용 화면을 최종 입력창 기준으로 사용하지 않았습니다.

|크기|#1404 원본|현재 보조 시안|#1411 시안|제품|
|---|---|---|---|---|
|1280 dark|[738 × 56](history/archive-start-1280x800-dark.png)|[780 × 108](history/supp-start-1280x800-dark.png)|[780 × 108](design/d-start-1280x800-dark.png)|[780 × 108](app/home-1280x800-dark.png)|
|1280 light|[738 × 56](history/archive-start-1280x800-light.png)|[780 × 108](history/supp-start-1280x800-light.png)|[780 × 108](design/d-start-1280x800-light.png)|[780 × 108](app/home-1280x800-light.png)|
|1440 dark|[738 × 56](history/archive-start-1440x900-dark.png)|[780 × 108](history/supp-start-1440x900-dark.png)|[780 × 108](design/d-start-1440x900-dark.png)|[780 × 108](app/home-1440x900-dark.png)|
|1440 light|[738 × 56](history/archive-start-1440x900-light.png)|[780 × 108](history/supp-start-1440x900-light.png)|[780 × 108](design/d-start-1440x900-light.png)|[780 × 108](app/home-1440x900-light.png)|

## 연결 A의 입력창 비교

- [1280 dark](overlay/restore-1280x800-dark.png) 같은 연결의 전환 전후 제품 캡처입니다. 텍스트와 첨부를 대조합니다. 입력창 내부 466,440픽셀 중 0픽셀이 다릅니다.
- [1280 light](overlay/restore-1280x800-light.png) 같은 연결의 전환 전후 제품 캡처입니다. 텍스트와 첨부를 대조합니다. 입력창 내부 466,440픽셀 중 0픽셀이 다릅니다.
- [1440 dark](overlay/restore-1440x900-dark.png) 같은 연결의 전환 전후 제품 캡처입니다. 텍스트와 첨부를 대조합니다. 입력창 내부 466,440픽셀 중 0픽셀이 다릅니다.
- [1440 light](overlay/restore-1440x900-light.png) 같은 연결의 전환 전후 제품 캡처입니다. 텍스트와 첨부를 대조합니다. 입력창 내부 466,440픽셀 중 0픽셀이 다릅니다.

## 검사 범위

제품 JSON의 bounds와 clip을 검사했습니다. 입력창의 최대 폭 780과 최소 높이 108, 전송 버튼 36×36, 추가·모델·사용량·전송의 순서와 잘림을 확인했습니다. 후보 선택과 초안 보호에서는 관련 버튼도 확인했습니다. 눈에 보이는 전체 계층의 가림, 키보드, VoiceOver, 권한, 실제 전송은 별도 검증이 필요합니다.

## 제품 원본과 좌표

|화면|크기와 테마|입력창|첫 카드 노출 높이|좌표 검사|
|---|---|---|---|---|
|[프로젝트 후보](app/ambiguous-1280x800-dark.png)|1280 dark|780 × 108|39.5|[통과](app/ambiguous-1280x800-dark.json)|
|[프로젝트 후보](app/ambiguous-1280x800-light.png)|1280 light|780 × 108|39.5|[통과](app/ambiguous-1280x800-light.json)|
|[프로젝트 후보](app/ambiguous-1440x900-dark.png)|1440 dark|780 × 108|112|[통과](app/ambiguous-1440x900-dark.json)|
|[프로젝트 후보](app/ambiguous-1440x900-light.png)|1440 light|780 × 108|112|[통과](app/ambiguous-1440x900-light.json)|
|[프로젝트 후보](app/ambiguous-900x640-dark.png)|900 dark|780 × 108|0|[통과](app/ambiguous-900x640-dark.json)|
|[프로젝트 후보](app/ambiguous-900x640-light.png)|900 light|780 × 108|0|[통과](app/ambiguous-900x640-light.json)|
|[개인 봇](app/bot-1280x800-dark.png)|1280 dark|780 × 108|—|[통과](app/bot-1280x800-dark.json)|
|[개인 봇](app/bot-1280x800-light.png)|1280 light|780 × 108|—|[통과](app/bot-1280x800-light.json)|
|[개인 봇](app/bot-1440x900-dark.png)|1440 dark|780 × 108|—|[통과](app/bot-1440x900-dark.json)|
|[개인 봇](app/bot-1440x900-light.png)|1440 light|780 × 108|—|[통과](app/bot-1440x900-light.json)|
|[개인 봇](app/bot-900x640-dark.png)|900 dark|592 × 108|—|[통과](app/bot-900x640-dark.json)|
|[개인 봇](app/bot-900x640-light.png)|900 light|592 × 108|—|[통과](app/bot-900x640-light.json)|
|[초안 보호](app/confirm-1280x800-dark.png)|1280 dark|780 × 149.5|112|[통과](app/confirm-1280x800-dark.json)|
|[초안 보호](app/confirm-1280x800-light.png)|1280 light|780 × 149.5|112|[통과](app/confirm-1280x800-light.json)|
|[초안 보호](app/confirm-1440x900-dark.png)|1440 dark|780 × 149.5|112|[통과](app/confirm-1440x900-dark.json)|
|[초안 보호](app/confirm-1440x900-light.png)|1440 light|780 × 149.5|112|[통과](app/confirm-1440x900-light.json)|
|[초안 보호](app/confirm-640x640-dark.png)|640 dark|592 × 149.5|56|[통과](app/confirm-640x640-dark.json)|
|[초안 보호](app/confirm-640x640-light.png)|640 light|592 × 149.5|56|[통과](app/confirm-640x640-light.json)|
|[초안 보호](app/confirm-900x640-dark.png)|900 dark|780 × 149.5|112|[통과](app/confirm-900x640-dark.json)|
|[초안 보호](app/confirm-900x640-light.png)|900 light|780 × 149.5|112|[통과](app/confirm-900x640-light.json)|
|[홈 · 이어서 하기](app/home-1280x800-dark.png)|1280 dark|780 × 108|112|[통과](app/home-1280x800-dark.json)|
|[홈 · 이어서 하기](app/home-1280x800-light.png)|1280 light|780 × 108|112|[통과](app/home-1280x800-light.json)|
|[홈 · 이어서 하기](app/home-1440x900-dark.png)|1440 dark|780 × 108|112|[통과](app/home-1440x900-dark.json)|
|[홈 · 이어서 하기](app/home-1440x900-light.png)|1440 light|780 × 108|112|[통과](app/home-1440x900-light.json)|
|[홈 · 이어서 하기](app/home-640x640-dark.png)|640 dark|592 × 108|56|[통과](app/home-640x640-dark.json)|
|[홈 · 이어서 하기](app/home-640x640-light.png)|640 light|592 × 108|56|[통과](app/home-640x640-light.json)|
|[홈 · 이어서 하기](app/home-900x640-dark.png)|900 dark|780 × 108|112|[통과](app/home-900x640-dark.json)|
|[홈 · 이어서 하기](app/home-900x640-light.png)|900 light|780 × 108|112|[통과](app/home-900x640-light.json)|
|[연결 A · 프로젝트 초안](app/host-one-1280x800-dark.png)|1280 dark|780 × 149.5|—|[통과](app/host-one-1280x800-dark.json)|
|[연결 A · 프로젝트 초안](app/host-one-1280x800-light.png)|1280 light|780 × 149.5|—|[통과](app/host-one-1280x800-light.json)|
|[연결 A · 프로젝트 초안](app/host-one-1440x900-dark.png)|1440 dark|780 × 149.5|—|[통과](app/host-one-1440x900-dark.json)|
|[연결 A · 프로젝트 초안](app/host-one-1440x900-light.png)|1440 light|780 × 149.5|—|[통과](app/host-one-1440x900-light.json)|
|[연결 A · 프로젝트 초안](app/host-one-900x640-dark.png)|900 dark|780 × 149.5|—|[통과](app/host-one-900x640-dark.json)|
|[연결 A · 프로젝트 초안](app/host-one-900x640-light.png)|900 light|780 × 149.5|—|[통과](app/host-one-900x640-light.json)|
|[연결 A · 복귀](app/host-return-1280x800-dark.png)|1280 dark|780 × 149.5|—|[통과](app/host-return-1280x800-dark.json)|
|[연결 A · 복귀](app/host-return-1280x800-light.png)|1280 light|780 × 149.5|—|[통과](app/host-return-1280x800-light.json)|
|[연결 A · 복귀](app/host-return-1440x900-dark.png)|1440 dark|780 × 149.5|—|[통과](app/host-return-1440x900-dark.json)|
|[연결 A · 복귀](app/host-return-1440x900-light.png)|1440 light|780 × 149.5|—|[통과](app/host-return-1440x900-light.json)|
|[연결 A · 복귀](app/host-return-900x640-dark.png)|900 dark|780 × 149.5|—|[통과](app/host-return-900x640-dark.json)|
|[연결 A · 복귀](app/host-return-900x640-light.png)|900 light|780 × 149.5|—|[통과](app/host-return-900x640-light.json)|
|[연결 B · 봇 초안](app/host-two-1280x800-dark.png)|1280 dark|780 × 149.5|—|[통과](app/host-two-1280x800-dark.json)|
|[연결 B · 봇 초안](app/host-two-1280x800-light.png)|1280 light|780 × 149.5|—|[통과](app/host-two-1280x800-light.json)|
|[연결 B · 봇 초안](app/host-two-1440x900-dark.png)|1440 dark|780 × 149.5|—|[통과](app/host-two-1440x900-dark.json)|
|[연결 B · 봇 초안](app/host-two-1440x900-light.png)|1440 light|780 × 149.5|—|[통과](app/host-two-1440x900-light.json)|
|[연결 B · 봇 초안](app/host-two-900x640-dark.png)|900 dark|592 × 149.5|—|[통과](app/host-two-900x640-dark.json)|
|[연결 B · 봇 초안](app/host-two-900x640-light.png)|900 light|592 × 149.5|—|[통과](app/host-two-900x640-light.json)|
|[프로젝트 선택](app/project-1280x800-dark.png)|1280 dark|780 × 108|112|[통과](app/project-1280x800-dark.json)|
|[프로젝트 선택](app/project-1280x800-light.png)|1280 light|780 × 108|112|[통과](app/project-1280x800-light.json)|
|[프로젝트 선택](app/project-1440x900-dark.png)|1440 dark|780 × 108|112|[통과](app/project-1440x900-dark.json)|
|[프로젝트 선택](app/project-1440x900-light.png)|1440 light|780 × 108|112|[통과](app/project-1440x900-light.json)|
|[프로젝트 선택](app/project-640x640-dark.png)|640 dark|592 × 108|56|[통과](app/project-640x640-dark.json)|
|[프로젝트 선택](app/project-640x640-light.png)|640 light|592 × 108|56|[통과](app/project-640x640-light.json)|
|[프로젝트 선택](app/project-900x640-dark.png)|900 dark|780 × 108|112|[통과](app/project-900x640-dark.json)|
|[프로젝트 선택](app/project-900x640-light.png)|900 light|780 × 108|112|[통과](app/project-900x640-light.json)|
|[그룹 대화](app/room-1280x800-dark.png)|1280 dark|780 × 149.5|—|[통과](app/room-1280x800-dark.json)|
|[그룹 대화](app/room-1280x800-light.png)|1280 light|780 × 149.5|—|[통과](app/room-1280x800-light.json)|
|[그룹 대화](app/room-1440x900-dark.png)|1440 dark|780 × 149.5|—|[통과](app/room-1440x900-dark.json)|
|[그룹 대화](app/room-1440x900-light.png)|1440 light|780 × 149.5|—|[통과](app/room-1440x900-light.json)|
|[그룹 대화](app/room-900x640-dark.png)|900 dark|592 × 149.5|—|[통과](app/room-900x640-dark.json)|
|[그룹 대화](app/room-900x640-light.png)|900 light|592 × 149.5|—|[통과](app/room-900x640-light.json)|
|[예시를 넣은 초안](app/starter-1280x800-dark.png)|1280 dark|780 × 108|112|[통과](app/starter-1280x800-dark.json)|
|[예시를 넣은 초안](app/starter-1280x800-light.png)|1280 light|780 × 108|112|[통과](app/starter-1280x800-light.json)|
|[예시를 넣은 초안](app/starter-1440x900-dark.png)|1440 dark|780 × 108|112|[통과](app/starter-1440x900-dark.json)|
|[예시를 넣은 초안](app/starter-1440x900-light.png)|1440 light|780 × 108|112|[통과](app/starter-1440x900-light.json)|
|[예시를 넣은 초안](app/starter-640x640-dark.png)|640 dark|592 × 108|56|[통과](app/starter-640x640-dark.json)|
|[예시를 넣은 초안](app/starter-640x640-light.png)|640 light|592 × 108|56|[통과](app/starter-640x640-light.json)|
|[예시를 넣은 초안](app/starter-900x640-dark.png)|900 dark|780 × 108|112|[통과](app/starter-900x640-dark.json)|
|[예시를 넣은 초안](app/starter-900x640-light.png)|900 light|780 × 108|112|[통과](app/starter-900x640-light.json)|
