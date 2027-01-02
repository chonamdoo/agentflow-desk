package com.agentflow.mobile.data.mapper

import com.agentflow.mobile.core.model.SideChatDelivery
import com.agentflow.mobile.core.model.SessionToolCall
import com.agentflow.mobile.core.model.SessionLimitParser
import com.agentflow.mobile.core.model.TurnTimingHarness
import com.agentflow.mobile.core.model.ActionClass
import com.agentflow.mobile.core.model.ActionDescriptor
import com.agentflow.mobile.core.model.ApprovalAmount
import com.agentflow.mobile.core.model.ApprovalSummary
import com.agentflow.mobile.core.model.AfExitCode
import com.agentflow.mobile.core.model.ApprovalOutcome
import com.agentflow.mobile.core.model.BotApprovalItem
import com.agentflow.mobile.core.model.BotAutomationSummary
import com.agentflow.mobile.core.model.BotBrowserCapabilityState
import com.agentflow.mobile.core.model.BotCharacterState
import com.agentflow.mobile.core.model.BotChatMessage
import com.agentflow.mobile.core.model.BotChatRole
import com.agentflow.mobile.core.model.BotExecutionMode
import com.agentflow.mobile.core.model.BotIdentity
import com.agentflow.mobile.core.model.BotIntegrationSummary
import com.agentflow.mobile.core.model.BotMessagePhase
import com.agentflow.mobile.core.model.ParsedScheduleDraft
import com.agentflow.mobile.core.model.ScheduleCalendarSnapshot
import com.agentflow.mobile.core.model.ScheduleUpcomingItem
import com.agentflow.mobile.core.model.BotRoutineSummary
import com.agentflow.mobile.core.model.BotSummary
import com.agentflow.mobile.core.model.BotTemplateCategory
import com.agentflow.mobile.core.model.BotTemplateSummary
import com.agentflow.mobile.core.model.BotToolActivity
import com.agentflow.mobile.core.model.BoardCard
import com.agentflow.mobile.core.model.BudgetLevel
import com.agentflow.mobile.core.model.BudgetRow
import com.agentflow.mobile.core.model.CardState
import com.agentflow.mobile.core.model.ConnectorHealthSummary
import com.agentflow.mobile.core.model.ContextHandoffHop
import com.agentflow.mobile.core.model.DurationLabel
import com.agentflow.mobile.core.model.EvidenceTarget
import com.agentflow.mobile.core.model.ExternalConnectorKind
import com.agentflow.mobile.core.model.ExternalConnectorState
import com.agentflow.mobile.core.model.DesktopConnectionState
import com.agentflow.mobile.core.model.HostMode
import com.agentflow.mobile.core.model.HostResumeResult
import com.agentflow.mobile.core.model.HostStatus
import com.agentflow.mobile.core.model.IncidentDraftRow
import com.agentflow.mobile.core.model.IncidentOverview
import com.agentflow.mobile.core.model.IntegrationAuthKind
import com.agentflow.mobile.core.model.LimitLevel
import com.agentflow.mobile.core.model.LimitWindowRow
import com.agentflow.mobile.core.model.McpPreviewServer
import com.agentflow.mobile.core.model.McpPreviewStatus
import com.agentflow.mobile.core.model.NotificationEntry
import com.agentflow.mobile.core.model.OutboundSendPreview
import com.agentflow.mobile.core.model.PrimaryUiLabels
import com.agentflow.mobile.core.model.ProjectSessionDetail
import com.agentflow.mobile.core.model.ProjectMode
import com.agentflow.mobile.core.model.ProjectSessionMessage
import com.agentflow.mobile.core.model.ProjectSessionSummary
import com.agentflow.mobile.core.model.SESSION_CONTEXT_HANDOFF_NOTICE_CODE
import com.agentflow.mobile.core.model.SESSION_HANDOFF_CAPABILITY_ID
import com.agentflow.mobile.core.model.SecurityWarningText
import com.agentflow.mobile.core.model.SessionContextHandoff
import com.agentflow.mobile.core.model.SessionContextHandoffParser
import com.agentflow.mobile.core.model.SessionQuestion
import com.agentflow.mobile.core.model.SessionQueuedMessage
import com.agentflow.mobile.core.model.SessionQuestionOption
import com.agentflow.mobile.core.model.SessionUserQuestion
import com.agentflow.mobile.core.model.SkillScriptApproval
import com.agentflow.mobile.core.model.SkillScriptFile
import com.agentflow.mobile.core.model.SubagentControlPolicy
import com.agentflow.mobile.core.model.SubagentItem
import com.agentflow.mobile.core.model.FollowupList
import com.agentflow.mobile.core.model.FollowupsJsonParser
import com.agentflow.mobile.core.model.ReportedTodoJsonParser
import com.agentflow.mobile.core.model.SubagentJsonParser
import com.agentflow.mobile.core.model.RegisteredProject
import com.agentflow.mobile.core.model.QaArtifact
import com.agentflow.mobile.core.model.QaAttempt
import com.agentflow.mobile.core.model.QaAttemptCause
import com.agentflow.mobile.core.model.QaBindingChain
import com.agentflow.mobile.core.model.QaJobResult
import com.agentflow.mobile.core.model.QaJobState
import com.agentflow.mobile.core.model.QaNode
import com.agentflow.mobile.core.model.QaNodeSimulator
import com.agentflow.mobile.core.model.QaPlatform
import com.agentflow.mobile.core.model.QaRequest
import com.agentflow.mobile.core.model.QaRequestState
import com.agentflow.mobile.core.model.QaTestResult
import com.agentflow.mobile.core.model.QaVerdict
import com.agentflow.mobile.core.model.ResumableSession
import com.agentflow.mobile.core.model.ResumeRecoveryResult
import com.agentflow.mobile.core.model.RoomMemberDetail
import com.agentflow.mobile.core.model.RoomMessage
import com.agentflow.mobile.core.model.RoomMessagesPage
import com.agentflow.mobile.core.model.DecisionEvidenceJsonParser
import com.agentflow.mobile.core.model.DecisionEvidenceSanitizer
import com.agentflow.mobile.core.model.DecisionOptionClaims
import com.agentflow.mobile.core.model.RoomOwnerCard
import com.agentflow.mobile.core.model.RoomOwnerCardKind
import com.agentflow.mobile.core.model.RoomOwnerCardOption
import com.agentflow.mobile.core.model.RoomOwnerCardStatus
import com.agentflow.mobile.core.model.RoomCardActionKind
import com.agentflow.mobile.core.model.RoomCardCommitExecution
import com.agentflow.mobile.core.model.RoomCardCommitPrefill
import com.agentflow.mobile.core.model.RoomCardCommitResult
import com.agentflow.mobile.core.model.RoomSendResult
import com.agentflow.mobile.core.model.RoomSummary
import com.agentflow.mobile.core.model.TemplateConnectorSlot
import com.agentflow.mobile.core.model.TemplateTriggerSummary
import com.agentflow.mobile.core.model.ThreadBot
import com.agentflow.mobile.core.model.UsageAccountBucket
import com.agentflow.mobile.core.model.UsageDailyAccountRow
import com.agentflow.mobile.core.model.UsageProviderEntry
import com.agentflow.mobile.core.model.UsageSeriesItem
import com.agentflow.mobile.core.model.UsageSnapshot
import com.agentflow.mobile.core.model.UsageTokenTotals
import com.agentflow.mobile.core.model.WaitingKind
import com.agentflow.mobile.core.model.WorkflowDelegationProgress
import com.agentflow.mobile.core.model.WorkflowHandoffSummary
import com.agentflow.mobile.core.model.WorkflowRunSnapshot
import com.agentflow.mobile.core.model.WorkflowRunSnapshotNode
import com.agentflow.mobile.core.model.WorkflowRunStatus
import com.agentflow.mobile.core.model.WorkflowRunStepsDetail
import com.agentflow.mobile.core.model.WorkflowRunSummary
import com.agentflow.mobile.core.model.WorkflowStepDisplayState
import com.agentflow.mobile.core.model.WorkflowStepExecution
import com.agentflow.mobile.core.model.serverErrorMessageKo
import com.agentflow.mobile.core.network.dto.AfStateDto
import com.agentflow.mobile.core.network.dto.CapabilitiesSnapshotDto
import com.agentflow.mobile.core.network.dto.ApprovalSummaryDto
import com.agentflow.mobile.core.network.dto.AutomationDto
import com.agentflow.mobile.core.network.dto.BotApprovalDto
import com.agentflow.mobile.core.network.dto.BotCapabilityDto
import com.agentflow.mobile.core.network.dto.BotChatMessageDto
import com.agentflow.mobile.core.network.dto.BotDto
import com.agentflow.mobile.core.network.dto.BotIntegrationDto
import com.agentflow.mobile.core.network.dto.BotIntegrationsResponseDto
import com.agentflow.mobile.core.network.dto.ParseScheduleResponseDto
import com.agentflow.mobile.core.network.dto.ScheduleCalendarResponseDto
import com.agentflow.mobile.core.network.dto.BotRoutineDto
import com.agentflow.mobile.core.network.dto.BotTemplateCategoryDto
import com.agentflow.mobile.core.network.dto.BotTemplateListingDto
import com.agentflow.mobile.core.network.dto.BotToolEventDto
import com.agentflow.mobile.core.network.dto.BudgetsDto
import com.agentflow.mobile.core.network.dto.ContextHandoffDto
import com.agentflow.mobile.core.network.dto.ContextHandoffHopDto
import com.agentflow.mobile.core.network.dto.ExternalConnectorStatusDto
import com.agentflow.mobile.core.network.dto.HostResumeResponseDto
import com.agentflow.mobile.core.network.dto.HostStatusDto
import com.agentflow.mobile.core.network.dto.IncidentsOverviewDto
import com.agentflow.mobile.core.network.dto.InboxItemDto
import com.agentflow.mobile.core.network.dto.McpPreviewServerDto
import com.agentflow.mobile.core.network.dto.NeedsYouCardDto
import com.agentflow.mobile.core.network.dto.OutboundSendPreviewDto
import com.agentflow.mobile.core.network.dto.ProjectDto
import com.agentflow.mobile.core.network.dto.QaAttemptDto
import com.agentflow.mobile.core.network.dto.QaBindingChainDto
import com.agentflow.mobile.core.network.dto.QaJobArtifactDto
import com.agentflow.mobile.core.network.dto.QaJobResultDto
import com.agentflow.mobile.core.network.dto.QaNodeDto
import com.agentflow.mobile.core.network.dto.QaNodeSimulatorDto
import com.agentflow.mobile.core.network.dto.QaRequestDto
import com.agentflow.mobile.core.network.dto.QueuedMessageDto
import com.agentflow.mobile.core.network.dto.RateLimitsDto
import com.agentflow.mobile.core.network.dto.ResumableSessionDto
import com.agentflow.mobile.core.network.dto.ResumeRecoveryResponseDto
import com.agentflow.mobile.core.network.dto.RoomDto
import com.agentflow.mobile.core.network.dto.RoomMemberDto
import com.agentflow.mobile.core.network.dto.RoomMessageDto
import com.agentflow.mobile.core.network.dto.RoomMessagesPageResponseDto
import com.agentflow.mobile.core.network.dto.SessionDetailResponseDto
import com.agentflow.mobile.core.network.dto.SessionDto
import com.agentflow.mobile.core.network.dto.SessionItemDto
import com.agentflow.mobile.core.network.dto.SessionThreadDto
import com.agentflow.mobile.core.network.dto.SessionWindowResponseDto
import com.agentflow.mobile.core.network.dto.SkillScriptApprovalDto
import com.agentflow.mobile.domain.usecase.GenUiActivityMapper
import com.agentflow.mobile.core.network.dto.UsageReportDto
import com.agentflow.mobile.core.network.dto.UsageTotalsDto
import com.agentflow.mobile.core.network.dto.WorkflowHandoffDto
import com.agentflow.mobile.core.network.dto.WorkflowRunDto
import com.agentflow.mobile.core.network.dto.WorkflowRunSnapshotDto
import com.agentflow.mobile.core.network.dto.WorkflowRunStepsResponseDto
import com.agentflow.mobile.core.network.dto.WorkflowStepExecutionDto
import java.time.Instant
import java.time.LocalDate
import java.time.OffsetDateTime
import java.time.ZoneId
import java.time.format.DateTimeFormatter
import java.util.Locale
import kotlinx.collections.immutable.ImmutableList
import kotlinx.collections.immutable.persistentListOf
import kotlinx.collections.immutable.toImmutableList
import kotlinx.collections.immutable.toImmutableMap
import kotlinx.collections.immutable.toImmutableSet
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.booleanOrNull
import kotlinx.serialization.json.booleanOrNull
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.decodeFromJsonElement
import kotlinx.serialization.json.jsonPrimitive

object DeskMappers {
    private const val SESSION_BLOCK_SOURCE = "어시스턴트"
    fun mapBot(dto: BotDto, fallbackExecutionMode: String? = null): BotSummary {
        val cardState = if (dto.state.equals("active", ignoreCase = true)) CardState.IDLE else mapCardState(dto.state)
        val seed = BotIdentity.resolveSeed(dto.avatarSeed, dto.botId)
        return BotSummary(
            botId = dto.botId,
            slug = dto.slug.ifBlank { dto.botId },
            hasServerSlug = dto.slug.isNotBlank(),
            displayName = dto.displayName.ifBlank { dto.slug.ifBlank { dto.botId } },
            role = dto.role.orEmpty().ifBlank { "worker" },
            cardState = cardState,
            characterState = mapCharacterState(cardState, estopped = false),
            hueSlot = BotIdentity.of(seed).hue,
            policyEpoch = dto.policyEpoch,
            identitySeed = seed,
            stateRaw = dto.state,
            executionMode = BotExecutionMode.fromWire(dto.executionMode ?: fallbackExecutionMode),
            provider = dto.provider?.takeIf { it.isNotBlank() },
            model = dto.model?.takeIf { it.isNotBlank() },
            writeMode = dto.writeMode?.trim()?.takeIf { it.isNotEmpty() },
            projectId = dto.projectId?.trim()?.takeIf { it.isNotEmpty() },
        )
    }

    fun mapApproval(dto: BotApprovalDto, matchingCard: NeedsYouCardDto?): BotApprovalItem {
        val descriptorDto = matchingCard?.descriptor ?: dto.descriptor
        val actionClass = ActionClass.fromWire(descriptorDto?.actionClass ?: dto.actionClass)
        val summary = (dto.summary ?: matchingCard?.summary)?.let(::mapSummary)
        val sendPreview = (dto.sendPreview ?: matchingCard?.sendPreview)?.let(::mapOutboundSendPreview)
        val skillScript = (dto.skillScript ?: matchingCard?.skillScript)
            ?.takeIf { it.skillId.isNotBlank() || it.files.isNotEmpty() }
            ?.let(::mapSkillScript)
        return BotApprovalItem(
            approvalId = dto.approvalId,
            botId = dto.botId,
            botDisplayName = dto.botName.ifBlank { dto.botId },
            runId = dto.runId,
            actionId = dto.actionId,
            descriptor = ActionDescriptor(
                toolName = firstNonBlank(summary?.tool, descriptorDto?.tool, dto.actionId),
                actionClass = actionClass,
                target = firstNonBlank(
                    summary?.target,
                    descriptorDto?.target,
                    sendPreview?.recipientsOrTarget?.joinToString(", "),
                    dto.runId,
                ),
                payloadSha256 = dto.payloadSha256.ifBlank { matchingCard?.payloadSha256.orEmpty() },
                policyEpoch = dto.policyEpoch,
                reversible = dto.reversible,
                tainted = dto.tainted,
            ),
            botProseNote = firstNonBlank(dto.botExplanation, matchingCard?.botExplanation),
            createdAtEpochMs = parseWireTimestampMs(dto.createdAt) ?: summary?.createdAtEpochMs ?: 0L,
            expiresAtEpochMs = parseWireTimestampMs(dto.expiresAt)
                ?: dto.expiresAtMs.takeIf { it > 0L }?.let(::normalizeEpochMs)
                ?: 0L,
            cardId = matchingCard?.cardId?.ifBlank { dto.cardId } ?: dto.cardId,
            summary = summary,
            sendPreview = sendPreview,
            skillScript = skillScript,
        )
    }

