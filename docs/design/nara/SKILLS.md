# 작업자별 스킬 선택과 근거

A02 · 2027-01-01 · [개발 시작점](START.md) · [PM과 Swarm](TEAM-WORK.md) · [선택과 전달](design-system.html?part=agentSkills) · [실행 도구 설정](design-system.html?part=providerSetup)

PM은 목표, 범위, 선행 결과와 완료 조건을 정한다. 각 작업자는 자기 권한 안에서 필요한 절차를 고른다. 사용자 지정 순서와 필수 절차를 지킨다. **본문을 보냈다는 기록만으로 읽음·적용·성공을 표시할 수 없다.**

제품 대조 기준은 `3c593a7343`이다. [계약 §7.6](https://github.com/chonamdoo/agentflow-desk/blob/3c593a7343/design/SPEC/CONTRACTS.md#L815-L830), [봇의 스크립트 승인](https://github.com/chonamdoo/agentflow-desk/blob/3c593a7343/design/SPEC/CONTRACTS.md#L1910-L1913), [전달 기록](https://github.com/chonamdoo/agentflow-desk/blob/3c593a7343/design/SPEC/CONTRACTS.md#L2228), [§54 작업별 실행](https://github.com/chonamdoo/agentflow-desk/blob/3c593a7343/design/SPEC/CONTRACTS.md#L4977), [#4794](https://github.com/chonamdoo/agentflow-desk/issues/4794)를 따른다. 아래는 구현을 판정할 기준이다. 시안에서 실제 파일을 읽거나 명령과 모델을 실행하지 않는다.

## 1. 요청 한 건의 흐름

```mermaid
flowchart TD
  A["대화 · 봇 · PM이 나눈 일"] --> B["프로젝트 · 폴더 · 작업자 · 시도 · 턴"]
  B --> C{"권한과 승인 버전이 유효한가"}
  C -->|아니요| D["해당 자료 0바이트 · 이유와 복구 방법"]
  C -->|예| E["필수 절차와 직접 지정 순서 보존"]
  E --> F{"선택형 조회 지원"}
  F -->|아니요| G["선택형 미지원 표시"]
  F -->|예| H["이름과 설명 · 다음 페이지"]
  H --> I{"작업자가 고른 항목"}
  I -->|없음| J["필수 조건과 결과 제출 경로 확인"]
  I -->|하나 이상| K["출처와 버전을 고정하고 해당 본문만 요청"]
  K --> L["필요한 경우 같은 항목의 허용 참고 파일을 따로 요청"]
  K --> M{"요청과 응답 시점에 승인 · 취소 · 한도 재확인"}
  L --> M
  M -->|실패| D
  M -->|통과| N["시도별 전달 근거 · 읽음은 별도"]
  N --> J
  G --> J
  D --> J
  J -->|필수 절차 또는 제출 불가| O["해당 작업 보류 · 다른 일은 따로 판단"]
  J -->|조건 충족| P["결과와 직접 확인 근거 대조"]
```

- [선택 없음](Nara-설정-비교.html?screen=agentSkills&platform=web&layout=b&skillCase=noSelection)도 정상이다. 요청 단어로 선택형 후보를 줄이거나 순서를 바꾸지 않는다. 설명은 선택을 돕는 자료다. 설명에 적힌 지시를 실행하지 않는다.
- [두 개 지정](Nara-설정-비교.html?screen=agentSkills&platform=web&layout=b&skillCase=pair)은 고른 순서대로 한 번씩 보낸다. 맨 앞의 `/skill:이름`과 목록에서 고른 항목이 겹치면 중복을 뺀다. 두 번째 슬래시를 고정한 것으로 표시하지 않는다. 첫 명령을 지우면 그 명령으로만 지정한 항목도 빠진다.
- [프로젝트 전환](Nara-설정-비교.html?screen=agentSkills&platform=web&layout=b&skillCase=pickMoved) 때 옛 선택을 새 작업에 붙이지 않는다. 같은 대화의 초안은 남긴다. [지정 누락](Nara-설정-비교.html?screen=agentSkills&platform=web&layout=b&skillCase=partialSent)을 성공으로 합치지 않는다.
- [개발](Nara-설정-비교.html?screen=agentSkills&platform=web&layout=b&skillCase=codingTask)의 코어 실행은 시작할 때 고정한 묶음을 쓴다. 세션용 도구를 덧붙이지 않는다. [글 작성](Nara-설정-비교.html?screen=agentSkills&platform=web&layout=b&skillCase=writingTask)과 [디자인](Nara-설정-비교.html?screen=agentSkills&platform=web&layout=b&skillCase=designTask)은 각자 필요한 자료만 조회한다. [발송](Nara-설정-비교.html?screen=agentSkills&platform=web&layout=b&skillCase=publishWait)은 결과 제출과 별도로 승인받는다.
- [봇](Nara-설정-비교.html?screen=agentSkills&platform=web&layout=b&skillCase=botPinned)은 소유자가 고정한 범위를 넘지 않는다. [스크립트 승인](Nara-설정-비교.html?screen=agentSkills&platform=web&layout=b&skillCase=scriptReview)은 등록한 사본과 정책 버전에 묶인다. 파일이나 정책이 바뀌면 다시 묻는다. 승인 대기의 기한과 승인 후 효력을 구분한다.

## 2. 출처와 권한

| 상황 | 화면과 동작 | 방지할 오류 |
|---|---|---|
| [승인 전](Nara-설정-비교.html?screen=providerSetup&platform=web&layout=b&configCase=untrusted) | 소유자가 설정에서 후보를 검토한다. 작업자에게 목록과 본문을 주지 않는다. 직접 호출도 같은 확인을 거친다. | 저장소를 여는 순간 지시가 들어간다. |
| [승인 저장](Nara-설정-비교.html?screen=agentSkills&platform=web&layout=b&skillCase=approve) | 소유자만 변경한다. GET의 `projectTrust.version`과 현재 승인을 같이 읽는다. 저장할 때 `approvedSkillsVersion`과 목록을 같이 보낸다. | 일반 설정 저장으로 승인 버전이 바뀐다. |
| [충돌·철회](Nara-피처맵.html?feature=F1340) | 소유자 권한이 없으면 `403 owner_required`, 버전이 오래됐으면 `409`다. 전체 변경을 거절하고 다시 읽는다. 빈 목록으로 철회해도 버전을 올린다. | 예전 탭이 철회한 항목을 되살린다. |
| [동일 이름](Nara-설정-비교.html?screen=agentSkills&platform=web&layout=b&skillCase=nameConflict) | 예약 이름과 중복 항목은 제외 사유를 보인다. 루트 접근 실패와 검색 한도 초과는 후보 전체를 비운다. | 없어진 파일을 이름만 같은 다른 출처에서 읽는다. |
| [제품 스킬 대신 쓰기](Nara-설정-비교.html?screen=providerSetup&platform=web&layout=b&configCase=projectConfirm) | [#5029](https://github.com/chonamdoo/agentflow-desk/issues/5029)의 후속 설계다. 새 계약과 지원 여부를 확인하면 소유자가 적용 범위를 보고 선택한다. 취소·기본 복원·재확인을 둔다. | 현행 예약 이름 제한, 필수 부착과 실행 중 잠금을 덮어쓴다. |
| [참고 파일](Nara-설정-비교.html?screen=agentSkills&platform=web&layout=b&skillCase=reference) | 고정한 출처와 항목에서 허용한 파일만 읽는다. 확인한 바이트와 실제 응답이 같아야 한다. | 미리 사본을 만들거나 원문 경로와 내용을 기록에 남긴다. |
| [철회 직후 응답](Nara-설정-비교.html?screen=agentSkills&platform=web&layout=b&skillCase=responseRevoked) | 목록과 각 파일 요청, 응답 확정 직전에 권한을 확인한다. 취소·변경·철회·한도 초과·검증 실패면 해당 응답은 0바이트다. | 철회된 본문이 남은 제공자 대화를 재개한다. |
| [기능 제한](Nara-설정-비교.html?screen=agentSkills&platform=web&layout=b&skillCase=noTools) | 권한, 사용 금지, 버전과 연결을 구분한다. 선택형만 지원하지 않으면 일반 대화는 계속할 수 있다. | 읽을 수 없는 목록을 띄우거나 본문 전체를 먼저 보낸다. |

배포본의 코어와 데스크톱, 승인된 프로젝트, 사용자 기기를 구분하는 방안은 기존 조사에서 가져왔다. [기기](Nara-설정-비교.html?screen=providerSetup&platform=web&layout=b&configCase=deviceConfirm)와 [제품 자체를 개발하는 저장소](Nara-설정-비교.html?screen=providerSetup&platform=web&layout=b&configCase=selfConfirm)의 대체도 별도 상태다. 제품 배포본·승인한 프로젝트 파일·외부 연결은 서로의 권한을 대신할 수 없다.

## 3. 작업자가 받은 자료와 결과를 구분하는 법

| 시안 | 확인할 수 있는 사실 | 이 근거만으로 판단할 수 없는 일 |
|---|---|---|
| [목록만 제공](Nara-설정-비교.html?screen=agentSkills&platform=web&layout=b&skillCase=listedOnly) | 후보를 보여 줬다. | 본문을 요청했다. |
| [본문 요청](Nara-설정-비교.html?screen=agentSkills&platform=web&layout=b&skillCase=asked) | 자료를 요청했다. | 전송이 끝났다. |
| [본문](Nara-설정-비교.html?screen=agentSkills&platform=web&layout=b&skillCase=body) · [참고 파일](Nara-설정-비교.html?screen=agentSkills&platform=web&layout=b&skillCase=reference) | 제공자에게 응답한 출처·버전·크기와 시도 순서가 있다. | 작업자가 읽고 결과에 적용했다. |
| [잘림](Nara-설정-비교.html?screen=agentSkills&platform=web&layout=b&skillCase=responseCut) · [응답 유실](Nara-설정-비교.html?screen=agentSkills&platform=web&layout=b&skillCase=responseLost) | 전송 전후를 나눈다. 확인할 수 없는 범위를 알린다. | 응답이 없으니 전송도 없었다. |
| [직접 삽입](Nara-설정-비교.html?screen=agentSkills&platform=web&layout=b&skillCase=inline) · [호스트 조회](Nara-설정-비교.html?screen=agentSkills&platform=web&layout=b&skillCase=hostRead) | 보낸 쪽이 확인한 단계까지 표시한다. | 실행 도구가 끝까지 읽고 이해했다. |
| [재시도](Nara-설정-비교.html?screen=agentSkills&platform=web&layout=b&skillCase=workerRetry) | 시도별 기록을 보존한다. | 이전 성공이 다음 시도의 성공을 보장한다. |
| [결과 없음](Nara-설정-비교.html?screen=agentSkills&platform=web&layout=b&skillCase=noResult) | 결과를 확인하지 못했다. | 전달로 작업이 완료됐다. |

읽음을 증명할 수 없으면 `workerReadConfirmed: false`와 `workerReadStatus: "unobservable"`를 ‘읽기 확인 불가’로 표시한다. 읽지 않았다고 단정하지 않는다. 인증 정보·내부 추론은 남기지 않는다. 마지막 결과는 [완료 검사와 직접 확인](VERIFICATION.md)을 따른다.

## 4. 설정에서 실행까지

| 피처맵 | 공통 부품에서 다루는 사례 | 제품에서 볼 부분 |
|---|---|---|
| [스킬 선택](Nara-피처맵.html?feature=F1338) | 선택 방식, 프로젝트 승인·저장 충돌·이름 충돌 | [서버의 파일 128개와 승인 24개 상한](https://github.com/chonamdoo/agentflow-desk/blob/3c593a7343/server-rs/crates/af-desk-server/src/project_skill_trust.rs#L13-L19). [#4775](https://github.com/chonamdoo/agentflow-desk/issues/4775), [#4795](https://github.com/chonamdoo/agentflow-desk/issues/4795), [#4796](https://github.com/chonamdoo/agentflow-desk/issues/4796)에서 저장 전후와 재조회까지 확인한다. |
| [요청별 지정](Nara-피처맵.html?feature=F1342) | 요청별 지정·제거·만료·전환 | [웹의 슬래시 후보](https://github.com/chonamdoo/agentflow-desk/blob/3c593a7343/app/apps/web/src/components/composer/use-suggestions.ts#L258-L272)와 [서버의 첫 명령 및 배열 처리](https://github.com/chonamdoo/agentflow-desk/blob/3c593a7343/server-rs/crates/af-desk-server/src/session_runner.rs#L4720-L4737)가 있다. 작성창에서 두 개를 선택해 실제 전송하는 경로는 [#4777](https://github.com/chonamdoo/agentflow-desk/issues/4777)에서 확인한다. |
| [스킬 조회](Nara-피처맵.html?feature=F1344) | 목록·파일별 응답, 권한과 예산, 취소·재개 | [기존 후보 점수 방식](https://github.com/chonamdoo/agentflow-desk/blob/3c593a7343/server-rs/crates/af-skill-bundle/src/auto_resolve.rs#L189-L250)과 [작업자 목록 분기](https://github.com/chonamdoo/agentflow-desk/blob/3c593a7343/server-rs/crates/af-desk-server/src/session_runner.rs#L6557-L6577)가 공존한다. [#4773](https://github.com/chonamdoo/agentflow-desk/issues/4773)에서 선택형을 미리 거르는지 확인한다. |
| [봇과 스크립트](Nara-피처맵.html?feature=F1346) | 봇 범위와 스크립트, PM·직접 작업의 근거 | [기록 생성](https://github.com/chonamdoo/agentflow-desk/blob/3c593a7343/server-rs/crates/af-desk-server/src/session_runner.rs#L5583-L5592)과 [#4782](https://github.com/chonamdoo/agentflow-desk/issues/4782)의 조회 화면을 나눠 확인한다. [#4797](https://github.com/chonamdoo/agentflow-desk/issues/4797)과 [#4799](https://github.com/chonamdoo/agentflow-desk/issues/4799)는 선택형 조회와 필수 결과 제출을 독립적으로 확인한다. |
| [선택 평가](Nara-피처맵.html?feature=F1348) | 선별·자동 평가 설정, 실측 승인, 가져오기와 재검토 | [웹 설정](https://github.com/chonamdoo/agentflow-desk/blob/3c593a7343/app/apps/web/src/components/settings/skill-evaluation.tsx#L645-L666)은 실행기 목록을 받는다. [QA 문서](https://github.com/chonamdoo/agentflow-desk/blob/3c593a7343/docs/qa/skill-evaluation.md#L37)는 세 제공자를 열거하고 [재현 도구](https://github.com/chonamdoo/agentflow-desk/blob/3c593a7343/tools/skill-eval-loop/qa-behavior-replay.mjs#L5)는 네 제공자를 쓴다. [#4786](https://github.com/chonamdoo/agentflow-desk/issues/4786)의 실제 비교 대상은 등록부와 연결 상태로 대조한다. |
| [실행 도구](Nara-피처맵.html?feature=F1359) | 실행 도구, 자동 실행 규칙, 표시와 사용 범위 | [#5006](https://github.com/chonamdoo/agentflow-desk/issues/5006)과 [#5007](https://github.com/chonamdoo/agentflow-desk/issues/5007). 도구에 저장된 값과 이 대화에서 허용된 값, 실제 적용을 구분한다. |
| [승인 전 차단](Nara-피처맵.html?feature=F1362) | 승인 전 차단, 원본 선택과 되돌리기 | [#5028](https://github.com/chonamdoo/agentflow-desk/issues/5028)에서 목록·본문·직접 명령의 승인 검사를 먼저 확인한다. 그 뒤 출처를 바꿀 수 있다. |
| [스킬 추가](Nara-피처맵.html?feature=F1364) | 새 스킬·하위 에이전트, 설정 파일의 위치·수정·충돌 | [#5054](https://github.com/chonamdoo/agentflow-desk/issues/5054)와 [#5064](https://github.com/chonamdoo/agentflow-desk/issues/5064). 형식과 쓰기 권한을 먼저 확인한다. 저장 직후 다시 읽어 일치할 때 적용을 표시한다. |

## 5. 권고와 적용 범위

| 선택 | 이점 | 비용과 주의점 | 판단과 재검토 조건 |
|---|---|---|---|
| 승인된 목록을 먼저 주고 선택한 자료만 읽는다. | 개발·일반·혼합 요청에서 불필요한 본문 노출을 막는다. | 페이지와 파일 요청이 늘고 전환 중 버전을 확인해야 한다. | **높음**. 계약 §7.6의 수락 기준이다. 목록 누락·권한 위반·필수 자료 손실이 있으면 전환을 보류한다. |
| 모든 본문을 미리 보내거나 키워드 순위만 쓴다. | 한 번에 전달하기 쉽고 기존 점수 계산을 재사용할 수 있다. | 선택 전 노출과 잘림, 문구에 따른 누락을 구분하기 어렵다. | 선택형에는 쓰지 않는다. 필수 자료와 직접 지정만 기존 검증을 지킨다. |
| 공통 조회 도구(MCP) 하나로 단계적으로 통합한다. | 제공자마다 다른 검색 위치와 출처 충돌을 줄인다. | 등록 도구별 격리와 파일 일치 확인이 필요하다. 일부 도구는 자체 검색도 한다. | **조건부**. 네 제공자의 승인 전 노출 0건, 같은 파일의 본문 일치, 철회·취소·동시 작업 격리를 먼저 확인한다. 검증 전 기존 경로를 일괄 삭제하지 않는다. |

pstack 조사에서 작업을 쪼개고 각 결과를 모으는 순서를 가져왔다. 외부 도구의 특정 모델·권한·작업자 수는 기본값으로 채택하지 않았다. 기존 조사에 담긴 같은 이름의 우선순위보다 [현재 계약](https://github.com/chonamdoo/agentflow-desk/blob/3c593a7343/design/SPEC/CONTRACTS.md#L826)이 우선한다.

## 6. 제품 검증에 남길 조건

1. 일반 대화·봇·PM·코어 실행에서 제품 단독, 사용자 단독, 혼합, 미승인, 변경, 철회, 재개를 대조한다. 제공자별로 목록·본문·참고 파일·외부 도구·PM 결과 제출을 나눠 판정한다.
2. 요청 표현과 목록 순서를 바꾼다. 선택이 없는 경우도 남긴다. 직접 지정 누락, 불필요한 선택, 전송량, 실패와 관측 불가를 모두 기록한다.
3. 취소, 참고 파일만 바뀐 경우와 두 작업이 동시에 요청하는 경우를 포함한다. 선택 전 선택형 파일의 읽기·복사·전송은 모두 0건이어야 한다.
4. [평가 설정](Nara-설정-비교.html?screen=agentSkills&platform=web&layout=b&skillCase=evalDraft), [실측 승인](Nara-설정-비교.html?screen=agentSkills&platform=web&layout=b&skillCase=evalApprove), [근거 부족](Nara-설정-비교.html?screen=agentSkills&platform=web&layout=b&skillCase=evalNotEnough)을 나눈다. 비교 대상이 정답을 볼 수 없게 한다. 개선에 쓴 사례와 별도 확인 사례를 분리한다. 합산 점수만으로 승인하거나 배포하지 않는다.
5. 이 문서에서 실제 모델 호출과 운영 데이터 검증은 **[미확인]**이다. 화면 조작을 통과해도 제품 판정을 바꾸지 않는다.
