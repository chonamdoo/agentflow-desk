package com.agentflow.mobile.data.repository

import android.content.Context
import com.agentflow.mobile.core.model.AfActionRef
import com.agentflow.mobile.core.model.ApprovalOutcome
import com.agentflow.mobile.core.model.AfExitCode
import com.agentflow.mobile.core.model.EvidenceDetail
import com.agentflow.mobile.core.model.EvidenceTarget
import com.agentflow.mobile.core.model.IncidentOverview
import com.agentflow.mobile.core.model.RunDiffFile
import com.agentflow.mobile.core.model.RunDoneFacts
import com.agentflow.mobile.core.model.UnifiedPatchParser
import com.agentflow.mobile.core.model.UsageSnapshot
import com.agentflow.mobile.core.model.VisualEvidence
import com.agentflow.mobile.core.network.api.AgentFlowApiService
import com.agentflow.mobile.core.network.dto.AfActRequestDto
import com.agentflow.mobile.core.network.dto.DiffRequestDto
import com.agentflow.mobile.core.network.dto.BotRunPromptRequestDto
import com.agentflow.mobile.core.network.dto.SendMessageInputDto
import com.agentflow.mobile.core.network.dto.SendMessageRequestDto
import com.agentflow.mobile.data.mapper.DeskMappers
import com.agentflow.mobile.domain.repository.AfActionRepository
import com.agentflow.mobile.domain.repository.EvidenceRepository
import com.agentflow.mobile.domain.repository.HostConnectionRepository
import com.agentflow.mobile.domain.repository.HostNotConnectedException
import com.agentflow.mobile.domain.repository.IncidentRepository
import com.agentflow.mobile.domain.repository.NotificationReadStore
import com.agentflow.mobile.domain.repository.BotPromptRepository
import com.agentflow.mobile.domain.repository.QuickInstructionRepository
import com.agentflow.mobile.domain.repository.UsageRepository
import dagger.hilt.android.qualifiers.ApplicationContext
import java.time.LocalDate
import java.time.ZoneOffset
import javax.inject.Inject
import javax.inject.Singleton
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow

private fun HostConnectionRepository.requireHost() {
    if (activeProfile.value == null) throw HostNotConnectedException()
}

@Singleton
class EvidenceRepositoryImpl @Inject constructor(
    private val hostRepository: HostConnectionRepository,
    private val api: AgentFlowApiService,
) : EvidenceRepository {

    override suspend fun loadEvidence(target: EvidenceTarget): Result<EvidenceDetail> = runCatching {
        hostRepository.requireHost()
        var files: List<RunDiffFile> = emptyList()
        var unavailable: String? = null
        if (target.sessionId == null) {
            unavailable = "이 run에 연결된 세션이 없어 Diff를 읽을 수 없습니다."
        } else {
            val response = api.getSessionDiff(target.sessionId!!, DiffRequestDto("session"))
            val body = response.body()
            if (response.isSuccessful && body != null) {
                files = body.files.map { UnifiedPatchParser.parse(it.path, it.patch, it.additions, it.deletions) }
            } else {
                unavailable = "Diff를 불러오지 못했습니다 (HTTP ${response.code()})."
            }
        }
        val progress = runCatching { api.getHarnessProgress(target.runId) }.getOrNull()?.body()
        val runDone = progress?.let {
            RunDoneFacts(
                afRunId = it.managedRun.runId.ifBlank { target.runId },
                verified = it.managedRun.runDoneVerified,
                headCommitSha = target.headSha,
                cardState = it.managedRun.cardState,
            )
        }
        val visual = runCatching { api.getQaEvidence(target.runId) }.getOrNull()?.body()?.records.orEmpty()
            .flatMap { it.artifacts }
            .filter { it.mimeType.startsWith("image/") }
            .map { VisualEvidence(it.artifactId, it.kind, it.sha256, it.capturedAt) }
        EvidenceDetail(target, files, unavailable, visual, runDone)
    }
}