    fun mapSkillScript(dto: SkillScriptApprovalDto): SkillScriptApproval = SkillScriptApproval(
        skillId = dto.skillId,
        skillName = dto.skillName,
        treeSha256 = dto.treeSha256,
        files = dto.files.map { file ->
            SkillScriptFile(
                relPath = file.relPath,
                sha256 = file.sha256,
                bytes = file.bytes.coerceAtLeast(0L),
            )
        }.toImmutableList(),
        keptUntil = dto.keptUntil,
    )

    fun mapOutboundSendPreview(dto: OutboundSendPreviewDto): OutboundSendPreview = OutboundSendPreview(
        connectorId = dto.connectorId,
        kind = ExternalConnectorKind.fromWire(dto.kind),
        accountLabel = dto.accountLabel,
        recipientsOrTarget = dto.recipientsOrTarget.toImmutableList(),
        subject = dto.subject?.takeIf { it.isNotBlank() },
        bodyPreview = dto.bodyPreview,
        attachmentCount = dto.attachmentCount,
        attachmentSha256s = dto.attachmentSha256s.toImmutableList(),
        threadId = dto.threadId?.takeIf { it.isNotBlank() },
        payloadSha256 = dto.payloadSha256,
        wireJson = dto.wire?.toString(),
        unlistedChannelName = dto.kind.trim().takeIf { name ->
            name.isNotEmpty() && ExternalConnectorKind.entries.none { it.wire.equals(name, ignoreCase = true) }
        },
    )

    fun mapBrowserCapability(capabilities: List<BotCapabilityDto>): BotBrowserCapabilityState {
        val names = capabilities.map { it.capability.trim().lowercase() }.toSet()
        val hasRead = "browser.read" in names || "browser" in names || "browser.interact" in names
        val hasInteract = "browser.interact" in names
        return BotBrowserCapabilityState(
            readEnabled = hasRead,
            interactEnabled = hasInteract,
            supportsLocalAndCloud = true,
        )
    }

    fun mapBotRoutine(dto: BotRoutineDto, botId: String): BotRoutineSummary {
        val paused = (dto.paused == true) || dto.watchDisabled || dto.state.equals("paused", ignoreCase = true)
        val resolvedBotId = dto.botId?.takeIf { it.isNotBlank() } ?: botId
        val resolvedTitle = dto.title?.takeIf { it.isNotBlank() }
            ?: dto.meta?.title?.takeIf { it.isNotBlank() }
            ?: dto.meta?.name?.takeIf { it.isNotBlank() }
            ?: dto.routineId
        val resolvedPrompt = dto.promptMd?.takeIf { it.isNotBlank() }
            ?: dto.meta?.promptMd?.takeIf { it.isNotBlank() }
        val resolvedCron = dto.cron?.takeIf { it.isNotBlank() }
            ?: dto.meta?.cron?.takeIf { it.isNotBlank() }
            ?: dto.meta?.scheduleExpr?.takeIf { it.isNotBlank() }
        val resolvedTimeOfDay = dto.timeOfDay?.takeIf { it.isNotBlank() }
            ?: dto.meta?.timeOfDay?.takeIf { it.isNotBlank() }
        val resolvedTimezone = dto.timezone?.takeIf { it.isNotBlank() }
            ?: dto.meta?.timezone?.takeIf { it.isNotBlank() }
        val resolvedTimezoneRule = (dto.timezoneRule ?: dto.meta?.timezoneRule)
            ?.trim()
            ?.lowercase()
            ?.takeIf { it == "local" || it == "legacy" }
        val resolvedScheduleMode = dto.scheduleMode?.takeIf { it.isNotBlank() }
            ?: dto.meta?.scheduleMode?.takeIf { it.isNotBlank() }
            ?: dto.meta?.scheduleKind?.takeIf { it.isNotBlank() }
        val resolvedDays = (dto.daysOfWeek ?: dto.meta?.daysOfWeek).orEmpty().toImmutableList()
        val resolvedDayOfMonth = dto.dayOfMonth ?: dto.meta?.dayOfMonth
        val resolvedIntervalMinutes = dto.intervalMinutes ?: dto.meta?.intervalMinutes
        val resolvedIntervalHours = dto.intervalHours ?: dto.meta?.intervalHours
        val resolvedDeepDrill = dto.deepDrill
            ?: dto.meta?.deepDrill
            ?: dto.meta?.executionMode?.equals("rewrite_and_execute", ignoreCase = true)
            ?: dto.botExecutionMode.equals("rewrite_and_execute", ignoreCase = true)
        return BotRoutineSummary(
            routineId = dto.routineId,
            botId = resolvedBotId,
            botName = dto.botName?.takeIf { it.isNotBlank() }.orEmpty(),
            title = resolvedTitle,
            promptMd = resolvedPrompt,
            triggerKind = dto.triggerKind,
            state = dto.state,
            paused = paused,
            cron = resolvedCron,
            timeOfDay = resolvedTimeOfDay,
            timezone = resolvedTimezone,
            timezoneRule = resolvedTimezoneRule,
            scheduleMode = resolvedScheduleMode,
            scheduleSummary = dto.scheduleSummary?.takeIf { it.isNotBlank() },
            daysOfWeek = resolvedDays,
            dayOfMonth = resolvedDayOfMonth,
            intervalMinutes = resolvedIntervalMinutes,
            intervalHours = resolvedIntervalHours,
            deepDrill = resolvedDeepDrill,
            nextRunAtEpochMs = dto.nextRunAtMs?.let(::normalizeEpochMs),
            lastTickAtEpochMs = dto.lastTickAt?.let(::normalizeEpochMs),
            lastTickResult = dto.lastTickResult?.takeIf { it.isNotBlank() },
            consecutiveErrors = dto.consecutiveErrors,
            needsYouCardId = dto.needsYouCardId?.takeIf { it.isNotBlank() },
            workflowId = dto.workflowId?.takeIf { it.isNotBlank() },
        )
    }

    fun mapScheduleCalendar(dto: ScheduleCalendarResponseDto): ScheduleCalendarSnapshot =
        ScheduleCalendarSnapshot(
            timezone = dto.timezone.ifBlank { "Asia/Seoul" },
            routines = dto.routines.map { mapBotRoutine(it, it.botId.orEmpty()) }.toImmutableList(),
            upcoming = dto.upcoming.map { up ->
                ScheduleUpcomingItem(
                    routineId = up.routineId,
                    botId = up.botId,
                    botName = up.botName.ifBlank { up.botId },
                    title = up.title.ifBlank { up.routineId },
                    scheduledAtEpochMs = normalizeEpochMs(up.scheduledAtMs),
                    status = up.status,
                    scheduleSummary = up.scheduleSummary,
                )
            }.toImmutableList(),
        )

    fun mapParsedSchedule(dto: ParseScheduleResponseDto): ParsedScheduleDraft =
        ParsedScheduleDraft(
            title = dto.title,
            promptMd = dto.promptMd,
            scheduleMode = dto.scheduleMode.ifBlank { "daily" },
            timeOfDay = dto.timeOfDay?.takeIf { it.isNotBlank() },
            daysOfWeek = dto.daysOfWeek.orEmpty().toImmutableList(),
            dayOfMonth = dto.dayOfMonth,
            intervalMinutes = dto.intervalMinutes,
            intervalHours = dto.intervalHours,
            cron = dto.cron?.takeIf { it.isNotBlank() },
            timezone = dto.timezone?.takeIf { it.isNotBlank() },
            deepDrill = dto.deepDrill,
            scheduleSummary = dto.scheduleSummary,
        )

    fun mapWorkflowHandoff(dto: WorkflowHandoffDto): WorkflowHandoffSummary {
        val goalObj = runCatching { Json.parseToJsonElement(dto.goalJson) as? JsonObject }.getOrNull()
        val questionOrGoal = goalObj?.let { obj ->
            listOf("question", "goalPrompt", "taskSummary", "approvalLabel", "message")
                .firstNotNullOfOrNull { key -> obj[key]?.jsonPrimitive?.contentOrNull?.takeIf { it.isNotBlank() } }
        }.orEmpty()
        return WorkflowHandoffSummary(
            handoffId = dto.handoffId,
            workflowRunId = dto.workflowRunId,
            stepIndex = dto.stepIndex,
            kind = dto.kind,
            state = dto.state,
            escalationCardId = dto.escalationCardId?.takeIf { it.isNotBlank() },
            questionOrGoal = questionOrGoal,
            deadlineAtEpochMs = normalizeEpochMs(dto.deadlineAt),
        )
    }

    fun mapWorkflowRunSnapshot(dto: WorkflowRunSnapshotDto): WorkflowRunSnapshot = WorkflowRunSnapshot(
        version = dto.version.coerceAtLeast(1),
        definitionSha256 = dto.definitionSha256.trim(),
        behaviorSha256 = dto.behaviorSha256.trim(),
        nodes = dto.nodes.map { node ->
            WorkflowRunSnapshotNode(
                nodeId = node.nodeId.trim().ifEmpty { "step-${node.stepIndex}" },
                stepIndex = node.stepIndex,
                stepName = node.stepName.trim(),
                kind = node.kind.trim(),
                outputKey = node.outputKey?.trim()?.takeIf { it.isNotEmpty() },
                branchCount = node.branchCount.coerceAtLeast(0),
                displayState = WorkflowStepDisplayState.fromWire(node.displayState),
                thenNextIndex = node.thenNextIndex,
                elseNextIndex = node.elseNextIndex,
            )
        }.toImmutableList(),
    )

    fun mapWorkflowStepExecution(dto: WorkflowStepExecutionDto): WorkflowStepExecution = WorkflowStepExecution(
        stepIndex = dto.stepIndex,
        nodeId = dto.nodeId?.trim()?.takeIf { it.isNotEmpty() } ?: "step-${dto.stepIndex}",
        attempt = dto.attempt.coerceAtLeast(1),
        stepName = dto.stepName?.trim().orEmpty(),
        kind = dto.kind.trim(),
        status = dto.status.trim(),
        displayState = dto.displayState?.trim()?.takeIf { it.isNotEmpty() }
            ?.let(WorkflowStepDisplayState::fromWire)
            ?: WorkflowStepDisplayState.fromStepStatus(dto.status),
        outputKey = dto.outputKey?.trim()?.takeIf { it.isNotEmpty() },
        inputSummary = dto.inputSummary?.trim().orEmpty(),
        outputSummary = dto.outputSummary?.trim().orEmpty(),
        reasonCode = dto.reasonCode?.trim()?.takeIf { it.isNotEmpty() },
        branchCount = (dto.branchCount ?: 0).coerceAtLeast(0),
        llmCalls = dto.llmCalls.coerceAtLeast(0),
        startedAtEpochMs = normalizeEpochMs(dto.startedAt),
        endedAtEpochMs = normalizeEpochMs(dto.endedAt),
    )

    fun mapWorkflowRunSteps(
        dto: WorkflowRunStepsResponseDto,
        namesByWorkflowId: Map<String, String> = emptyMap(),
    ): WorkflowRunStepsDetail {
        val handoffs = dto.handoffs.map(::mapWorkflowHandoff).toImmutableList()
        val snapshot = dto.snapshot?.let(::mapWorkflowRunSnapshot)
        val steps = dto.steps.map(::mapWorkflowStepExecution).toImmutableList()
        val run = dto.workflowRun?.let { runDto ->
            mapWorkflowRun(
                dto = runDto,
                namesByWorkflowId = namesByWorkflowId,
                pendingHandoff = handoffs.firstOrNull { it.isPending },
                snapshot = snapshot,
                steps = steps,
            )
        }
        return WorkflowRunStepsDetail(
            workflowRun = run,
            snapshot = snapshot,
            steps = steps,
            handoffs = handoffs,
        )
    }

    fun mapWorkflowRun(
        dto: WorkflowRunDto,
        namesByWorkflowId: Map<String, String> = emptyMap(),
        pendingHandoff: WorkflowHandoffSummary? = null,
        snapshot: WorkflowRunSnapshot? = null,
        steps: ImmutableList<WorkflowStepExecution> = persistentListOf(),
    ): WorkflowRunSummary = WorkflowRunSummary(
        workflowRunId = dto.workflowRunId,
        workflowId = dto.workflowId,
        botId = dto.botId,
        name = namesByWorkflowId[dto.workflowId].orEmpty(),
        status = WorkflowRunStatus.fromWire(dto.status),
        stepCount = dto.stepCount,
        completedSteps = dto.completedSteps,
        currentStepIndex = dto.currentStepIndex,
        pendingHandoff = pendingHandoff,
        updatedAtEpochMs = normalizeEpochMs(dto.updatedAt),
        delegation = dto.delegation?.let { progress ->
            val stepIndex = progress.stepIndex
            val generation = progress.generation
            val delegationStatus = progress.delegationStatus?.takeIf { text -> text.isNotBlank() }
            if (stepIndex != null && generation != null && delegationStatus != null) {
                WorkflowDelegationProgress(
                    stepIndex = stepIndex,
                    generation = generation,
                    delegationStatus = delegationStatus,
                    afRunId = progress.afRunId?.takeIf { id -> id.isNotBlank() },
                    verificationPending = progress.verificationPending,
                    reason = progress.reason?.takeIf { text -> text.isNotBlank() },
                )
            } else {
                null
            }
        },
        verifiedStepIndexes = dto.verifiedStepIndexes,
        definitionVersion = dto.definitionVersion.coerceAtLeast(1),
        runNumber = dto.runNumber?.takeIf { it > 0 },
        definitionSha256 = dto.definitionSha256.trim(),
        behaviorSha256 = dto.behaviorSha256?.trim()?.takeIf { it.isNotEmpty() },
        snapshot = snapshot,
        steps = steps,
    )

    fun mapConnectorHealth(dto: ExternalConnectorStatusDto): ConnectorHealthSummary = ConnectorHealthSummary(
        id = dto.id,
        kind = ExternalConnectorKind.fromWire(dto.kind),
        label = dto.label.ifBlank { dto.id },
        transportMode = dto.transportMode,
        state = ExternalConnectorState.fromWire(dto.state),
        hasCredentials = dto.hasCredentials,
        accountLabel = dto.accountLabel?.takeIf { it.isNotBlank() },
        scopes = dto.scopes.map { it.trim() }.filter { it.isNotEmpty() }.toImmutableList(),
        boundBotCount = dto.boundBotCount,
        lastInboundAtEpochMs = parseInstantMs(dto.lastInboundAt),
        lastOutboundAtEpochMs = parseInstantMs(dto.lastOutboundAt),
        lastError = dto.lastError?.takeIf { it.isNotBlank() },
    )

