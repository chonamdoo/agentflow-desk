package com.agentflow.mobile.data.mapper

import com.agentflow.mobile.core.model.ActionClass
import com.agentflow.mobile.core.model.ActionDescriptor
import com.agentflow.mobile.core.model.AgentHueSlot
import com.agentflow.mobile.core.model.BotApprovalItem
import com.agentflow.mobile.core.model.BotCharacterState
import com.agentflow.mobile.core.model.BotSummary
import com.agentflow.mobile.core.model.CardState
import com.agentflow.mobile.core.model.DeskSnapshot
import com.agentflow.mobile.core.model.DiffLineKind
import com.agentflow.mobile.core.model.EstopState
import com.agentflow.mobile.core.model.ProjectIssueSummary
import com.agentflow.mobile.core.model.ProjectSummary
import com.agentflow.mobile.core.model.RunDiffFile
import com.agentflow.mobile.core.model.RunDiffLine
import com.agentflow.mobile.core.model.SessionSummary
import com.agentflow.mobile.core.network.dto.BotApprovalDto
import com.agentflow.mobile.core.network.dto.BotDto
import com.agentflow.mobile.core.network.dto.NeedsYouCardDto
import com.agentflow.mobile.core.network.dto.ProjectDto
import com.agentflow.mobile.core.network.dto.SessionDto

object DeskMappers {
    fun mapBot(dto: BotDto): BotSummary {
        val cardState = mapCardState(dto.state)
        return BotSummary(
            botId = dto.botId,
            slug = dto.slug.ifBlank { dto.botId },
            displayName = dto.displayName.ifBlank { dto.slug.ifBlank { dto.botId } },
            role = dto.role.ifBlank { "worker" },
            cardState = cardState,
            characterState = mapCharacterState(cardState),
            hueSlot = AgentHueSlot.fromSeed(dto.avatarSeed ?: dto.botId),
            policyEpoch = dto.policyEpoch,
        )
    }

    fun mapApproval(dto: BotApprovalDto, matchingCard: NeedsYouCardDto?): BotApprovalItem {
        val actionClass = ActionClass.fromWire(matchingCard?.descriptor?.actionClass ?: dto.actionClass)
        return BotApprovalItem(
            approvalId = dto.approvalId,
            botId = dto.botId,
            botDisplayName = dto.botName.ifBlank { dto.botId },
            runId = dto.runId,
            actionId = dto.actionId,
            descriptor = ActionDescriptor(
                toolName = matchingCard?.descriptor?.tool?.ifBlank { dto.actionId } ?: dto.actionId,
                actionClass = actionClass,
                target = matchingCard?.descriptor?.target?.ifBlank { dto.runId } ?: dto.runId,
                payloadSha256 = dto.payloadSha256.ifBlank { matchingCard?.payloadSha256.orEmpty() },
                policyEpoch = dto.policyEpoch,
                reversible = dto.reversible,
                tainted = dto.tainted,
            ),
            botProseNote = "봇 ${dto.botName.ifBlank { dto.botId }} 요청 (판정 입력은 위 검증 요약 기준)",
            createdAtEpochMs = System.currentTimeMillis(),
            expiresAtEpochMs = dto.expiresAtMs,
            cardId = matchingCard?.cardId?.ifBlank { dto.cardId } ?: dto.cardId,
        )
    }

    fun mapProject(dto: ProjectDto): ProjectSummary = ProjectSummary(
        projectId = dto.id,
        name = dto.name.ifBlank { dto.id },
        path = dto.path,
        branch = dto.defaultBranch,
        cardState = CardState.IDLE,
        activeRunCount = 0,
        needsYouCount = 0,
    )

    fun mapSession(dto: SessionDto): SessionSummary = SessionSummary(
        sessionId = dto.id,
        projectId = dto.projectId,
        title = dto.title.ifBlank { dto.id },
        cardState = mapCardState(dto.status),
        gitSha = "HEAD",
    )

