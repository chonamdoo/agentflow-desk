# 모델별 모드와 대화 인계

2027-01-01 · D07, D16, D17 · [모드별 시안](design-system.html?part=modelModes) · [모델 목록](Nara-설정-비교.html?screen=modelModes&modeCase=list&platform=web&layout=b) · [피처맵 §13.41](../../qa/desk-feature-map.md#1341-입력창과-모델별-모드)

입력창과 모델 선택 화면은 같은 선택을 보여 준다. 현재 계정·모델·연결된 실행 도구가 확인한 조합을 쓴다. 시안의 계정·모델과 이용 조건은 예시다. 제품의 지원 목록이나 요금표로 사용하지 않는다.

## 모바일 크기에서의 표시

2027-01-01 13:51 KST에 확정한 변경이다. 공식 입력창과 색을 유지한다. 16:21에 추가한 D17 조건에서 계정 배지와 도구를 ＋로 옮긴다. 참고 화면의 버튼을 새로 추가하지 않는다. [모바일 앱](Nara-설정-비교.html?platform=phone&layout=a&screen=accountBadge&acctCase=multi&acctProvider=claude&size=320x480) · [모바일 웹](Nara-설정-비교.html?platform=mobileWeb&screen=modelModes&modeCase=list&size=390x844) · [두 칸](Nara-설정-비교.html?platform=phone&layout=b&screen=modelModes&modeCase=ultra&size=860x720)

| 사용 중인 배치 | 입력창과 선택기 | 전환 시 확인 |
|---|---|---|
| iPhone·Android·모바일 웹의 한 칸, 좁은 웹 | Ultracode 표시, 아이콘, 검색 결과, 스위치, 도움말, 읽기 이름을 숨긴다. Fast는 해당 모델의 지원 범위에 따라 유지한다. | 320×480에서 ＋로 모델·계정을 연다. 568×320으로 넓혀도 같은 계정과 입력한 문장이 남아야 한다. |
| 펼친 화면의 두 칸·세 칸, Mac과 데스크톱 웹 | 지원이 확인된 경우에만 Ultracode를 보여 준다. 같은 계정이 여러 개면 약자와 번호로 구분한다. | 폭 859 → 860 → 1180에서 초안과 저장한 선택을 유지한다. 높이가 480 미만인 휴대폰은 한 칸을 유지한다. |
| 다른 계정이나 모델로 변경 | 이전 모드가 새 대상에도 쓰인다고 가정하지 않는다. 다른 제공자로 바뀌면 대화 안에 인계 상태를 보여 준다. | 적용 전 닫기, 적용 후 인계 취소, 초안을 지우고 즉시 변경 취소, 같은 제공자 안에서 계정만 바꾸기를 확인한다. |

표시 범위는 [공통 배치 판단](system/layout.js)의 한 칸 기준을 따른다. 데스크톱 웹의 좁은 창은 같은 함수에서 `compact`인 한 칸이다. 두 화면 분할은 펼친 두 영역을 모두 쓸 수 있는지 먼저 본다. 크기만 바꿔서 새 모드를 켜거나 기존 선택을 해제하지 않는다. 작아진 화면에서 저장하지 않은 선택이 뜻하지 않게 적용되지 않도록 현재 확정값을 보존한다. 화면 밖에서 진행 중인 작업, 사용량과 승인 요청은 계속 확인할 수 있어야 한다. [팀 기록 누락 보고](https://github.com/chonamdoo/agentflow-desk/issues/4944)가 있어 모드를 선택했다는 사실만으로 팀 실행이나 전체 사용량 집계를 확정하지 않는다.

## 입력할 공간을 먼저 남긴다

[D17 · 대표 PM](Nara-설정-비교.html?screen=pmWorkTasks&pmDemo=results&platform=phone&layout=a&size=320x480) · [작업 담당자](Nara-설정-비교.html?screen=pmWorkTaskDetail&pmTask=slice-poster&platform=mobileWeb&layout=a&size=320x480) · [Fast](Nara-설정-비교.html?screen=modelModes&modeCase=fast&platform=phone&layout=a&size=400x720) · [입력창 사례](design-system.html?part=composer)

[공통 입력창](composer.js)이 안쪽 여백을 뺀 **실제 너비**를 잰다. 기종과 대화 이름별로 규칙을 늘리지 않는다. 수치는 [크기 토큰](system/tokens/size.css)에서 가져온다.

| 넓은 순서 | 입력창에 보이는 것 | 다른 기능에 접근하는 곳 |
|---|---|---|
| 전체 | ＋, 메시지, 모델과 모드, 말하기, 보내기 | ＋는 바로 첨부를 연다. |
| 이름을 접은 상태 | 긴 이름을 아이콘과 선택 표시로 줄인다. | 모델 버튼의 읽기 이름과 선택 화면에서 상태를 확인한다. |
| 말하기를 접은 상태 | ＋, 메시지, 모델, 보내기 | ＋에서 첨부와 말하기를 연다. |
| 필수만 표시 | ＋, 메시지, 보내기 | ＋에서 첨부, 현재 모델·계정과 지원 모드, 말하기를 연다. |

- 한 줄 배치는 메시지 150px와 양 끝 버튼을 먼저 확보한다. 각 도구에 48px와 실제 간격을 남긴다. 계정 배지가 있으면 모델에 32px를 추가로 남긴다. 일반 모델과 배지를 같은 폭으로 가정하면 계정이 긴 사례에서 글이 밀린다.
- 모드 이름은 최대 148px까지 예약할 수 있을 때만 펼친다. 지원 여부를 뜻하는 이름을 감춘 뒤에도 ＋ 또는 모델 선택에서 확인한다. 모바일 Ultracode 제외 규칙은 그대로 적용한다.
- 입력 전에는 ‘메시지 입력’을 한 줄로 보인다. 대화 상대는 대화 제목과 입력칸의 읽기 이름으로 구분한다. 초안은 줄을 바꿔 세 줄, 높이 400px 이하는 두 줄까지 보인다. 더 쓰면 입력칸 안에서 스크롤한다. 한글 조합 중에도 공간 확보를 위해 입력한 글을 자르지 않는다.
- 낮은 데스크톱 창은 높이 640px 이하, 입력창 폭 560px 미만에서 긴 계정명을 접는다. 모델 정보는 선택 화면에서 읽는다.
- 크기 변경으로 초안을 지우거나 계정과 모드를 바꾸지 않는다. 열린 도구가 다시 본래 위치에 놓이면 도구 목록을 닫는다. 녹음 허용·거부, 첨부 취소와 말하기 취소는 메시지 발송과 구분한다.

**비교 근거** 320px Android에서 모델 이름을 고정하면 안내가 두 글자씩 줄을 바꾸고 끝이 잘렸다. 입력 높이만 늘리면 대화 본문이 줄어든다. 필수만 남긴 시안은 입력 폭이 180px이고 나머지 도구를 여는 데 한 번 더 눌러야 한다. 이 비용은 좁은 입력창에 한정한다.

## 사용자가 구분해야 하는 것

| 구분 | 선택 기준 | 표시와 안내 |
|---|---|---|
| 응답 속도 | 기본 또는 현재 제공되는 속도 등급 한 개 | Fast는 속도계로 표시한다. 등급이 하나면 스위치, 두 개 이상이면 한 개만 선택한다. 기본으로 돌아갈 수 있다. 바꾸기 전에 추가 사용량 가능성을 읽을 수 있다. |
| 작업 분담 | 지원과 사용 권한이 확인된 경우에만 독립적으로 켠다 | Ultracode는 작업이 나뉘는 아이콘으로 표시한다. 여러 작업에 따른 추가 사용량을 알린다. 한 번 켰다고 매번 병렬 작업을 보장하지 않는다. |
| 추론 강도 | 해당 모델의 별도 강도 목록을 따른다 | 속도나 작업 분담을 바꾸면서 암묵적으로 바꾸지 않는다. 도구가 두 옵션을 묶어 바꾼다면 영향을 먼저 표시한다. |
| 실행 권한 | 현재 대화·프로젝트·소유자 상한을 따른다 | 모드 때문에 쓰기·배포·외부 발송 권한이 넓어지지 않는다. [권한 시안](Nara-설정-비교.html?screen=permissionScope&platform=web&layout=b)과 기존 피처맵 694행을 함께 본다. |

[Codex 속도 옵션](https://developers.openai.com/codex/speed/)은 모델과 이용 환경에 따라 제공 범위가 다르다. [Claude Code의 작업 분담](https://code.claude.com/docs/en/workflows)과 [Claude Code의 빠른 응답](https://code.claude.com/docs/en/fast-mode)은 목적과 사용 조건이 다르다. 제공자 이름 하나로 지원 여부를 결정하면 같은 제공자의 다른 모델이나 계정에서 잘못된 선택을 보여 줄 수 있다.

## 화면과 상태 전이

같은 모드 이름이라도 계정이 달라지면 제공 여부, 비용 조건과 접근 권한이 달라질 수 있다. 지원 범위를 확인하기 전에는 새 선택을 활성화하지 않는다.

1. **입력창**에서 사용 중인 모드는 글자·체크·강조색으로 표시한다. 표시할 수 있는 모드는 좁은 입력창에서 아이콘과 체크로 접는다. 버튼 이름과 모델 목록에서는 해당 모드의 이름과 상태를 읽을 수 있다.
2. **모델 목록**에서 제공자 옆에 사용 가능한 모드를 표시한다. 검색은 모델·제공자·모드 이름을 받는다. 기본만 사용하는 모델은 이름 옆에 빈 배지를 두지 않는다.
3. **상세**에서 계정을 고르면 지원 범위를 다시 확인한다. 기본·속도·작업 분담을 고른 뒤 적용한다. 적용 전 뒤로 가거나 닫으면 선택을 버리고 대화와 초안을 그대로 둔다.
4. **전환**에서 다른 계정이나 모델로 바꾸면 추가 비용이 드는 이전 선택을 자동으로 켜지 않는 안을 권한다. 다음 메시지에 적용할 값을 미리 보여 준다. 같은 대상의 선택은 유지한다.
5. **인계**는 대화 이력이 있는 상태에서 제공자가 달라질 때만 보여 준다. 모드만 바꾸거나 같은 제공자로 바꾸면 새 인계가 생기지 않는다. [변경 취소와 실패](Nara-설정-비교.html?screen=modelHandoff&handoff=failed&platform=web&layout=b)에서 이전 선택과 초안을 복원한다. 복원 시 권한이 사라졌다면 중단 이유를 먼저 알린다.
6. **전송**은 사용자가 별도로 시작한다. 모드 변경이나 재확인 자체로 메시지를 전송하지 않는다. 이미 실행 중인 작업은 이전에 보낸 조건을 그대로 보여 준다. 실행 환경이 중간 변경을 요구하면 다음 요청에서 적용되는 시점을 명시한다.

| 상태 | 시안 | 확인 기준 |
|---|---|---|
| 꺼짐과 사용 중 | [Fast 끔](Nara-설정-비교.html?screen=modelModes&modeCase=fastOff), [켬](Nara-설정-비교.html?screen=modelModes&modeCase=fast), [Ultracode 끔](Nara-설정-비교.html?screen=modelModes&modeCase=ultraOff), [켬](Nara-설정-비교.html?screen=modelModes&modeCase=ultra) | 색만으로 구별하지 않는다. |
| 선택 | [목록](Nara-설정-비교.html?screen=modelModes&modeCase=list), [속도](Nara-설정-비교.html?screen=modelModes&modeCase=speed), [분담](Nara-설정-비교.html?screen=modelModes&modeCase=workflow), [동시 지원 예시](Nara-설정-비교.html?screen=modelModes&modeCase=multiple) | 두 옵션을 함께 설정할 수 있다는 근거가 있을 때만 둘 다 보인다. |
| 기본과 제한 | [기본](Nara-설정-비교.html?screen=modelModes&modeCase=basic), [확인 중](Nara-설정-비교.html?screen=modelModes&modeCase=checking), [권한 필요](Nara-설정-비교.html?screen=modelModes&modeCase=denied) | 확인 중에는 적용을 막고 권한이 없으면 이유를 적는다. |
| 실패와 전환 | [재확인](Nara-설정-비교.html?screen=modelModes&modeCase=failed), [사용 중단](Nara-설정-비교.html?screen=modelModes&modeCase=disabled), [변경](Nara-설정-비교.html?screen=modelModes&modeCase=changing) | 재시도는 글자 버튼이다. 다음 적용값을 보여 주고 이전 모드가 몰래 켜지지 않아야 한다. |

## 제품 대조와 결정 근거

2027-01-01 main `1a4ca4daee`과 시안 기준 `cd741a3c06`의 아래 경로를 확인했다. 도구를 호출하거나 유료 계정을 사용하지 않았다. 운영 계정에서 전달·반영되는 끝까지의 동작은 [미확인]이다.

| 대상 | 코드에서 확인한 범위 | 개발 전에 확인할 차이 |
|---|---|---|
| 서버 | [속도 목록 읽기](../../../server-rs/crates/af-desk-server/src/providers/codex.rs#L2103), [실행 인수](../../../server-rs/crates/af-desk-server/src/providers/codex.rs#L1246), [빠른 응답 지원 확인](../../../server-rs/crates/af-desk-server/src/providers/claude.rs#L3256), [설정 반영](../../../server-rs/crates/af-desk-server/src/providers/claude.rs#L2125) | `serviceTiers`는 속도 등급이다. Ultracode 전용 지원 정보·실행 요청·반영 결과는 찾지 못했다. 이를 속도 등급으로 보내지 않는다. |
| 웹·모바일 웹 | [활성 등급](../../../app/apps/web/src/components/composer/model-picker/trigger.tsx#L114), [선택](../../../app/apps/web/src/components/composer/model-picker/option-rows.tsx#L285), [모델 변경](../../../app/apps/web/src/components/composer/model-picker/logic.ts#L243) | 기존 선택이 새 모델에서도 유효하면 유지할 수 있다. 새 시안의 기본 복귀와 다르다. |
| Mac | [선택값 확인](../../../experiments/desk-gpui/crates/desk-gpui/src/model_picker.rs#L833), [표시 조건](../../../experiments/desk-gpui/crates/desk-gpui/src/model_picker.rs#L891) | 속도 정보가 없을 때 처리와 현재 모델·계정이 바뀔 때 복귀를 확인한다. |
| iPhone | [입력창](../../../mobile/ios/Packages/AgentFlowKit/Sources/AgentFlowFeatures/ComposerActionRow.swift#L66), [모델 선택](../../../mobile/ios/Packages/AgentFlowKit/Sources/AgentFlowFeatures/ComposerModelPicker.swift#L53) | 화면 회전 중 선택 보존과 승인·사용량 안내의 가림을 확인한다. |
| Android | [입력창](../../../mobile/android/app/src/main/kotlin/com/agentflow/mobile/ui/components/UnifiedChatComposer.kt#L776), [모델 선택](../../../mobile/android/app/src/main/kotlin/com/agentflow/mobile/ui/components/ChatModelPickerSheet.kt#L1209) | 계정 변경 후 이전 결과가 늦게 돌아올 때 새 선택을 덮지 않는지 확인한다. |

**권고** — 지원 여부를 같은 정보에서 읽는 방식은 확신이 높다. 제공자별 고정 목록은 처음 만들기 쉽지만 계정별 허용 범위와 모델 교체에 취약하다. 모델·계정·설치 환경을 구분하면 확인 상태와 실패 처리가 필요해도 잘못된 옵션을 줄인다. 영향 범위는 선택기, 입력창, 전송 직전 검사, 기록 복원이다.

**추가 비용 선택의 유지** — 확신은 중간이다. 같은 속도를 계속 쓰면 반복 선택이 줄지만 다른 계정에도 비용이 이어질 수 있다. 새 대상에서는 기본으로 시작하고 취소하면 복원하는 안이 비용을 예측하기 쉽다. 사용자가 계정별 기본값을 명시적으로 저장하는 기능을 채택하면 저장 범위와 표시를 다시 검토한다. 이번 변경은 시안에 한정한다.

## 계정이 바뀌거나 선택을 적용할 수 없을 때

[계정과 모델](Nara-피처맵.html?feature=F805) · [실패와 복구](Nara-피처맵.html?feature=F1151) · [#4849](https://github.com/chonamdoo/agentflow-desk/issues/4849)

[현재 선택](Nara-설정-비교.html?screen=accountBadge&platform=phone&size=320x480&layout=a&acctCase=multi&acctOpen=1)은 ‘적용’을 눌러 확인되기 전까지 유지한다. [기기 상태](Nara-피처맵.html?feature=F804)에는 실행 호스트만 표시한다. 트래픽이나 사용량을 확인하는 화면으로 계정을 전환하지 않는다.

| 상황 | 화면에서 보이는 이유 | 사용자가 할 수 있는 일 |
|---|---|---|
| [계정 연결이 끊김](Nara-설정-비교.html?screen=accountBadge&platform=web&acctOpen=1&acctCase=disconnected) | 다시 로그인해야 한다. | 다른 계정을 고르거나 로그인 후 다시 확인한다. |
| [삭제됨](Nara-설정-비교.html?screen=accountBadge&platform=web&acctOpen=1&acctCase=removed) | 고른 계정이 목록에서 사라졌다. | 남은 계정에서 직접 고른다. |
| [사용 중지](Nara-설정-비교.html?screen=accountBadge&platform=web&acctOpen=1&acctCase=paused) | 목록에 있으나 사용할 수 없다. | 다른 계정을 고르거나 취소한다. |
| [다른 곳에서 변경](Nara-설정-비교.html?screen=accountBadge&platform=web&acctOpen=1&acctCase=changed) | 적용하려던 기준이 바뀌었다. | 최신 계정을 확인한 뒤 다시 고른다. |
| [작업 중](Nara-설정-비교.html?screen=accountBadge&platform=web&acctOpen=1&acctCase=busy) | 진행 중인 작업 때문에 전환이 잠겼다. | 선택기를 닫고 작업이 끝난 뒤 바꾼다. |
| [오프라인](Nara-설정-비교.html?screen=accountBadge&platform=web&acctOpen=1&acctCase=offline) | 서버가 계정 상태를 확인할 수 없다. | 연결한 다음 다시 연다. |

계정 변경과 제공자 변경을 구분한다. 이전 대화의 인계가 필요한지 먼저 확인한다. 선택을 둘러보거나 취소할 때는 인계를 시작하지 않는다. 초안과 첨부 파일은 원래 대화에 남긴다.
