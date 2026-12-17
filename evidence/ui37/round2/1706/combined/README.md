# Mac 저장 자료

GPUI f60db5d208e7b7ca576e5c7e6ec93af3f03c69b5에 #862의 110da332e58151bd38d0c25f87e95001d02edd61 설정 및 하단바 변경을 임시 결합했습니다. 이 결합본은 저장 자료에서 하단 연결 표시의 동작만 확인하는 용도입니다. #862 설정의 최종 검증은 별도로 진행했습니다. 이전 화면은 #1638 검증 자료의 저장 자료 화면입니다. 정상 연결 상태에서 하단 연결 문구를 없앤 것은 #862의 변경입니다.

격리한 실제 af-desk-server와 합성 봇으로 비표시 GPUI의 Metal 프레임을 기록했습니다. 검증용 사본에서만 화면 표시와 포커스를 끄고 앱 내부에서 봇을 선택하고 페이지를 열어 슬라이드를 넘겼습니다. 실제 OS 입력, VoiceOver, 유료 모델은 사용하지 않았습니다.

[첫 장](after-blocks-light.png) · [둘째 장](off-second-light.png) · [다크 첫 장](after-blocks-dark.png) · [다크 둘째 장](off-second-dark.png) · [만료 전](off-valid-light.png)

한 장씩 표시하고 현재 위치를 1 / 2와 2 / 2로 구분합니다. 서버가 보낸 페이지에서 제목과 본문, 표, 지표, 차트를 표시합니다. 만료 후 본문을 숨겼습니다. 읽는 중, 만료, HTTP 410, 빈 HTML 상태는 시안이 한 장에 나열한 예시를 제품에서 각각 따로 재현했습니다. 따라서 상태별 겹침의 차이에는 한 상태와 네 상태 간 구성 차이가 포함됩니다. 실제 앱에는 준비 상태와 미설치 도구 안내, 자료 목록, 이전·다음 조작이 남습니다. 막대 색과 축, 제목 위치, 예시 데이터가 시안과 다릅니다.

[실측표](metrics.csv)는 양쪽 모두 1440×900pt, 2880×1800px입니다. 화면 전체 RGB 절대차의 평균과 채널 하나라도 16을 초과해 변한 픽셀의 비율을 기록합니다. 각 after 이미지를 시안과 50% 겹치고 절대차도 계산했습니다.

| 상태 | 시안 | 변경 전 | 변경 후 | 50% 겹침 | 절대차 |
| --- | --- | --- | --- | --- | --- |
| 저장 자료 다크 | [원본](reference-blocks-dark.png) | [이전](before-blocks-dark.png) | [현재](after-blocks-dark.png) | [겹침](overlay-blocks-dark.png) | [차이](diff-blocks-dark.png) |
| 저장 자료 라이트 | [원본](reference-blocks-light.png) | [이전](before-blocks-light.png) | [현재](after-blocks-light.png) | [겹침](overlay-blocks-light.png) | [차이](diff-blocks-light.png) |
| 로딩 다크 | [원본](reference-loading-dark.png) | [이전](before-loading-dark.png) | [현재](after-loading-dark.png) | [겹침](overlay-loading-dark.png) | [차이](diff-loading-dark.png) |
| 로딩 라이트 | [원본](reference-loading-light.png) | [이전](before-loading-light.png) | [현재](after-loading-light.png) | [겹침](overlay-loading-light.png) | [차이](diff-loading-light.png) |
| 만료 다크 | [원본](reference-expired-dark.png) | [이전](before-expired-dark.png) | [현재](after-expired-dark.png) | [겹침](overlay-expired-dark.png) | [차이](diff-expired-dark.png) |
| 만료 라이트 | [원본](reference-expired-light.png) | [이전](before-expired-light.png) | [현재](after-expired-light.png) | [겹침](overlay-expired-light.png) | [차이](diff-expired-light.png) |
| 빈 자료 다크 | [원본](reference-empty-dark.png) | [이전](before-empty-dark.png) | [현재](after-empty-dark.png) | [겹침](overlay-empty-dark.png) | [차이](diff-empty-dark.png) |
| 빈 자료 라이트 | [원본](reference-empty-light.png) | [이전](before-empty-light.png) | [현재](after-empty-light.png) | [겹침](overlay-empty-light.png) | [차이](diff-empty-light.png) |
| 오류 다크 | [원본](reference-error-dark.png) | [이전](before-error-dark.png) | [현재](after-error-dark.png) | [겹침](overlay-error-dark.png) | [차이](diff-error-dark.png) |
| 오류 라이트 | [원본](reference-error-light.png) | [이전](before-error-light.png) | [현재](after-error-light.png) | [겹침](overlay-error-light.png) | [차이](diff-error-light.png) |

[글자 위치](layout.csv)는 라이트 화면에서 R < 134, G < 150인 픽셀이 5개 이상인 행을 2배 캡처에서 측정한 결과입니다. 첫 장만 표시하면서 표가 변경 전보다 31.5pt 위로 올라갔고 시안보다 71.5pt 아래에 있습니다.

빈 슬라이드의 탐색 숨김과 5장에서 3장으로 줄었을 때 마지막 장을 유지하는 동작은 선별 시험으로 확인했습니다. 표시 화면은 격리 서버의 2장짜리 자료입니다.

[만료 전](off-valid-light.png)의 유효 기간은 7초입니다. 격리된 서버에 해당 페이지를 등록한 뒤 바로 열었습니다. [만료 뒤](after-expired-light.png)에는 본문이 사라지고 만료 안내가 나옵니다. 만료 뒤 처음 서버에 요청한 [HTTP 410](after-error-light.png)과 다릅니다.