@Singleton
class AfActionRepositoryImpl @Inject constructor(
    private val hostRepository: HostConnectionRepository,
    private val api: AgentFlowApiService,
) : AfActionRepository {

    override suspend fun act(target: EvidenceTarget, action: AfActionRef): Result<ApprovalOutcome> = runCatching {
        hostRepository.requireHost()
        val response = api.actOnRun(AfActRequestDto(target.projectId, target.runId, action.op, action.index))
        val body = response.body()
        when {
            response.isSuccessful && body != null -> DeskMappers.mapAfExit(target.runId, body.code, body.timedOut)
            response.code() == 403 -> ApprovalOutcome(
                target.runId, false, AfExitCode.REFUSED, false,
                "거부 — 이 세션 권한으로는 실행할 수 없습니다 (HTTP 403)",
            )
            else -> ApprovalOutcome(
                target.runId, false, AfExitCode.IO_OR_CORRUPT, false,
                "전송 오류 (HTTP ${response.code()})",
            )
        }
    }
}

@Singleton
class UsageRepositoryImpl @Inject constructor(
    private val hostRepository: HostConnectionRepository,
    private val api: AgentFlowApiService,
) : UsageRepository {

    override suspend fun load(): Result<UsageSnapshot> = runCatching {
        hostRepository.requireHost()
        val to = LocalDate.now(ZoneOffset.UTC)
        val from = to.minusDays(29)
        val report = api.getUsageReport(from.toString(), to.toString())
        val body = report.body()
        if (!report.isSuccessful || body == null) {
            throw IllegalStateException("사용량 조회 실패 (HTTP ${report.code()})")
        }
        val limits = runCatching { api.getUsageLimits() }.getOrNull()?.body()
        val budgets = runCatching { api.getUsageBudgets() }.getOrNull()?.body()
        DeskMappers.mapUsage(body, limits, budgets)
    }
}

@Singleton
class IncidentRepositoryImpl @Inject constructor(
    private val hostRepository: HostConnectionRepository,
    private val api: AgentFlowApiService,
) : IncidentRepository {

    override suspend fun load(): Result<IncidentOverview> = runCatching {
        hostRepository.requireHost()
        val response = api.getIncidents()
        val body = response.body()
        if (!response.isSuccessful || body == null) {
            throw IllegalStateException("장애 초안 조회 실패 (HTTP ${response.code()})")
        }
        DeskMappers.mapIncidents(body)
    }
}

@Singleton
class QuickInstructionRepositoryImpl @Inject constructor(
    private val hostRepository: HostConnectionRepository,
    private val api: AgentFlowApiService,
) : QuickInstructionRepository {

    override suspend fun send(sessionId: String, text: String): Result<String> = runCatching {
        hostRepository.requireHost()
        val response = api.sendSessionMessage(sessionId, SendMessageRequestDto(SendMessageInputDto(text.trim())))
        if (!response.isSuccessful) {
            if (response.code() == 403) throw IllegalStateException("거부 — 읽기 전용 세션은 지시를 보낼 수 없습니다 (HTTP 403)")
            throw IllegalStateException("지시 전송 실패 (HTTP ${response.code()})")
        }
        response.body()?.status ?: "sent"
    }
}

@Singleton
class BotPromptRepositoryImpl @Inject constructor(
    private val hostRepository: HostConnectionRepository,
    private val api: AgentFlowApiService,
) : BotPromptRepository {

    override suspend fun sendBotPrompt(botId: String, prompt: String): Result<String?> = runCatching {
        hostRepository.requireHost()
        val response = api.sendBotPrompt(botId, BotRunPromptRequestDto(prompt.trim()))
        if (!response.isSuccessful) {
            if (response.code() == 403) throw IllegalStateException("거부 — 이 권한으로는 봇에 지시를 보낼 수 없습니다 (HTTP 403)")
            throw IllegalStateException("봇에 보내지 못했습니다 (HTTP ${response.code()})")
        }
        response.body()?.runId
    }
}

@Singleton
class SharedPrefsNotificationReadStore @Inject constructor(
    @ApplicationContext context: Context,
) : NotificationReadStore {
    private val prefs = context.getSharedPreferences("agentflow_notification_cursor", Context.MODE_PRIVATE)
    private val state = MutableStateFlow(prefs.getLong(KEY, 0L))
    override val lastReadEpochMs: StateFlow<Long> = state.asStateFlow()

    override fun markAllRead(nowEpochMs: Long) {
        prefs.edit().putLong(KEY, nowEpochMs).apply()
        state.value = nowEpochMs
    }

    private companion object {
        const val KEY = "last_read_epoch_ms"
    }
}
