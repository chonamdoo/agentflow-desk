# 시스템 표시줄과 앱 배경

Android API 34 · 320dpi. 상단 상태 표시줄과 하단 탐색 영역을 dumpsys window로 확인했다. 앱 창은 모든 캡처에서 statusBarColor=0, navigationBarColor=0이었다. 운영체제가 그리는 태블릿 작업 표시줄은 앱 배경과 다를 수 있다.

표의 여백은 시스템 영역과 앱의 첫 번째, 마지막 터치 영역 사이 거리다. 색상은 시스템 영역 경계 바로 위와 아래 양쪽 바깥 여백에서 10px 최빈색을 읽었다. 메뉴 밖을 눌러 닫는 전체 화면 영역은 여백 집계에서 제외했다.

|화면|시스템 상/하 dp|터치 상/하 여백 dp|상태줄 좌·우 → 앱 좌·우|앱 좌·우 → 탐색줄 좌·우|침범|
|---|---|---|---|---|---|
|[compact-dark-drawer](app/compact-dark-drawer.png)|[24.0, 48.0]|[0.0, 0.0]|#161C26 #020305 → #161C26 #020305|#161C26 #020305 → #161C26 #020305|0|
|[compact-dark-home](app/compact-dark-home.png)|[24.0, 48.0]|[8.0, 18.0]|#07090F #07090F → #07090F #07090F|#07090F #07090F → #07090F #07090F|0|
|[compact-dark-return-home](app/compact-dark-return-home.png)|[24.0, 48.0]|[8.0, 18.0]|#07090F #07090F → #07090F #07090F|#07090F #07090F → #07090F #07090F|0|
|[compact-light-drawer](app/compact-light-drawer.png)|[24.0, 48.0]|[0.0, 0.0]|#F6F8FB #D1D2D5 → #F6F8FB #D1D2D5|#F6F8FB #D1D2D5 → #F6F8FB #D1D2D5|0|
|[compact-light-home](app/compact-light-home.png)|[24.0, 48.0]|[8.0, 18.0]|#F6F7FA #F6F7FA → #F6F7FA #F6F7FA|#F6F7FA #F6F7FA → #F6F7FA #F6F7FA|0|
|[compact-light-return-home](app/compact-light-return-home.png)|[24.0, 48.0]|[8.0, 18.0]|#F6F7FA #F6F7FA → #F6F7FA #F6F7FA|#F6F7FA #F6F7FA → #F6F7FA #F6F7FA|0|
|[wide-dark-drawer](app/wide-dark-drawer.png)|[24.0, 60.0]|[0.0, 0.0]|#161C26 #020305 → #161C26 #020305|#161C26 #020305 → #111318 #111318|0|
|[wide-dark-home](app/wide-dark-home.png)|[24.0, 60.0]|[4.0, 16.0]|#07090F #07090F → #07090F #07090F|#07090F #07090F → #111318 #111318|0|
|[wide-dark-return-home](app/wide-dark-return-home.png)|[24.0, 60.0]|[4.0, 16.0]|#07090F #07090F → #07090F #07090F|#07090F #07090F → #111318 #111318|0|
|[wide-light-drawer](app/wide-light-drawer.png)|[24.0, 60.0]|[0.0, 0.0]|#F6F8FB #D1D2D5 → #F6F8FB #D1D2D5|#F6F8FB #D1D2D5 → #F9F9FF #F9F9FF|0|
|[wide-light-home](app/wide-light-home.png)|[24.0, 60.0]|[4.0, 16.0]|#F6F7FA #F6F7FA → #F6F7FA #F6F7FA|#F6F7FA #F6F7FA → #F9F9FF #F9F9FF|0|
|[wide-light-return-home](app/wide-light-return-home.png)|[24.0, 60.0]|[4.0, 16.0]|#F6F7FA #F6F7FA → #F6F7FA #F6F7FA|#F6F7FA #F6F7FA → #F9F9FF #F9F9FF|0|
