package com.agentflow.mobile.data.repository

import com.agentflow.mobile.core.model.BotChecklistSnapshot
import com.agentflow.mobile.core.model.BotDashboardConfirmReceipt
import com.agentflow.mobile.core.model.BotDashboardDecisionDraft
import com.agentflow.mobile.core.model.BotDashboardDecisionItem
import com.agentflow.mobile.core.model.BotDashboardMetric
import com.agentflow.mobile.core.model.BotDashboardMetricDraft
import com.agentflow.mobile.core.model.BotDashboardMilestoneDraft
import com.agentflow.mobile.core.model.BotDashboardSnapshot
import com.agentflow.mobile.core.model.BotMemoryDraft
import com.agentflow.mobile.core.model.BotMemoryForgetReceipt
import com.agentflow.mobile.core.model.BotMemoryNote
import com.agentflow.mobile.core.model.BotMemoryReceipt
import com.agentflow.mobile.core.model.BotPageBundle
import com.agentflow.mobile.core.model.BotPageSummary
import com.agentflow.mobile.core.model.BotToneSnapshot
import com.agentflow.mobile.core.model.EmptyProjectOutcome
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.ParityPermissionPolicy
import com.agentflow.mobile.core.model.PlanApprovalGuard
import com.agentflow.mobile.core.model.ProjectAddReceipt
import com.agentflow.mobile.core.model.ProjectMode
import com.agentflow.mobile.core.model.ReviewFloorOutcome
import com.agentflow.mobile.core.model.ReviewFloorValue
import com.agentflow.mobile.core.model.SessionCompactReceipt
import com.agentflow.mobile.core.model.SessionQueuedMessage
import com.agentflow.mobile.core.model.SessionToolApproval
import com.agentflow.mobile.core.model.knownServerErrorMessageKo
import com.agentflow.mobile.core.model.serverErrorMessageKo
import com.agentflow.mobile.core.network.api.BotParityApi
import com.agentflow.mobile.core.network.dto.ChecklistPatchRequestDto
import com.agentflow.mobile.core.network.dto.DashboardConfirmRequestDto
import com.agentflow.mobile.core.network.dto.DashboardDecisionInputDto
import com.agentflow.mobile.core.network.dto.DashboardDecisionsRequestDto
import com.agentflow.mobile.core.network.dto.DashboardEvidenceInputDto
import com.agentflow.mobile.core.network.dto.DashboardMilestoneInputDto
import com.agentflow.mobile.core.network.dto.DashboardPreviewRequestDto
import com.agentflow.mobile.core.network.dto.EmptyJsonBodyDto
import com.agentflow.mobile.core.network.dto.EmptyProjectRequestDto
import com.agentflow.mobile.core.network.dto.MemoryApproveRequestDto
import com.agentflow.mobile.core.network.dto.MemoryCreateRequestDto
import com.agentflow.mobile.core.network.dto.MemoryUpdateRequestDto
import com.agentflow.mobile.core.network.dto.ProjectAddRequestDto
import com.agentflow.mobile.core.network.dto.ProjectDto
import com.agentflow.mobile.core.network.dto.ReviewFloorRequestDto
import com.agentflow.mobile.core.network.dto.SendMessageInputDto
import com.agentflow.mobile.core.network.dto.SendMessageRequestDto
import com.agentflow.mobile.core.network.dto.SessionQuestionAnswerDto
import com.agentflow.mobile.core.network.dto.SessionQuestionResponseRequestDto
import com.agentflow.mobile.core.network.dto.SideChatRequestDto
import com.agentflow.mobile.core.network.dto.ToolDecisionRequestDto
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.core.network.interceptor.HostBinding
import com.agentflow.mobile.data.mapper.AndroidParityMappers
import com.agentflow.mobile.data.mapper.DeskMappers
import com.agentflow.mobile.data.mapper.ReviewConfigMapper
import com.agentflow.mobile.domain.repository.AfParityRepository
import com.agentflow.mobile.domain.repository.BotParityRepository
import com.agentflow.mobile.domain.repository.HostConnectionRepository
import com.agentflow.mobile.domain.repository.ParityFailureException
import com.agentflow.mobile.domain.repository.SessionExpiry
import com.agentflow.mobile.domain.repository.SessionParityRepository
import com.agentflow.mobile.domain.repository.UnauthorizedSessionException
import java.io.IOException
import javax.inject.Inject
import javax.inject.Singleton
import kotlin.coroutines.cancellation.CancellationException
import kotlinx.serialization.SerializationException
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.put
import kotlinx.serialization.json.putJsonArray
import retrofit2.Response