    fun mapBotTemplateCategory(dto: BotTemplateCategoryDto): BotTemplateCategory = BotTemplateCategory(
        id = dto.id,
        labelKo = dto.labelKo.ifBlank { dto.id },
    )

    fun mapBotTemplate(dto: BotTemplateListingDto): BotTemplateSummary = BotTemplateSummary(
        templateId = dto.templateId,
        packId = dto.packId,
        packVersion = dto.packVersion,
        galleryCategory = dto.galleryCategory,
        titleKo = dto.titleKo.ifBlank { dto.templateId },
        summaryKo = dto.summaryKo,
        source = dto.source,
        firstStepsKo = dto.firstStepsKo.toImmutableList(),
        bundledSkillNamesKo = dto.bundledSkills.map { it.nameKo.ifBlank { it.skillId } }.toImmutableList(),
        defaultTriggers = dto.defaultTriggers.map { TemplateTriggerSummary(it.label, it.whenKo) }.toImmutableList(),
        integrations = dto.integrations.map { TemplateConnectorSlot(it.slot, it.displayName, it.requirement, it.state) }.toImmutableList(),
        needsSetup = dto.needsSetup,
        executionMode = BotExecutionMode.fromWire(dto.executionMode),
    )

    fun mapSummary(dto: ApprovalSummaryDto): ApprovalSummary = ApprovalSummary(
        tool = dto.tool?.takeIf { it.isNotBlank() },
        target = dto.target?.takeIf { it.isNotBlank() },
        amount = dto.amount?.takeIf { it.display.isNotBlank() }?.let { ApprovalAmount(it.minor, it.currency, it.display) },
        actionClass = ActionClass.fromWire(dto.actionClass),
        sha256 = dto.sha256,
        epoch = dto.epoch,
        botName = dto.botName,
        createdAtEpochMs = dto.createdAt,
    )

    private fun firstNonBlank(vararg values: String?): String = values.firstOrNull { !it.isNullOrBlank() }.orEmpty()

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

    fun mapCharacterState(cardState: CardState, estopped: Boolean): BotCharacterState = when {
        estopped -> BotCharacterState.ESTOPPED
        else -> when (cardState) {
            CardState.WORKING -> BotCharacterState.WORKING
            CardState.NEEDS_YOU -> BotCharacterState.NEEDS_YOU
            CardState.BLOCKED -> BotCharacterState.BLOCKED
            CardState.PAUSED -> BotCharacterState.PAUSED
            CardState.READY_TO_MERGE, CardState.MERGED -> BotCharacterState.READY_TO_MERGE
            CardState.PR_OPEN -> BotCharacterState.HUMAN_CONTROL
            CardState.ABORTING, CardState.CANCELLED -> BotCharacterState.CANCELLED
            CardState.QUEUED, CardState.IDLE -> BotCharacterState.IDLE
        }
    }

    private val confirmableInboxKinds = setOf(
        "approval",
        "spec_approval",
        "question",
        "conflict",
        "triage",
        "setup_change",
        "pr_review",
        "run_failed",
        "attach_failed",
        "attach_stalled",
        "cleanup_failed",
    )

    /** Board cards come from the `af` projection plus pending bot approvals; nothing is derived on the phone. */
    fun mapBoard(
        af: AfStateDto?,
        approvals: List<BotApprovalItem>,
        nowMs: Long,
        zone: ZoneId = ZoneId.systemDefault(),
        parallelReviewAvailable: Boolean = false,
        inbox: List<InboxItemDto> = emptyList(),
    ): List<BoardCard> {
        val cards = mutableListOf<BoardCard>()
        approvals.forEach { item ->
            if (item.stoppedRun) {
                cards += stoppedRunBoardCard(item, nowMs)
                return@forEach
            }
            val remainingMin = ((item.expiresAtEpochMs - nowMs) / 60_000L).coerceAtLeast(0)
            val biometric = if (item.descriptor.actionClass.requiresBiometric) " · 지문 인증 필수" else ""
            val waited = if (item.createdAtEpochMs > 0) {
                " · ${DurationLabel.minutes(((nowMs - item.createdAtEpochMs) / 60_000L).coerceAtLeast(0))} 대기"
            } else {
                ""
            }
            val ttl = if (item.expiresAtEpochMs > 0) "${remainingMin}분 뒤 만료" else "만료 시각 없음"
            val amount = item.summary?.amount?.display?.let { "$it · " }.orEmpty()
            val skillScript = item.skillScript
            cards += BoardCard(
                id = "approval:${item.approvalId}",
                title = if (skillScript != null) {
                    skillScript.skillName.ifBlank { skillScript.skillId.ifBlank { item.descriptor.toolName } }
                } else {
                    "${item.descriptor.toolName} → ${item.descriptor.target}"
                },
                meta = "$amount$ttl$biometric$waited",
                cardState = CardState.NEEDS_YOU,
                waitingKind = WaitingKind.HUMAN,
                kindTag = if (skillScript != null) "스크립트 스킬" else item.descriptor.actionClass.kindLabelKo,
                source = "확인",
                runId = item.runId.ifBlank { null },
                approvalId = item.approvalId,
                avatarSeed = item.botId,
            )
        }
        af?.projects.orEmpty().forEach { project ->
            val titlesByRun = project.cards.mapNotNull { card -> card.run?.let { it to card } }.toMap()
            project.runs.forEach { run ->
                val waiting = run.waiting
                val kind = WaitingKind.fromWire(waiting?.kind)
                val retryAt = waiting?.retryAt?.let(::normalizeEpochMs)
                val title = titlesByRun[run.run]?.title?.takeIf { it.isNotBlank() } ?: run.run
                val meta = when {
                    kind == WaitingKind.PROVIDER_BACKOFF && retryAt != null ->
                        "재시도 예정 ${formatClock(retryAt, zone)} · ${waiting?.retries ?: 0}회 재시도"
                    else -> buildString {
                        append(project.id)
                        run.attempt?.takeIf { it.n > 0 }?.let { append(" · ").append(it.task).append(" #").append(it.n) }
                    }
                }
                val headSha = project.prs.firstOrNull { it.run == run.run }?.sha?.takeIf { it.isNotBlank() }
                cards += BoardCard(
                    id = "run:${project.id}:${run.run}",
                    title = title,
                    meta = meta,
                    cardState = mapCardState(run.cardState),
                    waitingKind = kind,
                    retryAtEpochMs = retryAt,
                    kindTag = run.actions.firstOrNull()?.let(WorkActionMapper::label),
                    source = "작업",
                    projectId = project.id,
                    runId = run.run,
                    avatarSeed = "${project.id}/${run.run}",
                    parallelReview = ParallelReviewMapper.mapRunReview(
                        runId = run.run,
                        projectId = project.id,
                        headSha = headSha,
                        dto = run.review,
                        parallelReviewAvailable = parallelReviewAvailable,
                    ),
                )
            }
            project.cards.filter { it.run == null }.forEach { card ->
                cards += BoardCard(
                    id = "card:${project.id}:${card.key}",
                    title = card.title?.takeIf { it.isNotBlank() } ?: card.key,
                    meta = listOfNotNull(project.id, card.provider, card.refused?.let { "잠김" }).joinToString(" · "),
                    cardState = mapCardState(card.cardState),
                    waitingKind = WaitingKind.NONE,
                    source = "작업",
                    projectId = project.id,
                    avatarSeed = "${project.id}/${card.key}",
                )
            }
        }
        val existingApprovalIds = approvals.flatMapTo(mutableSetOf()) { item ->
            listOfNotNull(item.approvalId, item.cardId.takeIf { it.isNotBlank() })
        }
        val existingRunIds = af?.projects.orEmpty()
            .flatMapTo(mutableSetOf()) { project -> project.runs.map { it.run } }
        val existingAfCards = af?.projects.orEmpty()
            .flatMapTo(mutableSetOf()) { project ->
                project.cards.map { card -> project.id to card.key } +
                    project.runs.map { run -> project.id to run.run }
            }
        inbox.forEach { dto ->
            if (!dto.status.trim().equals("open", ignoreCase = true)) return@forEach
            val strippedId = dto.id.removePrefix("approval:").removePrefix("apr:")
            if (dto.id in existingApprovalIds || strippedId in existingApprovalIds) return@forEach
            if (dto.id.startsWith("af:", ignoreCase = true)) {
                val parts = dto.id.split(':')
                val part1 = parts.getOrNull(1)
                val part2 = parts.getOrNull(2)
                val part3 = parts.getOrNull(3)
                if (
                    part3 in existingRunIds ||
                    (part1 != null && part2 != null && (part1 to part2) in existingAfCards) ||
                    part1 in existingRunIds
                ) {
                    return@forEach
                }
            }
            val normalizedKind = dto.kind.trim().lowercase()
            if (normalizedKind !in confirmableInboxKinds && !dto.notify.trim().equals("needs_you", ignoreCase = true)) {
                return@forEach
            }
            val kindLabel = PrimaryUiLabels.notificationKindLabelKo(normalizedKind)
            val cardState = when (normalizedKind) {
                "pr_review" -> CardState.READY_TO_MERGE
                "run_failed", "attach_failed" -> CardState.BLOCKED
                "cleanup_failed" -> CardState.ABORTING
                else -> CardState.NEEDS_YOU
            }
            val waitingKind = when (normalizedKind) {
                "pr_review" -> WaitingKind.CI
                "run_failed", "attach_failed", "cleanup_failed" -> WaitingKind.CONTROLLER
                else -> WaitingKind.HUMAN
            }
            val cleanProjectId = dto.projectId?.trim()?.takeIf { it.isNotEmpty() }
            val cleanSessionId = dto.sessionId?.trim()?.takeIf { it.isNotEmpty() }
            val meta = listOfNotNull(
                dto.body?.trim()?.takeIf { it.isNotEmpty() },
                cleanProjectId,
            ).joinToString(" · ").ifBlank { kindLabel }
            cards += BoardCard(
                id = "inbox:${dto.id}",
                title = dto.title.ifBlank { kindLabel },
                meta = meta,
                cardState = cardState,
                waitingKind = waitingKind,
                kindTag = normalizedKind.ifBlank { null },
                source = "확인",
                projectId = cleanProjectId,
                sessionId = cleanSessionId,
                avatarSeed = cleanProjectId ?: dto.id,
                securityWarning = SecurityWarningText.normalizePlainText(dto.securityWarning),
            )
        }
        return cards
    }

    fun mapThreadBots(bots: List<BotSummary>, approvals: List<BotApprovalItem>, estopped: Boolean): List<ThreadBot> =
        bots.map { bot ->
            val pending = approvals.count { it.botId == bot.botId }
            val state = if (estopped) CardState.BLOCKED else bot.cardState
            ThreadBot(
                botId = bot.botId,
                displayName = bot.displayName,
                subtitle = PrimaryUiLabels.botRoleLabelKo(bot.role),
                cardState = if (pending > 0) CardState.NEEDS_YOU else state,
                characterState = mapCharacterState(if (pending > 0) CardState.NEEDS_YOU else state, estopped),
                pendingCount = pending,
                identitySeed = bot.identitySeed,
            )
        }

    fun mapToolActivities(
        toolEvents: List<BotToolEventDto>,
        toolCalls: List<BotToolEventDto> = emptyList(),
    ): ImmutableList<BotToolActivity> = BotToolActivity.normalizeAll(
        primary = toolEvents.map { it.toActivityInput() },
        fallback = toolCalls.map { it.toActivityInput() },
    )

    fun mapBotChatMessage(
        dto: BotChatMessageDto,
        fallbackConversationId: String? = null,
    ): BotChatMessage = BotChatMessage(
        messageId = dto.messageId.ifBlank { "msg-${dto.seq}-${dto.createdAt}" },
        conversationId = dto.conversationId.trim().ifEmpty { fallbackConversationId?.trim().orEmpty() },
        seq = dto.seq,
        role = BotChatRole.fromWire(dto.role),
        content = dto.content,
        linkedRunId = dto.linkedRunId?.takeIf { it.isNotBlank() },
        linkedApprovalId = dto.linkedApprovalId?.takeIf { it.isNotBlank() },
        createdAtEpochMs = if (dto.createdAt > 0L) normalizeEpochMs(dto.createdAt) else 0L,
        toolEvents = mapToolActivities(dto.toolEvents, dto.toolCalls),
        contentRevision = dto.contentRevision,
        phase = BotMessagePhase.fromWire(dto.phase),
        isFinal = dto.isFinal,
    )

    fun mapRoomMember(dto: RoomMemberDto): RoomMemberDetail = RoomMemberDetail(
        botId = dto.botId,
        ordinal = dto.ordinal,
        displayName = dto.displayName?.takeIf { it.isNotBlank() },
        role = dto.role?.takeIf { it.isNotBlank() },
        provider = dto.provider?.takeIf { it.isNotBlank() },
        model = dto.model?.takeIf { it.isNotBlank() },
        state = dto.state?.takeIf { it.isNotBlank() },
        avatarSeed = dto.avatarSeed?.trim()?.takeIf { it.isNotEmpty() },
    )

    fun mapRoomMessage(dto: RoomMessageDto, fallbackRoomId: String = ""): RoomMessage {
        val rawRole = dto.senderRole.ifBlank { dto.originClass }.ifBlank { "assistant" }
        val normalizedRole = when (rawRole.trim().lowercase()) {
            "user", "owner" -> "user"
            "system" -> "system"
            "assistant", "bot" -> "assistant"
            else -> rawRole.trim().lowercase()
        }
        val resolvedBotId = dto.senderBotId?.takeIf { it.isNotBlank() }
            ?: if (normalizedRole == "user" || normalizedRole == "system") {
                null
            } else {
                dto.authorRef?.takeIf { ref ->
                    ref.isNotBlank() &&
                        !ref.equals("owner", ignoreCase = true) &&
                        !ref.equals("user", ignoreCase = true) &&
                        !ref.equals("system", ignoreCase = true)
                }
            }
        val resolvedTurnSeq = (dto.turnSeq ?: 0).takeIf { it != 0 } ?: (dto.seqOrder ?: 0)
        return RoomMessage(
            messageId = dto.messageId.ifBlank { dto.msgId },
            heldClientMessageId = dto.executionHold?.takeIf { it.reason == "sender_corrected" }
                ?.clientMessageId?.takeIf { it.isNotBlank() },
            roomId = dto.roomId.ifBlank { fallbackRoomId },
            senderRole = normalizedRole,
            senderBotId = resolvedBotId,
            content = dto.content.ifBlank { dto.bodyText },
            hop = dto.hop ?: 0,
            turnSeq = resolvedTurnSeq,
            handoffTo = dto.handoffTo?.takeIf { it.isNotBlank() },
            handoffSummary = dto.handoffSummary?.takeIf { it.isNotBlank() },
            inRoomHandoff = dto.inRoomHandoff ?: false,
            qaRequestId = dto.qaRequestId?.takeIf { it.isNotBlank() },
            provider = dto.provider?.takeIf { it.isNotBlank() },
            model = dto.model?.takeIf { it.isNotBlank() },
            status = dto.status?.takeIf { it.isNotBlank() } ?: "done",
            createdAtEpochMs = normalizeEpochMs(dto.createdAt ?: 0L),
            toolEvents = mapToolActivities(dto.toolEvents, dto.toolCalls),
            contentRevision = dto.contentRevision,
            durationMs = dto.durationMs ?: dto.elapsedMs,
            seqOrder = dto.seqOrder,
        )
    }

