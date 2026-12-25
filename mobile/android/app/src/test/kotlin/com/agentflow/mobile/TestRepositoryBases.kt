package com.agentflow.mobile

import com.agentflow.mobile.core.model.BotDetailSummary
import com.agentflow.mobile.core.model.BotRoutineSummary
import com.agentflow.mobile.core.model.BotSummary
import com.agentflow.mobile.core.model.BotTemplateCategory
import com.agentflow.mobile.core.model.BotTemplateSummary
import com.agentflow.mobile.core.model.ChatAttachmentDraft
import com.agentflow.mobile.core.model.ChatModelOption
import com.agentflow.mobile.core.model.ConfirmHomeProjectRequestInput
import com.agentflow.mobile.core.model.ConnectorHealthSummary
import com.agentflow.mobile.core.model.DeskRealtimeEvent
import com.agentflow.mobile.core.model.HomeProjectRequestInput
import com.agentflow.mobile.core.model.HomeProjectRequestResult
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.McpInstallSummary
import com.agentflow.mobile.core.model.ParsedScheduleDraft
import com.agentflow.mobile.core.model.QuoteRef
import com.agentflow.mobile.core.model.RoutineWriteSpec
import com.agentflow.mobile.core.model.ScheduleCalendarSnapshot
import com.agentflow.mobile.core.model.SubagentStopResult
import com.agentflow.mobile.core.model.WorkflowRunSummary
import com.agentflow.mobile.domain.repository.AnswerTone
import com.agentflow.mobile.domain.repository.BotBrowserRepository
import com.agentflow.mobile.domain.repository.BotChatRepository
import com.agentflow.mobile.domain.repository.BotOperationsRepository
import com.agentflow.mobile.domain.repository.CompactionChange
import com.agentflow.mobile.domain.repository.CompactionPolicy
import com.agentflow.mobile.domain.repository.DeskRealtimeRepository
import com.agentflow.mobile.domain.repository.ProjectSessionRepository
import com.agentflow.mobile.domain.repository.NewChatAccount
import com.agentflow.mobile.domain.repository.QuickInstructionRepository
import com.agentflow.mobile.domain.repository.Workspace
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.emptyFlow

internal interface TestBotChatRepository : BotChatRepository {
    override suspend fun stopConversation(botId: String, conversationId: String): Result<Unit> =
        error("Unexpected stopConversation($botId, $conversationId)")

    override suspend fun toggleBotMcpInstall(
        installId: String,
        botId: String,
        enabled: Boolean,
    ): Result<McpInstallSummary> =
        error("Unexpected toggleBotMcpInstall($installId, $botId, $enabled)")
}

internal interface TestQuickInstructionRepository : QuickInstructionRepository {
    override suspend fun startProjectChat(
        projectId: String,
        text: String,
        attachments: List<ChatAttachmentDraft>,
        account: NewChatAccount?,
        onCreated: () -> Unit,
    ): Result<String> =
        error("Unexpected startProjectChat($projectId)")

    override suspend fun sendHomeProjectRequest(
        input: HomeProjectRequestInput,
    ): Result<HomeProjectRequestResult> =
        error("Unexpected sendHomeProjectRequest($input)")

    override suspend fun confirmHomeProjectRequest(
        bindingId: String,
        input: ConfirmHomeProjectRequestInput,
    ): Result<HomeProjectRequestResult> =
        error("Unexpected confirmHomeProjectRequest($bindingId, $input)")
}

internal interface TestWorkspace : Workspace {
    override suspend fun answerTone(host: HostProfile): Result<AnswerTone?> = Result.success(null)

    override suspend fun changeAnswerTone(host: HostProfile, tone: AnswerTone): Result<AnswerTone> =
        error("Unexpected changeAnswerTone($tone)")

    override suspend fun limitRetry(host: HostProfile): Result<Boolean?> = Result.success(null)

    override suspend fun changeLimitRetry(host: HostProfile, enabled: Boolean): Result<Boolean> =
        error("Unexpected changeLimitRetry($enabled)")

    override suspend fun compaction(host: HostProfile): Result<CompactionPolicy> =
        Result.success(CompactionPolicy(null, null))

    override suspend fun changeCompaction(host: HostProfile, change: CompactionChange): Result<CompactionPolicy> =
        error("Unexpected changeCompaction($change)")
}