internal class ParityRequestGuard(
    private val profiles: HostConnectionRepository,
    private val registry: ActiveHostRegistry,
    private val sessionExpiry: SessionExpiry,
    private val json: Json,
) {
    suspend fun <T> execute(
        host: HostProfile,
        write: Boolean = false,
        call: suspend (HostBinding) -> T,
    ): Result<T> {
        val endpoint = registry.snapshot()
        if (endpoint == null || endpoint.baseUrl != host.baseUrl || profiles.activeProfile.value != host) {
            return Result.failure(ParityFailureException("host_changed", "연결을 확인하고 다시 시도하세요."))
        }
        if (sessionExpiry.isExpired(host)) {
            return Result.failure(UnauthorizedSessionException())
        }
        if (!ParityPermissionPolicy.canRead(host.scope)) {
            return Result.failure(
                ParityFailureException("forbidden", "이 기기 권한으로는 접근할 수 없습니다.", httpStatus = 403),
            )
        }
        if (write && !ParityPermissionPolicy.isWritable(host.scope)) {
            return Result.failure(
                ParityFailureException(
                    "readonly_forbidden",
                    "보기만 권한에서는 변경할 수 없습니다.",
                    httpStatus = 403,
                ),
            )
        }
        return try {
            val result = call(endpoint.binding)
            if (registry.snapshot() !== endpoint || profiles.activeProfile.value != host) {
                throw ParityFailureException("host_changed", "연결된 기기가 바뀌었습니다.")
            }
            Result.success(result)
        } catch (error: CancellationException) {
            throw error
        } catch (error: UnauthorizedSessionException) {
            if (registry.snapshot() === endpoint && profiles.activeProfile.value == host) {
                sessionExpiry.expire(host)
            }
            Result.failure(error)
        } catch (error: ParityFailureException) {
            Result.failure(error)
        } catch (_: SerializationException) {
            Result.failure(
                ParityFailureException("invalid_response", "서버 응답 형식을 확인할 수 없습니다. 다시 불러오세요."),
            )
        } catch (_: IOException) {
            Result.failure(
                ParityFailureException("network_error", "연결이 끊겼습니다. 다시 불러오세요."),
            )
        }
    }

    fun <T> unwrap(response: Response<T>, fallbackMessage: String): T {
        if (response.isSuccessful) {
            return response.body() ?: throw ParityFailureException(
                "empty_response",
                "서버에서 결과를 받지 못했습니다.",
                httpStatus = response.code(),
            )
        }
        if (response.code() == 401) throw UnauthorizedSessionException()
        throw parseError(response.code(), response.errorBody()?.string(), fallbackMessage)
    }

    fun parseError(httpStatus: Int, rawBody: String?, fallbackMessage: String): ParityFailureException {
        val parsed = rawBody?.let {
            runCatching { json.parseToJsonElement(it) as? JsonObject }.getOrNull()
        }
        val errObj = parsed?.get("error") as? JsonObject
        val code = (errObj?.get("code") as? JsonPrimitive)?.contentOrNull?.trim()?.takeIf { it.isNotEmpty() }
            ?: (parsed?.get("code") as? JsonPrimitive)?.contentOrNull?.trim()?.takeIf { it.isNotEmpty() }
            ?: "http_$httpStatus"
        val serverMessage = (errObj?.get("message") as? JsonPrimitive)?.contentOrNull?.trim()?.takeIf { it.isNotEmpty() }
            ?: (parsed?.get("message") as? JsonPrimitive)?.contentOrNull
        val message = serverErrorMessageKo(code, serverMessage) ?: "$fallbackMessage (HTTP $httpStatus)"
        val isCapabilityUnavailable = (httpStatus == 501 || httpStatus == 503) && code == "capability_unavailable"
        return ParityFailureException(
            code = code,
            message = message,
            httpStatus = httpStatus,
            isConflict = httpStatus == 409,
            isGone = httpStatus == 410,
            isCapabilityUnavailable = isCapabilityUnavailable,
        )
    }
}

private const val HTTP_DATE_PRECISION_MS = 1_000L

private fun serverLifetimeMs(expiresAt: Long?, response: Response<*>): Long? {
    val endsAt = expiresAt ?: return null
    val servedAt = response.headers().getDate("Date")?.time ?: return null
    return endsAt - servedAt - HTTP_DATE_PRECISION_MS
}

internal fun requireCleanId(raw: String, label: String): String {
    val clean = raw.trim()
    if (clean.isEmpty() || clean == "." || clean == ".." || clean.contains('/') || clean.contains('\\')) {
        throw ParityFailureException("invalid_id", "올바르지 않은 $label 식별자입니다.")
    }
    return clean
}

