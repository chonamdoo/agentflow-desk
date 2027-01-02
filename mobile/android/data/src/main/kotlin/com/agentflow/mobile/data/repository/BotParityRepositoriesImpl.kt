package com.agentflow.mobile.data.repository

import com.agentflow.mobile.core.model.BotAutomationSummary
import com.agentflow.mobile.core.model.BotDetailSummary
import com.agentflow.mobile.core.model.BotIntegrationSummary
import com.agentflow.mobile.core.model.BotRoutineSummary
import com.agentflow.mobile.core.model.BotSummary
import com.agentflow.mobile.core.model.BotTemplateCategory
import com.agentflow.mobile.core.model.BotTemplateSummary
import com.agentflow.mobile.core.model.BoundedPaging
import com.agentflow.mobile.core.model.ConnectorHealthSummary
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.ParsedScheduleDraft
import com.agentflow.mobile.core.model.RoutineWriteSpec
import com.agentflow.mobile.core.model.ScheduleCalendarSnapshot
import com.agentflow.mobile.core.model.SchedulePreviewException
import com.agentflow.mobile.core.model.SchedulePreviewFailureKind
import com.agentflow.mobile.core.model.SchedulePreviewRequest
import com.agentflow.mobile.core.model.SchedulePreviewResult
import com.agentflow.mobile.core.model.WorkflowRunStatus
import com.agentflow.mobile.core.model.WorkflowRunStepsDetail
import com.agentflow.mobile.core.model.WorkflowRunSummary
import com.agentflow.mobile.core.model.runSuspendCatching
import com.agentflow.mobile.core.network.api.AgentFlowApiService
import com.agentflow.mobile.core.network.dto.CompleteWorkflowHandoffRequestDto
import com.agentflow.mobile.core.network.dto.CreateBotRoutineRequestDto
import com.agentflow.mobile.core.network.dto.ParseScheduleRequestDto
import com.agentflow.mobile.core.network.dto.PatchBotRequestDto
import com.agentflow.mobile.core.network.dto.PatchBotRoutineRequestDto
import com.agentflow.mobile.core.network.dto.ResolveBrowserWallRequestDto
import com.agentflow.mobile.core.network.dto.RunBotRoutineRequestDto
import com.agentflow.mobile.core.network.dto.SchedulePreviewRequestDto
import com.agentflow.mobile.data.mapper.DeskMappers
import java.io.IOException
import com.agentflow.mobile.domain.repository.BotBrowserRepository
import com.agentflow.mobile.domain.repository.BotOperationsRepository
import com.agentflow.mobile.domain.repository.HostConnectionRepository
import com.agentflow.mobile.domain.repository.HostNotConnectedException
import com.agentflow.mobile.domain.repository.UnauthorizedSessionException
import javax.inject.Inject
import javax.inject.Singleton
import kotlinx.collections.immutable.toImmutableList
import kotlinx.coroutines.async
import kotlinx.coroutines.coroutineScope
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.buildJsonObject

private fun HostConnectionRepository.requireConnectedHost() {
    if (activeProfile.value == null) throw HostNotConnectedException()
}

private fun HostConnectionRepository.requireMutableMobileScope() {
    val active = activeProfile.value ?: throw HostNotConnectedException()
    if (!MobileScope.isMobileOwner(active.scope)) {
        throw IllegalStateException("거부 — 보기만 권한에서는 변경할 수 없습니다 (mobile_readonly)")
    }
}

@Singleton
class BotBrowserRepositoryImpl @Inject constructor(
    private val hostRepository: HostConnectionRepository,
    private val api: AgentFlowApiService,
) : BotBrowserRepository {

    override suspend fun loadScreenshot(botId: String, artifactId: String): Result<ByteArray> =
        runSuspendCatching {
            hostRepository.requireConnectedHost()
            val response = api.getBotBrowserScreenshot(botId, artifactId)
            if (response.code() == 401) throw UnauthorizedSessionException()
            val body = response.body()
            if (!response.isSuccessful || body == null) {
                val err = parseApiError(response.errorBody()?.string())
                throw IllegalStateException(
                    err?.message?.takeIf { it.isNotBlank() }
                        ?: "브라우저 화면을 불러오지 못했습니다 (HTTP ${response.code()})",
                )
            }
            body.bytes()
        }

    override suspend fun resolveWall(botId: String, action: String, runId: String?): Result<Unit> =
        runSuspendCatching {
            hostRepository.requireMutableMobileScope()
            val response = api.resolveBotBrowserWall(
                botId = botId,
                request = ResolveBrowserWallRequestDto(action = action, runId = runId),
            )
            if (response.code() == 401) throw UnauthorizedSessionException()
            if (!response.isSuccessful) {
                val err = parseApiError(response.errorBody()?.string())
                throw IllegalStateException(
                    err?.message?.takeIf { it.isNotBlank() }
                        ?: "보안 확인 처리를 완료하지 못했습니다 (HTTP ${response.code()})",
                )
            }
        }
}