internal interface TestProjectSessionRepository : ProjectSessionRepository {
    override suspend fun sendMessage(
        sessionId: String,
        text: String,
        selection: ChatModelOption?,
        attachments: List<ChatAttachmentDraft>,
        quoteRefs: List<QuoteRef>,
        excludeMemoryIds: List<String>,
        clientMessageId: String?,
    ): Result<String> {
        if (quoteRefs.isNotEmpty() || excludeMemoryIds.isNotEmpty()) {
            error("Unexpected recall sendMessage($sessionId)")
        }
        return sendMessage(sessionId, text, selection, attachments)
    }

    override suspend fun interruptSession(sessionId: String): Result<String> =
        error("Unexpected interruptSession($sessionId)")

    override suspend fun stopSubagent(
        sessionId: String,
        itemId: String,
        controlId: String,
    ): Result<SubagentStopResult> =
        error("Unexpected stopSubagent($sessionId, $itemId, $controlId)")
}

internal interface TestBotOperationsRepository : BotOperationsRepository {
    override suspend fun deleteBot(botId: String): Result<Unit> =
        error("Unexpected deleteBot($botId)")

    override suspend fun loadScheduleCalendar(tzOffsetMinutes: Int): Result<ScheduleCalendarSnapshot> =
        error("Unexpected loadScheduleCalendar($tzOffsetMinutes)")

    override suspend fun parseNaturalLanguageSchedule(
        text: String,
        tzOffsetMinutes: Int,
    ): Result<ParsedScheduleDraft> =
        error("Unexpected parseNaturalLanguageSchedule($text)")

    override suspend fun createRoutine(
        botId: String,
        spec: RoutineWriteSpec,
    ): Result<BotRoutineSummary> =
        error("Unexpected createRoutine($botId)")

    override suspend fun updateRoutine(
        botId: String,
        routineId: String,
        spec: RoutineWriteSpec,
    ): Result<BotRoutineSummary> =
        error("Unexpected updateRoutine($botId, $routineId)")

    override suspend fun deleteRoutine(botId: String, routineId: String): Result<Unit> =
        error("Unexpected deleteRoutine($botId, $routineId)")

    override suspend fun runRoutineNow(botId: String, routineId: String): Result<String> =
        error("Unexpected runRoutineNow($botId, $routineId)")

    override suspend fun setBotExecutionMode(
        botId: String,
        executionMode: String,
    ): Result<BotSummary> =
        error("Unexpected setBotExecutionMode($botId, $executionMode)")
}

internal object UnusedBotBrowserRepository : BotBrowserRepository {
    override suspend fun loadScreenshot(botId: String, artifactId: String): Result<ByteArray> =
        error("Unexpected loadScreenshot($botId, $artifactId)")

    override suspend fun resolveWall(botId: String, action: String, runId: String?): Result<Unit> =
        error("Unexpected resolveWall($botId, $action, $runId)")
}

internal object UnusedBotOperationsRepository : TestBotOperationsRepository {
    override suspend fun loadBotDetail(botId: String): Result<BotDetailSummary> =
        Result.failure(UnsupportedOperationException("loadBotDetail not configured in test"))

    override suspend fun toggleBotPaused(botId: String, paused: Boolean): Result<BotSummary> =
        error("Unexpected toggleBotPaused($botId, $paused)")

    override suspend fun toggleRoutinePaused(
        botId: String,
        routineId: String,
        paused: Boolean,
    ): Result<BotRoutineSummary> =
        error("Unexpected toggleRoutinePaused($botId, $routineId, $paused)")

    override suspend fun completeWorkflowHandoff(
        runId: String,
        handoffId: String,
        approved: Boolean,
        reason: String?,
    ): Result<WorkflowRunSummary> =
        error("Unexpected completeWorkflowHandoff($runId, $handoffId)")

    override suspend fun loadTemplates(): Result<Pair<List<BotTemplateCategory>, List<BotTemplateSummary>>> =
        error("Unexpected loadTemplates")

    override suspend fun loadConnectors(): Result<List<ConnectorHealthSummary>> =
        error("Unexpected loadConnectors")
}

internal object UnusedDeskRealtimeRepository : DeskRealtimeRepository {
    override fun observeEvents(): Flow<DeskRealtimeEvent> = emptyFlow()
}
