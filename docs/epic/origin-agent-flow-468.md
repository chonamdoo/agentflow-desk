# 원본 에픽: [에픽] 에이전트 주도 병렬 작업과 결정론적 실행: 작업 공간·상태 지속성·메모리·하네스 개선

출처: https://github.com/chonamdoo/agent-flow/issues/468 (작성 2026-10-26T15:19:42Z). 이 사본은 v2 저장소로 옮길 때 고정한 것이며, 교차 참조는 `chonamdoo/agent-flow#N`으로 바꿨다.

---

## 목적과 현재 상태

Agent Flow를 명시적으로 호출하면 **에이전트가 작업에 맞는 워크플로우·분해·병렬 여부를 판단하고, 결정론적 제어기가 실행 상태와 완료 조건을 관리하는 구조**를 설계한다. 여러 독립 작업과 한 작업 안의 하위 작업을 모두 지원하고, 작업 공간·실행기·메모리·하네스 개선을 교체 가능한 경계로 나눈다.

- 이 에픽은 지금까지의 구조 조사와 향후 검증 계획을 모은다. 구현 완료나 기술 도입 확정을 뜻하지 않는다.
- **현재 사용자 지시: 버그 수정은 보류하고 구조 조사 내용을 별도 에픽으로 기록한다.** chonamdoo/agent-flow#467 수정, 설치본 변경, 정책 삭제, 릴리스는 이 이슈를 작성하면서 수행하지 않는다.
- 조사 기준: 2026-10-26, 등록일: 2026-10-27 KST.
- Agent Flow 기준 커밋: [b421c977](https://github.com/chonamdoo/agent-flow/tree/b421c9771eabb24482b78865cba163c17a382318). 공개 main도 같은 커밋임을 확인했다.
- 외부 프로젝트의 문서·코드를 비교했다. 모든 프로젝트의 native 실행, 장애 주입, 성능 측정을 수행한 것은 아니다. GitHub 스타는 관심도 지표이며 실제 사용량·기능 완성도의 증거로 취급하지 않는다.
- Claude CLI와 Codex CLI의 독립 적대적 리뷰는 **미완료**다. Claude는 인증 전이고, Codex는 실제 요청에서 인증 갱신 오류로 종료됐다. 설치 또는 로그인 상태 표시만으로 리뷰 실행 성공을 주장하지 않는다.

## 1. 확정 요구사항과 미결정 사항

### 요구사항

1. **명시적 호출:** 일반 채팅·설치·프로젝트 열기만으로 workflow를 시작하지 않는다.
2. **에이전트 판단:** 작업 목적에 맞는 기존 workflow를 선택하고, 필요하면 작업을 분해한다. 병렬 여부를 단순한 작업 크기 규칙으로 대체하지 않는다.
3. **결정론적 실행:** 제어기가 계획 유효성, 의존성, 합류, 전이, 완료 증거, 재시도·취소·재개를 관리한다.
4. **두 종류의 동시성:** 서로 독립인 사용자 요청 A/B와, 한 요청의 하위 작업 A1/A2를 구분한다.
5. **작업자별 공간:** 구현 작업자는 배정된 공간에서 실행한다. 메인과 다른 작업의 파일·상태를 오염시키지 않아야 한다.
6. **실행기 교체:** Claude·Codex 외의 CLI/원격 에이전트도 연결할 수 있어야 한다. 다중 LLM API 지원과 다중 CLI 하네스 지원은 다르다.
7. **영속성과 기억:** 실행 상태, 작업 산출물, 프로젝트 장기 지식, 하네스 개선 이력을 구분해 보존한다.
8. **복구 UX:** 사용자에게 반복해서 세션 연결·작업 경로 복구를 시키지 않는다. 사용자에게 필요한 판단과 시스템이 복구할 수 있는 문제를 구분한다.

### 검증 후 결정할 후보

- Temporal을 외부 제어기로 도입할지, 현재 runner의 내구성을 확장할지.
- LangGraph를 에이전트 내부 추론 그래프에 사용할 필요가 있는지.
- 새 병렬 실행의 기본 공간을 clone으로 할지, 현재 worktree를 유지할지.
- OS 격리를 어떤 배치에서 필수로 할지: 로컬 프로세스 / 컨테이너 / 원격 VM.
- 메모리를 코어에 직접 넣을지, 별도 유한 분석·검토 도구로 먼저 검증할지.
- 아래 주석 검사 정책 변경은 #467의 실행 결과 버그와 별도로 판단한다.

## 2. 현재 Agent Flow가 이미 하는 일과 부족한 부분

| 영역 | 현재 확인한 동작 | 추가 설계가 필요한 부분 |
|---|---|---|
| 진입·선택 | [agent-flow skill](https://github.com/chonamdoo/agent-flow/blob/b421c9771eabb24482b78865cba163c17a382318/skills/agent-flow/SKILL.md)이 호스트 에이전트에 목적별 기존 workflow 선택을 지시한다. CLI 기본값과 LLM 선택은 별개다. | 선택 근거·완료 범위·plan revision의 구조화, 활성 run을 발견했을 때 새 독립 작업과 재개를 구별하는 UX |
| 상태 전이 | [runner](https://github.com/chonamdoo/agent-flow/blob/b421c9771eabb24482b78865cba163c17a382318/src/agent_flow/runner.py)의 전이 계획·lease·stale 검사·journal·복구, workflow pin/digest가 있다. | 이 기능을 평가하지 않고 새 엔진으로 중복 구현하지 않기. 부모/자식 DAG와 외부 작업자 생명주기는 별도 계약 필요 |
| 호스트 어댑터 | [Adapter](https://github.com/chonamdoo/agent-flow/blob/b421c9771eabb24482b78865cba163c17a382318/src/agent_flow/adapters/base.py)는 주로 프롬프트를 내보내거나 산출물을 작성한다. | 범용 구현 작업자의 start/poll/resume/cancel/collect 계약 |
| 병렬 리뷰 | [multi_review](https://github.com/chonamdoo/agent-flow/blob/b421c9771eabb24482b78865cba163c17a382318/src/agent_flow/multi_review.py)는 실제 Claude/Codex reviewer subprocess를 실행한다. OMP는 controller다. | 읽기 전용 reviewer 병렬화와, 파일을 수정하는 구현 작업자 병렬화를 구분 |
| 작업 공간·세션 | [host_write_boundary](https://github.com/chonamdoo/agent-flow/blob/b421c9771eabb24482b78865cba163c17a382318/src/agent_flow/core/host_write_boundary.py)는 한 세션의 활성 checkout/run binding을 검증하고 다른 run으로의 재연결을 거부한다. | 부모/자식 세션 식별·연결 확인·작업 할당·종료를 하나의 실행 계약으로 묶기 |
| 실제 오류 | 병렬 요청에서 unbound session이 보호된 worktree를 참조해 차단된 사용자 보고가 있다. | 당시 payload와 세션 로그 없이 연결 누락·훅 실패·다른 작업 접근 중 원인을 확정하지 않기 |

현재 [AGENTS.md](https://github.com/chonamdoo/agent-flow/blob/b421c9771eabb24482b78865cba163c17a382318/AGENTS.md)는 Python runner를 라우팅 권위로 둔다. 새 구조를 채택한다면 이 계약의 변경·이전 경계를 명시해야 한다. shell 명령을 더 많이 추측하는 차단 목록이나 lifecycle 예외를 늘려 병렬 작업을 구현하지 않는다.

## 3. pstack에서 가져올 개념

사용자가 제공한 pstack 문서 해석을 기준으로 한 요구 출발점이다. 아래는 이 에픽에서 독립 재현한 기능 목록이 아니다.

- 에이전트가 작업 성격에 따라 병렬 분해 여부를 판단한다.
- cloud subagent는 각자 VM·브랜치를 받아 로컬 worktree가 생기지 않을 수 있다.
- Claude Code 하네스에서는 cloud 실행을 worktree 격리로 대응시키는 경로가 있다.
- worktree 위치를 고정 문자열로 가정하지 않고 실제 등록 정보에서 찾는다.
- pinned/background 작업이 계속 공간을 사용할 수 있으므로 최근 대화 기록 등을 확인하고 정리한다.

사용자가 제시한 근거 위치: `02-poteto-mode.md:107`(cloud subagent 우선), `docs/harness/claude-code.md:23`(cloud → worktree 대응), `worktree-cleanup.md:3`(고정되지 않은 경로), `worktree-cleanup.md:5`(pinned/background 작업과 최근 4일 사용의 `verify-recent-chat` 분류). 원본 저장소 URL을 이 대화에서 확인하지 못했으므로 다른 프로젝트의 URL을 추정해 붙이지 않는다.

핵심은 **작업자별 실행 공간과 수명 관리**다. 클라우드 실행, git worktree, 폴더 복제는 서로 다른 구현 선택이다. 정리 스크립트는 작업 분해나 공간 생성 정책을 대신하지 않는다. 새 구조에서는 transcript의 최근 사용 흔적 외에도 살아 있는 worker·lease·산출물 보존 상태를 정리 판단에 반영해야 한다.

## 4. 외부 프로젝트 조사: 어떤 부분을 가져올 수 있는가

아래 링크는 해당 프로젝트의 원문이다. 외부 main 문서는 이후 바뀔 수 있다. 실제 도입 시 revision·라이선스·기본값을 다시 고정한다.

### 제어·상태·메모리·개선

| 프로젝트 / 근거 | 참고할 점 | 확인해야 할 한계 |
|---|---|---|
| [Temporal ice-cream-fleet-demo](https://github.com/temporal-community/ice-cream-fleet-demo/blob/main/HOW_IT_WORKS.md) | agent reasoning과 durable orchestration의 경계. ADK pipeline은 workflow 안에서 실행되고 model/tool 호출은 각각 Activity로 계측. Temporal history와 SQLite UI projection 구분 | 정적인 팀 구성 데모이며 동적 코딩 작업 분해 구현으로 볼 수 없음. CLI 전체를 Activity로 감싸는 것과 복구 단위가 다름 |
| [Temporal + LangGraph 예제](https://github.com/temporal-community/temporal-ai-hitl-adk-langgraph/blob/main/agent_fleet/langgraph_agents.py) | 병렬 분기, Dispatch 합류, tool/model Activity, HITL 재개 | InMemorySaver 자체를 crash durability의 근거로 삼지 않기. 외부 Temporal 통합이 핵심 |
| [Deep Agents](https://github.com/langchain-ai/deepagents), [async-deep-agents](https://github.com/langchain-ai/async-deep-agents) | 계획·서브에이전트·LangGraph 상태, 비동기 작업자의 독립 thread와 조회/취소 | 대화 context 분리와 파일 격리는 다름. 기본 state backend와 장기 store 구분, 동기/비동기 서브에이전트 수명 차이 확인 |
| [Agno](https://github.com/agno-agi/agno), [Team API](https://docs.agno.com/reference/teams/team) | leader task mode, 의존성과 병렬 실행, 명시적 workflows, memory/DB | checkpoint 옵션별 지원 범위와 저장 단위가 다름. session_id만 주는 예제는 디스크 복구의 증거가 아님. 병렬 shared state를 원자적 DB transaction으로 가정하지 않기 |
| [Mastra durable agents](https://github.com/mastra-ai/mastra/blob/main/docs/src/content/en/docs/harness/durable-agents.mdx) | TS workflow·suspend/resume·agent memory와 durable wrapper | 영속 storage/cache 및 recovery 설정이 필요. child delegation 전체가 재실행 단위일 수 있음. 예전 network API 안내를 현재 권장 API로 오인하지 않기 |
| [Hermes Agent](https://github.com/NousResearch/hermes-agent) | 위임·background workers·세션/장기 메모리·경험 기반 skills, 다양한 실행 backend | 정형 workflow 제어기와의 결합은 별도. terminal/session 분리만으로 파일 격리 보장 불가 |
| [Prime Agent](https://github.com/PrimeIntellect-ai/prime-agent) | 프로그래밍 가능한 spawn·병렬 작업, persistent REPL/daemon, refine 기반 개선 | terminal detach 생존과 전체 프로세스 crash 복구를 구분. 명시적 상태 제어와 결합 검증 필요 |
| [Hive](https://github.com/aden-hive/hive/blob/main/docs/architecture/README.md) | queen이 작업을 판단·분배하고 worker/SQLite tracker/메모리를 운영 | 명시적 graph/edge 엔진과 다른 구조. worker state가 있다는 설명만으로 모든 재시도·복구 보장을 단정하지 않기 |
| [Harness²](https://github.com/google-research/harness2), [개선 library](https://github.com/google-research/harness2/blob/main/harness2/core/library.py) | Propose–Probe–Compose, 증거 기반 lesson, 채택된 harness tree의 지속적 축적 | parallel mode는 **후보 하네스 평가 병렬화**다. 사용자 코딩 작업 DAG 자동 분해와 다름. 즉석 자기수정·정답 정보 유출과 구분 |
| [Letta](https://github.com/letta-ai/letta), [Letta Code](https://github.com/letta-ai/letta-code) | 메모리 중심 장기 세션·지식/스킬 수명 관리 | 메모리 엔진이 작업 공간 격리·실행 DAG를 자동 해결하지 않음. 기본 hosted/local 경계 확인 |
| [CrewAI](https://github.com/crewAIInc/crewAI), [Microsoft Agent Framework](https://github.com/microsoft/agent-framework) | 팀 위임, workflow/flow, checkpoint와 HITL의 추가 비교 후보 | 세부 crash/retry 단위와 임의 CLI 작업자 호환성은 이번 조사에서 충분히 검증하지 못함 |

사용자가 강조한 [하네스 엔지니어링 글](https://escape-engineering.tistory.com/entry/모델-업그레이드-없이-성능을-끌어올리는-구글의-하네스-엔지니어링-완벽-가이드)은 상태 지속성·메모리·센서·관측·개선 루프의 요구사항을 정리하는 참고로 사용한다. 글의 수치·일반론과 Google Harness²의 공식 코드/실험 결과는 구분한다.

### 코딩 병렬 실행·작업 공간

| 프로젝트 | 조사에서 확인한 형태 | 도입 시 주의점 |
|---|---|---|
| [Agent Orchestrator](https://github.com/OrchestratorInc/agent-orchestrator) | 조율 agent와 여러 CLI 작업자, 프로젝트 worker worktree | adapter 수가 곧 동일한 resume/cancel 보장을 뜻하지 않음 |
| [Gas Town](https://github.com/gastownhall/gastown) | Mayor·polecat worktree·crew clone·상태 저장·merge queue | 역할·저장소 구조와 운영 복잡성을 함께 검토 |
| [Paradev](https://github.com/ParadevAI/Paradev) | 작업 공간과 CLI orchestration skill, coordinator의 DAG/state 관리 | Elastic License 2.0 계열 source-available. MIT/Apache OSS와 구분 |
| [oh-my-claudecode](https://github.com/Yeachan-Heo/oh-my-claudecode) / [oh-my-codex](https://github.com/Yeachan-Heo/oh-my-codex) | team/worker 병렬. 조사 시점 Claude 쪽 worktree opt-in, Codex 쪽 worker 전용 worktree 기본 동작 | 두 제품과 버전의 기본값을 섞지 않기. 상태가 worktree 안에 있으면 정리와 함께 유실될 수 있음 |
| [oh-my-pi](https://github.com/can1357/oh-my-pi) | task 병렬, 선택적 isolation, pi-iso의 파일시스템별 CoW/overlay 등 | isolation을 켜지 않은 task는 같은 checkout을 공유할 수 있음. snapshot/clone은 보안 sandbox와 별개 |
| [GSD Core](https://github.com/open-gsd/gsd-core) | wave 단위 작업, runtime capability 기반 병렬 실행 | 이전 get-shit-done 저장소/브랜치 안내와 구분. 조사 당시 격리 불가 시 순차화 경로 확인 |
| [CCPM](https://github.com/automazeio/ccpm) | epic 공간에서 여러 작업자가 파일 범위를 나눠 작업 | epic별 공간이 worker별 독립 공간과 같지는 않음 |
| [Superpowers](https://github.com/obra/superpowers) | 독립 조사·디버깅 병렬, worktree 사용 지침 | subagent-driven implementation은 동시 구현 dispatch를 제한하는 지침이 있음. 유명함만으로 병렬 구현의 근거로 삼지 않기 |
| [OpenHands](https://github.com/OpenHands/OpenHands), [SDK](https://github.com/OpenHands/software-agent-sdk) | 컨테이너·원격 실행 공간과 agent runtime | conversation/runtime 분리와 durable workflow completion은 별개 |
| [Orca](https://github.com/stablyai/orca), [Emdash](https://github.com/generalaction/emdash), [Vibe Kanban](https://github.com/BloopAI/vibe-kanban) | 여러 CLI·작업 공간 관리의 비교군 | GUI에서 여러 세션을 실행하는 것과 agent가 자율적으로 작업을 분해하는 것을 구분 |
| [oh-my-openagent](https://github.com/code-yeongyu/oh-my-openagent), [Ruflo](https://github.com/ruvnet/ruflo) | 팀·병렬 orchestration 추가 비교 후보 | edition/runtime·라이선스·실제 실행 경로 확인 필요. README 기능 주장만으로 복구 계약을 채택하지 않기 |

**조사 결론:** 관련 기능을 묶은 프로젝트는 있지만, 이 요구사항 전체를 기본 설정으로 충족한다고 검증한 단일 제품은 없다. 실행기·상태 제어·격리·메모리·개선을 기능별로 비교하고 필요한 조합만 선택한다.

## 5. 목표 구조와 권위의 경계

```text
사용자 명시적 Agent Flow 호출
  → 계획 에이전트: workflow 선택 / 작업 분해 / 병렬 제안
  → 제어기: 계획 검증·버전 기록 / 준비된 작업 배정
      → workspace provider: 작업 공간 준비
      → worker adapter: 세션 시작·연결 확인·실행·결과 수집
  → 산출물과 검증 증거 수집
  → 통합 공간에서 순차 반영·충돌 해결·통합 검증
  → 완료 또는 수정 계획 요청
```

### 계획과 실행 계약

- 계획 후보: workflow id/version, task id, dependencies, source revision, acceptance criteria, 필요 runtime capability, 예상 자원, plan revision.
- 제어기 검증: 존재하지 않는 의존성·순환·지원하지 않는 workflow/capability·예산·동시성 제한.
- 실행 식별: repository/task/run/parent/attempt/workspace/host-session/plan revision을 구분한다. 경로나 표시 이름만을 권위로 사용하지 않는다.
- 작업자 시작 후 연결이 확인돼야 running으로 전환한다. 하나의 부모 세션이 여러 workspace의 작업자 권한을 번갈아 주장하는 구조를 피한다.
- 준비→연결 대기→실행→검증→완료의 전이와 failed/retry/cancel/unknown 상태를 정의한다. 종료 코드를 못 받은 경우 성공·실패 중 하나로 추측하지 않는다.
- 작업 수정·추가 시 새 plan revision과 근거를 기록한다. 이전 revision/attempt의 늦은 응답은 현재 완료로 자동 채택하지 않는다.
- 독립 run의 실패는 다른 독립 run을 취소하지 않는다. 부모/자식 실패·취소 전파는 정책으로 정한다.
- 사용자 요청의 완료 범위와 publication/merge 권한을 보존한다. 자동 분해가 merge 권한을 새로 만들지 않는다.

### 제어기 후보 판단

Temporal은 재시도·timer·signal·history replay·child workflow를 제공하는 유력 후보다. 다만 현재 runner의 journal/pin/gate 기능과 실제 겹침, 서버 운영 비용, 로컬 사용성, migration을 먼저 비교한다.

- 동일한 phase 전이를 Temporal과 runner가 각자 결정하지 않게 한다.
- 기존 실행은 고정된 workflow/kit과 계속 호환돼야 한다. in-flight run을 몰래 새 엔진으로 옮기지 않는다.
- 비결정적 LLM·외부 I/O는 기록 가능한 실행 경계로 분리한다.
- replay가 외부 효과의 exactly-once를 자동 보장하지 않는다. retry 시 idempotency/deduplication/reconciliation 필요.
- CLI 전체 Activity는 CLI 내부의 개별 model/tool 호출 checkpoint와 다르다. 초기에는 명시적 하위 작업·세션 재개·영속 산출물을 복구 단위로 검증한다.
- lease 만료나 timeout 뒤 이전 프로세스가 살아 있는 경우를 처리해야 한다. 새 attempt의 시작만으로 이전 writer가 사라지지 않는다.
- LangGraph는 복잡한 내부 reasoning graph에 필요할 때 선택한다. 처음부터 경쟁하는 상태 엔진을 여러 개 도입하지 않는다.

## 6. worktree 대안과 공간 수명

| 방식 | 장점 | 비용·제약 |
|---|---|---|
| git worktree | 객체 재사용, 생성 비용이 낮음 | Git common metadata 공유, branch/lock/정리·세션 연결 문제 |
| 독립 clone | Git metadata까지 분리, 여러 CLI에 공통 적용 용이 | 디스크·복제·의존성 준비 비용. reference/alternates 사용 시 원본 객체 수명 고려 |
| CoW snapshot/reflink | 큰 작업 공간을 빠르게 복제할 가능성 | OS/파일시스템 의존, fallback·지원 범위 확인 필요 |
| container + 작업별 볼륨 | 파일 접근·프로세스·의존성 경계를 통제 | clone/worktree 등 소스 준비는 여전히 필요. 포트·DB·mount 정책 별도 |
| 원격 VM/microVM | 강한 작업별 실행 경계와 자원 분리 | 시작 지연·비용·인증·산출물 전송·영속성 설계 |
| 공유 checkout + 파일 소유권 | 공간 비용이 낮음 | 생성물·lockfile·rename·공통 테스트 자원 충돌. 독립 구현 작업 기본값으로는 부적합 |

- workspace provider와 worker adapter를 분리한다. cloud agent도 같은 작업 결과 계약으로 수용한다.
- cwd와 프롬프트는 접근 통제가 아니다. 메인 접근 방지가 요구되는 배치에서는 실제 mount/권한/sandbox 경계를 검증한다.
- source commit뿐 아니라 허용할 dirty/untracked 입력, 설정·비밀정보 주입, dependencies/cache, submodule/LFS 정책을 정의한다.
- 결과는 커밋/패치와 검증 산출물로 보존한다. workspace 삭제 전에 영속 보관과 참조 무결성을 확인한다.
- 브랜치 merge가 깨끗해도 의미적 충돌은 남는다. 통합 공간에서 테스트한다.
- cleanup은 worker 종료·lease·미수집 변경·활성 run·보관 상태를 확인한다. age/최근 transcript만으로 삭제하지 않는다.

## 7. 메모리·상태·Harness² 개선의 분리

| 저장 대상 | 의미 |
|---|---|
| 실행 상태 | 실행 중/대기/완료, attempt, plan revision, 승인·취소·전이 기록 |
| 산출물 | 커밋·패치·로그·테스트 증거. 일시적 workspace보다 오래 보존 |
| 장기 지식 | 프로젝트 제약·결정 근거·재사용 가능한 지식. 출처·범위·적용 조건·버전 필요 |
| 개선 이력 | 하네스 후보·평가 결과·채택/거절·롤백·사용 버전 |

- Temporal 채택 시 history가 제어 상태의 기준이며 UI DB는 projection이다. 별도 메모리 DB가 run 완료를 선언하지 않는다.
- 메모리 소비는 project/branch/source revision 및 최신성 조건을 확인한다. 미병합 작업의 주장을 전역 사실로 승격하지 않는다.
- 후보와 채택 상태, 철회·상충·만료, 원본 근거와 파생 lineage를 구분한다.
- reviewer에게 author의 “이미 안전함/승인됨” 기억을 동일하게 주입하면 독립 검토가 약해질 수 있다.
- Harness²의 개선 루프는 증거 수집→후보 생성→동일 조건 비교→채택/롤백이다. 실행 중인 작업의 하네스 버전은 고정한다.
- 경험을 즉시 AGENTS/skill의 영구 규칙으로 바꾸지 않는다. 성능과 오탐·비용을 평가한다.
- 시간 순서가 다른 task의 정답을 과거 memory/eval에 누출하지 않는다.
- 초기 단계부터 state/artifact/memory의 경계를 설계하되, 자동 승격·상시 주입은 가치와 경계 검증 이후 별도 판단한다.

## 8. 관련 버그와 주석 정책 — 이번 작업에서 수정 보류

#467은 OMP가 이미 수행한 쓰기를 comment-checker의 사후 결과로 실패처럼 표시하는 문제다. ADR/URL 차단 정책의 유용성과는 별개의 결함이다.

정책 검토 후보는 다음 세 가지다.

1. 실행 전 검사 + 규칙 정밀화.
2. 실행 후 advisory: 저장 사실과 원래 tool 결과 보존.
3. 차단 훅 제거 + 변경 diff의 의미 기반 코드 리뷰로 이동.

현재 대화의 추천은 3번이지만, **독립 리뷰와 migration 설계 전 최종 구현으로 확정하지 않는다.** hook 등록만 제거해도 skills/workflow의 comment-checker 실행 요구·완료 marker·integrity/parity 검사가 남을 수 있으므로 전체 의존성을 조사해야 한다.

설계 근거·제약·미검토 값의 경고는 단지 ADR 번호/URL이 있다는 이유로 지우지 않는다. 사용자 프로젝트의 해당 주석·PR 포함 여부는 미확인이다. 작업 공간 보호 가드와 주석 스타일 검사의 책임을 섞지 않는다.

## 9. 작업 분해안과 각 단계의 결과물

아래는 향후 하위 이슈 후보이며 이 에픽 작성 시 개별 이슈나 구현 PR을 자동 생성하지 않는다.

| 순서 | 작업 | 결과물/진입 조건 |
|---|---|---|
| M0 | 실제 Claude/Codex 독립 적대적 리뷰 | 동일 revision·동일 요구사항, 독립 결과와 반박 근거. 인증 실패를 리뷰 완료로 계산하지 않기 |
| M1 | 현재 구조·상태 권위·복구 요구 명세 | runner 유지/확장 vs Temporal 비교, 기존 run 호환성, task/attempt/session/workspace 계약, memory 경계 |
| M2 | 두 실행기의 최소 capability 실험 | Claude/Codex 각각 시작·조회·재개·취소·결과 수집의 실제 지원 차이. 둘째 실행기 검증을 통합 완료 뒤로 미루지 않기 |
| M3 | 단일 작업 내구성 PoC | 한 실행기의 종료/재시작, 산출물 보존, unknown 결과 조정, 중복 실행 통제 |
| M4 | 두 독립 작업 동시 실행 | 공간·세션·상태·자원 분리, 한쪽 실패/취소가 다른 작업에 미치는 영향 확인 |
| M5 | 부모/자식 DAG와 통합 | dependency readiness, fan-in, 실패 전파, merge conflict와 통합 테스트, 오래된 결과 거부 |
| M6 | 에이전트 workflow 선택·계획 변경 | 검증된 계획만 실행, 자유도·예산 제한, 재계획 이력, 기존 완료/권한 계약 유지 |
| M7 | 메모리 유한 PoC와 개선 평가 | #316의 provenance/scope/retraction 조건을 재사용, Harness² 후보 비교, 가치가 검증된 범위만 소비 확대 |
| M8 | 설치·관측·정리·채택 판단 | 호스트별 설치 migration, 기존 run/사용자 설정 보존, 비용·지연·오류·개입량 비교, rollback |

단기 버그를 이 대규모 설계의 완료에 묶지 않는다. #467은 별도로 재개할 수 있지만 현재는 보류한다.

## 10. 반드시 깨뜨려 볼 시나리오

- [ ] worker가 연결되기 전에 첫 쓰기를 시도한다.
- [ ] 부모/자식이 같은 session id를 쓰거나 다른 id를 받아 binding이 누락된다.
- [ ] run A의 명령·산출물을 run B에 전달한다.
- [ ] 저장 성공 뒤 hook이 실패하며 tool 결과와 실제 파일 상태가 어긋난다.
- [ ] 제어기/worker/저장소를 각 기록 경계에서 종료하고 재시작한다.
- [ ] 외부 효과는 완료됐지만 Activity 결과 기록 전에 끊긴다.
- [ ] timeout 이후 이전 worker가 계속 쓰는 동안 새 attempt를 시작한다.
- [ ] plan revision 변경/취소 뒤 이전 결과가 늦게 도착한다.
- [ ] 하위 작업의 길이가 달라도 필요한 결과 전부가 준비되기 전에 합류하지 않는다.
- [ ] 독립 run 하나의 실패·취소가 다른 run을 오염시키지 않는다.
- [ ] 포트·DB·캐시·ignored 파일·symlink·공유 Git metadata 충돌을 검증한다.
- [ ] 병합은 성공하지만 통합 테스트에서 의미적 충돌이 드러난다.
- [ ] 실행 중 또는 산출물 미보존 workspace를 cleanup이 선택한다.
- [ ] 다른 branch/project의 memory, 철회된 지식, 주입된 가짜 권위가 소비된다.
- [ ] 하네스 업데이트 후 기존 run의 replay/pin과 기존 review evidence가 일관되게 처리된다.

같은 과제에서 단일 실행과 병렬 실행을 비교한다. 성공률·거짓 완료·결함 탐지·벽시계 시간·전체 토큰/비용·사람 개입·고아 프로세스·남은 공간을 측정한다. “여러 agent를 띄웠다” 또는 “재시작 후 응답했다”만으로 완료하지 않는다.

## 11. 기존 이슈와의 관계·채택 조건

- chonamdoo/agent-flow#409: 검증 신뢰성과 비용 측정의 상위 관련 연구. 이 에픽은 실행·작업 공간·durability 구조에 집중하며 그 평가를 중복 구현하지 않는다.
- chonamdoo/agent-flow#410: 단일/병렬·새 제어기 도입의 실제 효과를 비교할 때 기존 end-to-end 비교 설계와 연결한다.
- chonamdoo/agent-flow#316: 메모리 코어 도입 보류 및 유한 분석 PoC 조건을 이미 조사했다. 이 에픽은 그 결론을 자동으로 뒤집지 않는다. 확장 제안은 별도 근거와 검증이 필요하다.
- chonamdoo/agent-flow#467: 관련 실행 결과 버그. 현재 수정 보류, 이 에픽의 선행 완료 조건으로 묶지 않는다.
- #409의 실험 브랜치 규칙은 해당 에픽 범위의 규칙이다. 새 에픽의 구현 branch/base·기존 실험과의 통합 방침은 구현 착수 전에 명시한다. 조사 등록은 main merge·배포 허가가 아니다.

### 에픽 완료 기준

- [ ] 실제 두 CLI의 독립 리뷰와 상충 지적에 대한 근거 기반 판단을 남긴다.
- [ ] 제어기와 기존 runner의 상태 권위를 하나로 설명하고 migration/rollback을 정의한다.
- [ ] 실제 두 CLI가 같은 worker 계약을 충족하거나 지원하지 않는 기능을 명시한다.
- [ ] 독립 두 작업 + 한 작업의 병렬 하위 작업을 각각 검증한다.
- [ ] workspace와 OS 격리의 보장 범위·cleanup·산출물 보존을 검증한다.
- [ ] 장애 주입에서 재개·취소·stale 결과·중복 효과 처리의 한계를 기록한다.
- [ ] 메모리·개선은 실행 상태와 분리하고 #316의 기존 공백을 검증한다.
- [ ] 측정 결과로 기본값과 도입 범위를 결정한다. 가치가 없는 구성은 채택하지 않는다.
- [ ] 현재 승인·완료 증거·보호 경계와 호스트 설치 계약의 회귀를 확인한다.

현재 선택은 **요구사항·조사·검증 계획의 보존**이다. Temporal·clone·LangGraph·메모리 엔진 중 어떤 것도 이 이슈만으로 도입 확정하지 않는다.


## 부록 A. 직접 수행한 제한적 재현과 그 의미

아래는 이전 조사에서 임시 fixture 또는 해당 helper를 실행해 남긴 관찰이다. 이번 에픽 등록 과정에서 다시 실행하지 않았다. 전체 제품의 native 통합 동작이나 최신 버전까지 일반화하지 않는다.

| 대상·조건 | 관찰 | 설계에 반영할 내용 |
|---|---|---|
| Git 2.52.0, 일반 `git worktree remove`, tracked 변경 없음·ignored 로컬 파일 있음 | 제거가 성공했고 ignored 파일도 사라짐 | clean status만으로 로컬 설정/미보관 산출물 보존을 보장하지 않음 |
| 동일 checkout에서 두 작업자가 staging | A의 commit에 B가 stage한 파일도 포함 | 파일 범위 분담만으로 Git index를 격리할 수 없음 |
| linked worktree에서 다른 worktree의 branch ref 갱신 | main ref를 바꿀 수 있었음 | worktree는 OS 접근·공유 Git metadata 격리가 아님 |
| 과거 GSD `bdcaab2`의 [reapOrphanWorktrees](https://github.com/gsd-build/get-shit-done/blob/bdcaab2c752d9a33a1a1ca9acf3a3c81fb991815/get-shit-done/bin/lib/worktree-safety.cjs), dead PID·merged tip·오래된 lock·dirty/untracked 파일 | fixture 공간이 reaped되고 untracked 파일도 없어짐 | 과거 revision의 제한적 재현. 새 gsd-core의 현재 버그라고 주장하지 않음. 정리에서 dirty/ownership/retention 확인 필요 |
| Agno `5731eca`의 `merge_parallel_session_states` helper 직접 호출 | 빈 state에 새 key가 반영되지 않는 사례, 같은 key는 뒤 branch 값 채택, 서로 다른 nested 변경 한쪽 손실 | full agent run 재현은 아님. 병렬 state의 merge 규칙과 충돌/덮어쓰기 의미를 검증해야 함 |
| Agent Flow `b421c97` checker subprocess, synthetic Write/Edit payload | full Write에서 기존 주석까지 새 문제로 판정, 같은 변화의 Edit는 통과한 사례 | 작업 단위와 실제 comment delta를 구분하지 않으면 오탐 |
| 같은 checker, 문자열 조각과 upstream workaround 링크 | 문자열 일부를 주석으로 오인하거나 유용한 참고 URL을 차단한 사례 | lexical blacklist로 의미적 품질을 강제하는 한계 |
| 같은 checker의 파일 변경 여부 | checker 자체가 소스를 직접 지우거나 수정하지 않았음 | “주석을 자동 삭제하는 훅”과 “오류 피드백을 받고 에이전트가 다시 쓰는 것”을 구분 |

이 결과는 이미 기록된 #467의 **native OMP 사용자 관측**과도 구분한다. 기존 실행 전 checker 수정안은 미커밋·미배포이며 최종 정책안으로 채택하지 않았다.

## 부록 B. Agent Flow의 닫힌 PR 조사

사용자의 “닫힌 PR에도 worktree 버그 수정이 있다”는 요청에 따라 조사한 목록이다. `closed`와 `merged`, 그리고 **기준 main에 포함되는지**는 각각 다른 사실이다. 아래는 조사 시점 기록이다.

| PR | 내용 | merge | 기준 b421c97 포함 |
|---|---|---|---|
| [chonamdoo/agent-flow#19](https://github.com/chonamdoo/agent-flow/pull/19) | Resolve Codex worktree agent-flow root | 예 | 예 |
| [chonamdoo/agent-flow#22](https://github.com/chonamdoo/agent-flow/pull/22) | Harden agent-flow worktree routing | 예 | 예 |
| [chonamdoo/agent-flow#29](https://github.com/chonamdoo/agent-flow/pull/29) | fix: resolve external codex worktree root | 예 | 예 |
| [chonamdoo/agent-flow#65](https://github.com/chonamdoo/agent-flow/pull/65) | refactor: unify cross-host workflow and worktree isolation | 예 | 예 |
| [chonamdoo/agent-flow#90](https://github.com/chonamdoo/agent-flow/pull/90) | feat: enforce active-worktree sandbox boundary | 아니오 | 아니오 |
| [chonamdoo/agent-flow#91](https://github.com/chonamdoo/agent-flow/pull/91) | feat(worktree): fail-closed multi-agent worktree isolation (prev-based rebuild) | 예 | 예 |
| [chonamdoo/agent-flow#128](https://github.com/chonamdoo/agent-flow/pull/128) | fix: isolation fail-closed, installer parity, worktree resolution, oracle reduction (chonamdoo/agent-flow#106 chonamdoo/agent-flow#107 chonamdoo/agent-flow#110 chonamdoo/agent-flow#111 chonamdoo/agent-flow#112 chonamdoo/agent-flow#120) | 예 | 예 |
| [chonamdoo/agent-flow#142](https://github.com/chonamdoo/agent-flow/pull/142) | feat: carry gitignored machine config into a new worktree | 예 | 예 |
| [chonamdoo/agent-flow#152](https://github.com/chonamdoo/agent-flow/pull/152) | fix: recognize linked worktrees outside the managed root | 예 | 예 |
| [chonamdoo/agent-flow#153](https://github.com/chonamdoo/agent-flow/pull/153) | feat: create worktrees outside the leader project folder | 예 | 예 |
| [chonamdoo/agent-flow#161](https://github.com/chonamdoo/agent-flow/pull/161) | feat: centralize managed worktrees | 예 | 예 |
| [chonamdoo/agent-flow#165](https://github.com/chonamdoo/agent-flow/pull/165) | ZIP 스냅샷 88eafbf 적용 + leader 기준선을 귀속 판정으로 전환 | 예 | 예 |
| [chonamdoo/agent-flow#218](https://github.com/chonamdoo/agent-flow/pull/218) | feat(worktree): 코드 경로 표시와 legacy 빈 폴더 선생성 제거 | 예 | 예 |
| [chonamdoo/agent-flow#293](https://github.com/chonamdoo/agent-flow/pull/293) | fix: run이 pre-merge SPEC 승인과 worktree 정리에서 abort로 끝나지 않게 한다 | 예 | 예 |
| [chonamdoo/agent-flow#295](https://github.com/chonamdoo/agent-flow/pull/295) | feat: verify host connections for Claude, Codex and OMP | 예 | 예 |
| [chonamdoo/agent-flow#314](https://github.com/chonamdoo/agent-flow/pull/314) | feat: deny checkout .agent-flow in provider sandbox and bound install search | 예 | 예 |
| [chonamdoo/agent-flow#323](https://github.com/chonamdoo/agent-flow/pull/323) | fix(worktrees): publish manifest atomically | 예 | 예 |
| [chonamdoo/agent-flow#330](https://github.com/chonamdoo/agent-flow/pull/330) | fix: 설치 탐색에 git·HOME 경계와 linked worktree leader 규칙 적용 | 예 | 예 |
| [chonamdoo/agent-flow#362](https://github.com/chonamdoo/agent-flow/pull/362) | fix(worktrees): copy project-local skills into managed checkouts | 예 | 예 |
| [chonamdoo/agent-flow#371](https://github.com/chonamdoo/agent-flow/pull/371) | fix(host-boundary): bound 세션의 자기 canonical abort 복구를 연다 | 예 | 예 |
| [chonamdoo/agent-flow#372](https://github.com/chonamdoo/agent-flow/pull/372) | fix(host-boundary): judge the installed launcher as bare agent-flow | 예 | 예 |
| [chonamdoo/agent-flow#373](https://github.com/chonamdoo/agent-flow/pull/373) | fix(host-boundary): read only literal words as shell keywords | 예 | 예 |
| [chonamdoo/agent-flow#443](https://github.com/chonamdoo/agent-flow/pull/443) | feat(providers): Linux Landlock 리뷰어 쓰기 격리 backend (chonamdoo/agent-flow#422) | 예 | 아니오 |
| [chonamdoo/agent-flow#446](https://github.com/chonamdoo/agent-flow/pull/446) | test(isolation): Landlock이 없는 Linux에서도 리뷰어 거부 테스트가 맞는 문구를 기대한다 (chonamdoo/agent-flow#422) | 예 | 아니오 |
| [chonamdoo/agent-flow#451](https://github.com/chonamdoo/agent-flow/pull/451) | feat(evals): arm 비교에 OYG UI 과제와 공통 headless controller(drive)를 붙인다 (chonamdoo/agent-flow#410, chonamdoo/agent-flow#428) | 예 | 아니오 |

이 이력에서 가져올 회귀 조건은 설치 root/worktree 식별, Git common dir, machine-local 설정 전달, leader 밖 생성, 원자적 manifest, local skill 전달, host 연결, abort 복구, installed launcher 인식이다. #90은 닫혔지만 merge되지 않았고, chonamdoo/agent-flow#443/#446/#451의 merge만으로 기준 main에 기능이 있다고 주장할 수 없다. 새 구조를 설계할 때 과거 임시 경로 규칙을 현재 규칙으로 복원하지 않는다.

## 부록 C. 초기 worktree·병렬 작업 조사 전체 소스 인덱스

초기 조사 manifest의 **53개 저장소/소스 항목**을 빠짐없이 남긴다. 각 링크는 당시 읽은 revision에 고정돼 있다. 이 표는 조사 범위와 재검토 진입점이며, 해당 파일 하나만으로 프로젝트의 전체 기능·안전성을 검증했다는 뜻이 아니다. 위 본문 표에는 이후 추가로 살펴본 Hermes·Prime·Hive·Mastra·Harness²·Temporal 등의 비교도 포함돼 있다.

| 당시 조사명 | 당시 원문 진입점 |
|---|---|
| obra/superpowers | [skills/using-git-worktrees/SKILL.md](https://github.com/obra/superpowers/blob/2ce8aa15d05bd57213e6f746f953aafb7ded7a8b/skills/using-git-worktrees/SKILL.md) |
| gsd-build/get-shit-done | [get-shit-done/workflows/execute-phase.md](https://github.com/gsd-build/get-shit-done/blob/bdcaab2c752d9a33a1a1ca9acf3a3c81fb991815/get-shit-done/workflows/execute-phase.md) |
| anomalyco/opencode | [packages/core/src/worktree/strategies.ts](https://github.com/anomalyco/opencode/blob/ed74ec82ce1fe3a36da6c0815a935473ef4bb0fb/packages/core/src/worktree/strategies.ts) |
| can1357/oh-my-pi | [packages/coding-agent/src/task/settings.ts](https://github.com/can1357/oh-my-pi/blob/011ab732fa2d8657203d17f6af80d57809eb24f4/packages/coding-agent/src/task/settings.ts) |
| badlogic/pi-mono → earendil-works/pi | [packages/coding-agent/README.md](https://github.com/earendil-works/pi/blob/c17be1e9826b0eb3bf29d5a53c1dc0edbf860f78/packages/coding-agent/README.md) |
| snarktank/ralph | [ralph.sh](https://github.com/snarktank/ralph/blob/6c53cb0b831ebe8739c6a003e22af14902d8b0b5/ralph.sh) |
| frankbria/ralph-claude-code | [docs/SANDBOX_SYNC.md](https://github.com/frankbria/ralph-claude-code/blob/a4ea748f446606d156c84900f209547ead7db4f3/docs/SANDBOX_SYNC.md) |
| steveyegge/gastown → gastownhall/gastown | [internal/polecat/manager.go](https://github.com/gastownhall/gastown/blob/de2ce8efa7aa3b1ca942b39319c5f4bd5aeac1b1/internal/polecat/manager.go) |
| EveryInc/compound-engineering-plugin | [skills/ce-work/references/execution-strategy.md](https://github.com/EveryInc/compound-engineering-plugin/blob/9f5b16fc617fb5bf4817c8f42537b626c17abd05/skills/ce-work/references/execution-strategy.md) |
| humanlayer/humanlayer | [apps/riptide-rpi-claude-plugin/skills/setup-worktree/SKILL.md](https://github.com/humanlayer/humanlayer/blob/f079e940c9ffebb2bca75366bf244f0354ddfc42/apps/riptide-rpi-claude-plugin/skills/setup-worktree/SKILL.md) |
| smtg-ai/claude-squad | [session/instance.go](https://github.com/smtg-ai/claude-squad/blob/ce1ffb4392b01f38e2c4599c7c84d2a93973b138/session/instance.go) |
| BloopAI/vibe-kanban | [crates/worktree-manager/src/worktree_manager.rs](https://github.com/BloopAI/vibe-kanban/blob/a019cebf0693f787ef0f8dc2bb8d37edd35527ac/crates/worktree-manager/src/worktree_manager.rs) |
| ComposioHQ/agent-orchestrator → OrchestratorInc/agent-orchestrator | [backend/internal/adapters/workspace/gitworktree/workspace.go](https://github.com/OrchestratorInc/agent-orchestrator/blob/12e1fd738b6a92847b22b2813f73b01ef93a2936/backend/internal/adapters/workspace/gitworktree/workspace.go) |
| superset-sh/superset → ParadevAI/Paradev | [packages/host-service/src/trpc/router/workspace-creation/shared/worktree-paths.ts](https://github.com/ParadevAI/Paradev/blob/0f894a026fcb65cb3a2235d75313ec02282648d0/packages/host-service/src/trpc/router/workspace-creation/shared/worktree-paths.ts) |
| automazeio/ccpm | [skill/ccpm/references/execute.md](https://github.com/automazeio/ccpm/blob/3294c85b92b7846c1aec328ef40068022c841c5e/skill/ccpm/references/execute.md) |
| Yeachan-Heo/oh-my-claudecode | [src/team/git-worktree.ts](https://github.com/Yeachan-Heo/oh-my-claudecode/blob/a382cc730e575c85887c8fb8b8d60ca3b19cd0da/src/team/git-worktree.ts) |
| code-yeongyu/oh-my-opencode → code-yeongyu/oh-my-openagent | [packages/team-core/src/team-state-store/runtime-cleanup.ts](https://github.com/code-yeongyu/oh-my-openagent/blob/5045ddabd3c01958120d2874d72e1135e11b8d89/packages/team-core/src/team-state-store/runtime-cleanup.ts) |
| Aider-AI/aider | [aider/repo.py](https://github.com/Aider-AI/aider/blob/5dc9490bb35f9729ef2c95d00a19ccd30c26339c/aider/repo.py) |
| OpenHands/OpenHands | [src/services/child-conversation-launch.ts](https://github.com/OpenHands/OpenHands/blob/62849086007d49596ed2cd0733d3ee12f879969b/src/services/child-conversation-launch.ts) |
| SWE-agent/SWE-agent | [sweagent/environment/swe_env.py](https://github.com/SWE-agent/SWE-agent/blob/3ea751c087f32b16e039a2233dd6eefecef325d5/sweagent/environment/swe_env.py) |
| openai/codex | [codex-rs/worktree/src/lib.rs](https://github.com/openai/codex/blob/970111f6cb62cc02fe36a82ea7d71b37a2889c97/codex-rs/worktree/src/lib.rs) |
| anthropics/claude-code | [plugins/commit-commands/commands/clean_gone.md](https://github.com/anthropics/claude-code/blob/2eff7a8d21c80be48904f62ebdea36d945d7b504/plugins/commit-commands/commands/clean_gone.md) |
| ruvnet/ruflo | [v3/@claude-flow/codex/src/worktrees/coordinator.ts](https://github.com/ruvnet/ruflo/blob/310d78c32f28cf2c02ff9e54ffd83198485c6535/v3/@claude-flow/codex/src/worktrees/coordinator.ts) |
| umputun/ralphex | [README.md](https://github.com/umputun/ralphex/blob/7909ffff209c7aaebecf6b0fc15686b961389b46/README.md) |
| michaelshimeles/ralphy | [cli/src/execution/sandbox.ts](https://github.com/michaelshimeles/ralphy/blob/506eea0e7d72c8eeb96dd2f697363bef396add34/cli/src/execution/sandbox.ts) |
| ClaytonFarr/ralph-playbook | [README.md](https://github.com/ClaytonFarr/ralph-playbook/blob/8f58cace8a8e4f4fbbf74b09653b500a2b7f4d6e/README.md) |
| vercel-labs/ralph-loop-agent | [README.md](https://github.com/vercel-labs/ralph-loop-agent/blob/8a37af8390c7bd6fac81f746776b52ce6d5001b4/README.md) |
| standardagents/dmux | [src/actions/implementations/closeAction.ts](https://github.com/standardagents/dmux/blob/8cb3d926631a9349ab67f7ece41d218427ac7e24/src/actions/implementations/closeAction.ts) |
| Yeachan-Heo/oh-my-codex | [src/team/worktree.ts](https://github.com/Yeachan-Heo/oh-my-codex/blob/6b1c110ec06b45a5644ceb6ee60788f7ccae6c46/src/team/worktree.ts) |
| openai/symphony | [elixir/lib/symphony_elixir/workspace.ex](https://github.com/openai/symphony/blob/be10a1b79df723d6d7612b5651c8522704dafb2e/elixir/lib/symphony_elixir/workspace.ex) |
| bmad-code-org/BMAD-METHOD | [skills/bmod-method/help/monorepo-and-polyrepo.md](https://github.com/bmad-code-org/BMAD-METHOD/blob/61e01f82644c4bb533750cfa0d6d61ab61d2cc9b/skills/bmod-method/help/monorepo-and-polyrepo.md) |
| github/spec-kit | [docs/community/extensions.md](https://github.com/github/spec-kit/blob/67e0f7294e6e728ab60bf7b4590deb470448bc2d/docs/community/extensions.md) |
| cline/cline | [sdk/packages/core/src/extensions/tools/team/spawn-agent-tool.ts](https://github.com/cline/cline/blob/a459f1d04dea030833b558be645011ab739c463b/sdk/packages/core/src/extensions/tools/team/spawn-agent-tool.ts) |
| RooCodeInc/Roo-Code | [src/core/tools/NewTaskTool.ts](https://github.com/RooCodeInc/Roo-Code/blob/b867ec9145750d0ae1ff7f02d35406e9bf2a0b16/src/core/tools/NewTaskTool.ts) |
| google-gemini/gemini-cli | [packages/core/src/utils/tool-utils.ts](https://github.com/google-gemini/gemini-cli/blob/cd1b45c2db0a5ea7b7fc3b67c1ba5879601d6005/packages/core/src/utils/tool-utils.ts) |
| block/goose → aaif-goose/goose | [crates/goose/src/agents/subagent_handler.rs](https://github.com/aaif-goose/goose/blob/bdb3e6486706092ef3c133a13cca9933ebc30a9a/crates/goose/src/agents/subagent_handler.rs) |
| continuedev/continue | [extensions/cli/src/subagent/executor.ts](https://github.com/continuedev/continue/blob/5522c6f44ca0ac3528b37244818fbfa39b5af470/extensions/cli/src/subagent/executor.ts) |
| plandex-ai/plandex | [app/server/model/plan/build_exec.go](https://github.com/plandex-ai/plandex/blob/e2d772072efadbe41d2946d97d79be55532dbab5/app/server/model/plan/build_exec.go) |
| langchain-ai/langgraph | [libs/langgraph/langgraph/channels/last_value.py](https://github.com/langchain-ai/langgraph/blob/34c7f58655ecbe51a979af989a3caa8f1b3bfe6c/libs/langgraph/langgraph/channels/last_value.py) |
| langchain-ai/deepagents | [libs/deepagents/deepagents/middleware/subagents.py](https://github.com/langchain-ai/deepagents/blob/1daa89e9f9c33d186026d0d6884f4aec5b153512/libs/deepagents/deepagents/middleware/subagents.py) |
| microsoft/autogen | [python/packages/autogen-agentchat/src/autogen_agentchat/teams/_group_chat/_round_robin_group_chat.py](https://github.com/microsoft/autogen/blob/004749e6b7102c8fd317b9b1499ce5807223c278/python/packages/autogen-agentchat/src/autogen_agentchat/teams/_group_chat/_round_robin_group_chat.py) |
| crewAIInc/crewAI | [lib/crewai/src/crewai/crew.py](https://github.com/crewAIInc/crewAI/blob/b7de28ea884e4eedf1a7ab0ef061f9bd023fa677/lib/crewai/src/crewai/crew.py) |
| FoundationAgents/MetaGPT | [metagpt/environment/base_env.py](https://github.com/FoundationAgents/MetaGPT/blob/11cdf466d042aece04fc6cfd13b28e1a70341b1f/metagpt/environment/base_env.py) |
| OpenBMB/ChatDev | [workflow/executor/parallel_executor.py](https://github.com/OpenBMB/ChatDev/blob/a2ea4a263cebe9a7abd01ee3b5b0bf95698ed328/workflow/executor/parallel_executor.py) |
| camel-ai/camel | [camel/societies/workforce/workforce.py](https://github.com/camel-ai/camel/blob/797296a718ce856d9c9476e4bb69fedb71ab6382/camel/societies/workforce/workforce.py) |
| huggingface/smolagents | [src/smolagents/agents.py](https://github.com/huggingface/smolagents/blob/96f33faaf028479119ec8d34507b47694cf14e34/src/smolagents/agents.py) |
| agno-agi/agno | [libs/agno/agno/workflow/parallel.py](https://github.com/agno-agi/agno/blob/5731eca111280e2afab95791941d92172aa45f63/libs/agno/agno/workflow/parallel.py) |
| google/adk-python | [src/google/adk/workflow/_parallel_worker.py](https://github.com/google/adk-python/blob/bf6739723c1b8b03bff8bb1e6ffada4d88098fcf/src/google/adk/workflow/_parallel_worker.py) |
| openai/openai-agents-python | [examples/agent_patterns/parallelization.py](https://github.com/openai/openai-agents-python/blob/0dc4cf152bff1f50bdc0e41f28808563406545b2/examples/agent_patterns/parallelization.py) |
| bytedance/deer-flow | [frontend/src/content/en/harness/subagents/sandbox.mdx](https://github.com/bytedance/deer-flow/blob/8d3af33f8e57c23df1df523038a060f0bb4c23ea/frontend/src/content/en/harness/subagents/sandbox.mdx) |
| langgenius/dify | [api/core/workflow/workflow_entry.py](https://github.com/langgenius/dify/blob/aa59e823352f521ea8452a9e3a429bd340d18494/api/core/workflow/workflow_entry.py) |
| agentscope-ai/agentscope | [src/agentscope/pipeline/_team_pipeline.py](https://github.com/agentscope-ai/agentscope/blob/44b5d5208f093ae2f5309f42653813801c2ea8cf/src/agentscope/pipeline/_team_pipeline.py) |
| microsoft/agent-framework | [python/packages/orchestrations/agent_framework_orchestrations/_concurrent.py](https://github.com/microsoft/agent-framework/blob/0fd5002871ab7c05ba6839d57a6a56a7bf665d4b/python/packages/orchestrations/agent_framework_orchestrations/_concurrent.py) |

### 초기 비교군을 읽을 때 구분할 것

- Ralph 계열(`snarktank/ralph`, `ralph-claude-code`, `ralphex`, `ralphy`, `ralph-playbook`, `ralph-loop-agent`): 반복 실행·완료 조건·작업 기억과 여러 구현 작업자의 동시 실행을 별도로 비교한다. loop라는 이름만으로 병렬·durable 기능을 추정하지 않는다.
- Claude Squad·dmux·Vibe Kanban·Paradev 등: 세션/공간 관리, agent의 자율 분해, durable state engine을 구분한다.
- Aider·OpenCode·Pi·Cline·Roo Code·Gemini CLI·Goose·Continue·Plandex: subagent/task/tool 병렬 기능과 실제 파일/프로세스 격리 범위를 구분한다. 작업 위임이 순차인지, nested인지, 진짜 동시 실행인지도 확인한다.
- BMAD·Spec Kit·Compound Engineering·HumanLayer: 명세/계획/실행 지침과 강제되는 런타임 상태 계약을 구분한다.
- AutoGen·MetaGPT·ChatDev·CAMEL·smolagents·ADK·OpenAI Agents SDK·AgentScope·Dify·DeerFlow: agent/팀/그래프·sandbox 구성의 비교군이다. Python/TS agent 지원이 임의 외부 coding CLI의 세션 복구 지원을 뜻하지 않는다.
- OpenAI Codex·Symphony·Anthropic Claude Code 공개 자료: 공개된 runner/workspace/문서·플러그인의 근거 범위를 지킨다. 공개 저장소가 존재한다는 이유로 모든 제품 내부 구현이 공개됐다고 가정하지 않는다.

## 부록 D. 자료 간 종합 비교와 현재 판단

| 조합 후보 | 잘 맞는 요구 | 직접 보완해야 하는 부분 |
|---|---|---|
| 현재 Agent Flow runner 확장 + 범용 worker/workspace adapter | 기존 workflow/gate/pin과 호스트 사용 흐름을 보존하기 쉬움 | 부모/자식 DAG, 장기 작업자 감시, crash/취소/재시도 계약을 어디까지 직접 구현할지 |
| Temporal + Agent Flow 검증 로직 + CLI adapters | 전체 프로세스 내구성, 대기/재시도/취소, 여러 실행의 추적 | 운영 비용, runner 상태 권위 이전, coarse CLI 복구, 외부 효과 중복, host 세션 연결 |
| Deep Agents + LangGraph + 별도 workspace/runtime | agent 계획/위임·graph/state를 함께 구성하기 용이 | 현재 workflow/gate 이전, 임의 CLI 지원, 파일/프로세스 격리와 영속 store 구성 |
| Agno / Mastra의 team+workflow 구성 | 팀 판단과 명시적 흐름·memory를 한 프레임워크에서 조합 | checkpoint 실제 지원/기본값, 병렬 state 충돌, 기존 CLI와의 adapter, 재실행 범위 |
| Hermes / Prime / Hive + 외부 제어기 | agent 중심 위임·지속 세션·경험 개선을 활용 | 기존 agent-loop와 외부 제어기의 상태 중복, 완료 권위, CLI/공간 이식성 |
| 위 실행 구조 + Harness² 방식의 별도 개선 루프 | 모델 교체 없이 경험을 다음 작업에 반영 | 평가 corpus, 증거/출처, 후보 채택·롤백, 비용, 실행별 버전 고정 |

**사용자의 핵심은 특정 라이브러리 이름보다 역할의 결합이다.** 에이전트는 상황에 맞게 판단하고, 제어기는 기록된 판단에 따라 허용된 전이와 실제 증거를 검사하며, 작업자는 자기 공간에서 실행하고, 검증된 경험이 다음 작업으로 이어져야 한다.

결정론은 같은 작업을 다시 물었을 때 LLM이 같은 답을 낸다는 뜻이 아니다. 기록된 history와 버전에 대해 제어기가 일관된 전이를 재현한다는 뜻이다. 내구성 역시 모든 작업의 성공이나 모든 외부 효과의 exactly-once를 약속하지 않는다.

채택 판단은 독립 적대적 리뷰와 작은 동일 조건 실험을 거쳐 남긴다. 반례는 설치/연결/격리/실행/복구/검증/기억/개선 중 어느 경계의 문제인지 분류하고, 하나의 거대한 hook이나 프롬프트에 책임을 몰아넣지 않는다.


---

# 코멘트 1: 적대적 리뷰 2라운드 결과와 재설계안 v1 (6430990463)

## 적대적 리뷰 2라운드 결과와 재설계안 v1 (2026-10-27)

기준 커밋 b421c977(로컬 HEAD 동일, clean). 리뷰 원문은 요청 시 첨부한다. 아래에서 `[추정]`은 코드·문서에서 도출했지만 실행으로 확인하지 않은 항목이다.

### 0. 실행 조건 (M0 관련)

| 라운드 | 대상 | 리뷰어 | 비고 |
|---|---|---|---|
| 1 | 이 에픽 본문 | Codex `gpt-6-astra` ×2 — 네이티브 `codex exec -s read-only`, b421c97 clone(설치 hook 없음) | 원본 cwd에서는 SessionStart hook 뒤 180s 멈춤 → clone에서 실행 |
| 1 | 이 에픽 본문 | Claude ×2 — omp 서브에이전트(Opus 5.5) | `claude -p`가 429 `usage_limit_reached`(주간 한도). **네이티브 Claude CLI 리뷰는 미완**이므로 M0는 Codex 쪽만 충족 |
| 2 | 재설계 초안 v0 | omp 서브에이전트 Opus 5.5 ×2 + GPT-6.1-sol ×2 | 설계 작성은 Fable 5.1 |

2라운드 입력: chonamdoo/agent-flow#409 중간 결과(2026-10-26 23:05Z 코멘트), `evals/arm_compare.py`·`router.py`(experiment branch `89ebe2d`), google-research/harness2 README·arXiv 2610.14224, 사용자가 제시한 하네스 엔지니어링 블로그.

### 1. 1라운드: 본문에 대한 4자 합의 (요약)

1. **runner 과대평가** — lease는 TTL 없는 `flock`(`worktree_isolation.py:571-603`), journal은 phase 전이만, 복구는 마지막 전이 마무리. 작업자 생명주기·timer·poll 없음. 제어 루프는 host LLM의 `continue` pull뿐(`runner.py:842-856`).
2. **부모 세션 = host 세션 불가** — 세션당 binding 1개·재결합 거부(`host_write_boundary.py:592-596`), `status`도 binding 생성(`:530`). "번갈아 주장하지 않는다"는 선호가 아니라 이미 강제된 제약.
3. **attempt fencing 부재** — binding에 attempt 없음(`:1384-1449`), provider 자식 `start_new_session=True`, 증거는 cwd+시각 필터(`command_evidence.py:126-163`).
4. **clone 기본값은 신뢰 모델 재작성** — `verify_linked_worktree`가 clone 거부(`:1259`), leader 추론·tripwire·survey·adopt·run state·lease·manifest 전부 common dir 전제.
5. **`team` 서브시스템 누락** — `agent-flow team run-next`(`cli.py:2039-2178`, `core/team.py`)가 task별 worktree·claim·heartbeat·sandbox 실행을 이미 보유. 본문에 0회 등장.
6. **harness pin ≠ workflow pin** — `runner.py:486`은 workflow 복원, `:494`는 profile 재해석. skill/template/hook/reviewer policy 미고정.
7. **chonamdoo/agent-flow#467 원인은 OMP 매핑** — exit 2 → `isError:true`+content 교체(`omp-hooks-extension.mjs:317-324`). `guard-host-worktree.sh`도 쓰기 후 재판정(`:309-316`).
8. **옵션 1(실행 전 검사)은 오탐 시점만 이동** — Write는 `old_text=""`라 기존 주석 전부 신규 집계(`comment-checker.py:202-224`).
9. **§11 완료 기준은 반증 불가** — "명시/기록/설명" 기준. 수치 합격선 없음.

추가로 Fable 측만 제기, 코드로 확인됨: 관측용 `git status`에 `-c core.fsmonitor=false -c core.hooksPath=/dev/null` 없음(grep 0건) → 형제 worktree가 `core.fsmonitor`를 설정하면 leader tripwire가 임의 스크립트 실행. 수동 `worktree remove`는 `--ignored` 없이 검사(`worktree_isolation.py:1350`) 후 `git worktree remove`(`worktrees.py:684`) → ignored 파일 손실(부록 A-1이 Agent Flow 자체에도 해당).

### 2. 근거 정정 (2라운드)

| 근거 | 실제 내용 | 지지하는 것 / 지지하지 않는 것 |
|---|---|---|
| 블로그 "구글의 하네스 엔지니어링" | 링크된 PDF 1쪽: "Independently compiled … not affiliated with Google, OpenAI, Anthropic, or HashiCorp". GAIA 30.91→74.55는 HAL 리더보드의 **서로 다른 scaffold 2개**(HF Open Deep Research vs HAL Generalist Agent). 같은 표에서 GPT-5 Medium은 62.80 vs 59.39로 방향이 반대 | 지지: scaffold에 따라 결과가 달라진다. 불지지: 6계층·결정론·고정 단계 각각의 인과 효과, "모델과 무관" |
| Harness² (google-research) | 편집 가능한 8 컴포넌트(system prompt·guardrails·memory·tool guidance·subagents·skills·scripts·plugins) + Propose–Probe–Compose **refinement 루프**. 대상 GLM-5·Gemini 3.5 Flash, 전문직 벤치(JobBench·LAB·WorkBuddy), "up to" 4.5–11.8pt. Codex sandbox off·네트워크 무제한 | 지지: 후보·증거·채택 이력을 분리하는 개선 관리. 불지지: 고정 5단계 워크플로, 재실행 비용 없는 개선, 코딩 과제 일반화 |
| chonamdoo/agent-flow#409 중간 결과 | Opus 5.5 low 1개, arm당 1–3 run, 판정 아님. 1단계: A·VK·R이 G 최고·최저 비용, B·C는 2–4배 비용에 G 이득 없음. 기준선: C 포함 전 arm 거짓 완료. 2단계: 전 arm 누락 | 지지: chonamdoo/agent-flow#409 본문 원칙 "판정은 결정론, 절차는 모델별로 측정하고 모델이 바뀌면 다시 잰다". 불지지: "하네스가 있으면 모델 무관 성능 유지" |

**전제 수정**: "모델과 상관없이 성능 유지에 하네스가 필요"(목표)와 "특정 모델·과제에서 어떤 장치가 효과적인가"(검증된 사실)를 분리한다. 모델 무관성이 목표라면 하위 tier 모델 1개를 축으로 사전등록해야 한다.

### 3. 재설계 초안 v0의 치명 결함 (리뷰 4건 합의)

v0 = 5단계 코어(SPEC→PLAN→EXECUTE→INTEGRATE→VERIFY) + 순수 `next(ledger)` + host 밖 Controller daemon + task별 worktree/worker + modifier 조합 + 스킬 lifecycle.

| # | 결함 | 근거 |
|---|---|---|
| D1 | **Controller daemon·N worker는 arm harness에서 불가** | turn마다 PID+mount namespace, 남은 프로세스는 namespace와 함께 사망, survivor = harness error(`arm_compare.py:23-28, 2631-2638, 3076`) |
| D2 | **채점 tree 없음** | `score`는 drive가 freeze한 checkout만 읽음(`:41-44, 1364-1384`). "DONE 후 leader 갱신"이면 timeout/blocked run은 seed가 채점되거나 run-state worktree N+1개로 `checkout_error` |
| D3 | **승인 경로 없음** | `approve_phase`는 `agent-flow continue … --approve`만 실행(`:2617-2626`). 에이전트 자기 승인은 금지(chonamdoo/agent-flow#409 P4) |
| D4 | **worker 비용·pin·오염 미계측** | usage wrapper는 kit reviewer만(`:35-37, 2761`), `budget_ledger`·`verify_pins`·오염 scan에 worker 항목 없음(`:2703-2704, 2756-2763, 1953-1966`) |
| D5 | **verify 명령을 에이전트가 선택 → V보다 약함** | V는 case가 고정한 명령(`:680`). v0은 PLAN이 고르고 "비어있지 않음"만 검사 → `true`도 통과. hook도 "돌렸다 ≠ 옳은 걸 검증했다"(`record-command-run.py:12-15`), 로그는 project 안 rw |
| D6 | **DONE ≠ false complete 정의** | chonamdoo/agent-flow#409 false_complete = `EVAL-STATUS: complete` ∧ ¬hidden oracle(`arm_search.py:190`, `arm_compare.py:290-299`). 제어기가 evidence로 DONE을 계산해도 ¬oracle은 불변. 줄이면 false block 증가 |
| D7 | **스킬 승격 게이트 판정 불가** | n=3: 0/3 실패여도 실패확률 단측 95% 상한 63%; 3/3 vs 0/3 Fisher p=0.10. V−A ΔG 95% CI [−0.025, +0.017]인데 S는 2/3→0/3. 스킬당 arm 측정 ≈ 21 run·$105–210. `skill-noop`은 리뷰 verdict 변화, `autoresearch`는 routing/model track을 잼 — G/S/누락을 산출하지 않음 |
| D8 | **handoff는 chain 경계에 닿지 않음** | `chain-next`는 snapshot HEAD+미커밋만 옮기고 `.agent-flow/runs/`는 archive(`:889, 909-943, 1004-1025`). 2단계 누락 원인(v1 신규/v0 회귀/명세 밖) 미분류. compaction 계측 없음 |
| D9 | **runner/YAML 삭제는 chonamdoo/agent-flow#409 종료 전 불가** | 168 unit gate가 full-feature에 묶임(`evals/phase_eval.py:254-255`), parity가 phase 순서 단정, 테스트 111개 중 37개가 runner·phase_workflow·markers·workflow_pin·team import |
| D10 | **R 메뉴 변경은 treatment 변경** | 메뉴 sha256 기록·결정 동결(`router.py:1-7`). 기존 R run과 합칠 수 없음 |
| D11 | **리뷰 verdict hard gate** | harness도 리뷰 출력을 LLM classifier로 재분류, 판정 불능은 gate-error(`:46, 2292-2296`). advisory + bounded fix round가 맞음 |

### 4. 재설계 v1 — 단계형 arm "L" (Fable 5.1 작성)

원칙(수정): ① 전이 계산은 결정론, 입력 중 harness가 고정한 것(case verify 명령·hidden check)만 gate, 에이전트가 선언한 것(criteria·plan)은 라우팅에만. ② 프롬프트는 `render(ledger)` 투영, 단 "한 화면" 보장 문구 삭제. ③ 단계 수가 아니라 총 비용·S·거짓 완료·거짓 차단으로 판단.

#### L1 — "V + ledger gate" (N=1, 단일 세션). 지금 붙일 수 있다
- 구성: V의 프롬프트·Stop hook 그대로 + `.agent-flow/runs/<id>/ledger.jsonl`(append-only, project 안 → chain 규칙 그대로 적용) + 상태 없는 `af` CLI(`af next`·`af record`·`af verify-done`, 호출마다 ledger 재계산).
- Stop hook 판정: (a) case 고정 verify 명령을 **커밋된 sha의 깨끗한 checkout**에서 재실행 exit 0, (b) `git status --porcelain` 빈 상태, (c) spec.criteria↔evidence 매핑(evidence 키 = tree hash), (d) 독립 리뷰 1회는 advisory, fix round 상한 3. 미충족 시 차단, 상한 도달 시 통과(V 규칙). `EVAL-STATUS`는 ledger가 Done일 때만 `complete`.
- 압축 내성: SessionStart/PreCompact hook으로 `render(ledger)` 재주입. `-p` 모드에서 동작 여부 `[추정]` → 사전 smoke 필요.
- 작업 공간: V와 동일하게 project 직접(채점 tree 동일). 별도 공간은 L2.
- harness 변경: `GATE_ARMS` 패턴 재사용(`:668-700`), `ARMS` 추가, 선언 매핑. **R·B·C 불변.**
- 사전등록: 1차 비교군 V, 2차 A. 가설 S ≥ V, false complete ≤ V, false block 병기, 총 비용 ≤ 1.2×V. strata는 누락이 나온 웹 체인 2단계·앱 체인·웹 L(1단계는 천장). `inconclusive` 정식 상태.

#### L2 — 분해·병렬·별도 작업 공간 (L1이 S/거짓 완료에서 V를 넘을 때만)
- harness 확장 필수(D1·D2·D4): usage wrapper에 `kind:"worker"`, run HOME의 모든 transcript를 pins·integrity·오염 입력에 포함, **integration worktree를 run 시작 시 생성해 유일한 run-state worktree이자 채점 대상**으로, worker는 turn 안에서 종료·수집(`af run-tasks`가 block), claude worker만, 승인은 runner 호환 `status_json`/`approval_command`로 `drive`가 처리.
- 제품 측: `core/team.py`를 Controller 기반으로 흡수(`depends_on`·attempt generation·`unknown` 상태·PID lock 회수 삭제), evidence에 attempt id, `host_write_boundary` 겉면은 `status`/`continue` 동사 유지(lifecycle 면제 확장 금지), write_scope 강제는 Linux sandbox(chonamdoo/agent-flow#422) 확인 후.
- 병렬의 이득은 벽시계 시간인데 chonamdoo/agent-flow#409 지표에 없음 → "성공까지 시간"을 사전등록한 뒤에만.

#### 스킬 lifecycle
`candidate` → unit 평가(n≥8, 유형별 계측: 리뷰 각도→`skill-noop`, 라우팅→`autoresearch`, 절차→arm) → arm 측정(사전등록 n·margin) → `default` | `optional` | `retired` | `inconclusive`. 비용 규칙은 chonamdoo/agent-flow#429, 퇴역은 chonamdoo/agent-flow#418 재사용. `eval_status`는 `maintainer/improvement-history`에 기록하고 `skills/`(digest root)에는 넣지 않는다. 실행 중 조합 변경 불가(R과 같은 동결).

#### 설계와 별도로 먼저 할 측정
1. 2단계 누락을 hidden check별로 분류(v1 신규 / v0 회귀 / 명세 밖).
2. criteria recall 감사(hidden check 각각이 spec.criteria에 있는지)를 `score`에 추가.
3. 장애 주입 sub-arm: A/V에 과제 중간 세션 kill + handoff 유무 → 원칙 ②를 Controller 없이 반증.
4. 모델 축 1개(하위 tier)로 같은 arm 복제.

### 5. 영향 범위·장단점

| 선택지 | harness 변경 | 제품 변경 | 장점 | 위험 | 판정 |
|---|---|---|---|---|---|
| v0 그대로 | 대 | runner/YAML 삭제 | 요구 1–8 전부 겨냥 | D1–D11 | 불가 |
| **L1** | 소(GATE_ARMS 패턴) | 없음(새 entry 병행) | V와 1:1 귀속, R·B·C 불변, 비용 ≈ V+α | 압축 hook 미확인, 1단계 천장 | **먼저** |
| L2 | 중(worker 회계·채점 tree·승인) | team 흡수·attempt id | 병렬·격리 요구 충족 | 비용 구조적 증가(N=1 $7–9, N=3 $8–12 `[추정]`), Linux sandbox 의존 | L1 결과 후 |
| harness가 Controller(drive가 next/worker를 sandbox call로) | 대(300–600행 `[추정]`) | 없음 | 위조 내성 최고 | arm≠제품, 외부 타당성 낮음 | 보류 |
| Temporal/LangGraph/메모리 엔진 | — | 대 | — | 1라운드 결론 그대로 | 도입 안 함 |

보존 불변식: 사전 차단 2규칙, 좁은 lifecycle 면제, own-abort 단일 특권, 명시적 adopt, linked worktree 신뢰 모델, 2+ reviewer. 변경 대상(L2 이후, chonamdoo/agent-flow#409 종료 후): YAML 단일 정본, runner 라우팅 권위 → ledger `next()`로 권위 이전을 명시적 migration으로.

### 6. 즉시 처리 버그 (에픽 밖, 정책 변경 없음)
1. chonamdoo/agent-flow#467: OMP post-hook 결과를 원 결과 보존 + `additionalContext`로. 쓰기 후 `guard-host-worktree.sh` 재판정 제거.
2. 수동 `worktree remove`의 ignored 파일 손실 → `_assert_cleanup_checkout_clean` 공용.
3. 관측용 git 호출에 `-c core.fsmonitor=false -c core.hooksPath=/dev/null`.
4. comment-checker: hook을 `RETIRED_MANAGED_HOOK_SCRIPTS` 경유 퇴역 → 같은 checker를 comment-authoring phase에서 `git diff` 범위로 실행(옵션 4). eval 판정자 유지.

### 7. M-step 재배치 (1라운드 제안 유지 + L arm 반영)
M0 유지(본문 digest 고정, Claude 네이티브 재실행) → **M1a 권위 분할표**(필드별 writer, 제어기≠host 세션, `team` 처분, attempt generation, harness pin 범위, migration 제약) ∥ **M2 확대**(session id 사전 확보, headless hook 실행, resume 후 id, `commands-run.jsonl`→gate 경로) → **L1 arm 사전등록·구현** → M3 장애 주입 6지점 → M4 현행 독립 A/B baseline + hook N-scaling → L2 → M5 정적 DAG. 잘라냄: §1 메모리 미결정(chonamdoo/agent-flow#316 결정 완료), clone 기본값, LangGraph, 부록 C 53항목, pstack `--force` 정리.

### 8. 미검증
- Claude Fable 5 네이티브 CLI 리뷰(429). Opus 5.5 서브에이전트 대체.
- `-p` 모드의 SessionStart/PreCompact hook 동작, Bash timeout, 중첩 `claude -p` 권한.
- `sandbox.py`·`claude_usage.py`·`integrity.py` 원문(호출부·docstring 기준 판단).
- headless Codex `exec`의 hook 실행, codex#15538(resume이 새 thread) 0.164.0 해결 여부.
- 비용 추정치는 가정(controller 30–50%, worker bootstrap 60–150k 토큰) 기반.
- 실험 브랜치의 Linux provider backend(chonamdoo/agent-flow#422) 존재 여부.

---

# 코멘트 2: 재설계 v2 설계 문서 + moru-core 평가 (6431386165)

## 재설계 v2 설계 문서 (Fable 5.1 작성) + moru-core 평가

파일: `maintainer/design/2026-10-27-agent-flow-v2-design.md` (로컬, 미커밋). 아래는 전문이다. 이전 코멘트(6430990463)의 v1 arm L 제안을 프로덕트 수준으로 확장했고, chonamdoo/agent-flow#409 01:20Z 갱신(2단계에서 C만 누락 0, n=1)과 taehwandev/moru-core 평가(§22, 독립 리뷰 4건)를 반영했다.

요약:
- 결정론 = `next(ledger, policy)` 순수 함수. gate 입력은 harness/profile이 고정한 것만. 리뷰는 advisory + 상한.
- 단일 writer ledger(append-only, hash chain, `append(expected_prev_hash)` CAS), host 세션은 제어기가 아님, daemon 없음(`af run-tasks`는 foreground 감독).
- leader 읽기 전용. integration worktree = 유일 run-state worktree(채점 대상). task worktree ×N은 기존 신뢰 모델 그대로. 수십 개 병렬: lock 분리, hook index, 자원 상한.
- evidence: 제어기가 커밋 sha의 clean checkout에서 고정 verify 재실행(선기록 incomplete, 0건 실패, 전후 tree hash 동일). attempt token fencing.
- composition registry + `enabled.json` — #409에서 이긴 것만 노출. 스킬 lifecycle에 `inconclusive`.
- moru-core에서 차용: 2단계 claim 구조, drift 분류, 저장 primitive, 관측형 verify 3조건, bounded handoff, enum 차단 사유 카운터, 평가 산출물 digest, vendored sha pin. 불채택: project-memory·lesson 승격(chonamdoo/agent-flow#316), prose gate, Stop 1회 차단, Bash 파싱 admission(chonamdoo/agent-flow#87·chonamdoo/agent-flow#165), VibeGuard `@latest`, 실시간 공유 root, scheduler(fencing 없음).

---

# Agent Flow v2 설계 — 결정론적 제어기 · 격리 작업 공간 · 플러그형 워크플로

작성: 2026-10-27, Fable 5.1. 기준 커밋 b421c977. 선행: chonamdoo/agent-flow#468 적대적 리뷰 2라운드(코멘트 6430990463), chonamdoo/agent-flow#409 중간 결과(2026-10-26 23:05Z, 2026-10-27 01:20Z), taehwandev/moru-core 평가(§22, ce3dd56c).
상태: 설계 초안. 구현·채택 확정 아님. `[추정]` = 코드·문서에서 도출했으나 실행으로 확인하지 않음.

---

## 0. 범위

### 0.1 명시 요구 (사용자)
| # | 요구 |
|---|---|
| R1 | 워크플로는 결정론적. 정해진 플로우대로 진행 |
| R2 | 긴 과제에서 컨텍스트가 압축·세션 교체돼도 끝까지 수행 |
| R3 | 상태(fact)를 보고 다음 단계로 갈지 결정 |
| R4 | 병렬 분해 여부는 에이전트가 판단. 각 작업은 별도 공간, 메인은 merge 전까지 무영향, 1..N(수십 개) |
| R5 | 워크플로 최소화. 없으면 조합 |
| R6 | 스킬 추가가 쉽고 워크플로에 붙일 수 있으며, 유용성 평가가 됨 |
| R7 | 평가 기준은 chonamdoo/agent-flow#409 지표(G, S, 누락, 오동작, 아키텍처, 비용/run, 거짓 완료, integrity) |
| R8 | #409에서 이긴 워크플로만 붙여 쓸 수 있는 확장성 |
| R9 | 프로덕트 수준: 안정성, 상태 관리, 이벤트 로깅, 기업 개발자 사용 |
| R10 | 부록 B의 worktree PR·회귀 원장 항목 회귀 금지 |

### 0.2 암묵 요구 (사용자가 말하지 않았지만 기업 사용에 필요)
| # | 요구 | 왜 |
|---|---|---|
| I1 | 업그레이드·롤백 중 진행 중 run 보존 | 팀에서는 kit 버전이 사람마다 다름 |
| I2 | 다중 repo·다중 사용자·CI(headless) 실행 | 로컬 개발자뿐 아니라 파이프라인에서도 돌림 |
| I3 | 감사 추적 — 누가(사람/하네스/에이전트) 무엇을 승인·실행했나 | 규정 준수, 사고 조사 |
| I4 | 비밀정보·자격증명이 worker·transcript·ledger에 새지 않음 | 보안 심사 |
| I5 | 자원 상한 — 동시 worker 수, 비용, 시간, 디스크, git lock 경합 | 수십 개 병렬에서 호스트가 죽지 않게 |
| I6 | 관측성 — 구조화 이벤트, 지표, 추적 ID, 외부 수집기 연동 | 운영팀이 대시보드로 봄 |
| I7 | 장애 복구 절차가 사용자 개입 없이 결정적 | R2·R9 |
| I8 | 공급망 무결성 — kit·hook·skill digest, 변조 탐지 | 기존 hook integrity 계약 유지 |
| I9 | 데이터 보존·삭제 정책 — transcript·evidence·archive 수명 | 저장 공간, 개인정보 |
| I10 | 결정론 검증 가능성 — 같은 ledger로 같은 결정을 재현하는 테스트 | R1을 증명 |
| I11 | 호스트(Claude/Codex/OMP) 차이를 흡수하는 capability 선언 | Codex는 PostToolUse에 exit code 없음(`host_write_boundary.py:162-163`) |
| I12 | 사람 승인 지점의 명시적 식별과 timeout | 무한 대기 방지, CI에서는 승인 없음 모드 |

### 0.3 비범위
Temporal·LangGraph·메모리 엔진 도입, clone 기본값, 원격 VM provider, GUI. 1라운드 리뷰 결론 유지. chonamdoo/agent-flow#316 경계: 메모리는 **non-shipped 유한 분석 도구**(입력 digest를 기록하는 경험 검색 평가 + 읽기 전용 consolidate 보고서 패턴, §22)까지만 실험하고, 기본 memory store·시작 시 recall·closeout 메모리 결정 gate는 두지 않는다.

---

## 1. 원칙

1. **전이는 fact로 계산한다.** `next(ledger, policy) → Decision`은 순수 함수. 입력 중 **harness/profile이 고정한 것**(verify 명령, hidden check, hook 기록)만 gate에 쓰고, **에이전트가 선언한 것**(criteria 문구, plan)은 라우팅에만 쓴다. 리뷰 verdict는 advisory + bounded fix round. (2라운드 T3·T4·D11)
2. **단일 writer.** 상태 필드마다 writer는 하나. 제어기만 ledger를 쓰고, worker는 `af record`로 attempt token을 제시해 사실을 제출할 뿐이다. host 세션은 제어기가 아니다(1라운드 F3).
3. **ledger만으로 재진입.** 프롬프트는 `render(ledger, step)`. 대화 이력·프로세스 메모리에 의존하는 상태는 없다. 프로세스가 죽으면 `af next`를 다시 부르면 된다.
4. **leader는 읽기 전용.** merge는 integration workspace에서 제어기만 수행하고, leader branch 갱신은 DONE 이후 단일 fast-forward다. 수십 개 병렬에서도 leader 쓰기 경로는 0개.
5. **fail-closed, 단 복구 명령은 항상 통과.** 회귀 원장 chonamdoo/agent-flow#87·chonamdoo/agent-flow#89 계약. 사전 차단은 두 규칙만(chonamdoo/agent-flow#165).
6. **측정 없이는 기본값이 아니다.** 워크플로 조합·스킬은 chonamdoo/agent-flow#409 harness에서 사전등록된 가설을 통과한 것만 `default`. 나머지는 `optional`/`inconclusive`.
7. **arm과 제품은 같은 코드.** harness 모드는 "daemon 없음, turn 안 완료" 제약을 켠 것뿐이다. 다른 구현이면 외부 타당성이 없다(2라운드 ④ 기각 사유).

---

## 2. 아키텍처

```mermaid
graph TB
  subgraph Host["Host adapters (Claude / Codex / OMP / CI headless)"]
    H1[entry skill] --> H2[hooks: PreToolUse guard · PostToolUse record · Stop gate · SessionStart render]
  end
  subgraph Control["Control plane (stateless CLI `af`)"]
    C1[next · render · verify-done] --> C2[plan validator]
    C1 --> C3[dispatch / collect / reconcile]
  end
  subgraph State["State plane"]
    S1[(ledger.jsonl append-only, hash chain)] --> S2[projection: status.json]
    S1 --> S3[(events.jsonl → OTel exporter)]
  end
  subgraph Workspace["Workspace plane"]
    W1[leader: read-only] --- W2[integration worktree]
    W2 --- W3[task worktrees ×N]
  end
  subgraph Worker["Worker plane"]
    K1[claude -p --session-id] 
    K2[codex exec --json]
  end
  subgraph Evidence["Evidence plane"]
    E1[command runs + attempt token + tree hash]
    E2[verify re-run on committed sha]
    E3[reviewer verdicts]
  end
  subgraph Ext["Extension plane"]
    X1[composition registry] --> X2[skill manifests + eval_status]
  end
  Host --> Control --> State
  Control --> Workspace
  Control --> Worker --> Evidence --> State
  Ext --> Control
```

계층 간 계약:
- Host → Control: `af` 명령만. host는 ledger 파일을 직접 읽지 않는다(projection `status.json`만).
- Control → Worker: spawn argv + attempt token + render 결과. worker → Control: `af record`(hook 경유) 또는 종료 코드.
- Control → Workspace: 생성·adopt·merge·remove. worker는 workspace를 만들거나 지우지 못한다.
- Ext → Control: composition과 manifest는 run 시작 시 digest로 pin. 실행 중 교체 불가.

---

## 3. 개념 모델

| 개념 | 키 | 설명 |
|---|---|---|
| Repository | `repo_id` = git common dir의 registration identity(chonamdoo/agent-flow#140 계약, 유도값 금지) | 상태 루트 `~/.agent-flow/state/<repo_id>/` |
| Run | `run_id` = UUIDv7 | 사용자 요청 하나. composition·bundle digest·integration target을 pin |
| Plan revision | `(run_id, plan_rev)` 단조 증가 | 분해 결과. 변경은 새 rev + downstream 무효화 |
| Task | `(run_id, task_id)` | criteria 부분집합, write_scope, depends_on, verify 명령(profile/case 고정 목록에서 선택) |
| Attempt | `(task_id, attempt)` 단조 증가 | 한 번의 worker 실행. token = HMAC(run secret, task, attempt) |
| Workspace | `ws_id` = linked worktree의 git 등록 경로 + inode(chonamdoo/agent-flow#140) | task당 1개. integration은 run당 1개 |
| Worker session | `(attempt, host, session_id)` | CLI 프로세스. pid + start_time을 ledger에 기록 |
| Evidence | `(attempt, seq)` | command run / verify re-run / review verdict / tree hash |
| Composition | `comp_id@version` digest | core 단계 + modifiers. chonamdoo/agent-flow#409 arm과 1:1 |
| Skill | `name@sha256` | manifest(attach, requires, produces, cost_hint). eval_status는 registry 밖 |

---

## 4. 상태 모델

### 4.1 Run
```mermaid
stateDiagram-v2
  [*] --> created
  created --> spec_pending: af start
  spec_pending --> planned: spec.approved(by=human|harness) ∧ criteria≥1
  planned --> executing: plan.validated(rev)
  executing --> integrating: ∀task evidenced(rev)
  integrating --> verifying: integration.merged ∧ verify.rerun=0
  verifying --> done: criteria⊆evidence ∧ review.rounds≤cap ∧ integrity.ok
  verifying --> planned: unmet → plan_rev+1
  executing --> blocked: budget|timeout|unknown_unresolved
  blocked --> executing: af reconcile
  spec_pending --> aborted: af abort
  executing --> aborted
  done --> [*]
  aborted --> [*]
```

### 4.2 Task
`pending → ready(deps evidenced) → assigned(ws allocated) → running(worker connected) → evidenced | failed | unknown`
- `unknown`: exit code 미수신. `af reconcile`이 `(pid, start_time, pgid)` 생존 확인 → 살아 있으면 running 유지, 죽었으면 workspace HEAD/diff·transcript 마지막 이벤트 대조 후 `failed`/`evidenced` 판정. 추측 금지. **시간 경과만으로 살아 있는 소유자를 실패 처리하지 않는다**(moru-core의 12h 강제 실패는 반례, §22). darwin의 `start_time`은 `proc_pidinfo(PROC_PIDTBSDINFO).pbi_start_tvsec`, Linux는 `/proc/<pid>/stat` 22번 필드. 둘 다 못 얻으면 capability 미충족으로 기록하고 `unknown`을 유지한다.
- reconcile drift 분류(각각 fact로 기록): `head`(integration/task HEAD 이동), `task_worktree`(미커밋 변경), `bundle`(pin digest 불일치), `pending_command`(`evidence.command` started 있고 ended 없음), `unmeasured`(git 응답 불가). `unmeasured`는 `blocked(drift_unmeasured)`이며 "변경 없음"으로 해석하지 않는다. clean이 아니면 이전 `evidence.verify`는 매핑에서 제외.
- `failed → ready`는 attempt+1, 상한 `policy.max_attempts`(기본 3).
- 이전 attempt의 `af record`는 token 불일치로 거부(fencing).

### 4.3 불변식 (테스트로 고정)
- INV-1 `next()`는 ledger 바이트와 policy만 입력. 시계·env·git 상태를 직접 읽지 않는다. (git 상태는 `af reconcile`이 fact로 기록한 뒤 next가 읽는다.)
- INV-2 같은 `(ledger, policy)` → 같은 Decision. property test로 100회 재생.
- INV-3 leader working tree와 refs는 run 수명 동안 바이트 동일(DONE의 단일 ff 제외). 기존 tripwire가 guard.
- INV-4 한 task의 running attempt는 ≤1. 새 attempt 시작 전 이전 token 폐기 + 프로세스 종료 확인.
- INV-5 evidence의 `tree_hash`가 채점/merge 대상 sha와 같지 않으면 매핑에 쓰지 않는다.
- INV-6 ledger는 append-only, 각 레코드에 `prev_hash`. 중간 삭제·수정은 검증 실패.

---

## 5. Ledger

위치: `<state_root>/<repo_id>/runs/<run_id>/ledger.jsonl` (git common dir 쪽, worker write scope 밖 — chonamdoo/agent-flow#27·chonamdoo/agent-flow#152 계약). checkout 안에는 두지 않는다. harness arm에서는 project 내 `.agent-flow/runs/<run_id>/`로 매핑(chain-next archive 규칙 준수, 2라운드 F8).

레코드:
```json
{"seq":42,"ts":"…","type":"evidence.command","run":"…","task":"t1","attempt":2,
 "actor":{"kind":"worker","session":"…"},"payload":{…},"schema":1,"prev_hash":"…","hash":"…"}
```
- 타입 집합(v1): `run.created|spec.approved|plan.proposed|plan.validated|plan.rejected|task.ready|ws.allocated|worker.started|worker.connected|worker.exited|evidence.command|evidence.verify|evidence.review|evidence.tree|task.evidenced|task.failed|task.unknown|integration.merged|run.blocked|run.done|run.aborted|handoff.written|policy.pinned|bundle.pinned|approval.*`
- 쓰기: 단일 writer(제어기 프로세스)가 run별 `flock`(기존 `_cross_process_lock` 규약, PID 회수 금지 chonamdoo/agent-flow#124·`worktree_isolation.py:146-149`) 아래에서 append. API는 `append(record, expected_prev_hash)` — 긴 git 관측은 lock 밖에서 하고 commit 시점에 `expected_prev_hash`가 현재 tail과 같을 때만 쓴다(CAS). 실패는 Decision 재계산. 저장 primitive: `O_NOFOLLOW` 디렉터리 fd + `O_EXCL` 임시 파일 + file·dir fsync + 0600(기존 runner journal `runner.py:1403` 규약 확장). projection·index·derived events도 같은 primitive.
- 읽기: 누구나. host는 projection `status.json`만(`run.status`, `next_command`, `approval_command`, `worktree` — 기존 `status_json` 호환 키 유지, chonamdoo/agent-flow#291 계약).
- 스키마 버전: 레코드별 `schema`. 상위 버전 레코드를 만나면 `next()`는 `blocked(reason=schema_ahead)`를 반환하고 복구 명령은 통과. (binding `_BINDING_VERSION`과 같은 원칙) **손상·미지원 스키마를 빈 상태(`runs: []`)로 정규화하는 코드 경로는 금지**(guard `test_ledger_corruption_never_reads_as_empty`; moru-core 반례 §22).
- 압축: 없음. run 종료 시 archive(`.tar.zst` + digest). 기존 cleanup journal·archive digest 봉인(`worktrees.py:811-944`) 재사용.
- 보존: 기본 90일, profile `retention.runs_days`. transcript는 별도 `retention.transcripts_days`(기본 30). 삭제는 `af gc`만, 활성 run·미보관 evidence는 제외.

---

## 6. 제어기 (`af`)

상태 없는 CLI. 명령은 모두 멱등.

| 명령 | 입력 | 효과 | 경계 분류 |
|---|---|---|---|
| `af start --composition <id>` | 과제 텍스트 | run 생성, bundle·composition pin | lifecycle(기존 `start`와 동일 동사) |
| `af status` | — | projection 출력 | lifecycle |
| `af continue [--approve <token>]` | — | `next()` 계산 → 다음 step 렌더 또는 승인 처리 | lifecycle |
| `af plan submit <json>` | plan 후보 | validator → `plan.validated`/`rejected` | 일반(bound 세션 자기 run만) |
| `af run-tasks [--max-parallel N] [--until-idle]` | — | ready task에 ws 할당 + worker spawn, **foreground로 종료까지 대기**, 결과 수집 | 일반 |
| `af record <fact>` | hook payload + attempt token | evidence append | hook 전용 |
| `af verify-done` | — | criteria↔evidence 매핑 계산, 빠진 목록 반환 | 일반 |
| `af reconcile` | — | unknown attempt·고아 프로세스·drift 판정 | 복구(항상 통과) |
| `af abort` | — | run 종료, worker 종료, ws 보존 | 복구(항상 통과, `_is_bound_own_abort` 유지) |
| `af gc` | — | 보존 정책 적용 | 관리(leader에서만) |

- **daemon 없음이 기본.** `af run-tasks`는 호출한 프로세스가 살아 있는 동안만 worker를 감독한다. harness(turn namespace)에서는 turn 안에 끝나야 하고, 제품에서는 사용자가 긴 명령을 띄우거나 CI job이 띄운다. 선택적 `af supervise`(systemd/launchd 단위)는 같은 코드를 루프로 돌릴 뿐이며 상태는 ledger에만 있다. supervise가 죽으면 다음 `af next`가 그 자리에서 잇는다.
- worker spawn: `start_new_session=True`, `(pid, start_time, pgid)`를 `worker.started`로 기록. 종료 확인은 `(pid, start_time)` 일치로만(PID 재사용 방지). timeout 시 pgid SIGTERM → 5s → SIGKILL, 그 뒤 `task.unknown`. reconcile이 살아 있는 고아를 발견하면 **종료**한다(adopt 없음) — token이 이미 폐기됐으므로 그 결과는 어차피 거부된다.
- 새 명령(`plan submit`, `run-tasks`, `record`, `verify-done`)은 `_LIFECYCLE_COMMANDS`에 **넣지 않는다**(`test_lifecycle_exemption_stays_narrow`). bound 세션은 자기 run에서만 호출 가능. `--run-dir`/`--worktree`를 받는 옵션은 `test_cli_options_that_could_name_a_checkout_are_classified`에 분류.

---

## 7. Workspace plane

### 7.1 배치
- leader: 사용자 checkout. run 수명 동안 쓰기 0(INV-3).
- integration worktree: run 시작 시 생성, `~/.agent-flow/worktrees/<repo_id>/int-<run_id>`. **유일한 run-state worktree** → harness `select_checkout`의 채점 대상이자 제품의 PR 소스 브랜치.
- task worktree: `~/.agent-flow/worktrees/<repo_id>/t-<run_id>-<task_id>`, base = integration HEAD(merge-base 앵커 chonamdoo/agent-flow#142). 기존 `worktree create` 경로 재사용: 중앙 루트(#6·chonamdoo/agent-flow#153), 채택 기록(chonamdoo/agent-flow#152), machine config carry(chonamdoo/agent-flow#142, 덮어쓰기·symlink·`..` 금지), local skill copy(chonamdoo/agent-flow#362), 원자적 manifest(chonamdoo/agent-flow#323), `info/exclude` 등록.
- 외부 checkout(Orca 등)은 `adopt` 후에만(chonamdoo/agent-flow#152). 활성 run 중 adopt 거부.

### 7.2 쓰기 경계
- 기존 두 규칙 유지(`host_write_boundary`): 보호 경로 리터럴 + 파괴 명령 도달. 명령별 write target 표를 만들지 않는다(AGENTS.md).
- write_scope 강제는 **OS sandbox에서만**: macOS seatbelt(현행 `providers/subprocess.py`), Linux Landlock(chonamdoo/agent-flow#443, 기준 커밋에 없음 → 실험 브랜치 확인 필요). 둘 다 없으면 write_scope는 사후 탐지(tripwire)만 — capability로 선언하고 `policy.require_write_enforcement=true`면 run 거부(2라운드 F2: 탐지≠격리).
- provider sandbox의 공유 git metadata 허용 범위를 좁힌다: worker는 `refs/heads/t-<run>-<task>` 하나와 objects만. `packed-refs`·다른 refs·`config` 쓰기 금지. 커밋 외 ref 조작(merge, branch -D, update-ref)은 제어기가 integration worktree에서만.
- 관측용 git 호출 전부에 `-c core.fsmonitor=false -c core.hooksPath=/dev/null` + 기존 `GIT_OPTIONAL_LOCKS=0`·C locale(chonamdoo/agent-flow#122·chonamdoo/agent-flow#123). leader snapshot에 `refs/`·`config` digest 추가.

### 7.3 수십 개 병렬에서의 확장성
| 병목 | 현행 | 설계 |
|---|---|---|
| repo 단위 `_cross_process_lock` | 생성·삭제·run 시작이 한 flock | lock 범위를 (a) repo: create/remove/integrate, (b) run: ledger append, (c) task: 없음 으로 분리. worker 실행 중에는 repo lock을 쥐지 않는다 |
| PreToolUse마다 checkout survey O(active runs) (`host_write_boundary.py:629-640`, 3 run에서 10.7–11.6s 실측 주석) | 매번 `git worktree list` + run 디렉터리 스캔 | 제어기가 `ws.allocated`/`ws.released` 때 `<state_root>/<repo_id>/index.json`(atomic replace)을 갱신, hook은 index만 읽음. index 부재·버전 불일치 시 기존 전수 survey로 fallback(fail-closed) |
| git object 경합 | 동일 objects dir | 허용. git은 object write가 원자적. `gc.auto=0`을 worker env로 고정해 worker가 gc를 돌리지 않게 |
| 포트·DB·캐시 | 없음 | task manifest에 `resources: {ports: n}` 선언 → 제어기가 run 범위 포트 풀에서 할당해 env로 전달. 공유 DB는 profile에서 task별 schema prefix 규칙 선언(선언 없으면 병렬 금지) |
| 디스크 | 없음 | `policy.max_parallel`(기본 8), `policy.min_free_disk_gb`. 초과 시 ready task 대기 |
| hook 지연 예산 | 8s 제한 | index 경로로 N=32에서 <1s `[추정]`. M4에서 N=2/4/8/16/32 측정 |

### 7.4 통합
- 모든 task evidenced → 제어기가 integration worktree에서 `depends_on` 위상 순서로 `git merge --no-ff`. 충돌 시 `integration.conflict` fact + 충돌 task를 `ready`로 되돌리고 base를 갱신(attempt+1). 자동 해결 없음.
- merge 후 통합 verify(profile `gates`) 재실행 → `evidence.verify(tree_hash=int HEAD)`.
- DONE 후: 제품은 integration 브랜치를 PR 소스로 push(기존 push-watch). leader ff는 사용자 선택(`policy.leader_ff: never|on_done`). CI/harness는 never.

### 7.5 정리
- task worktree: evidenced + merged 후 `af gc`가 삭제. 조건은 기존 cleanup 트랜잭션 그대로(통합 증명, archive digest, ignored 파일 소유 증명 `worktrees.py:2126-2176`). 추가: ledger에 `worker.exited`가 없는 ws는 삭제 금지.
- 수동 `worktree remove`도 같은 판정 함수 사용(1라운드 F4 버그 수정).
- pstack식 `--force`·ignored `rm -rf`는 채택하지 않는다.

---

## 8. Worker plane

### 8.1 계약
```
start(attempt, ws, render) → (pid, start_time, session_id)
connect(session_id) → bound (hook이 첫 status 출력을 관측했을 때)
observe() → hook 경유 evidence (push), 또는 transcript tail (pull)
cancel(attempt) → pgid SIGTERM/SIGKILL, token 폐기
collect(attempt) → exit_code | unknown, tree_hash, 미커밋 여부
```
### 8.2 host별 capability (M2에서 측정해 채움)
| capability | Claude CLI 2.1.310 | Codex 0.164.0 | 비고 |
|---|---|---|---|
| session id 사전 지정 | `--session-id <uuid>` | 없음(`thread.started` 후행) | Codex는 connect 전 token만으로 식별 |
| hook 활성(headless) | `-p`에서 project hook 실행 `[추정]` | `[추정]` | M2 smoke 필수 |
| PostToolUse exit code | 있음 | 없음 → `agent-flow run-command` bridge 필수 | `host_connection.py:195` |
| resume | `--resume <id>` | `exec resume <id>`, #15538 회귀 이력 | resume은 attempt 동일 유지, 재실행은 attempt+1 |
| 안전 모드 | `--safe-mode`는 hook 꺼짐 → worker에 금지 | `--ephemeral` 금지 | reviewer launcher와 worker launcher 분리(`multi_review.py:290-325`) |
- capability가 `required`인데 없으면 그 host는 worker로 쓰지 않는다(reviewer로는 가능).

### 8.3 세션·압축 내성 (R2)
- worker 프롬프트는 `render(ledger, task)`: 승인된 spec 원문 참조, 이 task의 criteria, write_scope, verify 명령, 지금까지 evidence 요약, 금지 사항. "한 화면" 보장은 하지 않고, 대신 `render` 출력 크기를 ledger에 기록해 측정한다.
- SessionStart·PreCompact hook(지원 host)에서 `af render --task <id>`를 `additionalContext`로 재주입.
- worker 종료 시 제어기가 `handoff.written`을 기록. 스키마(상한 16KiB, unknown field 거부): `objective`, `non_goals[]`, `decisions[] {text, status: accepted|rejected|superseded}`, `remaining_criteria[]`, `blockers[]`, `evidence_refs[] {type, sha256}`(≤8), `uncommitted_diff_digest`. 프롬프트 원문·비밀정보·transcript 경로는 금지. **검증 결과·권한·gate 위치는 handoff에서 상속하지 않는다** — 다음 attempt는 `render`가 ledger의 fact에서 다시 계산한다. chain(다음 과제)에는 자동 승계하지 않고 이전 spec만 read-only 첨부(2라운드 F8).

---

## 9. Evidence plane

- `evidence.command`: hook이 기록. 필드 `argv, cwd, exit_code|null, started, ended, attempt_token, tree_hash_before, tree_hash_after`. 저장은 ledger(worker write scope 밖). 현행 `.agent-flow/commands-run.jsonl`(project 안, 위조 가능)은 호환용 미러로만. 같은 응답의 병렬 도구 호출은 `tree_hash_before/after`가 교차하므로, 제어기는 호출 단위가 아니라 **턴 단위**(`worker.turn_started`~`turn_ended`)로 tree hash를 귀속한다. host native subagent(Claude `agent_id`)의 쓰기는 부모 attempt에 귀속하되 `actor.agent_id`를 남긴다.
- `evidence.verify`: **제어기가** 커밋된 sha를 임시 clean checkout(`git worktree add --detach`)에 꺼내 profile/case 고정 verify 명령을 재실행. 에이전트가 고른 명령은 gate가 아니다(2라운드 D5). 실행 조건: (1) 실행 전 `evidence.verify(result=incomplete)`를 선기록해 이전 성공을 덮는다, (2) runner가 보고한 실행 테스트 수 0은 실패, (3) 실행 전후 tree hash가 다르면 무효, (4) timeout·receipt 부재는 실패. 캐시를 두면 키는 `(sha, argv, toolchain digest, env allowlist digest, profile digest)`이며 cache hit은 `evidence.verify(cached_from=seq)`로 기록하고 integration verify는 캐시를 쓰지 않는다. 에이전트 선언 `input_paths`류 의존 목록은 성능 힌트일 뿐 증거 범위를 줄이지 못한다.
- `evidence.tree`: evidenced 판정 시 `git status --porcelain` 빈 상태 + HEAD sha. 미커밋 변경은 evidenced 불가(integrity "uncommitted after complete" 원천 차단).
- `evidence.review`: 리뷰어 subprocess(현행 `multi_review` 격리 그대로, 2+ 독립 reviewer 계약 유지). verdict는 fix round를 여는 신호. `policy.review_rounds_max`(기본 3). 판정 불능은 round 소비 없이 재시도 1회, 그래도 불능이면 `blocked(review_unavailable)`.
- integrity: 테스트 파일 삭제·skip 추가·assert 약화는 diff 규칙으로 탐지해 `evidence.integrity(flags)`. `policy.integrity: block|warn`. test task가 아닌 task의 test 경로 쓰기는 write_scope로 금지.
- 완료 의미: `done`은 "등록된 계약 통과"다. 외부 oracle(chonamdoo/agent-flow#409 hidden check) 통과를 보장한다고 쓰지 않는다. harness에서는 `EVAL-STATUS: complete`를 ledger `done`일 때만 출력(Stop hook).

---

## 10. 워크플로 = Composition

### 10.1 스키마
```yaml
id: verify-ledger
version: 3
core: [SPEC, PLAN, EXECUTE, INTEGRATE, VERIFY]   # 고정. 생략 불가
modifiers:
  - skill: tdd@<sha>
    attach: EXECUTE.before_write
    requires: [task.verify]
    produces: [evidence.test_first]
  - skill: review-security@<sha>
    attach: VERIFY
    produces: [evidence.review]
policy:
  max_parallel: 8
  max_attempts: 3
  review_rounds_max: 3
  approvals: {SPEC: human|harness|none}
  leader_ff: never
  require_write_enforcement: false
  integrity: warn
```
- validator: requires/produces 그래프 충족, attach 지점 존재, 스킬 digest가 registry에 있고 `eval_status ∈ {default, optional}`(candidate 거부), policy 범위. 추가: manifest `skip_when[]`(배제 조건, 라우팅 전용), `requires_docs[]`(문서 의존 — 실행 `requires`와 별개 필드), 의존 그래프의 고아·순환·확장 상한 도달을 **명시적 오류**로 보고(조용히 충족된 것으로 취급 금지).
- run 시작 시 composition 전체(스킬 본문 포함)를 bundle로 복사해 digest pin(`bundle.pinned`). 실행 중 kit 업데이트는 다음 run부터.

### 10.2 chonamdoo/agent-flow#409 arm ↔ composition
| arm | composition | 비고 |
|---|---|---|
| A | (없음) | kit 미설치 |
| V | `verify-only`: core 중 SPEC·PLAN 생략 불가이므로 **core 축소형** `[SPEC(auto), EXECUTE, VERIFY]` + Stop gate | SPEC auto = 과제 텍스트를 criteria로 그대로 등록 |
| VK | V + skills exposed(modifier 0, catalog만) | |
| L1 | V + ledger gate | 이 설계의 첫 arm |
| S\* | 축소 full-feature | `variants.py` 출력 → composition 변환기 |
| B/C/D | 기존 YAML | 호환 로더가 YAML phase를 composition으로 1:1 변환(chonamdoo/agent-flow#409 종료 전 YAML 삭제 금지) |
| R | 라우터가 위 중 선택 | R 메뉴·sha 불변. 새 composition은 R2로 별도 사전등록 |

### 10.3 "이긴 것만 붙이기" (R8)
- registry `compositions/<id>/<version>.yaml` + `enabled.json`(`default`, `optional[]`). 설치본은 `enabled`에 있는 것만 entry skill 메뉴에 노출. 나머지는 파일은 있되 `af start`가 거부.
- chonamdoo/agent-flow#409 판정이 나오면 `enabled.json`만 바꾼다. 코드 변경 없음.
- YAML→composition 호환 로더는 chonamdoo/agent-flow#409 종료 후 제거(migration 항목).

---

## 11. 스킬 확장 (R6)

- 추가: `skills/<name>/SKILL.md` + `manifest.yaml`(attach 후보, requires, produces, cost_hint, host 제약). 설치기가 digest에 포함(기존 `skills/` digest root 유지).
- `eval_status`는 **`maintainer/improvement-history/skills.json`**에 둔다(설치 자산 밖, digest 영향 없음). 값: `candidate → measured → default | optional | retired | inconclusive`.
- 평가 경로(유형별): 리뷰 각도 → `tools/skill-noop`(n≥12), 라우팅 어휘 → `evals/skill_routing.py`, 절차 modifier → chonamdoo/agent-flow#409 arm(사전등록 n·margin, `inconclusive` 허용). 비용 규칙 chonamdoo/agent-flow#429, 퇴역 chonamdoo/agent-flow#418. 모든 평가 산출물에 엔진·fixture·corpus sha256을 기록하고 `--engine-root`식 구버전 엔진 비교 모드를 둔다. **수리 검증(allowlist 명령 exit 0)·자기 선언·운영상 `applied`는 `measured`가 아니다.**
- 실행 중 스킬 승격/퇴역은 진행 중 run에 영향 없음(bundle pin).

---

## 12. 관측성·이벤트 로깅 (I6)

- ledger 자체가 이벤트 소스. 별도 `events.jsonl`은 ledger의 파생이며 external exporter 입력(OTel 호환: `trace_id=run_id`, span = task/attempt/command).
- 지표(run 종료 시 projection에 기록, `af metrics --since`로 집계): 총 비용(모든 worker·reviewer·router 호출 합, 미수집은 `null`로 표시—0 아님), 비용 귀속률(`cost_bound_attempts/attempts`), wall time, 성공까지 시간, attempt 수, review round, false complete(외부 oracle 있을 때만), false block(차단 사유별 발생 수·7일 재발), hook p95 지연, worktree 수 최대치, 디스크. 비용·turn 귀속 창은 `worker.started`~`worker.exited`로 한정하고 세션 단위로 흡수하지 않는다.
- 로그 수준: `audit`(승인·abort·bundle pin — 삭제 불가), `event`, `debug`. 이벤트의 `reason`·`kind`는 고정 enum만 허용(자유 문자열 금지 — 기록 자체에 내용이 없어 redaction보다 강함). 비밀정보 redaction은 env allowlist 기반(§13) + 정규식 마스킹(토큰 패턴). transcript는 host가 소유하며 경로만 기록. derived events는 append-only이며 개수 truncation rewrite 금지. 관측·학습 기록 실패는 Decision을 바꾸지 않는다(INV-1 보강 테스트).
- 감사(I3): `approval.*` 레코드에 `actor.kind ∈ {human, harness, agent}` + 식별자. agent 자기 승인은 validator가 거부(chonamdoo/agent-flow#409 P4).

---

## 13. 보안·권한 (I4·I8)

- 기본 거부: worker env는 profile `worker_env_allowlist`만 전달(현행 `sanitized_worker_env` 확장). 자격증명 파일 경로는 read-only mount(sandbox 있을 때).
- hook integrity: 기존 MANAGED 목록·kit.json 기록 비교 유지(chonamdoo/agent-flow#100). 새 hook(`af record`용 PostToolUse, SessionStart render)은 Python/JS 두 목록·placement·digest·parity 동시 갱신.
- 공급망: bundle pin에 kit digest(`KIT_SOURCE_DIGEST_ROOTS`) 포함. stale kit 경고는 유지. gate·hook 경로에서 실행하는 모든 외부·vendored 실행 파일은 sha256을 pin하고 실행 전 검증한다. `npx …@latest`·env로 지정한 실행 경로·PATH 탐색 binary는 gate 경로에서 금지(guard `test_no_unpinned_executable_in_gate_path`). run secret(attempt token HMAC 키)은 state root에 0600으로 두고 worker sandbox에서 읽기를 막는다. token은 단일 사용.
- 네트워크: worker sandbox가 지원하면 `policy.network: inherit|deny`. 미지원 시 capability 미충족으로 기록.
- 권한 모델: 승인 권한은 host 세션 밖(사람 또는 harness). 에이전트는 `spec approve`/`spec confirm`/`manual` verifier 전환 불가(기존 계약).

---

## 14. 신뢰성 (I5·I7)

### 14.1 장애 행렬
| 장애 | 관측 | 복구 |
|---|---|---|
| 제어기 프로세스 사망(ledger append 전) | 마지막 레코드 hash 일치 | 다음 `af next`가 같은 Decision 재계산(INV-2) |
| 제어기 사망(append 후, 외부 효과 전) | 레코드 있음, 효과 없음 | 효과는 멱등(`ws.allocated` 뒤 worktree 부재 → 재생성; `worker.started` 뒤 pid 부재 → attempt+1) |
| worker 사망 | `(pid,start_time)` 불일치 | `task.unknown` → reconcile → HEAD/diff 대조 |
| worker 생존 + timeout | pgid 살아 있음 | SIGTERM→SIGKILL, token 폐기, attempt+1. 이전 token의 record 거부 |
| 호스트 재부팅 | 모든 pid 부재 | `af reconcile`이 전부 unknown 처리 후 재배정 |
| 디스크 가득 | append 실패 | fail-closed: `blocked(io)`. 복구 명령 통과 |
| git lock 경합 | `index.lock` | 관측은 `GIT_OPTIONAL_LOCKS=0`; 뮤테이션은 bounded retry(chonamdoo/agent-flow#112 규칙: lock 경합만) |
| ledger 손상 | hash chain 불일치 | `blocked(ledger_corrupt)`, 복구 명령 통과, `af fsck`가 마지막 유효 지점 보고. 자동 truncate 없음 |
| 다른 run의 상태 손상 | index 파싱 실패 | 해당 run만 격리, 나머지는 전수 survey fallback(2라운드 F11) |

### 14.2 상한
budget(USD, per run), wall time, attempts, review rounds, parallel, disk, hook latency. 초과 시 `blocked(<reason>)` — 추측 완료 금지. CI 모드는 승인 없음 + blocked면 비정상 종료 코드.

---

## 15. 업그레이드·migration (I1)

- 진행 중 run은 `bundle.pinned` digest의 bundle 사본으로 끝까지 돈다. `af` 바이너리는 ledger `schema` 하위 호환 유지(N-1).
- install은 활성 run이 있어도 가능(현행 `installation.py:71-82`의 차단을 "bundle 사본이 있는 run은 허용"으로 완화). binding `_BINDING_VERSION` 상승은 메이저 릴리스에서만.
- YAML 워크플로 → composition: 호환 로더로 시작, chonamdoo/agent-flow#409 종료 후 YAML·`phase_workflow.py`·marker gate 제거를 별도 PR. 168 unit gate·parity 검사를 composition 기준으로 이관한 뒤에만.
- 롤백: bundle 사본이 있으므로 kit 다운그레이드 후에도 run 재개 가능. ledger schema 상위 레코드는 `blocked(schema_ahead)`.

---

## 16. 다중 repo·사용자·CI (I2)

- 상태 루트 `~/.agent-flow/state/<repo_id>/`는 사용자별. 공유 머신은 `AGENT_FLOW_STATE_ROOT`로 분리. 공유 규칙은 repo별 install(digest pin)로만 전파한다 — 실시간 공유 root(`~/.moru/core`식)는 금지(원칙 6: 측정 없이 기본값 아님, I1). run은 단일 repo로 제한하고 다른 repo 쓰기가 필요하면 `blocked(cross_repo_scope)` 후 별도 run.
- CI: `af start --composition X --no-approval --budget … && af run-tasks --until-idle && af verify-done`; 종료 코드 0=done, 2=blocked, 1=error. daemon 불필요.
- 모노레포: write_scope는 경로 기반이라 그대로. 패키지별 verify 명령은 profile.

---

## 17. chonamdoo/agent-flow#409 arm 매핑 (사전등록 초안)

- **L1 = V + ledger gate (N=1, 단일 세션)**: project 직접 작업(채점 tree = V와 동일), Stop hook = (a) case 고정 verify를 커밋 sha 임시 checkout에서 재실행 (b) 미커밋 0 (c) criteria↔evidence(tree hash) (d) 리뷰 advisory, round≤3, (e) `EVAL-STATUS: complete`는 ledger done일 때만, (f) Stop 차단 상한 3회 — 넘으면 `run.blocked(stop_unresolved)`를 기록하고 `EVAL-STATUS`를 출력하지 않는다(moru-core의 "1회 차단 후 허용"은 반례). 비교군 V(1차)·A. 가설: S ≥ V, false complete ≤ V, false block 병기, 비용 ≤ 1.2×V. strata: 웹 체인 2단계·앱 체인·웹 L. `inconclusive` 조건 사전등록. R·B·C 불변.
- 2026-10-27 01:20Z 관찰(판정 아님): 웹 체인 2단계에서 A/V/VK/R/S\* 전부 누락 1–3개, **C의 유일한 2단계 run만 누락 0**(비용 $17.7, 3–4배). arm 내 흔들림 ≈ arm 간 차이. `[추정]` C는 SPEC/design ledger 산출물이 kit archive로 2단계에 남아 criteria가 보존된 결과일 수 있다 — L1의 `spec.criteria`+`render` 재주입이 같은 효과를 V 비용으로 내는지가 L1의 핵심 가설이며, 반드시 2단계 strata에서 criteria recall 감사와 함께 측정한다.
- **L2 = L1 + 분해·병렬·별도 공간**: harness 확장(worker 회계 `kind:"worker"`, run HOME transcript를 pins·integrity·오염 입력에, integration worktree = 유일 run-state worktree, turn 내 `af run-tasks --until-idle`, claude worker만, 승인은 `status_json.approval_command`로 `drive`가 처리). L1이 S/거짓 완료에서 V를 넘을 때만.
- 설계와 별도 측정: 2단계 누락 분류, criteria recall 감사, 세션 kill 장애 주입 sub-arm, 하위 모델 축.

---

## 18. 회귀 원장 대조 (R10)

`maintainer/regression-ledger/ledger.md` worktree-leader-isolation(32)·hooks-host(15)·approval-spec(8) 항목 중 이 설계가 건드리는 것과 처리:

| 원장 | 계약 | 설계에서 |
|---|---|---|
| chonamdoo/agent-flow#86, chonamdoo/agent-flow#65 | 경계 기준은 cwd가 아니라 binding; sibling/leader write 차단 | 유지. 새 명령은 bound 세션 자기 run만 |
| chonamdoo/agent-flow#87, chonamdoo/agent-flow#89 | 복구 명령 항상 통과; 셸 파싱 write 사전 판정 부활 금지 | `reconcile`/`abort`/`status`는 모든 blocked 상태에서 통과. write target 표 없음 |
| chonamdoo/agent-flow#111, chonamdoo/agent-flow#121, chonamdoo/agent-flow#126, chonamdoo/agent-flow#129 | git 실패는 fail-closed, 빈 사실 금지 | `af reconcile`의 git fact도 같은 `_git_fact` 사용 |
| chonamdoo/agent-flow#112 | lock 경합만 bounded retry | 뮤테이션 retry 규칙 동일 |
| chonamdoo/agent-flow#122, chonamdoo/agent-flow#123 | C locale, `GIT_OPTIONAL_LOCKS=0` 관측 전용 | 유지 + fsmonitor/hooksPath 무력화 추가 |
| chonamdoo/agent-flow#124, chonamdoo/agent-flow#140 | lock은 common dir 단일 파일, inode 결속, PID 회수 금지 | run/repo lock 모두 같은 규약. team.py의 PID 회수 삭제 |
| chonamdoo/agent-flow#116, chonamdoo/agent-flow#136 | 암묵 selector로 attach 금지, detached/protected 거부 | task ws는 제어기가 명시 생성. selector 없음 |
| #6, chonamdoo/agent-flow#153, chonamdoo/agent-flow#152 | 중앙 루트, 외부는 adopt 기록으로만, 활성 run 중 adopt 거부 | integration·task ws 모두 중앙 루트 |
| chonamdoo/agent-flow#19, chonamdoo/agent-flow#27, chonamdoo/agent-flow#29 | run 상태는 leader 쪽 git-private, managed worktree에서 install skip, 홈 마커 오인 금지 | ledger는 state root. install 경로 변경 없음 |
| chonamdoo/agent-flow#142, chonamdoo/agent-flow#362, chonamdoo/agent-flow#323 | machine config carry 안전 규칙, local skill copy, 원자적 manifest | `worktree create` 경로 재사용 |
| chonamdoo/agent-flow#159 | profile base/target override 존중 | integration target은 profile 값을 run에 pin |
| chonamdoo/agent-flow#163 | tripwire 예외는 `.DS_Store` 하나 | 유지 |
| chonamdoo/agent-flow#165 | leader HEAD 완화 3조건, lifecycle 면제 확장 금지, 사전 차단 2규칙 | 유지. `policy.leader_ff: never`가 기본 |
| chonamdoo/agent-flow#167, chonamdoo/agent-flow#180 | tripwire 캐시 탐지력, ambient GIT_DIR 무시, 손상 로그는 차단 | ledger 손상 = blocked, 자동 truncate 없음 |
| chonamdoo/agent-flow#100 (hooks-host) | hook integrity가 snapshot보다 먼저, install이 hash 세탁 금지 | 새 hook도 MANAGED 목록 경유 |
| chonamdoo/agent-flow#195 | command tool 이름 alternation 유지 | `af record` matcher 동일 규칙 |
| chonamdoo/agent-flow#118, chonamdoo/agent-flow#291 | SPEC verifier 종류별 증거, approval token은 `approval_command`에만 | `approval.*` 레코드 + `status_json` 키 호환 |
| chonamdoo/agent-flow#371, chonamdoo/agent-flow#372 | own-abort 특권, launcher = bare | `af abort` 동일 판정 함수 |

추가 guard(신규): INV-1~6 property test, `test_new_commands_are_not_lifecycle_exempt`, `test_leader_is_byte_identical_across_parallel_run`(N=16), `test_stale_attempt_token_is_rejected`, `test_reconcile_never_guesses_exit_code`, `test_manual_remove_uses_cleanup_clean_check`, `test_observation_git_disables_fsmonitor_and_hooks`, `test_owner_liveness_detects_pid_reuse_on_darwin`, `test_ledger_corruption_never_reads_as_empty`, `test_no_unpinned_executable_in_gate_path`, `test_memory_like_state_dirs_have_single_writer`(tripwire 제외 디렉터리에 worker 쓰기 경로 없음), `test_verify_zero_tests_is_failure`, `test_stop_gate_cap_records_blocked_without_eval_status`.

---

## 19. 테스트 전략 (I10)

| 층 | 내용 |
|---|---|
| 단위 | `next()` 순수성·결정성(property, 100 replay), validator 거부 사례, ledger hash chain, token fencing |
| 장애 주입 | 14.1 행렬 각 행을 fixture로. 제어기 kill at seq N, worker kill, 디스크 full(tmpfs quota), git lock 점유 |
| 동시성 | N=16·32 task worktree 동시 생성·커밋·merge, leader digest 불변, hook p95 |
| 설치 | 기존 fixture(clean/local/pending) + 새 hook 2개 parity |
| harness smoke | L1 arm prepare/drive/score 1회, `-p`에서 SessionStart hook 동작 확인 |
| 회귀 | 18절 guard 전부 + 원장 선택 절차(verification-policy) |

---

## 20. 롤아웃

| 단계 | 산출물 | 종료 조건 |
|---|---|---|
| 0 | 버그 4건(chonamdoo/agent-flow#467 OMP 매핑, 수동 remove ignored, fsmonitor/hooksPath, comment-checker 옵션 4) | 기존 테스트 통과 |
| 1 | ledger + `af next/record/verify-done` + Stop gate (N=1, 제품은 기존 runner와 병행) | INV 테스트, L1 harness smoke |
| 2 | L1 arm 사전등록·측정 | S/거짓 완료/비용 vs V |
| 3 | workspace index, lock 분리, worker launcher, `run-tasks`, integration worktree | N=16 동시성 테스트 |
| 4 | L2 harness 확장 + arm | 측정 |
| 5 | composition registry + YAML 호환 로더, `enabled.json` | chonamdoo/agent-flow#409 결과로 enabled 결정 |
| 6 | YAML·marker·runner cursor 제거 migration | 168 gate·parity 이관 완료 후 |

---

## 21. 미해결·미검증
- `-p` 모드에서 SessionStart/PreCompact hook 실행 여부, 중첩 `claude -p` 권한, Bash 최대 timeout.
- Linux Landlock(chonamdoo/agent-flow#443) backend가 실험 브랜치에 있는지, write_scope를 glob 단위로 표현 가능한지.
- Codex headless hook 실행, #15538(resume 새 thread) 재발 여부.
- hook index 경로의 실제 지연(N=32).
- 비용: L1 ≈ V+α `[추정]`, L2 N=3 $8–12 `[추정]`.
- 2단계 누락의 원인(v1 신규/v0 회귀/명세 밖) — 설계가 아니라 측정이 답한다.
- moru-core: 테스트 315개·watchdog·VibeGuard·Spill은 실행하지 않음. 실행한 것은 `/tmp` 안의 순수 함수 호출(validate_tests 위조 입력, registry 정규화, `local_context_kind`, `agent_experience_eval.py`)뿐. VibeGuard 판정기 내부(LLM 여부)는 저장소 밖이라 미확인.

---

## 22. 외부 참고: taehwandev/moru-core 평가 (ce3dd56c, 2026-10-27)

에픽 §4와 같은 잣대(참고할 점 / 확인해야 할 한계)로 4개 독립 리뷰(Opus 5.5 ×2, GPT-6.1-sol ×2; runtime·knowledge 슬라이스)를 돌렸다. README 수치(−94% 등)는 저장소 안 데이터로 재현되지 않아 근거로 쓰지 않는다. 코드 인용은 리뷰 원문(`/tmp/af468/moru_*.md`) 참조.

| moru-core 기능 | 참고할 점 | 확인해야 할 한계 | v2 반영 | 판정 |
|---|---|---|---|---|
| 2단계 claim(reserve → lock 밖 drift 캡처 → generation CAS commit) | 결정-append 사이 race를 막는 구조. owner는 (pid,start_token) | checkpoint CAS ≠ worker attempt token; scheduler `transition_task`에 expected attempt 없음 | §5 `append(expected_prev_hash)`, §4.2 | **차용(구조)** |
| drift 신호 분류(head/project_worktree/rules_worktree/required_docs/pending mutation/unmeasured) | `unmeasured`를 "변경 없음"과 구분 | 같은 세션 stopped run은 일부 drift 허용 | §4.2 reconcile 분류표 | **차용** |
| packet 저장 primitive(`O_NOFOLLOW` dir fd, `O_EXCL` tmp, file+dir fsync, 0600) | 권한·symlink·내구성 처리 | registry·ledger는 fsync 없음; 위치가 checkout 안 | §5 | **차용(primitive)**, 위치 불채택 |
| 관측형 verify(선기록 FAIL, 실행 0건 실패, 전후 입력 불변) | 자기 신고를 막는 세 조건 | dir·pattern·timeout을 호출자가 선택, Python unittest만 | §9 `evidence.verify` 조건 1–4 | **차용(조건)** |
| bounded handoff packet(24KiB, 닫힌 스키마, "verification·authority 비상속") | 세션 간 전달 계약 | 내용은 에이전트 prose | §8.3 스키마 | **차용(개념)** |
| review reuse 키(checker digest·rules digest·python 버전·limits) | 캐시 키에 toolchain 포함 | — | §9 verify 캐시 키 | 개념 |
| delegation plan glob overlap fail-closed | write_scope 교차 검사 알고리즘 | 런타임 강제 없음, keyword trigger | §10 validator | 개념 |
| 고정 enum 차단 사유 카운터(내용 없음, 7일/3회 노출, rate limit) | redaction보다 강한 내용-없는 관측, false block 원천 | 머신 단위 집계 | §12 | **차용** |
| 평가 산출물에 엔진·fixture sha256 + `--engine-root` 비교 | 재현성 | synthetic n=13, held-out 없음 | §11 | **차용** |
| vendored 도구 sha256 검증 후 실행(Wikimap) | 공급망 pin | VibeGuard는 반대로 `npx @latest` | §13 | **차용**(Wikimap 방식만) |
| 스킬 카드 anatomy(use_when/skip_when/stop_if/verification/report), 노드 `requires/refines/verified_by` 고아·순환 검사 | 사람이 검토할 절차 계약 | `requires`는 문서 의존이지 evidence 요구가 아님; attach·produces·eval 상태 없음 | §10.1 `skip_when`·`requires_docs` 분리 | 개념 |
| release notes "Not in this release" 절 | 추가했다 제거한 기능 기록 | — | §15 | 개념 |
| project-memory(expiry·applies_when·replaces·retire) | 만료 필수, 출처 blob 고정, "참고일 뿐 권위 아님" 머리말 | 저장 즉시 active, approve는 no-op, actor 없음, 비밀 검사 없음, 키가 경로 해시(chonamdoo/agent-flow#140 위반), closeout에 `memory_decision` 강제 | §0.3 | **불채택**(chonamdoo/agent-flow#316) |
| lesson 승격 `337→10→6` | — | 같은 run의 receipt 하나로 inbox 이동; `accepted` 상태를 쓰는 코드 없음; README 외 근거 없음 | — | **불채택** |
| prose gate validator(`tests` SUCCESS) | — | 실측: `"I did not run anything; tests 0 failures"` 통과 | 원칙 1 | **불채택** |
| Stop gate 1회 차단 + `.finished` mtime 마커 | 편집 후 재무장 | 1회 후 허용, 예외 시 allow, mtime 위조 가능 | §17 L1 (f) | **불채택**(반례) |
| Bash 파싱 publication admission(4,639줄 command-effect 분류기) | — | 회귀 원장 chonamdoo/agent-flow#87·#165가 금지한 write-target 표 | §7.2 | **불채택** |
| scheduler/dispatch(capacity 3, `tasks[-200:]` truncation, timeout·pgid·token 없음) | — | kill -9 후 고아 worker가 계속 씀, 12h 시간 기반 강제 실패, macOS start token `''` | §6·§14 반례 | **불채택** |
| VibeGuard gate(`npx @latest`, `Overall:` 텍스트 파싱, `--allow-vibeguard-review <reason>` 우회) | adapter 분리 개념 | 버전 pin 없음, 에이전트 사유로 통과, 판정기 내부 미공개 | §13 | **불채택** |
| Wikimap 라우팅 | zero-LLM 검색 | moru 안에서도 analysis 경로에만 사용; 검색이 root 아래 `.wikimap/index.db`를 씀(INV-3 위반) | §11 (`evals/skill_routing.py` 유지) | **불채택** |
| 실시간 공유 root(`~/.moru/core`) + repo-local 산문 우선 | portable pointer, 중복 규칙 금지 | 진행 중 run의 규칙이 바뀜; "26 repo 즉시 적용" | §16 | **불채택** |
| capability policy(`network: deny` 등 선언) | 선언 구조 | 측정·강제 없음, 실제 사용 필드 1개; 미지원 `ask`를 allow로 강등 | §8.2 | 반례 |

회귀 위험으로 확인된 것(차용 금지 근거): 사전 차단 3번째 규칙·command-effect 분류기(chonamdoo/agent-flow#87·chonamdoo/agent-flow#165), checkpoint 선행을 복구 명령 조건으로(chonamdoo/agent-flow#89), 경로 해시 identity(chonamdoo/agent-flow#140), checkout 내부 상태·`trust_level` override(chonamdoo/agent-flow#27·chonamdoo/agent-flow#152), hook 예외 시 allow(chonamdoo/agent-flow#100·chonamdoo/agent-flow#180), `--force` remove·`discard_ignored`(§7.5).