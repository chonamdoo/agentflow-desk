# Mac 코드 리뷰 평가 실측

격리 통합본 · 홈 f00fd267f3e20208620a34ba399ca2dcfcf06fba + 평가 90ccf594f133694928e07975cd3d6a059e203012 + review_outcomes.rs Git blob 161546b225ac26b412f970aa127f1ed512b870aa.

공통 여백과 줄 높이를 조정했습니다. 편집 탭은 139×42pt에서 137×42pt가 됐습니다. 후보 높이는 1440·1280·900pt 폭에서 78.5pt에서 76pt로 줄었습니다. 1280pt 시안보다 2pt 높습니다. 640pt에서는 줄바꿈에 따라 107pt에서 104pt로 줄었습니다.

실제 GPUI 창을 격리 서버에 연결했습니다. 새 Git 프로젝트에 변경과 수정 커밋을 만들고 outer-loop daily로 관찰 중 2건과 미판정 후보 1건을 생성했습니다. 평가 목록에서 후보를 클릭해 상세로 이동한 뒤 목록과 평가로 돌아왔습니다. 원본 Metal 프레임은 2배율이며 경계 수치는 pt입니다.

총 216개 평가 요소의 가로 경계와 상호 겹침을 확인했습니다.

탐색은 제품의 기존 설정 구조를 유지합니다. 시안의 예시 추이, 코드와 설명은 API에 없어 생성하지 않았습니다. 설정 영역의 너비가 시안과 다르며, 좁은 화면은 세로 스크롤합니다. 아래 수치는 최초 위치에서 본 화면입니다.

|화면|테마|크기|요소|실측 폭×높이(pt)|검증|
|---|---|---|---|---|---|
|mac-outcomes|dark|1440×900|evaluation-refresh|26×26|[화면](mac-outcomes-1440x900-dark.png) · [좌표](mac-outcomes-1440x900-dark.json) · [시안](design-overview-1440-dark.png)|
|mac-outcomes|dark|1440×900|evaluation-tab-2|137×42||
|mac-outcomes|dark|1440×900|evaluation-stat-0|242.5×110||
|mac-outcomes|dark|1440×900|evaluation-candidate-0|758×76||
|mac-outcomes|light|1440×900|evaluation-refresh|26×26|[화면](mac-outcomes-1440x900-light.png) · [좌표](mac-outcomes-1440x900-light.json) · [시안](design-overview-1440-light.png)|
|mac-outcomes|light|1440×900|evaluation-tab-2|137×42||
|mac-outcomes|light|1440×900|evaluation-stat-0|242.5×110||
|mac-outcomes|light|1440×900|evaluation-candidate-0|758×76||
|mac-outcomes|dark|1280×800|evaluation-refresh|26×26|[화면](mac-outcomes-1280x800-dark.png) · [좌표](mac-outcomes-1280x800-dark.json) · [시안](design-overview-1280-dark.png)|
|mac-outcomes|dark|1280×800|evaluation-tab-2|137×42||
|mac-outcomes|dark|1280×800|evaluation-stat-0|226.5×110||
|mac-outcomes|dark|1280×800|evaluation-candidate-0|710×76||
|mac-outcomes|light|1280×800|evaluation-refresh|26×26|[화면](mac-outcomes-1280x800-light.png) · [좌표](mac-outcomes-1280x800-light.json) · [시안](design-overview-1280-light.png)|
|mac-outcomes|light|1280×800|evaluation-tab-2|137×42||
|mac-outcomes|light|1280×800|evaluation-stat-0|226.5×110||
|mac-outcomes|light|1280×800|evaluation-candidate-0|710×76||
|mac-outcomes|dark|900×640|evaluation-refresh|26×26|[화면](mac-outcomes-900x640-dark.png) · [좌표](mac-outcomes-900x640-dark.json)|
|mac-outcomes|dark|900×640|evaluation-tab-2|137×42||
|mac-outcomes|dark|900×640|evaluation-stat-0|186.5×110||
|mac-outcomes|dark|900×640|evaluation-candidate-0|590×76||
|mac-outcomes|light|900×640|evaluation-refresh|26×26|[화면](mac-outcomes-900x640-light.png) · [좌표](mac-outcomes-900x640-light.json)|
|mac-outcomes|light|900×640|evaluation-tab-2|137×42||
|mac-outcomes|light|900×640|evaluation-stat-0|186.5×110||
|mac-outcomes|light|900×640|evaluation-candidate-0|590×76||
|mac-outcomes|dark|640×640|evaluation-refresh|26×26|[화면](mac-outcomes-640x640-dark.png) · [좌표](mac-outcomes-640x640-dark.json)|
|mac-outcomes|dark|640×640|evaluation-tab-2|137×42||
|mac-outcomes|dark|640×640|evaluation-stat-0|332×110||
|mac-outcomes|dark|640×640|evaluation-candidate-0|330×104||
|mac-outcomes|light|640×640|evaluation-refresh|26×26|[화면](mac-outcomes-640x640-light.png) · [좌표](mac-outcomes-640x640-light.json)|
|mac-outcomes|light|640×640|evaluation-tab-2|137×42||
|mac-outcomes|light|640×640|evaluation-stat-0|332×110||
|mac-outcomes|light|640×640|evaluation-candidate-0|330×104||
|mac-detail|dark|1440×900|evaluation-commit-0|372×116|[화면](mac-detail-1440x900-dark.png) · [좌표](mac-detail-1440x900-dark.json) · [시안](design-detail-1440-dark.png)|
|mac-detail|dark|1440×900|true_defect|349×46||
|mac-detail|dark|1440×900|evaluation-save|80×40||
|mac-detail|light|1440×900|evaluation-commit-0|372×116|[화면](mac-detail-1440x900-light.png) · [좌표](mac-detail-1440x900-light.json) · [시안](design-detail-1440-light.png)|
|mac-detail|light|1440×900|true_defect|349×46||
|mac-detail|light|1440×900|evaluation-save|80×40||
|mac-detail|dark|1280×800|evaluation-commit-0|348×116|[화면](mac-detail-1280x800-dark.png) · [좌표](mac-detail-1280x800-dark.json) · [시안](design-detail-1280-dark.png)|
|mac-detail|dark|1280×800|true_defect|325×46||
|mac-detail|dark|1280×800|evaluation-save|80×40||
|mac-detail|light|1280×800|evaluation-commit-0|348×116|[화면](mac-detail-1280x800-light.png) · [좌표](mac-detail-1280x800-light.json) · [시안](design-detail-1280-light.png)|
|mac-detail|light|1280×800|true_defect|325×46||
|mac-detail|light|1280×800|evaluation-save|80×40||
|mac-detail|dark|900×640|evaluation-commit-0|288×135.5|[화면](mac-detail-900x640-dark.png) · [좌표](mac-detail-900x640-dark.json)|
|mac-detail|dark|900×640|true_defect|265×46||
|mac-detail|dark|900×640|evaluation-save|80×40||
|mac-detail|light|900×640|evaluation-commit-0|288×135.5|[화면](mac-detail-900x640-light.png) · [좌표](mac-detail-900x640-light.json)|
|mac-detail|light|900×640|true_defect|265×46||
|mac-detail|light|900×640|evaluation-save|80×40||
|mac-detail|dark|640×640|evaluation-commit-0|332×135.5|[화면](mac-detail-640x640-dark.png) · [좌표](mac-detail-640x640-dark.json)|
|mac-detail|dark|640×640|true_defect|286×46||
|mac-detail|dark|640×640|evaluation-save|80×40||
|mac-detail|light|640×640|evaluation-commit-0|332×135.5|[화면](mac-detail-640x640-light.png) · [좌표](mac-detail-640x640-light.json)|
|mac-detail|light|640×640|true_defect|286×46||
|mac-detail|light|640×640|evaluation-save|80×40||

