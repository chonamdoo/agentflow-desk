# 데스크톱 채팅: 네 제품에서 채택할 동작

**대화에는 지금 어느 단계인지와 이번 응답에서 바뀐 파일을 남기고, 자세한 기록은 필요할 때 연다.** 사용자가 위로 스크롤하거나 진행 상황을 물어도 실행은 계속되어야 한다. 아래 ‘채택 기준’은 AgentFlow 설계안이지, 네 제품의 공통 기능이나 구현 완료 목록이 아니다.

2026-12-01 확인. 최초 비교 시점 → 최근 이슈·PR 확인 시점의 기본 브랜치: CodeDen `caebbedd`(동일), T3 Code `10fb3fbc` → `18757dfd`, OpenBot `8b185ee1` → `8c22d092`, Orca `6c9f75e3` → `1708d38b`. 표의 링크는 뒤쪽 리비전의 파일·함수에 고정했다. **미확인**은 해당 동작을 뒷받침할 1차 근거를 찾지 못했다는 뜻이다.

| 항목 | CodeDen | T3 Code | OpenBot | Orca | AgentFlow 채택 기준과 이유 |
|---|---|---|---|---|---|
| 날짜·시각 | 채팅 날짜 구분선 미확인 | [`formatDayAwareTimestamp`][tdate]: 오늘은 시각, 어제는 ‘어제’와 시각, 이전은 날짜와 시각 | 메시지별 전송 시각은 [공개 요청 #2500](https://github.com/CopilotKit/OpenBot/issues/2500). 날짜 구분선 미확인 | [`NativeChatMessageTimestamp`][odate]: 짧은 시각 표기와 접근성용 전체 날짜를 함께 제공 | 현지 날짜가 바뀐 뒤 사용자가 처음 보낸 메시지에만 `12/1 07:30`처럼 표시한다. 자정을 넘겨 이어지는 답변이나 시간이 없는 이벤트에는 날짜를 만들어 붙이지 않는다. |
| 스크롤·읽지 않음 | [`Transcript`][ct]: 끝에서만 새 내용을 따라가며 위로 읽으면 ‘최신으로’가 나타난다. 이전 페이지를 불러와도 읽던 위치를 유지한다. | [`useTimelineFollow`][tfollow]: 끝을 따라갈지와 복귀 버튼을 표시할지 구분 | [`nextFollow`][br]는 사용자의 스크롤 의도를 구분한다. [채널 읽음 기준][bu]은 내 마지막 메시지를 제외한다. 채널 표시와 본문 미확인 개수는 별개다. | [`useNativeChatReadingPosition`][oread]: 메시지 ID와 행 안의 위치로 복귀하며 이전 페이지 탐색에는 상한이 있다. | 읽던 행을 유지하고, 하단을 벗어난 동안 도착한 **새 메시지**를 알려준다. 같은 응답의 토큰 갱신은 여러 건으로 세지 않는다. |
| 진행 상황·오른쪽 패널 | [`RightPanel`][cr]: 변경·파일·하위 대화 탭. [공장 단계판][cp]은 별도 화면 | [`WorkflowRunFeed`][tw]는 실행 ID로 단계를 조회하고 관련 대화를 연다. [채팅 변경 탭][tr]은 사용자가 열 수 있다. | [`SubtaskStep`][bsub]: 한 줄을 펼쳐 질문·결과·세부 단계를 읽는다. 오른쪽 고정 워크플로우 패널은 미확인 | [자동 실행 행][oauto]과 [작업자 상태 버튼][odock]. 버튼 위에 펼치는 패널이지 동일한 오른쪽 패널은 아니다. | 본문에는 현재 단계·대기 이유를, 패널에는 같은 실행의 상세 기록을 둔다. 좁은 창에서 패널이 대화 폭을 빼앗거나 새 이벤트가 사용자의 탭을 바꾸면 안 된다. |
| 응답별 변경 파일·과거 diff | [도구 행][ce]에 경로·추가/삭제 줄·diff 열기. [`DiffPanel`][cd]은 작업 중 변경과 [체크포인트][ck] 기준 턴 비교를 구분한다. | [`CheckpointDiffQuery`][td]: 두 턴의 체크포인트를 비교해 실제 변경된 저장소의 diff를 읽는다. | [`TaskDetails`][bout]는 만든 산출물과 읽은 자료를 나눈다. Git 파일의 턴별 패치 보존은 미확인 | [`nativeChatTurnDiffs`][od]는 메시지의 편집 기록을 턴·경로별로 묶는다. [파일 요약][ocard]은 일부 기록만 읽었음을 표시한다. Git 스냅샷 보존과는 다르다. | 응답에 경로와 확인된 변경량을 남기고, 당시 패치를 다시 열 수 있게 한다. 일부 기록·미수집·실제 변경 없음은 다른 상태다. 현재 작업 트리로 과거 턴을 재구성하지 않는다. |
| 작업 중 `/btw` | [완료 턴에서 새 세션으로 분기][cf]. `/btw` 자체는 미확인 | [`/btw` 메뉴][tcmd]와 [`useSideChat`][ts]: 마지막 안정 지점에서 분기해 질문을 새 대화에 보내고 옆에 연다. | 실행 중 별도 질문 명령 미확인 | [`useNativeChatSideChat`][os]: 진행 중인 답이 아니라 마지막으로 끝난 답에서 분기해 질문 | ‘지금 어디까지 했나’는 기존 실행 기록을 읽어 답한다. 별도 모델 대화를 만드는 방식은 이 조회에 채택하지 않는다. 상태 확인이 중단·지시 변경·새 실행을 일으켜서는 안 된다. |
| 구독 주간 한도와 사용 보고 | [`RateLimitWindow`][cq]에는 `weekly`, 사용률과 만료 여부가 있다. [기간 사용 보고][cc]는 별도 | [Usage and limits][tq]: 과거 토큰·API 환산액과 계정별 구독 한도를 구분한다. 채팅의 `/usage-limits`는 에이전트를 실행하지 않는다. | [‘Share usage data’][bte]는 진단 정보 공유 설정이다. 구독의 주간 사용률·초기화 시각은 미확인 | [`fetchClaudeOAuthUsage`][oq]: `five_hour`와 `seven_day`를 서로 다른 창으로 해석한다. | 계정과 기간이 맞는 공급자 측 사용률·초기화 시각만 구독 한도에 표시한다. ‘최근 7일 토큰/환산 비용’은 보고서이며 주간 잔량이나 청구액이 아니다. 값이 없거나 갱신 전이면 0%로 표시하지 않는다. |
| 팩토리(반복 코딩 작업 운영) | [`PipelineBoard`][cp]: 단계별 작업에서 해당 카드로 들어간다. [프로젝트 목표 파일][cv]과 함께 사용 | [워크플로우][tf]는 이슈·PR·일정으로 시작하고 사람의 응답을 기다릴 수 있다. 전용 팩토리 화면은 미확인 | [루틴][bf]은 일정에 따라 봇을 실행해 채널에 결과를 남긴다. 코딩 팩토리와 같지는 않다. | [감독 실행][of]은 Run·Task·Dispatch를 분리하고 작업자 보고를 받는다. 전용 생산 단계판은 미확인 | 단계·막힌 이유·작업 상세 연결만 참고한다. 별도 자동 머지 엔진이나 팩토리 화면 신설의 근거로 쓰지 않는다. |
| 자기 개선 | [`LessonsCard`][cl]: 리뷰에서 얻은 규칙이 일정 시간이 지난 뒤 다음 작업 지침에 들어가고 사용자가 제외할 수 있다. | 실행 결과로 학습한 규칙을 승인·배포하는 경로 미확인 | [학습 제안 검토][bl]: 근거 대화·기록을 보고 승인·거절한다. 개인판 자동 승인과 팀 승인 정책을 구분한다. | [봇 메모리 변경 행][ol]은 바뀐 항목을 보여주고 설정으로 연결한다. 변경 영수증만으로 학습 규칙 승격은 입증되지 않는다. | 제안의 근거와 승인 여부는 보여주되 자동 승격은 채택하지 않는다. [실행 계약][contract]의 M7 격리 조건을 대화 UI가 우회할 수 없다. |

**AgentFlow에서 ‘기억’과 ‘개선’의 차이:** [봇 메모·스킬 사양 §1.3](../P4-BOT-PLATFORM.md#L59-L63)의 편집 가능한 메모와 소유자가 Git 리비전에 고정하는 스킬은 봇이 다음 대화에서 참고할 자료다. 실행 결과를 분석해 하네스 변경을 제안하는 [`af learn`과 승인 절차](self-improving-loop-neon-xhigh.md#L6-L23)는 M7 설계안이며, 켜져 있는 엔진의 증거가 아니다. [실행 계약 44행](../CONTRACTS.md#L44)과 [결정 기록 1435행](../CONTRACTS.md#L1435)은 러너 격리 `G7`을 충족할 때까지 `staged` 이상 승격을 금지한다.

## 최근 이슈·PR에서 달라지는 판단

각 저장소에서 최근 갱신된 이슈·PR을 각각 최대 100건씩 살폈다. 아래는 위 표에 영향을 주는 사례다. 열린 이슈는 보고·요청이고, 열린 PR은 수정 제안이다. 병합 여부와 소스에서 확인한 동작을 구분했다.

- **CodeDen:** [이슈 #658](https://github.com/leonvanzyl/codeden/issues/658)(열림)는 실제로 진행 중인 작업이 공장 화면에서 대기로 보인다는 보고다. 화면마다 진행 상태를 계산하지 않는 이유다. [PR #692](https://github.com/leonvanzyl/codeden/pull/692)(병합)의 루트 `VISION.md` 조회는 [`readVision`][cv]에서 확인된다. [PR #669](https://github.com/leonvanzyl/codeden/pull/669)(열림)의 큰 diff 페이지 분할은 이미 제공되는 기능으로 세지 않는다.
- **T3 Code:** [#46097](https://github.com/pingdotgg/t3code/issues/46097)(열림)은 오른쪽 패널 때문에 채팅 폭이 한 단어 수준으로 줄었다는 보고다. [#46326](https://github.com/pingdotgg/t3code/issues/46326)(열림)은 조회 수단이 없는 한도가 경고처럼 보인 사례다. [#46340](https://github.com/pingdotgg/t3code/issues/46340)과 [PR #46382](https://github.com/pingdotgg/t3code/pull/46382)(둘 다 열림)는 공급자가 같아도 계정 인스턴스 이름을 보존해야 하는 이유다. [PR #46316](https://github.com/pingdotgg/t3code/pull/46316)(병합)은 [`workflowOneLine`][tglob]에서 파일 패턴의 `*`를 보존한다. 단계를 요약해도 경로의 의미가 달라지면 안 된다.
- **OpenBot:** [#2500](https://github.com/CopilotKit/OpenBot/issues/2500)(열림)은 날짜 기능의 구현 증거가 아니다. 반면 [PR #2486](https://github.com/CopilotKit/OpenBot/pull/2486)(병합)은 [본문과 최신 이동 버튼이 겹치는 처리를 바꿨다][bscroll]. 최신 버튼의 위치는 실제 긴 대화에서 확인해야 한다.
- **Orca:** [#53368](https://github.com/stablyai/orca/issues/53368)(닫힘)은 이전 기록을 펼칠 때 읽던 메시지가 바뀌었다는 보고다. [#48887](https://github.com/stablyai/orca/issues/48887)(열림)은 자동 실행의 채팅 기록·빈 오른쪽 패널에 관한 요청이다. [PR #53446](https://github.com/stablyai/orca/pull/53446)(병합)의 [고정 버튼과 그 위의 작업자 패널][odock]은 본문을 밀지 않는 대안이다. [PR #53408](https://github.com/stablyai/orca/pull/53408)(열림)은 한도 카드가 설명하지 않은 공급자 알림까지 숨기는 문제를 다룬다. 요약 카드가 원래 알림을 대체한다고 가정하지 않는다.

**API 환산 비용 보정:** CodeDen [PR #677](https://github.com/leonvanzyl/codeden/pull/677)은 열려 있으며 [기본 가격표][cprice]에 GPT-6.2 항목은 없다. 단가는 PR이 아니라 [OpenAI 공식 가격표](https://developers.openai.com/api/docs/pricing)와 [캐시 과금 설명](https://developers.openai.com/api/docs/guides/prompt-caching#cache-lifetime-gpt-5-6-and-later)으로 확인했다. Standard, 입력 272K 토큰 이하, 기본 30분 캐시 쓰기는 100만 토큰당 GPT-6.2 Astra $10.00, Sol $2.50이다. 쓰기 토큰도 입력의 일부이므로 같은 토큰에 일반 입력 단가를 더하지 않는다. 이는 API 사용액을 환산하는 기준이지 구독 청구액이나 주간 한도 계산식이 아니다.

AgentFlow의 Codex 원장에서는 입력에서 캐시 읽기분은 이미 빠져 있지만 쓰기분은 포함돼 있다. **보고서를 읽을 때만** 일반 입력과 쓰기를 나눠 각 단가를 적용한다. 이렇게 하면 이전 기록과 새 기록에 같은 기준이 적용되고, 저장된 원장이나 세션별 누적 기준값은 다시 쓸 필요가 없다.

구현 경계는 [ADR-0008 §4][adr]를 따른다. 네 제품의 조작 방식은 참고하되 실행 엔진·그래프는 도입하지 않는다. Rust + GPUI의 공용 토큰과 구성요소를 쓰고, 코딩 상태 변경은 `af` 동사로만, 완료 판정은 원장의 `run.done`으로만 한다.

[ct]: https://github.com/leonvanzyl/codeden/blob/caebbedd98b342c9babdb7872c24ba9a945eb7b3/apps/web/src/components/thread/transcript.tsx#L24-L34
[cr]: https://github.com/leonvanzyl/codeden/blob/caebbedd98b342c9babdb7872c24ba9a945eb7b3/apps/web/src/components/workbench/right-panel.tsx#L22-L39
[ce]: https://github.com/leonvanzyl/codeden/blob/caebbedd98b342c9babdb7872c24ba9a945eb7b3/apps/web/src/components/thread/work/tool-row.tsx#L33-L64
[cd]: https://github.com/leonvanzyl/codeden/blob/caebbedd98b342c9babdb7872c24ba9a945eb7b3/apps/web/src/components/workbench/diff-panel.tsx#L69-L94
[ck]: https://github.com/leonvanzyl/codeden/blob/caebbedd98b342c9babdb7872c24ba9a945eb7b3/apps/runner/src/git/checkpoints.ts#L95-L135
[cf]: https://github.com/leonvanzyl/codeden/blob/caebbedd98b342c9babdb7872c24ba9a945eb7b3/apps/web/src/components/thread/fork-from-here.tsx#L15-L30
[cq]: https://github.com/leonvanzyl/codeden/blob/caebbedd98b342c9babdb7872c24ba9a945eb7b3/packages/contracts/src/usage.ts#L258-L283
[cc]: https://github.com/leonvanzyl/codeden/blob/caebbedd98b342c9babdb7872c24ba9a945eb7b3/apps/web/src/components/usage/totals.tsx#L43
[cp]: https://github.com/leonvanzyl/codeden/blob/caebbedd98b342c9babdb7872c24ba9a945eb7b3/apps/web/src/components/factory-view/pipeline-board.tsx#L234
[cl]: https://github.com/leonvanzyl/codeden/blob/caebbedd98b342c9babdb7872c24ba9a945eb7b3/apps/web/src/components/factory/lessons-card.tsx#L11-L23
[cv]: https://github.com/leonvanzyl/codeden/blob/caebbedd98b342c9babdb7872c24ba9a945eb7b3/apps/server/src/services/factory/vision.ts#L87-L126
[cprice]: https://github.com/leonvanzyl/codeden/blob/caebbedd98b342c9babdb7872c24ba9a945eb7b3/apps/server/src/services/usage/prices.ts#L36-L77
[tdate]: https://github.com/pingdotgg/t3code/blob/18757dfdb244070f4037953cb08f0350fe5d31ec/apps/web/src/timestampFormat.ts#L271-L289
[tfollow]: https://github.com/pingdotgg/t3code/blob/18757dfdb244070f4037953cb08f0350fe5d31ec/apps/web/src/components/chat/useTimelineFollow.ts#L166
[tw]: https://github.com/pingdotgg/t3code/blob/18757dfdb244070f4037953cb08f0350fe5d31ec/apps/web/src/components/workflows/WorkflowRunFeed.tsx#L215-L253
[tr]: https://github.com/pingdotgg/t3code/blob/18757dfdb244070f4037953cb08f0350fe5d31ec/apps/web/src/components/chat/useRightPanelActions.ts#L144-L153
[td]: https://github.com/pingdotgg/t3code/blob/18757dfdb244070f4037953cb08f0350fe5d31ec/apps/server/src/checkpointing/CheckpointDiffQuery.ts#L191-L224
[tcmd]: https://github.com/pingdotgg/t3code/blob/18757dfdb244070f4037953cb08f0350fe5d31ec/apps/web/src/components/chat/useComposerMenuItems.ts
[ts]: https://github.com/pingdotgg/t3code/blob/18757dfdb244070f4037953cb08f0350fe5d31ec/apps/web/src/components/chat/useSideChat.ts#L29-L63
[tq]: https://github.com/pingdotgg/t3code/blob/18757dfdb244070f4037953cb08f0350fe5d31ec/docs/user/usage.md#L3-L39
[tf]: https://github.com/pingdotgg/t3code/blob/18757dfdb244070f4037953cb08f0350fe5d31ec/docs/user/workflows.md#L65-L88
[tglob]: https://github.com/pingdotgg/t3code/blob/18757dfdb244070f4037953cb08f0350fe5d31ec/packages/client-runtime/src/workflows.ts#L1009-L1064
[br]: https://github.com/CopilotKit/OpenBot/blob/8c22d0926fcf8d74d4224339ef205a674b032f73/app/src/components/channels/follow-intent.tsx#L90-L162
[bu]: https://github.com/CopilotKit/OpenBot/blob/8c22d0926fcf8d74d4224339ef205a674b032f73/app/tests/channel-unread.test.ts#L27-L61
[bsub]: https://github.com/CopilotKit/OpenBot/blob/8c22d0926fcf8d74d4224339ef205a674b032f73/app/src/components/channels/subtask-step.tsx#L26-L48
[bout]: https://github.com/CopilotKit/OpenBot/blob/8c22d0926fcf8d74d4224339ef205a674b032f73/app/src/components/tasks/task-details.tsx#L243-L259
[bte]: https://github.com/CopilotKit/OpenBot/blob/8c22d0926fcf8d74d4224339ef205a674b032f73/app/src/components/settings/usage-data.tsx#L19-L35
[bf]: https://github.com/CopilotKit/OpenBot/blob/8c22d0926fcf8d74d4224339ef205a674b032f73/docs/routines.md#L1-L14
[bl]: https://github.com/CopilotKit/OpenBot/blob/8c22d0926fcf8d74d4224339ef205a674b032f73/docs/automatic-learning.md#L71-L82
[bscroll]: https://github.com/CopilotKit/OpenBot/blob/8c22d0926fcf8d74d4224339ef205a674b032f73/app/src/components/channels/chat-transcript.tsx#L783-L835
[odate]: https://github.com/stablyai/orca/blob/1708d38ba3baaa166fb2ff7e4338777c5788c60e/src/renderer/src/components/native-chat/messages/rows/NativeChatMessageTimestamp.tsx#L39-L62
[oread]: https://github.com/stablyai/orca/blob/1708d38ba3baaa166fb2ff7e4338777c5788c60e/src/renderer/src/components/native-chat/viewport/navigation/use-native-chat-reading-position.ts#L11-L30
[oauto]: https://github.com/stablyai/orca/blob/1708d38ba3baaa166fb2ff7e4338777c5788c60e/src/renderer/src/components/native-chat/automation-run/NativeChatAutomationRunRow.tsx#L41
[odock]: https://github.com/stablyai/orca/blob/1708d38ba3baaa166fb2ff7e4338777c5788c60e/src/renderer/src/components/native-chat/tools/tasks/dock/WorkerDockPill.tsx#L11-L31
[od]: https://github.com/stablyai/orca/blob/1708d38ba3baaa166fb2ff7e4338777c5788c60e/src/shared/native-chat/tools/native-chat-turn-diffs.ts#L50-L77
[ocard]: https://github.com/stablyai/orca/blob/1708d38ba3baaa166fb2ff7e4338777c5788c60e/src/renderer/src/components/native-chat/tools/diffs/NativeChatTurnDiffRollup.tsx#L68-L100
[os]: https://github.com/stablyai/orca/blob/1708d38ba3baaa166fb2ff7e4338777c5788c60e/src/renderer/src/components/native-chat/messages/actions/use-native-chat-side-chat.ts#L13-L39
[oq]: https://github.com/stablyai/orca/blob/1708d38ba3baaa166fb2ff7e4338777c5788c60e/src/main/rate-limits/providers/claude/claude-oauth-usage-request.ts#L171-L183
[of]: https://github.com/stablyai/orca/blob/1708d38ba3baaa166fb2ff7e4338777c5788c60e/docs/site/content/docs/cli/orchestration.mdx#L27-L53
[ol]: https://github.com/stablyai/orca/blob/1708d38ba3baaa166fb2ff7e4338777c5788c60e/src/renderer/src/components/native-chat/NativeChatMemoryUpdatedRow.tsx#L47-L79
[contract]: ../CONTRACTS.md
[adr]: ../../../docs/adr/0008-design-system-ssot-and-shared-components.md