@Singleton
class BotOperationsRepositoryImpl @Inject constructor(
    private val hostRepository: HostConnectionRepository,
    private val api: AgentFlowApiService,
    private val snapshotCoordinator: SnapshotRequestCoordinator,
) : BotOperationsRepository {

    constructor(
        hostRepository: HostConnectionRepository,
        api: AgentFlowApiService,
    ) : this(hostRepository, api, SnapshotRequestCoordinator())

    override suspend fun loadBotDetail(botId: String): Result<BotDetailSummary> = runSuspendCatching {
        hostRepository.requireConnectedHost()
        coroutineScope {
            val detailDeferred = async { api.getBotDetail(botId) }
            val defsDeferred = async { runSuspendCatching { api.getBotWorkflowDefinitions(botId) }.getOrNull() }
            val runsDeferred = async {
                runSuspendCatching {
                    api.getWorkflowRuns(botId = botId, limit = BoundedPaging.clampLimit(20))
                }.getOrNull()
            }
            val integrationsDeferred = async {
                runSuspendCatching { loadBotIntegrations(botId).getOrNull() }.getOrNull().orEmpty().toImmutableList()
            }
            val automationsDeferred = async {
                runSuspendCatching { loadBotAutomations(botId).getOrNull() }.getOrNull().orEmpty().toImmutableList()
            }

            val detailRes = detailDeferred.await()
            if (detailRes.code() == 401) throw UnauthorizedSessionException()
            val detailBody = detailRes.body()
            if (!detailRes.isSuccessful || detailBody == null) {
                val err = parseApiError(detailRes.errorBody()?.string())
                throw IllegalStateException(
                    err?.message?.takeIf { it.isNotBlank() }
                        ?: "봇 정보를 불러오지 못했습니다 (HTTP ${detailRes.code()})",
                )
            }
            val browserCap = DeskMappers.mapBrowserCapability(detailBody.capabilities)
            val bot = DeskMappers.mapBot(
                dto = detailBody.bot,
                fallbackExecutionMode = detailBody.executionMode,
            ).copy(browserCapability = browserCap)
            val routines = detailBody.routines.map { DeskMappers.mapBotRoutine(it, botId) }.toImmutableList()

            val rawRuns = runsDeferred.await()?.body()?.workflows.orEmpty()
            val runStepsDeferreds = rawRuns.map { runDto ->
                val status = WorkflowRunStatus.fromWire(runDto.status)
                if (status.requiresOwnerAction) {
                    async {
                        val stepsRes = runSuspendCatching { api.getWorkflowRunSteps(runDto.workflowRunId) }.getOrNull()
                        stepsRes?.body()?.let { DeskMappers.mapWorkflowRunSteps(it) }
                    }
                } else {
                    null
                }
            }
            val namesByWorkflowId = defsDeferred.await()?.body()?.workflows.orEmpty()
                .associate { it.workflowId to it.name.ifBlank { it.workflowId } }
            val runs = rawRuns.mapIndexed { index, runDto ->
                val detail = runStepsDeferreds[index]?.await()
                DeskMappers.mapWorkflowRun(
                    dto = runDto,
                    namesByWorkflowId = namesByWorkflowId,
                    pendingHandoff = detail?.handoffs?.firstOrNull { it.isPending },
                    snapshot = detail?.snapshot,
                    steps = detail?.steps ?: kotlinx.collections.immutable.persistentListOf(),
                )
            }.toImmutableList()

            BotDetailSummary(
                bot = bot,
                browserCapability = browserCap,
                routines = routines,
                workflows = runs,
                estopActive = detailBody.estopActive,
                integrations = integrationsDeferred.await(),
                automations = automationsDeferred.await(),
            )
        }
    }

    override suspend fun toggleBotPaused(botId: String, paused: Boolean): Result<BotSummary> = runSuspendCatching {
        hostRepository.requireMutableMobileScope()
        val nextState = if (paused) "paused" else "active"
        val response = api.patchBot(botId = botId, request = PatchBotRequestDto(state = nextState))
        if (response.code() == 401) throw UnauthorizedSessionException()
        val body = response.body()
        val botDto = body?.bot
        if (!response.isSuccessful || botDto == null) {
            val err = parseApiError(response.errorBody()?.string())
            throw IllegalStateException(
                mapMutationError(response.code(), err?.code, err?.message, "봇 상태를 변경하지 못했습니다"),
            )
        }
        snapshotCoordinator.invalidateForMutation()
        DeskMappers.mapBot(botDto)
    }

    override suspend fun toggleRoutinePaused(
        botId: String,
        routineId: String,
        paused: Boolean,
    ): Result<BotRoutineSummary> = runSuspendCatching {
        hostRepository.requireMutableMobileScope()
        val response = api.patchBotRoutine(
            botId = botId,
            routineId = routineId,
            request = PatchBotRoutineRequestDto(paused = paused),
        )
        if (response.code() == 401) throw UnauthorizedSessionException()
        val body = response.body()
        if (!response.isSuccessful || body == null) {
            val err = parseApiError(response.errorBody()?.string())
            throw IllegalStateException(
                mapMutationError(response.code(), err?.code, err?.message, "스케줄 상태를 변경하지 못했습니다"),
            )
        }
        body.routine?.let { routineDto ->
            DeskMappers.mapBotRoutine(routineDto, botId)
        } ?: BotRoutineSummary(
            routineId = body.routineId.ifBlank { routineId },
            botId = body.botId.ifBlank { botId },
            title = body.routineId.ifBlank { routineId },
            state = body.state.ifBlank { if (body.paused) "paused" else "enabled" },
            paused = body.paused,
        )
    }

    override suspend fun completeWorkflowHandoff(
        runId: String,
        handoffId: String,
        approved: Boolean,
        reason: String?,
    ): Result<WorkflowRunSummary> = runSuspendCatching {
        hostRepository.requireMutableMobileScope()
        val payload = buildJsonObject {
            put("decision", JsonPrimitive(if (approved) "approve" else "reject"))
            put("approved", JsonPrimitive(approved))
            reason?.trim()?.takeIf { it.isNotEmpty() }?.let { put("reason", JsonPrimitive(it)) }
        }
        val response = api.completeWorkflowHandoff(
            runId = runId,
            handoffId = handoffId,
            request = CompleteWorkflowHandoffRequestDto(output = payload),
        )
        if (response.code() == 401) throw UnauthorizedSessionException()
        val body = response.body()
        val workflowRunDto = body?.workflowRun
        if (!response.isSuccessful || workflowRunDto == null) {
            val err = parseApiError(response.errorBody()?.string())
            throw IllegalStateException(
                mapMutationError(response.code(), err?.code, err?.message, "워크플로우 확인을 처리하지 못했습니다"),
            )
        }
        DeskMappers.mapWorkflowRun(workflowRunDto)
    }

    override suspend fun loadWorkflowRunSteps(runId: String): Result<WorkflowRunStepsDetail> = runSuspendCatching {
        hostRepository.requireConnectedHost()
        val cleanRunId = runId.trim()
        if (cleanRunId.isEmpty() || cleanRunId.contains('/') || cleanRunId.contains('\\')) {
            throw IllegalArgumentException("워크플로 실행을 확인할 수 없습니다.")
        }
        val response = api.getWorkflowRunSteps(cleanRunId)
        if (response.code() == 401) throw UnauthorizedSessionException()
        val body = response.body()
        if (!response.isSuccessful || body == null) {
            val err = parseApiError(response.errorBody()?.string())
            throw IllegalStateException(
                err?.message?.takeIf { it.isNotBlank() }
                    ?: "워크플로 실행 단계를 불러오지 못했습니다 (HTTP ${response.code()})",
            )
        }
        DeskMappers.mapWorkflowRunSteps(body)
    }

    override suspend fun loadTemplates(): Result<Pair<List<BotTemplateCategory>, List<BotTemplateSummary>>> =
        runSuspendCatching {
            hostRepository.requireConnectedHost()
            val response = api.getBotTemplates()
            if (response.code() == 401) throw UnauthorizedSessionException()
            val body = response.body()
            if (!response.isSuccessful || body == null) {
                val err = parseApiError(response.errorBody()?.string())
                throw IllegalStateException(
                    err?.message?.takeIf { it.isNotBlank() }
                        ?: "봇 템플릿 목록을 불러오지 못했습니다 (HTTP ${response.code()})",
                )
            }
            val categories = body.categories.map(DeskMappers::mapBotTemplateCategory)
            val templates = body.templates.map(DeskMappers::mapBotTemplate)
            categories to templates
        }

    override suspend fun loadConnectors(): Result<List<ConnectorHealthSummary>> = runSuspendCatching {
        hostRepository.requireConnectedHost()
        val response = api.getConnectors()
        if (response.code() == 401) throw UnauthorizedSessionException()
        val body = response.body()
        if (!response.isSuccessful || body == null) {
            val err = parseApiError(response.errorBody()?.string())
            throw IllegalStateException(
                mapMutationError(response.code(), err?.code, err?.message, "연결 상태를 불러오지 못했습니다"),
            )
        }
        body.connectors.map(DeskMappers::mapConnectorHealth)
    }

    override suspend fun loadBotIntegrations(botId: String): Result<List<BotIntegrationSummary>> = runSuspendCatching {
        hostRepository.requireConnectedHost()
        val response = api.getBotIntegrations(botId)
        if (response.code() == 401) throw UnauthorizedSessionException()
        if (response.code() == 404 || response.code() == 405) return@runSuspendCatching emptyList()
        val body = response.body()
        if (!response.isSuccessful || body == null) {
            val err = parseApiError(response.errorBody()?.string())
            throw IllegalStateException(
                mapMutationError(response.code(), err?.code, err?.message, "봇 연동 목록을 불러오지 못했습니다"),
            )
        }
        DeskMappers.mapBotIntegrations(body)
    }

    override suspend fun loadBotAutomations(botId: String): Result<List<BotAutomationSummary>> = runSuspendCatching {
        hostRepository.requireConnectedHost()
        val cleanBotId = botId.trim()
        val response = api.getAutomations(
            botId = cleanBotId.takeIf { it.isNotEmpty() },
            limit = BoundedPaging.clampLimit(null),
        )
        if (response.code() == 401) throw UnauthorizedSessionException()
        if (response.code() == 404 || response.code() == 405) return@runSuspendCatching emptyList()
        val body = response.body()
        if (!response.isSuccessful || body == null) {
            val err = parseApiError(response.errorBody()?.string())
            throw IllegalStateException(
                mapMutationError(response.code(), err?.code, err?.message, "봇 자동화 목록을 불러오지 못했습니다"),
            )
        }
        DeskMappers.mapAutomationsPayload(body, filterBotId = cleanBotId)
    }

    override suspend fun deleteBot(botId: String): Result<Unit> = runSuspendCatching {
        hostRepository.requireMutableMobileScope()
        val cleanId = botId.trim()
        require(cleanId.isNotEmpty()) { "삭제할 봇 ID가 비어 있습니다" }
        val response = api.deleteBot(cleanId)
        if (response.code() == 401) throw UnauthorizedSessionException()
        if (!response.isSuccessful) {
            val err = parseApiError(response.errorBody()?.string())
            throw IllegalStateException(
                mapMutationError(response.code(), err?.code, err?.message, "봇을 삭제하지 못했습니다"),
            )
        }
        snapshotCoordinator.invalidateForMutation()
    }

    override suspend fun loadScheduleCalendar(tzOffsetMinutes: Int): Result<ScheduleCalendarSnapshot> =
        runSuspendCatching {
            hostRepository.requireConnectedHost()
            val response = api.getScheduleCalendar(tzOffsetMinutes = tzOffsetMinutes)
            if (response.code() == 401) throw UnauthorizedSessionException()
            val body = response.body()
            if (!response.isSuccessful || body == null) {
                val err = parseApiError(response.errorBody()?.string())
                throw IllegalStateException(
                    mapMutationError(response.code(), err?.code, err?.message, "스케줄 목록을 불러오지 못했습니다"),
                )
            }
            DeskMappers.mapScheduleCalendar(body)
        }

    override suspend fun parseNaturalLanguageSchedule(
        text: String,
        tzOffsetMinutes: Int,
    ): Result<ParsedScheduleDraft> = runSuspendCatching {
        hostRepository.requireMutableMobileScope()
        val trimmed = text.trim()
        require(trimmed.isNotEmpty()) { "스케줄 내용을 입력해 주세요" }
        val response = api.parseSchedule(
            ParseScheduleRequestDto(text = trimmed, tzOffsetMinutes = tzOffsetMinutes),
        )
        if (response.code() == 401) throw UnauthorizedSessionException()
        val body = response.body()
        if (!response.isSuccessful || body == null) {
            val err = parseApiError(response.errorBody()?.string())
            throw IllegalStateException(
                mapMutationError(response.code(), err?.code, err?.message, "스케줄 문장을 해석하지 못했습니다"),
            )
        }
        DeskMappers.mapParsedSchedule(body)
    }

    override suspend fun previewSchedule(
        request: SchedulePreviewRequest,
    ): Result<SchedulePreviewResult> = runSuspendCatching {
        val active = hostRepository.activeProfile.value ?: throw SchedulePreviewException(
            SchedulePreviewFailureKind.OFFLINE,
            "오프라인 상태라 다음 3회 미리보기를 확인할 수 없습니다. 연결 후 다시 시도해 주세요.",
        )
        if (!MobileScope.isMobileOwner(active.scope)) {
            throw SchedulePreviewException(
                SchedulePreviewFailureKind.FORBIDDEN,
                "보기만 권한에서는 다음 3회 미리보기를 조회할 수 없습니다.",
            )
        }
        val cleanTimezone = request.timezone.trim()
        if (request.timezoneRule != "local") {
            throw SchedulePreviewException(
                SchedulePreviewFailureKind.INVALID,
                "지역 시간대 규칙에서만 다음 3회 미리보기를 조회합니다.",
            )
        }
        if (cleanTimezone.isEmpty() || !isValidPreviewIanaTimezone(cleanTimezone)) {
            throw SchedulePreviewException(
                SchedulePreviewFailureKind.INVALID,
                "알 수 없는 시간대입니다. 목록에서 지역을 선택해 주세요.",
            )
        }
        val dto = buildSchedulePreviewRequestDto(request, cleanTimezone)
        val response = try {
            api.previewSchedule(dto)
        } catch (err: IOException) {
            throw SchedulePreviewException(
                SchedulePreviewFailureKind.OFFLINE,
                "오프라인 상태라 다음 3회 미리보기를 확인할 수 없습니다. 연결 후 다시 시도해 주세요.",
            )
        }
        if (response.code() == 401) throw UnauthorizedSessionException()
        if (!response.isSuccessful) {
            val code = response.code()
            val err = parseApiError(response.errorBody()?.string())
            when {
                code == 404 || code == 405 || code == 501 -> throw SchedulePreviewException(
                    SchedulePreviewFailureKind.UNSUPPORTED,
                    "현재 연결된 서버는 다음 3회 미리보기를 지원하지 않습니다. 서버를 업데이트한 뒤 확인해 주세요.",
                )
                code == 403 || err?.code in setOf("mobile_scope_denied", "mobile_readonly", "mobile_forbidden") ->
                    throw SchedulePreviewException(
                        SchedulePreviewFailureKind.FORBIDDEN,
                        "보기만 권한에서는 다음 3회 미리보기를 조회할 수 없습니다.",
                    )
                err?.code == "invalid_timezone" || err?.code == "invalid_timezone_rule" ->
                    throw SchedulePreviewException(
                        SchedulePreviewFailureKind.INVALID,
                        err.message ?: "알 수 없는 시간대입니다. 목록에서 지역을 선택해 주세요.",
                    )
                else -> throw SchedulePreviewException(
                    SchedulePreviewFailureKind.ERROR,
                    mapMutationError(code, err?.code, err?.message, "다음 3회 미리보기를 불러오지 못했습니다"),
                )
            }
        }
        val body = response.body() ?: throw SchedulePreviewException(
            SchedulePreviewFailureKind.INVALID,
            "서버 미리보기 응답이 비어 있습니다. 잠시 후 다시 시도해 주세요.",
        )
        val runs = body.nextRunsMs
        val strictlyAscending = runs.size <= 3 && runs.all { it > 0L } &&
            runs.zipWithNext().all { (prev, next) -> next > prev }
        if (body.timezoneRule != "local" || body.timezone != cleanTimezone || !strictlyAscending) {
            throw SchedulePreviewException(
                SchedulePreviewFailureKind.INVALID,
                "서버 미리보기 응답을 확인할 수 없습니다. 잠시 후 다시 시도해 주세요.",
            )
        }
        SchedulePreviewResult(
            timezoneRule = body.timezoneRule,
            timezone = body.timezone,
            nextRunsMs = runs.toImmutableList(),
        )
    }

    private fun buildSchedulePreviewRequestDto(
        request: SchedulePreviewRequest,
        cleanTimezone: String,
    ): SchedulePreviewRequestDto = when (val mode = request.scheduleMode.trim()) {
        "daily", "weekdays" -> SchedulePreviewRequestDto(
            timezoneRule = "local",
            timezone = cleanTimezone,
            scheduleMode = mode,
            timeOfDay = request.timeOfDay?.trim()?.takeIf { it.isNotEmpty() }
                ?: throw SchedulePreviewException(
                    SchedulePreviewFailureKind.INVALID,
                    "실행 시각을 확인해 주세요.",
                ),
        )
        "weekly" -> {
            val normalizedDays = request.daysOfWeek
                ?.mapNotNull { raw ->
                    val n = raw.trim().toIntOrNull()
                    if (n != null && n in 0..7) (if (n == 7) 0 else n).toString() else raw.trim().takeIf { it.isNotEmpty() }
                }
                ?.distinct()
                ?.takeIf { it.isNotEmpty() }
                ?: throw SchedulePreviewException(
                    SchedulePreviewFailureKind.INVALID,
                    "실행 요일을 하나 이상 선택해 주세요.",
                )
            SchedulePreviewRequestDto(
                timezoneRule = "local",
                timezone = cleanTimezone,
                scheduleMode = mode,
                timeOfDay = request.timeOfDay?.trim()?.takeIf { it.isNotEmpty() }
                    ?: throw SchedulePreviewException(
                        SchedulePreviewFailureKind.INVALID,
                        "실행 시각을 확인해 주세요.",
                    ),
                daysOfWeek = normalizedDays,
            )
        }
        "monthly" -> SchedulePreviewRequestDto(
            timezoneRule = "local",
            timezone = cleanTimezone,
            scheduleMode = mode,
            timeOfDay = request.timeOfDay?.trim()?.takeIf { it.isNotEmpty() }
                ?: throw SchedulePreviewException(
                    SchedulePreviewFailureKind.INVALID,
                    "실행 시각을 확인해 주세요.",
                ),
            dayOfMonth = request.dayOfMonth?.takeIf { it in 1..31 }
                ?: throw SchedulePreviewException(
                    SchedulePreviewFailureKind.INVALID,
                    "매월 실행 일자는 1부터 31 사이 숫자로 입력해 주세요.",
                ),
        )
        "interval" -> {
            val mins = request.intervalMinutes?.takeIf { it in 1..1440 }
            val hours = request.intervalHours?.takeIf { it in 1..24 }
            if ((mins == null) == (hours == null)) {
                throw SchedulePreviewException(
                    SchedulePreviewFailureKind.INVALID,
                    "반복 간격(분 1~1440 또는 시간 1~24)을 확인해 주세요.",
                )
            }
            SchedulePreviewRequestDto(
                timezoneRule = "local",
                timezone = cleanTimezone,
                scheduleMode = mode,
                intervalMinutes = mins,
                intervalHours = hours,
            )
        }
        "custom" -> SchedulePreviewRequestDto(
            timezoneRule = "local",
            timezone = cleanTimezone,
            scheduleMode = mode,
            cron = request.cron?.trim()?.takeIf { it.isNotEmpty() }
                ?: throw SchedulePreviewException(
                    SchedulePreviewFailureKind.INVALID,
                    "표현식을 확인해 주세요.",
                ),
        )
        else -> throw SchedulePreviewException(
            SchedulePreviewFailureKind.INVALID,
            "지원하지 않는 반복 방식입니다.",
        )
    }

    private fun isValidPreviewIanaTimezone(raw: String): Boolean {
        if (raw == "UTC" || raw == "Etc/UTC") return true
        val lower = raw.lowercase(java.util.Locale.ROOT)
        if (lower in PREVIEW_FORBIDDEN_LEGACY_ALIASES) return false
        if (
            raw.startsWith("+") ||
            raw.startsWith("-") ||
            lower.startsWith("utc") ||
            lower.startsWith("gmt") ||
            lower.startsWith("etc/gmt")
        ) {
            return false
        }
        return raw in java.time.ZoneId.getAvailableZoneIds() &&
            runCatching { java.time.ZoneId.of(raw) }.isSuccess
    }

    override suspend fun createRoutine(
        botId: String,
        spec: RoutineWriteSpec,
    ): Result<BotRoutineSummary> = runSuspendCatching {
        hostRepository.requireMutableMobileScope()
        val response = api.createBotRoutine(
            botId = botId,
            request = CreateBotRoutineRequestDto(
                title = spec.title.trim(),
                promptMd = spec.promptMd.trim(),
                scheduleMode = spec.scheduleMode,
                timeOfDay = spec.timeOfDay?.takeIf { it.isNotBlank() },
                daysOfWeek = spec.daysOfWeek?.takeIf { it.isNotEmpty() },
                dayOfMonth = spec.dayOfMonth,
                intervalMinutes = spec.intervalMinutes,
                intervalHours = spec.intervalHours,
                cron = spec.cron?.takeIf { it.isNotBlank() },
                timezone = spec.timezone.ifBlank { "UTC" },
                timezoneRule = spec.timezoneRule?.takeIf { it == "local" || it == "legacy" } ?: "local",
                deepDrill = spec.deepDrill,
                paused = spec.paused,
            ),
        )
        if (response.code() == 401) throw UnauthorizedSessionException()
        val body = response.body()
        if (!response.isSuccessful || body == null) {
            val err = parseApiError(response.errorBody()?.string())
            throw IllegalStateException(
                mapMutationError(response.code(), err?.code, err?.message, "스케줄을 만들지 못했습니다"),
            )
        }
        body.routine?.let { DeskMappers.mapBotRoutine(it, botId) } ?: BotRoutineSummary(
            routineId = body.routineId,
            botId = body.botId.ifBlank { botId },
            title = spec.title.trim(),
            promptMd = spec.promptMd.trim(),
            scheduleMode = spec.scheduleMode,
            timeOfDay = spec.timeOfDay,
            dayOfMonth = spec.dayOfMonth,
            intervalMinutes = spec.intervalMinutes,
            intervalHours = spec.intervalHours,
            cron = spec.cron,
            timezone = spec.timezone,
            timezoneRule = spec.timezoneRule?.takeIf { it == "local" || it == "legacy" } ?: "local",
            deepDrill = spec.deepDrill,
            paused = spec.paused,
            state = if (spec.paused) "paused" else "enabled",
        )
    }

    override suspend fun updateRoutine(
        botId: String,
        routineId: String,
        spec: RoutineWriteSpec,
    ): Result<BotRoutineSummary> = runSuspendCatching {
        hostRepository.requireMutableMobileScope()
        val response = api.patchBotRoutine(
            botId = botId,
            routineId = routineId,
            request = PatchBotRoutineRequestDto(
                paused = if (spec.includePaused) spec.paused else null,
                title = if (spec.includeMetadata) spec.title.trim() else null,
                promptMd = if (spec.includeMetadata) spec.promptMd.trim() else null,
                scheduleMode = if (spec.includeSchedule) spec.scheduleMode else null,
                timeOfDay = if (spec.includeSchedule) spec.timeOfDay?.takeIf { it.isNotBlank() } else null,
                daysOfWeek = if (spec.includeSchedule) spec.daysOfWeek?.takeIf { it.isNotEmpty() } else null,
                dayOfMonth = if (spec.includeSchedule) spec.dayOfMonth else null,
                intervalMinutes = if (spec.includeSchedule) spec.intervalMinutes else null,
                intervalHours = if (spec.includeSchedule) spec.intervalHours else null,
                cron = if (spec.includeSchedule) spec.cron?.takeIf { it.isNotBlank() } else null,
                timezone = if (spec.includeTimezone) spec.timezone.trim().takeIf { it.isNotEmpty() } else null,
                timezoneRule = if (spec.includeTimezoneRule) spec.timezoneRule?.takeIf { it == "local" || it == "legacy" } else null,
                deepDrill = if (spec.includeDeepDrill) spec.deepDrill else null,
            ),
        )
        if (response.code() == 401) throw UnauthorizedSessionException()
        val body = response.body()
        if (!response.isSuccessful || body == null) {
            val err = parseApiError(response.errorBody()?.string())
            throw IllegalStateException(
                mapMutationError(response.code(), err?.code, err?.message, "스케줄을 수정하지 못했습니다"),
            )
        }
        body.routine?.let { DeskMappers.mapBotRoutine(it, botId) } ?: BotRoutineSummary(
            routineId = body.routineId.ifBlank { routineId },
            botId = body.botId.ifBlank { botId },
            title = if (spec.includeMetadata) spec.title.trim() else body.routineId.ifBlank { routineId },
            promptMd = if (spec.includeMetadata) spec.promptMd.trim() else null,
            scheduleMode = if (spec.includeSchedule) spec.scheduleMode else null,
            timeOfDay = if (spec.includeSchedule) spec.timeOfDay else null,
            dayOfMonth = if (spec.includeSchedule) spec.dayOfMonth else null,
            intervalMinutes = if (spec.includeSchedule) spec.intervalMinutes else null,
            intervalHours = if (spec.includeSchedule) spec.intervalHours else null,
            cron = if (spec.includeSchedule) spec.cron else null,
            timezone = if (spec.includeTimezone) spec.timezone.trim().takeIf { it.isNotEmpty() } else null,
            timezoneRule = if (spec.includeTimezoneRule) spec.timezoneRule?.takeIf { it == "local" || it == "legacy" } else null,
            deepDrill = if (spec.includeDeepDrill) spec.deepDrill else false,
            paused = body.paused,
            state = body.state.ifBlank { if (body.paused) "paused" else "enabled" },
        )
    }

    override suspend fun deleteRoutine(botId: String, routineId: String): Result<Unit> = runSuspendCatching {
        hostRepository.requireMutableMobileScope()
        val response = api.deleteBotRoutine(botId = botId, routineId = routineId)
        if (response.code() == 401) throw UnauthorizedSessionException()
        if (!response.isSuccessful) {
            val err = parseApiError(response.errorBody()?.string())
            throw IllegalStateException(
                mapMutationError(response.code(), err?.code, err?.message, "스케줄을 삭제하지 못했습니다"),
            )
        }
    }

    override suspend fun runRoutineNow(botId: String, routineId: String): Result<String> = runSuspendCatching {
        hostRepository.requireMutableMobileScope()
        val response = api.runBotRoutine(
            botId = botId,
            routineId = routineId,
            request = RunBotRoutineRequestDto(),
        )
        if (response.code() == 401) throw UnauthorizedSessionException()
        val body = response.body()
        if (!response.isSuccessful || body == null) {
            val err = parseApiError(response.errorBody()?.string())
            throw IllegalStateException(
                mapMutationError(response.code(), err?.code, err?.message, "스케줄을 지금 실행하지 못했습니다"),
            )
        }
        body.runId
    }

    override suspend fun setBotExecutionMode(botId: String, executionMode: String): Result<BotSummary> =
        runSuspendCatching {
            hostRepository.requireMutableMobileScope()
            val response = api.patchBot(
                botId = botId,
                request = PatchBotRequestDto(executionMode = executionMode),
            )
            if (response.code() == 401) throw UnauthorizedSessionException()
            val botDto = response.body()?.bot
            if (!response.isSuccessful || botDto == null) {
                val err = parseApiError(response.errorBody()?.string())
                throw IllegalStateException(
                    mapMutationError(response.code(), err?.code, err?.message, "실행 모드를 변경하지 못했습니다"),
                )
            }
            snapshotCoordinator.invalidateForMutation()
            DeskMappers.mapBot(botDto)
        }

    private fun mapMutationError(
        httpCode: Int,
        code: String?,
        serverMessage: String?,
        fallback: String,
    ): String = mapInvalidDateTimeError(code) ?: when (code) {
        "mobile_scope_denied", "mobile_readonly", "mobile_forbidden" ->
            "거부 — 보기만 권한에서는 변경할 수 없습니다 ($code)"
        "desktop_owner_required" ->
            "거부 — 이 작업은 데스크톱에서만 변경할 수 있습니다 ($code)"
        "local_confirmation_required" ->
            "연결 추가·수정은 데스크톱에서만 확인할 수 있습니다 ($code)"
        "E_ESTOP", "estop_active" ->
            "전체 봇 멈춤 중이라 실행할 수 없습니다 ($code)"
        "host_boot_hold" ->
            "재개 대기 중에는 다시 켤 수 없습니다 ($code)"
        else -> serverMessage?.takeIf { it.isNotBlank() }
            ?: if (code != null) "$fallback (HTTP $httpCode · $code)" else "$fallback (HTTP $httpCode)"
    }

    private companion object {
        val PREVIEW_FORBIDDEN_LEGACY_ALIASES = setOf(
            "kst",
            "jst",
            "pst",
            "mst",
            "cst",
            "est",
            "cet",
        )
    }
}