## 동일 창의 시안과 실측 차이

[이미지 겹쳐 보기](comparison.html)에서 슬라이더로 시안과 앱을 비교할 수 있습니다. 좌표 이동이나 영역 가리기는 적용하지 않았습니다. 폭과 높이 수치는 pt 단위로 읽습니다. 시안의 1 CSS px을 1pt로 놓았습니다. 차이는 제품에서 시안을 뺀 값입니다.

|화면|창|테마|항목|시안 x,y,w,h|제품 x,y,w,h|차이 x,y,w,h|
|---|---|---|---|---|---|---|
|outcomes|1440×900|dark|evaluation-stat-0|310, 249, 343, 110|600, 280, 242.5, 110|290, 31, -100.5, 0|
|outcomes|1440×900|dark|evaluation-stat-1|669, 249, 343, 110|858.5, 280, 243, 110|189.5, 31, -100, 0|
|outcomes|1440×900|dark|evaluation-stat-2|1028, 249, 343, 110|1117.5, 280, 242.5, 110|89.5, 31, -100.5, 0|
|outcomes|1440×900|dark|evaluation-tab-2|1235, 152, 137, 42|1223, 136, 137, 42|-12, -16, 0, 0|
|outcomes|1440×900|dark|evaluation-candidate-0|311, 435, 1060, 76|601, 448, 758, 76|290, 13, -302, 0|
|detail|1440×900|dark|true_defect|333, 650, 500, 46|623, 583.5, 349, 46|290, -66.5, -151, 0|
|detail|1440×900|dark|false_positive|849, 650, 500, 46|988, 583.5, 349, 46|139, -66.5, -151, 0|
|detail|1440×900|dark|non_reviewable_escape|333, 712, 500, 46|623, 645.5, 349, 46|290, -66.5, -151, 0|
|detail|1440×900|dark|unclear|849, 712, 500, 46|988, 645.5, 349, 46|139, -66.5, -151, 0|
|detail|1440×900|dark|evaluation-save|333, 772, 80, 40|623, 707.5, 80, 40|290, -64.5, 0, 0|
|outcomes|1440×900|light|evaluation-stat-0|310, 249, 343, 110|600, 280, 242.5, 110|290, 31, -100.5, 0|
|outcomes|1440×900|light|evaluation-stat-1|669, 249, 343, 110|858.5, 280, 243, 110|189.5, 31, -100, 0|
|outcomes|1440×900|light|evaluation-stat-2|1028, 249, 343, 110|1117.5, 280, 242.5, 110|89.5, 31, -100.5, 0|
|outcomes|1440×900|light|evaluation-tab-2|1235, 152, 137, 42|1223, 136, 137, 42|-12, -16, 0, 0|
|outcomes|1440×900|light|evaluation-candidate-0|311, 435, 1060, 76|601, 448, 758, 76|290, 13, -302, 0|
|detail|1440×900|light|true_defect|333, 650, 500, 46|623, 583.5, 349, 46|290, -66.5, -151, 0|
|detail|1440×900|light|false_positive|849, 650, 500, 46|988, 583.5, 349, 46|139, -66.5, -151, 0|
|detail|1440×900|light|non_reviewable_escape|333, 712, 500, 46|623, 645.5, 349, 46|290, -66.5, -151, 0|
|detail|1440×900|light|unclear|849, 712, 500, 46|988, 645.5, 349, 46|139, -66.5, -151, 0|
|detail|1440×900|light|evaluation-save|333, 772, 80, 40|623, 707.5, 80, 40|290, -64.5, 0, 0|
|outcomes|1280×800|dark|evaluation-stat-0|303, 249, 294, 108|544, 280, 226.5, 110|241, 31, -67.5, 2|
|outcomes|1280×800|dark|evaluation-stat-1|613, 249, 294, 108|786.5, 280, 227, 110|173.5, 31, -67, 2|
|outcomes|1280×800|dark|evaluation-stat-2|924, 249, 294, 108|1029.5, 280, 226.5, 110|105.5, 31, -67.5, 2|
|outcomes|1280×800|dark|evaluation-tab-2|1081, 152, 137, 42|1119, 136, 137, 42|38, -16, 0, 0|
|outcomes|1280×800|dark|evaluation-candidate-0|304, 433, 913, 74|545, 448, 710, 76|241, 15, -203, 2|
|detail|1280×800|dark|true_defect|326, 650, 426, 46|567, 603, 325, 46|241, -47, -101, 0|
|detail|1280×800|dark|false_positive|769, 650, 426, 46|908, 603, 325, 46|139, -47, -101, 0|
|detail|1280×800|dark|non_reviewable_escape|326, 712, 426, 46|567, 665, 325, 46|241, -47, -101, 0|
|detail|1280×800|dark|unclear|769, 712, 426, 46|908, 665, 325, 46|139, -47, -101, 0|
|detail|1280×800|dark|evaluation-save|326, 772, 80, 40|567, 727, 80, 40|241, -45, 0, 0|
|outcomes|1280×800|light|evaluation-stat-0|303, 249, 294, 108|544, 280, 226.5, 110|241, 31, -67.5, 2|
|outcomes|1280×800|light|evaluation-stat-1|613, 249, 294, 108|786.5, 280, 227, 110|173.5, 31, -67, 2|
|outcomes|1280×800|light|evaluation-stat-2|924, 249, 294, 108|1029.5, 280, 226.5, 110|105.5, 31, -67.5, 2|
|outcomes|1280×800|light|evaluation-tab-2|1081, 152, 137, 42|1119, 136, 137, 42|38, -16, 0, 0|
|outcomes|1280×800|light|evaluation-candidate-0|304, 433, 913, 74|545, 448, 710, 76|241, 15, -203, 2|
|detail|1280×800|light|true_defect|326, 650, 426, 46|567, 603, 325, 46|241, -47, -101, 0|
|detail|1280×800|light|false_positive|769, 650, 426, 46|908, 603, 325, 46|139, -47, -101, 0|
|detail|1280×800|light|non_reviewable_escape|326, 712, 426, 46|567, 665, 325, 46|241, -47, -101, 0|
|detail|1280×800|light|unclear|769, 712, 426, 46|908, 665, 325, 46|139, -47, -101, 0|
|detail|1280×800|light|evaluation-save|326, 772, 80, 40|567, 727, 80, 40|241, -45, 0, 0|
