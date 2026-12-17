# 시스템 표시줄과 앱 배경

Android API 34 · 320dpi. 상단 상태 표시줄과 하단 탐색 영역을 dumpsys window로 확인했다. 앱 창은 모든 캡처에서 statusBarColor=0, navigationBarColor=0이었다. 운영체제가 그리는 태블릿 작업 표시줄은 앱 배경과 다를 수 있다.

표의 여백은 시스템 영역과 앱의 첫 번째, 마지막 터치 영역 사이 거리다. 색상은 시스템 영역 경계 바로 위와 아래 양쪽 바깥 여백에서 10px 최빈색을 읽었다. 메뉴 밖을 눌러 닫는 전체 화면 영역은 여백 집계에서 제외했다.

|화면|시스템 상/하 dp|터치 상/하 여백 dp|상태줄 좌·우 → 앱 좌·우|앱 좌·우 → 탐색줄 좌·우|침범|
|---|---|---|---|---|---|
|[compact-dark-drawer](360-dark-drawer-app.png)|[24.0, 48.0]|[10.0, 0.0]|#161C26 #10141C → #161C26 #10141C|#161C26 #10141C → #161C26 #10141C|0|
|[compact-dark-home](360-dark-home-app.png)|[24.0, 48.0]|[7.0, 18.0]|#10141C #10141C → #10141C #10141C|#10141C #10141C → #10141C #10141C|0|
|[compact-dark-return-home](360-dark-return-home-app.png)|[24.0, 48.0]|[7.0, 18.0]|#10141C #10141C → #10141C #10141C|#10141C #10141C → #10141C #10141C|0|
|[compact-light-drawer](360-light-drawer-app.png)|[24.0, 48.0]|[10.0, 0.0]|#F6F8FB #FAFBFB → #F6F8FB #FAFBFB|#F6F8FB #FAFBFB → #F6F8FB #FAFBFB|0|
|[compact-light-home](360-light-home-app.png)|[24.0, 48.0]|[7.0, 18.0]|#FFFFFF #FFFFFF → #FFFFFF #FFFFFF|#FFFFFF #FFFFFF → #FFFFFF #FFFFFF|0|
|[compact-light-return-home](360-light-return-home-app.png)|[24.0, 48.0]|[7.0, 18.0]|#FFFFFF #FFFFFF → #FFFFFF #FFFFFF|#FFFFFF #FFFFFF → #FFFFFF #FFFFFF|0|
|[phone-dark-drawer](390-dark-drawer-app.png)|[24.0, 48.0]|[10.0, 0.0]|#161C26 #10141C → #161C26 #10141C|#161C26 #10141C → #161C26 #10141C|0|
|[phone-dark-home](390-dark-home-app.png)|[24.0, 48.0]|[13.0, 18.0]|#10141C #10141C → #10141C #10141C|#10141C #10141C → #10141C #10141C|0|
|[phone-dark-return-home](390-dark-return-home-app.png)|[24.0, 48.0]|[13.0, 18.0]|#10141C #10141C → #10141C #10141C|#10141C #10141C → #10141C #10141C|0|
|[phone-light-drawer](390-light-drawer-app.png)|[24.0, 48.0]|[10.0, 0.0]|#F6F8FB #FFFFFF → #F6F8FB #FFFFFF|#F6F8FB #FFFFFF → #F6F8FB #FFFFFF|0|
|[phone-light-home](390-light-home-app.png)|[24.0, 48.0]|[13.0, 18.0]|#FFFFFF #FFFFFF → #FFFFFF #FFFFFF|#FFFFFF #FFFFFF → #FFFFFF #FFFFFF|0|
|[phone-light-return-home](390-light-return-home-app.png)|[24.0, 48.0]|[13.0, 18.0]|#FFFFFF #FFFFFF → #FFFFFF #FFFFFF|#FFFFFF #FFFFFF → #FFFFFF #FFFFFF|0|
|[wide-dark-drawer](720-dark-drawer-app.png)|[24.0, 60.0]|[10.0, 0.0]|#161C26 #10141C → #161C26 #10141C|#161C26 #10141C → #111318 #111318|0|
|[wide-dark-home](720-dark-home-app.png)|[24.0, 60.0]|[13.0, 18.0]|#10141C #10141C → #10141C #10141C|#10141C #10141C → #111318 #111318|0|
|[wide-dark-return-home](720-dark-return-home-app.png)|[24.0, 60.0]|[13.0, 18.0]|#10141C #10141C → #10141C #10141C|#10141C #10141C → #111318 #111318|0|
|[wide-light-drawer](720-light-drawer-app.png)|[24.0, 60.0]|[10.0, 0.0]|#F6F8FB #FFFFFF → #F6F8FB #FFFFFF|#F6F8FB #FFFFFF → #F9F9FF #F9F9FF|0|
|[wide-light-home](720-light-home-app.png)|[24.0, 60.0]|[13.0, 18.0]|#FFFFFF #FFFFFF → #FFFFFF #FFFFFF|#FFFFFF #FFFFFF → #F9F9FF #F9F9FF|0|
|[wide-light-return-home](720-light-return-home-app.png)|[24.0, 60.0]|[13.0, 18.0]|#FFFFFF #FFFFFF → #FFFFFF #FFFFFF|#FFFFFF #FFFFFF → #F9F9FF #F9F9FF|0|
