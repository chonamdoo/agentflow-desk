# 서버가 다시 켜졌을 때

[시작점](START.md) · [결정과 버전](DECISIONS.md) · [설정과 대화 사례](design-system.html?part=recovery) · [피처맵](Nara-피처맵.html?feature=F1261) · [팀의 중단과 사용량](TEAM-WORK.md) · [#4952](https://github.com/chonamdoo/agentflow-desk/issues/4952)

**서버가 꺼져 끊긴 일은 이어 간다. 사용자가 멈춘 일은 멈춘다.** [계약 §30.9](../../../design/SPEC/CONTRACTS.md)와 [ADR-0041 §7](../../adr/0041-representative-pm-autonomous-orchestration.md)이 기준이다. main `da6736179f`에서 외부 작업과 중복 실행 조건을 확인했다. 이 문서는 사용자가 보는 상태와 점검 경로를 정리한다. 실제 서버를 끄거나 모델을 호출한 결과는 아니다.

## 1. 설정에서 찾기

| 의미 | 설정 위치 | 값과 변경 결과 |
| --- | --- | --- |
| 일시 오류 | [대화](Nara-설정-비교.html?screen=conversation&platform=web&layout=b) | 서버가 바쁘거나 잠시 끊겼을 때 재시도한다. |
| 계정 한도 해제 | [대화 → 한도가 풀리면](Nara-설정-비교.html?screen=limitPolicy&platform=web&layout=b) | 직접 계속·알림만·자동으로 계속을 구분한다. 실패한 턴의 예약에만 적용한다. |
| 서버 재시작 | [작업 흐름 → 서버에서 실행](Nara-설정-비교.html?screen=recovery&platform=web&layout=b&recoveryCase=settings) | 소유자만 `sessions.continueAfterRestart`를 바꾼다. 정상 설정에 키가 없으면 켜짐이다. 끄면 [대기 예약](Nara-설정-비교.html?screen=recovery&platform=web&layout=b&recoveryCase=closeQueue)을 닫는다. 다시 켜도 닫힌 예약을 되살리지 않는다. |
| 실행할 제공자 팀 수 | [같은 설정](Nara-설정-비교.html?screen=recovery&platform=phone&layout=a&size=320x480&recoveryCase=settings) | `sessions.teamTurnLimit`은 정수 1~8개, 기본 4개다. 팀을 시작할 때 확인한다. 이미 일하는 팀을 끊지 않는다. |

웹·Mac은 ‘작업 흐름’, Android는 ‘작업’, iPhone은 ‘작업 흐름과 에이전트’에서 같은 설정을 쓴다. 메뉴 배치는 시안 제안이다. 서버에 적용되는 설정을 한 곳에서 찾기 쉽다. 대화에서 바로 바꾸려면 한 단계 더 이동한다. 대화 메뉴에 같은 스위치를 두면 적용 범위를 잘못 이해하거나 두 화면이 다른 값을 보여 줄 수 있다.

- [지원하지 않음](Nara-설정-비교.html?screen=recovery&platform=web&layout=b&recoveryCase=legacy)은 해당 행을 숨긴다. [하나만 지원](Nara-설정-비교.html?screen=recovery&platform=web&layout=b&recoveryCase=turnOnly)하면 나머지 행을 숨긴다. 지원하는 키를 따로 판별하는 방법은 서버 응답과 함께 확정해야 한다.
- [형식 오류](Nara-설정-비교.html?screen=recovery&platform=web&layout=b&recoveryCase=invalid)는 자동 재시작을 꺼 둔다. [읽기 실패](Nara-설정-비교.html?screen=recovery&platform=web&layout=b&recoveryCase=pending)는 확인 전까지 자동 시작을 보류한다. 기본 켜짐을 임시로 표시하지 않는다.
- [읽기 전용](Nara-설정-비교.html?screen=recovery&platform=web&layout=b&recoveryCase=readonly)과 [저장 중](Nara-설정-비교.html?screen=recovery&platform=web&layout=b&recoveryCase=saving)은 누르지 못하게 한다. [권한 거절](Nara-설정-비교.html?screen=recovery&platform=web&layout=b&recoveryCase=denied) 또는 [잘못된 수](Nara-설정-비교.html?screen=recovery&platform=web&layout=b&recoveryCase=badLimit)이면 이전 값을 유지한다. 계약상 응답은 각각 `403 owner_required`와 `400 invalid_settings_patch`다.

## 2. 중복 없이 이어 가는 순서

~~~mermaid
flowchart TD
  A[서버 기동] --> B{의도한 중단인지 확인}
  B -->|의도한 중단| H[범위 유지]
  B -->|작업 중 단절| C[이번에 끊긴 일마다 한 번 접수]
  C --> E{승인·외부 행동·정지·설정·출처 확인}
  E -->|제외| F[사유를 표시하고 자동 시작 닫기]
  E -->|통과| G{설정과 종료 수를 알며 남은 실행이 0개인가}
  G -->|아니요| W[대기와 상태 조회]
  W --> E
  G -->|예| J{먼저 온 사용자 글이 있는가}
  J -->|있음| K[기존 예약 닫고 그 글부터]
  J -->|없음| L[빈자리와 횟수 확인]
  L -->|시작| M[조건 재확인 후 새 턴과 접수 기록]
  M --> N[끝난 일 확인 후 남은 일만]
  N --> O[대화에 한 줄 표시]
~~~

1. `running`·`starting` 중 서버가 꺼져 끊긴 턴을 `interrupted`로 분류한다. 사람이 멈췄거나 한도로 멈췄다면 `server_restarted`로 덮어쓰지 않는다. 기록 실패 때는 중단 성공을 표시하지 않는다.
2. 이전 실행이 없다는 검사는 수동, 자동, PM 깨우기, 줄 선 말 모두에 적용한다. [다시 확인하기](Nara-설정-비교.html?screen=recovery&platform=web&layout=b&recoveryCase=checking)는 조회만 한다. [다시 멈추기](Nara-설정-비교.html?screen=recovery&platform=web&layout=b&recoveryCase=remaining)는 새 중단 요청을 보낸다. 프로세스 수를 모르는 동안은 기다린다.
3. 빈자리가 생기면 5초 간격으로 하나씩 시작한다. 5분 안에 세 번 이어 한 뒤 다시 끊기면 [직접 이어 하기](Nara-설정-비교.html?screen=recovery&platform=web&layout=b&recoveryCase=presses)만 허용한다. 실패한 시작도 센다. 닫힌 예약은 시간이 지나도 열리지 않는다.
4. 같은 대화에서 시작 조건, 예약 상태, 시작 횟수, 새 턴을 한 번에 기록한다. CLI 실행 직전에 중단과 정지를 다시 확인한다. 이전 도구 승인은 만료한다. 사용자나 기기의 현재 권한과 기존 권한 중 좁은 범위를 적용한다.
5. 기다리는 사용자 글이 먼저라면 원문을 보낸다. 없으면 마지막으로 접수한 글과 진행 상황을 확인하라는 안내를 쓴다. 서버가 넣은 말은 사용자의 새 지시나 승인처럼 표시하지 않는다. 자동 시작은 보낸 사용자 말풍선을 복제하지 않는다.
6. 시작 전인 대기 글을 버려도 복구 목록에서 이전의 끊긴 일은 유지한다. 같은 대화는 한 번만 표시한다. 사람이 이어 하기를 접수하거나 새 턴이 시작되거나 보관하면 뺀다. 완료 검사 연쇄와 옛 한도 예약을 다시 열지 않는다.

## 3. 상황마다 보이는 문장과 동작

| 상황 | 화면 | 실행과 확인 |
| --- | --- | --- |
| 자동으로 재개 | [대화](Nara-설정-비교.html?screen=recovery&platform=web&layout=b&recoveryCase=continued), [PM](Nara-설정-비교.html?screen=recovery&platform=web&layout=b&recoveryCase=pm), [봇](Nara-설정-비교.html?screen=recovery&platform=web&layout=b&recoveryCase=bot) | `continued_after_restart`를 한 줄 남긴다. 새로 적은 메시지와 구분한다. |
| 아직 시작 전 | [확인 중](Nara-설정-비교.html?screen=recovery&platform=web&layout=b&recoveryCase=reading), [자리 대기](Nara-설정-비교.html?screen=recovery&platform=web&layout=b&recoveryCase=waiting) | `waiting_to_continue_after_restart`로 표시한다. 접수와 시작을 구분한다. |
| 자동 시작 제외 | [기기 연결 해제](Nara-설정-비교.html?screen=recovery&platform=web&layout=b&recoveryCase=removed), [계정](Nara-설정-비교.html?screen=recovery&platform=web&layout=b&recoveryCase=account)·[제공자](Nara-설정-비교.html?screen=recovery&platform=web&layout=b&recoveryCase=provider) 변경, [첨부 없음](Nara-설정-비교.html?screen=recovery&platform=web&layout=b&recoveryCase=missing), [권한 부족](Nara-설정-비교.html?screen=recovery&platform=web&layout=b&recoveryCase=blocked) | `not_continued_after_restart`의 `data.reason`을 사람이 이해할 말로 쓴다. 단추를 다시 눌러도 권한을 재검사한다. |
| 사용자 중단과 정책 | [정지](Nara-설정-비교.html?screen=recovery&platform=web&layout=b&recoveryCase=emergency), [프로젝트](Nara-설정-비교.html?screen=recovery&platform=web&layout=b&recoveryCase=project), [보관](Nara-설정-비교.html?screen=recovery&platform=web&layout=b&recoveryCase=archived), [해제](Nara-설정-비교.html?screen=recovery&platform=web&layout=b&recoveryCase=cleared) | 멈춘 범위를 유지한다. 해제만으로 자동 시작하지 않는다. 삭제한 대화는 표시하지 않는다. |
| 새 말이 먼저 도착 | [새 말](Nara-설정-비교.html?screen=recovery&platform=web&layout=b&recoveryCase=replaced), [대기 글](Nara-설정-비교.html?screen=recovery&platform=web&layout=b&recoveryCase=queued) | 기존 예약이 닫히고 새 말이 한 번만 시작된다. 닫힌 예약에 이어 하기 단추를 두지 않는다. |
| 사람의 답 대기 | [열린 질문](Nara-설정-비교.html?screen=recovery&platform=web&layout=b&recoveryCase=waitingAnswer), [도구 승인](Nara-설정-비교.html?screen=recovery&platform=web&layout=b&recoveryCase=approval), [비밀 값](Nara-설정-비교.html?screen=recovery&platform=web&layout=b&recoveryCase=secret) | 작업 질문은 그대로 열어 둔다. 이전 도구 승인과 민감한 값을 재사용하지 않는다. |
| 팀 | [PM만 중지](Nara-설정-비교.html?screen=recovery&platform=web&layout=b&recoveryCase=worker), [리더](Nara-설정-비교.html?screen=recovery&platform=web&layout=b&recoveryCase=team), [팀원 승인 대기](Nara-설정-비교.html?screen=recovery&platform=web&layout=b&recoveryCase=teamApproval), [팀 한도](Nara-설정-비교.html?screen=recovery&platform=web&layout=b&recoveryCase=cost) | 중단한 범위만 유지한다. 끝난 팀원을 다시 시작하지 않는다. 사용량 합계를 이어서 센다. 사용자가 한도를 추가하면 그때 새로 센다. |
| 개발 실행 | [다시 연결](Nara-설정-비교.html?screen=recovery&platform=web&layout=b&recoveryCase=attached) | 이미 살아 있는 `af` run에 붙는다. 두 번째 `af start`를 만들지 않는다. |
| 외부 발송을 맡긴 PM 작업 | [발송 여부 미확인](Nara-설정-비교.html?screen=recovery&platform=web&layout=b&recoveryCase=sendCheck) | `send_check`에서 실제 결과를 묻는다. 안 보냈다고 답해도 발송 권한이 생기지 않는다. |
| 봇·루틴의 외부 작업 | [시도함](Nara-설정-비교.html?screen=recovery&platform=web&layout=b&recoveryCase=botEffect), [결과 불명](Nara-설정-비교.html?screen=recovery&platform=web&layout=b&recoveryCase=botUncertain), [변경 가능한 외부 도구](Nara-설정-비교.html?screen=recovery&platform=web&layout=b&recoveryCase=routineEffect) | `external_effect`로 닫고 루틴에 `NEEDS_YOU`를 표시한다. 성공 기록이 있어도 이어 하기 단추는 없다. 기록을 확인한 사람이 새로 요청한다. |
| 예약·자동화 | [실행 중이던 건](Nara-설정-비교.html?screen=recovery&platform=web&layout=b&recoveryCase=schedule), [지난 시각](Nara-설정-비교.html?screen=recovery&platform=web&layout=b&recoveryCase=missed), [자동화](Nara-설정-비교.html?screen=recovery&platform=web&layout=b&recoveryCase=routine) | 진행 중이던 요청의 출처와 무인 상한을 유지한다. 대화 턴이 없다면 끊긴 실행에 `resumed_from`으로 한 번만 연결한다. 지난 시각을 다시 실행하지 않는다. |

봇의 답이 저장되기 전에 끊겼다면 다음 기록을 먼저 대조한다. 하나라도 해당하면 `external_effect`로 닫는다. 예약 작업은 `NEEDS_YOU`로 둔다. 결과를 확인하기 전에는 같은 일을 다시 맡기지 않는다.

| 기록 | 조치 |
| --- | --- |
| 외부 효과가 있는 단계 | `bot_run_steps.side_effect = 1`인 단계에 시도가 하나라도 있으면 [성공한 경우](Nara-설정-비교.html?screen=recovery&platform=web&layout=b&recoveryCase=routineSent)도 제외한다. 실행 ID가 없는 [답 ID만 남은 시도](Nara-설정-비교.html?screen=recovery&platform=web&layout=b&recoveryCase=botTurnKey)도 `bot_tool_intents.turn_key`에서 찾는다. |
| 직접 호출 | 하나라도 `RELEASED`가 아니면 제외한다. [예약한 호출](Nara-설정-비교.html?screen=recovery&platform=web&layout=b&recoveryCase=botReserved), [결과 불명](Nara-설정-비교.html?screen=recovery&platform=web&layout=b&recoveryCase=botUncertain), [정산 후 중단](Nara-설정-비교.html?screen=recovery&platform=web&layout=b&recoveryCase=botSettled) 모두 같다. 모든 호출의 [전송 전 취소](Nara-설정-비교.html?screen=recovery&platform=web&layout=b&recoveryCase=botReleased)를 확인하고 다른 제한도 없을 때만 이어 갈 수 있다. |
| 변경 가능한 외부 도구 | `mutating_requires_approval` 도구를 붙여 시작한 기록이 [있으면](Nara-설정-비교.html?screen=recovery&platform=web&layout=b&recoveryCase=routineEffect) 제외한다. 호출 결과는 턴이 끝나기 전에 사라질 수 있기 때문이다. |

이 기준이면 실제로 보내지 못했어도 사람이 확인하는 경우가 생긴다. 자동 재전송하면 외부 서비스에서 중복 발송이나 변경이 발생할 수 있다. 사용자가 확인할 수 있는 기록을 먼저 보여 주는 쪽을 택했다.

## 4. 제품 근거와 남은 검증

main `97d2a0e3b2`에서 수동 재개 경로를 읽었다. `feat/restart-continue`의 진행 중인 구현은 분리한다.

| 위치 | 코드에서 확인한 경로 | 판정 |
| --- | --- | --- |
| 서버 | `server-rs/crates/af-desk-db/src/write_sessions.rs:2484`와 2503, `server-rs/crates/af-desk-server/src/routes_batch3/sessions_inbox_orch.rs:4940` 및 4973, `restart_resume.rs` | 끊김 기록과 수동 요청 처리. 새 자동 시작과 이전 실행 종료 확인은 별도로 검증한다. |
| Mac | `experiments/desk-gpui/crates/desk-gpui/src/thread_pane.rs:15769` → `main.rs` 5267 → `backend.rs` 7217 → `desk-protocol/src/client.rs` 2633 | 수동 복구 경로가 있다. |
| iPhone | `mobile/ios/Packages/AgentFlowKit/Sources/AgentFlowFeatures/ThreadsView.swift:340`, `RootView.swift` 2093 → `AppStores.swift` 362 → `AgentFlowData/RepositoriesImpl.swift` 1171 | 수동 복구 경로가 있다. |
| Android | `mobile/android/app/src/main/kotlin/com/agentflow/mobile/ui/screens/ThreadsScreens.kt:295`와 1162 → `viewmodel/AppViewModels.kt` 4436 → `ReadOnlyRepositoriesImpl.kt` 747 → `AgentFlowApiService.kt` 769 | 수동 목록과 요청 경로가 있다. |
| 웹·모바일 웹 | `app` 아래 `resume-recovery`, `api/sessions/resumable`, `resumeSessionRecovery` 문자열 검색 0건 | 직접 호출 경로를 찾지 못했다. 다른 방식의 간접 호출 여부는 [미확인]이다. 두 화면에서 수동 시작 진입점을 확인한다. |

다섯 환경의 시안에서 설정과 상태 전환을 볼 수 있다. 제품에서 서버를 중단하고 다시 켜는 확인은 개발 재개 뒤에 한다. 사용자 중단 직후 꺼짐, 같은 요청 두 번 접수, 종료 미확인, 대기 글, 권한 변경, 외부 행동, 완료 검사 중단을 각각 확인한다. 실행 수와 남은 프로세스 수가 확인되기 전에는 완료로 올리지 않는다.
