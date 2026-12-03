package com.agentflow.mobile.data.repository

import android.content.Context
import com.agentflow.mobile.core.model.AfActionRef
import com.agentflow.mobile.core.model.ApprovalOutcome
import com.agentflow.mobile.core.model.AfExitCode
import com.agentflow.mobile.core.model.DateTimeValidationResult
import com.agentflow.mobile.core.model.EvidenceDetail
import com.agentflow.mobile.core.model.EvidenceTarget
import com.agentflow.mobile.core.model.IncidentOverview
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.ProjectSessionDetail
import com.agentflow.mobile.core.model.ProjectSessionSummary
import com.agentflow.mobile.core.model.ResumableSession
import com.agentflow.mobile.core.model.ResumeRecoveryResult
import com.agentflow.mobile.core.model.RunDiffFile
import com.agentflow.mobile.core.model.RunDoneFacts
import com.agentflow.mobile.core.model.StrictDateTimeValidator
import com.agentflow.mobile.core.model.UnifiedPatchParser
import com.agentflow.mobile.core.model.UsageSnapshot
import com.agentflow.mobile.core.model.VisualEvidence
import com.agentflow.mobile.core.model.ChatModelOption
import com.agentflow.mobile.core.network.api.AgentFlowApiService
import com.agentflow.mobile.core.network.dto.AfActRequestDto
import com.agentflow.mobile.core.network.dto.DiffRequestDto
import com.agentflow.mobile.core.network.dto.EmptyJsonBodyDto
import com.agentflow.mobile.core.network.dto.SendMessageInputDto
import com.agentflow.mobile.core.network.dto.SendMessageRequestDto
import com.agentflow.mobile.core.network.dto.SendMessageResponseDto
import com.agentflow.mobile.data.mapper.DeskMappers
import com.agentflow.mobile.domain.repository.AfActionRepository
import com.agentflow.mobile.domain.repository.EvidenceRepository
import com.agentflow.mobile.domain.repository.HomeInstructionReceipt
import com.agentflow.mobile.domain.repository.HostConnectionRepository
import com.agentflow.mobile.domain.repository.HostNotConnectedException
import com.agentflow.mobile.domain.repository.IncidentRepository
import com.agentflow.mobile.domain.repository.NotificationReadStore
import com.agentflow.mobile.domain.repository.ProjectSessionRepository
import com.agentflow.mobile.domain.repository.QuickInstructionRepository
import com.agentflow.mobile.domain.repository.SessionRecoveryRepository
import com.agentflow.mobile.domain.repository.UnauthorizedSessionException
import com.agentflow.mobile.domain.repository.UsageRepository
import dagger.hilt.android.qualifiers.ApplicationContext
import java.time.LocalDate
import java.time.ZoneOffset
import javax.inject.Inject
import javax.inject.Singleton
import kotlin.coroutines.cancellation.CancellationException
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
            unavailable = "이 작업에 연결된 변경 기록이 없어 Diff를 읽을 수 없습니다."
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
            .flatMap { record ->
                record.artifacts
                    .filter { it.mimeType.startsWith("image/") }
                    .map { VisualEvidence(record.evidenceId, it.artifactId, it.kind, it.sha256, it.capturedAt) }
            }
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
        val fromIso = from.toString()
        val toIso = to.toString()
        val rangeValidation = StrictDateTimeValidator.validateDateRange(fromIso, toIso)
        if (rangeValidation is DateTimeValidationResult.Invalid) {
            throw IllegalArgumentException(rangeValidation.reasonKo)
        }
        val report = api.getUsageReport(fromIso, toIso)
        if (report.code() == 401) throw UnauthorizedSessionException()
        val body = report.body()
        if (!report.isSuccessful || body == null) {
            val err = parseApiError(report.errorBody()?.string())
            val invalidDate = mapInvalidDateTimeError(err?.code, err?.message)
            throw IllegalStateException(invalidDate ?: "사용량 조회 실패 (HTTP ${report.code()})")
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

    override suspend fun resolveSession(): Result<ProjectSessionSummary> = runSuspendCatching {
        hostRepository.requireHost()
        val response = api.getOrchestratorSession()
        if (response.code() == 401) throw UnauthorizedSessionException()
        val sessionDto = response.body()?.session
        if (!response.isSuccessful || sessionDto == null) {
            val err = parseApiError(response.errorBody()?.string())
            throw IllegalStateException(
                err?.message?.takeIf { it.isNotBlank() }
                    ?: "홈 대화를 불러오지 못했습니다 (HTTP ${response.code()})",
            )
        }
        DeskMappers.mapProjectSession(sessionDto)
    }

    override suspend fun loadSession(sessionId: String): Result<ProjectSessionDetail> = runSuspendCatching {
        fetchSessionDetailWithSnapshot(hostRepository, api, sessionId)
    }

    override suspend fun loadModels(sessionId: String): Result<List<ChatModelOption>> = runSuspendCatching {
        hostRepository.requireHost()
        api.getSessionChatModels(sessionId).chatModels()
    }

    override suspend fun send(
        sessionId: String?,
        text: String,
        selection: ChatModelOption?,
    ): Result<HomeInstructionReceipt> = runSuspendCatching {
        val body = dispatchSessionTurn(hostRepository, text, selection) { request ->
            api.sendOrchestratorMessage(request)
        }
        HomeInstructionReceipt(
            status = body.status,
            sessionId = body.sessionId?.takeIf { it.isNotBlank() } ?: sessionId,
        )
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

@Singleton
class SessionRecoveryRepositoryImpl @Inject constructor(
    private val hostRepository: HostConnectionRepository,
    private val api: AgentFlowApiService,
) : SessionRecoveryRepository {

    override suspend fun loadResumableSessions(): Result<List<ResumableSession>> = runCatching {
        hostRepository.requireHost()
        val response = api.getResumableSessions()
        if (response.code() == 401) throw UnauthorizedSessionException()
        if (response.code() == 404 || response.code() == 405) return@runCatching emptyList()
        val body = response.body()
        if (!response.isSuccessful || body == null) {
            val err = parseApiError(response.errorBody()?.string())
            throw IllegalStateException(
                mapInvalidDateTimeError(err?.code, err?.message)
                    ?: err?.message?.takeIf { it.isNotBlank() }
                    ?: "중단된 대화 목록을 불러오지 못했습니다 (HTTP ${response.code()})",
            )
        }
        body.sessions.filter { it.id.isNotBlank() }.map(DeskMappers::mapResumableSession)
    }

    override suspend fun resumeSession(sessionId: String): Result<ResumeRecoveryResult> = runCatching {
        val active = hostRepository.activeProfile.value ?: throw HostNotConnectedException()
        if (!MobileScope.isMobileOwner(active.scope)) {
            throw IllegalStateException("거부 — 보기만 권한에서는 대화를 재개할 수 없습니다 (mobile_readonly)")
        }
        val response = api.resumeSessionRecovery(sessionId, EmptyJsonBodyDto())
        if (response.code() == 401) throw UnauthorizedSessionException()
        val body = response.body()
        if (!response.isSuccessful || body == null) {
            val err = parseApiError(response.errorBody()?.string())
            val code = err?.code
            throw IllegalStateException(
                mapInvalidDateTimeError(code, err?.message)
                    ?: when (code) {
                        "mobile_scope_denied", "mobile_readonly", "mobile_forbidden" ->
                            "거부 — 보기만 권한에서는 대화를 재개할 수 없습니다 ($code)"
                        "session_not_found" -> "재개할 대화를 찾을 수 없습니다 ($code)"
                        "host_boot_hold" -> "재개 대기 중에는 대화를 다시 시작할 수 없습니다 ($code)"
                        else -> err?.message?.takeIf { it.isNotBlank() }
                            ?: "대화 복구를 시작하지 못했습니다 (HTTP ${response.code()})"
                    },
            )
        }
        DeskMappers.mapResumeRecovery(body, sessionId)
    }
}

@Singleton
class ProjectSessionRepositoryImpl @Inject constructor(
    private val hostRepository: HostConnectionRepository,
    private val api: AgentFlowApiService,
) : ProjectSessionRepository {

    override suspend fun loadSession(sessionId: String): Result<ProjectSessionDetail> = runSuspendCatching {
        fetchSessionDetailWithSnapshot(hostRepository, api, sessionId)
    }

    override suspend fun loadModels(sessionId: String) = runSuspendCatching {
        hostRepository.requireHost()
        api.getSessionChatModels(sessionId).chatModels()
    }

    override suspend fun sendMessage(
        sessionId: String,
        text: String,
        selection: ChatModelOption?,
    ): Result<String> = sendMessage(sessionId, text, selection, emptyList())

    override suspend fun sendMessage(
        sessionId: String,
        text: String,
        selection: ChatModelOption?,
        attachments: List<com.agentflow.mobile.core.model.ChatAttachmentDraft>,
    ): Result<String> = runSuspendCatching {
        dispatchSessionTurn(hostRepository, text, selection, attachments) { request ->
            api.sendSessionMessage(sessionId, request)
        }.status
    }

    override suspend fun interruptSession(sessionId: String): Result<String> = runSuspendCatching {
        val active = hostRepository.activeProfile.value ?: throw HostNotConnectedException()
        if (!MobileScope.isMobileOwner(active.scope)) {
            throw IllegalStateException("거부 — 보기만 권한에서는 실행을 중단할 수 없습니다")
        }
        val response = api.interruptSession(sessionId, EmptyJsonBodyDto())
        if (response.code() == 401) throw UnauthorizedSessionException()
        val body = response.body()
        if (!response.isSuccessful || body == null) {
            val err = parseApiError(response.errorBody()?.string())
            throw IllegalStateException(
                err?.message?.takeIf { it.isNotBlank() }
                    ?: "실행을 중단하지 못했습니다 (HTTP ${response.code()})",
            )
        }
        body.status
    }
}

private inline fun <T> runSuspendCatching(block: () -> T): Result<T> = try {
    Result.success(block())
} catch (e: CancellationException) {
    throw e
} catch (e: Throwable) {
    Result.failure(e)
}

private suspend fun fetchSessionDetailWithSnapshot(
    hostRepository: HostConnectionRepository,
    api: AgentFlowApiService,
    sessionId: String,
): ProjectSessionDetail {
    hostRepository.requireHost()
    val response = api.getSessionDetail(sessionId)
    if (response.code() == 401) throw UnauthorizedSessionException()
    val body = response.body()
    if (!response.isSuccessful || body == null) {
        val err = parseApiError(response.errorBody()?.string())
        throw IllegalStateException(
            err?.message?.takeIf { it.isNotBlank() }
                ?: "대화를 불러오지 못했습니다 (HTTP ${response.code()})",
        )
    }
    val detail = DeskMappers.mapSessionDetail(body, sessionId)
    val afRun = detail.session.afRun?.takeIf { it.isNotBlank() }
        ?: return detail.copy(hasResolvedCardState = detail.session.linkedCardState != null)
    val snapResponse = try {
        api.getSnapshot()
    } catch (e: CancellationException) {
        throw e
    } catch (_: Throwable) {
        null
    }
    val snapBody = snapResponse?.takeIf { it.isSuccessful }?.body()
        ?: return detail.copy(hasResolvedCardState = detail.session.linkedCardState != null)
    val resolvedCardState = DeskMappers.mapAfRunCardStates(snapBody.af)[afRun]
    return detail.copy(
        session = detail.session.copy(linkedCardState = resolvedCardState),
        hasResolvedCardState = true,
    )
}

private suspend fun dispatchSessionTurn(
    hostRepository: HostConnectionRepository,
    text: String,
    selection: ChatModelOption?,
    attachments: List<com.agentflow.mobile.core.model.ChatAttachmentDraft> = emptyList(),
    call: suspend (SendMessageRequestDto) -> retrofit2.Response<SendMessageResponseDto>,
): SendMessageResponseDto {
    val active = hostRepository.activeProfile.value ?: throw HostNotConnectedException()
    if (!MobileScope.isMobileOwner(active.scope)) {
        throw IllegalStateException("거부 — 보기만 권한에서는 메시지를 보낼 수 없습니다")
    }
    val trimmed = text.trim()
    require(trimmed.isNotEmpty() || attachments.isNotEmpty()) { "메시지를 입력하세요" }
    val uploadAttachments = attachments
        .takeIf { it.isNotEmpty() }
        ?.map {
            com.agentflow.mobile.core.network.dto.ChatAttachmentUploadDto(
                name = it.name,
                mimeType = it.mimeType,
                dataBase64 = it.dataBase64,
            )
        }
    val response = call(
        SendMessageRequestDto(
            SendMessageInputDto(trimmed, uploadAttachments),
            modelSelection = selection?.toSelectionDto(),
        ),
    )
    if (response.code() == 401) throw UnauthorizedSessionException()
    if (!response.isSuccessful) {
        val err = parseApiError(response.errorBody()?.string())
        if (response.code() == 403) {
            throw IllegalStateException(
                err?.message?.takeIf { it.isNotBlank() }
                    ?: "거부 — 읽기 전용 세션에서는 메시지를 보낼 수 없습니다 (HTTP 403)",
            )
        }
        throw IllegalStateException(
            err?.message?.takeIf { it.isNotBlank() }
                ?: "메시지를 보내지 못했습니다 (HTTP ${response.code()})",
        )
    }
    return response.body() ?: SendMessageResponseDto()
}
