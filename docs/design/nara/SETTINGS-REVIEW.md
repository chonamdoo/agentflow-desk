# Nara 화면과 제품 코드 대조

2026-12-29 · 초기 코드 조사 `1aeb9e541a` · [최신 지시 목록](REQUESTS.md) · [설계 이슈 #4272](https://github.com/chonamdoo/agentflow-desk/issues/4272)

[동작 시안](Nara-설정-비교.html)과 [기능별 점검표](Nara-피처맵.html)에서 검토할 수 있다. [승인 기록](https://github.com/chonamdoo/agentflow-desk/issues/4272#issuecomment-8175943463)에 따라 `3b1e50b7a6`을 구현 기준으로 삼는다. 하단 탭은 [후속 요청 #4306](https://github.com/chonamdoo/agentflow-desk/issues/4306)을 우선한다. 홈 기능은 제외한다. [피처맵](../../qa/desk-feature-map.md)의 이전 식별자는 제품을 추적할 때만 쓴다.

## 시안을 읽는 방법

- 최신 화면 786종과 세부 동작 471종, 보완 전용 화면 476종은 각각 다크와 라이트를 지원한다. 화면과 크기를 고를 수 있다. 계정, 로그인, 코드, 네트워크, 작업 결과는 예시다. 실제 계정 정보는 입력하지 않는다.
- 피처맵 557행 중 518행에 관련 시안을 연결했다. 504행은 시안 동작 확인이고 14행은 일부 확인이다. 세부 동작 471행(시안 동작 확인 465행, 일부 확인 6행) 외 나머지 연결 행은 47행이다(시안 동작 확인 39행, 일부 확인 8행). 11행은 권한·기능에 따른 노출 제한, 10행은 서버 검증, 8행은 정책, 10행은 제외 대상이다. 같은 화면이 여러 행에 해당할 수 있다. 각 행에서 설명한 동작 전체가 구현됐다는 뜻은 아니다.
- 각 행에서 **동작 열기**를 누르면 최신 화면으로 바로 이동한다. 시안 동작 확인은 해당 행에 적은 예시와 결과에 한한다. 서버 저장, 권한과 실제 기기에서의 동작은 제품 확인이 필요하다.
- 설정의 기본안은 중앙 오버레이다. 전체 화면과 나란히 비교할 수 있다. 좁은 창은 목록과 상세로 나누고 복귀 위치를 유지한다.
- iPhone·Android·모바일 웹은 같은 하단 탭을 사용한다. 하단 탭은 말풍선·방패·폴더 아이콘만 표시한다. 표시 글자를 빼고 접근성 이름(대화·확인·프로젝트)과 선택 상태를 유지한다. 선택한 탭은 다크에서 짙은 회색 바탕에 흰 아이콘, 라이트에서 흰 바탕에 짙은 아이콘이다. 나머지 아이콘은 회색이다. 제목 아래에 설명을 붙이지 않는다. 서랍에서 여는 상세는 전체 화면이다. 탭을 가리고 뒤로 가면 초안과 이전 위치를 복원한다. 안전 영역, 키보드, 44pt와 48dp의 터치 영역, 시스템 뒤로 가기는 플랫폼에 맞춘다. [Apple 디자인](https://developer.apple.com/kr/design/)과 [Android 접근성](https://developer.android.com/guide/topics/ui/accessibility/apps)을 참고한다.
- 연결 전에는 기기 연결로 안내한다. 끊기면 현재 화면 한 곳에서만 상태와 재시도를 제공한다. 캐시와 초안은 허용된 범위에서 유지한다. 재접속으로 초안을 보내지 않는다.
- 대화 목록은 상태 수와 별도 진행 목록을 두지 않는다. 선택한 대화의 상태와 결과는 스레드에서 본다. 넓은 창에서는 오른쪽 스레드가 기본으로 열린다. 상단 스레드 버튼으로만 숨기고 다시 표시한다. 상단 더보기와 스레드 닫기 버튼은 없다. 봇과 일정은 해당 설정에서 관리한다. 목록과 스레드에 전체·개별 중지 동작을 추가하지 않는다.

## 대화 입력과 확인 목록

[Mac 첨부](Nara-설정-비교.html?platform=mac&layout=b&screen=attach) · [웹 말하기](Nara-설정-비교.html?platform=web&layout=b&screen=listen) · [iPhone에서 확인](Nara-설정-비교.html?platform=phone&layout=b&screen=inbox) · [Android에서 확인](Nara-설정-비교.html?platform=phone&layout=a&screen=inbox) · [모바일 웹에서 확인](Nara-설정-비교.html?platform=phone&device=web&layout=b&screen=inbox)

| 진입 | 확인한 결과 |
| --- | --- |
| 대화 → 첨부 | 실행 파일을 거절해도 초안은 남는다. 예시 파일을 고르면 이름이 표시된다. 첨부를 제거하거나 메시지와 함께 보낼 수 있다. |
| 대화 → 말하기 | 권한 거부 뒤 다시 시도할 수 있다. 허용하면 [녹음 중](Nara-설정-비교.html?platform=phone&device=web&layout=b&screen=listen&recording=1&size=390x844)에 경과 시간과 예시 파형이 보인다. 취소하면 초안은 그대로다. 녹음 완료 후 받아쓴 내용을 고치고 취소하면 원문이 남는다. 초안에 추가하면 원문 뒤에 붙고 자동 전송되지 않는다. |
| 확인 → 요청 상세 | 목록 복귀 시 건수를 유지한다. 승인·거절하면 해당 항목만 사라진다. 마지막 요청을 처리하면 빈 목록이 나타난다. |
| 연결 끊김 | 선택, 초안 반영, 승인과 거절은 잠긴다. 안내는 한 곳에 표시한다. |

피처맵 76–79행과 132–135행의 관련 화면에서 열 수 있다. 시안은 예시 데이터를 사용한다. 실제 파일 접근, 마이크 사용과 서버 권한 변경은 하지 않는다. 제품 확인은 #4287에서 관리한다.

## 봇 캐릭터와 동작 확인

[봇 만들기](Nara-설정-비교.html?screen=newbot) · [웹 캐릭터 선택](Nara-설정-비교.html?platform=web&screen=botCharacter) · [휴대폰 목록](Nara-설정-비교.html?platform=phone&screen=botLibrary) · [검토 중 연결 끊김](Nara-설정-비교.html?screen=dropBot)

1. [공용 프로필](../../../design/ui/agentflow/assets/profiles/names.json)의 순서대로 16가지 캐릭터를 표시한다. 두 테마의 SVG는 원본을 포함한다. 한결, 보리, 하루에 지정한 고양이, 곰, 토끼는 예시다.
2. 캐릭터와 이름은 봇을 식별한다. 대화에서는 26px, 왼쪽 목록에서는 32px, 휴대폰의 내 봇에서는 40px, 검토에서는 52px로 표시한다. 선택은 테두리로 구분한다. 새 봇 버튼은 목록 제목 옆에 둔다.
3. 템플릿이나 직접 작성, 내 봇 복제, 예시 가져오기로 시작한다. 실행 기기, 계정, 모델과 권한을 검토한 뒤 만든다. 휴대폰은 내 봇과 템플릿의 상세만 제공한다.
4. `node docs/design/nara/check-bot-profiles.mjs`로 기존 SVG와의 일치, 만들기와 변경·취소, 대화와 목록, 모바일 상세의 캐릭터 일치를 확인한다. 파일 열기와 계정, 생성, 가져오기는 예시다. 시안의 선택은 새로고침 전까지만 유지된다.
5. [#4310](https://github.com/chonamdoo/agentflow-desk/issues/4310)에서 시안 동작을, [#4287](https://github.com/chonamdoo/agentflow-desk/issues/4287)에서 제품의 저장과 복구, 실제 화면 비교를 기록한다. 화면 링크만 있는 행은 동작 확인 전이다. 피처맵의 각 행에 점검 이슈를 표시한다.

## 코드 대조 결과

| 영역 | 확인한 경로와 차이 | 다음 검증 |
|---|---|---|
| 스레드 | `app/apps/web/src/components/workbench/right-panel.tsx:368`, `experiments/desk-gpui/crates/desk-gpui/src/overview_rail.rs:1254`, `mobile/android/app/src/main/kotlin/com/agentflow/mobile/ui/AgentFlowAppShell.kt:980`, `mobile/ios/Packages/AgentFlowKit/Sources/AgentFlowFeatures/OverviewPanelView.swift:473`에 개요가 있다. | 실행 컴퓨터, 실행 서버, 진행, 결과, 할 일, 변경 파일, 이슈·PR, 실행 화면을 대화별로 확인한다. 기존 기능을 재사용한다. |
| 로그인 | 웹 `app/apps/web/src/components/settings/add-account-dialog.tsx:129`의 생성과 계정 로그인은 분리돼 있다. Mac `experiments/desk-gpui/crates/desk-gpui/src/remote_login_modal.rs:320`도 인증을 확인한다. | 별칭만으로 연결 상태가 되지 않는다. 대기, 실패, 취소, 만료, 중복과 계정별 로그아웃을 검증한다. |
| 계정 | `server-rs/crates/af-desk-server/src/providers/codex.rs:315`, `server-rs/crates/af-desk-server/src/providers/claude.rs:1207`, `server-rs/crates/af-desk-server/src/agy_account.rs:27`, `server-rs/crates/af-desk-server/src/providers/grok.rs:96`의 지원 범위가 다르다. Codex와 달리 Claude는 계정별 한도 출처가 꺼져 있다. Antigravity 로그인과 계정 격리는 별개다. Grok의 실행 폴더 지정만으로 다중 로그인을 보장할 수 없다. | 앞으로 추가하는 프로바이더도 1개 이상 여러 계정을 지원한다. 프로바이더와 계정 ID로 인증, 실행 폴더, 한도, 토큰을 구분한다. 실측하지 못한 계정에는 미확인으로 표시한다. |
| 사용량 | `experiments/desk-gpui/crates/desk-gpui/src/usage_overlay.rs:1284`, `app/apps/web/src/components/usage/daily-chart.tsx:27`, `mobile/android/app/src/main/kotlin/com/agentflow/mobile/ui/components/NaraUsageSheet.kt:1226`(`asFullScreen = true`, `nara-usage-screen`), `mobile/ios/Packages/AgentFlowKit/Sources/AgentFlowFeatures/NaraUsageSheetView.swift:1193`(`fullScreenCover`, `ios-id:nara-usage-sheet`)의 기존 표시 경로를 확인했다. | 한도·토큰·비용에서 프로바이더별과 계정별 조회를 제공한다. 미귀속 수치는 임의 분배하지 않는다. 공유 한도를 중복 합산하지 않는다. |
| 같은 서버 이어보기 | `app/apps/web/src/lib/api/realtime-socket.ts:264`의 fromSeq와 `mobile/ios/Packages/AgentFlowKit/Sources/AgentFlowAGUI/AgUiStreamClient.swift:197`의 Last-Event-ID로 이어 읽는 경로가 있다. | 같은 서버와 프로젝트, 같은 세션의 권한을 확인한다. 별도 서버로 이력을 복제하는 동작은 [미확인]이다. |
| 클라우드와 여러 실행 기기 | `experiments/desk-gpui/crates/desk-gpui/src/host_onboarding_modal.rs:259`의 호스트 등록과 `server-rs/crates/af-desk-server/src/orchestration/pm_runtime.rs:2737`의 작업 시작을 대조했다. 중계·승인 계획·작업 임대 계약은 있다. 여러 기기에 배정해 결과를 모으는 운영 경로는 찾지 못했다. | 원래 대화가 있는 서버를 기준으로 작업별 기기를 선택한다. 승인한 코드와 검사 범위만 보낸다. 기기별 상태와 늦은 결과를 구분한다. 전체 완료는 원본의 `run.done`으로만 확정한다. |
| 차단 조건 | `design/SPEC/CONTRACTS.md:2552`의 원격 기본 비활성, `server-rs/crates/af-desk-server/src/file_viewer.rs:2562`의 로컬 소유자 제한은 유지한다. | 기본 비활성과 접근 제한은 결함으로 집계하지 않았다. 승인된 정책 안에서만 연결한다. |

## 대화에서 실행 화면 보기

- [같이 보기](Nara-설정-비교.html?platform=mac&layout=b&screen=mirrorThread)에서는 대화와 오른쪽 스레드 사이에 미러를 붙인다. 경계를 끌거나 방향키로 미러 폭을 조절한다. 공간이 부족하면 왼쪽 메뉴부터 접는다.
- [스레드 숨김](Nara-설정-비교.html?platform=mac&layout=b&screen=mirrorHidden)과 [할 일](Nara-설정-비교.html?platform=web&layout=b&screen=mirrorTodo)에서 같은 스레드 버튼으로 상세 위치를 복원한다. X는 미러만 닫는다. 초안은 유지한다.
- [휴대폰](Nara-설정-비교.html?platform=phone&layout=a&screen=mirrorChat)은 입력창 위 기기 버튼과 스레드에서 같은 전체 화면을 연다. X와 뒤로 가기는 이전 위치로 돌아간다. 전원 종료는 지원하는 기기에서 별도 확인을 거친다.
- 제품 검증은 웹 #4344, Android 가상 기기 부팅 #4345, Mac #4346, iPhone #4350, Android #4351로 나눈다.

## 최신 대화와 예약 시안

소유자가 2026-12-29에 `ca11ad1622`의 미러 도구 모음, 읽기 전용 HTML 결과와 압축·스크롤 표시를 승인했다. #4377–#4379의 제품 검증은 별도다.

- [질문 바로가기](Nara-설정-비교.html?screen=jump&platform=mac)에서 질문과 답변을 미리 보고 북마크만 찾는다. 선택과 복귀 뒤 작성 중인 글을 대조한다. #4275
- [새 일정](Nara-설정-비교.html?screen=scheduleNew&platform=phone&layout=b)에서 담당 봇과 할 일, 반복, 시간대와 다음 3회를 확인한다. 저장한 일정은 처음에 일시정지다. 상세에서 켜고 다른 일정이 유지되는지 본다. #4288, #4374, #4375, #4376
- [미러 도구](Nara-설정-비교.html?screen=mirrorAndroid&platform=mac)는 아래 한 줄에 모았다. [기기 선택](Nara-설정-비교.html?screen=mirrorTargets&platform=phone&layout=b)과 더보기의 전원 종료를 구분한다. iOS 시험용 앱과 Android Compose의 첫 기기 선택 화면은 카드 구성이 다르다. 제품 일치 판정은 보류한다. #4377
- [HTML 예시](Nara-설정-비교.html?screen=rendered&platform=web)에서 미리 보기, 원문, 확대와 복귀를 확인한다. 고정된 자료를 사용한다. 사용자 HTML의 안전한 변환, 권한과 만료는 제품 검증 범위다. #4378
- [압축 중](Nara-설정-비교.html?screen=packing&platform=mac), [실패](Nara-설정-비교.html?screen=packingError&platform=mac), [완료](Nara-설정-비교.html?screen=packed&platform=mac), [새 메시지](Nara-설정-비교.html?screen=reading&platform=phone&layout=a)를 구분한다. 압축 상태는 예시 이벤트로 전환한다. 제품은 해당 세션의 실제 응답을 사용한다. #4379

### 휴대폰에서 대화를 읽는 위치와 실행 중인 작업

- [모바일 웹에서 이전 질문 읽기](Nara-설정-비교.html?platform=phone&device=web&layout=b&screen=reading) · [iPhone](Nara-설정-비교.html?platform=phone&layout=b&screen=reading) · [Android](Nara-설정-비교.html?platform=phone&layout=a&screen=reading)
- 제목 아래 왼쪽의 ‘바로가기 1 / 2’는 전체 질문 2개 중 현재 질문이 첫 번째라는 뜻이다. 누르면 질문 목록이 열린다. 질문을 선택한 뒤 원래 읽던 위치로 돌아갈 수 있다. #4275
- 입력창 위의 기기 아이콘은 열린 화면 수다. 사람 아이콘의 1 / 2는 에이전트 2개 중 실행 중인 수가 1개라는 뜻이다. 각 버튼은 기기 목록과 작업 목록을 연다. 위로 스크롤하면 묶음이 왼쪽으로 이동하고 오른쪽에 ↓가 나타난다. 누르면 끝으로 돌아가며 묶음이 가운데로 복귀한다. 동작 줄이기를 켜면 즉시 이동한다. #4379
- 실제 웹에서 Rust 서버와 시험용 기기·작업 응답으로 320, 390, 430px를 확인했다. 390px에서 묶음 중심이 195px에서 169px로 이동하고 복귀했다. ↓는 44px, 간격은 8px였다. 모바일 앱은 iOS 시험 3건, Android 시험 4건이 통과했다. 두 앱에서 연결한 기기와 작업이 함께 있을 때의 화면 비교는 남아 있다.

## 질문 카드 안에서 답하기

[#4397](https://github.com/chonamdoo/agentflow-desk/issues/4397) · 피처맵 58·783·916행. 단일 선택, 복수 선택, 기타 답변을 최신 대화에 연결했다. 소유자가 `62365bc62a`의 제품 구현을 승인하고 ‘기타 답변’을 입력칸 안의 힌트로 요청했다.

[Mac](Nara-설정-비교.html?platform=mac&layout=b&screen=answerOne) · [웹](Nara-설정-비교.html?platform=web&layout=b&screen=answerMany) · [모바일 웹](Nara-설정-비교.html?platform=phone&device=web&layout=b&screen=answerMany) · [iPhone](Nara-설정-비교.html?platform=phone&layout=b&screen=answerWrite) · [Android](Nara-설정-비교.html?platform=phone&layout=a&screen=answerOne)

- 머리줄에는 질문 번호, 선택 방법, 접기만 둔다. 카드 안에서 선택지를 고르거나 ‘기타 답변’에 직접 쓴다. 빈 입력칸 안에만 힌트를 둔다. [여러 줄 답변](Nara-설정-비교.html?platform=phone&device=web&layout=b&screen=answerLong)은 높이 상한에서 내부 스크롤로 전환한다. 이동 버튼과 메시지 초안을 유지한다. ‘이전’과 ‘다음’으로 답을 보존하며 이동한다. 마지막 ‘답변 보내기’로만 답변을 전송한다.
- [한 문항](Nara-설정-비교.html?platform=web&screen=answerSolo)은 ‘답변 보내기’를 눌러야만 전송한다. [긴 선택지](Nara-설정-비교.html?platform=mac&screen=answerChoices)와 입력칸은 따로 스크롤한다. [전송 완료](Nara-설정-비교.html?platform=web&screen=answerDone)와 [답변 전 종료](Nara-설정-비교.html?platform=web&screen=answerClosed)를 구분한다. 두 경우 모두 답변 버튼을 제거한다.
- 접은 질문은 바로가기에서 ‘답변 대기’인 항목을 선택해 다시 펼칠 수 있다. 카드 아래에 일반 입력창을 항상 둔다. 일반 입력창으로 추가 질문을 전송해도 선택과 직접 입력을 보존한다. 답변을 보내도 일반 메시지 초안은 남는다. 시안에서 전송 순서를 확인하고, 제품에서 즉시 응답과 미지원 안내를 따로 확인한다. 전송 결과가 불확실할 때는 783행의 ‘먼저 확인하기’를 따른다.
- [모바일 조작 크기 #4406](Nara-설정-비교.html?platform=phone&device=web&layout=b&screen=answerLong&size=390x844)에서 글자와 터치 범위를 유지하고 배경만 버튼 안으로 2씩 줄인다. ‘다음’ 배경 높이는 40, 전송 배경 지름은 44다. 하단 탭은 20 크기의 아이콘과 높이 49의 선택 배경을 사용한다. iPhone·Android·웹 시안에서 선택 상태, 탭 이름, 긴 글, 작은 창과 두 테마를 확인한다. 제품 반영 여부는 [공통 이슈](https://github.com/chonamdoo/agentflow-desk/issues/4406)에서 구분한다.
- [작은 창](Nara-설정-비교.html?platform=phone&device=web&layout=b&screen=answerLong&size=320x480)에서도 답변과 대화 입력창이 모두 보인다. [낮은 가로 창](Nara-설정-비교.html?platform=phone&device=web&layout=b&screen=answerLong&size=568x320)에서는 질문과 답변을 한 카드 안에 나란히 둔다. [접은 폭](Nara-설정-비교.html?platform=phone&layout=a&screen=answerMany&size=344x882)에서 화면 크기 선택기로 884 × 852까지 넓혀도 질문 번호, 선택과 두 초안을 보존한다. 화면 크기는 시험 예시다. 특정 기기의 힌지나 키보드 실측을 뜻하지 않는다.
- [웹 제품 검증](https://github.com/chonamdoo/agentflow-desk/pull/4399)에서 실제 Rust 서버와 시험용 응답으로 질문 이동, 추가 질문 전송, 중복 전송 방지와 초안 보존을 확인했다. 지원하지 않는 연결에서는 안내하고 두 초안을 유지한다.

### 질문과 입력창의 크기별 배치

[#4425](https://github.com/chonamdoo/agentflow-desk/issues/4425)에서 비교할 시안이다. 창 크기는 논리 픽셀로 표시한다. 크기를 바꿔도 질문 번호, 선택, 직접 쓴 답과 일반 메시지 초안을 유지한다. 일반 입력창은 한 줄과 두 줄 모두 같은 면과 은은한 1dp 안쪽 선으로 구분한다. 초점을 받아도 선이 진해지거나 추가되지 않는다. 질문 카드의 답변 칸은 얇은 구분선을 쓰고 ‘기타 답변’은 빈칸 안에만 보인다.

| 확인할 화면 | 확인할 동작 |
|---|---|
| [작은 웹 창 280×280](Nara-설정-비교.html?platform=web&layout=b&screen=answerLong&size=280x280&theme=light) · [모바일 웹 260×300](Nara-설정-비교.html?platform=phone&device=web&layout=b&screen=answerLong&size=260x300) | 질문 번호와 접기, 선택지, 직접 답변, 이전과 다음을 차례로 확인한다. 카드 안을 스크롤해 마지막 선택지를 누른다. |
| [Mac 400×380](Nara-설정-비교.html?platform=mac&layout=b&screen=answerLong&size=400x380) · [웹 500×400](Nara-설정-비교.html?platform=web&layout=b&screen=answerLong&size=500x400&theme=light) | 좁으면 세로로 쌓고, 낮고 폭이 충분하면 질문과 직접 답변을 나란히 둔다. 일반 메시지와 답변을 구분해 보낸다. |
| [iPhone 가로 568×320](Nara-설정-비교.html?platform=phone&layout=b&screen=answerLong&size=568x320) · [Android 접은 폭 344×882](Nara-설정-비교.html?platform=phone&layout=a&screen=answerLong&size=344x882) | 두 번째 질문에서 여러 줄을 적는다. 크기만 884×852로 바꾸고 다시 줄여도 답과 일반 초안이 남는지 확인한다. |
| [키보드를 연 높이 667×200](Nara-설정-비교.html?platform=phone&device=web&layout=b&screen=answerMany&size=667x200&theme=light) | 질문을 펼치면 위쪽 제목을 숨겨 이전과 다음의 높이를 확보한다. 질문을 접으면 제목이 돌아온다. |
| [Mac 1440×900](Nara-설정-비교.html?platform=mac&layout=b&screen=answerLong&size=1440x900) · [웹 960×720](Nara-설정-비교.html?platform=web&layout=b&screen=answerLong&size=960x720) | 질문을 접고 일반 메시지를 작성한다. 다시 펴서 답변을 보내도 일반 입력창의 글이 남는지 확인한다. |

[피처맵에서 크기 선택](Nara-피처맵.html?size=500x400&theme=light)으로 다른 화면을 연다. 작은 창에서는 질문 본문을 스크롤해 선택지와 답변 칸에 닿는지 확인한다. 1440×900에서 280×280으로 줄이면 열려 있던 스레드가 질문을 가리지 않아야 한다. 667×200에서 연결이 끊겨도 이전과 다음은 카드 안에 보여야 한다. 실제 기기의 키보드와 운영체제의 최소 창 크기는 별도로 확인한다.

[#4548](https://github.com/chonamdoo/agentflow-desk/issues/4548)에서 공용 질문 카드(`VC`)의 스크롤 보존 규칙을 보완했다. 선택지 마지막 버튼의 하단 여백(`3px`)을 제거하고 `ResizeObserver`로 스크롤 영역과 입력칸 크기 변화를 추적한다. 재마운트·스크롤 주체 전환·제자리 축소 모두 단일 `applyKeep` 순서(수동 위치 `st` 보존 → 끝 위치 `stick` 유지(선택 행이 보이지 않거나 마지막 행일 때) 또는 보이는 선택 행 `ensureIn` 유지 → 활성 답변 칸 `K`)로 맞췄다. `.replyScroll`과 `.replyBody` 전환 및 웹 데스크톱↔휴대폰 재마운트(`960×720↔280×280`, `700×300→580×300→340×300→280×280`) 때는 `mT`의 공유 `keep` 참조로 선택 상태, 일반 초안, 스크롤 위치, 활성 입력(`기타 답변`·`메시지`·키보드 선택 행)과 커서 범위를 보존한다. 선택지 초점 복원 시 스크롤을 덮는 `ensureIn`은 호출하지 않고 실제 재마운트가 일어날 때만 기록해 `[w]` 처리 뒤 잔류 값을 비운다. 부분 노출 답변 칸의 마우스 클릭·터치 탭·길게 누름은 타이머 없이 포인터·취소·키보드 상태로 구분해 스크롤과 커서를 보존한다. `web 280×280`·`320×320`·`344×330`과 `phoneWeb 390×280`·`421×280`처럼 좁고 낮은 창에서는 기존 `--limit:44px;--pad:1px`와 `margin-top:4px`를 재사용해 마지막 선택지(`48px`)와 답변 칸(2줄, 내부 스크롤)을 함께 보인다. `field-sizing` 미지원 환경(`field-sizing:fixed`)에서도 리사이즈 시 인라인 높이를 다시 맞춘다.

[#4562](https://github.com/chonamdoo/agentflow-desk/issues/4562)에서 질문 제출 뒤 `.historyLog`의 마지막 답변 노출과 작은 창·가로 화면의 두 줄 초안 잘림을 고쳤다. `.historyLog article>.mine:last-child` 하단 여백(`24px`)을 제거하고 `max-height:360px`에서 본문 하단 여백을 `--s1u`(`4px`)로 줄여 초기 노출 높이를 확보했다. 좁은 데스크톱(`composer < 340px`, `max-height:640px`)은 `height:auto;border-block:0`으로, 휴대폰(`max-height:360px`)은 `max-height:46px`로 맞춰 두 줄 초안이 잘리지 않게 했다. `max-height:360px` 데스크톱의 `.titlebar`(`36px`)와 `.mirDock` 여백을 정리하고, `max-height:299px`에서는 데스크톱 입력창 여백을 `--s0_5u`(`2px`)로 줄이고 휴대폰(`.netline`·`.packing`·`.replyScroll` 없음)은 `.phoneheader`(`메뉴`·`스레드` 유지, `display:flex;justify-content:space-between`), `.historyHead`, `.activityRow`를 높이 `--s8u`(`48px`) 한 행(`row-gap:var(--s0_5u)`)으로 합쳐 `200px`·`249~269px`·`280×280`에서도 마지막 답변의 온전한 한 줄과 위쪽 스크롤, 메뉴·스레드·바로가기·미러·에이전트·첨부·음성·전송·탭 접근, 터치 크기(`iOS/웹 44px`, `Android 48px`), 1px 입력창 선을 유지한다. `.jumpIndex`가 열리면 `.phoneheader`를 숨기고(`visibility:hidden;pointer-events:none`) `.historyWrap`에 `z-index:3`을 줘 `질문 전체`·`북마크`·`목록 닫기` 클릭을 가로채지 않는다. 폭 `599px` 이하에서는 `turn-rail-mobile-trigger`의 텍스트·꺾쇠만 숨기고 `turn-rail-back-btn`(`원래 위치`)의 아이콘은 보존하며, 폭 `415px` 이하에서 `원래 위치` 또는 `data-away="true"`(`맨 아래로`·`새 응답`)가 나타나면 `.activityRow`를 2행으로 내려 버튼 겹침을 막고 Android `.latestAction`도 `48×48px`로 맞춘다. 다만 폭 `260~340px`·높이 `200px`에서 2행 상단(`96px`)·두 줄 초안(`50px`)·탭(`48px`)이 동시에 열리면 물리 높이 한계(`194px`)로 `.historyLog`가 `0px`가 되며, 높이 `249px` 이상에서는 `44~79px`로 읽을 수 있다.

## 설정의 업데이트 알림

[구현 이슈 #4388](https://github.com/chonamdoo/agentflow-desk/issues/4388) · 피처맵 221, 229, 704행 · 소유자가 `62365bc62a`의 제품 구현을 승인했다. 버전 번호와 확인 시각은 예시다. [제품 반영](https://github.com/chonamdoo/agentflow-desk/pull/4400) 후 휴대폰 폭에서 CLI는 조회만 허용한다. 연결이 끊기거나 설치 확인 중 휴대폰 화면으로 바뀌면 다시 확인해야 한다.

새 버전을 확인한 경우에만 설정 옆에 점 하나를 표시한다. 설정 안에서는 업데이트 항목으로 점이 옮겨간다. 업데이트 화면은 앱과 도구별 상태를 표시하고 점을 숨긴다. 자동 설치를 꺼도 버전을 확인할 수 있다. ‘나중에’는 선택한 항목의 해당 버전만 숨긴다. 다른 도구의 알림과 다음 버전 알림은 유지한다.

| 기기 | 진입과 확인 | 적용 범위 |
| --- | --- | --- |
| [Mac](Nara-설정-비교.html?platform=mac&layout=b&screen=updateEntry) | [나라와 개발 도구](Nara-설정-비교.html?platform=mac&layout=b&screen=updates) | 앱 설치와 재시작은 직접 확인한다. 같은 CLI를 쓰는 여러 계정에 미칠 영향을 [설치 전](Nara-설정-비교.html?platform=mac&layout=b&screen=updateConfirm)에 표시한다. |
| [웹](Nara-설정-비교.html?platform=web&layout=b&screen=updates) | [확인 실패](Nara-설정-비교.html?platform=web&layout=b&screen=updateUnknown) | 현재 탭의 새로고침과 연결한 컴퓨터의 도구 업데이트를 구분한다. 초안과 첨부 안내를 확인한다. |
| [iPhone](Nara-설정-비교.html?platform=phone&layout=b&screen=updateEntry) · [Android](Nara-설정-비교.html?platform=phone&layout=a&screen=updates) | [앱만 새 버전](Nara-설정-비교.html?platform=phone&layout=b&screen=updateApp) | 메뉴 하단 설정에서 연다. 앱은 스토어로 이동한다. 연결한 Mac의 도구는 읽기 전용이다. |
| [모바일 웹](Nara-설정-비교.html?platform=phone&layout=b&device=web&screen=updateTools) | [새 버전 없음](Nara-설정-비교.html?platform=phone&layout=b&device=web&screen=updateQuiet) | 휴대폰 레이아웃과 웹 새로고침을 쓴다. 하단 탭을 가리는 전체 화면으로 연다. |

- 조회 중, 확인 실패, 미지원, 직접 관리는 최신과 구분한다. 단절 중 설치와 재시도는 잠근다. 복구 시 자동으로 설치하지 않는다.
- 코드 기준으로 Codex와 Claude는 최신 버전 조회를 지원한다. Antigravity와 Grok Build는 지원하지 않는다. 네 도구 모두 현재 자동 설치를 제공하지 않는다. 실제 제공 범위는 서버가 보낸 지원 정보로 결정한다.
- 수락 시 앱만, 도구만, 둘 다, 새 버전 없음, 확인 실패, 개별 알림 숨김과 복구, 전체 알림 끄기를 대조한다. 실제 버전 조회, 저장, 설치와 재시작은 제품 검증에 남긴다.

## 피처맵 재검사

[동작 대조](Nara-피처맵.html#동작%20대조)는 홈을 뺀 기존 진입점 589개를 추적한다. 기준 시점에 99개는 기존 연결, 286개는 일부 동작, 192개는 이전 시안에만 있었다. 정책 제외 12개에는 공용 중지, 자동 재전송, 상태 필터 등이 포함된다. 478개를 보완했다. 476개는 별도 화면을 쓰고 작업 질문과 긴 선택지는 최신 질문 카드를 공유한다. 589개 중 99건은 기존 연결만 확인했다. 연결 확인만으로 전체 여정 통과를 선언하지 않는다. 이 수는 현재 피처맵 552행(13.26 분리 전 당시 548행)과 별도로 센다.

[피처맵](Nara-피처맵.html#피처맵)에서 행 번호를 검색할 수 있다. 휴대폰용 시안은 비행기 모드에서도 열 수 있다. 내려받은 묶음에서 원본 PNG를 볼 때는 이미지 폴더를 함께 둔다.

- 현재 피처맵 557행 중 518행에 관련 시안을 연결했다(시안 동작 확인 504행, 일부 확인 14행). 세부 동작 471행(시안 동작 확인 465행, 일부 확인 6행) 외 나머지 연결 행은 47행이다(시안 동작 확인 39행, 일부 확인 8행). 2026-12-30 `ae670d62a6`에서 13.26의 4행을 분리해 552행 중 513행이 됐다. 직전 `main` 커밋 `c6efc65918` 당시 수치는 548행 중 509행(세부 동작 471행, 나머지 연결 행 38행)이었다.
- `node docs/design/nara/check-feature-links.mjs`는 최신 진입점과 시안 연결을 확인한다. 행 번호 중복, 사라진 화면, 빈 화면과 중복 연결 안내를 찾는다. 제품 합격 판정은 별도로 남긴다.
- 320~1440px 범위에서 피처맵 여섯 탭과 1,711개 화면 링크를 확인했다. 질문 주소 두 곳을 통합하기 전에는 화면 조합 5,132개에서 가로 넘침, 경계 이탈, 겹침과 빈 화면을 검사했다. 의도한 스크롤과 말줄임은 제외한다.
- 서버 시험의 분기 누락은 #4307에서 수정했다. Mac 식별자 수집은 #4329에서 수정했다. 호출 경로 검사 #4311은 #4337에서 수정하고 G1을 다시 통과했다. 배포용 요약 #4304는 별도로 추적한다.
- [미확인] 전체 제품의 실제 계정별 측정, 원격 기기 간 복구, 네 플랫폼의 최신 화면 대조와 배포 검증은 남아 있다.

### 대화칸 기준 승인 목록 (최대 45%)

[#4495](https://github.com/chonamdoo/agentflow-desk/issues/4495) · [ADR-0008 §3.5](../../adr/0008-design-system-ssot-and-shared-components.md#35-ui-변경-운영-절차) 시안 검토안이다. 현재 `#4495` 이슈 본문에는 승인 댓글이 없으며, 이번 시안 작성·검증 지시는 작업 코디네이터 스레드(`70b567ac-2a03-427e-8d2c-49f65660dd4d`)의 요청에 따라 수행했다. 제품 코드(Rust·기기·웹 앱)는 바꾸지 않았다. GPUI `text_system.rs:484:22` 패닉은 `#4505`에서 별도로 다룬다.

공용 모듈 [thread-approvals.js](thread-approvals.js)와 [thread-approvals.css](thread-approvals.css)가 기존 승인 카드(`.inputProof`·`.proofActions`·`.primary`), 공용 입력창(`NaraComposer`·`composer.css`), 기존 색상·여백 토큰을 재사용한다. `0.45`는 `thread-approvals.js`의 `THREAD_ACTIONS_FRACTION` 상수 한 곳에만 둔다(`experiments/desk-gpui/crates/desk-ui-kit/src/theme.rs:780` 대응). CSS는 `calc(var(--nara-thread-pane-h, 100%) * var(--thread-actions-fraction))` 단일 식으로만 제한하고 짧으면 내용 높이만큼만 차지한다. `#4495` 시안 범위에 한해 승인 4건을 동시에 쌓아 스크롤로 검증한다.

- [Mac 760×640 다크 · 승인 4건](Nara-설정-비교.html?platform=mac&layout=b&screen=threadApprovals&size=760x640&theme=dark&approvals=4) · [라이트 · 승인 1건](Nara-설정-비교.html?platform=mac&layout=b&screen=threadApprovals&size=760x640&theme=light&approvals=1)
- [Mac 400×380 다크 · 승인 4건](Nara-설정-비교.html?platform=mac&layout=b&screen=threadApprovals&size=400x380&theme=dark&approvals=4) · [모바일 웹 400×380 라이트 · 승인 4건](Nara-설정-비교.html?platform=phone&device=web&layout=b&screen=threadApprovals&size=400x380&theme=light&approvals=4)
- [Android 390×844 다크 · 승인 4건](Nara-설정-비교.html?platform=phone&layout=a&screen=threadApprovals&size=390x844&theme=dark&approvals=4) · [Android 667×200 다크 · 승인 4건](Nara-설정-비교.html?platform=phone&layout=a&screen=threadApprovals&size=667x200&theme=dark&approvals=4)
- [iPhone 390×844 라이트 · 승인 4건](Nara-설정-비교.html?platform=phone&layout=b&screen=threadApprovals&size=390x844&theme=light&approvals=4) · [iPhone 667×200 라이트 · 승인 4건](Nara-설정-비교.html?platform=phone&layout=b&screen=threadApprovals&size=667x200&theme=light&approvals=4)
- [Mac 680×720 다크 · 승인 4건](Nara-설정-비교.html?platform=mac&layout=b&screen=threadApprovals&size=680x720&theme=dark&approvals=4) · [Mac 1440×900 다크 · 승인 1건](Nara-설정-비교.html?platform=mac&layout=b&screen=threadApprovals&size=1440x900&theme=dark&approvals=1)

| 플랫폼 | 크기 | 테마 | 건수 | 대화칸 높이 (머리/탭) | 대화칸 45% | 승인 영역 높이 | 폭 (독/입력창) | 입력창 / 버튼 높이 | 최대 스크롤 |
| --- | --- | --- | ---: | --- | ---: | ---: | --- | --- | ---: |
| Mac | 760×640 | 다크·라이트 | 4 | 586.0 (0 / 0) | 263.7 | 263.7 | 450 / 450 | 42 / 33 | 775 |
| Mac | 680×720 | 다크 | 4 | 666.0 (0 / 0) | 299.7 | 299.7 | 628 / 628 | 112 / 33 | 563 |
| Mac | 400×380 | 다크·라이트 | 4 | 326.0 (0 / 0) | 146.7 | 146.7 | 372 / 372 | 42 / 33 | 995 |
| Mac | 1440×900 | 다크·라이트 | 1 | 846.0 (0 / 0) | 380.7 | 244.7 | 680 / 680 | 112 / 33 | 0 |
| Mac | 1440×900 | 다크·라이트 | 4 | 846.0 (0 / 0) | 380.7 | 380.7 | 680 / 680 | 112 / 33 | 482 |
| 모바일 웹 | 400×380 | 다크·라이트 | 4 | 267.0 (50 / 63) | 120.2 | 120.1 | 376 / 376 | 52 / 48 | 998 |
| 모바일 웹 | 390×844 | 다크·라이트 | 4 | 702.0 (60 / 82) | 315.9 | 315.9 | 362 / 362 | 60 / 48 | 983 |
| 모바일 웹 | 667×200 | 다크·라이트 | 4 | 160.0 (40 / 0) | 72.0 | 72.0 | 643 / 643 | 52 / 48 | — |
| Android | 400×380 | 다크·라이트 | 4 | 267.0 (50 / 63) | 120.2 | 120.1 | 376 / 376 | 52 / 48 | 998 |
| Android | 390×844 | 다크·라이트 | 4 | 702.0 (60 / 82) | 315.9 | 315.9 | 362 / 362 | 60 / 48 | 983 |
| Android | 667×200 | 다크·라이트 | 4 | 160.0 (40 / 0) | 72.0 | 72.0 | 643 / 643 | 52 / 48 | — |
| iPhone | 390×844 | 다크·라이트 | 4 | 702.0 (60 / 82) | 315.9 | 315.9 | 362 / 362 | 60 / 44 | — |
| iPhone | 667×200 | 다크·라이트 | 4 | 160.0 (40 / 0) | 72.0 | 72.0 | 643 / 643 | 52 / 44 | — |

33개 조합과 작은 화면 전송/0건 완료 18개 조합을 `node docs/design/nara/check-feature-links.mjs approvals`로 실행해 확인했다. 포함 범위는 대화칸 외곽(머리줄·하단 탭 마진·연결 안내) 차감, 입력창과 독 폭 일치(`≤ 1px`), 공용 입력창 1px 안쪽 선(초점 전·후 동일), 초안 2줄 보존, 가로 넘침 없음, `접기`/`펼치기`·승인 버튼의 휴대폰 터치 크기(Android·모바일 웹 48px, iOS 44px), 작은 화면(`높이 ≤ 520px` 또는 `폭 < 600px`) 2줄 전송 시 자동 접기와 `Range` 글자 표시(`≥ 22px`), `새 응답` 미표시(`unread="false"`, `away="false"`), `펼치기` 재오픈, 0건 처리 완료 시 빈 목록 상자 완전 제거와 입력창 초점 이동·하단 탭 복귀(`tabs.bottom ≤ innerHeight`), `667×200` `.inputChip` 미잘림·인접 유지, 지속 `role="status" aria-live="polite"` 노드 동일성, 모바일 `확인`·`프로젝트` 탭 전환, 모바일(`회의록 요약`)·데스크톱 다른 대화 전환 해제·복귀, `Enter` 반복 `keydown`(keyup 없음) 연속 승인 방지다.

| 기기 | 크기 | 테마 | 전송 후 자동 접기 (S1) | `Range` 글자 노출 (S1) | `펼치기` 높이 | 0건 완료 (S3) | `Range` 글자 노출 (S3) | 하단 탭 하단 / 창 높이 |
| --- | --- | --- | --- | ---: | ---: | --- | ---: | --- |
| 모바일 웹·Android | 320×480 | 다크·라이트 | 접힘 | 44.7px | 48px | 목록 제거 | 44.7px | 475 / 480 |
| 모바일 웹·Android | 568×320 | 다크·라이트 | 접힘 | 44.7px | 48px | 목록 제거 | 44.7px | 318 / 320 |
| 모바일 웹·Android | 667×200 | 다크·라이트 | 접힘 | 27.8px | 48px | 목록 제거 | 36.8px | 198 / 200 |
| iPhone | 320×480 | 다크·라이트 | 접힘 | 44.7px | 44px | 목록 제거 | 44.7px | 475 / 480 |
| iPhone | 568×320 | 다크·라이트 | 접힘 | 44.7px | 44px | 목록 제거 | 44.7px | 318 / 320 |
| iPhone | 667×200 | 다크·라이트 | 접힘 | 31.8px | 44px | 목록 제거 | 36.8px | 198 / 200 |

### 2026-12-30 크기별 연결 검사

- 지시 40건의 제목, 상태, 설명과 관련 이슈를 [지시 목록](REQUESTS.md)과 대조했다. 이슈 탭에 81건을 연결했다.
- 현재 통합본(`t3/nara-mockup-bundle`) 정적 계산 기준 주소 조합 수는 `(1,733 + 518) × 30 × 2 = 135,060개`다(`260×300`·`280×280`·`320×320` 제외, `500×288`·`1920×1080` 추가). 화면 링크 1,733개와 피처맵 동작 열기 주소 518개를 합한 2,251개 기준이다. `node docs/design/nara/check-feature-links.mjs sizes`는 플랫폼별 최소 크기 규칙으로 49,358건을 건너뛰고 85,702건을 확인했으며, 실측은 118건을 건너뛰고 302건을 실행했다(`mac`: `w >= 400 && h >= 380`, `web`: `w >= 500 && h >= 288`, `phone`: `(w >= 320 && h >= 480) || (w >= 568 && h >= 320) || 390x480,360x360,667x200`).
- 직전 통합 전(31종) 기준은 주소 조합 `(1,712 + 513) × 31 × 2 = 137,950개`, 실측 434개였다. 2026-12-30 당시 기록은 크기 30종과 두 테마로 주소 조합 133,200개(`(1,711 + 509) × 30 × 2`)를 대조했다. 같은 기록에서 설정과 질문을 대표 화면으로 삼아 7가지 플랫폼·배치 조합의 표시 영역 420개를 실측했다. 이 중 질문 화면 300개(5가지 조합)에서 선택지, 입력칸, 첨부와 이동 버튼 위치 및 두 초안 보존을 확인했다.
- 135,060개(이전 129,050개, 137,950개, 당시 133,200개)는 크기와 테마를 곱한 주소 조합 수다. 실제 `sizes` 검증 수(85,702건, 실측 302건)와 따로 본다.
- 전체 주소 조합 계산만으로 모든 화면의 배치나 실제 기기 동작을 확인할 수는 없다. 이번 안내 문구 동기화는 정적 계산만 수행했고 브라우저는 재실행하지 않았다. 제품에서 남은 항목은 [#4287](https://github.com/chonamdoo/agentflow-desk/issues/4287)에서 추적한다.

### 2026-12-29 시안 검사 결과

[행별 조작과 결과](Nara-피처맵.html#피처맵)에서 행 번호로 검색하고 동작 열기를 누른다. 각 화면의 확인 기준과 관찰 결과를 구분한다. 두 테마의 같은 행은 한 번만 센다.

| 검사 | 실행 수 | 실패 수 | 범위 |
| --- | ---: | ---: | --- |
| 세부 동작 다크 | 471 | 0 | 단계 전후와 좁은 화면 |
| 세부 동작 라이트 | 471 | 0 | 같은 471행 재실행 |
| 연결된 주요 동작(당시 수치) | 38 | 0 | 2026-12-29 기준 스레드, 고정, 복구, 봇과 기기(현재 세부 동작 471행 외 연결 행 42행) |
| 미러링 | 48 | 0 | 8개 상태를 창 6종에서 확인 |
| 입력과 확인 | 14 | 0 | 320×568부터 1440×900까지 가로 화면 포함 7종과 두 테마 |
| 통합 전 화면 배치 | 5,132 | 0 | 창 크기 17종과 모바일 8종, 각 조합에서 한 테마 |
| 피처맵 탐색 | 1,711 | 0 | 최신 시안 764개와 세부 동작 471개, 보완 전용 화면 476개 |
| 통합 전 동작 대조 | 2,390 | 0 | 478개를 폭 320, 390, 667, 1280, 1440px에서 입력·선택·클릭 후 결과 확인 |
| 대화와 예약 | 6 | 0 | 320, 360, 390, 667, 1100, 1440px에서 바로가기, 초안, 등록과 상세 제어 |
| 미러 도구와 대화 결과 | 6 | 0 | 같은 폭에서 기기별 도구, 한글 입력, 회전, HTML 원문과 확대, 압축 상태, 최신 이동 |

- 미러링 검사는 1312×840, 1180×760, 768×700, 390×844, 360×800, 320×568에서 대화·Android·Chrome·iPhone·메뉴·에이전트·대상 전환·끊김을 열었다.
- 위 표의 ‘연결된 주요 동작’ 38행과 배치 수치(및 앞서 적은 548행·509행)는 2026-12-29 시안 제작 시점에 기록한 당시 수치다. 현재 저장소의 `check-feature-links.mjs`는 피처맵 557행 중 518행(시안 동작 확인 504행, 일부 확인 14행 · 세부 동작 471행[465/6] 외 47행[39/8])을 양쪽 테마에서 열도록 정의한다. 구형 링크, 스레드 토글, 다섯 환경의 첨부·말하기·확인 동작도 검사한다. 모든 단계의 입력과 드래그를 재생하지 않는다.
- 좁은 창에서 미러가 대화를 덮거나 크게 보기를 선택하면 스레드 버튼은 잠시 비활성화한다. 시안에서 두 테마로 1100·920·919·800·760·1100px을 차례로 확인했다. 숨김과 다시 표시, 확대와 복귀, 미러 닫기 뒤에도 스레드의 스크롤 위치가 유지됐다.
- 웹 제품에서 #4348의 모의 작업 대화를 열었다. `854f3657b1`에서 1440px을 1100px로 줄이면 오른쪽 영역이 사라졌다. `1f9cff1b4e`에서는 같은 순서로 줄여도 왼쪽 메뉴가 접히고 대화·미러·오른쪽 영역이 모두 남았다. 우측 기본 화면이 변경 파일인 점과 일반 대화의 스레드 진입은 #4275에서 추적한다. 실제 기기 영상 검증은 별도다.

## 초기 검사 기록과 한계

제품 소스 3,137개를 대상으로 진입점, 단일 참조, 미구현 표시, 호출 후보를 찾았다. 웹 976개, 공유 121개, Mac 271개, Android 404개, iOS 323개, 서버 475개, 그 밖의 Rust 567개다. 자동 생성, 시험, 예제 등은 이 집계에서 뺐다. 웹 진입점에서 정적·동적 import를 추적했다. 네트워크 호출 목록은 웹 453건, Mac 379건이다. Android 216개, iOS 196개는 소스의 URL 후보 수다. 정적 분석은 사용자 권한과 기기 상태가 필요한 실제 실행을 증명하지 못한다.

| 검사 | 결과 |
|---|---|
| `node docs/design/nara/check.mjs` | 전체 통과. 은행 재연결과 개인 비서·메신저 진입을 복구했다. 기존 56개 시나리오를 화면 크기별로 재검증했다. |
| 최신 시안 별도 렌더링 | 브라우저 4,203개 조합에서 빈 화면, 경계 이탈, 잘림과 겹침 감지 0건. 의도한 스크롤·말줄임은 제외했다. 5개 프로바이더 로그인 예시, 중복, 취소, 실패, 폴더 충돌과 일별 합계를 확인했다. |
| 시안 상호작용 | Mac, 웹, iPhone, Android, 모바일 웹에서 할 일 추가, 작업 배정, 결과 회수, 응답 유실 뒤 확인, 접근 제한과 한 곳의 단절 안내를 확인했다. 실제 중계와 실기기 검증은 [미확인]이다. |
| `af-feature-map-check --repo-root .` 및 `--self-test` | 웹 조작 980개 모두 참조. 웹 식별자 1,193개, Mac 154개, iOS 120개, Android 74개, API 41개. §10 실행 보고서 미첨부 경고가 있어 정책 8행의 실측은 [미확인]이다. |
| `sh .agent-flow/checks/control-desk-sync.sh` | 별도 동기화 검사에 본문 21건, 배포용 요약 7건이 남았다. 21종 식별자는 Mac 소스에서 문자열을 찾았다. 요약에만 남은 예전 확인 버튼 1종은 두 검사 모두 실패했다. #4303·#4304로 분리했다. |
| G1 호출 경로 | 시험 3개 통과, 1개 실패. GET /api/network 수집 차이를 #4295로 분리했다. |
| G2 계약 · G4 기록 | 계약 41개 차이 0, 생성된 타입 7개 일치. G4 통과. 읽는 곳이 불분명한 DB 열 59개와 시험 전용으로 보이는 공개 함수 156개는 후보로만 남겼다. |
| G3 설정 · G5 출시 감사 | 설정 키 31개 등록. 서버 시험 두 곳의 Grok 분기 누락으로 E0004가 발생했다. 오류 19건을 하나의 원인으로 묶었다. G3과 일반 모드 G5가 실패했다. #4296을 고친 뒤 모두 재실행한다. |

서버 표지가 꺼진 병렬 검토 패널, Mac에서 의도적으로 제한한 AI·검토 단계, 다음 동작에서 사라지는 iOS 그룹 오류, 요약으로 제공하는 실행 진행 정보는 기능 손실이 확인되지 않아 별도 결함으로 등록하지 않았다. 이전 메일 카드와 현재 메일 연결 경로도 구분했다.

## 승인 후 순서

1. 승인한 화면과 상태에 #4306의 하단 탭 변경을 함께 적용한다.
2. 아래 작업을 이슈별로 분리한다. 실제 빌드에서 같은 크기와 상태로 이미지를 찍는다. 시안, 제품, 차이, 근거 커밋을 행별로 기록한다. 숨김 정책과 서버 동작은 별도 시험으로 판정한다.
3. 통과 뒤 이전 성능 개선의 열 가지 기준을 재측정한다. 180일 기록 보존, 계산 자원, 도구 속도, 런타임·네트워크, 기록 기반 재현, 불필요한 코드, 비용과 앱 성능, PR·이슈 정리, 시험 품질, CI 속도 순이다. 이전 측정값을 현재 결과로 간주하지 않는다.
4. 회귀와 출시 검증을 통과한 빌드만 배포한다. Mac은 Developer ID 서명과 공증, 티켓 및 실행 검증 후 교체한다.

## 후속 이슈와 수락 조건

### [후속 요청 #4306](https://github.com/chonamdoo/agentflow-desk/issues/4306) 모바일 하단 탭

- 하단 탭은 말풍선·방패·폴더 아이콘만 표시한다. 표시 글자를 빼고 접근성 이름(대화·확인·프로젝트)과 선택 상태를 유지한다. 선택한 탭은 다크에서 짙은 회색 바탕에 흰 아이콘, 라이트에서 흰 바탕에 짙은 아이콘이다. 나머지 아이콘은 회색이다.
- 상단 화면 제목, 탭 순서, 터치 영역, 서랍에서 연 전체 화면의 복귀 규칙을 유지한다.
- 시안에서 세 플랫폼, 세 탭, 두 테마와 여섯 크기의 조합 108개를 검증했다. 최신 비교 HTML의 아이콘은 24px이고 터치 영역 높이는 최소 48px이다. 이전 상세 시안의 터치 영역은 iPhone·웹 44px 이상, Android 48px 이상이다. 제품 대조는 #4274·#4285·#4286·#4287에서 진행한다.

### [#4273](https://github.com/chonamdoo/agentflow-desk/issues/4273) Mac 설정을 중앙 오버레이로 통합하고 기기 연결 진입점 복구

§6, §6.1, §13.23

- 나·일하기·연결·기타와 검색을 유지한다. 목록과 상세는 창 폭에 따라 세 칸에서 한 칸까지 접는다.
- 중복 홈·복귀를 제거하고 닫기와 Esc로 대화와 초점에 복귀한다. 휴대폰과 기기에서 QR을 열고 취소한다.

### [#4274](https://github.com/chonamdoo/agentflow-desk/issues/4274) 웹 설정을 Mac과 일치시키고 좁은 창의 복귀 동작 보완

§1.3, §6.1, §13.10

- 설정과 사용량에서 중복 헤더와 예산 바로가기를 없앤다. 큰 창에서는 오버레이, 작은 창에서는 목록과 상세 전환을 쓴다.
- 주소·뒤로·검색·닫기와 초점 복귀를 검사한다. 모바일 웹의 탭은 #4306을 적용하고 접근성 이름과 현재 위치를 제공한다.

### [#4275](https://github.com/chonamdoo/agentflow-desk/issues/4275) 사이드바를 단순화하고 스레드에 기존 진행·결과·할 일·변경·이슈를 연결

§1.3, §4, §13.6, §13.12

- 확인을 독립 메뉴로 둔다. 사이드바에서 상태·건수 메뉴를 빼고 안 읽은 대화에만 점을 둔다. 봇과 프로젝트별 대화를 유지한다.
- 진행 중·답 기다림·안 읽음은 검색에서 선택한다. 사이드바·대화 행에는 개별·전체 중지와 별도 작업 목록을 두지 않는다. 봇과 예약은 #4288에서 다룬다.
- 선택한 대화의 상태를 우측 스레드 상단에 한 번만 표시한다. 본문을 누르거나 미러를 닫아도 스레드가 유지된다. 상단 스레드 버튼으로 표시 여부를 바꾼다. 작업 패널과 구분한다.
- 기존 개요의 진행 상세·결과·할 일(추가·기록·다시 열기)·변경 파일·이슈와 PR·실행 화면을 보존하고 모바일에서는 전체 화면으로 연결한다. 자료가 없거나 연결이 끊기면 값과 변경 권한을 구분한다.

### [#4276](https://github.com/chonamdoo/agentflow-desk/issues/4276) Mac·웹·모바일의 연결 끊김과 자동 복구 안내를 화면당 한 곳으로 제한

§1.3, §6.3, §13.21–22

- 최상단 화면만 상태를 표시한다. 연결 전, 일시 단절, 재시도, 재인증, 갱신 실패를 구분한다.
- Mac·웹의 설정·로그인·사용량과 모바일의 대화·확인·프로젝트·사용량에서 안내가 한 번만 보이는지 확인한다. 입력은 보존하고 복구 뒤 자동 전송하지 않는다.

### [#4277](https://github.com/chonamdoo/agentflow-desk/issues/4277) 현재와 신규 프로바이더에 계정 1개 이상을 독립적으로 관리하는 공통 규칙 적용

§6.3, §6.6, §13.18

- 로그인 검증 뒤 고정 식별자로 등록하고 중복·취소·실패·만료를 처리한다. 별칭 변경은 인증과 사용량 귀속을 바꾸지 않는다.
- 계정별 인증 저장소, 로그아웃, 실행, 사용량 근거를 분리한다. 기능 지원 여부는 설명자로 판단한다. 신규 어댑터도 같은 기준으로 검사한다.

### [#4278](https://github.com/chonamdoo/agentflow-desk/issues/4278) Antigravity 계정 식별과 로그인 격리 및 계정별 사용량 검증

§6.3, §13.18

- 계정별 세션과 자격 증명 경로, 독립 로그아웃, 동시 사용 및 계정 식별 근거를 검증한다.
- 실제 계정별 한도와 토큰이 없으면 미확인 또는 공유 한도로 표시한다. 검증 전에는 지원으로 표시하지 않는다.

### [#4279](https://github.com/chonamdoo/agentflow-desk/issues/4279) Grok Build 다중 로그인과 계정별 사용량 귀속 검증

§6.3, §13.18

- 공식 로그인 방식과 계정별 저장 위치를 점검한다. 독립된 두 세션, 중복 등록 방지와 개별 해제를 확인한다.
- 한도·일별 토큰 출처를 계정별로 검증하고 미지원 상태를 구분한다.

### [#4280](https://github.com/chonamdoo/agentflow-desk/issues/4280) Codex·Claude 다중 계정 로그인과 선택·한도 복구를 끝까지 연결

§6.6, §13.18

- 공식 인증, 대기와 재확인, 취소, 재시도, 검증 후 이름 지정, 기본 계정 및 대화별 선택을 연결한다.
- Claude 계정별 사용량 출처와 Codex 계정 선택을 검증한다. 한도 소진 시 검증된 대안만 표시하고 기존 대화와 초안을 유지한다.

### [#4281](https://github.com/chonamdoo/agentflow-desk/issues/4281) 프로바이더별 실행 설정과 계정 폴더 충돌 검사 추가

§6.3, §13.18

- 실행 명령·설정 폴더·계정 폴더·인수·환경 변수를 분리한다. 경로 충돌과 예약 변수 덮어쓰기를 막는다.
- 적용 대상 프로젝트와 실행 컴퓨터를 확인한다. 비밀 값은 시안·일반 설정·로그에 남기지 않는다.

### [#4282](https://github.com/chonamdoo/agentflow-desk/issues/4282) 프로바이더 추가와 모델 목록·공통 설정을 실제 지원 정보에 맞게 연결

§6.3, §13.9, §13.18

- 카탈로그, 이름·색, 지원 인증 수단, 모델 검색·추가·숨김이 대화 선택기에 반영되는지 확인한다.
- 사용량 출처, 짧은 글 생성기, 자동 업데이트, 상태 확인 간격 및 유휴 압축은 지원 확인 후 노출한다.

### [#4283](https://github.com/chonamdoo/agentflow-desk/issues/4283) 계정·프로바이더별 일별 토큰 집계와 한도 출처 분리

§1.3, §13.21–22

- 컴퓨터와 계정 식별자를 보존한다. 입력·출력·캐시 중복 집계와 날짜 경계 오류를 막는다.
- 실측 한도, 공유 한도, 정보 없음, 오래된 값과 0을 구분한다. 계정 수로 나누지 않는다.

### [#4284](https://github.com/chonamdoo/agentflow-desk/issues/4284) Mac·웹 사용량 오버레이에 계정별·프로바이더별 조회 연결

§1.3, §13.21–22

- 좌측 하단 한 곳에서 열고 평소에는 명칭만 보인다. 임박·소진 때만 경고한다.
- 한도·토큰·비용의 기준 전환과 날짜·컴퓨터 필터, 계정 상세, 새로고침 실패 및 복귀를 검사한다.

### [#4285](https://github.com/chonamdoo/agentflow-desk/issues/4285) iPhone 기본 탭과 메뉴 전체 화면 및 사용량 상세 정리

§1.3, §6, §13.21

- 부제와 중복 연결 안내를 제거하고 첫 연결과 재연결을 구분한다. 기본 탭은 #4306의 아이콘 세 개만 두고 VoiceOver에 이름과 선택 상태를 전달한다.
- 사용량을 열면 탭이 가려지고 뒤로 가면 선택과 초안이 돌아온다. 일별·계정별 조회와 안전 영역, 글자 확대, 가로 모드를 확인한다.

### [#4286](https://github.com/chonamdoo/agentflow-desk/issues/4286) Android 기본 탭과 메뉴 전체 화면 및 사용량 상세 정리

§1.3, §6, §13.21

- iPhone과 같은 아이콘 전용 탭과 선택 모양을 사용한다. TalkBack에 이름과 선택 상태를 전달한다. 시스템 뒤로, 제스처 영역, 회전과 폰트 배율을 검증한다.
- 사용량 전체 화면, 한도와 토큰의 계정별 조회, 초기 연결과 단절 후 복구를 확인한다. 부제와 중복 안내를 제거한다.

### [#4287](https://github.com/chonamdoo/agentflow-desk/issues/4287) 시안과 네 플랫폼 구현을 피처맵 기준으로 대조하고 회귀 증거 기록

§1–13.25 · 홈 제외

- 실제 구현 후 동일 크기로 캡처해 승인 이미지와 대조한다. 메뉴·오버레이·작은 창·키보드·밝은 테마·긴 텍스트를 포함한다.
- 숨김 정책과 서버 동작의 별도 증거를 수집한다. 앱 반영 전후의 UI 차이와 미검증 항목을 남긴다. 승인 후에만 배포한다.
- 기기별 작업 회수, 동일 서버 이어보기, 권한 철회와 중복 방지를 포함한다.

### [#4288](https://github.com/chonamdoo/agentflow-desk/issues/4288) 봇 설정과 예약 상세에서만 대상별 일시정지·재개 제공

§2.1, §6.1, §13.4

- 목록은 상태만 표시하고 선택한 봇 상세에서 해당 봇의 새 요청만 관리한다. 작업과 기록에 미치는 영향을 분리한다.
- 일정을 만든 곳에서 일정 하나를 쉬거나 다시 켠다. 이미 시작한 실행과 다른 봇·일정의 상태는 바뀌지 않는다. 권한·실패·복귀를 검증한다.
- 사이드바·대화 행·진행 중 필터에는 중지 버튼이나 별도 중지 목록을 두지 않는다.

### [#4289](https://github.com/chonamdoo/agentflow-desk/issues/4289) 개인정보·기기 권한·대화 검색 범위 및 진단 미리보기 정리

§6, §13.9

- 운영체제별 권한과 조회할 수 없는 상태를 구분한다. 실제 요청과 설정 열기는 지원한 기기에서만 제공한다.
- 사용 통계, 진단 자료 미리보기, 기기별 대화 검색 범위를 분리한다. 사용자가 선택하기 전에는 보내지 않는다.

### [#4290](https://github.com/chonamdoo/agentflow-desk/issues/4290) 프로젝트에서 배운 것 직접 추가를 Mac·웹에 연결

§13.25

docs/design/nara/screens.js:24 · server-rs/crates/af-desk-server/src/self_improvement/mod.rs:1123 · experiments/desk-gpui/crates/desk-protocol/src/client.rs:1179 에 추가 처리가 있다. Mac 제품 소스에서 추가 함수 호출을 찾지 못했다. app/apps/web/src/lib/api/self-improvement-api.ts:50 은 삭제를 처리한다.

- 기존 시안 selfadd와 서버의 POST 처리를 유지한다. Mac은 desk-protocol의 추가 함수를 편집 화면에 연결하고 웹은 기존 목록·삭제 화면에 저장 경로를 연결한다.
- 수집 비활성·읽기 전용·보관한 프로젝트에서는 저장을 막고 이유를 표시한다. 성공 후 목록을 다시 읽고 실패하면 입력을 유지한다. 자동 수집이나 제안 승인과 섞지 않는다.

### [#4291](https://github.com/chonamdoo/agentflow-desk/issues/4291) 정본 서버에서 여러 실행 기기에 작업을 나누고 결과 회수

§13.25 · ADR-0044 §2.5

server-rs/crates/af-protocol/src/hybrid_worker.rs:402,523 및 server-rs/crates/af-qa-node/src/main.rs:642 에 계약과 실행기가 있다. af-desk-server 제품 소스에서 WorkerTaskLease와 OwnerApprovedPlan을 이용하는 배정 경로를 찾지 못했다. 기존 QA 단독 실행과 구분한다.

- 프로젝트의 정본 호스트 한 곳에서 온라인·권한·도구·기기 역량을 확인한다. 승인된 범위 안에서 클라우드 웹 검사와 Mac 기기 검사를 별도 작업으로 배정한다.
- 기존 승인 계획과 작업 임대 검증을 사용한다. 연결만으로 실행 권한을 부여하지 않는다. 같은 파일 충돌과 중복 배정을 막고 승인한 커밋·담당 장치·임대·증거를 연결한다.
- 실행 전 임대가 만료되면 대기로 돌리고 실행 중 만료는 확인 필요로 둔다. 다른 기기 작업은 유지한다. 중복 결과와 늦은 응답을 거절하고 정본 run.done만 전체 완료로 사용한다.

### [#4292](https://github.com/chonamdoo/agentflow-desk/issues/4292) 스레드에서 실행 기기 선택·병렬 배정·작업별 결과 확인

§13.25 · ADR-0044 §2.5

experiments/desk-gpui/crates/desk-gpui/src/backend.rs:3431, app/apps/web/src/components/workbench/right-panel.tsx:469, mobile/android/app/src/main/kotlin/com/agentflow/mobile/viewmodel/AppViewModels.kt:2614 에 현재 호스트 경로가 있다. 여러 작업 기기를 고르는 경로는 확인되지 않았다.

- 스레드의 실행 컴퓨터에서 정본 서버와 작업 기기를 구분한다. 연결된 클라우드·Mac의 역할, 선택 가능 여부, 권한, 작업별 대상을 보여 준다.
- 자동 추천과 수동 선택 후 승인할 작업·실행기·전송 범위를 보여 준다. 서버가 허용한 대상만 선택한다. 여러 기기의 진행·결과·확인 필요를 한 스레드에 표시한다.
- 모바일은 기본 탭을 덮고 뒤로 가면 원래 대화로 복귀한다. 기기 하나가 잠들어도 다른 작업은 유지한다. 서버와 끊기면 배정·승인을 잠그고 안내는 한 번만 한다.

### [#4293](https://github.com/chonamdoo/agentflow-desk/issues/4293) 같은 스레드를 다른 기기에서 이어보고 중복 전송과 서버 간 혼선 방지

§13.25 · ADR-0044 §2.4

mobile/ios/Packages/AgentFlowKit/Sources/AgentFlowData/RepositoriesImpl.swift:2087 및 mobile/android/core/network/src/main/kotlin/com/agentflow/mobile/core/network/api/AgentFlowApiService.kt:396 에 세션별 메시지 경로가 있다. 별도 서버 간 자동 복제와 배정한 기기의 결과를 원본 스레드에서 이어 보는 동작은 확인되지 않았다.

- 동일 정본의 권한 있는 다른 기기에서 기존 세션·메시지·할 일·분산 작업 결과를 이어본다. 호스트·프로젝트·세션을 함께 확인하고 이름 또는 세션 ID만으로 다른 서버 기록을 섞지 않는다.
- 스레드를 열면 원본 서버와 마지막 반영 지점을 확인한다. 원본에 연결할 수 없을 때는 허용된 캐시만 읽는다. 초안을 자동 전송하지 않는다. 권한 철회 시 캐시 접근을 차단한다.
- 재접속 때 빠진 이벤트를 반영한다. 중복 이벤트·응답 유실 뒤 재시도·호스트 전환·동일 ID 충돌을 두 기기와 별도 서버로 검증한다. 기존 서버 대화 조회와 실시간 갱신은 재사용한다.

### [#4294](https://github.com/chonamdoo/agentflow-desk/issues/4294) 원격 연결 복구 어댑터를 실제 연결 수명 주기와 연동하고 사용 가능 조건 검증

§13.25 · ADR-0044 §2.4

app/apps/web/src/lib/remote/remote-continuity-adapter.ts:1832 는 웹 진입점 의존 경로 밖이다. Mac desk-protocol/src/remote_continuity.rs:1560, iOS RemoteContinuityAdapter.swift:2536, Android RemoteContinuityAdapter.kt:2061 의 선언과 공개 이외에 제품 진입 경로를 찾지 못했다. 설계 계약 §28의 의도된 노출 제한은 결함으로 처리하지 않는다.

- 정본 계약의 비활성 기본값과 기존 연결 방식을 유지한다. 서버의 사용 가능 표지와 필수 검증이 갖춰지기 전에는 새 연결 항목을 노출하지 않는다.
- 네 플랫폼의 연결 수명 주기에 기존 복구 어댑터를 통합한다. 연결 전환·권한 철회·백그라운드 복귀에서 읽기 재개와 변경 요청의 중복 방지를 분리해 검증한다.
- 네트워크 변경과 중계 단절을 분리해 시험한다. 이전 연결의 늦은 응답으로 다른 서버의 대화나 초안이 덮이지 않게 한다. 자동 재전송과 임의의 권한 확대를 금지한다.

### [#4295](https://github.com/chonamdoo/agentflow-desk/issues/4295) Mac의 실제 네트워크 요청을 G1 배선 검사에서 인식

§13.25 · G1

server-rs/crates/af-desk-server/tests/g1_wiring_gate.rs:1567 에서 missing gpui ("GET", "/api/network")로 3통과 1실패. experiments/desk-gpui/crates/desk-protocol/src/network.rs:739 와 experiments/desk-gpui/crates/desk-gpui/src/backend.rs:14759 에 요청과 호출자가 있다. UI 결함으로 판정하지 않는다.

- 현재 요청 경로와 호출자를 유지한다. URL을 지역 변수에 담아 send_json으로 넘기는 경우의 수집 결과를 확인한다.
- python3 tools/dev-check.py server -p af-desk-server --features test-support --test g1_wiring_gate 를 통과한다. 필수 경로 삭제·검사 완화 없이 실제 누락을 잡는지 대조한다.

### [#4296](https://github.com/chonamdoo/agentflow-desk/issues/4296) Grok 추가 뒤 컴파일이 막힌 서버 통합 시험 두 곳 복구

§13.25 · G3

server-rs/crates/af-desk-server/tests/s8_bundle_3/mcp_filesystem_risk_tier_e2e.rs:327 및 server-rs/crates/af-desk-server/tests/skill_mcp_bridge_e2e.rs:1043 에서 error[E0004] SupportedProvider::Grok not covered. G3의 등록 키 수만으로 동작을 확정할 수 없다.

- 테스트의 두 match에서 Grok의 실제 지원 경계를 반영한다. 유료 호출, 와일드카드 우회, 시험 제외 없이 통합 시험을 컴파일한다.
- af-desk-tools settings-effect-gate --repo-root . --base origin/main --json 및 release-audit-gate로 실제 동작을 다시 확인한다.

### [#4297](https://github.com/chonamdoo/agentflow-desk/issues/4297) 명시적으로 허용한 서버의 원격 중계 연결과 상태 공개 연결

§13.25 · ADR-0044

server-rs/crates/af-desk-server/src/server.rs:1308 에서 비활성 초기화. server-rs/crates/af-remote-relay/src/relay_server.rs:39 에 수신 경로가 있다. server-rs/crates/af-desk-server/src/routes_batch3/connections_capabilities.rs:73 에서 운영 중계 연결과 원격 실행 가능 표지를 확인하지 못했다. #4294와 연계한다.

- 서버에서 허용된 중계로 나가는 연결과 배포 설정을 연결한다. 기본값은 꺼짐으로 두며 사용자 승인과 검증된 세션이 있어야 연결한다.
- 기능 표지와 실행 가능 범위가 실제 연결 상태를 반영해야 한다. 중계 재시작·철회·지원하지 않는 호스트를 점검한다. 명시적으로 허용한 읽기 경로만 열고 요청 범위를 넓히지 않는다.

### [#4298](https://github.com/chonamdoo/agentflow-desk/issues/4298) 기기 권한과 원격 작업 임대 상태를 재시작 후에도 검증

§13.25 · ADR-0044

server-rs/crates/af-protocol/src/hybrid_worker.rs:402 와 :523 에 승인 계획·임대 데이터가 있다. af-desk-db에서 해당 계약을 보존하는 운영 경로를 확인하지 못했다. #4291 및 #4293의 재시작 조건이다.

- 정본 호스트에서 기기 권한·키 세대·복구 티켓의 소비 상태·승인 계획·임대 이력을 보존한다. 비밀키를 일반 DB에 넣지 않는다.
- 서버 재시작·기기 철회·중복 응답·임대 만료를 검증한다. 작업 재실행이나 원래 대화에 중복 결과가 없어야 한다. 기존 저장 경계를 재사용한다.

### [#4299](https://github.com/chonamdoo/agentflow-desk/issues/4299) 원격 QA 경로와 서버의 작업별 권한 검사 일치

§13.25 · ADR-0044

server-rs/crates/af-desk-server/src/encrypted_remote_ingress.rs:723 의 QA 경로 규칙과 server-rs/crates/af-desk-server/src/routes_batch2/automations_github_qa.rs:4256 의 작업별 경로가 다르다. 같은 파일 169행에서 호출자를 확인한다. 비활성 기본값은 유지한다.

- QA 요청의 메서드와 경로를 서버의 실제 작업 생명주기와 대조한다. 필요 경로를 명시하고 검증된 실행 주체를 기존 권한 검사로 전달한다.
- 허가된 작업만 획득·보고·자료 전송이 되는지 확인한다. 다른 작업·기기·범위는 거부한다. 포괄 허용이나 인증 생략을 금지한다.

### [#4300](https://github.com/chonamdoo/agentflow-desk/issues/4300) QA 실행기에 실제 원격 전송과 복구 연결

§13.25 · ADR-0044

server-rs/crates/af-qa-node/src/transport.rs:250 의 EncryptedRemoteTransportStub은 명시적으로 거절한다. server-rs/crates/af-qa-node/src/main.rs:642 의 로컬 실행과 원격 배정은 별개다. #4291의 실제 QA 실행 경로에 필요하다.

- 승인된 기기에서만 기존 작업 실행기의 전송 경로에 원격 어댑터를 연결한다. 기존 직접 연결을 보존한다.
- 임대 획득·시작·상태 갱신·결과 보고·연결 복구를 두 실행 기기로 검증한다. 권한이 사라지면 새 요청을 거절한다. 원본 대화에 결과를 한 번만 반영한다.

### [#4301](https://github.com/chonamdoo/agentflow-desk/issues/4301) 웹에서 연결한 외부 봇의 대화 열기 동작 연결

§13.25

app/apps/web/src/components/connections/external-bots-tab.tsx:948 은 onOpenRoom이 없으면 비활성화한다. app/apps/web/src/components/connections/connections-hub.tsx:2064 에 전달하는 함수가 app/apps/web/src/routes/settings.tsx:281 및 app/apps/web/src/routes/channels.tsx:19 에서 빠졌다.

- 연결 설정의 외부 봇에서 접근 권한이 있는 대화로 이동한다. 연결된 대화가 여럿이면 대상을 고른다.
- 대화 없음·접근 제한·서버 끊김 때는 열 수 없는 이유를 안내한다. 대화를 열어도 메시지를 보내지 않는다.

### [#4302](https://github.com/chonamdoo/agentflow-desk/issues/4302) Mac에서 외부 봇의 참여 코드 입력과 등록 연결

§13.25

experiments/desk-gpui/crates/desk-protocol/src/connections.rs:310 의 pair_external_bot은 프로토콜 시험에 호출이 있다. experiments/desk-gpui/crates/desk-gpui/src/main.rs:28515 와 experiments/desk-gpui/crates/desk-gpui/src/connections_hub.rs:802 에서 발급·해제 외 등록 호출은 찾지 못했다.

- 설정의 외부 봇 탭에서 이미 있는 참여 코드 발급과 코드로 등록하는 동작을 분리한다. 등록할 대상을 확인하고 기존 등록 함수를 호출한다.
- 코드 만료와 중복 등록을 검증한다. 성공 후 목록을 갱신한다. 도구 권한은 자동으로 늘리지 않는다.

### [#4303](https://github.com/chonamdoo/agentflow-desk/issues/4303) Mac 공용 부품의 식별자를 피처맵 두 검사에서 일관되게 수집

§13.25 · 검사 도구

기준 1aeb9e541a의 .agent-flow/checks/control-desk-sync.sh:199 에서 본문 21건 및 요약 중 6건을 인식하지 못했다. 원본에는 experiments/desk-gpui/crates/desk-gpui/src/overview_rail.rs:1276 및 experiments/desk-gpui/crates/desk-gpui/src/project_header_bar.rs:191 등 21종 문자열이 있고 Rust 검사에서는 통과한다. UI 기능 21건 누락으로 계산하지 않는다.

- 실제 화면의 공용 부품 호출과 ID 전달을 따라 두 검사 결과를 대조한다. 단순 문자열만으로 등록하거나 기존 참조를 지우지 않는다.
- sh .agent-flow/checks/control-desk-sync.sh 와 af-feature-map-check --repo-root . 를 실행한다. 실제 식별자 변경은 두 도구에서 검출되는지 확인한다.

### [#4304](https://github.com/chonamdoo/agentflow-desk/issues/4304) 배포용 피처맵의 오래된 Mac 확인 버튼 참조 교체

§13.25 · 배포 번들

skills/desk/control-desk/1.0.5/references/desk-feature-map.md:16 에 header-confirm-bell-btn이 남았다. Rust와 동기화 검사가 모두 실패한다. experiments/desk-gpui/crates/desk-gpui/src/task_pane.rs:342 의 sidebar-nav-confirm과 현재 피처맵이 연결된다.

- 현재 Mac의 확인 진입점에 맞게 다음 control-desk 번들 요약과 잠금 정보를 배포 절차에 따라 갱신한다. 과거 버전의 다이제스트는 보존한다.
- 새 버전의 요약에 af-feature-map-check --repo-root . --feature-map <새 참조 경로>를 실행한다. 현재 앱에서 확인 목록으로 이동하는지 검증한다.

### [#4643](https://github.com/chonamdoo/agentflow-desk/issues/4643) 첫 실행 온보딩 전체 화면

[Mac 시안](Nara-설정-비교.html?platform=mac&layout=b&screen=onboardTools) · [웹 시안](Nara-설정-비교.html?platform=web&layout=b&screen=onboardTools) · [휴대폰 웹 시안](Nara-설정-비교.html?platform=phone&device=web&layout=b&screen=onboardTools)

| 화면 | 상태 | 누를 수 있는 동작 |
| --- | --- | --- |
| 도구 연결 | 확인 중, 준비됨, 로그인 필요, 깨진 설치, 미설치, 확인 실패 | 도구 줄 펼치기, 명령 복사, 터미널에서 열기, 다시 확인 |
| 음성과 알림 (웹) | 꺼짐, 켜짐 | 답변 읽어 주기, 브라우저 알림 |
| 첫 프로젝트 | 없음, 추가됨, 저장 실패 | 프로젝트 추가, 시작하기, 다시 시도 |
| 다시 열기 | 설정에서 진입 | 닫기, `Esc` |

- Mac은 두 단계다. Mac 알림 설정은 웹 전용이고 답변 읽어 주기를 지원하지 않는다. 받아쓰기는 처음 쓸 때 권한을 묻는다. 그래서 Mac에는 음성과 알림 단계를 두지 않는다.
- 웹은 음성과 알림을 포함해 세 단계다.
- 역할별 모델 카드는 온보딩에 두지 않고 설정의 모델 화면에 둔다.
- 저장에 실패해도 자동으로 다시 저장하지 않는다. 사용자가 다시 시도를 누른다.
- `node docs/design/nara/check-feature-links.mjs onboarding`에서 크기·테마·상태 조합 126개와 키보드 조작 12개를 확인했다.
