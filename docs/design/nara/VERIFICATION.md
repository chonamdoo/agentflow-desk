# 검사 명령과 사람이 확인한 동작

[시작점](START.md) · [공통 부품과 상태](design-system.html?part=verification) · [피처맵](Nara-피처맵.html?feature=F1278) · [검사 설정](Nara-설정-비교.html?screen=verification&platform=web&layout=b&proofCase=setup) · [대화 결과](Nara-설정-비교.html?screen=verification&platform=web&layout=b&proofCase=passed) · [직접 확인](Nara-설정-비교.html?screen=verification&platform=web&layout=b&proofCase=ready)

**검사 명령이 통과해도 사람이 직접 확인하기 전에는 ‘동작 확인 안 됨’이다.** 두 줄이 모두 좋아도 작업 완료를 만들지 않는다. 코드 작업은 `run.done`, 비개발 작업은 [계약 §54](../../../design/SPEC/CONTRACTS.md)의 판정을 따른다.

2027-01-01 main `da6736179f`에서 [#4985](https://github.com/chonamdoo/agentflow-desk/pull/4985), [ADR-0038 §7](../../adr/0038-customer-project-completion-checks.md), [계약 §51·§59](../../../design/SPEC/CONTRACTS.md)를 대조했다. 아래는 [#4958](https://github.com/chonamdoo/agentflow-desk/issues/4958)과 [#3223](https://github.com/chonamdoo/agentflow-desk/issues/3223)의 **설계 사례**다. 실제 검사는 기본으로 꺼져 있다. 시안은 명령을 실행하거나 모델을 부르거나 사진을 전송하지 않는다.

## 1. 한 번의 작업에서 보이는 순서

1. 웹 프로젝트 설정에서 소유자가 명령과 비용 안내를 읽는다. [확인란](Nara-설정-비교.html?screen=verification&platform=web&layout=b&proofCase=setup)을 직접 누른 뒤 켠다.
2. 대화 입력창의 [자동 수정](Nara-설정-비교.html?screen=verification&platform=web&layout=b&proofCase=automatic)에서 실패를 되돌릴지와 최대 횟수를 고른다. 이 선택은 명령 실행 권한을 주지 않는다.
3. 대화에 [하나의 카드](Nara-설정-비교.html?screen=verification&platform=web&layout=b&proofCase=deliveryUpdate)가 나타난다. 시안 상단의 **다음 검사 상태**로 같은 카드가 갱신되는 과정을 본다. 이 조절기는 제품 밖에 둔다.
4. 결과가 도착하면 명령과 동작을 나란히 읽는다. [검사 기록](Nara-설정-비교.html?screen=verification&platform=web&layout=b&proofCase=usagePartial)에서 실패 명령, 자동으로 돌려준 횟수, 실제로 시작한 자동 턴과 사용량을 확인한다.
5. [직접 확인하기](Nara-설정-비교.html?screen=verification&platform=web&layout=b&proofCase=ask)를 누르면 대화에 확인 목록을 부탁한다. [맞아요·달라요·건너뜀](Nara-설정-비교.html?screen=verification&platform=web&layout=b&proofCase=ready) 중 하나를 선택해 저장한다. 저장만으로 새 작업을 시키지 않는다.
6. 가장 최근 결과가 [달라요](Nara-설정-비교.html?screen=verification&platform=web&layout=b&proofCase=differs)일 때만 **다시 시키기**가 나타난다. 전송할 내용을 확인한 뒤 같은 대화로 보낸다. 중복 클릭과 재연결은 같은 요청으로 처리한다.

| 화면과 조건 | 표시 | 허용하는 동작 |
| --- | --- | --- |
| [프로젝트에서 숨김](Nara-설정-비교.html?screen=verification&platform=web&layout=b&proofCase=projectHidden) · [대화에서 숨김](Nara-설정-비교.html?screen=verification&platform=web&layout=b&proofCase=hidden) | 서버가 지원하지 않으면 섹션·결과·빈 행 모두 숨긴다 | 새 승인을 만들지 않는다. 서버에는 기존 승인을 철회하는 별도 경로가 남는다. |
| [읽는 중](Nara-설정-비교.html?screen=verification&platform=web&layout=b&proofCase=loadingConfig) · [연결 끊김](Nara-설정-비교.html?screen=verification&platform=web&layout=b&proofCase=configOffline) · [연결 만료](Nara-설정-비교.html?screen=verification&platform=web&layout=b&proofCase=configSessionExpired) | 꺼짐으로 추측하지 않는다 | 다시 읽거나 연결한다. 사라진 프로젝트에는 저장을 제시하지 않는다. |
| [중복 검사](Nara-설정-비교.html?screen=verification&platform=web&layout=b&proofCase=duplicate) · [승인 변경](Nara-설정-비교.html?screen=verification&platform=web&layout=b&proofCase=revoked) | 중복 실행 경고 또는 바뀐 명령을 보인다 | 이전 확인란을 비운다. 명령을 다시 읽어 승인한다. 승인만으로 직전 검사를 다시 실행하지 않는다. |
| [다른 컴퓨터](Nara-설정-비교.html?screen=verification&platform=web&layout=b&proofCase=remoteEnabled) · [명령 없음](Nara-설정-비교.html?screen=verification&platform=web&layout=b&proofCase=empty) · [알 수 없음](Nara-설정-비교.html?screen=verification&platform=web&layout=b&proofCase=unsupported) | 실행 불가 사유를 보인다 | 원격 프로젝트는 기존 승인을 끌 수 있다. 켜기는 막는다. |
| [소유자 아님](Nara-설정-비교.html?screen=verification&platform=web&layout=b&proofCase=member) · [보기 전용](Nara-설정-비교.html?screen=verification&platform=web&layout=b&proofCase=viewer) | 관리 주체와 현재 값을 보인다 | 변경·승인을 숨긴다. Mac과 휴대폰 앱은 웹에서 관리하는 위치를 안내한다. |
| [저장 실패](Nara-설정-비교.html?screen=verification&platform=web&layout=b&proofCase=configSaveFailed) · [끄기 실패](Nara-설정-비교.html?screen=verification&platform=web&layout=b&proofCase=removalFailed) | 서버가 마지막으로 확정한 값을 유지한다 | 새 값이 저장됐다고 표시하지 않는다. 권한·명령이 바뀌면 다시 읽는다. |
| [자동 수정 끔](Nara-설정-비교.html?screen=verification&platform=web&layout=b&proofCase=automaticOff) · [설정 읽기 실패](Nara-설정-비교.html?screen=verification&platform=web&layout=b&proofCase=automaticInvalid) | 끄면 명령 결과만 남긴다. 저장 값이 깨진 경우만 끔·1회다 | 새 선택이 없는 대화는 켬·3회다. 1~3회 중 고른다. |
| [대화 갈라짐](Nara-설정-비교.html?screen=verification&platform=web&layout=b&proofCase=automaticBranch) · [진행 중 변경](Nara-설정-비교.html?screen=verification&platform=web&layout=b&proofCase=automaticLate) | 갈라질 때 한 번 복사한다. 진행 중인 자동 턴은 계속한다 | 다음 반환·자동 턴 시작 전에 재확인한다. [횟수를 줄여도](Nara-설정-비교.html?screen=verification&platform=web&layout=b&proofCase=lowerLimit) 이미 돌려준 횟수를 낮추지 않는다. |
| [검사 대기](Nara-설정-비교.html?screen=verification&platform=web&layout=b&proofCase=pending) → [실행](Nara-설정-비교.html?screen=verification&platform=web&layout=b&proofCase=running) → [수정 대기](Nara-설정-비교.html?screen=verification&platform=web&layout=b&proofCase=queued) → [자동 수정](Nara-설정-비교.html?screen=verification&platform=web&layout=b&proofCase=retry) | 진행 상태만 표시한다. 대기 중인 수정을 시작한 횟수에 미리 더하지 않는다 | 같은 `chainId`의 카드를 교체한다. 결과는 보고가 도착한 뒤에만 확정한다. |
| [중단](Nara-설정-비교.html?screen=verification&platform=web&layout=b&proofCase=cancelled) · [재시작](Nara-설정-비교.html?screen=verification&platform=web&layout=b&proofCase=interrupted) · [상한](Nara-설정-비교.html?screen=verification&platform=web&layout=b&proofCase=limit) · [같은 오류](Nara-설정-비교.html?screen=verification&platform=web&layout=b&proofCase=noProgress) | 이유와 이미 시도한 횟수를 남긴다 | 닫힌 검사를 자동으로 다시 열지 않는다. [일반 대화 복구](RECOVERY.md)와 구분한다. |

## 2. 두 줄을 정하는 기준

| 명령 결과 | 사람의 확인 | 대화에 표시하는 예 |
| --- | --- | --- |
| 종료 코드 0 | 아직 안 함, 일부, 건너뜀, 다름, 확인 값 없음 | [검사 명령 통과 · 동작 확인 안 됨](Nara-설정-비교.html?screen=verification&platform=web&layout=b&proofCase=passed) |
| 종료 코드 0 | 같은 코드와 최신 목록의 모든 항목이 맞음 | [검사 명령 통과 · 동작 확인](Nara-설정-비교.html?screen=verification&platform=web&layout=b&proofCase=confirmed) |
| 실패 | 직접 확인한 항목은 모두 맞음 | [검사 실패 · 동작 확인](Nara-설정-비교.html?screen=verification&platform=web&layout=b&proofCase=failedButConfirmed) |
| 실행 불가, 모르는 상태·결과·사유·중단 주체 | 해당 코드 확인 근거 없음 | [실행하지 못함 · 동작 확인 안 됨](Nara-설정-비교.html?screen=verification&platform=web&layout=b&proofCase=unknownReason) |
| 결과를 보고하기 전 | 값 없음 | [진행 안내만](Nara-설정-비교.html?screen=verification&platform=web&layout=b&proofCase=runningAgain) |

명령 결과와 사람의 판단은 독립된 값이다. 앱은 서버가 보낸 `status`와 `behaviorCheck`를 표시한다. 보고된 결과에 확인 값이 없거나 값이 낯설면 [확인 안 됨](Nara-설정-비교.html?screen=verification&platform=web&layout=b&proofCase=unknownBehavior)으로 둔다. 이전 클라이언트의 성공 문구를 근거로 승격하지 않는다.

### 근거가 바뀔 때

- 서버가 검사 앞뒤의 코드 지문이 같고 명령이 끝까지 실행된 것을 확인해야 `codeState`를 남긴다. [지금 코드가 다르거나 읽지 못하면](Nara-설정-비교.html?screen=verification&platform=web&layout=b&proofCase=stale) 확인을 내린다.
- **같은 대화의 가장 새 목록**을 사용한다. 같은 코드에서 항목별 최신 답이 전부 `matches`여야 한다. [이전 목록에서 모두 확인](Nara-설정-비교.html?screen=verification&platform=web&layout=b&proofCase=allPrevious)했어도 새 목록을 만들면 다시 확인한다.
- 현재 목록을 만들고 난 뒤 같은 코드의 예전 항목에 [다름](Nara-설정-비교.html?screen=verification&platform=web&layout=b&proofCase=newerConflict)을 새로 남겼다면 막는다. [코드 정보가 없는 다름](Nara-설정-비교.html?screen=verification&platform=web&layout=b&proofCase=unboundDifference)도 같은 규칙이다. 가장 새 목록을 만들기 전의 기록은 제외한다.
- 턴 종료 때는 커밋도 포함한 코드 지문을 비교한다. [커밋만 해도](Nara-설정-비교.html?screen=verification&platform=web&layout=b&proofCase=commitOnly) 표시가 내려갈 수 있다. 새 검사 결과나 직접 확인을 저장할 때 트리 값을 다시 비교한다. 일치하면 오래된 표시를 지울 수 있다.
- 편집기와 [다른 대화](Nara-설정-비교.html?screen=verification&platform=web&layout=b&proofCase=otherSession)의 수정은 바로 알지 못할 수 있다. 시안은 이 한계를 확인 줄에 적는다. 목록·검사·답의 변화는 같은 카드에 반영한다. 명령 결과와 횟수는 바꾸지 않는다.

### 직접 확인하는 사람

[한 가지](Nara-설정-비교.html?screen=verification&platform=web&layout=b&proofCase=oneQuestion)부터 [열 가지](Nara-설정-비교.html?screen=verification&platform=web&layout=b&proofCase=tenQuestions)까지 확인한다. 질문은 200자, 선택 안내는 200자, 선택 기기는 64자다. 결과와 함께 한 줄 400자, 사진 네 장까지 남긴다. 사진은 장당 8MiB, 합계 12MiB다. [저장 실패](Nara-설정-비교.html?screen=verification&platform=web&layout=b&proofCase=saveFailed) 뒤에는 입력을 남기고, 항목을 오가도 작성 중인 답을 보존한다. 확인자를 앱에서 고르지 않는다. 서버의 인증 정보와 시각을 사용한다.

- 목록 요청과 재요청은 각각 `requestId`로 중복을 막는다. 답하는 중이면 기존 대기 순서를 따른다. [결과가 바뀌면](Nara-설정-비교.html?screen=verification&platform=web&layout=b&proofCase=fixChanged) 다시 읽고 전송을 멈춘다.
- 쓰기는 `desktop_owner`, `ssh_attach`, `mobile:standard` 사람만 한다. 봇이나 도구가 사람을 대신하지 않는다. 저장 기록은 남기고 가장 새 결과만 현재 값으로 쓴다.
- 두 기능의 지원 여부를 따로 본다. [직접 확인만 가능](Nara-설정-비교.html?screen=verification&platform=web&layout=b&proofCase=manualOnly) · [검사만 가능](Nara-설정-비교.html?screen=verification&platform=web&layout=b&proofCase=behaviorHidden) · [코드 버전 확인 불가](Nara-설정-비교.html?screen=verification&platform=web&layout=b&proofCase=missingVersion)를 구분한다. 목록 생성 기능을 닫아도 기존 목록과 결과는 보존한다.
- [사용량](Nara-설정-비교.html?screen=verification&platform=web&layout=b&proofCase=usageKnown)은 전체 대화에서 검사로 시작한 자동 턴의 합계다. 대화 합계에 이미 포함된다. 일부만 알면 확인한 양과 빠진 턴 수를 표시한다. [모름](Nara-설정-비교.html?screen=verification&platform=web&layout=b&proofCase=usageUnknown)을 0으로 쓰지 않는다. [자동 턴이 없으면](Nara-설정-비교.html?screen=verification&platform=web&layout=b&proofCase=noAutomatic) 사용량 행을 숨긴다.

## 3. 제품과의 차이

| 위치 | 확인한 근거 | 설계에서 처리한 차이 |
| --- | --- | --- |
| 서버 | `server-rs/crates/af-desk-server/src/capability/sessions.rs:76`와 `:85` · `human_checks/routes.rs:345` | 두 기능 모두 기본 비활성이다. 목록과 결과 처리 경로가 있어도 사용자가 쓸 수 있다는 뜻은 아니다. |
| 웹·모바일 웹 | `app/apps/web/src/components/project/completion-checks-settings.tsx:265` · `thread/cards/completion-check-card.tsx:121`, `:252` | 프로젝트 승인과 두 결과를 출력하는 코드가 있다. 켜진 상태의 저장·재접속은 [미확인]이다. [승인](Nara-피처맵.html?feature=F855) · [카드](Nara-피처맵.html?feature=F856) |
| 웹 입력창 | `app/apps/web/src/components/composer/checks-toggle.tsx:18`, `:63` · `draft-options.tsx:102` · `session-options.tsx:171` | 웹은 1·2·3·5·10회를 제시한다. `server-rs/crates/af-desk-db/src/completion_checks.rs:24`, `:629`에서 3을 넘으면 낮춘다. [시안](Nara-피처맵.html?feature=F1280)은 실제 저장되는 1·2·3회만 보여 준다. |
| Mac | `experiments/desk-gpui/crates/desk-protocol/src/types.rs:859` · `experiments/desk-gpui/crates/desk-gpui/src/completion_check.rs:69` | 값을 읽고 두 줄로 보이는 처리가 있다. 실제 Mac 카드 확인이 남았다. |
| Android | `mobile/android/app/src/main/kotlin/com/agentflow/mobile/ui/screens/CompletionCheckWords.kt:84` | 기존 카드에 ‘검사 통과’가 있다. 사람의 확인을 분리하는 필드와 안내를 찾지 못했다. |
| iPhone | `mobile/ios/Packages/AgentFlowKit/Sources/AgentFlowDomain/Models/CompletionCheckPresentation.swift:106` | 기존 카드에 ‘검사 통과’가 있다. Android와 같은 차이다. |
| 직접 확인 | `server-rs/crates/af-desk-server/src/human_checks/routes.rs:65`, `:345` · [§59](../../../design/SPEC/CONTRACTS.md) | 앱 소스에서 `human-checks`, `human_checks`, `humanCheck`에 해당하는 직접 확인 목록·저장·재요청 연결은 찾지 못했다. 별도 QA 체크리스트와 구분했다. [시안](Nara-피처맵.html?feature=F1285) |

## 4. 적용 순서와 선택 이유

| 선택 | 이점 | 비용과 영향 | 판단 |
| --- | --- | --- | --- |
| 네 앱이 같은 의미를 보일 때 연다 | 휴대폰에서 ‘검사 통과’를 동작 확인으로 오해하지 않는다 | 모바일과 Mac 검증을 기다려야 한다 | **현재 채택. 확신 높음.** 계약 §51.8의 출시 조건이다. |
| 데스크톱부터 연다 | 웹·Mac 사용자가 먼저 써 볼 수 있다 | 같은 대화가 휴대폰에서 다르게 보인다. 서버 노출 정책, 계약과 구형 앱 대책이 필요하다 | 소유자가 조건을 바꿀 때 재검토한다. |
| 1~3회만 표시한다 | 고른 값과 저장 결과가 같다 | 더 큰 값을 보던 웹 목록이 짧아진다 | **권고. 확신 높음.** 서버 상한이 달라질 때만 다시 본다. |
| 다섯 선택지를 유지한다 | 기존 숫자를 찾기 쉽다 | 5와 10은 저장 뒤 3이 된다. 신규 대화·분기·다시 열기에서 값이 달라 보인다 | 현재 저장 규칙과 맞지 않는다. |

[출시 전 확인 목록 #4984](https://github.com/chonamdoo/agentflow-desk/issues/4984)에서 추적 중이며 무시 규칙에도 걸리는 파일, 하위 저장소, 같은 폴더의 다른 대화, 코드 정보 없는 건너뜀을 먼저 해결한다. 트리 계산 중 취소, 편집기 변경 인지, Mac 실제 화면도 남아 있다. 이슈에 기록된 167개 파일과 1.2~2.3초, 개선 실험 0.13~0.20초는 기존 실측이다. 이번 시안 검사에서 잰 값이 아니다.

제품 작업을 재개하면 잘못된 동작을 먼저 재현한다. 같은 대화에서 명령 통과 → 직접 확인 → 다른 곳의 코드 변경 → 확인 해제 → 재접속을 대조한다. 끈 뒤 새 카드와 설정이 사라지는지도 본다. 실제 모델 호출은 [구현 지침 §3](../../../design/SPEC/IMPLEMENTER-GUIDE.md)의 승인 범위를 따른다.