    fun mapRoomMessagesPage(
        dto: RoomMessagesPageResponseDto,
        fallbackRoomId: String = "",
    ): RoomMessagesPage {
        val resolvedRoomId = dto.roomId.trim().ifBlank { fallbackRoomId }
        val rawItems = dto.messages.ifEmpty { dto.items }
        val mapped = rawItems.map { mapRoomMessage(it, resolvedRoomId) }
        val rawCursor = (dto.nextBeforeSeq as? JsonPrimitive)
            ?.takeUnless { it is JsonNull }
            ?.contentOrNull
            ?.trim()
            ?.takeIf { it.isNotEmpty() }
        val resolvedCursor = rawCursor ?: if (dto.hasMore) {
            mapped.firstOrNull()?.seqOrder?.toString()
        } else {
            null
        }
        return RoomMessagesPage(
            roomId = resolvedRoomId,
            messages = mapped,
            hasMore = dto.hasMore && !resolvedCursor.isNullOrBlank(),
            nextBeforeSeq = resolvedCursor,
            totalCount = dto.totalCount,
        )
    }

    fun mapRoom(dto: RoomDto): RoomSummary {
        val memberDetails = dto.memberDetails.map(::mapRoomMember)
        val members = dto.members.filter { it.isNotBlank() }.ifEmpty {
            memberDetails.map { it.botId }.filter { it.isNotBlank() }
        }
        val effectiveCount = when {
            dto.memberCount > 0 -> dto.memberCount
            members.isNotEmpty() -> members.size
            else -> 0
        }
        val resolvedChainStatus = dto.activeChainStatus.trim().takeIf { it.isNotEmpty() }
            ?: deriveChainStatusFromState(dto.state)
        val resolvedTokenBudget = dto.activeChainTokenBudget ?: dto.chainTokenBudget ?: 0L
        val resolvedOwnerCards = dto.ownerCards.mapNotNull { mapRoomOwnerCard(it, dto.roomId) }
            .sortedWith(compareBy<RoomOwnerCard> { it.seqOrder }.thenBy { it.createdAtEpochMs }.thenBy { it.cardId })
        return RoomSummary(
            roomId = dto.roomId,
            name = dto.name.ifBlank { dto.roomId },
            mode = dto.mode,
            memberCount = effectiveCount,
            turnSeq = dto.turnSeq,
            maxHops = dto.maxHops,
            chainStatus = resolvedChainStatus,
            state = dto.state,
            coordinatorBotId = dto.coordinatorBotId?.takeIf { it.isNotBlank() },
            turnOwner = dto.turnOwner?.takeIf { it.isNotBlank() },
            hopCount = dto.hopCount ?: dto.hops,
            standupNextIndex = dto.standupNextIndex,
            policyEpoch = dto.policyEpoch,
            taint = dto.taint,
            starterPrompt = dto.starterPrompt?.takeIf { it.isNotBlank() },
            haltReason = (dto.haltReason ?: dto.haltedReason)?.takeIf { it.isNotBlank() },
            activeChainId = dto.activeChainId?.takeIf { it.isNotBlank() },
            interruptRequested = dto.interruptRequested,
            inRoomHandoff = dto.inRoomHandoff,
            members = members,
            memberDetails = memberDetails,
            messages = dto.messages.map { mapRoomMessage(it, dto.roomId) },
            activeChainTokensUsed = (dto.activeChainTokensUsed ?: 0L).coerceAtLeast(0L),
            activeChainTokenBudget = resolvedTokenBudget.coerceAtLeast(0L),
            ownerCards = resolvedOwnerCards,
            workspacePath = dto.workspacePath?.trim()?.takeIf { it.isNotEmpty() },
            workspaceLabel = dto.workspaceLabel?.trim()?.takeIf { it.isNotEmpty() },
        )
    }

    fun mapRoomOwnerCard(element: JsonElement, fallbackRoomId: String = ""): RoomOwnerCard? {
        val obj = element as? JsonObject ?: return null
        val cardId = obj.jsonString("cardId") ?: obj.jsonString("card_id") ?: return null
        val kindRaw = obj.jsonString("kind")
        val optionsJsonRaw = obj.jsonString("optionsJson")
            ?: obj.jsonString("options_json")
            ?: (obj["options"] as? JsonArray)?.toString()
        val rawOptions = parseRoomOwnerCardOptions(optionsJsonRaw, obj["options"] as? JsonArray)
        val evidenceElem = obj["evidenceJson"].takeUnless { it == null || it is JsonNull }
            ?: obj["evidence_json"].takeUnless { it == null || it is JsonNull }
        val evidenceJsonRaw = when (evidenceElem) {
            is JsonPrimitive -> if (evidenceElem.isString) evidenceElem.contentOrNull else null
            is JsonObject -> evidenceElem.toString()
            else -> null
        }
        val (rawCardEvidence, isEmptyEnvelope) = DecisionEvidenceJsonParser.parseEvidenceJsonElement(evidenceElem)
        val normalized = DecisionEvidenceSanitizer.normalizeStoredDecision(
            optionEntries = rawOptions.map { it.optionId to it.claims },
            blockClaims = DecisionOptionClaims(),
            rawEvidence = rawCardEvidence,
        )
        val parsedOptions = rawOptions.zip(normalized.optionClaims) { option, (_, claims) ->
            option.copy(claims = claims)
        }.toImmutableList()
        val expiresAtRaw = obj.jsonLong("expiresAt") ?: obj.jsonLong("expires_at")
        val createdAtRaw = obj.jsonLong("createdAt") ?: obj.jsonLong("created_at") ?: 0L
        return RoomOwnerCard(
            cardId = cardId,
            kind = RoomOwnerCardKind.fromWire(kindRaw),
            roomId = obj.jsonString("roomId") ?: obj.jsonString("room_id") ?: fallbackRoomId,
            chainId = obj.jsonString("chainId") ?: obj.jsonString("chain_id") ?: "",
            reason = obj.jsonString("reason") ?: "",
            botId = (obj.jsonString("botId") ?: obj.jsonString("bot_id"))?.takeIf { it.isNotBlank() },
            prompt = obj.jsonString("prompt")?.takeIf { it.isNotBlank() },
            status = RoomOwnerCardStatus.fromWire(obj.jsonString("status")),
            optionsJson = optionsJsonRaw,
            options = parsedOptions,
            expiresAtEpochMs = expiresAtRaw?.takeIf { it > 0L }?.let(::normalizeEpochMs),
            committedAction = (obj.jsonString("committedAction") ?: obj.jsonString("committed_action"))?.takeIf { it.isNotBlank() },
            committedRef = (obj.jsonString("committedRef") ?: obj.jsonString("committed_ref"))?.takeIf { it.isNotBlank() },
            createdAtEpochMs = if (createdAtRaw > 0L) normalizeEpochMs(createdAtRaw) else 0L,
            seqOrder = (obj.jsonInt("seqOrder") ?: obj.jsonInt("seq_order") ?: 0),
            evidenceJson = evidenceJsonRaw,
            evidence = normalized.evidence,
            hasEmptyEvidenceEnvelope = isEmptyEnvelope,
        )
    }

    fun parseRoomOwnerCardOptions(
        optionsJson: String?,
        directArray: JsonArray? = null,
    ): List<RoomOwnerCardOption> {
        val array = directArray ?: run {
            val raw = optionsJson?.trim().orEmpty()
            if (raw.isEmpty()) return emptyList()
            val parsed = runCatching { automationJson.parseToJsonElement(raw) }.getOrNull() ?: return emptyList()
            when (parsed) {
                is JsonArray -> parsed
                is JsonObject -> parsed["options"] as? JsonArray
                else -> null
            }
        } ?: return emptyList()

        return array.mapIndexedNotNull { idx, elem ->
            val item = elem as? JsonObject ?: return@mapIndexedNotNull null
            val actionRaw = item.jsonString("actionKind")
                ?: item.jsonString("action_kind")
                ?: item.jsonString("action")
            val actionKind = RoomCardActionKind.fromWire(actionRaw) ?: return@mapIndexedNotNull null
            val optionId = listOf("optionId", "option_id", "id")
                .firstNotNullOfOrNull { k -> DecisionEvidenceSanitizer.cleanText(item.jsonString(k)).takeIf(String::isNotEmpty) }
                ?: "${actionKind.wire}-$idx"
            val label = listOf("label", "title")
                .firstNotNullOfOrNull { k -> DecisionEvidenceSanitizer.cleanText(item.jsonString(k)).takeIf(String::isNotEmpty) }
                ?: actionKind.labelKo
            val paramsObj = item["params"] as? JsonObject
            val paramsMap = paramsObj?.entries
                ?.mapNotNull { (k, v) ->
                    val prim = v as? JsonPrimitive ?: return@mapNotNull null
                    if (prim is JsonNull) return@mapNotNull null
                    k to prim.content
                }
                ?.toMap()
                .orEmpty()
            RoomOwnerCardOption(
                optionId = optionId,
                actionKind = actionKind,
                label = label,
                description = DecisionEvidenceSanitizer.cleanText(item.jsonString("description")).ifEmpty { null },
                botId = (item.jsonString("botId") ?: item.jsonString("bot_id"))?.takeIf { it.isNotBlank() },
                params = paramsMap.toImmutableMap(),
                claims = DecisionEvidenceJsonParser.parseOptionClaims(item),
            )
        }
    }

    private fun JsonObject.jsonString(key: String): String? {
        val prim = this[key] as? JsonPrimitive ?: return null
        if (prim is JsonNull) return null
        return prim.contentOrNull
    }

    private fun JsonObject.jsonLong(key: String): Long? {
        val prim = this[key] as? JsonPrimitive ?: return null
        if (prim is JsonNull) return null
        return prim.contentOrNull?.toLongOrNull()
    }

    private fun JsonObject.jsonInt(key: String): Int? = jsonLong(key)?.toInt()

    private fun JsonObject.jsonBool(key: String): Boolean? {
        val prim = this[key] as? JsonPrimitive ?: return null
        if (prim is JsonNull) return null
        return prim.contentOrNull?.toBooleanStrictOrNull()
    }

    fun decodeRoomCardCommitExecution(root: JsonObject): RoomCardCommitExecution? {
        val execObj = root["execution"] as? JsonObject
        val cardObj = root["card"] as? JsonObject
        val delegated = execObj?.jsonBool("delegated") ?: root.jsonBool("delegated")
        val afRunId = (
            execObj?.jsonString("afRunId")
                ?: execObj?.jsonString("af_run_id")
                ?: root.jsonString("afRunId")
                ?: root.jsonString("af_run_id")
            )?.trim()?.takeIf { it.isNotEmpty() }
        if (execObj == null && cardObj == null && delegated == null && afRunId == null) return null
        val prefillObj = execObj?.get("prefill") as? JsonObject
        val prefill = prefillObj?.let { obj ->
            RoomCardCommitPrefill(
                botId = obj.jsonString("botId")?.takeIf { it.isNotBlank() },
                displayName = obj.jsonString("displayName")?.takeIf { it.isNotBlank() },
                prompt = obj.jsonString("prompt")?.takeIf { it.isNotBlank() },
                projectId = obj.jsonString("projectId")?.takeIf { it.isNotBlank() },
                projectName = obj.jsonString("projectName")?.takeIf { it.isNotBlank() },
                branchName = obj.jsonString("branchName")?.takeIf { it.isNotBlank() },
                task = obj.jsonString("task")?.takeIf { it.isNotBlank() },
                name = obj.jsonString("name")?.takeIf { it.isNotBlank() },
                slug = obj.jsonString("slug")?.takeIf { it.isNotBlank() },
                summary = obj.jsonString("summary")?.takeIf { it.isNotBlank() },
                starterPrompt = obj.jsonString("starterPrompt")?.takeIf { it.isNotBlank() },
            )
        }
        val actionRaw = execObj?.jsonString("actionKind")
            ?: cardObj?.jsonString("committedAction")
        val committedRef = (cardObj?.jsonString("committedRef") ?: cardObj?.jsonString("committed_ref"))
            ?.takeIf { it.isNotBlank() }
        return RoomCardCommitExecution(
            actionKind = RoomCardActionKind.fromWire(actionRaw),
            targetSurface = execObj?.jsonString("targetSurface")?.takeIf { it.isNotBlank() },
            requiresHumanConfirmation = execObj?.jsonBool("requiresHumanConfirmation") == true,
            artifactPath = execObj?.jsonString("artifactPath")?.takeIf { it.isNotBlank() },
            previewPath = execObj?.jsonString("previewPath")?.takeIf { it.isNotBlank() },
            title = execObj?.jsonString("title")?.takeIf { it.isNotBlank() },
            prefill = prefill,
            committedRef = committedRef,
            delegated = delegated,
            afRunId = afRunId,
        )
    }

    fun decodeRoomCardCommitResult(root: JsonObject): RoomCardCommitResult? {
        val hasRoom = root["room"] is JsonObject || root["roomId"] != null
        if (!hasRoom) return null
        val execution = decodeRoomCardCommitExecution(root)
        return RoomCardCommitResult(
            room = decodeRoomPayload(root),
            execution = execution,
            delegated = execution?.delegated ?: root.jsonBool("delegated"),
            afRunId = execution?.afRunId ?: (root.jsonString("afRunId") ?: root.jsonString("af_run_id"))?.trim()?.takeIf { it.isNotEmpty() },
        )
    }

    fun decodeRoomPayload(root: JsonObject): RoomSummary {
        val roomElement = (root["room"] as? JsonObject) ?: root
        val dto = automationJson.decodeFromJsonElement<RoomDto>(roomElement)
        return mapRoom(dto)
    }

    fun decodeRoomSendResult(root: JsonObject, fallbackRoomId: String): RoomSendResult {
        val roomObj = (root["room"] as? JsonObject)
            ?: root.takeIf { it["roomId"] != null && (it["name"] != null || it["state"] != null || it["members"] != null) }
        val room = roomObj?.let { runCatching { mapRoom(automationJson.decodeFromJsonElement<RoomDto>(it)) }.getOrNull() }
        val messageObj = (root["message"] as? JsonObject)
            ?: root.takeIf { it["messageId"] != null || it["msgId"] != null }
        val message = messageObj?.let {
            runCatching { mapRoomMessage(automationJson.decodeFromJsonElement<RoomMessageDto>(it), fallbackRoomId) }.getOrNull()
        }
        return RoomSendResult(room = room, message = message)
    }

    fun deriveChainStatusFromState(state: String): String = when (state.trim().uppercase()) {
        "TURN_ACTIVE", "ROUTING" -> "running"
        "AWAITING_OWNER" -> "awaiting_owner"
        "COMPLETED" -> "completed"
        "HALTED_LOOP", "HALTED_BUDGET", "ESTOPPED", "HALTED", "STOPPED", "PAUSED" -> "halted"
        "ARCHIVED" -> "archived"
        else -> "idle"
    }

