# Grok Bot형 개발팀: AgentFlow Desk에 참고할 GitHub 오픈소스

**역할 카드는 OpenMausBot, 프로젝트 PM과 작업 스레드는 Suparagent, PR·검토 화면은 Orchestrator.inc를 먼저 보자. 세 제품을 붙이라는 뜻이 아니다. 하나의 Desk에서 해당 화면이 이미 있는 `af` 계약을 어떻게 드러낼지 비교하는 순서다.**

## 먼저 읽은 기준: Core가 결정하고 Desk가 보여준다

- [agentflow-core README](https://github.com/chonamdoo/agentflow-core/blob/42d85f39040e06989b7ad9df6a8297c298e6bb13/README.md)와 [고정한 설계 원문](https://github.com/chonamdoo/agentflow-core/blob/42d85f39040e06989b7ad9df6a8297c298e6bb13/docs/design/agent-flow-v2-design.md): Rust CLI `af`가 원장의 단일 작성자다. `next(ledger, policy)`가 다음 일을 결정한다. 워커는 격리된 작업 공간에 변경과 증거를 내고 검증·결정 절차를 통과해야 한다. 대화의 “다 했어요”, QA 코멘트, PR 생성은 `run.done`이 아니다.
- [Desk 설계 §0.8](../../DESIGN.md) · [M2 §1](../M2.md) · [계약 §18.4·§19](../CONTRACTS.md): CodeDen 기반 호스트는 `af status --board`를 읽고 상태를 바꾸려면 `af` 동사를 호출한다. **설계상** 사용자 → 프로젝트 PM → 카드별 워커(프로젝트당 기본 동시 2개) → 사람의 병합이다. 상위 Orchestrator는 여러 프로젝트를 살피는 역할(M3)이지 PM 대신 실행하는 두 번째 코어가 아니다. 이미 출시됐다는 주장이 아니다.
- 따라서 비교 기준은 **역할을 골라 맡김 / 프로젝트 지침과 기억 / 실제 병렬 위임 / 클라우드·자기 컴퓨터 구별 / 대기·검토·파일·PR 모아보기 / 확인된 한도 리셋 후 재개 / 사람이 검토할 QA 증거**다. 에이전트가 여러 번 답하는 그룹 채팅, 모델 선택 드롭다운, SSH 터미널만으로는 이 기준을 충족하지 못한다.

## 첨부 화면을 기능으로 읽으면

| 이미지 | 공식 원본과 일치하는 기능 | Desk가 그대로 복사하면 안 되는 부분 |
|---|---|---|
| 1: 프로젝트 대화 → 여러 스레드 → Overview | [Claude Code Projects](https://code.claude.com/docs/en/claude-projects#how-a-project-is-organized): 한 대화가 위임하고, 각 스레드가 자체 문맥·브랜치로 일한다. 상태별 스레드, 검토할 PR, Library, 예약 작업을 다시 찾는다. | [로컬 스레드](https://code.claude.com/docs/en/claude-projects#run-a-thread-on-your-own-computer)는 지침은 받지만 프로젝트 메모리 파일이 자동 로드되지 않고 컴퓨터가 깨어 있어야 한다. Claude의 `Resolved`에는 일주일 무활동도 포함된다. Desk의 완료와 다르다. |
| 2·3: 프로젝트 목표, 코디네이터·스레드 모델, 메모리·환경·사용량·재개 | [Claude 설정](https://code.claude.com/docs/en/claude-projects#choose-models-and-let-claude-manage-context): 코디네이터와 워커 각각의 모델·effort 설정. [T3 Code의 실제 구현](https://github.com/pingdotgg/t3code/blob/main/apps/web/src/components/chat/UsageLimitRecoveryBanner.tsx)과 [Paperclip의 재시도](https://github.com/paperclipai/paperclip/blob/master/server/src/services/native-runtime/provider-limit-resume.ts)는 리셋 시각을 적용하는 OSS 예다. | 워커 프리셋은 시작 시 풀어 `exec_args`로 고정한다. 역할을 새로 고르는 것과 실행 중 요청을 바꿔치기하는 것은 다르다. 구독 한도·월 예산·사람의 보류를 같은 ‘일시정지’로 합치지 않는다. |
| 4: QA/iOS/Android/Triage 직원 카드 | [Devin QA Engineer](https://devin.ai/bots/templates/qa-engineer)의 “Tests each pull request in a real browser and posts the video”가 카드 문구와 일치한다. [iOS](https://devin.ai/bots/templates/ios-engineer)·[Android](https://devin.ai/bots/templates/android-engineer)도 공식 템플릿이다. [Grok Bot 엔지니어링 가이드](https://x.ai/bot/guides/grok-bot-for-engineering)는 직무 봇·클라우드 작업자·시뮬레이터용 Mac·PR 증거를 묶는 사용 예다. | 역할 이름이 테스트 환경이나 배포 권한을 만들지는 않는다. 웹 브라우저 영상, 네이티브 앱 재현, 배포 트랙 조회를 서로 다른 결과로 취급한다. Triage 카드의 현행 개별 공식 페이지까지는 확인하지 못했다. |

## 가장 참고할 구현과 가져올 부분

1. **역할을 추가하는 화면 — [OpenMausBot 조직 라이브러리](https://github.com/milind-soni/OpenMausBot/blob/main/docs/org-library.md).** 봇 하나가 아니라 담당자·지침·채널·루틴을 한 묶음으로 보여주고 생성 전에 검토한다. 루틴은 일단 중지 상태이며 외부 계정 권한을 상속했다고 가정하지 않는다. Desk의 `QA Engineer` 카드에는 역할 설명보다 허용 도구, 실행 위치, 산출물, 사람 승인 조건을 먼저 표시할 만하다.
2. **여러 워커에 맡기고 돌아오는 경로 — [Suparagent Teams](https://github.com/Anil-matcha/suparagent/blob/main/docs/TEAMS.md).** 리더가 여러 워커에 위임한 뒤 결과나 사람 답변을 기다리는 것을 직접 보여준다. 팀 채팅방의 순차 발언과 실제 병렬 작업을 분리한 것이 강점이다. `af` 대신 자체 jobs DB를 들일 이유는 없다.
3. **PR 중심의 Overview — [Orchestrator.inc](https://github.com/OrchestratorInc/agent-orchestrator)와 [Cloud sessions](https://docs.orchestrator.inc/guides/cloud/).** 담당 워커·작업 공간·PR 변경·리뷰·파일 산출물을 분리한다. 원격으로 PC 화면을 보는 것과 클라우드에서 독립 실행하는 것이 UI에서 다르다. Cloud에는 별도 계정·권한·sandbox가 필요하며, 로컬 CLI 로그인으로 대신할 수 없다.
4. **검토함 — [kwant](https://github.com/alexsergivan/kwant).** 다른 모델이 변경을 다시 보고 검토자가 확인한 것과 못 본 것을 구분해 제출한다. 사람이 열었을 때 ‘어떤 기기·어떤 커밋에서 무엇을 못 봤나’부터 보이게 할 선례다. [Playwright 영상](https://playwright.dev/docs/videos)은 웹 증거, [Maestro 지원 환경](https://docs.maestro.dev/get-started/supported-platform)은 Android 실기기·에뮬레이터와 iOS 시뮬레이터 증거다.
5. **언제 재개할지 — [T3 Code 서버](https://github.com/pingdotgg/t3code/blob/main/apps/server/src/orchestration-v2/UsageLimitRecoveryWorker.ts)·[Paperclip](https://github.com/paperclipai/paperclip/blob/master/server/src/services/native-runtime/provider-limit-resume.ts).** 설정 토글보다 서버 측 조건이 중요하다. Desk는 `waiting.kind=provider_backoff`, 알려진 `retry_at`, `retries`와 현재 attempt/hold를 다시 확인해야 한다. 리셋 불명·사람 대기·취소·보류·낡은 attempt를 무조건 재개하지 않는다. 장애로 원격 원장에 닿지 않은 중지 요청도 ‘접수됨’으로 표시하지 않는다.

## 첫 사용 예: 로우폴리 게임의 최신 Android 배포 크래시

| 담당 | 받은 일과 실행 위치 | Overview에 돌아와야 하는 결과 |
|---|---|---|
| 프로젝트 PM | 사람이 “최신 Play 내부 테스트 버전에서 이 크래시가 나는지 확인해 줘”라고 한 번 요청한다. 프로젝트 지침에는 대상 저장소·트랙·기기·배포 금지를 둔다. | 카드별 담당, 능력에 맞는 호스트, 앞 작업의 결과가 필요한지, 사람이 결정할 일. 기본 2개를 넘는 실행 요청은 대기한다. |
| Triage | 읽기 권한으로 Play 트랙의 `versionCode`와 Sentry의 release·이벤트·스택을 각각 조회한다. Play에 배포됐다는 사실과 Sentry에 이벤트가 찍혔다는 사실은 다르다. | 두 식별자가 매칭되는 근거, 재현 조건, 불일치 또는 조회 불가. Sentry 이슈를 닫거나 배포하지 않는다. |
| Android Engineer | 해당 SHA의 worktree에서 재현 후 수정한다. Android 에뮬레이터/기기가 있는 호스트를 쓴다. iOS도 영향이 확인될 때만 별도 카드와 Mac/Xcode 시뮬레이터를 요청한다. | 작은 diff·PR, 정확한 build/SHA·기기·재현 단계. iOS를 돌리지 않았다면 ‘확인 안 함’. |
| QA Engineer | 패치 전 실패·패치 후 통과를 같은 조건에서 비교한다. 네이티브 게임에 웹 브라우저 검사 결과를 붙이지 않는다. 게임 화면 요소를 자동화할 수 없으면 검증 방법 또는 사람 플레이 필요를 명시한다. | 라이브러리의 로그·영상·스크린샷과 검증 대상 SHA, 미검사 범위. QA 보고는 증거이고 완료 판정은 `af`. 사람은 병합·서명·업로드를 별도로 승인한다. |

**처음에는 이 한 건을 로컬에서 끝까지 진행하는 편이 낫다.** Sentry와 스토어 읽기 권한도 없는 상태라면 조회 실패를 그대로 Inbox에 올린다. 클라우드 인증 이전·스토어 쓰기·자동 배포를 이 실험에 넣지 않는다. 예약이나 Slack/이슈가 PM을 깨워 제안하는 것과 사용자 턴이 `start_session`을 허용하는 것도 다르다([계약 §18.4](../CONTRACTS.md)).

## 사용자가 준 두 저장소의 위치

| 프로젝트 | 좋은 점 | 채택 전에 알아야 할 점 |
|---|---|---|
| [DuskBot](https://github.com/DuskBotAI/duskbot) | 채팅 안에서 담당 봇의 컴퓨터를 보고 일을 인계한다. 승인·루틴·개별 메모리를 한 제품 안에서 볼 수 있다. | README가 OpenMausBot에서 출발했다고 밝힌다. **현재 [PolyForm Noncommercial](https://github.com/DuskBotAI/duskbot/blob/main/LICENSE)**이어서 상업 사용 가능한 OSS와 같은 줄에 놓지 않았다. |
| [Orgo Teammates](https://github.com/nickvasilescu/orgo-teammates) | 단체 대화와 봇 데스크톱을 함께 보는 구조가 단순해서 화면 레퍼런스로 좋다. 루트 코드는 MIT다. | [아키텍처](https://github.com/nickvasilescu/orgo-teammates/blob/main/docs/ARCHITECTURE.md): **사용자당 VM 한 대**, 그 안에서 동시 활성 봇 데스크톱 최대 4개다. 워커별 VM 4대가 아니다. xAI·Orgo·Composio 연결, 로컬 companion은 계획 단계다. Composio 쓰기 승인과 모든 브라우저/셸 행동에 대한 사전 승인은 다르다. |

## 조사 범위와 순위 읽는 법

- **2026-11-22 조회 시점** [GitHub repository API](https://docs.github.com/en/rest/repos/repos#get-a-repository)의 `stargazers_count`이며, 제품 품질·활성 사용자·응답 속도를 나타내지 않는다. 조회 도중에도 별 수는 변할 수 있다. 기능은 원저장소 README·공식 문서·해당 구현 기준. 설치·실기기 실행·유료 호출·상용 기능은 시험하지 않았다.
- 이름·설명 등 기본 저장소 검색 필드에 대해 `fork:false archived:false`와 네 문구를 각각 적용했다. 별 하한 없이 100개씩 `sort=stars`, `incomplete_results=false`인 응답 전체: [“Grok Bot alternative”](https://github.com/search?q=%22Grok+Bot+alternative%22+fork%3Afalse+archived%3Afalse&type=repositories&s=stars&o=desc) 57, [“alternative to Grok Bot”](https://github.com/search?q=%22alternative+to+Grok+Bot%22+fork%3Afalse+archived%3Afalse&type=repositories&s=stars&o=desc) 26, [“GrokBot alternative”](https://github.com/search?q=%22GrokBot+alternative%22+fork%3Afalse+archived%3Afalse&type=repositories&s=stars&o=desc) 4, [“alternative to GrokBot”](https://github.com/search?q=%22alternative+to+GrokBot%22+fork%3Afalse+archived%3Afalse&type=repositories&s=stars&o=desc) 1. **고유 88개 전부**를 맨 끝에 실었다. `fork:false`여도 수동 복제·번역·다운로드 페이지는 남는다.
- 별도 탐색: `stars:>=100`에서 직접 표현과 `Grok Bot`, `grokbot`, `AI teammates`, `AI coworkers`, `Claude Code Projects`, `Claude Duet`까지 9개 검색의 고유 저장소 87개. 여기에 README 검색, [AI employees](https://github.com/search?q=%22AI+employees%22+stars%3A%3E100&type=repositories&s=stars&o=desc), [agent teams](https://github.com/search?q=%22agent+teams%22+stars%3A%3E700&type=repositories&s=stars&o=desc), IDE/worktree·역할·모바일 QA 탐색, 원본·포크 링크를 추가했다. **87과 88은 겹치는 검색 집합이므로 합산하지 않는다.** 자기소개에 같은 단어가 없는 모든 GitHub 프로젝트까지 망라했다는 뜻은 아니다.
- 아래 본표에는 사용할 만한 공개 코드 부분과 별도 비교 가치가 있는 구성요소만 넣었다. **전체를 한 번에 별 내림차순으로 정렬**했다. `역할·구성요소`는 완제품이 아니다. 코드가 OSS여도 호스팅·자격 증명·아트 자산·Pro 기능까지 포함되지는 않는다. AGPL은 비상업 전용 라이선스가 아니다. 비상업/독자 라이선스·런타임 필수 상용 의존성은 별도 표다.

## OSS 후보 전체 별 순위

제품·작업대·런타임 92개와 역할 카탈로그·프레임워크·시험 도구 21개다. 사용자 기준점 Orgo와 Desk 원형 CodeDen을 포함한다. 서드파티 서비스 없이 전체 기능이 동작한다는 뜻은 아니다.

| 순위 | Stars | 프로젝트 / 코드 라이선스 | 종류 | 강점 · 한계 |
|---:|---:|---|---|---|
| 1 | 394,996 | [OpenClaw](https://github.com/openclaw/openclaw) · MIT | 팀 운영·런타임 | Gateway가 세션·도구·이벤트를 관리한다. [Subagents](https://docs.openclaw.ai/tools/subagents)에서 부모 옆의 실행/종료 자식 대화, 자식용 모델 재정의, 독립 세션과 병렬 작업을 확인. [Cloud Workers](https://docs.openclaw.ai/gateway/cloud-workers)는 새 세션에서 Cloud를 골라 일회용 머신에 저장소를 준비하고 승인된 변경과 기록을 Gateway에 남긴다. 게이트웨이는 직접 운영하며 공식 README는 재단 제공 유료 호스팅이 없다고 명시한다. 외부 머신·모델 비용과 구별. 회사 조직·예산 보드보다는 실행 스레드 UI에 더 가깝다. |
| 2 | 308,391 | [ECC](https://github.com/affaan-m/ECC) · MIT | 역할·구성요소 | [worktree 실행기](https://github.com/affaan-m/ECC/blob/main/scripts/orchestrate-worktrees.js)는 작업자별 브랜치·작업·인계·상태 파일을 배정하고 실행할 수 있다. [Memory Vault](https://github.com/affaan-m/ECC#readme)는 프로젝트·팀 메모리를 `.ecc/memory/`에 보관. [E2E 역할](https://github.com/affaan-m/ECC/blob/main/agents/e2e-runner.md)은 screenshot/video/trace를 요구. **한계:** 하네스용 모음+실행 도구. 기본 실행기는 계획 출력이고 `--execute`가 별도다. 스킬만 설치하면 메모리 CLI는 설치되지 않는다. E2E 역할 문서 자체가 영상은 아니다. |
| 3 | 265,210 | [Hermes Agent](https://github.com/NousResearch/hermes-agent) · MIT | 팀 운영·런타임 | [SQLite Kanban](https://hermes-agent.nousresearch.com/docs/user-guide/features/kanban)은 명명된 프로필별 OS 프로세스, 담당자·첨부·검토·이력·CLI/대시보드를 갖춘다. [부모-자식 위임](https://hermes-agent.nousresearch.com/docs/user-guide/features/delegation)은 독립 문맥·터미널로 병렬 실행. 지속 메모리·예약, 로컬/Docker/SSH/Modal/Daytona/Vercel 실행. 커밋이나 diff 자체로 완료되지 않으나 워커가 계약 확인 후 `kanban_complete`를 호출하므로 `af` 단독 판정과 다르다. [`cron` quota hold](https://github.com/NousResearch/hermes-agent/blob/main/cron/quota_hold.py)는 예약 작업의 공급자 한도 복구 처리이지 모든 대화 재개의 근거가 아니다. Nous Portal 구독은 옵션. |
| 4 | 169,676 | [agency-agents](https://github.com/msitarzewski/agency-agents) · MIT | 역할·구성요소 | [Evidence Collector](https://github.com/msitarzewski/agency-agents/blob/main/testing/testing-evidence-collector.md)는 스크린샷이 폼의 저장 성공을 증명하지 않는다고 명시. [Mobile App Builder](https://github.com/msitarzewski/agency-agents/blob/main/engineering/engineering-mobile-app-builder.md)는 iOS/SwiftUI와 Android/Compose를 함께 다룬다. 카탈로그 카드와 QA 완료 기준 참고. **한계:** 역할 Markdown·설치 도구. 캐릭터가 ‘persistent memory’를 갖는다는 문구는 저장소 구현의 증거가 아니다. 소개하는 데스크톱 앱도 역할 탐색·설치용이다. |
| 5 | 142,286 | [gstack](https://github.com/garrytan/gstack) · MIT | 역할·구성요소 | CEO·엔지니어링 매니저·리뷰어·QA·릴리스 역할. [`/qa-only`](https://github.com/garrytan/gstack/blob/main/qa-only/SKILL.md)는 제품 코드나 테스트를 수정하지 않고 재현 자료·스크린샷을 보고한다. [`/browse` 구현](https://github.com/garrytan/gstack/blob/main/browse/src/browser-manager.ts), `/qa`는 고칠 수도 있고 `/ship`은 PR에 검사 내역을 남긴다. **한계:** 기존 코딩 하네스에 설치하는 기술 조직 워크플로. 역할 한 줄뿐인 카탈로그보다는 가깝지만, 무인 분산 작업 큐와는 별개다. |
| 6 | 115,680 | [Paperclip](https://github.com/paperclipai/paperclip) · MIT | 팀 운영·런타임 | [목표→CEO 전략 승인→역할별 티켓 분배→작업자 깨우기→진척/차단 보고](https://github.com/paperclipai/paperclip/blob/master/docs/guides/board-operator/delegation.md). React UI에서 조직도, 재사용 회사 템플릿, 에이전트별 모델/도구, 예산, 승인·활동 기록, 주기 작업. 조건부 Git worktree, 외부 샌드박스, 어댑터별 저장 세션. **월 예산과 공급자 쿼터를 구분:** [월예산](https://github.com/paperclipai/paperclip/blob/master/docs/guides/board-operator/costs-and-budgets.md) 한도에서 heartbeat를 중지. 별개 [native run 복구 구현](https://github.com/paperclipai/paperclip/blob/master/server/src/services/native-runtime/provider-limit-resume.ts)은 지원하는 실패의 리셋 시각에 기존 권한으로 Task Retry를 요청한다(자동 대기 8일 이내, 자동 재개 최대 3회, 시각 없는 quota exhausted는 사람 개입). 단순 세션 저장과 다른 직접 선례. 제품 README에서 클라우드 **샌드박스**는 지원, 범용 클라우드 배포 및 Memory/Knowledge는 진행 중. 모든 하네스/작업에 완료 보장을 제공한다는 뜻 아님. |
| 7 | 100,745 | [Playwright Test Agents](https://github.com/microsoft/playwright) · Apache-2.0 | 역할·구성요소 | [planner가 앱 탐색→Markdown 계획, generator가 테스트 파일 생성, healer가 실행·수정](https://playwright.dev/docs/test-agents). 러너가 찍는 [동영상](https://playwright.dev/docs/videos)과 [trace](https://playwright.dev/docs/trace-viewer)를 QA 스레드에 귀속할 수 있다. **한계:** Playwright 본체의 별. 브라우저 QA이지 네이티브 iOS/Android 검증은 아니다. 영상·trace는 설정해야 하며 healer가 테스트를 고친 뒤의 통과만으로 최초 요구사항 충족을 판정하지 않는 편이 좋다. |
| 8 | 93,973 | [OpenHands Agent Canvas](https://github.com/OpenHands/OpenHands) · [루트 MIT](https://github.com/OpenHands/OpenHands/blob/main/LICENSE) | 팀 운영·런타임 | 현재 주 저장소는 SDK가 아니라 **자가 호스팅 개발자 관제 UI**. OpenHands/Claude Code/Codex 등, [로컬·원격·클라우드 백엔드](https://docs.openhands.dev/openhands/usage/agent-canvas/backends), [예약·웹훅·GitHub/Slack 자동화](https://docs.openhands.dev/openhands/usage/agent-canvas/prebuilt-automations), GitHub 이슈 분해가 있다. 대화별 Docker 구성에서 상태 보존, 동일 호스트 경로는 공유되므로 동시 편집 시 디렉터리/worktree 구분 필요. **상용 OpenHands Cloud/Enterprise 인프라**와 공개 Canvas/별도 SDK 구분. 회사 조직도나 모바일 QA 증거가 중심은 아님. |
| 9 | 85,582 | [DeerFlow 2](https://github.com/bytedance/deer-flow) · MIT | 팀 운영·런타임 | 설치해 사용하는 워크스페이스·도구 샌드박스·장기 메모리·브라우저·계획/하위 태스크. [사용량 대시보드](https://github.com/bytedance/deer-flow/blob/main/docs/guide/workspace.md)는 모델별 사용량, 기간, 실패 실행을 조회한다. [하위 실행 이력](https://github.com/bytedance/deer-flow/blob/main/docs/guide/subagents.md)은 선택적 SQLite 기능, 기본 꺼짐, 자체 이력 UI/자동 복구는 제공하지 않는다. 로컬로 설치 가능한 장기 과제용 하네스이지 GitHub 이슈→PR 수명주기 중심의 팀 운영 제품은 아님. |
| 10 | 71,373 | [MetaGPT](https://github.com/FoundationAgents/MetaGPT) · MIT | 역할·구성요소 | [기본 소프트웨어 팀 구현](https://github.com/FoundationAgents/MetaGPT/blob/main/metagpt/software_company.py)이 `TeamLeader`, `ProductManager`, `Architect`, `Engineer2`, `DataAnalyst`를 고용한다. 개발사 역할·산출물의 선후 관계 참고. **한계:** [`QaEngineer` 클래스](https://github.com/FoundationAgents/MetaGPT/blob/main/metagpt/roles/qa_engineer.py)는 있지만 기본 진입점의 QA·ProjectManager 고용 코드는 주석. 상용 제품 MGX나 기본 QA 실행까지 OSS 기능으로 합산하지 말 것. |
| 11 | 69,588 | [T3 Code](https://github.com/pingdotgg/t3code) · MIT | 개발 작업대 | PC/폰이 같은 스레드를 보고 승인. 스레드별 worktree와 diff→커밋→push→PR, 중간 모델/공급자 인계. [외부 에이전트 MCP](https://github.com/pingdotgg/t3code/blob/main/docs/user/outside-agents.md)로 프로젝트/스레드 읽기·시작·메시지. [Resume at reset UI](https://github.com/pingdotgg/t3code/blob/main/apps/web/src/components/chat/UsageLimitRecoveryBanner.tsx), [서버 재개 워커](https://github.com/pingdotgg/t3code/blob/main/apps/server/src/orchestration-v2/UsageLimitRecoveryWorker.ts) **한계:** 원격 UI와 사용량 한도 복구를 함께 볼 1순위. 원격 접속은 에이전트를 구동하는 호스트에 연결하는 것이며 관리형 클라우드 워커와는 다르다. |
| 12 | 61,150 | [crewAI](https://github.com/crewAIInc/crewAI) · MIT | 역할·구성요소 | [계층형 manager_llm/manager_agent](https://github.com/crewAIInc/crewAI/blob/main/docs/edge/en/learn/hierarchical-process.mdx)와 [개별 agent.llm](https://github.com/crewAIInc/crewAI/blob/main/docs/edge/en/concepts/agents.mdx)이 분리되어 있고, [crew 공유·역할별 범위 메모리](https://github.com/crewAIInc/crewAI/blob/main/docs/edge/en/concepts/memory.mdx)도 있다. [공식 별도 예제](https://github.com/crewAIInc/crewAI-examples/blob/main/crews/game-builder-crew/src/game_builder_crew/config/agents.yaml)는 개발자·QA·수석 QA 역할을 제공한다. **한계:** Python 라이브러리. 관리형 AMP 관제·운영 화면은 별도 상용 제품. 예제 저장소의 별·라이선스를 본체에 합산하지 않았다. |
| 13 | 55,607 | [bmad-code-org/BMAD-METHOD](https://github.com/bmad-code-org/BMAD-METHOD) · MIT | 역할 카탈로그 | 개발 역할별 절차·QA 테스트 작성 스킬. README의 안정판과 main의 미리보기 기능을 구분해야 한다. |
| 14 | 50,252 | [nanobot](https://github.com/HKUDS/nanobot) · MIT | 팀 운영·런타임 | 로컬/VPS에 상주하는 개인 비서. 최대 네 주제를 분할 표시하고 파일 diff·도구 실행·문맥 사용량을 본다. [예약·지속 목표](https://github.com/HKUDS/nanobot/blob/main/docs/automations.md), [메모리](https://github.com/HKUDS/nanobot/blob/main/docs/memory.md). 경량 개인 스레드 UX 비교용이며 프로젝트 팀 조율·PR 게이트 근거는 약하다. |
| 15 | 48,032 | [CowAgent](https://github.com/zhayujie/CowAgent) · MIT | 팀 운영·런타임 | [팀 구성](https://docs.cowagent.ai/multi-agent/team): 역할·모델·기술·지식/메모리가 다른 에이전트가 같은 대화에서 협업. 웹 콘솔·데스크톱·메신저, 로컬/Docker/서버 또는 별도 관리형 인스턴스. 터미널·브라우저·스케줄러가 있지만 팀 단위 PR 증거 화면과는 다르다. |
| 16 | 43,253 | [Agno](https://github.com/agno-agi/agno) · Apache-2.0 | 역할·구성요소 | [Team과 각 Agent에 model 필드](https://github.com/agno-agi/agno/blob/main/cookbook/03_teams/02_modes/coordinate/01_basic.py), [팀 메모리](https://github.com/agno-agi/agno/tree/main/cookbook/03_teams/06_memory), [스케줄 API](https://github.com/agno-agi/agno/tree/main/libs/agno/agno/os/routers/schedules). [공식 배포 템플릿](https://github.com/agno-agi/agentos-railway)은 Claude/Codex 엔지니어, Company 작업 공간, 일일 유지관리 루틴 구성의 참고 사례다. **한계:** 별은 Python 본체 기준. 템플릿은 별도 저장소(42, Apache-2.0), 안내하는 UI는 `os.agno.com`이다. 백엔드 OSS 표시를 호스팅 UI에 자동 적용하지 않았다. |
| 17 | 42,779 | [wshobson/agents](https://github.com/wshobson/agents) · MIT | 역할·구성요소 | [team-lead](https://github.com/wshobson/agents/blob/main/plugins/agent-teams/agents/team-lead.md)는 `model: fable`로 병렬 분할·파일 소유권·인계를, [team-implementer](https://github.com/wshobson/agents/blob/main/plugins/agent-teams/agents/team-implementer.md)는 `model: opus`로 자기 파일 구현을 맡는다. [iOS 개발자](https://github.com/wshobson/agents/blob/main/plugins/multi-platform-apps/agents/ios-developer.md)는 `inherit`. **한계:** Desk 역할 모델 분리의 가장 구체적인 예. [하네스별 호환표](https://github.com/wshobson/agents/blob/main/docs/harnesses.md)처럼 도구 권한·모델 별칭은 하네스별로 다르다. `TeamCreate`를 적어 놓는다고 모든 CLI에서 실행되지는 않는다. 외부 마켓 플러그인은 개별 라이선스. |
| 18 | 40,515 | [Donchitos/Claude-Code-Game-Studios](https://github.com/Donchitos/Claude-Code-Game-Studios) · MIT | 역할·플레이북 | 게임 개발 전문 역할과 QA 증거 수준, 프로토타입부터 기능 완료까지의 프리셋. 로우폴리 게임이라는 예시의 출발점이다. **한계:** Claude Code용 스킬·훅 묶음이며 클라우드 작업 운영 화면은 아니다. |
| 19 | 38,081 | [QwenPaw](https://github.com/agentscope-ai/QwenPaw) · Apache-2.0 | 팀 운영·런타임 | 로컬/클라우드 개인 런타임. 독립 메모리·스킬을 가진 하위 에이전트 병렬 실행, 파일 탐색·미리보기·diff, Browser/Computer-use, 체크포인트, 멀티윈도 콘솔. 여러 조직의 작업을 조율하는 상위 제품 **AgentTeams**와 구별([릴리스](https://qwenpaw.agentscope.io/release-notes)). |
| 20 | 34,834 | [ChatDev](https://github.com/OpenBMB/ChatDev) · Apache-2.0 | 역할·구성요소 | 현재 2.0 DevAll은 그래프 편집·실행 화면에서 로그·중간 산출물·사람 피드백을 다룬다. 실제 [ChatDev_v1.yaml](https://github.com/OpenBMB/ChatDev/blob/main/yaml_instance/ChatDev_v1.yaml)에 계획·코딩·리뷰·테스트 루프가 있다. **한계:** CEO·CTO 가상 회사로 알려진 1.x 자체는 [별도 레거시 브랜치](https://github.com/OpenBMB/ChatDev/tree/chatdev1.0). 2.0은 범용 시각적 워크플로 제품이지 Git/PR 중심 작업대가 아니다. |
| 21 | 28,774 | [Vibe Kanban](https://github.com/BloopAI/vibe-kanban) · [Apache-2.0](https://github.com/BloopAI/vibe-kanban/blob/main/LICENSE) | 개발 작업대 | 워크스페이스별 브랜치·터미널·dev server, diff 줄 댓글을 에이전트에 전달, 브라우저 미리 보기, PR. 칸반 이슈→실행→리뷰의 UI 원형 **한계:** **회사 종료와 저장소 종료는 다르다.** [4/10 발표](https://www.vibekanban.com/blog/shutdown)는 호스팅 칸반 이슈·댓글·프로젝트·조직 종료와 로컬 워크스페이스 존속을 구분했다. [4월 릴리스](https://github.com/BloopAI/vibe-kanban/releases/tag/v0.1.44-20260424091429)는 프로젝트 경로를 내보내기 전용으로 바꿨고, [11/15 릴리스](https://github.com/BloopAI/vibe-kanban/releases/tag/v0.1.46.1794744340)도 있다. README의 원래 팀 칸반을 현재 제공되는 호스팅 서비스로 세지 말 것. [유지관리자 발언](https://github.com/BloopAI/vibe-kanban/discussions/3424#discussioncomment-17210409)에서 당시 PM 오케스트레이터는 미출시. |
| 22 | 28,122 | [openai/symphony](https://github.com/openai/symphony) · Apache-2.0 | 개발 오케스트레이터 | Linear 일감을 격리 작업으로 배정하는 [명세](https://github.com/openai/symphony/blob/main/SPEC.md)와 Elixir 참조 구현. 시연은 PR에 테스트·리뷰·영상 증거를 돌려준다. **한계:** 신뢰된 환경용 엔지니어링 프리뷰다. 시연의 결과를 모든 실행의 보증이나 기성 데스크톱 UI로 해석하면 안 된다. |
| 23 | 26,717 | [VoltAgent/awesome-claude-code-subagents](https://github.com/VoltAgent/awesome-claude-code-subagents) · MIT | 역할 카탈로그 | [QA Expert](https://github.com/VoltAgent/awesome-claude-code-subagents/blob/main/categories/04-quality-security/qa-expert.md)처럼 역할별 모델·도구 권한을 명시한다. 실행기·영상 수집·합격 판정은 별도다. |
| 24 | 26,521 | [milind-soni/OpenMausBot](https://github.com/milind-soni/OpenMausBot) · Apache-2.0 | 봇 팀 | 봇별 모델·컴퓨터·앱·승인, 팀 템플릿에서 역할·루틴을 한 번에 추가. DuskBot이 밝힌 원본이다. **한계:** 봇 대화와 자체 실행 서버가 중심. 조직 템플릿과 승인 UI를 참고하되, 그 서버에 `af`의 상태를 맡기지 않는다. |
| 25 | 19,947 | [Agent Zero](https://github.com/agent0ai/agent-zero) · MIT 원문 | 팀 운영·런타임 | GitHub API는 NOASSERTION이지만 [LICENSE](https://github.com/agent0ai/agent-zero/blob/main/LICENSE) 전문은 MIT이며 `_orchestrator` 등 플러그인도 MIT. 웹 UI에서 지속 Linux/Docker 컴퓨터, 브라우저·데스크톱·터미널 사용 및 사람이 직접 개입, [하위 에이전트 도구](https://github.com/agent0ai/agent-zero/blob/main/tools/call_subordinate.py). 화면을 보며 QA 작업을 맡길 런타임 쪽, 결과물을 병합하는 팀 보드와는 구분. |
| 26 | 18,311 | [Rowboat](https://github.com/rowboatlabs/rowboat) · Apache-2.0 | 팀 운영·런타임 | 사람과 에이전트가 Space를 공유한다. 에이전트가 새 역할을 요청해 사람이 승인한 뒤 방에 합류시킨다. 로컬 데스크톱은 메일/지식그래프·독립 브라우저·스케줄/이벤트 및 Claude Code/Codex 병렬 코딩을 갖춘다. 호스팅과 같은 [Harbor 서버 소스](https://github.com/rowboatlabs/rowboat/tree/main/apps/harbor) 제공. ‘PR마다 QA 직원’은 README의 역할 구성 예이지 내장 테스트 증거 규약은 아니다. |
| 27 | 18,049 | [CAMEL](https://github.com/camel-ai/camel) · Apache-2.0 | 역할·구성요소 | [Workforce](https://github.com/camel-ai/camel/blob/master/docs/key_modules/workforce.md)의 `task_agent`는 분해, `coordinator_agent`는 할당, `new_worker_agent`는 작업자 생성 담당. 병렬 작업, 선택적 `share_memory`가 설계에 명시되어 있다. **한계:** 기본 `share_memory=False`, 공유 대상은 `SingleAgentWorker`. 완성된 개발자 데스크보다 런타임 참조용. |
| 28 | 17,110 | [Edict](https://github.com/cft0808/edict) · MIT | 팀 운영·런타임 | OpenClaw 위의 다단계 조직. 제안·심의·반려·집행 단계를 나누고 역할마다 workspace·모델·스킬을 지정. 실시간 칸반·타임라인·상태 전이 검증·병렬 분배가 있어 실행 이력/검토 업무 분리를 참고하기 좋다. 역사적 중국 관제에 맞춘 역할이며 범용 클라우드 컴퓨터 제품은 아님. README의 팀 규모 수치가 저장소 설명과 달라 고정 인원 수는 생략. |
| 29 | 16,480 | [mobile-dev-inc/Maestro](https://github.com/mobile-dev-inc/Maestro) · Apache-2.0 | 실행 도구 | Android 에뮬레이터·실기기, iOS Simulator에서 같은 YAML 형식으로 앱 플로우를 시험한다. **한계:** 물리 iOS 기기는 지원하지 않는다. 봇 카탈로그나 배포 도구가 아니다. |
| 30 | 16,455 | [Paradev(구 Superset)](https://github.com/ParadevAI/Paradev) · [MIT](https://github.com/ParadevAI/Paradev/blob/main/LICENSE.md) | 개발 작업대 | 태스크별 worktree·터미널, 상태 사이드바, Checks·리뷰 스레드·merge가 연결된 PR 창, 워크스페이스별 웹 미리 보기 **한계:** README가 원격 호스트·iOS·예약/이벤트 자동화를 Pro로 표시. macOS 중심, Linux 실험판, Windows 미제공. Apache Superset과 무관. |
| 31 | 15,865 | [Eigent](https://github.com/eigent-ai/eigent) · Apache-2.0 | 팀 운영·런타임 | CAMEL 기반 Cowork 데스크톱. 단일 작업자 또는 계획자·조정자·병렬 전문 작업자, 브라우저/터미널·예약 자동화. [계획자·조정자 구성 코드](https://github.com/eigent-ai/eigent/blob/main/backend/app/agent/factory/managed_workforce.py). 계정 없는 독립 로컬 모드, 클라우드 연결 모드와 별도 관리형/기업 상품. 데스크톱 작업 수행/산출물 UX가 중심. 고정 워크플로·multi-round workforce는 README 로드맵에 있어 이미 출시한 것으로 세지 않음. |
| 32 | 14,998 | [Orchestrator.inc(구 ComposioHQ/agent-orchestrator)](https://github.com/OrchestratorInc/agent-orchestrator) · Apache-2.0 | 개발 작업대 | 프로젝트 주 에이전트가 계획→조각별 워커·브랜치·worktree 배정. 세션·PR·CI·리뷰로 보드 이동, 실패/충돌/댓글은 해당 워커로 반환, 별도 PR 리뷰어. 태스크별 모델, 워커별 브라우저, 모바일 승인, [호스팅 클라우드 워커](https://docs.orchestrator.inc/guides/cloud). [리셋 재개 코드](https://github.com/OrchestratorInc/agent-orchestrator/blob/main/backend/internal/service/chat/usage_limit.go): 알려진 리셋 시각이 있어야 실패한 해당 턴을 예약 **한계:** Desk의 지시→병렬 분할→사람 개입→PR까지 가장 가까운 구현. PR/CI 기반 상태와 중앙 `af`가 증거로 `run.done`을 확정하는 책임은 구분해야 한다. 클라우드 서비스 자체의 라이선스와 자가 호스팅 가능성은 루트 Apache 표시만으로 보장되지 않는다. |
| 33 | 14,623 | [Aperant(구 Auto Claude)](https://github.com/AndyMik90/Aperant) · AGPL-3.0 | 개발 작업대 | 데스크톱 칸반, 계획·구현·QA 루프, 격리 worktree **한계:** 공개 [2.7.6 안정판](https://github.com/AndyMik90/Aperant/releases/tag/v2.7.6)은 2.x 유지보수선, Claude CLI/구독 전제. README가 설명하는 3.0 클라우드 재구축은 현행 안정판 기능이 아니다. |
| 34 | 12,924 | [HumanLayer](https://github.com/humanlayer/humanlayer) · Apache-2.0(일부 vendored MIT) | 개발 작업대 | 보유 장비의 데몬에서 Claude Code·Codex·OpenCode·Pi 실행. 팀이 웹·데스크톱에서 작업·세션·계획·리뷰를 공유 **한계:** SDK만 있는 프로젝트가 아니다. 여러 호스트 상태 동기화를 참고할 수 있으나 AWS 자가 호스팅 참조 구성은 Desk의 단일 로컬 CLI보다 무겁다. |
| 35 | 10,788 | [Mobile MCP](https://github.com/mobile-next/mobile-mcp) · Apache-2.0 | 역할·구성요소 | [도구·선행 조건](https://github.com/mobile-next/mobile-mcp#readme): iOS/Android 시뮬레이터·에뮬레이터·실기기에서 접근성 트리·탭·스크린샷·화면 녹화 시작/저장·기기 로그 지원. ‘iOS QA’, ‘Android QA’ 둘에 붙일 공통 실행 어댑터. **한계:** 기기나 부팅된 시뮬레이터, iOS Xcode/Android adb 등 환경 필요. 별도 클라우드 상품 없이 로컬 사용 가능. 합격 기준·증거 등록은 Desk가 맡아야 한다. |
| 36 | 9,684 | [HarnessMD/munder-difflin](https://github.com/HarnessMD/munder-difflin) · MIT 코드 / 별도 아트 | 봇 팀 | 에이전트마다 역할·모델·CLI를 지정하고 로컬 Git 폴더에서 메모·우편함·작업판을 공유한다. **한계:** 공유 파일을 작업 상태로 쓰는 방식은 Desk 원장과 충돌한다. 코드는 MIT지만 픽셀 아트는 별도 조건이다. |
| 37 | 9,515 | [Orkas](https://github.com/Orkas-AI/Orkas) · MIT 공개 빌드 | 팀 운영·런타임 | Commander가 프로젝트 목표를 할 일로 쪼개고 16개 기본 전문가 및 Claude Code/Codex/OpenClaw/Hermes 등에 배정. 지침·메모리·파일과 프로젝트별 일감, 사용자 검토, 자동 진행, 예약 루틴. 휴면 뒤 최근 12시간 범위 보충 실행은 데스크톱 예약 복구 사례이지 공급자 쿼터 복구가 아니다. **공동 프로젝트·클라우드 동기화·웹앱 게시 기능은 패키징 제품 전용**이라고 README에 명시. OSS만으로 팀 공유까지 된다고 소개하면 안 됨. |
| 38 | 9,412 | [elie222/rakazo](https://github.com/elie222/rakazo) · Apache-2.0 | 봇 팀 | 단체 대화에서 일을 나누고 실시간 화면을 사람이 인계받는다. 기본 로컬 Docker, 선택형 원격 샌드박스, 예약·웹훅까지 이어진다. **한계:** 서버가 켜져 있어야 상시 실행된다. PostgreSQL과 실행 환경을 운영해야 하며 QA 게이트는 별도다. |
| 39 | 8,848 | [Claude Squad](https://github.com/smtg-ai/claude-squad) · AGPL-3.0 | 개발 작업대 | 한 TUI에서 tmux 기반 여러 세션을 백그라운드 실행, 태스크마다 Git 격리, 변경을 검토한 뒤 반영/push **한계:** GUI나 PM이 아니라 최소 실행·검토 조작을 비교하는 기준. |
| 40 | 7,142 | [Anil-matcha/suparagent](https://github.com/Anil-matcha/suparagent) · Apache-2.0 | 봇 팀 | 리더가 1~4명에게 비동기로 위임한다. Work 화면에서 부모 작업·담당자·대기 이유·승인·중지를 본다. 공유 지침도 있다. **한계:** 방 대화 자체는 순차 응답이다. 팀 도구는 Claude/Codex용이고 셀프호스트는 실험 단계다. 자체 jobs DB를 Desk에 복제하지 않는다. |
| 41 | 6,288 | [Emdash Classic](https://github.com/generalaction/emdash) · [Apache-2.0](https://github.com/generalaction/emdash/blob/main/LICENSE.md) | 개발 작업대 | Linear·GitHub·Jira 등에서 티켓→에이전트, 로컬/SSH worktree 병렬 실행, diff·PR·CI·merge. 수명주기 훅으로 상태/재개 추적 **한계:** **공개 저장소는 Classic**이다. README는 팀·클라우드 제품 Emdash로 별도 안내하므로 두 제품 기능을 합치지 말 것. |
| 42 | 6,087 | [AgentTeams](https://github.com/agentscope-ai/AgentTeams) · Apache-2.0 | 팀 운영·런타임 | Manager가 OpenClaw/QwenPaw/Hermes 등 여러 워커 컨테이너에 할당. Matrix 팀 방·감사 가능한 인간 개입·장기 프로젝트의 작업 보드/첨부/코딩 실행/추적/일시 중지·재개. [1.2.7 릴리스](https://github.com/agentscope-ai/AgentTeams/releases/tag/v1.2.7), [대시보드](https://github.com/agentscope-ai/AgentTeams/blob/main/docs/usage/dashboard.md)는 [별도 Apache-2.0 저장소](https://github.com/agentteams-group/agentteams-dashboard). 사용자가 실행하는 Agent 자체보다는 상위 제어 계층. |
| 43 | 5,860 | [rlaope/oh-my-hermes](https://github.com/rlaope/oh-my-hermes) · MIT | 역할·플레이북 | 작업별 역할·모델·effort, 병렬 처리와 증거 요구를 문서화했다. **한계:** 독립 제품이 아니라 Hermes에 붙이는 플러그인이다. |
| 44 | 4,965 | [modelflare-ai/AnyModelBot](https://github.com/modelflare-ai/AnyModelBot) · MIT | 개인·상시 비서 | 봇마다 작업 화면과 결과물을 보여준다. 모델별 비용·일별 사용량이 보여 프로젝트 설정 참고에 좋다. **한계:** 봇 간 위임은 README의 미완료 로드맵이다. 데스크톱 조작은 OS·권한에 의존하고 모델 요청은 설정한 공급자에게 나간다. |
| 45 | 4,599 | [Agent of Empires](https://github.com/agent-of-empires/agent-of-empires) · MIT(일부 third-party Apache-2.0) | 개발 작업대 | 영속 tmux 세션, 에이전트 상태·알림, 선택적 worktree/컨테이너, TUI·웹·CLI·HTTP API와 모바일 diff **한계:** SSH 종료 후 살아 있는 세션을 재접속하는 것과 모델 한도 리셋 때 작업을 재개하는 것은 다르다. |
| 46 | 4,562 | [Codeg](https://github.com/spacering-net/codeg) · Apache-2.0 | 개발 작업대 | `@`로 에이전트에 위임하면 진행이 원 대화로 스트리밍. [다중 에이전트](https://docs.codeg.app/guide/multi-agent), [스케줄/주문형 자동화](https://docs.codeg.app/guide/automations), [토큰 보고서](https://docs.codeg.app/guide/token-usage). 이슈·PR→할 일, worktree·live diff·merge 편집기 **한계:** 한 대화에서 위임·관찰하기에 가깝다. 비용 추세를 보는 것과 한도 복구는 다르다. Computer Use는 preview. |
| 47 | 4,226 | [Cumora](https://github.com/yetone/cumora) · MIT | 팀 운영·런타임 | 사람과 에이전트가 같은 명단·DM·팀 채팅·칸반·캘린더에서 일감을 가져간다. 기억·페르소나 유지, 클라우드 방식은 agent별 Kubernetes pod, BYOA는 자기 PC의 Claude Code/Codex 데몬으로 연결. 두 경로 모두 호출 비용 원장. Org chart보다는 팀 채팅 중심이며 관리형 서비스 이용과 자가 배포의 운영 부담은 다르다. |
| 48 | 4,195 | [Clawith](https://github.com/dataelement/Clawith) · Apache-2.0 | 팀 운영·런타임 | Agent별 `soul.md`, `memory.md`, 전용 파일시스템·도구와 회사 조직도, 업무 위임, 공유 지식, 승인·감사. cron, 시각·간격, 폴링·메시지·웹훅으로 해당 직원을 깨운다. 자체 호스팅 및 [Cloud](https://cloud.clawith.ai). 영구 역할·루틴 참고용; 소스→PR→검증 산출물 화면의 대안인지는 자료로 확인하지 못함. |
| 49 | 3,635 | [TinyAGI](https://github.com/TinyAGI/tinyagi) · MIT | 팀 운영·런타임 | TinyOffice 웹에서 프로젝트별 칸반·팀·큐·로그, 역할별 격리 디렉터리와 heartbeat. [팀 호출](https://github.com/TinyAGI/tinyagi/blob/main/docs/TEAMS.md)은 순차 인계 또는 복수 @멘션 병렬 분배. OS/클라우드 컴퓨터 격리와 동일하지 않다. |
| 50 | 3,227 | [Automaker](https://github.com/AutoMaker-Org/automaker) · MIT | 개발 작업대 | Claude Agent SDK를 쓰는 데스크톱/웹 칸반. 기능 카드에서 자율 구현 후 격리 worktree에서 테스트·커밋 **한계:** SDK 자체가 아닌 앱이나 [LICENSE의 명시적 공지](https://github.com/AutoMaker-Org/automaker/blob/main/LICENSE)로 적극 유지보수 중단. 레퍼런스 용도. |
| 51 | 3,128 | [Crystal](https://github.com/stravu/crystal) · MIT | 개발 작업대 | 여러 Claude Code·Codex worktree의 대안 비교·테스트용 데스크톱 **한계:** 원 프로젝트가 deprecated이며 후속은 Nimbalyst. Crystal 별 수를 후속에 합산하지 않는다. |
| 52 | 2,825 | [Memoh](https://github.com/felinics/Memoh) · AGPL-3.0 | 팀 운영·런타임 | 웹 UI·메신저에서 상주하는 에이전트별 컴퓨터(파일·브라우저·데스크톱·네트워크), 장기 메모리, 예약 실행. Claude Code/Codex를 작업 공간에 넣을 수 있다. Memoh Cloud 또는 직접 운영. **봇별 컴퓨터**를 보는 데 적합하나 조정자가 DAG·PR을 관리한다는 근거는 별개. 네트워크 카피레프트, MIT 아님. |
| 53 | 2,525 | [777genius/agent-teams-ai](https://github.com/777genius/agent-teams-ai) · AGPL-3.0 | 봇 팀 | 역할별 병렬 팀 구성, 상호 리뷰, 칸반과 작업별 토큰 사용량을 한 데스크톱에 모았다. **한계:** 에이전트가 자체 작업을 만들고 상태를 변경한다. 리뷰 의견을 그대로 `run.done`으로 쓸 수 없다. |
| 54 | 2,390 | [leepokai/Codync](https://github.com/leepokai/Codync) · Apache-2.0 | 봇 팀 | 로컬 코딩 CLI를 폴더·권한별 영구 봇으로 만들고 iPhone에서 승인한다. Rust 호스트와 여러 클라이언트의 분리가 Desk와 비슷하다. **한계:** 단체 대화의 응답은 차례대로다. 각 컴퓨터의 작업자를 원격으로 쓰는 것과 클라우드 VM을 제공하는 것은 다르다. |
| 55 | 2,096 | [Nimbalyst](https://github.com/nimbalyst/nimbalyst) · MIT | 개발 작업대 | worktree별 세션을 칸반으로 추적·검색·재개, 파일↔세션 연결. Markdown·모형·다이어그램의 렌더된 변경을 하나씩 수락/거절. 모바일 승인/응답 **한계:** 코드 밖의 작업 산출물 리뷰에 유용. [라이선스 범위](https://github.com/nimbalyst/nimbalyst/blob/main/LICENSING.md)상 클라우드 협업 sync 서버는 별도 프로젝트. |
| 56 | 2,081 | [Xum(구 Coder Mux)](https://github.com/coder/xum) · AGPL-3.0 | 개발 작업대 | 격리 작업공간 간 Git 차이, 복수 모델, Plan/Exec, 모드별 지침, VS Code 연결 **한계:** 범용 CLI 세션을 감싸는 Paradev/Emdash와 달리 자체 에이전트 루프를 사용한다. |
| 57 | 1,910 | [agentes.chat](https://github.com/agentes-chat/agentes-chat) · AGPL-3.0-only / 별도 상용 라이선스 | 팀 운영·런타임 | Grok Bot 자체 클론이 아니라 여러 제품에서 데이터를 가져오는 Slack형 팀 채팅. 직원별 역할·모델·월예산·승인 담당자, 작업 보드→PR, 이벤트 루틴. 자체 호스팅 기본은 서버 러너, 별도 VM/노트북 연결 가능, **Cloud에서는 workspace별 컴퓨터**. 브라우저 관찰/인계와 모바일 앱은 **베타**. [재배포 조건/추가 허용](https://github.com/agentes-chat/agentes-chat#license). |
| 58 | 1,432 | [amplifthq/openmeld](https://github.com/amplifthq/openmeld) · MIT | 봇 팀 | Center Agent와 각자의 로컬 에이전트가 같은 Space에서 문맥·파일을 공유한다. 클라우드와 로컬을 한 작업공간에 표시한다. **한계:** 로컬 에이전트를 연결해도 협업 서버가 셀프호스트되는 건 아니다. 독립 설치의 전체 절차가 아직 공식 문서에 없다. |
| 59 | 1,289 | [Agent Deck](https://github.com/asheshgoplani/agent-deck) · MIT | 개발 작업대 | 에이전트 상태 TUI·web, worktree/샌드박스, [Conductor와 watchers](https://github.com/asheshgoplani/agent-deck/blob/main/docs/guide/conductor.md), [비용·한도](https://github.com/asheshgoplani/agent-deck/blob/main/docs/guide/tools.md). 기존 Grok 등 외부 어시스턴트를 읽기 전용부터 연결 가능 **한계:** Grok형 비서를 실행 현황판에 연결하는 패턴이지, 시각적 QA 기관을 갖춘 제품은 아니다. |
| 60 | 1,193 | [getsentry/skills](https://github.com/getsentry/skills) · Apache-2.0 | triage 스킬 | [frontend triage](https://github.com/getsentry/skills/blob/main/skills/triage-frontend-issues/SKILL.md)는 실제 이벤트와 근거를 조회하고, 변경 계획을 사람이 승인하기 전에는 보관하지 않는다. **한계:** 원 예시는 `sentry/javascript` 대상이다. |
| 61 | 1,165 | [Kandev](https://github.com/kdlbs/kandev) · AGPL-3.0 | 개발 작업대 | 단계별 모델/에이전트 지정(계획/구현/검토), 부모 세션에서 자식 태스크 분기, 크론/웹훅, worktree, SSH·Docker·클라우드 executor, 다중 저장소 PR을 한 태스크에서 검토 **한계:** 저별점 중 Desk에 가장 직접적. **역할·메모리·예산·승인함·루틴을 모은 [Office mode](https://github.com/kdlbs/kandev/blob/main/docs/public/office.md)는 구현됐지만 실험 단계, 프로덕션 기본 off.** 핵심 칸반 기능과 구분. |
| 62 | 1,120 | [rerun-build/rerun](https://github.com/rerun-build/rerun) · AGPL-3.0 | 봇 팀 | Chief of Staff가 목표를 듣고 팀을 꾸린다. 역할별 컴퓨터·메모리와 전체 작업판이 함께 있어 스크린샷의 흐름과 가깝다. **한계:** 단순 클라이언트가 아니라 자체 팀 실행기다. AGPL 코드 결합은 MIT 코드 결합과 조건이 다르다. |
| 63 | 1,102 | [Parallel Code](https://github.com/johannesjo/parallel-code) · MIT | 개발 작업대 | 독립 모델 2차 리뷰, diff 줄 댓글·변경 안내·UI 전후 스크린샷, 작업별 worktree, arena에서 한 요구를 2~4개 에이전트로 비교 **한계:** QA 역할과 변경 근거 UX에 직접적. 로컬 실행이므로 노트북을 꺼도 계속 일하는 클라우드 워커 대안은 아니다. |
| 64 | 1,043 | [melandlabs/openloomi](https://github.com/melandlabs/openloomi) · Apache-2.0 | 개인·상시 비서 | 여러 업무 채널의 신호를 사람이 누를 결정 카드로 모은다. INBOX의 정보량을 줄이는 참고다. **한계:** 개발 스레드마다 브랜치를 만들고 QA를 판정하는 시스템과는 목적이 다르다. |
| 65 | 983 | [ling-stack-org/ling-stack](https://github.com/ling-stack-org/ling-stack) · MIT | 봇 팀 | 로컬 프로젝트 채널에 서로 다른 모델의 검토와 요약, 도구 승인, 결과를 모은다. **한계:** 소스 우선 알파다. 예시 화면은 샘플이며 네이티브 컴퓨터 조작과 배포는 플랫폼별 상태가 다르다. |
| 66 | 958 | [BotHarness/DeepSeekBot](https://github.com/BotHarness/DeepSeekBot) · MIT | 봇 팀 | DSH의 Tobs 플러그인. 연구·디자인·개발 봇의 개별 기억, 그룹 위임, 예약, 사람이 인계받는 데스크톱이 있다. **한계:** 독립형 Desk가 아니라 DeepSeek Harness가 필요하고, 백그라운드 작업에는 호스트가 온라인이어야 한다. |
| 67 | 920 | [rome-os/rome](https://github.com/rome-os/rome) · MIT | 개인·상시 비서 | 지속 메모리·예약·사용자 승인 아래 반복 업무 절차를 누적시킨다. **한계:** 에이전트가 자체 절차를 개선하는 것이 중심이다. 검증되지 않은 지침의 자동 적용은 Desk 정책과 맞지 않는다. |
| 68 | 755 | [nuphos/nuphos](https://github.com/nuphos/nuphos) · Apache-2.0 (LICENSE 본문) | 봇 팀 | 공용 채팅에서 같은 봇의 도구 호출을 보고, 로컬·자체 서버·관리형 컴퓨터에 연결한다. 팀에 스킬 접근권을 나눠 준다. **한계:** 셀프호스트판은 관리형 런타임 프로비저닝과 관리형 백업을 제공하지 않는다. 직접 배치해야 한다. |
| 69 | 721 | [unicodef1wn/grokbot-field-notes](https://github.com/unicodef1wn/grokbot-field-notes) · MIT | 역할·플레이북 | 재현 후 수정하고 PR에 증거를 붙이는 운영 규칙과 역할별 플레이북을 읽을 수 있다. **한계:** 외부 관찰자가 정리한 문서 모음이다. xAI 공식 소프트웨어나 실행기는 아니다. |
| 70 | 686 | [alexsergivan/kwant](https://github.com/alexsergivan/kwant) · AGPL-3.0-only | 봇 팀 | 작업별 worktree, 다른 모델의 재검사, 증거·미검사 사유·반려를 모은 리뷰 INBOX가 있다. QA 화면에 가장 가까운 직접 후보. **한계:** 자체 완료 규칙과 원장이 있다. Desk는 화면 구성을 참고하고 판정은 `af`에 둔다. 현행 소스는 AGPL이다. |
| 71 | 660 | [vstorm-co/agenticos](https://github.com/vstorm-co/agenticos) · Apache-2.0 | 봇 팀 | 회사 공유 채팅, 예산·승인·감사와 승인한 로컬 폴더의 CLI를 연결한다. **한계:** 모바일 네이티브는 개발 빌드 단계다. 역할·조직 권한까지 있는 서버는 개인 개발 Desk보다 운영 범위가 넓다. |
| 72 | 567 | [zai-org/Synapse](https://github.com/zai-org/Synapse) · Apache-2.0 | 봇 팀 | 공유 대화를 기준으로 역할별 세션·메모리·도구 접근·로컬 장치를 분리한다. **한계:** 대화 자체가 실행 경계다. 저장소/run 단위의 격리 증명이나 Git 통합을 대신하지 않는다. |
| 73 | 445 | [fayazara/coworkers](https://github.com/fayazara/coworkers) · MIT | 봇 팀 | 봇별 컴퓨터·브라우저와 백그라운드 작업을 Cloudflare에서 제공하는 구현을 볼 수 있다. **한계:** Workers Paid 플랜이 필요하다. 기존 로컬 러너의 중립적인 대체재는 아니다. |
| 74 | 440 | [SouravBeraAkaSpeed/xiryn](https://github.com/SouravBeraAkaSpeed/xiryn) · MIT | 봇 팀 | 봇마다 Docker Linux 데스크톱을 띄우고 로컬 모델과 비용 중단 한도를 선택할 수 있다. **한계:** 단일 사용자 중심이다. Linux 데스크톱은 iOS Simulator 실행 환경이 아니다. |
| 75 | 406 | [davidondrej/superbot](https://github.com/davidondrej/superbot) · MIT | 봇 팀 | 역할별 메모리를 평문 파일로 유지하고 VPS에서 봇의 승인·루틴을 돌린다. **한계:** 봇이 직접 cron 작업을 만든다. 이 동작을 그대로 들이면 Desk의 예약 시작 제한과 맞지 않는다. |
| 76 | 380 | [egoist/lorca](https://github.com/egoist/lorca) · GPL-3.0 | 봇 팀 | Rust CLI에 UI를 얹고, 장치를 페어링해 그룹 대화·봇 간 인계를 제공한다. **한계:** 개인용 메신저가 중심이다. 실제 PR 검증기는 별도로 필요하고 코드는 GPL이다. |
| 77 | 295 | [pdparchitect/noodle](https://github.com/pdparchitect/noodle) · Apache-2.0 | 봇 팀 | 각자의 작업공간·이력을 가진 에이전트를 Apple 기기에서 그룹으로 묶는다. 봇이 만든 앱도 분리해 보여준다. **한계:** Apple 클라이언트 중심의 결과물 UX다. 병합 가능한지 판정하는 워크플로는 별도다. |
| 78 | 284 | [nickvasilescu/orgo-teammates](https://github.com/nickvasilescu/orgo-teammates) · MIT | 봇 팀 | 사용자가 제시한 MIT 기준점. 대표 봇·위임·메모리·Library·예약·화면 인계가 이미 같은 제품 문법이다. **한계:** 사용자당 Orgo VM 하나에서 최대 4개 봇 데스크톱을 공유한다. xAI·Orgo·Composio 의존. 로컬 컴퓨터 연결은 계획이다. |
| 79 | 216 | [Deepusleepy/t3-tots](https://github.com/Deepusleepy/t3-tots) · MIT | 브리지 | Grok Bot에서 T3 스레드 질문·승인·한도 후 재개 설정을 다루는 비공식 사례. **한계:** T3 내부 WebSocket/DB에 결합되어 있다. Desk에서는 `af`의 공개 계약만 쓴다. |
| 80 | 208 | [kunchenguid/grok-ship](https://github.com/kunchenguid/grok-ship) · MIT | 역할·플레이북 | 프로젝트별 담당자가 Cursor 클라우드 작업을 지휘하는 운영 규칙, 수정 전 조사와 PR 전 리뷰를 나눈다. **한계:** Grok Bot을 전제하고 자체 SQLite backlog를 쓴다. Desk의 실행 원장 대체재가 아니다. |
| 81 | 149 | [cobusgreyling/grok-bot-templates](https://github.com/cobusgreyling/grok-bot-templates) · MIT | 역할·플레이북 | 직무·권한 경계·산출물·첫 작업·루틴을 명시하는 템플릿 구조를 볼 수 있다. **한계:** 템플릿 평가 점수는 명세 완결성이지 실제로 업무를 수행했다는 증거가 아니다. |
| 82 | 145 | [runta-dev/errand](https://github.com/runta-dev/errand) · Apache-2.0 | 봇 팀 | Mac을 닫아도 각 팀원의 클라우드 컴퓨터에 파일과 대화가 남는다. 사이드바와 라이브 화면 구성이 단순하다. **한계:** 컴퓨터가 Runta Runtime에 의존한다. 로컬 러너와 클라우드를 자유로이 바꾸는 설계는 아니다. |
| 83 | 132 | [wolfqing/OpenSuperBot](https://github.com/wolfqing/OpenSuperBot) · MIT | 봇 팀 | 자기 장비에 봇별 Docker 컴퓨터를 두거나 브라우저와 폴더만으로 시작할 수 있다. **한계:** Docker 없는 브라우저·폴더 모드는 별도 VM과 같은 격리 경계가 아니다. |
| 84 | 124 | [5dive-ai/5dive](https://github.com/5dive-ai/5dive) · MIT | 봇 팀 | CLI 봇을 지속 Linux 서비스로 두고 작업 공유·위임·교차검사를 한다. 서버 실행 구조를 읽기 좋다. **한계:** Linux 서비스 운영이 전제다. 메신저/서버 운영과 Desk의 PR 증거 화면은 별개다. |
| 85 | 85 | [CodeDen](https://github.com/leonvanzyl/codeden) · MIT | Desk 원형 | 전 프로젝트 orchestrator→프로젝트별 PM→작업 세션, 통합 승인함·실패·예산, 프로젝트별 루틴, 테스트/스크린샷 첨부·교차 공급자 리뷰, provider별 `AGENTS.md`/`CLAUDE.md`. [증거 첨부 도구](https://github.com/leonvanzyl/codeden/blob/main/apps/server/src/mcp/tools/github/attach-evidence.ts) **한계:** Desk 포크의 **대조군**, 독립 후보 수에 중복 산입하지 않는다. 로컬 중심이며 한도 소진 시 타 공급자에 요약+코드를 인계하는 것과 같은 공급자의 정각 재개는 다르다. |
| 86 | 84 | [splashxmoon/friday](https://github.com/splashxmoon/friday) · MIT | 봇 팀 | 로컬 코딩 에이전트들의 그룹 대화와 작업판, 상호 검토를 한 앱에 모았다. **한계:** 로컬 중심이므로 클라우드 컴퓨터 배정과 내구성 있는 완료 판정은 별도로 설계해야 한다. |
| 87 | 79 | [Crokily/pi-durable-bot](https://github.com/Crokily/pi-durable-bot) · MIT | 개인·상시 비서 | 팀 채널의 메시지를 듣고 봇이 자기 컴퓨터에서 길게 일하는 구조다. **한계:** 선제 실행이 중심이다. 예약·외부 메시지를 사용자 승인으로 해석하지 않는 Desk와 경계가 다르다. |
| 88 | 74 | [Vibe Kanban Indie](https://github.com/dexloom/vibe-kanban-indie) · Apache-2.0 | 개발 작업대 | [공식 fork API](https://api.github.com/repos/dexloom/vibe-kanban-indie)에서 `parent=BloopAI/vibe-kanban`. 단독 개발자용 self-hosted 포크. TUI, Telegram worktree별 알림, Claude 플러그인을 통한 PM/승인 도구 **한계:** 팀 SaaS의 공식 후계가 아니다. 8/18 마지막 push. [다른 직접 포크](https://api.github.com/repos/BloopAI/vibe-kanban/forks?sort=stargazers) `tryemerge/vibe-factory` 65별 Apache-2.0은 2025-12-29 마지막 push로 4월 철수 뒤의 후속판이 아니다. |
| 89 | 71 | [CigaleAI/guilds](https://github.com/CigaleAI/guilds) · AGPL-3.0 | 봇 팀 | 역할·모델·도구가 다른 상시 팀이 채팅·노트·기록을 공유한다. **한계:** 공유 기록과 `af` 검증 원장은 다른 데이터다. 코드를 섞을 때는 AGPL을 고려해야 한다. |
| 90 | 49 | [hackyguru/botato](https://github.com/hackyguru/botato) · Apache-2.0 | 봇 팀 | 로컬 우선 봇의 기억·일정·컴퓨터를 한곳에서 관리한다. **한계:** 공식 문서상 모든 릴리스가 프리릴리스다. 실계정이나 내부 배포 권한을 맡길 근거가 아니다. |
| 91 | 49 | [mandarwagh9/botroster](https://github.com/mandarwagh9/botroster) · Apache-2.0 | 봇 팀 | 봇마다 대화·메모리·일정이 있고 하나의 지속 컴퓨터를 함께 쓴다. **한계:** 브라우저·셸·파일시스템이 공유돼 독립된 워커 환경이 필요한 작업에는 부적합하다. |
| 92 | 26 | [Z4YT0N/OpenGrokBot](https://github.com/Z4YT0N/OpenGrokBot) · MIT | 봇 팀 | 서로 다른 페르소나가 한 그룹 대화에서 역할을 나누는 소형 예제다. **한계:** 토론 내역은 구현·시험 증거와 다르다. 이름이 비슷한 OpenMausBot과 별도 저장소다. |
| 93 | 19 | [anomaliaso/anomalia](https://github.com/anomaliaso/anomalia) · Apache-2.0 | 봇 팀 | 마케팅 직무에 맞춰 봇을 미리 구성하는 예다. **한계:** 개발 팀이 아니라 마케팅에 특화돼 QA·모바일 실행 참고로는 약하다. |
| 94 | 18 | [gmpetrov/brigade](https://github.com/gmpetrov/brigade) · MIT | 봇 팀 | 역할·메모리·컴퓨터를 가진 팀원에게 스레드로 요청한다. 로컬과 관리형을 구분한다. **한계:** Mac/Linux 로컬 또는 자체 서비스 운영의 비교 사례다. 증거 기반 개발 완료는 확인하지 않았다. |
| 95 | 18 | [Studio1-OSS/OpenCrewBot](https://github.com/Studio1-OSS/OpenCrewBot) · MIT | 봇 팀 | 모델·도구·`MEMORY.md`를 봇별로 나누고 클라우드 브라우저를 인계받는다. **한계:** 초기 템플릿이고 데모 내용은 연출된 예시라고 명시한다. 브라우저는 Browserbase에 의존한다. |
| 96 | 15 | [kadaliao/open-super-agent](https://github.com/kadaliao/open-super-agent) · MIT | 봇 팀 | 그룹에서 일을 넘기고 백그라운드에서 진행한다. 로그인 등에서 사람이 화면을 인계받는다. **한계:** 사용자 Mac 제어와 봇 전용 컴퓨터는 다른 권한이다. 증거 검증·PR 승인은 별개다. |
| 97 | 10 | [Leka74/openbot](https://github.com/Leka74/openbot) · MIT | 봇 팀 | 자체 서버에서 역할·코딩 에이전트·컴퓨터를 배정해 웹·휴대폰으로 대화한다. **한계:** 상시 서버를 운영해야 하며 CopilotKit 또는 nightly-labs의 동명 프로젝트가 아니다. |
| 98 | 6 | [nickylin/OpenGrokBot](https://github.com/nickylin/OpenGrokBot) · MIT | 소규모 봇·런타임 | 기존 봇이 일을 인계하고 로컬 모델이나 외부 모델을 골라 내 컴퓨터에서 팀을 운용한다. **한계:** macOS 배포본은 미서명이다. 클라우드 컴퓨터가 기본 제공되지는 않는다. |
| 99 | 5 | [noid-one/noid-bot](https://github.com/noid-one/noid-bot) · MIT | 소규모 봇·런타임 | Pi Durable 기반 지속 봇들을 모바일 웹에서 운용한다. 데스크톱·브라우저를 함께 보며 인계하기 쉽다. **한계:** 모든 봇이 컴퓨터 한 대를 공유한다. 워커별 격리나 클라우드 VM과 다르다. |
| 100 | 3 | [jooler/kepcup](https://github.com/jooler/kepcup) · GPL-3.0 | 소규모 봇·런타임 | 응답을 담당하는 루프와 실제 실행 루프를 분리해 긴 작업 중에도 사람과 대화한다. **한계:** 자체 실행 이력을 기본 대화에서 분리해 보여준다. 검증 결과를 모을 별도 화면이 필요하다. |
| 101 | 2 | [dostigus/dostigus](https://github.com/dostigus/dostigus) · MIT | 소규모 봇·런타임 | Chat·Bots·Dashboard가 있는 자체 호스팅 호스트. 프로젝트별 Architect, 증거를 보는 승인/출시라는 목표가 Desk와 가깝다. **한계:** README가 Projects와 Runs를 후속 단계라고 명시한다. 지금 쓸 수 있는 개발 공장으로 세지 않는다. |
| 102 | 2 | [treysweeney3/botter](https://github.com/treysweeney3/botter) · Apache-2.0 | 소규모 봇·런타임 | 네이티브 macOS 화면에서 직무, 메모리, 루틴, 승인 경계가 다른 Hermes 봇 명단을 관리한다. **한계:** Hermes 설정·프로필·HTTP API 및 외부 통신 설정에 의존하고 클라우드 실행은 없다. |
| 103 | 1 | [Charlsz/sora](https://github.com/Charlsz/sora) · MIT | 소규모 봇·런타임 | 채팅과 봇의 실제 데스크톱을 나란히 보여주고 사람이 관찰하거나 연다. **한계:** E2B 키와 모델 공급자가 필요하다. 로컬 파일만으로 실행되는 작업실은 아니다. |
| 104 | 1 | [common-creation/codexbot](https://github.com/common-creation/codexbot) · MIT | 소규모 봇·런타임 | 버전이 있는 역할 지침·모델·추론 수준과 에이전트마다 데스크톱·브라우저·네트워크를 분리한다. **한계:** 단일 호스트·Codex 전용이며 관리자가 고른 홈 디렉터리는 의도적으로 공유한다. |
| 105 | 1 | [dim-pan/overtime](https://github.com/dim-pan/overtime) · Apache-2.0 | 소규모 봇·런타임 | Claude Code·Codex 작업자의 단계·diff를 채팅 대신 작업 화면에 모은다. **한계:** README의 규모 주장에 대해 실제 동시 실행 성능은 확인하지 않았다. |
| 106 | 1 | [pmwasim/OpenBot](https://github.com/pmwasim/OpenBot) · MIT | 소규모 봇·런타임 | 로컬 모델의 도구 행동을 정책으로 검사하고 이력·감사 자료를 내려받는다. **한계:** 승인된 도구 범위 안의 단일 작업에 초점을 둔다. 다중 역할 분배판이 아니다. |
| 107 | 1 | [SilloVV/Vrac](https://github.com/SilloVV/Vrac) · Apache-2.0 | 소규모 봇·런타임 | 로컬 추론·Tauri·Docker 조합으로 클라우드에 자료를 보내지 않는 구성을 선택할 수 있다. **한계:** 프로젝트 PR 검토·모바일 QA보다 개인 비서에 가깝다. |
| 108 | 1 | [stanley50z/cua-bot](https://github.com/stanley50z/cua-bot) · MIT | 소규모 봇·런타임 | 로컬 상시 서비스가 필요할 때 Cua Space의 화면을 조작한다. **한계:** 한 명의 소유자를 위한 제품이어서 팀 감독·PR 검토 보드는 별도다. |
| 109 | 0 | [dcdyouget/mac-bot](https://github.com/dcdyouget/mac-bot) · MIT | 소규모 봇·런타임 | 주 봇이 일을 나누고 작업 봇이 그룹에서 인계한다. 상시 Apple Silicon Mac과 macOS·Android 클라이언트를 전제로 한다. **한계:** iOS·Windows 클라이언트는 후속 계획이다. |
| 110 | 0 | [severusgao/hermes-office](https://github.com/severusgao/hermes-office) · MIT | 소규모 봇·런타임 | Hermes 프로필·게이트웨이 위에 로컬 프로젝트의 팀 관리와 CLI 협업 계층을 얹는다. **한계:** Hermes를 이미 선택한 경우에 적합하다. 독립 실행 코어가 아니다. |
| 111 | 0 | [tecadrise-ai/TecAdRiseBot](https://github.com/tecadrise-ai/TecAdRiseBot) · MIT | 소규모 봇·런타임 | Windows에서 작업 단계·검증·소유자 리뷰를 편집하고 에이전트가 메모리 위키를 공유한다. **한계:** Windows와 Cursor SDK 중심이다. macOS 기반 iOS QA의 실행기는 아니다. |
| 112 | 0 | [wasimjalali/usefulbot](https://github.com/wasimjalali/usefulbot) · AGPL-3.0 | 소규모 봇·런타임 | 로컬 Mac에서 기존 모델 구독으로 대화·파일·받은편지함 작업을 한다. **한계:** 단일 비서다. 직원별 인계와 병렬 PR용으로 고를 이유는 약하다. |
| 113 | 0 | [younghai/openbot](https://github.com/younghai/openbot) · Apache-2.0 | 소규모 봇·런타임 | 한국어 문서. 봇 위임과 임시 하위 에이전트를 구분하고 도구를 단일 승인·감사 경로로 보낸다. **한계:** 칸반 상태 업데이트는 도구를 통한 자기 보고다. `af` 완료 증거와 다르다. |

## 공개 저장소이지만 OSS 본표와 분리한 비교군

자체 호스팅 가능하다는 말과 코드를 원하는 목적으로 재배포할 권리는 다르다. 특히 MIT **템플릿**과 그 템플릿을 실제 가동하는 별도 라이선스 서비스는 분리해서 본다.

| 순위 | Stars | 프로젝트 / 코드 라이선스 | 종류 | 강점 · 한계 |
|---:|---:|---|---|---|
| 1 | 85,954 | [LobeHub](https://github.com/lobehub/lobehub) | 제한 라이선스 | [agent team](https://lobehub.com/docs/usage/agent/agent-team) 순차/병렬 작업과 역할·모델, [PR/체크 결과 되돌려 보내기](https://lobehub.com/docs/usage/integrations/github), 작업/일정·메모리. 셀프호스팅 가능해도 [LobeHub Community License](https://github.com/lobehub/lobehub/blob/canary/LICENSE)는 Apache-2.0에 상업적 맥락의 파생물 개발·배포 허가 조건을 더한다. 일반 Apache/OSI로 분류하지 않는다. |
| 2 | 28,844 | [cmux](https://github.com/manaflow-ai/cmux) · **혼합** | 개발 작업대 | Ghostty 기반 macOS 터미널. 사이드바에 브랜치·PR 상태·포트·최신 알림, 응답 대기 탭 강조, 브라우저 분할 **한계:** 코디네이터보다 세션 전환 UI 참고. [LICENSE](https://github.com/manaflow-ai/cmux/blob/main/LICENSE): 기본 GPL-3.0-or-later, `web/`, 여러 relay/worker 등 서버 소프트웨어는 BUSL-1.1로 프로덕션 자체 호스팅도 상업 라이선스 필요. 전체 OSS 순위에서는 분리. |
| 3 | 20,783 | [Kortix CompanyOS](https://github.com/kortix-ai/CompanyOS) (구 `kortix-ai/suna` URL 리디렉션) | 제한 라이선스 | [독립 cloud computer·병렬 handoff·사람의 승인·공유 Drive/단일 git 회사 규칙·스스로 다시 깨기](https://kortix.com/docs/guide#computers), 사용자 PC 연결, Cloud/VPC/온프레미스. [팀의 실제 PR QA 사례](https://github.com/kortix-ai/CompanyOS/blob/dev/apps/web/content/use-cases/qa-agent.mdx): PR 개설/업데이트 시 격리 세션에서 브랜치·테스트 환경 검증 후 결과 게재. 범용 제품 내장 체크 규약이 아니라 회사에서 구성해 쓰는 사례. **루트 [Elastic License 2.0](https://github.com/kortix-ai/CompanyOS/blob/dev/LICENSE)**: 주요 기능을 제3자에 호스팅/관리 서비스로 제공하는 데 제한. README 'open-source' 문구와 구분. |
| 4 | 15,513 | [cc-haha](https://github.com/NanmiCoder/cc-haha) | 제한 라이선스 | 병렬 세션·worktree·diff가 있지만 [현행 Community Source License](https://github.com/NanmiCoder/cc-haha/blob/main/LICENSE)는 OSI 라이선스가 아니라 명시한다. |
| 5 | 13,140 | [CopilotKit/OpenBot](https://github.com/CopilotKit/OpenBot) · MIT 앱 + 별도 Intelligence | 의존성·라이선스 | 봇별 브라우저·결과와 승인 카드, 기존 에이전트를 AG-UI로 연결. 개인 로컬 사용도 Intelligence 라이선스가 필요하고 Kubernetes 프로덕션은 별도 계약이다. [라이선스/의존성](https://github.com/CopilotKit/OpenBot#readme) |
| 6 | 9,657 | [nightly-labs/openbot](https://github.com/nightly-labs/openbot) · PolyForm Noncommercial | 의존성·라이선스 | 지속 세션·작업 큐·파일 인계는 밀접하나 비상업 라이선스다. 공식 문서는 기본 실행 권한도 강하다고 경고한다. CopilotKit/OpenBot과 다르다. [라이선스/의존성](https://github.com/nightly-labs/openbot/blob/main/LICENSE) |
| 7 | 7,523 | [iPolloWork](https://github.com/Devin-AXIS/iPolloWork) | 제한 라이선스 | 주 조정자·전문가, 팀 프로젝트 파일·메모리, 프로젝트 보드·제출 변경 검토. [자체 Source Available License](https://github.com/Devin-AXIS/iPolloWork/blob/main/LICENSE)의 허용 범위가 제한되므로 제외. 구 버전/DeepSeek 하네스 라이선스를 이 제품에 대입하면 안 됨. |
| 8 | 6,717 | [CopilotKit/OpenDots](https://github.com/CopilotKit/OpenDots) · MIT 템플릿 | 의존성·라이선스 | 지속 문서 Space와 봇의 인계 화면. 대화에 Intelligence가 필요하고, 지금은 같은 조직의 OpenBot 스킨으로도 제공한다. 별을 더하지 않는다. [라이선스/의존성](https://github.com/CopilotKit/OpenDots#readme) |
| 9 | 6,564 | [CopilotKit/openfuse](https://github.com/CopilotKit/openfuse) · MIT 템플릿 | 의존성·라이선스 | 브라우저·터미널·파일과 장기 실행 UI. Intelligence 프로젝트 키가 필요하며 단일 소유자 샘플과 업무용 다중 사용자 제품은 다르다. [라이선스/의존성](https://github.com/CopilotKit/openfuse#readme) |
| 10 | 4,683 | [sandbox-quantum/switch](https://github.com/sandbox-quantum/switch) · Apache-2.0 + 수정 Commons Clause | 의존성·라이선스 | 여러 메신저의 방과 개인 에이전트 연결이 강점이다. 소프트웨어·파생 기능의 판매 제한이 있어 일반 Apache가 아니다. [라이선스/의존성](https://github.com/sandbox-quantum/switch/blob/main/LICENSE) |
| 11 | 2,110 | [CopilotKit/OpenDuet](https://github.com/CopilotKit/OpenDuet) · MIT 템플릿 | 의존성·라이선스 | 우선순위·승인·아침 브리핑 화면. OpenBot 위의 스킨이며 스레드·메모리는 Intelligence에 의존한다. [라이선스/의존성](https://github.com/CopilotKit/OpenDuet#readme) |
| 12 | 1,587 | [najmuzzaman-mohammad/gawkbot](https://github.com/najmuzzaman-mohammad/gawkbot) · Sustainable Use License | 의존성·라이선스 | 로컬 Chief of Staff와 승인 UX가 가깝다. 내부·개인 사용과 제3자에게 상용으로 제공하는 것은 라이선스상 다르다. [라이선스/의존성](https://github.com/najmuzzaman-mohammad/gawkbot/blob/main/LICENSE) |
| 13 | 834 | [Helix](https://github.com/helixml/helix) | 제한 라이선스 | GPU 스트리밍 데스크톱을 병렬로 실행, 명세 작성→사람 계획 승인→샌드박스→PR→병합 칸반. [루트 구독계약](https://github.com/helixml/helix/blob/main/LICENSE.md), `for-mac/`은 독점 라이선스. 화면 참고용만. |
| 14 | 567 | [DuskBotAI/duskbot](https://github.com/DuskBotAI/duskbot) · PolyForm Noncommercial 1.0.0 | 의존성·라이선스 | 사용자 기준점. 방·개별 메모리·컴퓨터 인계·예약·승인 UI는 유용하다. 상업 이용은 별도 라이선스다. 원본 OpenMausBot의 Apache 조건을 이 포크 전체에 적용할 수 없다. [라이선스/의존성](https://github.com/DuskBotAI/duskbot/blob/main/LICENSE) |
| 15 | 310 | [xorbitsai/xagent](https://github.com/xorbitsai/xagent) · Xagent Source License | 의존성·라이선스 | 기업용 팀 배포·운영 플랫폼. 루트에 개별 조건이 있어 일반 허용형 OSS 목록에서는 제외했다. [라이선스/의존성](https://github.com/xorbitsai/xagent/blob/main/LICENSE) |
| 16 | 45 | [amajorai/ryu](https://github.com/amajorai/ryu) · Core/SDK Apache-2.0, Gateway AGPL-3.0, Desktop/UI 별도 | 의존성·라이선스 | 독립 런타임·게이트웨이 배치를 볼 수 있지만 데스크톱 UI까지 같은 조건으로 들일 수 없다. [라이선스/의존성](https://github.com/amajorai/ryu#readme) |
| 17 | 25 | [Anil-matcha/open-grok-bot](https://github.com/Anil-matcha/open-grok-bot) | 라이선스 없음 | FastAPI·Next.js 기반 로컬 역할/대화·승인 설계. README가 명시적으로 라이선스 파일이 없다고 밝힌다. 같은 작성자의 Apache-2.0 Suparagent로 취급하지 않는다. |
| 18 | 0 | [Addison16/ShipMate](https://github.com/Addison16/ShipMate) | 라이선스 불일치 | Captain이 메모리·도구·비용 한도가 있는 팀을 조정한다. API 표기와 달리 README가 PolyForm Noncommercial이라고 명시하므로 배포 권리를 가정하지 않는다. |

## 어떤 후보를 제외했나

- [AutoGen](https://github.com/microsoft/autogen) 61,956★: 보관 처리됐다. 같은 저장소의 AutoGen Studio는 프로토타이핑용이고 독립 제품의 별 수가 아니다. [OpenClaw Mission Control](https://github.com/abhi1693/openclaw-mission-control) 4,097★도 보관 상태다.
- [LangGraph](https://github.com/langchain-ai/langgraph)나 [OpenAI Agents SDK](https://github.com/openai/openai-agents-python)는 조율기를 **만들 수 있는** SDK다. 직무를 골라 맡기고 사람이 결과를 받아보는 제품과 다르다. 본표의 crewAI·Agno 등은 관리자/워커 모델 분리나 팀 메모리처럼 이번 화면과 직접 비교할 계약이 있어서 넣었다.
- 같은 계열의 별을 더하지 않았다. `CopilotKit/OpenBot`과 `nightly-labs/openbot`처럼 이름이 같은 별개 프로젝트도 있고, 반대로 OpenBot과 OpenDots처럼 다른 이름 아래 같은 런타임에 의존하기도 한다. 낮은 별 수는 기능 불합격이 아니다. 공개 조건·완성도·원본 여부가 불분명한 검색 일치 항목은 아래에 남겼다.

## 부록: 직접 대안 검색의 고유 결과 88개

필터에 걸린 원문 목록이다. **이 표 자체는 OSS나 가동 제품 인증이 아니다.** 동일한 설명만 있는 레포는 코드가 같은지 단정하지 않았다.

| Stars | 저장소 | 판별 |
|---:|---|---|
| 26,521 | [milind-soni/OpenMausBot](https://github.com/milind-soni/OpenMausBot) | 제품·구성요소 본표 |
| 9,684 | [HarnessMD/munder-difflin](https://github.com/HarnessMD/munder-difflin) | 제품·구성요소 본표 |
| 9,412 | [elie222/rakazo](https://github.com/elie222/rakazo) | 제품·구성요소 본표 |
| 7,142 | [Anil-matcha/suparagent](https://github.com/Anil-matcha/suparagent) | 제품·구성요소 본표 |
| 4,965 | [modelflare-ai/AnyModelBot](https://github.com/modelflare-ai/AnyModelBot) | 제품·구성요소 본표 |
| 2,390 | [leepokai/Codync](https://github.com/leepokai/Codync) | 제품·구성요소 본표 |
| 958 | [BotHarness/DeepSeekBot](https://github.com/BotHarness/DeepSeekBot) | 제품·구성요소 본표 |
| 920 | [rome-os/rome](https://github.com/rome-os/rome) | 제품·구성요소 본표 |
| 755 | [nuphos/nuphos](https://github.com/nuphos/nuphos) | 제품·구성요소 본표 |
| 686 | [alexsergivan/kwant](https://github.com/alexsergivan/kwant) | 제품·구성요소 본표 |
| 567 | [DuskBotAI/duskbot](https://github.com/DuskBotAI/duskbot) | 라이선스·의존성 별도 표 |
| 406 | [davidondrej/superbot](https://github.com/davidondrej/superbot) | 제품·구성요소 본표 |
| 380 | [egoist/lorca](https://github.com/egoist/lorca) | 제품·구성요소 본표 |
| 295 | [pdparchitect/noodle](https://github.com/pdparchitect/noodle) | 제품·구성요소 본표 |
| 132 | [wolfqing/OpenSuperBot](https://github.com/wolfqing/OpenSuperBot) | 제품·구성요소 본표 |
| 124 | [5dive-ai/5dive](https://github.com/5dive-ai/5dive) | 제품·구성요소 본표 |
| 84 | [splashxmoon/friday](https://github.com/splashxmoon/friday) | 제품·구성요소 본표 |
| 79 | [Crokily/pi-durable-bot](https://github.com/Crokily/pi-durable-bot) | 제품·구성요소 본표 |
| 71 | [CigaleAI/guilds](https://github.com/CigaleAI/guilds) | 제품·구성요소 본표 |
| 49 | [hackyguru/botato](https://github.com/hackyguru/botato) | 제품·구성요소 본표 |
| 49 | [mandarwagh9/botroster](https://github.com/mandarwagh9/botroster) | 제품·구성요소 본표 |
| 45 | [amajorai/ryu](https://github.com/amajorai/ryu) | 라이선스·의존성 별도 표 |
| 26 | [Z4YT0N/OpenGrokBot](https://github.com/Z4YT0N/OpenGrokBot) | 제품·구성요소 본표 |
| 25 | [Anil-matcha/open-grok-bot](https://github.com/Anil-matcha/open-grok-bot) | 라이선스·의존성 별도 표 |
| 19 | [anomaliaso/anomalia](https://github.com/anomaliaso/anomalia) | 제품·구성요소 본표 |
| 18 | [gmpetrov/brigade](https://github.com/gmpetrov/brigade) | 제품·구성요소 본표 |
| 18 | [OpenMausBot/OpenMausBot](https://github.com/OpenMausBot/OpenMausBot) | 동명 다운로드 레포. 본표의 저자·공식 원본과 구분. |
| 18 | [Studio1-OSS/OpenCrewBot](https://github.com/Studio1-OSS/OpenCrewBot) | 제품·구성요소 본표 |
| 15 | [kadaliao/open-super-agent](https://github.com/kadaliao/open-super-agent) | 제품·구성요소 본표 |
| 11 | [yangshun2005/OpenMausBot-cn](https://github.com/yangshun2005/OpenMausBot-cn) | README가 명시한 중국어 번역. 원본 중복 제외. |
| 10 | [Leka74/openbot](https://github.com/Leka74/openbot) | 제품·구성요소 본표 |
| 6 | [nickylin/OpenGrokBot](https://github.com/nickylin/OpenGrokBot) | 제품·구성요소 본표 |
| 5 | [noid-one/noid-bot](https://github.com/noid-one/noid-bot) | 제품·구성요소 본표 |
| 3 | [AgniAnt/AgniBot](https://github.com/AgniAnt/AgniBot) | 루트 OSS 라이선스·제품 수준 확인 안 함. 추천 제외. |
| 3 | [jooler/kepcup](https://github.com/jooler/kepcup) | 제품·구성요소 본표 |
| 3 | [lovelybowen/runtars](https://github.com/lovelybowen/runtars) | 기존 제품과 이름·설명 유사. 독립 구현·추가 기능 확인 안 함. |
| 2 | [dostigus/dostigus](https://github.com/dostigus/dostigus) | 제품·구성요소 본표 |
| 2 | [jellydn/awesome-bot](https://github.com/jellydn/awesome-bot) | 목록·비교·운영 가이드. 실행 제품으로 집계하지 않음. |
| 2 | [mittal-parth/companion](https://github.com/mittal-parth/companion) | 루트 OSS 라이선스·제품 수준 확인 안 함. 추천 제외. |
| 2 | [treysweeney3/botter](https://github.com/treysweeney3/botter) | 제품·구성요소 본표 |
| 1 | [0xZ0uk/PorkBot](https://github.com/0xZ0uk/PorkBot) | MIT, 단일 운영자 워크스페이스·검증 기반 구조. README가 제품 기능 출시 전제부터 설명해 완제품 순위에서는 제외. |
| 1 | [Charlsz/sora](https://github.com/Charlsz/sora) | 제품·구성요소 본표 |
| 1 | [coco-research/Coco-OpenBot](https://github.com/coco-research/Coco-OpenBot) | 기존 제품과 이름·설명 유사. 독립 구현·추가 기능 확인 안 함. |
| 1 | [common-creation/codexbot](https://github.com/common-creation/codexbot) | 제품·구성요소 본표 |
| 1 | [dasepmoch/HandBot](https://github.com/dasepmoch/HandBot) | Apache-2.0, 봇마다 로컬 Claude/Codex·컴퓨터·승인. OpenMausBot과 유사한 인터페이스이며 독립 구현 범위 확인 안 함. |
| 1 | [dim-pan/overtime](https://github.com/dim-pan/overtime) | 제품·구성요소 본표 |
| 1 | [gectcanada-sys/orgbots-une-alternative-auto-h-berg-e-Grok-Bot-OpenAI-Dots-et-Meta-Muse.](https://github.com/gectcanada-sys/orgbots-une-alternative-auto-h-berg-e-Grok-Bot-OpenAI-Dots-et-Meta-Muse.) | 기존 제품과 이름·설명 유사. 독립 구현·추가 기능 확인 안 함. |
| 1 | [Oliveir4Matheus/mimirbot](https://github.com/Oliveir4Matheus/mimirbot) | 기존 제품과 이름·설명 유사. 독립 구현·추가 기능 확인 안 함. |
| 1 | [oluwaseunmauwedo/my-dexter-bot](https://github.com/oluwaseunmauwedo/my-dexter-bot) | 루트 OSS 라이선스·제품 수준 확인 안 함. 추천 제외. |
| 1 | [pmwasim/OpenBot](https://github.com/pmwasim/OpenBot) | 제품·구성요소 본표 |
| 1 | [SilloVV/Vrac](https://github.com/SilloVV/Vrac) | 제품·구성요소 본표 |
| 1 | [stanley50z/cua-bot](https://github.com/stanley50z/cua-bot) | 제품·구성요소 본표 |
| 0 | [abdshomad/awesome-openbot-as-grok-bot-alternatives](https://github.com/abdshomad/awesome-openbot-as-grok-bot-alternatives) | 목록·비교·운영 가이드. 실행 제품으로 집계하지 않음. |
| 0 | [Addison16/ShipMate](https://github.com/Addison16/ShipMate) | 라이선스·의존성 별도 표 |
| 0 | [andokivilaid/rakazo](https://github.com/andokivilaid/rakazo) | 기존 제품과 이름·설명 유사. 독립 구현·추가 기능 확인 안 함. |
| 0 | [Ariza-ye/OpenFishBot](https://github.com/Ariza-ye/OpenFishBot) | 기존 제품과 이름·설명 유사. 독립 구현·추가 기능 확인 안 함. |
| 0 | [atpaawej/xbot](https://github.com/atpaawej/xbot) | 루트 OSS 라이선스·제품 수준 확인 안 함. 추천 제외. |
| 0 | [barry-dev-ops/barry](https://github.com/barry-dev-ops/barry) | README가 스스로 Rakazo라고 소개. 독립 제품 미집계. |
| 0 | [dcdyouget/mac-bot](https://github.com/dcdyouget/mac-bot) | 제품·구성요소 본표 |
| 0 | [deploybutler/rakazo-self-hosting-field-guide](https://github.com/deploybutler/rakazo-self-hosting-field-guide) | 목록·비교·운영 가이드. 실행 제품으로 집계하지 않음. |
| 0 | [gordidima-rgb/deloist-agent](https://github.com/gordidima-rgb/deloist-agent) | 루트 OSS 라이선스·제품 수준 확인 안 함. 추천 제외. |
| 0 | [inkscribe-org/ngai-platform](https://github.com/inkscribe-org/ngai-platform) | 기존 제품과 이름·설명 유사. 독립 구현·추가 기능 확인 안 함. |
| 0 | [johngunerli/stubot](https://github.com/johngunerli/stubot) | 루트 OSS 라이선스·제품 수준 확인 안 함. 추천 제외. |
| 0 | [Kortix-seo/grok-bot-alternative-matrix](https://github.com/Kortix-seo/grok-bot-alternative-matrix) | 목록·비교·운영 가이드. 실행 제품으로 집계하지 않음. |
| 0 | [LanSynergy/goldentrail](https://github.com/LanSynergy/goldentrail) | 기존 제품과 이름·설명 유사. 독립 구현·추가 기능 확인 안 함. |
| 0 | [Leluth/rakazo-evaluation](https://github.com/Leluth/rakazo-evaluation) | 목록·비교·운영 가이드. 실행 제품으로 집계하지 않음. |
| 0 | [mdcnick/OpenMausBot](https://github.com/mdcnick/OpenMausBot) | 기존 제품과 이름·설명 유사. 독립 구현·추가 기능 확인 안 함. |
| 0 | [mittal-parth/bindu](https://github.com/mittal-parth/bindu) | 루트 OSS 라이선스·제품 수준 확인 안 함. 추천 제외. |
| 0 | [mr-developer-88/grok_bot_alternative](https://github.com/mr-developer-88/grok_bot_alternative) | 루트 OSS 라이선스·제품 수준 확인 안 함. 추천 제외. |
| 0 | [mutalikganesh-debug/rakazo](https://github.com/mutalikganesh-debug/rakazo) | 기존 제품과 이름·설명 유사. 독립 구현·추가 기능 확인 안 함. |
| 0 | [noxidsoft/OpenMausBot](https://github.com/noxidsoft/OpenMausBot) | 기존 제품과 이름·설명 유사. 독립 구현·추가 기능 확인 안 함. |
| 0 | [openbot-org/openbot](https://github.com/openbot-org/openbot) | 루트 OSS 라이선스·제품 수준 확인 안 함. 추천 제외. |
| 0 | [Prasanth595/OpenMausBot](https://github.com/Prasanth595/OpenMausBot) | 기존 제품과 이름·설명 유사. 독립 구현·추가 기능 확인 안 함. |
| 0 | [Ryvexam/ryvoko](https://github.com/Ryvexam/ryvoko) | 기존 제품과 이름·설명 유사. 독립 구현·추가 기능 확인 안 함. |
| 0 | [severusgao/hermes-office](https://github.com/severusgao/hermes-office) | 제품·구성요소 본표 |
| 0 | [tecadrise-ai/TecAdRiseBot](https://github.com/tecadrise-ai/TecAdRiseBot) | 제품·구성요소 본표 |
| 0 | [techfundoffice/cloudbot-staging](https://github.com/techfundoffice/cloudbot-staging) | 기존 제품과 이름·설명 유사. 독립 구현·추가 기능 확인 안 함. |
| 0 | [thejasbp0-alt/Grok-bot-Alternative](https://github.com/thejasbp0-alt/Grok-bot-Alternative) | 루트 OSS 라이선스·제품 수준 확인 안 함. 추천 제외. |
| 0 | [timrekelj/mistral-bot](https://github.com/timrekelj/mistral-bot) | 루트 OSS 라이선스·제품 수준 확인 안 함. 추천 제외. |
| 0 | [TrashCan-Design/OpenBot](https://github.com/TrashCan-Design/OpenBot) | 기존 제품과 이름·설명 유사. 독립 구현·추가 기능 확인 안 함. |
| 0 | [unknownboiz/dexor](https://github.com/unknownboiz/dexor) | 루트 OSS 라이선스·제품 수준 확인 안 함. 추천 제외. |
| 0 | [warrior123-coder/OpenMausBot](https://github.com/warrior123-coder/OpenMausBot) | 기존 제품과 이름·설명 유사. 독립 구현·추가 기능 확인 안 함. |
| 0 | [wasimjalali/useful-bot-releases](https://github.com/wasimjalali/useful-bot-releases) | 루트 OSS 라이선스·제품 수준 확인 안 함. 추천 제외. |
| 0 | [wasimjalali/usefulbot](https://github.com/wasimjalali/usefulbot) | 제품·구성요소 본표 |
| 0 | [webautoscrape/rakazo](https://github.com/webautoscrape/rakazo) | 기존 제품과 이름·설명 유사. 독립 구현·추가 기능 확인 안 함. |
| 0 | [younghai/openbot](https://github.com/younghai/openbot) | 제품·구성요소 본표 |
| 0 | [yyydddkkk/rakazo](https://github.com/yyydddkkk/rakazo) | 기존 제품과 이름·설명 유사. 독립 구현·추가 기능 확인 안 함. |
| 0 | [zero-phoenix/agent-bot-opensource](https://github.com/zero-phoenix/agent-bot-opensource) | 루트 OSS 라이선스·제품 수준 확인 안 함. 추천 제외. |