@Singleton
class BotParityRepositoryImpl @Inject constructor(
    profiles: HostConnectionRepository,
    registry: ActiveHostRegistry,
    private val api: BotParityApi,
    sessionExpiry: SessionExpiry,
    json: Json,
) : BotParityRepository {
    private val guard = ParityRequestGuard(profiles, registry, sessionExpiry, json)

    override suspend fun loadTone(host: HostProfile, botId: String): Result<BotToneSnapshot> =
        guard.execute(host) { binding ->
            val cleanBot = requireCleanId(botId, "봇")
            val body = guard.unwrap(api.tone(binding, cleanBot), "말투 정보를 불러오지 못했습니다")
            AndroidParityMappers.mapTone(body, cleanBot)
        }

    override suspend fun updateTone(
        host: HostProfile,
        botId: String,
        fileName: String,
        content: String,
    ): Result<BotToneSnapshot> = guard.execute(host, write = true) { binding ->
        val cleanBot = requireCleanId(botId, "봇")
        val payload = buildJsonObject {
            put("fileName", JsonPrimitive(fileName.trim()))
            put("content", JsonPrimitive(content))
        }
        val response = api.putTone(binding, cleanBot, payload)
        if (!response.isSuccessful) {
            if (response.code() == 401) throw UnauthorizedSessionException()
            throw guard.parseError(response.code(), response.errorBody()?.string(), "말투 파일을 저장하지 못했습니다")
        }
        throw ParityFailureException("owner_approval_required", "모바일에서는 말투 파일 변경 응답을 확정할 수 없습니다.")
    }

    override suspend fun deleteTone(host: HostProfile, botId: String): Result<Unit> =
        guard.execute(host, write = true) { binding ->
            val cleanBot = requireCleanId(botId, "봇")
            val response = api.deleteTone(binding, cleanBot)
            if (!response.isSuccessful) {
                if (response.code() == 401) throw UnauthorizedSessionException()
                throw guard.parseError(response.code(), response.errorBody()?.string(), "말투 파일을 삭제하지 못했습니다")
            }
            throw ParityFailureException("owner_approval_required", "모바일에서는 말투 파일 삭제 응답을 확정할 수 없습니다.")
        }

    override suspend fun loadPages(host: HostProfile, botId: String): Result<List<BotPageSummary>> =
        guard.execute(host) { binding ->
            val cleanBot = requireCleanId(botId, "봇")
            val body = guard.unwrap(api.pages(binding, cleanBot), "봇 자료 목록을 불러오지 못했습니다")
            AndroidParityMappers.mapPages(body, cleanBot)
        }

    override suspend fun loadPageBundle(
        host: HostProfile,
        botId: String,
        pageId: String,
    ): Result<BotPageBundle> = guard.execute(host) { binding ->
        val cleanBot = requireCleanId(botId, "봇")
        val cleanPage = requireCleanId(pageId, "페이지")
        val response = api.bundle(binding, cleanBot, cleanPage)
        val body = guard.unwrap(response, "봇 자료를 불러오지 못했습니다")
        val bundle = AndroidParityMappers.mapPageBundle(body, cleanBot, cleanPage)
        bundle.copy(serverLifetimeMs = serverLifetimeMs(bundle.page.expiresAt, response))
    }

    override suspend fun revokePage(
        host: HostProfile,
        botId: String,
        pageId: String,
    ): Result<BotPageSummary> = guard.execute(host, write = true) { binding ->
        val cleanBot = requireCleanId(botId, "봇")
        val cleanPage = requireCleanId(pageId, "페이지")
        val body = guard.unwrap(
            api.revokePage(binding, cleanBot, cleanPage, EmptyJsonBodyDto()),
            "봇 자료를 철회하지 못했습니다",
        )
        if (body.ok != true || body.revoked != true) {
            throw ParityFailureException("page_revoke_unconfirmed", "자료 철회 결과를 확인할 수 없습니다.")
        }
        val pageDto = body.page ?: throw ParityFailureException("page_revoke_unconfirmed", "철회된 페이지 정보가 없습니다.")
        AndroidParityMappers.mapPage(pageDto, cleanBot)
    }

    private suspend fun requireChecklistCapability(binding: HostBinding) {
        val snapshot = guard.unwrap(api.snapshot(binding), "서버 기능을 확인하지 못했습니다")
        val caps = snapshot.capabilities
        val state = caps?.items?.get(ParityPermissionPolicy.CAPABILITY_RESULT_CHECKLISTS)?.state
        if (!ParityPermissionPolicy.isChecklistAvailable(caps?.schema, state)) {
            throw ParityFailureException(
                code = "capability_unavailable",
                message = "이 서버에서는 결과 체크리스트 기능을 사용할 수 없습니다.",
                httpStatus = 501,
                isCapabilityUnavailable = true,
            )
        }
    }

    override suspend fun loadChecklist(
        host: HostProfile,
        botId: String,
        blockId: String,
    ): Result<BotChecklistSnapshot> = guard.execute(host) { binding ->
        val cleanBot = requireCleanId(botId, "봇")
        val cleanBlock = blockId.trim()
        if (!ParityPermissionPolicy.isValidChecklistId(cleanBlock)) {
            throw ParityFailureException("invalid_checklist_input", "올바르지 않은 체크리스트 블록 ID입니다.")
        }
        requireChecklistCapability(binding)
        val body = guard.unwrap(api.checklist(binding, cleanBot, cleanBlock), "체크리스트를 불러오지 못했습니다")
        AndroidParityMappers.mapChecklist(body, cleanBot, cleanBlock)
    }

    override suspend fun setChecklistItem(
        host: HostProfile,
        botId: String,
        blockId: String,
        itemId: String,
        checked: Boolean,
        conversationId: String?,
    ): Result<BotChecklistSnapshot> = guard.execute(host, write = true) { binding ->
        val cleanBot = requireCleanId(botId, "봇")
        val cleanBlock = blockId.trim()
        val cleanItem = itemId.trim()
        if (!ParityPermissionPolicy.isValidChecklistId(cleanBlock) ||
            !ParityPermissionPolicy.isValidChecklistId(cleanItem)
        ) {
            throw ParityFailureException("invalid_checklist_input", "올바르지 않은 체크리스트 식별자입니다.")
        }
        requireChecklistCapability(binding)
        val body = guard.unwrap(
            api.setChecked(
                binding,
                cleanBot,
                cleanBlock,
                cleanItem,
                ChecklistPatchRequestDto(
                    checked = checked,
                    conversationId = conversationId?.trim()?.takeIf { it.isNotEmpty() },
                ),
            ),
            "체크리스트 항목을 저장하지 못했습니다",
        )
        AndroidParityMappers.mapChecklist(body, cleanBot, cleanBlock)
    }

    override suspend fun loadDashboard(host: HostProfile, botId: String): Result<BotDashboardSnapshot> =
        guard.execute(host) { binding ->
            val cleanBot = requireCleanId(botId, "봇")
            val body = guard.unwrap(api.dashboard(binding, cleanBot), "대시보드를 불러오지 못했습니다")
            AndroidParityMappers.mapDashboard(body, cleanBot)
        }

    override suspend fun previewDashboard(
        host: HostProfile,
        botId: String,
        goal: String,
        milestones: List<BotDashboardMilestoneDraft>,
        widgets: List<String>?,
        staleAfterSec: Long?,
    ): Result<BotDashboardSnapshot> = guard.execute(host, write = true) { binding ->
        val cleanBot = requireCleanId(botId, "봇")
        if (milestones.any { it.status.trim().equals("completed", ignoreCase = true) }) {
            throw ParityFailureException(
                "invalid_milestone_status",
                "미리보기에서는 단계 상태를 completed로 보낼 수 없습니다.",
            )
        }
        val previewReceipt = AndroidParityMappers.mapDashboardPreviewReceipt(
            guard.unwrap(
                api.previewDashboard(
                    binding,
                    cleanBot,
                    DashboardPreviewRequestDto(
                        goal = goal.trim(),
                        milestones = milestones.map {
                            DashboardMilestoneInputDto(
                                milestoneId = it.milestoneId.trim(),
                                title = it.title.trim(),
                                status = it.status.trim(),
                                evidenceLinks = it.evidenceLinks
                                    .map { link -> DashboardEvidenceInputDto(link.kind, link.targetId, link.label) }
                                    .takeIf { links -> links.isNotEmpty() },
                            )
                        },
                        widgets = widgets,
                        staleAfterSec = staleAfterSec,
                    ),
                ),
                "대시보드 미리보기를 만들지 못했습니다",
            ),
            cleanBot,
        )
        val refreshed = AndroidParityMappers.mapDashboard(
            guard.unwrap(api.dashboard(binding, cleanBot), "미리보기 후 대시보드를 불러오지 못했습니다"),
            cleanBot,
        )
        when (refreshed) {
            is BotDashboardSnapshot.Active -> refreshed.copy(preview = refreshed.preview ?: previewReceipt.preview)
            is BotDashboardSnapshot.Deleted -> refreshed
        }
    }

    override suspend fun confirmDashboard(
        host: HostProfile,
        botId: String,
        previewSha256: String,
        requestId: String?,
        milestones: List<BotDashboardMilestoneDraft>?,
    ): Result<BotDashboardConfirmReceipt> = guard.execute(host, write = true) { binding ->
        val cleanBot = requireCleanId(botId, "봇")
        val cleanSha = previewSha256.trim()
        if (cleanSha.isEmpty()) {
            throw ParityFailureException("missing_preview_sha256", "미리보기 확인 해시가 없습니다.")
        }
        val body = guard.unwrap(
            api.confirmDashboard(
                binding,
                cleanBot,
                DashboardConfirmRequestDto(
                    confirm = true,
                    previewSha256 = cleanSha,
                    requestId = requestId?.trim()?.takeIf { it.isNotEmpty() },
                    milestones = milestones?.map {
                        DashboardMilestoneInputDto(
                            milestoneId = it.milestoneId.trim(),
                            title = it.title.trim(),
                            status = it.status.trim(),
                            evidenceLinks = it.evidenceLinks
                                .map { link -> DashboardEvidenceInputDto(link.kind, link.targetId, link.label) }
                                .takeIf { links -> links.isNotEmpty() },
                        )
                    },
                ),
            ),
            "대시보드를 확정하지 못했습니다",
        )
        AndroidParityMappers.mapDashboardConfirmReceipt(body, cleanBot)
    }

    override suspend fun updateDecisions(
        host: HostProfile,
        botId: String,
        items: List<BotDashboardDecisionDraft>,
        expectedDecisionsVersion: String?,
    ): Result<List<BotDashboardDecisionItem>> = guard.execute(host, write = true) { binding ->
        val cleanBot = requireCleanId(botId, "봇")
        val body = guard.unwrap(
            api.updateDecisions(
                binding,
                cleanBot,
                DashboardDecisionsRequestDto(
                    decisionItems = items.map {
                        DashboardDecisionInputDto(
                            itemId = it.itemId?.trim()?.takeIf { id -> id.isNotEmpty() },
                            title = it.title.trim(),
                            reason = it.reason.trim().takeIf { r -> r.isNotEmpty() },
                            status = it.status.trim().takeIf { s -> s.isNotEmpty() },
                            evidenceLinks = it.evidenceLinks
                                .map { link -> DashboardEvidenceInputDto(link.kind, link.targetId, link.label) }
                                .takeIf { links -> links.isNotEmpty() },
                        )
                    },
                    expectedDecisionsVersion = expectedDecisionsVersion?.trim()?.takeIf { it.isNotEmpty() },
                ),
            ),
            "결정 항목을 저장하지 못했습니다",
        )
        val returnedBot = body.botId?.trim()
        if (returnedBot != cleanBot) {
            throw ParityFailureException("bot_id_mismatch", "봇 식별자가 일치하지 않습니다.")
        }
        val rawItems = body.decisionItems
            ?: throw ParityFailureException("invalid_response", "응답에 decisionItems가 없습니다.")
        rawItems.map(AndroidParityMappers::mapDecision)
    }

    override suspend fun recordDashboardMetrics(
        host: HostProfile,
        botId: String,
        metrics: List<BotDashboardMetricDraft>,
    ): Result<List<BotDashboardMetric>> = guard.execute(host, write = true) { binding ->
        val cleanBot = requireCleanId(botId, "봇")
        if (metrics.isEmpty()) {
            throw ParityFailureException("invalid_metrics_payload", "저장할 지표를 하나 이상 입력하세요.")
        }
        val payload = buildJsonObject {
            putJsonArray("metrics") {
                metrics.forEach { draft ->
                    val metricId = draft.metricId.trim()
                    if (metricId.isEmpty()) {
                        throw ParityFailureException("invalid_metric_id", "지표 ID를 입력하세요.")
                    }
                    val value = draft.value
                    if (value != null && !value.isFinite()) {
                        throw ParityFailureException("invalid_metric_value", "지표 값은 유한한 숫자여야 합니다.")
                    }
                    add(
                        buildJsonObject {
                            put("metricId", metricId)
                            put("label", draft.label.trim().ifBlank { metricId })
                            put("value", value?.let(::JsonPrimitive) ?: JsonNull)
                            put("unit", draft.unit.trim())
                        },
                    )
                }
            }
        }
        val body = guard.unwrap(
            api.recordMetrics(binding, cleanBot, payload),
            "지표를 저장하지 못했습니다",
        )
        AndroidParityMappers.mapDashboardMetrics(body, cleanBot)
    }

    override suspend fun deleteDashboard(
        host: HostProfile,
        botId: String,
    ): Result<BotDashboardSnapshot> = guard.execute(host, write = true) { binding ->
        val cleanBot = requireCleanId(botId, "봇")
        val receipt = guard.unwrap(
            api.deleteDashboard(binding, cleanBot),
            "대시보드를 삭제하지 못했습니다",
        )
        AndroidParityMappers.mapDashboardDeleteReceipt(receipt, cleanBot)
        val refreshed = guard.unwrap(
            api.dashboard(binding, cleanBot),
            "삭제 후 대시보드를 불러오지 못했습니다",
        )
        AndroidParityMappers.mapDashboard(refreshed, cleanBot)
    }

    override suspend fun restoreDashboard(
        host: HostProfile,
        botId: String,
    ): Result<BotDashboardSnapshot> = guard.execute(host, write = true) { binding ->
        val cleanBot = requireCleanId(botId, "봇")
        val receipt = guard.unwrap(
            api.restoreDashboard(binding, cleanBot),
            "대시보드를 복구하지 못했습니다",
        )
        AndroidParityMappers.mapDashboardRestoreReceipt(receipt, cleanBot)
        val refreshed = guard.unwrap(
            api.dashboard(binding, cleanBot),
            "복구 후 대시보드를 불러오지 못했습니다",
        )
        AndroidParityMappers.mapDashboard(refreshed, cleanBot)
    }

    override suspend fun loadMemory(
        host: HostProfile,
        botId: String,
        includeInactive: Boolean,
    ): Result<List<BotMemoryNote>> = guard.execute(host) { binding ->
        val cleanBot = requireCleanId(botId, "봇")
        val body = guard.unwrap(api.memory(binding, cleanBot, includeInactive), "봇 기억을 불러오지 못했습니다")
        AndroidParityMappers.mapMemoryList(body, cleanBot)
    }

    override suspend fun createMemory(
        host: HostProfile,
        botId: String,
        draft: BotMemoryDraft,
    ): Result<BotMemoryReceipt> = guard.execute(host, write = true) { binding ->
        val cleanBot = requireCleanId(botId, "봇")
        val body = guard.unwrap(
            api.createMemory(
                binding,
                cleanBot,
                MemoryCreateRequestDto(
                    noteId = draft.noteId?.trim()?.takeIf { it.isNotEmpty() },
                    title = draft.title.trim(),
                    body = draft.body,
                    pinned = draft.pinned,
                    priority = draft.priority,
                    expiresAt = draft.expiresAt,
                    sourceRef = draft.sourceRef?.trim()?.takeIf { it.isNotEmpty() },
                    scopeRef = draft.scopeRef?.trim()?.takeIf { it.isNotEmpty() },
                ),
            ),
            "봇 기억을 추가하지 못했습니다",
        )
        AndroidParityMappers.mapMemoryReceipt(body, cleanBot)
    }

    override suspend fun updateMemory(
        host: HostProfile,
        botId: String,
        noteId: String,
        draft: BotMemoryDraft,
    ): Result<BotMemoryReceipt> = guard.execute(host, write = true) { binding ->
        val cleanBot = requireCleanId(botId, "봇")
        val cleanNote = requireCleanId(noteId, "기억")
        val expectedRev = draft.expectedRev?.takeIf { it > 0L }
            ?: throw ParityFailureException("missing_expected_rev", "기억 버전(expectedRev)이 필요합니다.")
        val body = guard.unwrap(
            api.updateMemory(
                binding,
                cleanBot,
                cleanNote,
                MemoryUpdateRequestDto(
                    expectedRev = expectedRev,
                    title = draft.title.trim(),
                    body = draft.body,
                    pinned = draft.pinned,
                    priority = draft.priority,
                    expiresAt = draft.expiresAt,
                    sourceRef = draft.sourceRef?.trim()?.takeIf { it.isNotEmpty() },
                    scopeRef = draft.scopeRef?.trim()?.takeIf { it.isNotEmpty() },
                ),
            ),
            "봇 기억을 수정하지 못했습니다",
        )
        AndroidParityMappers.mapMemoryReceipt(body, cleanBot)
    }

    override suspend fun approveMemory(
        host: HostProfile,
        botId: String,
        noteId: String,
        draft: BotMemoryDraft,
    ): Result<BotMemoryReceipt> = guard.execute(host, write = true) { binding ->
        val cleanBot = requireCleanId(botId, "봇")
        val cleanNote = requireCleanId(noteId, "기억")
        val expectedRev = draft.expectedRev?.takeIf { it > 0L }
            ?: throw ParityFailureException("missing_expected_rev", "기억 버전(expectedRev)이 필요합니다.")
        val expectedSha = draft.expectedBodySha256?.trim()?.takeIf { it.isNotEmpty() }
            ?: throw ParityFailureException("missing_body_sha256", "기억 해시(bodySha256)가 필요합니다.")
        val body = guard.unwrap(
            api.approveMemory(
                binding,
                cleanBot,
                cleanNote,
                MemoryApproveRequestDto(
                    expectedRev = expectedRev,
                    expectedBodySha256 = expectedSha,
                    editedTitle = draft.editedTitle,
                    editedBody = draft.editedBody,
                    pinned = draft.pinned,
                    priority = draft.priority,
                    scopeRef = draft.scopeRef?.trim()?.takeIf { it.isNotEmpty() },
                ),
            ),
            "봇 기억 제안을 승인하지 못했습니다",
        )
        AndroidParityMappers.mapMemoryReceipt(body, cleanBot)
    }

    override suspend fun forgetMemory(
        host: HostProfile,
        botId: String,
        noteId: String,
        expectedRev: Long,
    ): Result<BotMemoryForgetReceipt> = guard.execute(host, write = true) { binding ->
        val cleanBot = requireCleanId(botId, "봇")
        val cleanNote = requireCleanId(noteId, "기억")
        if (expectedRev <= 0L) {
            throw ParityFailureException("missing_expected_rev", "기억 버전(expectedRev)이 필요합니다.")
        }
        val body = guard.unwrap(
            api.forgetMemory(binding, cleanBot, cleanNote, expectedRev),
            "봇 기억을 삭제하지 못했습니다",
        )
        AndroidParityMappers.mapMemoryForgetReceipt(body, cleanBot, cleanNote)
    }
}