    private val errorKinds = setOf("run_failed", "cleanup_failed", "attach_failed")

    fun mapNotification(dto: InboxItemDto): NotificationEntry {
        val state = when (dto.kind) {
            "approval", "question", "conflict", "spec_approval", "triage", "setup_change", "attach_stalled" -> CardState.NEEDS_YOU
            "pr_review" -> CardState.READY_TO_MERGE
            "run_failed", "attach_failed" -> CardState.BLOCKED
            "cleanup_failed" -> CardState.ABORTING
            else -> CardState.IDLE
        }
        val kindLabel = PrimaryUiLabels.notificationKindLabelKo(dto.kind)
        return NotificationEntry(
            id = dto.id,
            title = dto.title.ifBlank { kindLabel },
            kindTag = kindLabel,
            createdAtEpochMs = parseInstantMs(dto.createdAt) ?: 0L,
            isOpen = dto.status == "open",
            isError = dto.notify == "failure" || dto.kind in errorKinds,
            cardState = state,
            sessionId = dto.sessionId,
            rawKind = dto.kind,
            projectId = dto.projectId?.trim()?.takeIf { it.isNotEmpty() },
            requestId = dto.requestId?.trim()?.takeIf { it.isNotEmpty() },
            securityWarning = SecurityWarningText.normalizePlainText(dto.securityWarning),
        )
    }

    fun mapEvidenceTargets(
        af: AfStateDto?,
        sessions: List<SessionDto>,
        parallelReviewAvailable: Boolean = false,
    ): List<EvidenceTarget> {
        val out = mutableListOf<EvidenceTarget>()
        af?.projects.orEmpty().forEach { project ->
            val titlesByRun = project.cards.mapNotNull { card -> card.run?.let { it to card } }.toMap()
            project.runs.forEach { run ->
                val headSha = project.prs.firstOrNull { it.run == run.run }?.sha?.takeIf { it.isNotBlank() }
                out += EvidenceTarget(
                    runId = run.run,
                    projectId = project.id,
                    title = titlesByRun[run.run]?.title?.takeIf { it.isNotBlank() } ?: run.run,
                    cardState = mapCardState(run.cardState),
                    sessionId = sessions.firstOrNull { (it.afRun ?: it.afRunCamel) == run.run }?.id,
                    headSha = headSha,
                    actions = WorkActionMapper.map(run.actions),
                    parallelReview = ParallelReviewMapper.mapRunReview(
                        runId = run.run,
                        projectId = project.id,
                        headSha = headSha,
                        dto = run.review,
                        parallelReviewAvailable = parallelReviewAvailable,
                    ),
                    stopReason = AttachStopReasonMapper.find(af, project.id, run.run),
                )
            }
        }
        return out
    }

    fun mapProjectSession(
        dto: SessionDto,
        projectName: String = "",
        afRunCardStates: Map<String, CardState> = emptyMap(),
    ): ProjectSessionSummary {
        val resolvedProjectId = dto.projectId?.trim().orEmpty()
        val fallbackTitle = if (projectName.isNotBlank()) "$projectName 대화" else "프로젝트 대화"
        val resolvedTitle = firstNonBlank(dto.title, dto.purpose, fallbackTitle)
        val updatedAtEpochMs = parseInstantMs(dto.updatedAt) ?: parseInstantMs(dto.createdAt) ?: 0L
        val resolvedAfRun = (dto.afRun ?: dto.afRunCamel)?.takeIf { it.isNotBlank() }
        val resolvedProvider = dto.provider?.trim()?.takeIf { it.isNotEmpty() }
        val resolvedAccountId = dto.accountId?.trim()?.takeIf { it.isNotEmpty() }
        val explicitHostLogin = (dto.hostLoginInUse as? JsonPrimitive)?.let {
            !it.isString && it.booleanOrNull == true
        } == true
        return ProjectSessionSummary(
            sessionId = dto.id,
            projectId = resolvedProjectId,
            title = resolvedTitle,
            status = dto.status,
            role = dto.role?.takeIf { it.isNotBlank() } ?: "agent",
            provider = dto.provider?.takeIf { it.isNotBlank() },
            accountId = resolvedAccountId,
            model = dto.model?.takeIf { it.isNotBlank() },
            updatedAt = dto.updatedAt?.takeIf { it.isNotBlank() },
            updatedAtEpochMs = updatedAtEpochMs,
            afRun = resolvedAfRun,
            linkedCardState = resolvedAfRun?.let { afRunCardStates[it] },
            parentSessionId = dto.parentSessionId?.trim()?.takeIf { it.isNotEmpty() }
                ?: dto.forkedFrom?.sessionId?.takeIf { it.isNotBlank() },
            forkKind = dto.forkedFrom?.kind?.takeIf { it.isNotBlank() },
            archivedAt = dto.archivedAt?.takeIf { it.isNotBlank() },
            pinnedAt = dto.pinnedAt?.trim()?.takeIf { it.isNotEmpty() },
            autonomy = dto.autonomy?.takeIf { it.isNotBlank() },
            effectiveAutonomy = dto.effectiveAutonomy?.takeIf { it.isNotBlank() },
            sessionMode = dto.sessionMode?.trim()?.takeIf { it.isNotEmpty() },
            worktreeRemovedAt = dto.worktreeRemovedAt?.trim()?.takeIf { it.isNotEmpty() },
            serviceTier = dto.serviceTier?.trim()?.lowercase()?.takeIf { it.isNotEmpty() && it != "standard" },
            purpose = dto.purpose?.trim()?.takeIf { it.isNotEmpty() },
            hostLoginInUse = explicitHostLogin && resolvedAccountId == null && resolvedProvider != null,
            contextHandoff = mapContextHandoff(dto.contextHandoff),
        )
    }

    fun isSessionsHandoffAvailable(capabilities: CapabilitiesSnapshotDto?): Boolean =
        capabilities?.takeIf { it.schema == 1 }
            ?.items?.get(SESSION_HANDOFF_CAPABILITY_ID)?.state == "available"

    fun mapContextHandoff(dto: ContextHandoffDto?): SessionContextHandoff? {
        if (dto == null) return null
        val sources = dto.sources.mapNotNull(::mapContextHandoffHop)
        val target = mapContextHandoffHop(dto.target) ?: return null
        if (sources.isEmpty()) return null
        return SessionContextHandoff(
            seqIndex = if (dto.seqIndex > 0) dto.seqIndex else sources.size,
            sources = sources,
            target = target,
            updatedAt = dto.updatedAt?.trim()?.takeIf { it.isNotEmpty() },
        )
    }

    private fun mapContextHandoffHop(dto: ContextHandoffHopDto): ContextHandoffHop? {
        val provider = dto.provider.trim()
        val model = dto.model?.trim()?.takeIf { it.isNotEmpty() }
        if (provider.isEmpty() && model == null) return null
        return ContextHandoffHop(
            provider = provider,
            model = model,
            accountId = dto.accountId?.trim()?.takeIf { it.isNotEmpty() },
            accountDisplayName = dto.accountDisplayName?.trim()?.takeIf { it.isNotEmpty() },
            switchedAt = dto.switchedAt?.trim()?.takeIf { it.isNotEmpty() },
        )
    }

    fun mapContextHandoffNoticeItem(
        element: JsonElement?,
        fallbackSessionId: String,
        fallbackHandoff: SessionContextHandoff? = null,
    ): ProjectSessionMessage? {
        val root = element as? JsonObject ?: return null
        val inner = root["item"] as? JsonObject
        val entry = if (inner != null) {
            SessionItemDto(
                sessionId = root["sessionId"].primitiveContentOrNull()?.trim().orEmpty().ifEmpty { fallbackSessionId },
                threadId = root["threadId"].primitiveContentOrNull()?.trim().orEmpty(),
                turnId = root["turnId"].primitiveContentOrNull()?.trim().orEmpty(),
                position = (root["position"] as? JsonPrimitive)?.contentOrNull?.toIntOrNull() ?: 0,
                item = inner,
                createdAt = root["createdAt"].primitiveContentOrNull(),
                updatedAt = root["updatedAt"].primitiveContentOrNull(),
            )
        } else {
            SessionItemDto(
                sessionId = fallbackSessionId,
                turnId = root["turnId"].primitiveContentOrNull()?.trim().orEmpty(),
                item = root,
                createdAt = root["createdAt"].primitiveContentOrNull(),
                updatedAt = root["updatedAt"].primitiveContentOrNull(),
            )
        }
        val mapped = mapSessionItem(entry) ?: return null
        return if (mapped.contextHandoff == null && fallbackHandoff != null) {
            mapped.copy(contextHandoff = fallbackHandoff)
        } else {
            mapped
        }
    }

    fun isProjectModesAvailable(capabilities: CapabilitiesSnapshotDto?): Boolean =
        capabilities?.takeIf { it.schema == 1 }
            ?.items?.get("projects.modes")?.state == "available"

    fun mapAfRunCardStates(af: AfStateDto?): Map<String, CardState> {
        val byRun = LinkedHashMap<String, CardState>()
        af?.projects.orEmpty().forEach { project ->
            project.runs.forEach { run ->
                byRun[run.run] = mapCardState(run.cardState)
            }
        }
        af?.runs.orEmpty().forEach { run ->
            byRun[run.run] = mapCardState(run.cardState)
        }
        return byRun
    }

    fun mapKnownSessionIds(sessions: List<SessionDto>): Set<String> =
        sessions.mapNotNullTo(mutableSetOf()) { it.id.trim().takeIf(String::isNotEmpty) }

    fun mapProjectlessSessions(
        sessions: List<SessionDto>,
        af: AfStateDto? = null,
    ): List<ProjectSessionSummary> {
        val afRunCardStates = mapAfRunCardStates(af)
        return sessions.mapNotNull { dto ->
            val archived = dto.archivedAt?.trim().orEmpty()
            val projectId = dto.projectId?.trim().orEmpty()
            if (dto.id.isBlank() ||
                archived.isNotEmpty() ||
                dto.status.trim().equals("archived", ignoreCase = true) ||
                projectId.isNotEmpty() ||
                dto.id.startsWith("af:") ||
                dto.purpose.equals(com.agentflow.mobile.core.model.WORK_TASK_SESSION_PURPOSE, ignoreCase = true) ||
                dto.forkedFrom?.kind.equals("side_chat", ignoreCase = true)
            ) {
                return@mapNotNull null
            }
            val role = dto.role?.trim().orEmpty()
            val fallbackLabel = if (role.equals("orchestrator", ignoreCase = true)) "총괄" else "일반"
            mapProjectSession(dto, fallbackLabel, afRunCardStates)
        }.sortedWith(
            compareByDescending<ProjectSessionSummary> { it.updatedAtEpochMs }
                .thenBy { it.sessionId },
        )
    }

    fun mapRegisteredProjects(
        projects: List<ProjectDto>,
        sessions: List<SessionDto>,
        af: AfStateDto? = null,
    ): List<RegisteredProject> {
        val afRunCardStates = mapAfRunCardStates(af)
        val activeProjects = projects.filter { it.archivedAt.isNullOrBlank() }
        val activeSessions = sessions.filter {
            it.id.isNotBlank() &&
                it.archivedAt.isNullOrBlank() &&
                !it.status.equals("archived", ignoreCase = true) &&
                !it.projectId.isNullOrBlank() &&
                !it.purpose.equals(com.agentflow.mobile.core.model.WORK_TASK_SESSION_PURPOSE, ignoreCase = true)
        }
        val sessionsByProject = activeSessions.groupBy { it.projectId!!.trim() }
        return activeProjects.map { project ->
            val displayName = firstNonBlank(
                project.name,
                project.path.trimEnd('/').substringAfterLast('/'),
                project.id,
            )
            val mappedSessions = sessionsByProject[project.id]
                .orEmpty()
                .map { session -> mapProjectSession(session, displayName, afRunCardStates) }
                .sortedWith(compareByDescending<ProjectSessionSummary> { it.updatedAtEpochMs }.thenBy { it.sessionId })
                .toImmutableList()
            RegisteredProject(
                projectId = project.id,
                name = displayName,
                path = project.path,
                defaultProvider = project.defaultProvider?.takeIf { it.isNotBlank() },
                defaultModel = project.defaultModel?.takeIf { it.isNotBlank() },
                sessions = mappedSessions,
                pinned = project.pinned,
                defaultBranch = project.defaultBranch,
                defaultEffort = project.defaultEffort,
                autonomy = project.autonomy,
                githubConnected = project.github != null,
                projectMode = ProjectMode.fromWire(project.projectMode),
                codeScopeGlobs = project.codeScopeGlobs.orEmpty()
                    .map { it.trim() }
                    .filter { it.isNotEmpty() }
                    .toImmutableList(),
            )
        }
    }

    fun mapQueuedMessage(dto: QueuedMessageDto, fallbackSessionId: String = ""): SessionQueuedMessage? {
        val cleanId = dto.id.trim()
        if (cleanId.isEmpty()) return null
        val inputObj = dto.input as? JsonObject
        val text = firstNonBlank(
            inputObj?.get("text").primitiveContentOrNull(),
            dto.input.primitiveContentOrNull(),
        )
        val content = formatSessionMessageContent(
            text = text,
            attachmentsElement = inputObj?.get("attachments"),
        ) ?: return null
        return SessionQueuedMessage(
            id = cleanId,
            sessionId = dto.sessionId.trim().ifBlank { fallbackSessionId },
            text = content,
            sender = dto.sender?.trim()?.takeIf { it.isNotEmpty() },
            createdAt = dto.createdAt,
            editable = dto.editable,
            held = dto.state == "held",
        )
    }

