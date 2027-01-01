# PM이 여러 작업을 맡기고 결과를 받는 방법

[시작점](START.md) · [팀 작업 244가지 상태](design-system.html?part=orchestration) · [피처맵](Nara-피처맵.html?feature=F1225) · [계획 승인](Nara-설정-비교.html?screen=teamWork&platform=web&layout=b&teamCase=plan) · [안내문과 발송](Nara-설정-비교.html?screen=teamWork&platform=web&layout=b&teamCase=send) · [휴대폰 대화](Nara-설정-비교.html?screen=teamWork&teamCase=mixed&teamView=chat&platform=phone&layout=a&size=320x480)

2027-01-01 · A01 · 사용자 결정과 [봇 ReAct 루프 도입 검토](t3-thread://v2/cf52ae90-df9d-4d98-aa54-ffbad11bf25b/22a7d074-6a85-4861-8de0-357cf33e265b)를 대조했다. [최신 설계](DECISIONS.md)는 [PM과 제공자 팀](https://github.com/chonamdoo/agentflow-desk/blob/3c593a7343/docs/adr/0041-representative-pm-autonomous-orchestration.md), [계약 §33.3](https://github.com/chonamdoo/agentflow-desk/blob/3c593a7343/design/SPEC/CONTRACTS.md#L3217)과 [§54](https://github.com/chonamdoo/agentflow-desk/blob/3c593a7343/design/SPEC/CONTRACTS.md#L5075)다. 아래에서 제품에 반영된 범위와 개발할 범위를 구분한다. 그림과 상태 전환은 설계 예시다. 실제 팀 생성, 작업 제어, 외부 발송, 모델 호출은 하지 않는다.

**여러 일을 맡길 때는 PM과 대화한다.** PM이 일을 나누면 오른쪽 스레드에서 담당자, 대기 이유, 내가 확인할 일, 결과를 본다. 여러 팀원이 답변을 올려 대화가 갈라지지 않게 한다. 필요할 때만 작업을 열어 담당자에게 직접 말할 수 있다.

## 1. 같은 대화와 하나의 작업 목록

- [일반 대화](Nara-설정-비교.html?platform=web&screen=chat)에서는 새 팀 표시를 넣지 않는다. 팀을 쓰지 않은 작업에 인원이나 추정 사용량을 만들지 않는다.
- [작업 배정](Nara-설정-비교.html?screen=teamWork&platform=web&layout=b&teamCase=mixed)은 원래 대화, 시간, 복사, 입력창과 오른쪽 패널을 사용한다. 대화에는 결론 한 번과 작업 목록으로 가는 행만 둔다. 상태가 바뀌면 같은 행과 패널이 같은 자료를 읽는다.
- [담당자에게 말하기](Nara-설정-비교.html?platform=web&screen=pmWorkTaskDetail&pmTask=slice-copy)는 가운데 대화만 바꾼다. PM으로 돌아갈 때 초안·선택한 작업·새 답변 수를 보존한다. [결과와 근거](Nara-설정-비교.html?platform=web&screen=pmWorkTasks&pmDemo=results)에서 작업별 결과, 근거, 누락과 지난 시도를 펼친다.
- [작은 화면](Nara-설정-비교.html?platform=phone&layout=b&screen=teamWork&teamCase=choice&size=320x480)은 입력창 위 한 줄을 누르면 목록이 아래에서 열린다. 시트는 폭 560px, 높이 78dvh 안에 둔다. 머리와 닫기를 고정하고 내용만 스크롤한다. 닫으면 원래 버튼으로 돌아간다. 3열이면 같은 내용을 오른쪽에 둔다. [펼친 예](Nara-설정-비교.html?platform=phone&layout=a&screen=teamWork&teamCase=choice&size=1180x820)에서 한 줄과 패널을 중복 노출하지 않는다.
- 작업 목록 내용은 폭 480px 이하다. 작업명은 한 줄, 설명은 두 줄까지 보인다. 상태와 화살표의 자리를 먼저 남긴다. 눌러서 전체 작업명·담당자·범위·완료 조건·실제 기록을 읽는다. 수신처·오류·비용·승인 문구는 줄을 바꿔 끝까지 읽을 수 있다.
- 한 줄 버튼, 시트, 발송 내용, 상태 문구는 [공통 부품](system/components/team.js)을 쓴다. [기존 작업 보기](pm-work-tasks.js)도 이 네 부분을 쓴다. 기존 작업 선택과 새 팀 추적은 서로 다른 사례다. 한쪽 선택이 다른 예시의 데이터까지 바꾸지는 않는다.

### 좁은 대화의 작업 결과와 입력

[대표 PM의 결과](Nara-설정-비교.html?screen=pmWorkTasks&pmDemo=results&platform=phone&layout=a&size=320x480)에서는 작업명, 결과 상태와 다음 조치를 먼저 읽는다. 결과 카드의 안쪽 폭이 448px보다 작으면 상세 기록을 접어 둔다. ‘근거 보기’로 시도와 전달 내역을 확인한다. 사용자가 열거나 접은 선택은 같은 작업과 시도에만 유지한다. 실패, 보류, 확인할 일과 작업으로 이동하는 동작은 접지 않는다.

담당자 이름을 입력칸의 좁은 자리에 반복해서 넣지 않는다. 대화 제목과 입력칸 읽기 이름은 대상을 계속 알려 준다. [공통 입력창의 네 가지 배치](MODEL-MODES.md#입력할-공간을-먼저-남긴다)를 적용한다. 320px에서 ＋, 메시지 입력, 보내기를 남긴다. 같은 초안을 유지한 채 ＋에서 첨부, 모델, 말하기로 들어간다.

## 2. 실행을 결정하는 순서

~~~mermaid
flowchart TD
  Q[사용자 요청] --> U{현재 제공자의 팀 명령으로 시작하는가}
  U -->|PM 대화에서 직접 지시| J{요청자에게 시작 권한이 있는가}
  U -->|일반 대화의 팀 명령| L[현재 턴에서 팀 추적]
  U -->|그 밖의 PM 요청| P{PM이 나눌 필요가 있는가}
  J -->|없음| I1[승인 요청]
  I1 -->|승인| J1[작업 하나에 원문 전달]
  J -->|있음| J1
  J1 --> N1[리더와 마지막 팀원 확인]
  N1 --> N2[리더의 최종 답 도착]
  N2 --> V
  L --> K
  P -->|한 대화로 충분| S[직접 수행]
  P -->|같은 턴에 자료만 조사| C{승인된 조사 방식}
  C -->|제공자 제어 5개 확인| N[내장 팀 한 번]
  C -->|호스트 단독 조건 충족| H[호스트 조사 한 번]
  C -->|방식 미확인| S
  C -->|권한 또는 예산 거절| X[요청하지 않고 이유 표시]
  P -->|저장할 작업이 여러 개| A[목표·범위·선행 조건과 완료 기준]
  A --> B{현재 계획을 사람이 승인했는가}
  B -->|아니요| R[수정하거나 거절]
  B -->|예| G{의존 관계·자리·권한 충족}
  G -->|아니요| D[이유와 대기 상태 표시]
  G -->|예| T{어떻게 끝나는가}
  T -->|검사 작업| W[개발 run]
  T -->|한 가지 선택| O[작업 대화에서 결과 선택]
  T -->|내용 승인| V[작업 대화에서 결과 승인]
  W --> Y[해당 run.done 대조]
  N --> K[팀원별 종료와 결과 대조]
  H --> K
  K --> Z[결과와 남은 일 보고]
  Y --> Z
  O --> Z
  V --> Z
  V -->|발송이 별도 작업일 때| E[수신처와 본문에 대한 새 승인]
  E --> F{발송 기록이 있는가}
  F -->|확인| Z
  F -->|미확인| I[발송 여부를 사람에게 묻기]
~~~

원칙은 [ADR-0034](../../adr/0034-role-session-task-and-swarm-delegation.md), 좁은 읽기 전용 조사 예외는 [ADR-0041 §3](../../adr/0041-representative-pm-autonomous-orchestration.md), 작업 완료와 요청은 [CONTRACTS §18.4, §33, §54](../../../design/SPEC/CONTRACTS.md)에서 확인한다. [#4941](https://github.com/chonamdoo/agentflow-desk/issues/4941)의 목표를 현재 모든 모델에서 동작하는 것으로 표시하지 않는다.

| 일 | 누가 시작하나 | 권한과 종료 기준 | 막혔을 때 |
| --- | --- | --- | --- |
| 한 대화에서 답할 수 있는 일 | PM | 원래 대화 권한. 팀 생성 0건 | 불명확한 범위만 질문 |
| 그 턴에 끝나는 조사 | 검증된 내장 팀 또는 호스트 하나 | 읽기 전용. 호스트 `consult_read_only`는 깊이 1, 자식 2개 이하, 응답 4,096바이트 이내 | 조건 미확인 시 허용된 범위만 직접 조사. 정책·예산 거절이면 멈춤 |
| 개발 작업 묶음 | 사람 승인 후 호스트 | `checks`에 대해 `af start`. 작업별 `run.done` 확인 | [완료 보고만 도착](Nara-설정-비교.html?screen=teamWork&platform=web&layout=b&teamCase=reported)과 [실패](Nara-설정-비교.html?screen=teamWork&platform=web&layout=b&teamCase=failed)를 구별 |
| 문서·분석·기획 | 사람 승인 후 작업 대화 | `human_choice` 하나 선택 또는 `human_approval` 명시적 승인. 읽기 전용으로 결과 제출 | [수정 요청](Nara-설정-비교.html?screen=teamWork&platform=web&layout=b&teamCase=officeRedo), 질문, 결과 없음, 결과 경로 미지원 표시 |
| 개발과 비개발 혼합 | 승인된 계획의 담당 작업별 | 작업 종류 글자와 무관하게 각 `completion`으로 판단 | 기다리는 작업만 멈춘다. 같은 파일·선행 조건·자리를 표시한다 |

기본값은 정상적인 설정에서 `sessions.pmWorkTasks` 키가 없으면 켜짐이다. 명시적으로 껐으면 그대로 둔다. 설정을 읽을 수 없으면 꺼짐으로 취급한다. 기능이 켜져 있어도 무조건 일을 나누지는 않는다. 관리형 계획의 항목 수가 2 이상이면 사람 승인이 필요하다. 한 건뿐인 비개발 업무는 그 대화에서 수행한다. 자율 조사 표지 `sessions.pm_auto_delegation`은 별개다. [기능 표지](../../../server-rs/crates/af-desk-server/src/capability/sessions.rs) 118~154행과 §54.2, §54.8을 대조했다.

### 개발 작업이 하나일 때

[계획 수와 승인](https://github.com/chonamdoo/agentflow-desk/blob/3c593a7343/design/SPEC/CONTRACTS.md#L5113) · [두 진입점](Nara-피처맵.html?feature=F1373) · [실행 상태](Nara-피처맵.html?feature=F1375) · [같은 폴더](Nara-피처맵.html?feature=F1376)

| 상황 | 보여 줄 내용과 다음 동작 |
| --- | --- |
| [프로젝트](Nara-설정-비교.html?screen=teamWork&platform=web&layout=b&teamCase=soloPlan) 또는 [PM 대화](Nara-설정-비교.html?screen=teamWork&platform=web&layout=b&teamCase=soloChat)에서 개발 한 건을 연다 | 일반 개발을 뜻하는 `checks` 한 건은 같은 계획을 보여 준다. 사용자가 거절하면 시작하지 않는다. 한 건짜리 비개발 계획은 대화에서 처리한다. 제공자 팀 명령의 단일 작업은 별도다. |
| [방식 없음](Nara-설정-비교.html?screen=teamWork&platform=web&layout=b&teamCase=needFlow) · [권한 부족](Nara-설정-비교.html?screen=teamWork&platform=web&layout=b&teamCase=noPermission) · [리뷰어 없음](Nara-설정-비교.html?screen=teamWork&platform=web&layout=b&teamCase=noReviewer) | 무엇을 준비할지 먼저 알린다. 허용된 방식만 고를 수 있다. 확인 없이 다른 권한이나 검토자를 대입하지 않는다. |
| [시작 거절](Nara-설정-비교.html?screen=teamWork&platform=web&layout=b&teamCase=startRefused) · [시작 응답 유실](Nara-설정-비교.html?screen=teamWork&platform=web&layout=b&teamCase=startUnknown) · [작업자 없음](Nara-설정-비교.html?screen=teamWork&platform=web&layout=b&teamCase=orphan) | 거절과 실행 중일 가능성을 구분한다. 시작 여부가 불확실하면 파일 잠금을 유지하고 실행을 조회한다. 작업자가 붙기 전에는 진행 중으로 오인할 표시를 하지 않는다. |
| [다른 대화가 폴더 사용 중](Nara-설정-비교.html?screen=teamWork&platform=web&layout=b&teamCase=folderWaiting) · [파일을 바꾸지 않는 읽기](Nara-설정-비교.html?screen=teamWork&platform=web&layout=b&teamCase=folderReading) | 충돌 가능성이 있으면 먼저 시작한 작업을 확인한다. 격리가 확인된 읽기만 허용하는 방안은 설계 예시다. 두 대화에서 같은 파일을 쓰지 않는지 제품에서 검증해야 한다. |

승인 절차를 진입점마다 따로 두면 한쪽만 거절해도 다른 쪽에 시작 버튼이 남을 수 있다. 두 곳 모두 같은 계획 번호·버전·상태를 참조한다. 서버가 응답하지 않으면 버튼을 잠시 쓸 수 없지만 중복 실행을 막을 수 있다. [#5041](https://github.com/chonamdoo/agentflow-desk/issues/5041) · [#5044](https://github.com/chonamdoo/agentflow-desk/issues/5044)

## 3. 혼합 업무에서 전달하는 것

~~~mermaid
flowchart LR
  A[현재 계획 승인] --> B[안내 시안 두 개]
  A --> C[고객 안내문]
  B --> D{사용자가 시안 하나 선택}
  D -->|선택한 버전만| E[앱 화면 수정]
  D -->|수정 요청| B
  E --> F[개발 실행 완료 확인]
  C --> G{문안 승인}
  G -->|수정| C
  G -->|확정| H[발송 요청]
  F --> H
  H --> I{보내는 계정·수신처·제목·본문 확인}
  I -->|거절| J[발송 0회]
  I -->|승인| K[같은 내용으로 한 번]
~~~

1. PM은 각 작업의 목표·허용 범위·선행 작업·완료 조건을 제시한다. 작업자가 자기 범위에서 필요한 스킬을 고른다. PM의 자료와 권한을 통째로 넘기지 않는다.
2. [계획](Nara-설정-비교.html?screen=teamWork&platform=web&layout=b&teamCase=plan)에는 ‘안내 시안 → 앱 화면 수정’과 ‘선택한 결과를 화면 배치에만 사용’이 함께 나온다. 출처, 받을 작업, 용도를 바꾸면 변경 전체를 다시 보여 주고 승인받는다.
3. **같은 계획의 선택 자료를 개발 작업에 주는 부분은 설계 단계다.** [#4833](https://github.com/chonamdoo/agentflow-desk/issues/4833)과 §54.2는 직접 의존한 `human_choice`·`human_approval`의 확정 결과만 허용한다. 구버전이 관계를 표시했음을 확인하지 못하면 계획 승인과 수정 전체를 거절한다. 지금의 `checks`가 이 자료를 받는 것으로 간주하지 않는다.
4. 프로젝트·계획·승인한 버전·최신 시도·본문 버전·받을 권한을 시작, 재시도, 재개, 열람 직전에 대조한다. [철회](Nara-설정-비교.html?screen=teamWork&platform=web&layout=b&teamCase=revoked), 변경, [민감한 자료](Nara-설정-비교.html?screen=teamWork&platform=web&layout=b&teamCase=private), 잘림, 20,000자 초과라면 본문을 주지 않는다. 이미 시작했다면 해당 열람을 닫고 중단을 요청한다. [뒤늦은 완료](Nara-설정-비교.html?screen=teamWork&platform=web&layout=b&teamCase=oldResult)는 지난 시도에만 남긴다.
5. **일반 작업**의 `requiresFullResults`는 다르다. [정확히 20,000자](Nara-설정-비교.html?screen=teamWork&platform=web&layout=b&teamCase=fullAllowed)는 마지막 글자까지 받는다. 초과하면 [원문 필수](Nara-설정-비교.html?screen=teamWork&platform=web&layout=b&teamCase=fullBlocked) 작업은 대기한다. 일부만 허용한 작업에는 [불완전한 자료](Nara-설정-비교.html?screen=teamWork&platform=web&layout=b&teamCase=truncated)와 누락 길이를 표시한다. [#4834](https://github.com/chonamdoo/agentflow-desk/issues/4834)·#4842의 기존 범위를 적용한다.
6. [안내문 승인](Nara-설정-비교.html?screen=teamWork&platform=web&layout=b&teamCase=review)은 문안 작성의 종료다. 확정한 안내문을 보낼 작업은 별도다. [발송 승인](Nara-설정-비교.html?screen=teamWork&platform=web&layout=b&teamCase=send)에서는 보내는 계정, 받을 곳, 제목과 실제 본문 전체를 비교한다. [불확실](Nara-설정-비교.html?screen=teamWork&platform=web&layout=b&teamCase=uncertain)하면 보낸 편지함을 먼저 대조한다. 사람이 `sent` 또는 `not_sent`로 답할 때까지 다시 보내지 않는다.

| 요청 | 확인할 값 | 다시 시도하거나 중단했을 때 |
| --- | --- | --- |
| `result` | 하나 선택 또는 수정 의견, 승인 또는 거절 | 새 결과로 기존 결과 요청을 교체한다. 다른 질문이 이미 있으면 이중 요청하지 않는다. |
| `question` | 사용자의 답 | 같은 작업의 요청은 한 건이다. 다른 작업의 요청과 따로 답한다. |
| `send` | 승인한 실제 전송 값 | 정지 뒤 기존 승인을 다시 쓰지 않는다. 발송 실패가 확인돼도 새 승인이 필요하다. |
| `send_check` | 실제 보냈는지 | ‘안 보냈어요’는 다음 턴으로 돌아간다. 재발송을 허용하지 않는다. |

§54.6에서 이메일 `gmail`은 1~20명과 제목이 필수다. [24명인 예](Nara-설정-비교.html?screen=teamWork&platform=web&layout=b&teamCase=invalidMail)는 발송하지 않는다. `slack`은 한 곳에 제목 없이 보낼 수 있다. `telegram`, `discord`, `whatsapp`, `linkedin`은 한 곳에 제목과 `threadId` 없이 보낸다. `x`는 수신 주소 대신 계정을 표시한다. `threads`, `imap_smtp`는 이 전송 경로에서 지원하지 않는다. 보이지 않는 값을 임의로 제거하지 않는다.

## 4. 팀 명령과 대화

[명령과 대화의 피처맵](Nara-피처맵.html?feature=F1245) · [팀원](Nara-피처맵.html?feature=F1246) · [진행 중에 보낸 말](Nara-피처맵.html?feature=F1251)

| 시작 지점 | 배정과 권한 | 보드와 완료 |
| --- | --- | --- |
| PM 대화에서 [직접 지시](Nara-설정-비교.html?screen=teamWork&platform=web&layout=b&teamCase=spinUp) | 설명자가 팀 명령으로 지정한 첫 낱말만 읽는다. 승인 권한이 있는 사람이 보내면 바로 시작한다. 나머지는 [승인 대기](Nara-설정-비교.html?screen=teamWork&platform=web&layout=b&teamCase=teamRequested)다. | 같은 제공자·모델·계정에서 읽기 전용 작업 **한 개**를 연다. 지시 원문은 그대로 전달한다. PM을 한 번 더 호출하지 않는다. |
| [일반 대화](Nara-설정-비교.html?screen=teamWork&platform=web&layout=b&teamCase=normalLanguage) | 현재 대화의 실행 권한과 턴을 유지한다. 다른 제공자의 명령이나 문장 중간의 단어는 변환하지 않는다. | 팀원을 확인한 뒤 같은 카드로 보여 준다. PM 작업을 추가하지 않는다. |
| PM이 답변 도중 나눈 일 | 끌 수 있는 팀 도구는 계약에 따라 끈다. 남은 팀은 `pm.children`에서 본다. | 작업이 0개여도 [PM 대화의 팀원](Nara-설정-비교.html?screen=teamWork&platform=web&layout=b&teamCase=pmChildren)이 보인다. 인원은 작업 건수와 분리한다. |
| 계획의 작업 안에서 생긴 팀 | 같은 작업에서 부모의 읽기·쓰기 제한과 팀 한도를 따른다. | [하위 항목](Nara-설정-비교.html?screen=teamWork&platform=web&layout=b&teamCase=observed)을 펼친다. 별도 계획과 새 한도를 만들지 않는다. |
| 한 턴에서 읽기만 하는 조사 | §2의 조건을 확인한 한 경로만 쓴다. PM이 임의로 작업을 배정하거나 권한을 높이지 않는다. | 그 답 안에서 끝낸다. 저장할 과업, 별도 결과 승인, 작업 카드가 생기지 않는다. |

**사용자가 보는 순서**

1. [실행 확인 중](Nara-설정-비교.html?screen=teamWork&platform=web&layout=b&teamCase=spinUp)에는 팀원 수를 추측하지 않는다. 명령 이름이나 선택한 모드만으로 팀을 만들었다고 표시하지 않는다.
2. [조사 중](Nara-설정-비교.html?screen=teamWork&platform=web&layout=b&teamCase=native)에는 역할, 상태, 모델, 시간과 확인한 양을 표시한다. [관찰과 기록](Nara-설정-비교.html?screen=teamWork&platform=web&layout=b&teamCase=supportRoles)은 사용량에 포함한다. 리더, 관찰, 기록은 조사 인원에서 뺀다.
3. [팀원별 근거](Nara-설정-비교.html?screen=teamWork&platform=web&layout=b&teamCase=childResult)를 열면 민감한 값을 가린 240자 이내 요약과 결과 위치가 나온다. 원문은 요청할 때 권한을 확인하고 가려서 보여 준다. [삭제된 기록](Nara-설정-비교.html?screen=teamWork&platform=web&layout=b&teamCase=noOutput)과 [열람 권한 부족](Nara-설정-비교.html?screen=teamWork&platform=web&layout=b&teamCase=privateOutput)을 구별한다. 원문, 팀 게시글, 내부 계획 파일을 영구 복제하지 않는다.
4. 응답이 닫혀도 [팀원 없음](Nara-설정-비교.html?screen=teamWork&platform=web&layout=b&teamCase=none), [거절 뒤 빈 답](Nara-설정-비교.html?screen=teamWork&platform=web&layout=b&teamCase=commandDenied), [읽지 못한 기록](Nara-설정-비교.html?screen=teamWork&platform=web&layout=b&teamCase=missed)을 성공으로 처리하지 않는다. 표지가 종료여도 마지막 답이 있는지 본다.
5. [먼저 온 답](Nara-설정-비교.html?screen=teamWork&platform=web&layout=b&teamCase=waitAfterReply)만으로 턴을 닫지 않는다. 요청한 결과를 확인한 뒤 [결과 확인](Nara-설정-비교.html?screen=teamWork&platform=web&layout=b&teamCase=teamReview)을 요청한다. 답에 적힌 `[done]`은 증빙이 아니다. 사용자 선택·수정 요청·승인에 따라 보드를 갱신한다.
6. 같은 변화는 30초 동안 모은다. 마지막 사용자 지시 이후 PM을 여섯 번 깨웠으면 [변경 건수](Nara-설정-비교.html?screen=teamWork&platform=web&layout=b&teamCase=pmLimit)만 갱신한다. 사용자가 보낸 말이 아닌 알림으로 깨어난 PM은 읽고 답할 수만 있다.

**대기 중인 말과 승인**

| 선택 | 시안에서 확인할 결과 | 실패하거나 겹치면 |
| --- | --- | --- |
| 기본 전송 | [대기](Nara-설정-비교.html?screen=teamWork&platform=web&layout=b&teamCase=queue) 후 현재 일이 끝나면 원래 권한으로 보낸다. | 기기 연결이 풀리면 보류한다. [한도 정지](Nara-설정-비교.html?screen=teamWork&platform=web&layout=b&teamCase=budgetQueued) 뒤 PM·서버가 넣은 말은 사람의 결정 전까지 보내지 않는다. |
| 지금 전하기 | 모델과 현재 연결에서 지원할 때만 보인다. 팀을 유지한다. [응답 대기](Nara-설정-비교.html?screen=teamWork&platform=web&layout=b&teamCase=steering)를 거쳐 확인 뒤에만 전달됨으로 바뀐다. | 권한이 좁거나 거절되면 대기 글을 유지한다. 수신 여부가 [미확인](Nara-설정-비교.html?screen=teamWork&platform=web&layout=b&teamCase=steerUnknown)이면 자동 재전송하지 않는다. 지우거나 직접 다시 보낼 수 있다. |
| 지금 보내기 | [정지 범위 확인](Nara-설정-비교.html?screen=teamWork&platform=web&layout=b&teamCase=sendNow) 후 해당 팀을 멈춘다. | 남은 실행을 확인할 때까지 새 말을 시작하지 않는다. 확인을 닫으면 원래 상태로 돌아간다. |
| [도구 승인](Nara-설정-비교.html?screen=teamWork&platform=web&layout=b&teamCase=approvalPair) | 요청별로 대상, 행동, 범위, 기한을 본다. 두 번째부터 허용해도 첫 번째는 그대로 대기한다. 선택은 한 번만 적용한다. | [만료](Nara-설정-비교.html?screen=teamWork&platform=web&layout=b&teamCase=approvalExpired)·[정지](Nara-설정-비교.html?screen=teamWork&platform=web&layout=b&teamCase=approvalStopped) 뒤 응답을 막는다. 대기 한도에 걸리면 새 요청만 거절한다. 정책에서 막은 도구에 허용 단추를 내지 않는다. |

도구 승인 여러 건과 작업별 질문·결과 요청 한 건을 구분한다. 연결이 달라지면 같은 번호의 승인을 재사용하지 않는다. 가린 값, 전송 주소, 도구 설명을 읽을 수 있게 한다. 경로·시간과 승인 기한은 예시다. [#4951](https://github.com/chonamdoo/agentflow-desk/issues/4951), [#4954](https://github.com/chonamdoo/agentflow-desk/issues/4954), [#4963](https://github.com/chonamdoo/agentflow-desk/issues/4963)에서 실제 중단·승인 순서를 별도 검증해야 한다.

### 도구 승인과 답변이 겹칠 때

[권한과 저장](https://github.com/chonamdoo/agentflow-desk/blob/3c593a7343/design/SPEC/CONTRACTS.md#L2236) · [동시 요청과 시간](https://github.com/chonamdoo/agentflow-desk/blob/3c593a7343/design/SPEC/CONTRACTS.md#L5353) · [공통 승인 카드](system/components/tool-approval.js) · [피처맵](Nara-피처맵.html?feature=F1378)

| 상황 | 사용자에게 보이는 내용과 동작 | 지켜야 할 조건 |
| --- | --- | --- |
| [지금 결정할 요청](Nara-설정-비교.html?screen=teamWork&platform=web&layout=b&teamCase=requestNow) | 누가 무엇을 어디까지 할지 읽는다. ‘원래 요청’에서 이번 지시를 확인한다. ‘거절’과 ‘이번만 허용’이 있다. | `desktop_owner`, `ssh_attach`, `mobile:standard`가 결정할 수 있는 대기 요청만 도구명과 입력 원문을 받는다. 승인 대상과 실제 실행할 입력은 같아야 한다. |
| [보기 전용](Nara-설정-비교.html?screen=teamWork&platform=web&layout=b&teamCase=requestReadonly) · [이미 허용](Nara-설정-비교.html?screen=teamWork&platform=web&layout=b&teamCase=requestAllowed) · [직접 거절](Nara-설정-비교.html?screen=teamWork&platform=web&layout=b&teamCase=requestDenied) | 가린 요약과 상태만 남는다. 열기와 결정 버튼을 없앤다. | `mobile:readonly`, 처리 결과와 지난 기록에는 원문을 내려주지 않는다. 대기 중에도 원문은 서버 메모리에만 둔다. 저장·로그·이벤트·오류는 가린다. |
| [처리 중](Nara-설정-비교.html?screen=teamWork&platform=web&layout=b&teamCase=requestSent) · [응답 유실](Nara-설정-비교.html?screen=teamWork&platform=web&layout=b&teamCase=requestLost) | 다시 누를 수 없다. 유실되면 현재 상태를 확인한다. | 같은 요청을 다시 허용하지 않는다. [재시작](Nara-설정-비교.html?screen=teamWork&platform=web&layout=b&teamCase=requestRestarted)하면 원문을 복원할 수 없다. [입력 변경](Nara-설정-비교.html?screen=teamWork&platform=web&layout=b&teamCase=requestChanged)도 새 확인이 필요하다. |
| [번호가 같은 두 작업](Nara-설정-비교.html?screen=teamWork&platform=web&layout=b&teamCase=requestCollision) · [32건 대기](Nara-설정-비교.html?screen=teamWork&platform=web&layout=b&teamCase=approvalFull) | 두 번째부터 처리해도 나머지 카드와 진행 소식은 남는다. 처리한 카드마다 결과를 읽고 남은 수를 갱신한다. | Codex는 프로세스와 요청 번호를 함께 쓴다. `agy`의 요청 ID는 글자로 보존한다. 한 턴에서 동시에 기다리는 32건을 넘기면 새 요청은 카드 없이 거절한다. |
| [짧은 기한](Nara-설정-비교.html?screen=teamWork&platform=web&layout=b&teamCase=requestShort) · [도구의 취소](Nara-설정-비교.html?screen=teamWork&platform=web&layout=b&teamCase=requestToolEnded) · [늦은 응답](Nara-설정-비교.html?screen=teamWork&platform=web&layout=b&teamCase=requestLate) | 기한이 확인되면 표시한다. 직접 거절, 기한 만료와 도구의 취소를 나눈다. | 서버의 기본과 최대는 15분이다. [#5056](https://github.com/chonamdoo/agentflow-desk/issues/5056)에서 `agy` 팀원의 CLI가 60초에 먼저 포기했다. 이 값을 모든 도구의 고정 기한으로 쓰지 않는다. |
| [편집 승인](Nara-설정-비교.html?screen=teamWork&platform=web&layout=b&teamCase=requestWrite) · [버전 불일치](Nara-설정-비교.html?screen=teamWork&platform=web&layout=b&teamCase=requestVersion) | 파일, 바뀔 문구, 편집 범위를 확인한다. 검토한 뒤 파일이 바뀌면 새 요청을 기다린다. | 이 예시는 편집 가능한 작업에만 쓴다. 읽기 전용 작업에 쓰기 권한을 더하지 않는다. |

### 먼저 받은 답과 작업의 끝

- [다른 팀원이 일하는 동안](Nara-설정-비교.html?screen=teamWork&platform=web&layout=b&teamCase=inputWaiting) 첫 답을 남기고 승인과 질문을 계속 받는다. 사용자 확인을 기다린 시간은 빼고 600초 동안 소식이 없으면 [응답 시간 초과](Nara-설정-비교.html?screen=teamWork&platform=web&layout=b&teamCase=inputSilent)다.
- [답 한 건에 두 결과](Nara-설정-비교.html?screen=teamWork&platform=web&layout=b&teamCase=combinedReply)는 제출된 결과 두 건을 확인한다. [조사 결과 누락](Nara-설정-비교.html?screen=teamWork&platform=web&layout=b&teamCase=replyGap)과 [다른 제공자에서 누락](Nara-설정-비교.html?screen=teamWork&platform=web&layout=b&teamCase=replyOther)은 먼저 받은 답과 대화 기록을 보존하고 누락으로 표시한다. Claude와 Grok의 종료 판정은 [#4944](https://github.com/chonamdoo/agentflow-desk/issues/4944)와 [#4946](https://github.com/chonamdoo/agentflow-desk/issues/4946)에서 정한다. [계약 §54.10](https://github.com/chonamdoo/agentflow-desk/blob/3c593a7343/design/SPEC/CONTRACTS.md#L5338)
- [Claude 이어 하기](Nara-설정-비교.html?screen=teamWork&platform=web&layout=b&teamCase=resumedEmpty)에서 `unfinished_at_resume`은 이전 팀원의 취소다. 직후의 빈 결과는 새 답으로 세지 않는다. [도구 거절과 빈 답](Nara-설정-비교.html?screen=teamWork&platform=web&layout=b&teamCase=commandDenied)은 실패다.
- `agy`에서 [마지막 답이 남은 팀원](Nara-설정-비교.html?screen=teamWork&platform=web&layout=b&teamCase=childRecord)은 답으로 판단한다. `phase`나 `KILLED`만으로 취소를 확정하지 않는다. [마지막 답과 종료 기록이 없을 때](Nara-설정-비교.html?screen=teamWork&platform=web&layout=b&teamCase=childPending)는 미확인으로 둔다.
- [제출 도구 연결 실패](Nara-설정-비교.html?screen=teamWork&platform=web&layout=b&teamCase=submitUnavailable)와 [제출 누락](Nara-설정-비교.html?screen=teamWork&platform=web&layout=b&teamCase=submitMissing)을 나눈다. [이미 제출한 결과](Nara-설정-비교.html?screen=teamWork&platform=web&layout=b&teamCase=submitReceived)가 있으면 일반 답변이 없어도 결과를 확인할 수 있다. [둘 다 없을 때](Nara-설정-비교.html?screen=teamWork&platform=web&layout=b&teamCase=noFinalText)에는 실패로 표시한다. 개발 성공은 별도로 `run.done`을 확인한다.

## 5. 사용량과 중단

~~~mermaid
flowchart TD
  A[같은 팀의 사용량 읽기] --> B{남은 양과 실행 자리가 있는가}
  B -->|자리 없음| H[대기]
  H --> A
  B -->|사용 가능| C[턴 실행과 누적값 갱신]
  C --> D{사용량}
  D -->|80% 처음 도달| E[한 번만 알림]
  E --> C
  D -->|100% 이상| F[같은 팀의 실행 중단]
  B -->|한도 소진| F
  F --> G{남은 프로세스가 0개인가}
  G -->|남음 또는 모름| I[재요청 또는 상태만 확인]
  I --> G
  G -->|0개| J[끝난 결과 보존]
  J -->|사람이 이어 하기 또는 새 말| K[남은 일에 새 한도]
  K --> A
~~~

- **팀 한도**는 환산 토큰 100만이다. 새 입력, 캐시 쓰기, 출력을 더하고 캐시 읽기는 10분의 1만 더한다. 먼저 제공자별 입력과 출력의 뜻을 맞춘다. 실제 구독 잔량과 청구 금액은 [사용량](design-system.html?part=usage)에서 따로 본다.
- **같은 팀**은 `team_key`로 묶는다. [우리 팀](Nara-설정-비교.html?screen=teamWork&platform=web&layout=b&teamCase=planCarried)은 같은 계획에 속한 작업 세션 전부, 제공자 팀은 처음 팀원을 확인한 턴의 시작부터 리더와 팀원 전체다. 작업 안에서 생긴 팀은 작업의 키를 물려받는다. 재시작, 수정, 추가 뒤에도 이어서 센다. `af` run을 더하지 않는다.
- **임시와 최종**을 같은 턴에 더하지 않는다. 실행 중 1만씩 늘 때마다 임시값을 적는다. 최종값이 오면 같은 행을 교체한다. 어림값은 [약](Nara-설정-비교.html?screen=teamWork&platform=web&layout=b&teamCase=estimated), [일부만 앎](Nara-설정-비교.html?screen=teamWork&platform=web&layout=b&teamCase=usageUnconfirmed), 전혀 모름을 구분한다. 합계에 팀원 표시 수치를 다시 더하지 않는다.
- **80%**에서 [한 번만 안내](Nara-설정-비교.html?screen=teamWork&platform=web&layout=b&teamCase=near)한다. 100%이면 같은 키의 모든 턴을 [중단 중](Nara-설정-비교.html?screen=teamWork&platform=web&layout=b&teamCase=cap)으로 바꾸고 시작 직전에도 확인한다. 진행 중이던 요청 때문에 소폭 넘을 수 있다. 중단 뒤 [이어 하기](Nara-설정-비교.html?screen=teamWork&platform=web&layout=b&teamCase=budgetStopped) 한 개와 ‘100만을 더 쓸 수 있어요’만 둔다. 새 한도는 0부터 센다.
- **자리**는 제공자 팀 턴 전체가 서버 기본 4개다. 소유자가 1~8개로 조정한다. [대기](Nara-설정-비교.html?screen=teamWork&platform=web&layout=b&teamCase=teamSlot)는 시작 전의 팀과 재시작 팀이다. [도중에 생긴 팀](Nara-설정-비교.html?screen=teamWork&platform=web&layout=b&teamCase=lateTeam)은 계속 실행하고 수에 포함한다. 우리 팀 작업 세션은 `af`와 함께 전체 8개, 제공자별 6개 안에서 센다. 사람의 답을 기다릴 때 자리를 놓는다. [메모리 부족](Nara-설정-비교.html?screen=teamWork&platform=web&layout=b&teamCase=memory)은 실행 환경이 알려 준 예외다. 메모리 추정으로 임의 종료하지 않는다.
- **중단**은 사람의 중단, 비상 정지, 사용량 소진, 60분 초과에 공통이다. 새 시작을 막고 리더·팀원·늦게 온 팀원까지 확인한다. [남은 실행](Nara-설정-비교.html?screen=teamWork&platform=web&layout=b&teamCase=remaining)이 있거나 수를 모르면 종료와 보관을 확정하지 않는다. [다시 멈추기](Nara-설정-비교.html?screen=teamWork&platform=web&layout=b&teamCase=retryStop)는 중단을 요청한다. [다시 확인하기](Nara-설정-비교.html?screen=teamWork&platform=web&layout=b&teamCase=checkStop)는 `checkOnly`로 조회만 한다. PM 답만 멈춘 경우 승인한 작업까지 중단하지 않는다.
- **재시작**은 [자동 이어 하기](RECOVERY.md)에서 결정한다. [리더만 복구](Nara-설정-비교.html?screen=teamWork&platform=web&layout=b&teamCase=restartedTeam)할 때 완료한 이름·가린 결과 요약과 끊긴 이름을 앞에 붙인다. 총 8,000자를 넘으면 뒤를 생략하고 남은 건수를 표시한다. 팀원 중 한 명이라도 도구 승인을 기다렸으면 팀 전체가 사람을 기다린다. 발송 결과를 모르면 `send_check`로 남긴다.
## 6. 제공자별 차이와 현재 확인 범위

[ADR-0041 §7](../../adr/0041-representative-pm-autonomous-orchestration.md)의 2027-01-01 측정 표와 [계약 §54.10](../../../design/SPEC/CONTRACTS.md)을 [변경 근거](DECISIONS.md)의 버전에서 읽었다. 아래 숫자는 그 작업자가 기록한 표본이다. 이번 시안 작업에서 모델을 실행하지 않았다. 응답 시간은 보장값이 아니다.

| 실행 방법 | 기록에서 관찰한 내용 | 시안과 개발에 미치는 영향 |
| --- | --- | --- |
| `agy` | 1.6.7의 팀이 73~89초, 진행 중 보낸 말의 응답은 7초다. 팀원 사용량 18~45%가 빠졌다. 기존 PM 환경에서 0명인데 종료 응답이 왔다. 기록 폴더만 바꾼 1회는 2명이 49.5초에 끝났다. | 첫 응답이나 종료 표시만으로 성공을 만들지 않는다. 리더와 명단이 있는 팀원의 사용량을 합친다. [#4975](https://github.com/chonamdoo/agentflow-desk/pull/4975) 뒤 생각 토큰 중복은 별도로 수정됐다. 전원 집계와 동시 승인은 추가 확인한다. |
| Claude | 2.1.358의 첫 답 뒤 입력을 닫자 팀원 승인이 `Stream closed`로 실패했다. 진행 중 글 전달 1.6초, 팀원 사용량 누락 78~82%다. | 팀이 일하면 입력을 유지한다. 답의 개수만으로 종료를 정하지 않는다. 리더와 팀원의 사용량을 함께 센다. [#4944](https://github.com/chonamdoo/agentflow-desk/issues/4944)와 읽기 제한 상속 확인 전에는 [팀 작업 세션](Nara-설정-비교.html?screen=teamWork&platform=web&layout=b&teamCase=workflow)을 열지 않는다. |
| Codex | 0.180.0에서 리더 중단 뒤 두 팀원이 각각 15.6초와 18.2초까지 실행했다. 진행 중 글 전달은 별도 연결에서 5.6초다. | [#4968](https://github.com/chonamdoo/agentflow-desk/pull/4968)은 팀원 이벤트 인식에 반영됐다. 작업 보드 집계, 팀원별 중단, 전체 사용량과 진행 중 글 전달은 따로 검증한다. `exec`만 있으면 지금 전하기를 숨긴다. |
| Grok | 2.0.30에서 자동 편집이 취소됐는데 종료 코드가 0이었다. ACP 연결에서 취소 0.3초, 진행 중 요청 25초였다. | [#4946](https://github.com/chonamdoo/agentflow-desk/issues/4946)에서 연결을 확인한다. 취소와 성공을 나눈다. 진행 중 값은 추정임을 표시한다. 사용량이 일부뿐이면 실측인 것처럼 보이지 않는다. |

1. 제공자별 모델·계정·실행 버전·권한으로 결정한 값만 쓴다. 이름의 일부, 모드 아이콘과 다른 모델의 성공 기록을 재사용하지 않는다. [모델별 모드](MODEL-MODES.md)에서 고를 수 있는 옵션과 실제 관찰한 팀원은 별개다.
2. `agy`와 Claude의 새 입력에는 캐시가 빠져 있다. Codex와 Grok은 입력에서 캐시 읽기를 뺀다. 출력에 포함된 생각 토큰을 따로 더하지 않는다. Grok ACP의 생각 토큰도 출력 안에 있다. 기록이 불완전하면 추정치를 남긴다.
3. Codex 누적값은 스레드마다 센다. 끊기기 전까지 확정한 양과 도중에 마지막으로 읽은 양을 따로 둔다. 중단 뒤 계산 방법은 아래 예시를 따른다.
4. 모델이 스스로 팀을 열었는지, 팀원이 권한을 물려받았는지, 종료 신호가 실제로 전달됐는지 모르면 지원 상태를 높이지 않는다. 한 명만 멈추는 동작은 네 제공자에서 모두 검증한 뒤 함께 연다. 그전에는 전체 중단 범위를 먼저 알린다. 기존에 지원하는 항목이 사라지지 않도록 별도 대조한다.

### 중단 뒤 팀 사용량을 계산하는 방법

[계약 §54.10](../../../design/SPEC/CONTRACTS.md)과 [#4988](https://github.com/chonamdoo/agentflow-desk/issues/4988)의 수락 예시다. 아래 표의 시작점은 확정 60만 토큰이다. 실제 계정의 사용량이나 청구서와 구분한다.

| 마지막으로 읽은 값과 이어서 받은 값 | 보여 줄 합계 | 이유 |
| --- | --- | --- |
| [80만에서 끊김 → 85만](Nara-설정-비교.html?screen=teamWork&platform=web&layout=b&teamCase=cumCarry) | 85만 | 앞서 센 80만에 5만만 더한다. |
| [80만과 85만에서 끊김 → 90만](Nara-설정-비교.html?screen=teamWork&platform=web&layout=b&teamCase=cumTwice) | 90만 | 마지막으로 쓴 5만만 더한다. |
| [새로 센 8만](Nara-설정-비교.html?screen=teamWork&platform=web&layout=b&teamCase=cumNew) | 68만 | 확정 60만에 새 8만을 더한다. |
| [새로 센 5만에서 끊김 → 8만](Nara-설정-비교.html?screen=teamWork&platform=web&layout=b&teamCase=cumReset) | 68만 | 60만과 5만에 3만을 더한다. |
| [80만에서 끊김 → 새 5만에서 끊김 → 8만](Nara-설정-비교.html?screen=teamWork&platform=web&layout=b&teamCase=cumLost) | 88만 | 80만과 5만에 3만을 더한다. |
| [80만에서 끊김 → 65만 → 85만](Nara-설정-비교.html?screen=teamWork&platform=web&layout=b&teamCase=cumOmitted) | 105만 | 끊긴 몫을 잇지 못한 65만에서 60만을 뺀다. 80만에 5만과 20만을 더한다. 팀이 전부 멈춘 후에만 ‘이어 하기’를 보인다. |
| [같은 결과를 두 번 받음](Nara-설정-비교.html?screen=teamWork&platform=web&layout=b&teamCase=cumRepeated) | 85만 유지 | 값이 같으면 두 번째 증가분은 0이다. |

- 캐시를 포함한 입력과 출력이 **둘 다** 직전 관측 이상이면 직전 관측을 뺀다. 아니면 두 값 모두 확정 누적 이상인지 본다. 이때는 확정 누적을 뺀다. 둘 다 성립하지 않으면 0에서 다시 센다. 같은 기준을 모든 항목에 적용하고 음수는 0으로 둔다.
- 도중에 읽은 기록을 순서대로 저장한 뒤 확정한다. [옛 대화](Nara-설정-비교.html?screen=teamWork&platform=web&layout=b&teamCase=cumAbsent)의 기준이 없거나 [제공자 스레드 ID](Nara-설정-비교.html?screen=teamWork&platform=web&layout=b&teamCase=cumMissing)가 없으면 `usageComplete: false`를 유지한다. 기존 대화의 다른 행을 근거로 빼지 않는다. 새 팀원은 별도로 0에서 시작한다.
- 기준을 모르는 채로 [한도를 넘어선 경우](Nara-설정-비교.html?screen=teamWork&platform=web&layout=b&teamCase=cumLimit)는 실제보다 많이 셌을 수 있다고 알려 준다. [다시 쓸 수 있는 양](Nara-설정-비교.html?screen=teamWork&platform=web&layout=b&teamCase=extendBudget)을 함께 설명한다. 새로 센 값이 첫 관측부터 이전 기준을 넘었다면 반대로 적게 셀 수 있다. 강제로 종료한 실제 대화의 누적 방식은 [미확인]이다.
- `agy` 팀 리더의 기록 55,940과 3,745, 100,849를 합치면 160,534다. 생각 2,699는 출력에 포함된다. [#4975](https://github.com/chonamdoo/agentflow-desk/pull/4975) 전의 표시와 차이가 날 수 있다. [ADR-0041 §7](../../adr/0041-representative-pm-autonomous-orchestration.md) 표 16의 예시다.

### 도중에 끊긴 구간의 사용량

[계약 §54.10](https://github.com/chonamdoo/agentflow-desk/blob/3c593a7343/design/SPEC/CONTRACTS.md#L5360)에서 환산량이 10,000 늘 때마다 턴별 임시값을 적는다. 확정하면 같은 행의 값을 바꾼다. [복구한 기록](Nara-설정-비교.html?screen=teamWork&platform=web&layout=b&teamCase=recoveredLog)은 임시값에 더하지 않는다. [읽을 기록이 없으면](Nara-설정-비교.html?screen=teamWork&platform=web&layout=b&teamCase=noLog) 마지막 추정치를 쓴다. 중단 구간에서 작성 중이던 답은 기록에 빠질 수 있다. 복구한 뒤에도 `usageComplete: false`와 ‘약’을 유지한다. Grok의 [불완전한 최종값](Nara-설정-비교.html?screen=teamWork&platform=web&layout=b&teamCase=incompleteFinal)에도 같은 표시를 쓴다.

| 근거 | 확정분과 끊긴 구간 | 이어진 구간 | 화면 합계 |
| --- | --- | --- | --- |
| `app-server` 실측 | 29,612 + 72,821 | 120,944 − 84,102 | [약 139,275](Nara-설정-비교.html?screen=teamWork&platform=web&layout=b&teamCase=cumRecovered) |
| `exec` 실측 | 32,936 + 67,100 | 117,116 − 83,136 | [약 134,016](Nara-설정-비교.html?screen=teamWork&platform=web&layout=b&teamCase=cumCommand) |
| 두 번 끊긴 경우의 계산 예시 | 29,612 + 72,821 + 36,842 | 122,506 − 102,506 | [약 159,275](Nara-설정-비교.html?screen=teamWork&platform=web&layout=b&teamCase=cumRepeatedLoss) |

### 한 사람만 멈추는 경우

[계약 §54.7](https://github.com/chonamdoo/agentflow-desk/blob/3c593a7343/design/SPEC/CONTRACTS.md#L5234) · [피처맵](Nara-피처맵.html?feature=F1382) · 이 흐름은 구현 전이다.

1. [대상 확인](Nara-설정-비교.html?screen=teamWork&platform=web&layout=b&teamCase=stopChild)에서 이름과 범위를 확인한다. [취소](Nara-설정-비교.html?screen=teamWork&platform=web&layout=b&teamCase=stopAborted)하면 아무에게도 중단을 보내지 않는다. [지원 전](Nara-설정-비교.html?screen=teamWork&platform=web&layout=b&teamCase=stopUnavailable)에는 한 명을 멈추는 버튼을 숨긴다.
2. Codex의 `turn/interrupt`는 선택한 팀원의 스레드에만 보낸다. `interrupted`가 와도 실행한 명령이 남으면 [멈추는 중](Nara-설정-비교.html?screen=teamWork&platform=web&layout=b&teamCase=stoppingChild)이다. `processId`로 운영체제의 프로세스를 직접 종료하지 않는다.
3. 명령의 `item/completed`를 받은 뒤 [취소](Nara-설정-비교.html?screen=teamWork&platform=web&layout=b&teamCase=stoppedChild)로 바꾼다. 리더에게 `turn/steer`로 한 번 알린다. 기다림이 바로 풀리는지는 [미확인]이다.
4. [대화를 중지](Nara-설정-비교.html?screen=teamWork&platform=web&layout=b&teamCase=devServerStop)하면 그 대화가 시작한 개발 서버도 닫는다. [정상 종료](Nara-설정-비교.html?screen=teamWork&platform=web&layout=b&teamCase=devServerKeep) 때는 남긴다. 소유자를 확인할 수 없으면 종료하지 않고 남은 실행을 알린다.

## 7. 제품 연결 근거와 남은 확인

다음은 main `97d2a0e3b2`에서 확인한 경로와 이후 병합된 변경이다. UI 코드가 있다는 사실만으로 실행 성공을 판정하지 않는다.

| 위치 | 확인한 경로 | 남은 확인 |
| --- | --- | --- |
| 서버 | `server-rs/crates/af-desk-server/src/capability/sessions.rs:118`, `server-rs/crates/af-protocol/src/pm_delegation.rs:95` · 설정과 실행 방식 판정. `routes_batch3/sessions_inbox_orch.rs`에서 작업 요청을 `work_tasks.rs`로 보낸다. | 시작 불가 항목은 계획 전체를 막고 같은 사유의 `409`와 시작 0건을 확인한다. 중단과 재개가 겹치는 경우는 [#4982](https://github.com/chonamdoo/agentflow-desk/pull/4982)에서 순서를 보완했다. `3d48bd9213`의 `work_tasks.rs:1504`에 후속 중단을 유지하는 시험이 있다. 제품 화면은 [미확인]이다. |
| 웹과 모바일 웹 | `app/apps/web/src/components/workbench/right-panel.tsx:506`에서 작업 패널, `components/orchestration/pm-work-tasks-panel.tsx`에서 조작, `lib/pm-work-tasks.ts:737`과 748에서 멈춤과 이어 가기 요청을 확인했다. | 화면에서 작업을 연 뒤 정확한 작업 ID로 요청하고 갱신되는지 [미확인]이다. 멈춤 응답의 과거 404를 현재 버전 성공으로 바꾸지 않는다. |
| Mac | `experiments/desk-gpui/crates/desk-gpui/src/overview_rail.rs:2658`에서 목록을, `desk-protocol/src/pm_work_tasks.rs`에서 요청을 확인했다. | 오른쪽 열과 접힌 창에서 승인·발송·실패 복구를 확인한다. |
| iPhone | `mobile/ios/Packages/AgentFlowKit/Sources/AgentFlowFeatures/ProjectSessionView.swift:966`, 1549와 1957 부근에서 목록 진입과 작업 대화 경로를 확인했다. | 한 줄을 누르고 돌아올 때 초안과 선택을 유지하는지 기기에서 확인한다. |
| Android | `mobile/android/app/src/main/kotlin/com/agentflow/mobile/ui/screens/ProjectSessionScreen.kt:1674`, 1814와 `viewmodel/PmWorkTasksViewModel.kt`의 요청을 확인했다. | 두 창 전환, 폴더블과 휴대폰에서 같은 작업을 중복 시작하지 않는지 확인한다. |

서버가 보내는 `children`과 `team`은 보드·목록·요약·알림에서 같은 기준으로 계산해야 한다. 작업 수와 팀원 수를 합치지 않는다. 개발 순서는 ADR-0041 §7.5의 의존 관계를 따른다. 상태와 취소, 사용량, 보드 집계가 먼저다. 실제 동작을 확인한 제공자만 화면에서 열고, 마지막에 [피처맵](Nara-피처맵.html?feature=F1245)의 진입·동작·복구를 대조한다.

### 구현 이슈와 연결한 확인 항목

아래 항목은 별도 개발 작업이다. 같은 시안을 읽고, 각 환경에서 같은 입력과 기대 결과로 확인한다. [기능 화면](Nara-피처맵.html?feature=F1245)에서 상태별로 열 수 있다.

| 화면·작업 | 구현 이슈 | 확인할 결과 |
| --- | --- | --- |
| 팀원과 원문 | [#4987](https://github.com/chonamdoo/agentflow-desk/issues/4987) | 이름·종료·취소·미확인과 실제 0명을 구분한다. 요약은 가린 240자다. 허용된 기기만 원문을 연다. |
| 사용량과 중단 | [#4988](https://github.com/chonamdoo/agentflow-desk/issues/4988) · [#4989](https://github.com/chonamdoo/agentflow-desk/issues/4989) · [#4990](https://github.com/chonamdoo/agentflow-desk/issues/4990) | 같은 계획의 두 작업이 각각 50만이면 함께 멈춘다. 남은 작업이 있으면 보관하지 않는다. 네 팀이 실행 중이면 새 팀은 기다린다. |
| 작업 목록·PM 요약·알림과 각 앱 | [#4991](https://github.com/chonamdoo/agentflow-desk/issues/4991) · [#4992](https://github.com/chonamdoo/agentflow-desk/issues/4992) | 세 곳에서 같은 수를 읽는다. 작업 0개와 관찰 불가를 구분한다. 상한에서 ‘이어 하기’ 하나만 보인다. |
| 원래 명령과 중간 지시 | [#4993](https://github.com/chonamdoo/agentflow-desk/issues/4993) · [#4994](https://github.com/chonamdoo/agentflow-desk/issues/4994) · [#4996](https://github.com/chonamdoo/agentflow-desk/issues/4996) | 명령을 고치지 않는다. PM 모델 호출이 없다. 기록 폴더를 분리한다. 승인 번호가 같은 두 실행을 합치지 않는다. 권한 부족과 전달 결과 미확인을 구분한다. |
| PM 재호출·계획 확인 | [#4995](https://github.com/chonamdoo/agentflow-desk/issues/4995) | 같은 변화는 한 번, 일곱 번째는 0회다. 복구 후 변화는 모아서 한 번 알린다. 끊긴 PM을 변화 알림으로 다시 시작하지 않는다. 승인 불가면 새 실행은 0건이다. |
| 제공자별 지원과 승인 | [#4944](https://github.com/chonamdoo/agentflow-desk/issues/4944) · [#4946](https://github.com/chonamdoo/agentflow-desk/issues/4946) · [#4954](https://github.com/chonamdoo/agentflow-desk/issues/4954) | 첫 답 뒤 입력 유지, 팀의 실제 종료, 실행마다 다른 승인 근거를 확인한다. |
| 서버 재시작 | [#4952](https://github.com/chonamdoo/agentflow-desk/issues/4952) | 사람이 멈춘 작업, 답 대기와 외부 변경 예외는 [재시작 설계](RECOVERY.md)에서 확인한다. |

### PM의 대화와 작업 안의 팀을 나누는 방법

[팀 보기와 알림](Nara-피처맵.html?feature=F1247) · [공용 견본](system/fixtures/team-summary.json) · [시안 부품](system/components/team.js) · [계약 §54.7](../../../design/SPEC/CONTRACTS.md) · [#4991](https://github.com/chonamdoo/agentflow-desk/issues/4991) · [#4992](https://github.com/chonamdoo/agentflow-desk/issues/4992)

한 답변에서 PM이 직접 조사한 팀원은 `pm.children`에 표시한다. 맡긴 작업 안의 팀원은 `tasks[].children`에 표시한다. 어느 쪽도 작업 건수나 완료 건수에 더하지 않는다. 넓으면 대화 오른쪽의 작업 목록을 쓴다. 좁으면 입력창 위 한 줄에서 같은 목록을 연다. 알림과 요약은 대화에서도 확인한다.

| 조건 | 열어 볼 사례 | 확인할 값 |
| --- | --- | --- |
| 따로 맡긴 작업 없이 조사만 진행 | [작업 목록](Nara-설정-비교.html?screen=teamWork&platform=web&layout=b&teamCase=pmChildren) · [PM 요약](Nara-설정-비교.html?screen=teamWork&platform=web&layout=b&teamCase=pmSummary&teamView=chat) · [알림](Nara-설정-비교.html?screen=teamWork&platform=web&layout=b&teamCase=pmNotification&teamView=chat) | 세 곳 모두 작업 0건, 팀원 2명, 진행 2명이다. 리더와 팀원 사용량은 312,000이다. 팀 요청이 새 작업으로 중복 생성되지 않는다. |
| 현재 답과 바로 앞 답 | [상태별 인원](Nara-설정-비교.html?screen=teamWork&platform=web&layout=b&teamCase=pmActiveAndPrevious) | 진행, 차례나 승인 대기, 한도 대기, 종료, 실패, 취소, 확인할 수 없음이 각 1명이다. 기록과 관찰 역할은 열어 볼 수 있지만 합계에서 뺀다. 9줄 중 7명이다. 팀이 진행 중이어도 사용자가 답할 요청이 있을 수 있다. |
| 작업 안의 팀 | [모두 확인](Nara-설정-비교.html?screen=teamWork&platform=web&layout=b&teamCase=taskChildren) · [일부만 확인](Nara-설정-비교.html?screen=teamWork&platform=web&layout=b&teamCase=taskIncomplete) | 작업 1건이다. 팀을 확인할 수 없으면 0명으로 바꾸지 않는다. 리더의 8,200만 알려진 경우 ‘일부’를 붙인다. |
| 비슷해 보이는 빈 상태 | [관찰 후 0명](Nara-설정-비교.html?screen=teamWork&platform=web&layout=b&teamCase=pmNone) · [확인 불가](Nara-설정-비교.html?screen=teamWork&platform=web&layout=b&teamCase=pmNotObserved) · [이전 서버](Nara-설정-비교.html?screen=teamWork&platform=web&layout=b&teamCase=pmOlder) | 각각 ‘팀원 0명’, ‘팀원 확인할 수 없음’, 새 항목 미표시다. 확인 불가인 할 일과 변경 파일도 각각 표시한다. |
| 목록을 다시 읽을 때 | [사용량 갱신](Nara-설정-비교.html?screen=teamWork&platform=web&layout=b&teamCase=pmCountRefresh) | 다른 변경이 없으면 319,990에서 320,010으로 1만 단위가 달라질 때 목록 변경 번호가 바뀐다. 팀원 상태 변경은 사용량과 별개다. |

견본은 화면에 필요한 집계 필드만 담았다. 실제 사용자 기록은 없다. 먼저 세 곳의 수와 상태가 같은지 비교한 뒤, 담당자 행을 눌러 역할·모델·시각·토큰·요약을 본다. [원문 권한 없음](Nara-설정-비교.html?screen=teamWork&platform=web&layout=b&teamCase=privateOutput)과 [기록 없음](Nara-설정-비교.html?screen=teamWork&platform=web&layout=b&teamCase=noOutput)은 구분한다. 제품 네 곳에서 이 견본을 읽는 일과 실제 기록 재생은 개발 단계에서 확인할 사항이다.

### 사용자가 PM을 다시 시작해야 하는 때

| 일어난 일 | 사용자에게 보이는 결과와 제한 |
| --- | --- |
| 실패, 사용자가 멈추지 않은 일시 중지, 결과 누락·도구 미지원·시작 여부 미확인, 한 계획 종료 | [30초 모음](Nara-설정-비교.html?screen=teamWork&platform=web&layout=b&teamCase=pmWakeOnce)에서 작업·시도·상태·원인이 같은 변화는 한 번만 전달한다. 계획 종료는 계획마다 한 번이다. 사용자가 취소·철회한 건과 비상 정지는 뺀다. 기존 완료 검사 알림은 유지한다. |
| [진행 문구·할 일·팀원 변화](Nara-설정-비교.html?screen=teamWork&platform=web&layout=b&teamCase=pmWakeSkip) | 시작 알림, 사용자에게 보낸 요청, 보관한 대화, 자동으로 이어 할 중단도 새 PM을 부르지 않는다. 시작 직전에 중단과 보관을 다시 확인한다. |
| [여섯 번째 시작 실패](Nara-설정-비교.html?screen=teamWork&platform=web&layout=b&teamCase=pmWakeFailed) · [한도 소진](Nara-설정-비교.html?screen=teamWork&platform=web&layout=b&teamCase=pmLimit) | 부모 대화의 마지막 사용자 메시지부터 최대 여섯 번이다. 기록을 쓰기 전 실패해도 시도는 센다. 전달은 실제 시작한 경우만 센다. 일곱 번째부터는 ‘PM 대화’에 바뀐 건수만 표시한다. |
| 서버를 다시 켬 | [끊긴 답변](Nara-설정-비교.html?screen=teamWork&platform=web&layout=b&teamCase=pmWakeResume)은 이어 할 때 변경을 함께 보낸다. [쉬던 PM](Nara-설정-비교.html?screen=teamWork&platform=web&layout=b&teamCase=pmWakeRestore)은 마지막 답변을 시작한 뒤 변경을 모아 한 번만 부른다. [사용자 재개 대기](Nara-설정-비교.html?screen=teamWork&platform=web&layout=b&teamCase=pmWakeStopped) 중에는 알림으로 시작하지 않는다. |
| [계획을 승인하기 전에 권한이 바뀜](Nara-설정-비교.html?screen=teamWork&platform=web&layout=b&teamCase=pmWakeApproval) | 시작할 수 없는 일과 이유를 미리 보인다. 한 건이라도 막히면 전체 승인은 `409`이고 시작은 0건이다. |
| [합계 50만씩 두 작업](Nara-설정-비교.html?screen=teamWork&platform=web&layout=b&teamCase=planCombined) · [작업 0건인 PM도 100만 도달](Nara-설정-비교.html?screen=teamWork&platform=web&layout=b&teamCase=pmAtLimit) | 같은 팀 키에 속한 실행을 모두 멈춘다. 남은 실행이 없을 때 ‘이어 하기’만 표시한다. [직접 재개](Nara-설정-비교.html?screen=teamWork&platform=web&layout=b&teamCase=planContinue)나 새 사용자 메시지가 있어야 0부터 센다. 대기 글과 PM의 자동 호출은 한도를 돌려놓지 못한다. |
| [중단 중 재시작](Nara-설정-비교.html?screen=teamWork&platform=web&layout=b&teamCase=pmAllStopped) · [실행 신원 미확인](Nara-설정-비교.html?screen=teamWork&platform=web&layout=b&teamCase=pmUnverifiedPid) | [#4989](https://github.com/chonamdoo/agentflow-desk/issues/4989)에 따라 하나라도 남으면 보관 0건이다. 실행 번호와 직접 확인하는 방법을 접어 둔다. 번호만 같은 다른 실행은 중단하면 안 된다. 다시 확인하기는 상태만 읽는다. |

근거는 [계약 §18.4·§54.10](../../../design/SPEC/CONTRACTS.md), [#4990](https://github.com/chonamdoo/agentflow-desk/issues/4990), [#4995](https://github.com/chonamdoo/agentflow-desk/issues/4995)다. 알림 횟수, 팀 사용량과 계정 사용량은 서로 다른 제한이다. 한쪽이 초기화돼도 나머지가 풀리지 않는다.

## 8. 결정과 대안 비교

| 쟁점 | 채택 기준과 이점 | 비용·다른 선택의 이점 | 다시 판단할 조건 |
| --- | --- | --- | --- |
| 한 보드와 두 실행 방법 | 명령을 바꾸지 않고 PM이 계속 답한다. 상태 표시와 승인 흐름을 한 곳에서 관리한다. | 제공자별 실행을 맞춰야 한다. 모두 우리 팀으로 바꾸면 제어가 쉽지만 사용자가 지정한 방식과 팀원 간 협업을 잃는다. | 팀 명령이 작업의 읽기 제한과 중단을 지키지 못하면 그 명령을 잠근다. |
| 한 계획의 합계 | 작업을 나누거나 수정해도 비용 한도가 불어나지 않는다. | 별도 작업마다 한도를 두면 오래 일하기 편하다. 대신 계획 크기에 따라 총량이 커진다. | 측정한 단순 팀은 환산 2.5만~15만, 리뷰 팀은 27.9만이다. 10만 상한이면 결과 전에 멈추는 사례가 있다. 장시간·10명 이상은 [미확인]이다. |
| 동시에 시작할 팀 수 | 측정한 최대 734MB를 네 번 사용하면 약 2.9GB다. 시작만 조절해 이미 일하는 팀의 갑작스러운 중단을 줄인다. | 실행 중 자발적으로 생긴 팀 때문에 일시적으로 넘을 수 있다. 메모리 강제 종료는 더 직접적이지만 공유 프로세스를 잘못 멈출 위험이 있다. | 장치별 메모리와 대기 시간 실측으로 기본값을 재검토한다. 2.9GB는 추정치다. |
| 사람이 결과 확인 | 서로 다른 결론을 낸 팀이 종료 응답을 보낸 사례가 있다. 선택·승인·발송을 나누면 결과와 권한이 분명하다. | 한 번에 자동 마무리하면 클릭이 줄어든다. 대신 잘못된 제출과 발송을 막을 확인 지점이 사라진다. | 개발 실행은 계속 `run.done`, 발송은 별도 승인과 전송 증빙을 쓴다. |

승인과 비용, 중단 범위를 맞추는 결정에는 근거가 충분하다. 제공자별 성능 순위와 모든 기기의 최적 동시 실행 수는 위 표본만으로 확정하지 않는다.