@Singleton
class SessionParityRepositoryImpl @Inject constructor(
    profiles: HostConnectionRepository,
    registry: ActiveHostRegistry,
    private val api: BotParityApi,
    sessionExpiry: SessionExpiry,
    json: Json,
) : SessionParityRepository {
    private val guard = ParityRequestGuard(profiles, registry, sessionExpiry, json)

    override suspend fun compactSession(
        host: HostProfile,
        sessionId: String,
        focus: String?,
    ): Result<SessionCompactReceipt> = guard.execute(host, write = true) { binding ->
        val cleanSession = requireCleanId(sessionId, "세션")
        val body = guard.unwrap(
            api.compactSession(
                binding,
                cleanSession,
                buildJsonObject { focus?.takeIf { it.isNotBlank() }?.let { put("focus", it) } },
            ),
            "세션을 압축하지 못했습니다",
        )
        AndroidParityMappers.mapCompactReceipt(body, cleanSession)
    }

    override suspend fun updateCompactionPolicy(
        host: HostProfile,
        sessionId: String,
        mode: String,
        thresholdPercent: Int?,
    ): Result<Unit> = guard.execute(host, write = true) { binding ->
        val cleanSession = requireCleanId(sessionId, "세션")
        val normalizedMode = mode.trim().lowercase()
        if (normalizedMode !in setOf("inherit", "provider", "custom")) {
            throw ParityFailureException("invalid_compaction_threshold", "지원하지 않는 압축 정책입니다.")
        }
        if (normalizedMode == "custom" && (thresholdPercent == null || thresholdPercent !in 1..100)) {
            throw ParityFailureException("invalid_compaction_threshold", "직접 지정 임계치는 1~100% 사이여야 합니다.")
        }
        val payload = buildJsonObject {
            put("autoCompactMode", normalizedMode)
            if (normalizedMode == "custom" && thresholdPercent != null) {
                put("autoCompactThresholdPercent", thresholdPercent)
            } else {
                put("autoCompactThresholdPercent", JsonNull)
            }
        }
        guard.unwrap(
            api.patchSessionCompaction(binding, cleanSession, payload),
            "압축 정책을 저장하지 못했습니다",
        )
        Unit
    }

    override suspend fun listQueuedMessages(
        host: HostProfile,
        sessionId: String,
    ): Result<List<SessionQueuedMessage>> = guard.execute(host) { binding ->
        val cleanSession = requireCleanId(sessionId, "세션")
        val body = guard.unwrap(
            api.getSessionQueue(binding, cleanSession),
            "대기 메시지 목록을 불러오지 못했습니다",
        )
        body.messages.mapNotNull { DeskMappers.mapQueuedMessage(it, cleanSession) }
    }

    override suspend fun deleteQueuedMessage(
        host: HostProfile,
        sessionId: String,
        messageId: String,
    ): Result<List<SessionQueuedMessage>> = guard.execute(host, write = true) { binding ->
        val cleanSession = requireCleanId(sessionId, "세션")
        val cleanMessage = requireCleanId(messageId, "대기 메시지")
        val body = guard.unwrap(
            api.deleteQueuedMessage(binding, cleanSession, cleanMessage),
            "대기 메시지를 삭제하지 못했습니다",
        )
        body.messages.mapNotNull { DeskMappers.mapQueuedMessage(it, cleanSession) }
    }

    override suspend fun sendQueuedMessageNow(
        host: HostProfile,
        sessionId: String,
        messageId: String,
    ): Result<List<SessionQueuedMessage>> = guard.execute(host, write = true) { binding ->
        val cleanSession = requireCleanId(sessionId, "세션")
        val cleanMessage = requireCleanId(messageId, "대기 메시지")
        val body = guard.unwrap(
            api.sendNowQueuedMessage(binding, cleanSession, cleanMessage, EmptyJsonBodyDto()),
            "대기 메시지를 지금 보내지 못했습니다",
        )
        body.messages.mapNotNull { DeskMappers.mapQueuedMessage(it, cleanSession) }
    }

    override suspend fun createSideChat(
        host: HostProfile,
        sessionId: String,
        turnId: String?,
        question: String?,
    ): Result<String> = guard.execute(host, write = true) { binding ->
        val cleanSession = requireCleanId(sessionId, "세션")
        val body = guard.unwrap(
            api.createSideChat(
                binding,
                cleanSession,
                SideChatRequestDto(
                    question = question?.trim()?.takeIf { it.isNotEmpty() },
                    turnId = turnId?.trim()?.takeIf { it.isNotEmpty() },
                ),
            ),
            "곁가지 질문을 시작하지 못했습니다",
        )
        body.sessionId.trim().takeIf { it.isNotEmpty() }
            ?: body.session?.id?.trim()?.takeIf { it.isNotEmpty() }
            ?: throw ParityFailureException("invalid_response", "새 곁가지 대화 ID가 없습니다.")
    }

    override suspend fun exportSessionJson(
        host: HostProfile,
        sessionId: String,
    ): Result<String> = guard.execute(host) { binding ->
        val cleanSession = requireCleanId(sessionId, "세션")
        val body = guard.unwrap(
            api.exportSession(binding, cleanSession),
            "대화 JSON을 불러오지 못했습니다",
        )
        val exported = body["json"]
            ?: throw ParityFailureException("invalid_response", "내보낼 대화 JSON이 없습니다.")
        exported.toString()
    }

    override suspend fun tellPm(
        host: HostProfile,
        projectId: String,
        text: String,
    ): Result<String> = guard.execute(host, write = true) { binding ->
        val cleanProject = requireCleanId(projectId, "프로젝트")
        val cleanText = text.trim()
        if (cleanText.isEmpty()) {
            throw ParityFailureException("invalid_request", "전달할 내용이 비어 있습니다.")
        }
        val body = guard.unwrap(
            api.sendProjectPmMessage(
                binding,
                cleanProject,
                SendMessageRequestDto(
                    input = SendMessageInputDto(text = cleanText),
                    whenBusy = "queue",
                ),
            ),
            "PM에게 전달하지 못했습니다",
        )
        body.status
    }

    override suspend fun listAllToolApprovals(
        host: HostProfile,
        status: String?,
    ): Result<List<SessionToolApproval>> = guard.execute(host) { binding ->
        val body = guard.unwrap(
            api.allToolApprovals(binding, status?.trim()?.takeIf { it.isNotEmpty() }),
            "전체 도구 승인 목록을 불러오지 못했습니다",
        )
        AndroidParityMappers.mapToolApprovals(body, expectedSessionId = null)
    }

    override suspend fun listToolApprovals(
        host: HostProfile,
        sessionId: String,
        status: String?,
    ): Result<List<SessionToolApproval>> = guard.execute(host) { binding ->
        val cleanSession = requireCleanId(sessionId, "세션")
        val body = guard.unwrap(
            api.toolApprovals(binding, cleanSession, status?.trim()?.takeIf { it.isNotEmpty() }),
            "도구 승인 목록을 불러오지 못했습니다",
        )
        AndroidParityMappers.mapToolApprovals(body, cleanSession)
    }

    override suspend fun decideToolApproval(
        host: HostProfile,
        sessionId: String,
        approvalId: String,
        decision: String,
        actionHash: String,
        reason: String?,
        nowEpochMs: Long,
    ): Result<SessionToolApproval> = decideToolApproval(
        host = host,
        sessionId = sessionId,
        approvalId = approvalId,
        decision = decision,
        actionHash = actionHash,
        reason = reason,
        nowEpochMs = nowEpochMs,
        turnHasNonEmptyPlan = false,
    )

    override suspend fun decideToolApproval(
        host: HostProfile,
        sessionId: String,
        approvalId: String,
        decision: String,
        actionHash: String,
        reason: String?,
        nowEpochMs: Long,
        turnHasNonEmptyPlan: Boolean,
    ): Result<SessionToolApproval> = guard.execute(host, write = true) { binding ->
        val cleanSession = requireCleanId(sessionId, "세션")
        val cleanApproval = requireCleanId(approvalId, "승인")
        val normalizedDecision = decision.trim().lowercase()
        if (normalizedDecision != "approve" && normalizedDecision != "deny") {
            throw ParityFailureException("invalid_decision", "결정은 approve 또는 deny여야 합니다.")
        }
        val cleanHash = actionHash.trim()
        if (!ParityPermissionPolicy.isValidActionHash(cleanHash)) {
            throw ParityFailureException("invalid_action_hash", "올바르지 않은 actionHash입니다.")
        }
        val latestList = AndroidParityMappers.mapToolApprovals(
            guard.unwrap(api.toolApprovals(binding, cleanSession, "pending"), "최신 승인 상태를 확인하지 못했습니다"),
            cleanSession,
        )
        val latest = latestList.firstOrNull { it.approvalId == cleanApproval }
            ?: throw ParityFailureException("tool_approval_not_found", "대기 중인 도구 승인 요청을 찾을 수 없습니다.", httpStatus = 404)
        if (!latest.actionHash.equals(cleanHash, ignoreCase = true)) {
            throw ParityFailureException(
                "action_hash_mismatch",
                "승인 대상이 변경됐습니다. 최신 요청을 다시 확인하세요.",
                isConflict = true,
            )
        }
        if (normalizedDecision == "approve" && PlanApprovalGuard.isEmptyPlanApprovalBlocked(latest, turnHasNonEmptyPlan)) {
            throw ParityFailureException(
                "empty_plan_approval",
                PlanApprovalGuard.EMPTY_PLAN_BLOCKED_REASON_KO,
                httpStatus = 400,
            )
        }
        val permitted = if (normalizedDecision == "approve") {
            ParityPermissionPolicy.canApproveTool(host.scope, latest, nowEpochMs, turnHasNonEmptyPlan)
        } else {
            ParityPermissionPolicy.canDenyTool(host.scope, latest, nowEpochMs)
        }
        if (!permitted) {
            throw ParityFailureException(
                "mobile_tool_risk_blocked",
                "현재 위험 등급 또는 만료 상태로 인해 모바일에서 처리할 수 없습니다.",
                httpStatus = 403,
            )
        }
        val body = guard.unwrap(
            api.decideToolApproval(
                binding,
                cleanSession,
                cleanApproval,
                ToolDecisionRequestDto(
                    decision = normalizedDecision,
                    actionHash = latest.actionHash,
                    reason = reason?.trim()?.takeIf { it.isNotEmpty() },
                ),
            ),
            "도구 승인 결정을 처리하지 못했습니다",
        )
        val approvalDto = body.approval
            ?: throw ParityFailureException("invalid_response", "결정 응답에 approval이 없습니다.")
        AndroidParityMappers.mapToolApproval(approvalDto, cleanSession)
    }

    override suspend fun respondToQuestion(
        host: HostProfile,
        sessionId: String,
        requestId: String,
        answers: Map<String, List<String>>,
    ): Result<Unit> = guard.execute(host, write = true) { binding ->
        val cleanSession = requireCleanId(sessionId, "세션")
        val receipt = guard.unwrap(
            api.respondToQuestion(
                binding,
                cleanSession,
                SessionQuestionResponseRequestDto(requestId, SessionQuestionAnswerDto(answers = answers)),
            ),
            "질문에 답하지 못했습니다",
        )
        if (receipt.ok != true || receipt.requestId != requestId) {
            throw ParityFailureException("invalid_response", "답변 결과를 확인할 수 없습니다. 다시 불러오세요.")
        }
    }
}

