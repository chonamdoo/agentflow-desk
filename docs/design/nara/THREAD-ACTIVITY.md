# 이 대화의 예약과 에이전트

[시작점](START.md) · [공통 부품](design-system.html?part=threadActivity) · [웹에서 확인](Nara-설정-비교.html?screen=threadActivity&activityCase=confirm&platform=web&layout=b&size=1440x900) · [휴대폰에서 확인](Nara-설정-비교.html?screen=threadActivity&activityCase=history&platform=phone&layout=b&size=320x568&theme=dark)

[디자인 #5235](https://github.com/chonamdoo/agentflow-desk/issues/5235)는 화면과 연결 기준을 정한다. 시안 안에서만 예시가 바뀐다. 예약을 등록하거나 실제 작업을 실행하지 않는다. 서버 담당이 [예약 #5230](https://github.com/chonamdoo/agentflow-desk/issues/5230)과 [에이전트 조회 #5231](https://github.com/chonamdoo/agentflow-desk/issues/5231)을 구현한다. 제품과의 연결은 별도로 검증한다.

## 사용자가 보는 순서

1. 대화에서 “한 시간마다 검색 속도를 확인하고 느려진 구간을 알려 줘”라고 요청한다. 대화에는 그 요청과 확인 상태가 남는다. 입력창 아래에 고정 안내를 추가하지 않는다.
2. 넓은 창에서는 오른쪽 스레드 패널의 상단 워크플로우 카드 아래 1줄 리듬(`스레드 자동화` · `실행 중인 에이전트` · 기존 항목)에서 패널 내 상세로 **이 대화의 예약**과 **에이전트**를 연다. 좁은 창은 기존 스레드 버튼과 전체 화면을 쓴다. 현재 대화의 제목과 상태는 상단에 한 번만 나온다. 우측 스레드 패널(데스크톱·모바일 모두)에는 `대화 고정` 토글을 두지 않는다. 프로젝트 전체와 봇의 예약은 섞지 않는다.
3. 할 일, 주기, 시간대와 다음 실행 3회를 읽는다. “30분 뒤 한 번”은 1회만 표시한다. 시간이 없으면 물어본다. 임의로 시간을 채우지 않는다. 편집하면 바뀐 조건으로 다음 시간을 다시 받는다.
4. **확인하고 켜기**를 한 번 눌러 켠다. 응답이 오기 전에는 스위치를 표시하지 않는다. 취소하면 실행도 등록도 없다. 응답을 잃으면 **상태 확인**으로 같은 요청의 결과를 조회한다.
5. 켜진 행은 이름, 주기와 다음 시각, 편집, 지금 실행, 스위치를 보여 준다. 긴 이름은 한 줄로 줄인다. 행을 열면 전체 이름, 할 일과 실행 시각을 확인한다. 일시정지는 다음 회차부터 적용한다. 진행 중인 실행을 멈췄다고 표시하지 않는다.
6. 아래 **에이전트**에서 진행과 대기를 따로 센다. 작업을 선택해 상세를 연다. **이전 작업**에서 실패 수와 사유를 확인하고 다음 기록을 펼친다. 조회 실패와 미지원은 0명이 아니다. 확인된 빈 목록만 접는다.

## 실행 정책

[소유자가 승인한 다섯 가지 결정](https://github.com/chonamdoo/agentflow-desk/issues/5230#issuecomment-8294688602)을 두 테마와 모든 화면 크기에 똑같이 적용한다.

| 조건 | 처리 | 시안의 상태 |
| --- | --- | --- |
| 대화에서 다른 작업 진행 | 정기 회차는 사유를 남기고 건너뛴다. 지금 실행은 거절한다. 둘 다 대기열에 넣지 않는다. | [건너뜀](Nara-설정-비교.html?screen=threadActivity&activityCase=busy&platform=web&layout=b) · [거절](Nara-설정-비교.html?screen=threadActivity&activityCase=rejected&platform=web&layout=b) |
| 모델이 예약을 제안 | 서버가 요청 원문, 구조와 시각을 검증한다. 모델은 초안만 만든다. 예약·작업·봇·무인 실행에는 제안 도구를 주지 않는다. | [되묻기](Nara-설정-비교.html?screen=threadActivity&activityCase=clarify&platform=web&layout=b) · [한 번](Nara-설정-비교.html?screen=threadActivity&activityCase=once&platform=web&layout=b) |
| 무인 실행 | 확인할 때와 실행할 때 모두 허용된 권한만 쓴다. 승인이 필요한 요청은 자동 거절하고 사유를 남긴다. | [승인 거절](Nara-설정-비교.html?screen=threadActivity&activityCase=denied&platform=web&layout=b) |
| 서버가 꺼지거나 잠듦 | 놓친 시각과 사유를 기록한다. 뒤늦게 실행하지 않는다. | [서버 중지](Nara-설정-비교.html?screen=threadActivity&activityCase=missed&platform=web&layout=b) |
| 대화 보관·복원·삭제 | 보관 시 끄고 복원해도 꺼진 상태로 둔다. 켜진 예약이 하나라도 있으면 대화 삭제를 막고 먼저 끄도록 안내한다. | [보관](Nara-설정-비교.html?screen=threadActivity&activityCase=archived&platform=web&layout=b) · [복원](Nara-설정-비교.html?screen=threadActivity&activityCase=restored&platform=web&layout=b) · [삭제 제한](Nara-설정-비교.html?screen=threadActivity&activityCase=deletion&platform=web&layout=b) |

## 서버와 맞출 항목

아래 이름은 연결 제안이다. 실제 응답과 경로는 서버 계약이 확정될 때 대조한다. 현재 지원 여부를 시안 데이터로 판정하지 않는다.

| 화면 | 서버에서 받아야 할 값 | 연결할 동작 |
| --- | --- | --- |
| [F1414 초안](Nara-피처맵.html?feature=F1414) | `sessionId`, `sourceMessageId`, `id`, `revision`, `title`, `promptMd`, `state`, `schedule`, `nextRunsMs`, `questions` | 대화의 `propose_schedule` 제안과 `schedule-drafts` 조회 결과를 맞춘다. 편집·취소는 같은 초안을 가리킨다. `ready`에서만 `confirm`할 수 있다. `needs_input`이면 부족한 조건만 묻는다. |
| [F1415 실행](Nara-피처맵.html?feature=F1415) | 예약별 `id`, `revision`, `allowedActions`, `pauseReason`, `nextRunsMs`, `activeRun`, `lastRun` | `schedules`에서 읽고 `pause`, `resume`, `run`, 변경과 삭제는 허용된 항목만 보낸다. 실행 기록은 `runs`의 `slotMs`, `trigger`, `decision`, `status`, `reason`을 구별한다. 실행 요청을 접수해도 완료로 세지 않는다. |
| [F1416 경합과 연결](Nara-피처맵.html?feature=F1416) | 기능 표지 `sessions.schedules`, 현재 상태와 버전, 요청 식별자 | 미지원일 때 실행을 제공하지 않는다. 읽기 전용이거나 연결이 끊기면 변경을 막고 마지막으로 확인한 상태를 구분한다. 충돌하면 내 입력을 유지하고 현재 조건부터 다시 확인한다. |
| [F1417 에이전트](Nara-피처맵.html?feature=F1417) | `sessions.agents`, `scope`, `observation`, `unobserved`, `counts`, `items`, `nextCursor` | `agents?scope=active`와 `agents?scope=past`를 분리한다. 시작과 종료 시각, 대기, 실패 사유와 허용된 상세 대상만 표시한다. 실패 수는 접힌 페이지의 행 수로 계산하지 않는다. |

- 모든 조회와 변경은 현재 프로젝트의 `/api/sessions/:id` 아래로 한정한다. `session_schedules`와 `session_agents` 알림은 다시 읽으라는 뜻이다. 성공 응답으로 쓰지 않는다. 대화를 옮기면 이전 조회 결과와 펼침 상태가 새 대화에 보이면 안 된다.
- 쓰기마다 `requestId`와 `expectedRevision`을 보낸다. 같은 요청을 다시 보낼 때만 키를 재사용한다. `revision`은 크기를 비교하지 않는다. `409 schedule_revision_conflict`에서는 자동으로 덮어쓰지 않는다. 미리 본 시각이 지났으면 새 시각을 받은 뒤 확인한다.
- 시각은 서버가 계산한 값을 예약의 시간대로 표시한다. 다음 회차가 날짜를 넘기면 날짜를 붙인다. 부분 조회·관측 불가일 때 없는 값을 0으로 채우지 않는다.
- 에이전트는 서버의 `key`로 합치고 `parentKey`로 상하 관계를 표시한다. PM이 나눈 작업과 그 작업을 실행한 세션을 두 번 더하지 않는다. 종료된 항목을 늦은 진행 알림만으로 되살리지 않는다.

## 연결을 끝내기 전 확인

- 대화 A의 확인 전·취소 상태에서 실행이 없어야 한다. 확인을 두 번 전송해도 A에 예약 하나만 남아야 한다. B에는 보이면 안 된다.
- 편집 중 다른 기기의 변경, 응답 유실, 대화 이동과 복귀, 연결 복구를 재현한다. 기존 입력과 진행 중인 실행을 잃지 않아야 한다.
- 서버 중단과 겹친 회차, 대화 사용 중의 두 실행 방식, 권한 축소와 확대, 무인 승인, 보관과 복원, 활성 예약이 남은 대화 삭제를 각각 확인한다.
- 에이전트의 대기와 진행, 이전 실패, 페이지 이동, 중복 기록, 관측 불가를 확인한다. 실제 예약과 유료 모델 대신 격리된 시험 데이터를 쓴다.
- 시안은 `node docs/design/nara/check-feature-links.mjs focused threadActivity`로 확인한다. 실제 서버와 앱의 동작 검증은 별도로 기록한다.