    fun mapSessionDetail(dto: SessionDetailResponseDto, fallbackSessionId: String): ProjectSessionDetail {
        val sessionDto = dto.session ?: SessionDto(id = fallbackSessionId)
        val session = mapProjectSession(sessionDto)
        val queuedMessages = dto.queuedMessages
            .mapNotNull { q ->
                val cleanId = q.id.trim()
                if (cleanId.isEmpty()) return@mapNotNull null
                val mapped = mapQueuedMessage(q, session.sessionId)
                com.agentflow.mobile.core.model.QueuedSessionMessage(
                    messageId = mapped?.id ?: cleanId,
                    text = mapped?.text.orEmpty(),
                    sender = mapped?.sender ?: q.sender?.trim()?.takeIf { it.isNotEmpty() },
                    createdAt = mapped?.createdAt ?: q.createdAt,
                    editable = (mapped?.editable ?: q.editable) == true,
                    held = q.state == "held",
                )
            }
            .toImmutableList()
        val sortedItems = dto.items
            .sortedWith(
                compareBy<SessionItemDto>(
                    { it.position },
                    { parseInstantMs(it.createdAt) ?: parseInstantMs(it.updatedAt) ?: Long.MAX_VALUE },
                    { it.turnId },
                ),
            )
        val turnStatesById = dto.turns
            .filter { it.id.isNotBlank() }
            .associate { turn ->
                val state = when (turn.status.trim().lowercase()) {
                    "queued" -> com.agentflow.mobile.core.model.SessionMessageTurnState.QUEUED
                    "cancelled", "canceled" -> com.agentflow.mobile.core.model.SessionMessageTurnState.CANCELLED
                    else -> com.agentflow.mobile.core.model.SessionMessageTurnState.SENT
                }
                turn.id to state
            }
        val seenIds = mutableSetOf<String>()
        val messageIdsByIndex = mutableMapOf<Int, String>()
        val automaticTurnIds = CompletionCheckMapper.automaticTurnIds(sortedItems, dto.turns, session.sessionId)
        val rawMessages = sortedItems
            .mapIndexedNotNull { index, item ->
                if (CompletionCheckMapper.isAutomaticMessage(item, automaticTurnIds)) return@mapIndexedNotNull null
                val turnState = turnStatesById[item.turnId]
                    ?: com.agentflow.mobile.core.model.SessionMessageTurnState.SENT
                mapSessionItem(item, turnState)?.let { mapped ->
                    val uniqueId = if (seenIds.add(mapped.messageId)) {
                        mapped.messageId
                    } else {
                        "${mapped.messageId}#$index"
                    }
                    messageIdsByIndex[index] = uniqueId
                    mapped.copy(
                        messageId = uniqueId,
                        turnId = item.turnId.takeIf { it.isNotBlank() },
                        threadId = item.threadId.takeIf { it.isNotBlank() },
                    )
                }
            }
        val (queuedUserMessages, regularMessages) = rawMessages.partition {
            it.role == BotChatRole.USER && it.turnState == com.agentflow.mobile.core.model.SessionMessageTurnState.QUEUED
        }
        val threadsById = dto.threads
            .filter { it.id.isNotBlank() && (it.sessionId.isBlank() || it.sessionId == session.sessionId) }
            .associateBy { it.id }
        val toolCalls = toolCallsByMessageId(sortedItems, messageIdsByIndex, regularMessages, threadsById, session.sessionId)
        val messages = (regularMessages + queuedUserMessages)
            .map { message -> toolCalls[message.messageId]?.let { message.copy(toolCalls = it) } ?: message }
            .toImmutableList()
        val subagentsById = linkedMapOf<String, SubagentItem>()
        for (entry in sortedItems) {
            if (entry.sessionId.isNotBlank() && entry.sessionId != session.sessionId) continue
            val obj = entry.item as? JsonObject ?: continue
            val childThreadId = obj["childThreadId"].primitiveContentOrNull()?.trim().orEmpty()
            val threadMeta = threadsById[childThreadId]
            val createdMs = parseInstantMs(entry.createdAt) ?: parseInstantMs(entry.updatedAt) ?: 0L
            val updatedMs = parseInstantMs(entry.updatedAt) ?: createdMs
            val parsed = SubagentJsonParser.parseSubagentItem(
                obj = obj,
                sessionId = session.sessionId,
                parentThreadId = entry.threadId.ifBlank { threadMeta?.parentThreadId.orEmpty() },
                position = entry.position,
                createdAtEpochMs = createdMs,
                updatedAtEpochMs = updatedMs,
                threadTitle = threadMeta?.title,
                threadAgentType = threadMeta?.agentType,
                allowControlId = true,
            ) ?: continue
            subagentsById[parsed.itemId] = parsed
        }
        val validatedSubagents = SubagentControlPolicy
            .validateControls(session.sessionId, subagentsById.values.toList())
            .toImmutableList()
        val reportedTodo = sortedItems.asReversed().firstNotNullOfOrNull { entry ->
            (entry.item as? JsonObject)
                ?.takeIf { entry.sessionId.isBlank() || entry.sessionId == session.sessionId }
                ?.let(ReportedTodoJsonParser::parse)
        }
        val activeTodoPlan = com.agentflow.mobile.core.model.ActiveTodoPlanParser.parse(dto.activeTodoPlan)
        val activeTodoPlanOuterTurnState = activeTodoPlan?.turnId
            ?.takeIf { it.isNotBlank() }
            ?.let { turnId -> dto.turns.firstOrNull { it.id == turnId }?.status }
            ?.let { status -> com.agentflow.mobile.core.model.resolveOuterTurnState(status) }
        val followups = extractActiveFollowups(sortedItems, threadsById, session.sessionId)
        val ownTurns = dto.turns.filter { it.sessionId.isBlank() || it.sessionId == session.sessionId }
        val turnTiming = TurnTimingHarness.parse(dto.turnTiming)
        val activeTurnStartedAt = ownTurns
            .lastOrNull { it.status.trim().lowercase() in STARTED_TURN_STATUSES }
            ?.startedAt
        return ProjectSessionDetail(
            session = session,
            messages = messages,
            subagents = validatedSubagents,
            reportedTodo = reportedTodo,
            activeTodoPlan = activeTodoPlan,
            activeTodoPlanOuterTurnState = activeTodoPlanOuterTurnState,
            queuedMessages = queuedMessages,
            completionChecks = CompletionCheckMapper.map(sortedItems, messageIdsByIndex, session.sessionId),
            automaticReturns = CompletionCheckMapper.automaticReturns(sortedItems, messageIdsByIndex, automaticTurnIds, session.sessionId),
            followups = followups,
            activeTurnStartedAtEpochMs = TurnTimingHarness.executionStartEpochMs(turnTiming)
                ?: parseInstantMs(activeTurnStartedAt),
            limitState = SessionLimitParser.parse(sessionDto.limitResume, ownTurns.lastOrNull()?.error),
            turnTiming = turnTiming,
            workTasks = PmWorkTasksMapper.mapListJson(dto.workTasks),
        )
    }

    private val STARTED_TURN_STATUSES = setOf("running", "starting")
    private val SIDE_CHAT_HEADER = Regex("""^\[From side chat [^\]\n]*]\n\n""")

    private fun toolCallsByMessageId(
        sortedItems: List<SessionItemDto>,
        messageIdsByIndex: Map<Int, String>,
        anchors: List<ProjectSessionMessage>,
        threadsById: Map<String, SessionThreadDto>,
        sessionId: String,
    ): Map<String, ImmutableList<SessionToolCall>> {
        val anchorIds = anchors.mapTo(mutableSetOf()) { it.messageId }
        val calls = linkedMapOf<String, LinkedHashMap<String, SessionToolCall>>()
        var anchor = anchors.firstOrNull()?.messageId ?: return emptyMap()
        sortedItems.forEachIndexed { index, entry ->
            messageIdsByIndex[index]?.takeIf { it in anchorIds }?.let { anchor = it }
            if (entry.sessionId.isNotBlank() && entry.sessionId != sessionId) return@forEachIndexed
            if (!threadsById[entry.threadId]?.parentThreadId.isNullOrBlank()) return@forEachIndexed
            val item = entry.item as? JsonObject ?: return@forEachIndexed
            val call = SessionToolCallMapper.map(item, "${entry.turnId}-${entry.position}") ?: return@forEachIndexed
            calls.getOrPut(anchor) { linkedMapOf() }[call.id] = call
        }
        return calls.mapValues { (_, byId) -> byId.values.toImmutableList() }
    }

    fun mapSessionWindow(
        dto: SessionWindowResponseDto,
        fallbackSessionId: String,
        queuedMessages: List<QueuedMessageDto> = emptyList(),
    ): ProjectSessionDetail {
        val older = dto.focused?.items.orEmpty()
        val detail = mapSessionDetail(
            SessionDetailResponseDto(
                session = dto.session,
                items = older + dto.items,
                threads = dto.focused?.threads.orEmpty() + dto.threads,
                turns = dto.focused?.turns.orEmpty() + dto.turns,
                queuedMessages = queuedMessages,
                activeTodoPlan = dto.activeTodoPlan,
                turnTiming = dto.turnTiming,
                workTasks = dto.workTasks,
            ),
            fallbackSessionId,
        )
        val recent = dto.items.mapTo(mutableSetOf()) { entry ->
            (entry.item as? JsonObject)?.get("id").primitiveContentOrNull()?.takeIf { it.isNotBlank() }
                ?: "${entry.turnId}-${entry.position}"
        }
        val onlyOneOlderTurn = older.isNotEmpty() && dto.earlierTurns == 1
        val adjacent = onlyOneOlderTurn ||
            (older.isNotEmpty() && dto.items.minOfOrNull { it.position } == older.maxOf { it.position } + 1)
        val skipsTurns = !adjacent && detail.messages.any { it.messageId !in recent }
        val rootThreadId = dto.session?.rootThreadId?.takeIf { it.isNotBlank() }
            ?: dto.threads.firstOrNull { it.parentThreadId.isNullOrBlank() && it.id.isNotBlank() }?.id
        val childThreadIds = dto.threads
            .filter { !it.parentThreadId.isNullOrBlank() }
            .map { it.id }
            .toSet()
        val oldestTurnId = dto.turns
            .firstOrNull { turn ->
                turn.id.isNotBlank() && when {
                    rootThreadId != null -> turn.threadId.isBlank() || turn.threadId == rootThreadId
                    else -> turn.threadId.isBlank() || turn.threadId !in childThreadIds
                }
            }
            ?.id
        return detail.copy(
            resumesAtMessageId = if (skipsTurns) detail.messages.firstOrNull { it.messageId in recent }?.messageId else null,
            hasEarlierTurns = dto.hasMoreTurns && !onlyOneOlderTurn,
            earlierTurnsCount = dto.earlierTurns.coerceAtLeast(0),
            oldestTurnId = oldestTurnId,
        )
    }

    private fun extractActiveFollowups(
        sortedItems: List<SessionItemDto>,
        threadsById: Map<String, SessionThreadDto>,
        sessionId: String,
    ): FollowupList? {
        val childThreadIds = threadsById.values
            .filter { !it.parentThreadId.isNullOrBlank() }
            .map { it.id }
            .toSet()
        var targetTurnId: String? = null
        for (entry in sortedItems.asReversed()) {
            if (entry.sessionId.isNotBlank() && entry.sessionId != sessionId) continue
            if (entry.threadId.isNotBlank() && entry.threadId in childThreadIds) continue
            val entryTurnId = entry.turnId.takeIf { it.isNotBlank() }
            if (targetTurnId == null && entryTurnId != null) {
                targetTurnId = entryTurnId
            } else if (targetTurnId != null && entryTurnId != targetTurnId) {
                return null
            }
            val obj = entry.item as? JsonObject ?: continue
            val kind = obj["kind"].primitiveContentOrNull()?.trim().orEmpty()
            if (kind == "followups") {
                return FollowupsJsonParser.parse(obj, fallbackItemId = "${entry.turnId}:${entry.position}")
            }
            if (kind == "user_message") {
                return null
            }
        }
        return null
    }

    private fun JsonElement?.primitiveContentOrNull(): String? =
        (this as? JsonPrimitive)?.takeIf { it !is JsonNull }?.contentOrNull

    private fun extractAttachmentSummary(attachmentsElement: JsonElement?): String? {
        val attachments = attachmentsElement as? JsonArray ?: return null
        if (attachments.isEmpty()) return null
        val labels = attachments.mapNotNull { entry ->
            when (entry) {
                is JsonObject -> {
                    val direct = firstNonBlank(
                        entry["name"].primitiveContentOrNull(),
                        entry["filename"].primitiveContentOrNull(),
                        entry["fileName"].primitiveContentOrNull(),
                        entry["title"].primitiveContentOrNull(),
                    ).trim()
                    if (direct.isNotEmpty()) {
                        direct
                    } else {
                        val pathLabel = entry["path"].primitiveContentOrNull()?.trim()
                            ?.trimEnd('/')
                            ?.substringAfterLast('/')
                            ?.takeIf { it.isNotEmpty() }
                        firstNonBlank(
                            pathLabel,
                            entry["url"].primitiveContentOrNull(),
                            entry["kind"].primitiveContentOrNull(),
                        ).trim().takeIf { it.isNotEmpty() }
                    }
                }
                else -> entry.primitiveContentOrNull()?.trim()?.takeIf { it.isNotEmpty() }
            }
        }
        return when {
            labels.isEmpty() -> "첨부 파일 ${attachments.size}개"
            labels.size == attachments.size -> "첨부 파일: ${labels.joinToString(", ")}"
            else -> "첨부 파일 ${attachments.size}개: ${labels.joinToString(", ")}"
        }
    }

    private fun formatSessionMessageContent(text: String, attachmentsElement: JsonElement?): String? {
        val trimmedText = text.trim()
        val attachmentSummary = extractAttachmentSummary(attachmentsElement)
        return when {
            trimmedText.isEmpty() && attachmentSummary == null -> null
            trimmedText.isEmpty() -> attachmentSummary
            attachmentSummary == null -> trimmedText
            else -> "$trimmedText\n\n$attachmentSummary"
        }
    }