@Singleton
class AfParityRepositoryImpl @Inject constructor(
    profiles: HostConnectionRepository,
    registry: ActiveHostRegistry,
    private val api: BotParityApi,
    sessionExpiry: SessionExpiry,
    json: Json,
) : AfParityRepository {
    private val guard = ParityRequestGuard(profiles, registry, sessionExpiry, json)

    override suspend fun setReviewFloor(
        host: HostProfile,
        projectId: String,
        floor: ReviewFloorValue,
        confirm: Boolean,
    ): Result<ReviewFloorOutcome> = guard.execute(host, write = true) { binding ->
        val cleanProject = projectId.trim()
        if (cleanProject.isEmpty()) {
            throw ParityFailureException("invalid_project_id", "프로젝트 ID가 비어 있습니다.")
        }
        if (!confirm) {
            return@execute ReviewFloorOutcome.Rejected(
                "confirmation_required",
                "검토 하한 변경에는 명시적인 확인이 필요합니다.",
            )
        }
        val statusJson = guard.unwrap(
            api.reviewStatus(binding, cleanProject, null),
            "프로젝트 리뷰 상태를 확인하지 못했습니다",
        )
        val currentStatus = ReviewConfigMapper.parseStatus(statusJson, cleanProject)
        if (!ParityPermissionPolicy.hasSupportedReviewFloorKit(currentStatus.kitCapabilities)) {
            return@execute ReviewFloorOutcome.Rejected(
                "kit_too_old",
                "프로젝트 kit에 afdesk/6 또는 afdesk/9 지원이 없어 검토 하한을 변경할 수 없습니다.",
            )
        }
        val response = api.setReviewFloor(
            binding,
            ReviewFloorRequestDto(projectId = cleanProject, floor = floor.wire, confirm = true),
        )
        when {
            response.isSuccessful -> {
                val body = response.body() ?: throw ParityFailureException("empty_response", "서버에서 결과를 받지 못했습니다.")
                if (body.ok != true) {
                    throw ParityFailureException("review_floor_unconfirmed", "검토 하한 변경을 확인할 수 없습니다.")
                }
                val updated = body.status
                    ?: throw ParityFailureException("review_floor_unconfirmed", "변경된 리뷰 상태가 응답에 없습니다.")
                ReviewFloorOutcome.Saved(ReviewConfigMapper.parseStatus(updated, cleanProject))
            }
            response.code() == 401 -> throw UnauthorizedSessionException()
            else -> {
                val err = guard.parseError(response.code(), response.errorBody()?.string(), "검토 하한을 변경하지 못했습니다")
                ReviewFloorOutcome.Rejected(err.code, err.message)
            }
        }
    }

    override suspend fun addProject(
        host: HostProfile,
        path: String,
    ): Result<ProjectAddReceipt> = guard.execute(host, write = true) { binding ->
        val cleanPath = path.trim()
        if (cleanPath.isEmpty() || !cleanPath.startsWith('/')) {
            throw ParityFailureException("invalid_project_path", "서버에 존재하는 절대 경로를 입력하세요.")
        }
        val body = guard.unwrap(
            api.projectAdd(binding, ProjectAddRequestDto(path = cleanPath)),
            "프로젝트를 추가하지 못했습니다",
        )
        val receipt = AndroidParityMappers.mapProjectAddReceipt(body, cleanPath)
        verifyProjectInSnapshot(binding, receipt)
    }

    override suspend fun createEmptyProject(
        host: HostProfile,
        name: String,
        parentDir: String?,
        projectMode: ProjectMode?,
    ): Result<EmptyProjectOutcome> = guard.execute(host, write = true) { binding ->
        val cleanName = name.trim()
        if (cleanName.isEmpty()) {
            throw ParityFailureException(
                "invalid_project_name",
                knownServerErrorMessageKo("invalid_project_name") ?: "프로젝트 이름을 입력해 주세요.",
                httpStatus = 400,
            )
        }
        if (projectMode == ProjectMode.MIXED) {
            throw ParityFailureException(
                "invalid_request",
                knownServerErrorMessageKo("invalid_request") ?: "혼합 프로젝트는 생성 후 범위를 지정해 변경할 수 있어요.",
                httpStatus = 400,
            )
        }
        val cleanParent = parentDir?.trim()?.takeIf { it.isNotEmpty() }
        val wireProjectMode = projectMode?.takeIf { it == ProjectMode.GENERAL }?.wire
        val response = api.createEmptyProject(
            binding,
            EmptyProjectRequestDto(name = cleanName, parentDir = cleanParent, projectMode = wireProjectMode),
        )
        when {
            response.isSuccessful -> {
                val body = response.body() ?: throw ParityFailureException(
                    "empty_response",
                    "서버에서 결과를 받지 못했습니다.",
                    httpStatus = response.code(),
                )
                val receipt = if (projectMode == ProjectMode.GENERAL) {
                    if (response.code() != 201) {
                        throw ParityFailureException(
                            "unexpected_empty_project_status",
                            "일반 프로젝트 생성 응답을 확인할 수 없습니다 (HTTP ${response.code()}).",
                            httpStatus = response.code(),
                        )
                    }
                    AndroidParityMappers.mapGeneralEmptyProjectReceipt(body)
                } else {
                    AndroidParityMappers.mapProjectAddReceipt(body, requestedPath = null)
                }
                EmptyProjectOutcome.Created(verifyProjectInSnapshot(binding, receipt))
            }
            response.code() == 401 -> throw UnauthorizedSessionException()
            else -> {
                val err = parseEmptyProjectError(response.code(), response.errorBody()?.string())
                if (err.code == "project_folder_exists") {
                    checkExistingProjectAfterConflict(binding, err.message, cleanName, cleanParent)
                } else {
                    throw err
                }
            }
        }
    }

    private suspend fun verifyProjectInSnapshot(
        binding: HostBinding,
        receipt: ProjectAddReceipt,
    ): ProjectAddReceipt {
        val snapshot = guard.unwrap(
            api.snapshot(binding),
            "등록 후 프로젝트 목록을 확인하지 못했습니다",
        )
        val verified = snapshot.projects.any { project ->
            project.id == receipt.projectId &&
                normalizeProjectPath(project.path) == normalizeProjectPath(receipt.projectPath)
        }
        if (!verified) {
            throw ParityFailureException(
                "project_not_verified_in_snapshot",
                "등록 응답은 받았지만 목록에서 새 프로젝트를 확인하지 못했습니다.",
            )
        }
        return receipt.copy(verifiedInSnapshot = true)
    }

    private fun parseEmptyProjectError(httpStatus: Int, rawBody: String?): ParityFailureException {
        val fallback = "빈 프로젝트를 만들지 못했습니다"
        val err = guard.parseError(httpStatus, rawBody, fallback)
        val known = knownServerErrorMessageKo(err.code)
        return if (known != null && err.message.startsWith("$fallback (HTTP ")) {
            ParityFailureException(
                code = err.code,
                message = known,
                httpStatus = err.httpStatus,
                isConflict = err.isConflict,
                isGone = err.isGone,
                isCapabilityUnavailable = err.isCapabilityUnavailable,
            )
        } else {
            err
        }
    }

    private suspend fun checkExistingProjectAfterConflict(
        binding: HostBinding,
        conflictMessage: String,
        cleanName: String,
        cleanParent: String?,
    ): EmptyProjectOutcome.AlreadyExists {
        val snapshot = try {
            guard.unwrap(api.snapshot(binding), "프로젝트 목록을 다시 확인하지 못했습니다")
        } catch (err: CancellationException) {
            throw err
        } catch (err: UnauthorizedSessionException) {
            throw err
        } catch (_: ParityFailureException) {
            return EmptyProjectOutcome.AlreadyExists(
                message = "$conflictMessage 목록을 다시 확인하지 못했어요.",
                snapshotChecked = false,
            )
        } catch (_: SerializationException) {
            return EmptyProjectOutcome.AlreadyExists(
                message = "$conflictMessage 목록을 다시 확인하지 못했어요.",
                snapshotChecked = false,
            )
        } catch (_: IOException) {
            return EmptyProjectOutcome.AlreadyExists(
                message = "$conflictMessage 목록을 다시 확인하지 못했어요.",
                snapshotChecked = false,
            )
        }
        val matches = matchingExistingProjects(snapshot.projects, cleanName, cleanParent, conflictMessage)
        val match = matches.singleOrNull()
        val message = when {
            match != null -> {
                val label = match.name?.trim()?.takeIf { it.isNotEmpty() } ?: cleanName
                "같은 이름의 폴더가 이미 있어 새로 만들지 않았어요. 목록에 \"$label\" (${match.path}) 프로젝트가 있어요."
            }
            matches.size > 1 ->
                "같은 이름의 폴더가 이미 있어요. 목록을 다시 불러왔으니 같은 이름의 프로젝트가 있는지 확인해 주세요."
            else ->
                "$conflictMessage\n등록된 프로젝트 목록에는 아직 없어요."
        }
        return EmptyProjectOutcome.AlreadyExists(
            message = message,
            existingProjectId = match?.id?.takeIf { it.isNotBlank() },
            existingProjectName = match?.name?.trim()?.takeIf { it.isNotEmpty() },
            existingProjectPath = match?.path?.trim()?.takeIf { it.isNotEmpty() },
            snapshotChecked = true,
        )
    }

    private fun matchingExistingProjects(
        projects: List<ProjectDto>,
        cleanName: String,
        cleanParent: String?,
        conflictMessage: String,
    ): List<ProjectDto> {
        val reportedPath = extractConflictPath(conflictMessage)
        if (reportedPath == null && cleanParent == null) {
            return emptyList()
        }
        val expected = if (cleanParent != null) {
            if (cleanParent == "/") "/$cleanName" else "${cleanParent.trimEnd('/')}/$cleanName"
        } else {
            checkNotNull(reportedPath)
        }
        val normalizedExpected = normalizeProjectPath(expected)
        return projects.filter { project ->
            project.archivedAt.isNullOrBlank() && normalizeProjectPath(project.path) == normalizedExpected
        }
    }

    private fun extractConflictPath(message: String): String? {
        val match = EXISTING_FOLDER_PATH_REGEX.find(message) ?: return null
        return match.groupValues.getOrNull(1)?.trim()?.takeIf { it.isNotEmpty() }
    }

    private fun normalizeProjectPath(raw: String): String =
        raw.trim().trimEnd('/').ifEmpty { "/" }

    companion object {
        private val EXISTING_FOLDER_PATH_REGEX = Regex(""": ((?:/|[A-Za-z]:[\\/]).*)$""", setOf(RegexOption.DOT_MATCHES_ALL))
    }
}