    fun mapCardState(raw: String): CardState = when (raw.trim().uppercase()) {
        "QUEUED" -> CardState.QUEUED
        "WORKING", "RUNNING", "STARTING", "ACTIVE" -> CardState.WORKING
        "NEEDS_YOU", "WAITING", "WAITING_APPROVAL" -> CardState.NEEDS_YOU
        "BLOCKED", "FAILED", "ESTOPPED" -> CardState.BLOCKED
        "PAUSED" -> CardState.PAUSED
        "READY_TO_MERGE", "COMPLETED" -> CardState.READY_TO_MERGE
        "PR_OPEN" -> CardState.PR_OPEN
        "MERGED" -> CardState.MERGED
        "ABORTING", "INTERRUPTED" -> CardState.ABORTING
        "CANCELLED", "STOPPED" -> CardState.CANCELLED
        else -> CardState.IDLE
    }

    fun mapCharacterState(cardState: CardState): BotCharacterState = when (cardState) {
        CardState.WORKING -> BotCharacterState.WORKING
        CardState.NEEDS_YOU -> BotCharacterState.NEEDS_YOU
        CardState.BLOCKED -> BotCharacterState.BLOCKED
        CardState.PAUSED -> BotCharacterState.PAUSED
        CardState.READY_TO_MERGE, CardState.MERGED -> BotCharacterState.DONE
        CardState.QUEUED -> BotCharacterState.QUEUED
        CardState.PR_OPEN -> BotCharacterState.HUMAN_CONTROL
        CardState.ABORTING, CardState.CANCELLED -> BotCharacterState.ERROR
        CardState.IDLE -> BotCharacterState.IDLE
    }