    private fun mapSessionItem(
        entry: SessionItemDto,
        turnState: com.agentflow.mobile.core.model.SessionMessageTurnState = com.agentflow.mobile.core.model.SessionMessageTurnState.SENT,
    ): ProjectSessionMessage? {
        val obj = entry.item as? JsonObject ?: return null
        val kind = obj["kind"].primitiveContentOrNull()?.trim()?.lowercase().orEmpty()
        val id = obj["id"].primitiveContentOrNull()?.takeIf { it.isNotBlank() }
            ?: "${entry.turnId}-${entry.position}"
        val createdAtEpochMs = parseInstantMs(entry.createdAt) ?: parseInstantMs(entry.updatedAt) ?: 0L
        return when (kind) {
            "user_message" -> {
                val inputObj = obj["input"] as? JsonObject
                val delivery = (obj["sideChatDelivery"] as? JsonObject)?.let { meta ->
                    SideChatDelivery(
                        sessionId = meta["sessionId"].primitiveContentOrNull()?.trim().orEmpty(),
                        title = meta["title"].primitiveContentOrNull()?.trim().orEmpty(),
                    )
                }
                val sentText = firstNonBlank(
                    inputObj?.get("text").primitiveContentOrNull(),
                    obj["text"].primitiveContentOrNull(),
                )
                val text = if (delivery == null) sentText else SIDE_CHAT_HEADER.replaceFirst(sentText, "")
                val attachmentsElem = inputObj?.get("attachments") ?: obj["attachments"]
                val hasAttachments = (attachmentsElem as? JsonArray)?.isNotEmpty() == true
                val content = formatSessionMessageContent(
                    text = text,
                    attachmentsElement = attachmentsElem,
                ) ?: return null
                val itemStatus = obj["status"].primitiveContentOrNull()?.trim()?.lowercase().orEmpty()
                val resolvedTurnState = when (itemStatus) {
                    "cancelled", "canceled" -> com.agentflow.mobile.core.model.SessionMessageTurnState.CANCELLED
                    "queued" -> com.agentflow.mobile.core.model.SessionMessageTurnState.QUEUED
                    else -> turnState
                }
                ProjectSessionMessage(
                    messageId = id,
                    role = BotChatRole.USER,
                    content = content,
                    createdAtEpochMs = createdAtEpochMs,
                    turnState = resolvedTurnState,
                    hasAttachments = hasAttachments,
                    rawUserText = text.takeIf { it.isNotBlank() },
                    sideChatDelivery = delivery,
                )
            }
            "assistant_message", "agent_message" -> {
                val outputObj = obj["output"] as? JsonObject
                val text = firstNonBlank(
                    obj["text"].primitiveContentOrNull(),
                    obj["content"].primitiveContentOrNull(),
                    outputObj?.get("text").primitiveContentOrNull(),
                )
                val itemStatus = obj["status"].primitiveContentOrNull()?.trim()?.lowercase().orEmpty()
                val isInterruptedFilesAnchor =
                    id.startsWith("interrupted-files:") && itemStatus in setOf("cancelled", "canceled")
                val content = formatSessionMessageContent(
                    text = text,
                    attachmentsElement = obj["attachments"] ?: outputObj?.get("attachments"),
                ) ?: if (isInterruptedFilesAnchor) "" else return null
                val coreBlocks = GenUiActivityMapper.evaluateCoreBlocks(SESSION_BLOCK_SOURCE, id, obj, createdAtEpochMs)
                ProjectSessionMessage(
                    messageId = id,
                    role = BotChatRole.ASSISTANT,
                    content = content,
                    createdAtEpochMs = createdAtEpochMs,
                    genuiBlocks = coreBlocks.map { it.result }.toImmutableList(),
                    renderedFenceIndices = coreBlocks.filter { it.stripFence }.map { it.fenceIndex }.toImmutableList(),
                    turnState = if (isInterruptedFilesAnchor) {
                        com.agentflow.mobile.core.model.SessionMessageTurnState.CANCELLED
                    } else {
                        turnState
                    },
                )
            }
            "error" -> {
                val errObj = obj["error"] as? JsonObject
                val errorCode = (errObj?.get("code") ?: obj["code"]).primitiveContentOrNull()?.trim()?.takeIf { it.isNotEmpty() }
                val rawMessage = (errObj?.get("message") ?: obj["message"]).primitiveContentOrNull()
                val errorDetail = (errObj?.get("detail") ?: obj["detail"]).primitiveContentOrNull()?.trim()?.takeIf { it.isNotEmpty() }
                val rawRetryable = ((errObj?.get("retryable") ?: obj["retryable"]) as? JsonPrimitive)?.booleanOrNull
                val isInlineMediaBudget = errorCode.equals("inline_media_budget_exceeded", ignoreCase = true)
                val text = firstNonBlank(
                    serverErrorMessageKo(errorCode, rawMessage),
                    if (isInlineMediaBudget) serverErrorMessageKo("inline_media_budget_exceeded", "inline_media_budget_exceeded") else null,
                    obj["error"].primitiveContentOrNull(),
                    obj["text"].primitiveContentOrNull(),
                ).trim()
                if (text.isEmpty()) null else ProjectSessionMessage(
                    messageId = id,
                    role = BotChatRole.SYSTEM,
                    content = text,
                    createdAtEpochMs = createdAtEpochMs,
                    isError = true,
                    errorCode = errorCode,
                    errorRetryable = if (isInlineMediaBudget) false else rawRetryable,
                    errorDetail = errorDetail,
                )
            }
            "notice" -> {
                val code = obj["code"].primitiveContentOrNull()?.trim()?.takeIf { it.isNotEmpty() }
                val level = obj["level"].primitiveContentOrNull()?.trim()?.lowercase()?.takeIf { it.isNotEmpty() } ?: "info"
                val parsedHandoff = if (code?.equals(SESSION_CONTEXT_HANDOFF_NOTICE_CODE, ignoreCase = true) == true) {
                    SessionContextHandoffParser.parseJson(obj["contextHandoff"] ?: obj["data"] ?: obj["handoff"] ?: obj)
                } else {
                    null
                }
                val rawText = firstNonBlank(
                    obj["message"].primitiveContentOrNull(),
                    obj["text"].primitiveContentOrNull(),
                ).trim()
                val resolvedText = rawText.ifEmpty {
                    when (code?.lowercase()) {
                        "team_result_missing" -> "팀 결과가 빠졌을 수 있어요."
                        "inline_media_omitted" -> "이전 그림을 제외하고 글 기록만으로 이어갑니다."
                        SESSION_CONTEXT_HANDOFF_NOTICE_CODE -> if (parsedHandoff != null) "컨텍스트 인계" else ""
                        else -> ""
                    }
                }
                if (resolvedText.isEmpty() && parsedHandoff == null) null else ProjectSessionMessage(
                    messageId = id,
                    role = BotChatRole.SYSTEM,
                    content = resolvedText.ifEmpty { "컨텍스트 인계" },
                    createdAtEpochMs = createdAtEpochMs,
                    isError = level == "error",
                    noticeCode = code ?: "notice",
                    noticeLevel = level,
                    contextHandoff = parsedHandoff,
                )
            }
            "user_question" -> mapUserQuestion(obj)?.let { userQuestion ->
                ProjectSessionMessage(
                    messageId = id,
                    role = BotChatRole.ASSISTANT,
                    content = userQuestion.questions.joinToString("\n") { it.question },
                    createdAtEpochMs = createdAtEpochMs,
                    userQuestion = userQuestion,
                )
            }
            else -> null
        }
    }

    private fun mapUserQuestion(obj: JsonObject): SessionUserQuestion? {
        val requestId = obj["requestId"].primitiveContentOrNull()?.trim()?.takeIf { it.isNotEmpty() } ?: return null
        val questions = (obj["questions"] as? JsonArray).orEmpty().mapNotNull { element ->
            val question = element as? JsonObject ?: return@mapNotNull null
            val questionId = firstNonBlank(
                question["id"].primitiveContentOrNull(),
                question["key"].primitiveContentOrNull(),
            ).takeIf { it.isNotBlank() } ?: return@mapNotNull null
            val options = (question["options"] as? JsonArray).orEmpty().mapNotNull(::mapQuestionOption)
            val freeText = listOf("allowFreeText", "allowCustom", "allowOther")
                .firstNotNullOfOrNull { question[it].primitiveContentOrNull() }
            SessionQuestion(
                id = questionId,
                question = question["question"].primitiveContentOrNull()?.takeIf { it.isNotBlank() } ?: questionId,
                header = question["header"].primitiveContentOrNull()?.takeIf { it.isNotBlank() },
                options = options.toImmutableList(),
                multiSelect = question["multiSelect"].primitiveContentOrNull() == "true",
                allowFreeText = freeText?.let { it == "true" } ?: options.isEmpty(),
            )
        }
        if (questions.isEmpty()) return null
        val answers = (obj["answers"] as? JsonObject).orEmpty().mapValues { (_, values) ->
            (values as? JsonArray).orEmpty().mapNotNull { it.primitiveContentOrNull() }.toImmutableList()
        }
        return SessionUserQuestion(
            requestId = requestId,
            status = obj["status"].primitiveContentOrNull()?.trim().orEmpty(),
            questions = questions.toImmutableList(),
            answers = answers.toImmutableMap(),
        )
    }

    private fun mapQuestionOption(element: JsonElement): SessionQuestionOption? {
        val option = element as? JsonObject
            ?: return element.primitiveContentOrNull()?.takeIf { it.isNotBlank() }?.let { SessionQuestionOption(it, it) }
        val label = option["label"].primitiveContentOrNull()?.takeIf { it.isNotBlank() }
        val id = option["id"].primitiveContentOrNull()?.takeIf { it.isNotBlank() } ?: label ?: return null
        return SessionQuestionOption(
            id = id,
            label = label ?: id,
            description = option["description"].primitiveContentOrNull()?.takeIf { it.isNotBlank() },
        )
    }

    fun mapAfExit(approvalId: String, code: Int?, timedOut: Boolean): ApprovalOutcome {
        if (code == null) {
            return ApprovalOutcome(
                approvalId,
                false,
                AfExitCode.IO_OR_CORRUPT,
                awaitingSnapshot = true,
                detail = "결과를 확인하지 못했어요. 접수됐을 수 있으니 새 상태를 확인해 주세요.",
            )
        }
        val exit = if (timedOut) AfExitCode.BUSY else AfExitCode.fromCode(code)
        val accepted = exit == AfExitCode.OK || exit == AfExitCode.ACCEPTED_CLEANUP_PENDING
        val detail = when (exit) {
            AfExitCode.OK -> "접수됨 · 다음 스냅샷 대기"
            AfExitCode.ACCEPTED_CLEANUP_PENDING -> "접수됐으나 정리·원장 기록이 남았습니다 · 다음 스냅샷 대기"
            AfExitCode.BUSY -> "잠시 바쁨 · 잠시 후 다시 시도하세요"
            AfExitCode.REFUSED -> "거부 — 요청한 일은 하지 않았습니다"
            AfExitCode.IO_OR_CORRUPT -> "오류 — 입출력 또는 손상 (종료 코드 ${exit.code})"
            AfExitCode.REMOTE_UNREACHABLE -> "접수 여부 미확인 (종료 코드 75) — 원격 호스트에 닿지 못했습니다. 연결 후 보드를 다시 확인하세요"
            AfExitCode.CONFIG_ERROR -> "설정 오류 (종료 코드 78)"
        }
        return ApprovalOutcome(approvalId, accepted, exit, awaitingSnapshot = accepted, detail = detail)
    }

    fun mapHostStatus(dto: HostStatusDto): HostStatus = HostStatus(
        mode = HostMode.fromWire(dto.mode),
        headlessHost = dto.headlessHost,
        canResume = dto.canResume,
        instanceId = dto.instanceId,
        desktopConnectionState = DesktopConnectionState.fromNullable(dto.desktopConnected),
    )

    fun mapHostResume(dto: HostResumeResponseDto): HostResumeResult = HostResumeResult(
        ok = dto.ok,
        mode = HostMode.fromWire(dto.mode),
        restarting = dto.restarting,
    )

    fun mapQaArtifact(dto: QaJobArtifactDto): QaArtifact = QaArtifact(
        artifactId = dto.artifactId,
        kind = dto.kind,
        relPath = dto.relPath,
        sha256 = dto.sha256,
        bytes = dto.bytes,
        mimeType = dto.mimeType?.takeIf { it.isNotBlank() } ?: inferArtifactMime(dto.relPath, dto.kind),
    )

    fun mapQaJobResult(dto: QaJobResultDto): QaJobResult = QaJobResult(
        status = QaVerdict.fromWire(dto.status),
        code = dto.code?.takeIf { it.isNotBlank() },
        builtCommitSha = dto.builtCommitSha,
        artifactSha256 = dto.artifactSha256.orEmpty(),
        installedSha256 = dto.installedSha256.orEmpty(),
        appQaRunId = dto.appQaRunId.orEmpty(),
        deviceId = dto.deviceId.orEmpty(),
        deviceName = dto.deviceName.orEmpty(),
        osVersion = dto.osVersion.orEmpty(),
        requiredTestIds = dto.requiredTestIds,
        tests = dto.tests.map { test ->
            val resolvedId = test.id.ifBlank { test.testId }
            QaTestResult(
                testId = resolvedId,
                name = test.name.ifBlank { resolvedId },
                status = QaVerdict.fromWire(test.status),
                durationMs = test.durationMs,
                message = test.message?.takeIf { it.isNotBlank() },
            )
        },
        failedStep = dto.failedStep?.takeIf { it.isNotBlank() },
        resultSha256 = dto.resultSha256,
        isAfRunDone = false,
    )

    fun mapQaBindingChain(dto: QaBindingChainDto): QaBindingChain = QaBindingChain(
        approvedSha = dto.approvedSha,
        checkoutSha = dto.checkoutSha,
        builtSha = dto.builtSha,
        installedSha = dto.installedSha,
        runId = dto.runId,
        matched = dto.matched,
    )

    fun mapQaAttempt(dto: QaAttemptDto, fallbackRequestId: String): QaAttempt {
        val platform = QaPlatform.fromWire(dto.platform) ?: QaPlatform.ANDROID
        return QaAttempt(
            requestId = dto.requestId.ifBlank { fallbackRequestId },
            platform = platform,
            attempt = dto.attempt.coerceAtLeast(1),
            state = QaJobState.fromWire(dto.state),
            cause = QaAttemptCause.fromWire(dto.cause),
            cancelRequestedAt = dto.cancelRequestedAt?.takeIf { it.isNotBlank() },
            result = dto.result?.let(::mapQaJobResult),
            artifacts = dto.artifacts.map(::mapQaArtifact),
            reasonCode = dto.reasonCode?.takeIf { it.isNotBlank() },
            bindingChain = dto.bindingChain?.let(::mapQaBindingChain),
        )
    }

    fun mapQaRequest(dto: QaRequestDto): QaRequest = QaRequest(
        requestId = dto.requestId,
        projectId = dto.projectId,
        afRun = dto.afRun,
        cardKey = dto.cardKey.ifBlank { dto.afRun },
        afRequestId = dto.afRequestId?.takeIf { it.isNotBlank() },
        commitSha = dto.commitSha,
        suiteId = dto.suiteId,
        suiteVersion = dto.suiteVersion,
        requiredPlatforms = dto.requiredPlatforms.mapNotNull(QaPlatform::fromWire),
        payloadSha256 = dto.payloadSha256,
        state = QaRequestState.fromWire(dto.state),
        approvedBy = dto.approvedBy?.takeIf { it.isNotBlank() },
        approvedAt = dto.approvedAt?.takeIf { it.isNotBlank() },
        attempts = dto.attempts.map { mapQaAttempt(it, dto.requestId) },
        botProseNote = dto.botProseNote.orEmpty(),
        isAfRunDone = false,
        participants = dto.participants.map { it.trim() }.filter { it.isNotEmpty() },
        requestedByBotId = dto.requestedByBotId?.takeIf { it.isNotBlank() },
        botNote = dto.botNote?.takeIf { it.isNotBlank() },
        discardedAt = dto.discardedAt?.takeIf { it.isNotBlank() },
        nodeOnline = dto.nodeOnline,
    )

    private fun inferArtifactMime(relPath: String, kind: String): String = when {
        relPath.endsWith(".jpg", ignoreCase = true) || relPath.endsWith(".jpeg", ignoreCase = true) -> "image/jpeg"
        relPath.endsWith(".webp", ignoreCase = true) -> "image/webp"
        relPath.endsWith(".png", ignoreCase = true) || kind.contains("screenshot", ignoreCase = true) -> "image/png"
        relPath.endsWith(".json", ignoreCase = true) -> "application/json"
        else -> "application/octet-stream"
    }

