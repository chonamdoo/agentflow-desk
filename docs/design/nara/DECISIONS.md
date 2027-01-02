# 시안에 적용한 최신 결정

[시작점](START.md) · [요청 목록](REQUESTS.md) · [기능별 시안](Nara-피처맵.html)

**2027-01-01 소유자 결정**에 따라 다른 작업에서 고치는 설계 결정 기록(ADR)과 계약의 최신 내용을 먼저 적용한다. 이 표는 어디를 확인할지 알려 준다. 실제 규칙은 해당 원문에서 읽는다. 아래 커밋은 시안을 대조한 시점이다. 다음 세션에서는 최신 변경이 있는지 먼저 확인한다.

| 영역 | 대조한 원문과 버전 | 시안과 동작 확인 |
| --- | --- | --- |
| 화면 기준 | 공식 시안 `cd741a3c06`과 2027-01-02 단일 정본 통합 결정, [ADR-0008](../../adr/0008-design-system-ssot-and-shared-components.md) | [공식 시안](Nara-설정-비교.html)과 [부품](design-system.html)이 같은 코드와 값을 읽는다. README 4단 라이브 화면·3단 설정 밀도·`TurnJumpRail`·우측 스레드 1줄 통합(`대화 고정` 토글 제거 → 좌측 메뉴+핀 일원화)·봇 `답장: 모든 봇`(`+` 우측 `12px`)·다중 컨텍스트 인계 체인·A2UI/10종 뷰어 공통 프레임을 적용하고 전체 봇 멈춤(E-Stop) 및 사용자 프로젝트 자동 린트 UI를 제외한다. |
| PM, 두 종류의 팀, 승인, 실행·사용량 | main `da6736179f`의 [#4986](https://github.com/chonamdoo/agentflow-desk/pull/4986). ADR-0034, ADR-0041 §3·§7, 계약 §7.4·§18.4·§20.2·§30.1·§33·§33.3·§53.8·§54·§56, DESIGN §13 | [실행 판단과 근거](TEAM-WORK.md) · [계획](Nara-피처맵.html?feature=F1225) · [원문과 통계](Nara-피처맵.html?feature=F1246) · [팀 한도](Nara-피처맵.html?feature=F1250) |
| 도구 승인과 저장 | [#5061](https://github.com/chonamdoo/agentflow-desk/pull/5061) · [#5072](https://github.com/chonamdoo/agentflow-desk/pull/5072) · [계약 §26.7](https://github.com/chonamdoo/agentflow-desk/blob/3c593a7343/design/SPEC/CONTRACTS.md#L2236) | [대기 중일 때만 원문 확인](Nara-피처맵.html?feature=F1378) · [요청별 기한·입력 변경](Nara-피처맵.html?feature=F1379). 같은 번호라도 연결이 다르면 따로 처리한다. |
| 팀 종료와 비용 정산 | [#5068](https://github.com/chonamdoo/agentflow-desk/pull/5068)의 [§33.3](https://github.com/chonamdoo/agentflow-desk/blob/3c593a7343/design/SPEC/CONTRACTS.md#L3217), [§54.7](https://github.com/chonamdoo/agentflow-desk/blob/3c593a7343/design/SPEC/CONTRACTS.md#L5234), [§54.10](https://github.com/chonamdoo/agentflow-desk/blob/3c593a7343/design/SPEC/CONTRACTS.md#L5313) | [처음 받은 답](Nara-피처맵.html?feature=F1380)과 [다시 시작](Nara-피처맵.html?feature=F1381), [한 명만 멈추기](Nara-피처맵.html?feature=F1382), [끊긴 구간의 합계](Nara-피처맵.html?feature=F1383)를 나눈다. 종료 신호와 사용량의 출처를 확인한다. |
| 공통 기능 누락 | [#5080](https://github.com/chonamdoo/agentflow-desk/pull/5080) · [ADR-0013 §2.9](https://github.com/chonamdoo/agentflow-desk/blob/7ebe696fe4/docs/adr/0013-provider-adapter-interface-and-registry.md) | [등록된 제공자의 미지원 항목](https://github.com/chonamdoo/agentflow-desk/blob/7ebe696fe4/tools/provider-capability-gaps.txt)을 기능별로 대조한다. 지원 값과 실제 동작을 따로 검증한다. |
| 코어와 화면 | [#5065](https://github.com/chonamdoo/agentflow-desk/pull/5065) · [ADR-0045](https://github.com/chonamdoo/agentflow-desk/blob/3c593a7343/docs/adr/0045-core-workspace-in-one-repository.md) · [ADR-0008](https://github.com/chonamdoo/agentflow-desk/blob/3c593a7343/docs/adr/0008-design-system-ssot-and-shared-components.md) | 코어는 `core/`에 둔다. `af` 경계와 별도 작업 공간을 유지한다. 공통 모양과 동작은 토큰과 부품 한 곳에서 관리한다. |
| 재시작 | [#4986](https://github.com/chonamdoo/agentflow-desk/pull/4986)의 계약 §30.9·§50.1, [#4952](https://github.com/chonamdoo/agentflow-desk/issues/4952). 발송이 끝난 외부 요청도 답이 저장되지 않았으면 다시 보내지 않는다. 실행 중인 팀과 다시 시작을 기다리는 팀을 구분한다. | [재시작](RECOVERY.md) · [설정](Nara-피처맵.html?feature=F1261) · [봇·예약](Nara-피처맵.html?feature=F1264) · [외부 요청 제외](Nara-피처맵.html?feature=F1265) |
| 완료 검사와 직접 확인 | main `d34ed348d3`의 [#4985](https://github.com/chonamdoo/agentflow-desk/pull/4985). ADR-0038 §7, 계약 §51.5.1·§59, [#4958](https://github.com/chonamdoo/agentflow-desk/issues/4958) | [프로젝트 설정](Nara-피처맵.html?feature=F855) · [대화 결과](Nara-피처맵.html?feature=F856) · [자동 수정과 직접 확인](VERIFICATION.md). 검사 명령의 종료와 사람의 동작 확인을 두 줄로 분리한다. 출시 조건 [#4984](https://github.com/chonamdoo/agentflow-desk/issues/4984)이 남아 제품은 꺼져 있다. |
| 자기 개선 | main `37448a5d34`의 [#4969](https://github.com/chonamdoo/agentflow-desk/pull/4969)와 [#4957](https://github.com/chonamdoo/agentflow-desk/issues/4957) | [프로젝트 설정](Nara-피처맵.html?feature=F637)에서 고객 프로젝트용 린트 제안을 제거한다. 도구가 없으면 다시 모으기와 해결 안내를 구분한다. 저장된 기록과 이 저장소의 개발용 검사는 그대로 둔다. |
| 적용된 제품 변경 | main `8f1ec87ec9`, `1dc69d1f0a`, `be6c51e986`와 `97d2a0e3b2` | 리뷰어 모델 우선순위, Codex 팀 이벤트와 토큰 일부 수정, 옛 문서 정리를 반영한 시점이다. 팀원 한 줄이 구현됐다고 보드와 원격 조작까지 완료로 바꾸지 않는다. |
| 팀 실행과 지시 전달 | main `3d48bd9213`의 [#4982](https://github.com/chonamdoo/agentflow-desk/pull/4982), `ebd8f2bbb1`의 [#4981](https://github.com/chonamdoo/agentflow-desk/pull/4981) | 작업 중단과 재개가 겹치는 순서를 구분한다. 서버 안내를 사용자의 새 지시로 세지 않는다. |
| 스킬·개선 | main `d67d7be99b`의 [#4976](https://github.com/chonamdoo/agentflow-desk/pull/4976), ADR-0043과 배포 목록 | [점검과 승인](PROJECT-IMPROVEMENT.md) · 사용자가 부른 봇의 점검과 설정에서 보는 제안 검토를 구분한다. |
| 작업자 스킬 | main `3c593a7343` · [계약 §7.6](../../../design/SPEC/CONTRACTS.md)과 [#4794](https://github.com/chonamdoo/agentflow-desk/issues/4794) | [선택·전달·실제 읽기](SKILLS.md)를 분리한다. 아직 예약 이름은 제외한다. 사용자가 직접 출처를 바꾸는 사례는 후속 설계로만 둔다. |
| 두 피처맵 | main `81cef7bd8b`의 [#4977](https://github.com/chonamdoo/agentflow-desk/pull/4977) | 공식 [13.38](Nara-피처맵.html?feature=F1141)의 제품 동작 20행에 같은 항목을 합쳤다. 나머지는 [13.47](Nara-피처맵.html?feature=F1294)에 분리했다. |
| 문서 정리와 검토 | main의 [지침](../../../AGENTS.md) 9번, [검토 규칙](../../../REVIEW.md), 계약 §26.10 | 사라진 작업 기록 대신 남은 원문을 찾는다. 개인 비서의 캐치테이블 제외를 유지한다. 검토 운영 방식은 main에서 갱신한다. |

## 다음 세션의 확인 순서

1. 먼저 작업 중인 브랜치와 main의 최근 변경에서 대상 절을 확인한다. 이미 병합된 항목은 main에서 확인한다. 작업 중인 문구가 있다면 확정과 논의 중을 구분한다. 작업자가 맡은 ADR·계약·모델·스킬을 여기서 덮어쓰지 않는다.
2. [제품 피처맵](../../qa/desk-feature-map.md)에서 화면 이름과 동작, 식별자를 묶어서 찾는다. 줄 번호는 탐색용이다. 다른 변경에서 행을 넣으면 번호가 움직인다. 같은 기능의 다른 플랫폼과 권한도 확인한다.
3. [시안 피처맵](Nara-피처맵.html)의 대상, 실제 열리는 화면과 상태, 그 화면의 피처맵 단추를 양방향으로 대조한다. 예전 링크로 열어도 같은 부품을 써야 한다. 과거 시안 번호와 제품 문서 줄 번호가 같다고 가정하지 않는다.
4. 요구·결정·시안·제품의 상태를 각각 기록한다. 확인한 파일과 시점, 열지 못한 환경을 함께 남긴다. 실제 실패 기록을 뒤의 정적 검사나 링크 연결 결과로 덮어쓰지 않는다.
5. 다음 설계 변경은 공통 부품과 상태 목록부터 고친다. 그다음 시안 구성을 바꾸고 피처맵·요청 목록·판정 근거를 같이 갱신한다. 같은 파일에 온 다른 변경은 행 단위로 합친다.