    fun disconnectedPreviewSnapshot(): DeskSnapshot = DeskSnapshot(
        serverVersion = "0.7.10",
        generatedAt = "미연결 · 로컬 미리보기",
        estop = EstopState(active = false, containmentGrade = "D · seatbelt"),
        bots = listOf(
            BotSummary(
                botId = "bot-research",
                slug = "research-watch",
                displayName = "Research & Watch",
                role = "모니터링 · 초안 작성",
                cardState = CardState.WORKING,
                characterState = BotCharacterState.WORKING,
                hueSlot = AgentHueSlot.SLOT_1,
                policyEpoch = 7,
                activeRunId = "run_71b2",
                activeRunSummary = "AG-UI 스트림 대기 중 (호스트 연결 시 실시간 전환)",
                pendingApprovalCount = 1,
                sealedDeliverableCount = 3,
            ),
            BotSummary(
                botId = "bot-finance",
                slug = "finance-recon",
                displayName = "Finance Recon",
                role = "청구서 대조",
                cardState = CardState.NEEDS_YOU,
                characterState = BotCharacterState.NEEDS_YOU,
                hueSlot = AgentHueSlot.SLOT_2,
                policyEpoch = 7,
                activeRunId = "run_91c4",
                activeRunSummary = "pay.invoice 승인 대기 중",
                pendingApprovalCount = 1,
            ),
            BotSummary(
                botId = "bot-release",
                slug = "release-guard",
                displayName = "Release Guard",
                role = "검증 · 병합 준비",
                cardState = CardState.READY_TO_MERGE,
                characterState = BotCharacterState.DONE,
                hueSlot = AgentHueSlot.SLOT_6,
                policyEpoch = 7,
                activeRunId = "run_40a1",
                activeRunSummary = "검증 영수증 봉인 완료",
                sealedDeliverableCount = 2,
            ),
        ),
        approvals = listOf(
            BotApprovalItem(
                approvalId = "appr_01J9N",
                botId = "bot-finance",
                botDisplayName = "Finance Recon",
                runId = "run_91c4",
                actionId = "act_pay_420k",
                descriptor = ActionDescriptor(
                    toolName = "pay.invoice",
                    actionClass = ActionClass.FINANCIAL,
                    target = "Vendor A",
                    payloadSha256 = "90fe12a8c013",
                    policyEpoch = 7,
                    reversible = false,
                    tainted = false,
                    amountDisplay = "₩420,000",
                    afVerb = "af act --approve appr_01J9N",
                ),
                botProseNote = "11월 청구서 1건 결제 요청입니다. 공급사 계좌 확인을 마쳤습니다.",
                createdAtEpochMs = System.currentTimeMillis() - 60_000L,
                expiresAtEpochMs = System.currentTimeMillis() + 240_000L,
            ),
            BotApprovalItem(
                approvalId = "appr_01J9P",
                botId = "bot-research",
                botDisplayName = "Research & Watch",
                runId = "run_71b2",
                actionId = "act_publish_draft",
                descriptor = ActionDescriptor(
                    toolName = "store.publish",
                    actionClass = ActionClass.WRITE_EXTERNAL,
                    target = "써니 베이커리",
                    payloadSha256 = "7c1e4d9a3b01",
                    policyEpoch = 7,
                    reversible = true,
                    tainted = false,
                    afVerb = "af act --approve appr_01J9P",
                ),
                botProseNote = "가게 소개 초안과 픽업 안내 문구를 외부 페이지에 게시할 준비가 됐습니다.",
                createdAtEpochMs = System.currentTimeMillis() - 120_000L,
                expiresAtEpochMs = System.currentTimeMillis() + 600_000L,
            ),
        ),
        projects = listOf(
            ProjectSummary(
                projectId = "proj-agentflow",
                name = "agentflow",
                path = "~/workspace/agentflow",
                branch = "origin/main",
                cardState = CardState.WORKING,
                activeRunCount = 2,
                needsYouCount = 1,
                issues = listOf(
                    ProjectIssueSummary(
                        issueId = "AF-214",
                        title = "Tailscale 모바일 페어링 및 AG-UI 스트림 연동",
                        cardState = CardState.WORKING,
                        runId = "run_71b2",
                        delegatedBotName = "Research & Watch",
                    ),
                    ProjectIssueSummary(
                        issueId = "AF-219",
                        title = "결제 승인 카드 생체 인증 경계 검증",
                        cardState = CardState.NEEDS_YOU,
                        runId = "run_91c4",
                        delegatedBotName = "Finance Recon",
                    ),
                ),
            ),
            ProjectSummary(
                projectId = "proj-mobile",
                name = "agentflow-mobile",
                path = "~/workspace/agentflow/mobile/android",
                branch = "origin/main",
                cardState = CardState.READY_TO_MERGE,
                activeRunCount = 0,
                needsYouCount = 0,
                issues = listOf(
                    ProjectIssueSummary(
                        issueId = "AF-225",
                        title = "Android 디자인 토큰 v2 및 Navigation 3 전환",
                        cardState = CardState.READY_TO_MERGE,
                        runId = "run_40a1",
                        delegatedBotName = "Release Guard",
                    ),
                ),
            ),
        ),
        sessions = listOf(
            SessionSummary(
                sessionId = "run_40a1",
                projectId = "proj-agentflow",
                title = "Tailscale Serve 페어링 교환 및 AG-UI 어댑터 검증",
                cardState = CardState.READY_TO_MERGE,
                gitSha = "22ee0630",
                sealedSha256 = "e4b8c901f2d7a319",
                verifiedScope = listOf("core:agui 17-event reducer", "Tailscale 100.64.0.0/10 gate"),
                unverifiedScope = listOf("실기기 생체 센서 수동 QA"),
                botSummaryProse = "변경된 2개 파일에 대해 단위 테스트와 JSON Patch 회귀 검증을 마쳤습니다.",
                diffs = listOf(
                    RunDiffFile(
                        path = "mobile/android/core/agui/AgUiStateReducer.kt",
                        additions = 3,
                        deletions = 1,
                        lines = listOf(
                            RunDiffLine(41, DiffLineKind.CONTEXT, "is AgUiEvent.StateDelta -> {"),
                            RunDiffLine(42, DiffLineKind.DELETE, "    state.copy(sharedState = state.sharedState)"),
                            RunDiffLine(42, DiffLineKind.ADD, "    val patched = JsonPatchApplier.apply(state.sharedState, event.delta)"),
                            RunDiffLine(43, DiffLineKind.ADD, "    state.copy(sharedState = patched, lastEventTimestamp = event.timestamp)"),
                            RunDiffLine(44, DiffLineKind.CONTEXT, "}", reviewNote = "RFC 6902 포인터 검증 및 __proto__ 세그먼트 차단 적용"),
                        ),
                    ),
                ),
            ),
        ),
    )
}
