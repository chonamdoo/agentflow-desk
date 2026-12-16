# Mac 홈 사용성 비교

**작은 창에서는 제목과 로고를 한 줄에 배치합니다.** 초안에 예시를 넣으면 제목과 안내 문구를 잠시 빼고 되돌리기를 바로 보이게 합니다. 입력창은 줄이지 않습니다.

2026-12-17 · 격리 실서버와 Mac GPUI 앱을 사용했습니다. 사람이 참여한 조사 결과는 없습니다. 자동 마우스 입력, 실제 렌더링 화면과 요소 좌표를 확인했습니다. #1589와 #1591을 합친 검증용 복사본에 두 배치를 번갈아 표시했습니다. 시안과 제품 코드는 바꾸지 않았습니다.

## 시험 결과

- 640×640에서 기존 목록을 81pt 내리면 마지막 카드가 보이지만 로고는 위로 사라집니다. 한 줄 배치에서는 같은 카드가 y=358–404pt에 들어갑니다. 표시 영역은 y=116–423pt입니다.
- 640×640의 두 테마에서 기존 배치를 스크롤한 뒤 마지막 카드를 클릭했습니다. 새 배치에서는 스크롤 없이 클릭했습니다. 두 경우 모두 프로젝트 선택 창이 열리고 초안은 비어 있었습니다.
- 새 배치에서 글 다듬기와 할 일 정리하기를 각각 클릭했습니다. 각 예시와 입력창의 문장이 일치했습니다. 두 테마에서 되돌리기를 클릭해 원래 빈 초안으로 돌아왔습니다.
- 첨부가 있는 초안을 보호하는 확인 창과 기존 시험의 보내기 전 차단도 확인했습니다. 확인 창 뒤의 비활성 목록은 카드 노출 수치에서 제외했습니다.
- [실행 결과](checks.txt) · [예시 선택 후 되돌리기](starter-640x640-dark-compact.png) · [첨부 초안 보호](confirm-640x640-light-compact.png)

## 창별 마지막 카드가 잘리는 길이

단위는 pt입니다. 실험에서는 높이 720pt 이하에 한 줄 배치를 사용했습니다. 제품에는 실제로 남은 높이를 기준으로 적용하고, 내용이 더 길어지면 스크롤을 유지하는 방향을 권합니다.

|창 크기|테마|기존|새 배치|화면 비교|
|---|---|---:|---:|---|
|640x640|light|81|0|[기존](home-640x640-light-original.png) · [스크롤 후](home-640x640-light-scroll.png) · [새 배치](home-640x640-light-compact.png)|
|640x640|dark|81|0|[기존](home-640x640-dark-original.png) · [스크롤 후](home-640x640-dark-scroll.png) · [새 배치](home-640x640-dark-compact.png)|
|640x700|light|21|0|[기존](home-640x700-light-original.png) · [스크롤 후](home-640x700-light-scroll.png) · [새 배치](home-640x700-light-compact.png)|
|640x700|dark|21|0|[기존](home-640x700-dark-original.png) · [스크롤 후](home-640x700-dark-scroll.png) · [새 배치](home-640x700-dark-compact.png)|
|640x720|light|1|0|[기존](home-640x720-light-original.png) · [스크롤 후](home-640x720-light-scroll.png) · [새 배치](home-640x720-light-compact.png)|
|640x720|dark|1|0|[기존](home-640x720-dark-original.png) · [스크롤 후](home-640x720-dark-scroll.png) · [새 배치](home-640x720-dark-compact.png)|
|640x760|light|0|0|[기존](home-640x760-light-original.png) · [스크롤 후](home-640x760-light-scroll.png) · [새 배치](home-640x760-light-compact.png)|
|640x760|dark|0|0|[기존](home-640x760-dark-original.png) · [스크롤 후](home-640x760-dark-scroll.png) · [새 배치](home-640x760-dark-compact.png)|
|900x640|light|3|0|[기존](home-900x640-light-original.png) · [스크롤 후](home-900x640-light-scroll.png) · [새 배치](home-900x640-light-compact.png)|
|900x640|dark|3|0|[기존](home-900x640-dark-original.png) · [스크롤 후](home-900x640-dark-scroll.png) · [새 배치](home-900x640-dark-compact.png)|
|1280x800|light|0|0|[기존](home-1280x800-light-original.png) · [스크롤 후](home-1280x800-light-scroll.png) · [새 배치](home-1280x800-light-compact.png)|
|1280x800|dark|0|0|[기존](home-1280x800-dark-original.png) · [스크롤 후](home-1280x800-dark-scroll.png) · [새 배치](home-1280x800-dark-compact.png)|