    fun mapUsage(
        report: UsageReportDto,
        limits: RateLimitsDto?,
        budgets: BudgetsDto?,
        limitsFailed: Boolean = false,
    ): UsageSnapshot {
        val dayCount = report.days.size
        val total = report.totals.costUsd?.takeIf { it.isFinite() && report.totals.unpricedTurns == 0 }
        val providerSeries = report.series["provider"].orEmpty()
        val modelSeries = report.series["model"].orEmpty()
        val lastDays = if (total != null && providerSeries.isNotEmpty() && providerSeries.all { it.dailyCostUsd.size == dayCount }) {
            report.days.takeLast(14)
        } else emptyList()
        val lastCosts = List(lastDays.size) { index ->
            providerSeries.sumOf { it.dailyCostUsd[dayCount - lastDays.size + index] }
        }
        val modelProviderMap = report.topSessions
            .filter { it.model.isNotBlank() && it.provider.isNotBlank() }
            .associate { it.model to it.provider }
        val subscription = report.billing.values.any { it == "subscription" }
        val rangeLabel = if (report.days.isEmpty()) "" else "${shortMonthDay(report.days.first())} – ${shortMonthDay(report.days.last())} · ${report.timezone}"
        val warnRemainingPercent = limits?.warnPercent?.let { (100 - it).coerceIn(0, 100) } ?: 20
        return UsageSnapshot(
            rangeLabel = rangeLabel,
            timezone = report.timezone,
            totalCostUsd = total,
            perDayUsd = if (dayCount > 0) total?.div(dayCount) else null,
            estimatedCostUsd = report.totals.estimatedCostUsd?.takeIf { it.isFinite() && report.totals.unpricedTurns == 0 },
            billingLabel = when {
                subscription -> "구독 로그인"
                report.billing.isEmpty() -> "결제 방식 미확인"
                else -> "API 결제"
            },
            isApiEquivalent = subscription,
            dailyCostUsd = lastCosts,
            dailyLabels = lastDays.map(::shortSlashDate),
            windows = run {
                val rawWindows = limits?.windows.orEmpty()
                val accountsByProvider = rawWindows
                    .groupBy { it.provider }
                    .mapValues { (_, list) ->
                        list.map { it.accountId?.trim().takeUnless { id -> id.isNullOrEmpty() } ?: "default" }.toSet()
                    }
                rawWindows.map { window ->
                    val resolvedAccountId = window.accountId?.trim().takeUnless { it.isNullOrEmpty() } ?: "default"
                    val baseLabel = window.label.ifBlank { "${window.provider} · ${window.windowId}" }
                    val multiAccount = (accountsByProvider[window.provider]?.size ?: 0) > 1
                    val explicitAccountId = resolvedAccountId != "default" &&
                        !resolvedAccountId.startsWith("default:") &&
                        !resolvedAccountId.startsWith("host:")
                    val accountTag = window.accountLabel?.trim()?.takeIf {
                        it.isNotEmpty() && it != "default" && !it.startsWith("default:") && !it.startsWith("host:")
                    } ?: resolvedAccountId.takeIf { multiAccount || explicitAccountId }?.let { raw ->
                        if (raw == "default" || raw.startsWith("default:") || raw.startsWith("host:")) "내 계정" else raw
                    }
                    val fullLabel = if (accountTag != null && !baseLabel.contains(accountTag)) {
                        "$accountTag · $baseLabel"
                    } else {
                        baseLabel
                    }
                    LimitWindowRow(
                        label = fullLabel,
                        usedPercent = window.usedPercent?.toInt(),
                        level = when (window.status) {
                            "limited" -> LimitLevel.LIMITED
                            "warning" -> LimitLevel.WARNING
                            else -> LimitLevel.OK
                        },
                        resetsAtEpochMs = parseInstantMs(window.resetsAt),
                        stale = window.stale,
                        key = "${window.provider}:$resolvedAccountId:${window.windowId}",
                        measuredAtEpochMs = window.usedPercentAt?.takeIf { window.usedPercent != null }?.let(::parseInstantMs)
                            ?: parseInstantMs(window.observedAt),
                        windowMinutes = window.windowMinutes?.takeIf { it > 0 },
                        provider = window.provider.trim(),
                        accountId = resolvedAccountId,
                        accountLabel = window.accountLabel?.trim()?.takeIf { it.isNotEmpty() },
                        rawLabel = baseLabel,
                    )
                }
            },
            budgets = budgets?.budgets.orEmpty().filter { it.budget.enabled }.map { status ->
                BudgetRow(
                    label = status.budget.projectId ?: "전체 프로젝트",
                    periodLabel = (if (status.budget.period == "monthly") "달" else "하루") +
                        " · ${status.budget.warnAtPercent}%에서 알림",
                    warnAtPercent = status.budget.warnAtPercent,
                    level = when (status.state) {
                        "exceeded" -> BudgetLevel.EXCEEDED
                        "warning" -> BudgetLevel.WARNING
                        else -> BudgetLevel.OK
                    },
                    spentUsd = status.spentUsd,
                    limitUsd = status.budget.limitUsd,
                )
            },
            warnRemainingPercent = warnRemainingPercent,
            providerEntries = limits?.summary?.entries.orEmpty().map { entry ->
                UsageProviderEntry(
                    provider = entry.provider.trim(),
                    displayName = entry.displayName.ifBlank { entry.provider },
                    accountId = entry.accountId.trim().ifEmpty { "default" },
                    accountLabel = entry.accountLabel?.trim()?.takeIf { it.isNotEmpty() },
                    state = entry.state,
                    unavailableReason = entry.unavailableReason?.trim()?.takeIf { it.isNotEmpty() },
                    nextFetchAllowedAtEpochMs = parseInstantMs(entry.nextFetchAllowedAt),
                    minIntervalSeconds = entry.minIntervalSeconds?.takeIf { it > 0 },
                    manualRefreshAllowed = entry.manualRefreshAllowed,
                )
            },
            limitsFailed = limitsFailed,
            tokenTotals = mapUsageTotals(report.totals),
            previousTotals = report.previousTotals?.let(::mapUsageTotals),
            providerSeries = providerSeries.map { series ->
                UsageSeriesItem(
                    key = series.key,
                    label = series.label.ifBlank { series.key },
                    provider = series.key,
                    costUsd = series.costUsd,
                    resolvedCostUsd = series.resolvedCostUsd?.takeIf { it.isFinite() },
                    costStatus = series.costStatus,
                    unpricedTurns = series.unpricedTurns,
                    tokens = series.tokens,
                    turns = series.turns,
                    dailyCostUsd = series.dailyCostUsd,
                    dailyResolvedCostUsd = series.dailyResolvedCostUsd,
                    dailyTokens = series.dailyTokens,
                )
            },
            modelSeries = modelSeries.map { series ->
                UsageSeriesItem(
                    key = series.key,
                    label = series.label.ifBlank { series.key },
                    provider = modelProviderMap[series.key].orEmpty(),
                    costUsd = series.costUsd,
                    resolvedCostUsd = series.resolvedCostUsd?.takeIf { it.isFinite() },
                    costStatus = series.costStatus,
                    unpricedTurns = series.unpricedTurns,
                    tokens = series.tokens,
                    turns = series.turns,
                    dailyCostUsd = series.dailyCostUsd,
                    dailyResolvedCostUsd = series.dailyResolvedCostUsd,
                    dailyTokens = series.dailyTokens,
                )
            },
            allDays = report.days,
            dailyTotals = report.byDay
                .filter { it.key.isNotBlank() }
                .associate { it.key to mapUsageTotals(it.totals) },
            byAccount = report.byAccount?.map { bucket ->
                UsageAccountBucket(
                    key = bucket.key.ifBlank { "${bucket.provider}:${bucket.accountId}" },
                    hostId = bucket.hostId,
                    provider = bucket.provider,
                    accountId = bucket.accountId,
                    label = bucket.label.ifBlank { bucket.accountId },
                    accountSource = bucket.accountSource,
                    totals = mapUsageTotals(bucket.totals),
                )
            },
            dailyByAccount = report.dailyByAccount?.map { row ->
                UsageDailyAccountRow(
                    date = row.date,
                    hostId = row.hostId,
                    provider = row.provider,
                    accountId = row.accountId,
                    label = row.label.ifBlank { row.accountId },
                    accountSource = row.accountSource,
                    totals = mapUsageTotals(row.totals),
                )
            },
        )
    }

    private fun mapUsageTotals(dto: UsageTotalsDto): UsageTokenTotals = UsageTokenTotals(
        inputTokens = dto.inputTokens,
        outputTokens = dto.outputTokens,
        cacheReadTokens = dto.cacheReadTokens,
        cacheWriteTokens = dto.cacheWriteTokens,
        reasoningTokens = dto.reasoningTokens,
        totalTokens = dto.totalTokens,
        costUsd = dto.costUsd?.takeIf { it.isFinite() },
        resolvedCostUsd = dto.resolvedCostUsd?.takeIf { it.isFinite() },
        costStatus = dto.costStatus,
        unpricedTurns = dto.unpricedTurns,
        turns = dto.turns,
    )

    fun mapIncidents(dto: IncidentsOverviewDto): IncidentOverview =
        IncidentOverviewParser.parse(dto)

    fun parseInstantMs(raw: String?): Long? =
        raw?.trim()?.takeIf { it.isNotEmpty() }?.let { text ->
            runCatching { OffsetDateTime.parse(text).toInstant().toEpochMilli() }.getOrNull()
                ?: runCatching { Instant.parse(text).toEpochMilli() }.getOrNull()
        }

    fun parseWireTimestampMs(raw: JsonPrimitive?): Long? {
        if (raw == null || raw is JsonNull) return null
        val text = raw.contentOrNull?.trim()?.takeIf { it.isNotEmpty() } ?: return null
        text.toLongOrNull()?.takeIf { it > 0L }?.let { return normalizeEpochMs(it) }
        return parseInstantMs(text)
    }

    fun normalizeEpochMs(value: Long): Long = if (value in 1..99_999_999_999L) value * 1000L else value

    private fun formatClock(epochMs: Long, zone: ZoneId): String =
        DateTimeFormatter.ofPattern("HH:mm", Locale.KOREA).format(Instant.ofEpochMilli(epochMs).atZone(zone))

    private fun shortMonthDay(isoDate: String): String =
        runCatching { LocalDate.parse(isoDate).let { "${it.monthValue}월 ${it.dayOfMonth}" } }.getOrDefault(isoDate)

    private fun shortSlashDate(isoDate: String): String =
        runCatching { LocalDate.parse(isoDate).let { "${it.monthValue}/${it.dayOfMonth}" } }.getOrDefault(isoDate)

    private val automationJson = Json {
        ignoreUnknownKeys = true
        coerceInputValues = true
    }

    fun mapResumableSession(dto: ResumableSessionDto): ResumableSession = ResumableSession(
        id = dto.id,
        projectId = dto.projectId?.takeIf { it.isNotBlank() },
        title = dto.title.ifBlank { dto.projectId ?: dto.id },
        role = dto.role.orEmpty(),
        status = dto.status,
        provider = dto.provider?.takeIf { it.isNotBlank() },
        accountId = dto.accountId?.takeIf { it.isNotBlank() },
        updatedAt = dto.updatedAt?.contentOrNull?.takeIf { it.isNotBlank() },
        reason = dto.reason?.takeIf { it.isNotBlank() },
    )

    fun mapResumeRecovery(dto: ResumeRecoveryResponseDto, fallbackSessionId: String): ResumeRecoveryResult =
        ResumeRecoveryResult(
            ok = dto.ok,
            sessionId = dto.sessionId.ifBlank { fallbackSessionId },
            alreadyQueued = dto.alreadyQueued,
            turnId = dto.turnId?.takeIf { it.isNotBlank() },
        )

    fun mapMcpPreviewServer(dto: McpPreviewServerDto): McpPreviewServer = McpPreviewServer(
        id = dto.id,
        name = dto.name.ifBlank { dto.id },
        transport = dto.transport,
        status = McpPreviewStatus.fromWire(dto.status),
        scope = dto.scope,
    )

    fun mapBotIntegrations(dto: BotIntegrationsResponseDto): List<BotIntegrationSummary> {
        val combined = buildList {
            addAll(dto.integrations)
            addAll(dto.connectors)
            addAll(dto.mcpServers)
        }
        val seenIds = mutableSetOf<String>()
        return combined.mapNotNull { item ->
            val resolvedId = item.id.ifBlank { item.installId.orEmpty() }
            if (resolvedId.isBlank() || !seenIds.add(resolvedId)) return@mapNotNull null
            mapBotIntegrationItem(item, resolvedId)
        }
    }

    private fun mapBotIntegrationItem(item: BotIntegrationDto, resolvedId: String): BotIntegrationSummary {
        val displayName = firstNonBlank(item.titleKo, item.label, item.name, resolvedId)
        val rawKind = item.kind.ifBlank { item.source.orEmpty() }
        val isMcp = rawKind.equals("mcp", ignoreCase = true) ||
            item.source.equals("mcp", ignoreCase = true) ||
            !item.installId.isNullOrBlank() ||
            item.authKind.equals("header_or_key", ignoreCase = true)
        val rawState = when {
            item.state.isNotBlank() -> item.state
            item.enabled == true -> "connected"
            item.enabled == false -> "disconnected"
            else -> "disconnected"
        }
        val transportLabel = firstNonBlank(item.transport, item.transportMode, if (isMcp) "mcp" else "oauth")
        return BotIntegrationSummary(
            id = resolvedId,
            displayName = displayName,
            kind = rawKind.ifBlank { if (isMcp) "mcp" else "connector" },
            authKind = IntegrationAuthKind.fromWire(item.authKind),
            transportLabel = transportLabel,
            state = ExternalConnectorState.fromWire(rawState),
            isMcp = isMcp,
        )
    }

    fun mapAutomationsPayload(element: JsonElement?, filterBotId: String? = null): List<BotAutomationSummary> {
        val array = when (element) {
            is JsonArray -> element
            is JsonObject -> (element["automations"] as? JsonArray) ?: JsonArray(emptyList())
            else -> JsonArray(emptyList())
        }
        val normalizedBotId = filterBotId?.trim()?.takeIf { it.isNotEmpty() }
        return array.mapNotNull { entry ->
            val dto = runCatching { automationJson.decodeFromJsonElement<AutomationDto>(entry) }.getOrNull()
                ?: return@mapNotNull null
            if (dto.id.isBlank()) return@mapNotNull null
            val targetObj = dto.target as? JsonObject
            val actionObj = dto.action as? JsonObject
            val resolvedBotId = dto.botId?.takeIf { it.isNotBlank() }
                ?: targetObj?.get("botId")?.jsonPrimitive?.contentOrNull?.takeIf { it.isNotBlank() }
                ?: actionObj?.get("botId")?.jsonPrimitive?.contentOrNull?.takeIf { it.isNotBlank() }
            if (normalizedBotId != null && resolvedBotId != null && resolvedBotId != normalizedBotId) {
                return@mapNotNull null
            }
            val triggerObj = dto.trigger as? JsonObject
            val triggerSummary = listOfNotNull(
                triggerObj?.get("cron")?.jsonPrimitive?.contentOrNull?.takeIf { it.isNotBlank() },
                triggerObj?.get("kind")?.jsonPrimitive?.contentOrNull?.takeIf { it.isNotBlank() },
                triggerObj?.get("type")?.jsonPrimitive?.contentOrNull?.takeIf { it.isNotBlank() },
            ).firstOrNull().orEmpty()
            BotAutomationSummary(
                id = dto.id,
                name = dto.name.ifBlank { dto.id },
                description = dto.description?.takeIf { it.isNotBlank() },
                enabled = dto.enabled,
                source = dto.source,
                triggerSummary = triggerSummary,
                botId = resolvedBotId,
            )
        }
    }

    fun mapQaNodeSimulator(dto: QaNodeSimulatorDto): QaNodeSimulator = QaNodeSimulator(
        name = dto.name.ifBlank { dto.udidOrAvd },
        platform = dto.platform,
        udidOrAvd = dto.udidOrAvd,
        state = dto.state,
    )

    fun mapQaNode(dto: QaNodeDto): QaNode = QaNode(
        nodeId = dto.nodeId,
        label = dto.label.ifBlank { dto.nodeId },
        platforms = dto.platforms,
        online = dto.online,
        state = dto.state,
        simulators = dto.simulators.map(::mapQaNodeSimulator),
    )
}
