package com.agentflow.mobile.data.repository

import com.agentflow.mobile.core.model.ArtifactHtmlPreview
import com.agentflow.mobile.core.model.ContextHandoffException
import com.agentflow.mobile.core.model.ContextHandoffRequest
import com.agentflow.mobile.core.model.ContextHandoffResult
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.SessionAgentsException
import com.agentflow.mobile.core.model.SessionAgentsPage
import com.agentflow.mobile.core.model.SessionAgentsScope
import com.agentflow.mobile.core.model.SessionArtifactPreview
import com.agentflow.mobile.core.model.SessionArtifactSummary
import com.agentflow.mobile.core.model.SessionContextHandoffParser
import com.agentflow.mobile.core.model.SessionDiffSummary
import com.agentflow.mobile.core.model.SessionFlowSnapshot
import com.agentflow.mobile.core.model.SessionGithubLinks
import com.agentflow.mobile.core.model.SessionHtmlArtifacts
import com.agentflow.mobile.core.model.SessionHtmlPreviewError
import com.agentflow.mobile.core.model.SessionOverviewData
import com.agentflow.mobile.core.model.SessionOverviewFormatter
import com.agentflow.mobile.core.model.SessionScheduleConflictException
import com.agentflow.mobile.core.model.SessionScheduleDraft
import com.agentflow.mobile.core.model.SessionScheduleItem
import com.agentflow.mobile.core.model.SessionScheduleMutationResult
import com.agentflow.mobile.core.model.SessionSchedulesSnapshot
import com.agentflow.mobile.core.model.runSuspendCatching
import com.agentflow.mobile.core.network.api.AgentFlowApiService
import com.agentflow.mobile.core.network.dto.ContextHandoffRequestDto
import com.agentflow.mobile.core.network.dto.DiffRequestDto
import com.agentflow.mobile.core.network.dto.SessionScheduleActionRequestDto
import com.agentflow.mobile.core.network.dto.SessionScheduleConfirmDraftRequestDto
import com.agentflow.mobile.core.network.interceptor.ActiveHostEndpoint
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.data.mapper.DeskMappers
import com.agentflow.mobile.data.mapper.SessionOverviewMapper
import com.agentflow.mobile.domain.repository.HostConnectionRepository
import com.agentflow.mobile.domain.repository.SessionExpiry
import com.agentflow.mobile.domain.repository.SessionOverviewRepository
import com.agentflow.mobile.domain.repository.UnauthorizedSessionException
import com.agentflow.mobile.domain.repository.Workspace
import java.io.ByteArrayOutputStream
import java.io.IOException
import java.util.Locale
import java.util.UUID
import java.util.concurrent.ConcurrentHashMap
import javax.inject.Inject
import javax.inject.Singleton
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.async
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.withContext
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.contentOrNull

private fun HostProfile.sameHostIdentity(other: HostProfile?): Boolean =
    other != null &&
        id == other.id &&
        baseUrl == other.baseUrl &&
        environmentId == other.environmentId &&
        scope == other.scope &&
        pairedAtEpochMs == other.pairedAtEpochMs

private const val MAX_TEXT_PREVIEW_BYTES = 256 * 1024
private const val MAX_IMAGE_PREVIEW_BYTES = 5 * 1024 * 1024

private val SAFE_INLINE_IMAGE_TYPES = setOf(
    "image/png",
    "image/jpeg",
    "image/jpg",
    "image/webp",
    "image/gif",
)

private val SAFE_TEXT_MEDIA_TYPES = setOf(
    "application/json",
    "application/xml",
    "application/yaml",
    "application/x-yaml",
    "application/toml",
    "application/markdown",
    "application/x-markdown",
    "application/sql",
    "application/csv",
)

private val EMPTY_DIFF_CONFLICT_CODES = setOf(
    "session_file_evidence_unavailable",
    "everyday_session_no_git",
    "not_a_git_repo",
)

private val SAFE_TEXT_EXTENSIONS = setOf(
    "txt", "md", "markdown", "json", "jsonl", "csv", "tsv", "log", "yaml", "yml",
    "toml", "xml", "kt", "kts", "java", "rs", "ts", "tsx", "js", "jsx", "py", "swift",
    "go", "sql", "diff", "patch", "css", "html", "ini", "conf",
)

private fun isPreviewableTextMime(mime: String): Boolean =
    mime.startsWith("text/") ||
        mime in SAFE_TEXT_MEDIA_TYPES ||
        mime.endsWith("+json") ||
        mime.endsWith("+xml")

private val SCHEDULE_CONFLICT_RELOAD_CODES = setOf(
    "schedule_draft_changed",
    "schedule_revision_conflict",
    "schedule_draft_closed",
)

private data class PendingScheduleRequestKey(
    val hostIdentity: String,
    val sessionId: String,
    val action: String,
    val targetId: String,
    val expectedRevision: String,
    val payloadKey: String = "",
)

private fun HostProfile.identityKey(): String =
    listOf(id, baseUrl, environmentId.orEmpty(), scope, pairedAtEpochMs.toString()).joinToString("|")

@Singleton
class SessionOverviewRepositoryImpl internal constructor(
    private val hostRepository: HostConnectionRepository,
    private val api: AgentFlowApiService,
    private val workspace: Workspace,
    private val registry: ActiveHostRegistry,
    private val sessionExpiry: SessionExpiry,
    private val ioDispatcher: CoroutineDispatcher,
) : SessionOverviewRepository {

    private val pendingScheduleRequestIds = ConcurrentHashMap<PendingScheduleRequestKey, String>()

    @Inject
    constructor(
        hostRepository: HostConnectionRepository,
        api: AgentFlowApiService,
        workspace: Workspace,
        registry: ActiveHostRegistry,
        sessionExpiry: SessionExpiry,
    ) : this(
        hostRepository = hostRepository,
        api = api,
        workspace = workspace,
        registry = registry,
        sessionExpiry = sessionExpiry,
        ioDispatcher = Dispatchers.IO,
    )

    override suspend fun loadOverview(
        host: HostProfile,
        sessionId: String,
        previous: SessionOverviewData?,
        includeSchedules: Boolean,
    ): Result<SessionOverviewData> = runSuspendCatching {
        val id = sessionId.trim()
        if (id.isEmpty()) return@runSuspendCatching SessionOverviewData()
        val endpoint = requireMatchingEndpoint(host)
        val base = previous?.takeIf { it.sessionId == id }
        val binding = endpoint.binding
        coroutineScope {
            val flowDeferred = async {
                runSuspendCatching {
                    val response = api.getSessionFlow(binding, id)
                    when {
                        response.isSuccessful -> SessionOverviewMapper.mapFlow(response.body())
                        response.code() == 404 -> SessionFlowSnapshot()
                        else -> null
                    }
                }.getOrNull()
            }
            val artifactsDeferred = async {
                runSuspendCatching {
                    val response = api.getTurnArtifacts(binding, id, origin = "turn")
                    try {
                        when {
                            response.code() == 401 -> {
                                expireHostIfCurrent(endpoint, host)
                                throw UnauthorizedSessionException()
                            }
                            response.isSuccessful -> SessionOverviewMapper.mapArtifacts(response.body())
                            response.code() == 403 || response.code() == 404 -> emptyList()
                            else -> null
                        }
                    } finally {
                        response.errorBody()?.close()
                    }
                }
            }
            val githubDeferred = async {
                val active = hostRepository.activeProfile.value
                val githubHost = if (active != null && host.sameHostIdentity(active)) active else host
                workspace.sessionGithub(githubHost, id).getOrNull()
            }
            val diffDeferred = async {
                runSuspendCatching {
                    val response = api.getSessionDiff(id, DiffRequestDto("session"), binding)
                    when {
                        response.isSuccessful -> SessionOverviewMapper.mapDiff(response.body())
                        response.code() == 409 &&
                            parseApiError(response.errorBody()?.string())?.code in EMPTY_DIFF_CONFLICT_CODES ->
                            SessionDiffSummary()
                        else -> null
                    }
                }.getOrNull()
            }
            val schedulesDeferred = if (includeSchedules) {
                async {
                    runSuspendCatching {
                        fetchSchedules(endpoint, host, id)
                    }
                }
            } else {
                null
            }
            val flowResult = flowDeferred.await()
            val artifactsOutcome = artifactsDeferred.await()
            val githubResult = githubDeferred.await()
            val diffResult = diffDeferred.await()
            val schedulesOutcome = schedulesDeferred?.await()
            ensureEndpointUnchanged(endpoint, host)
            val artifactsFailure = artifactsOutcome.exceptionOrNull()
            if (artifactsFailure is UnauthorizedSessionException) {
                throw artifactsFailure
            }
            val schedulesFailure = schedulesOutcome?.exceptionOrNull()
            if (schedulesFailure is UnauthorizedSessionException) {
                throw schedulesFailure
            }
            val artifactsResult = artifactsOutcome.getOrNull()
            val schedulesResult = schedulesOutcome?.getOrNull()
            if (flowResult == null &&
                artifactsResult == null &&
                githubResult == null &&
                diffResult == null &&
                (!includeSchedules || schedulesResult == null)
            ) {
                throw IOException("요약 정보를 불러오지 못했어요.")
            }
            SessionOverviewData(
                sessionId = id,
                flow = flowResult ?: base?.flow ?: SessionFlowSnapshot(),
                artifacts = artifactsResult ?: base?.artifacts.orEmpty(),
                github = githubResult ?: base?.github ?: SessionGithubLinks(),
                diff = diffResult ?: base?.diff,
                schedules = when {
                    !includeSchedules -> SessionSchedulesSnapshot()
                    schedulesResult != null -> schedulesResult
                    else -> base?.schedules ?: SessionSchedulesSnapshot()
                },
                schedulesLoadError = when {
                    !includeSchedules -> null
                    schedulesResult != null -> null
                    else -> formatSchedulesLoadError(schedulesFailure)
                },
                artifactsRefreshFailed = artifactsResult == null,
            )
        }
    }

    override suspend fun loadSchedules(
        host: HostProfile,
        sessionId: String,
    ): Result<SessionSchedulesSnapshot> = runSuspendCatching {
        val id = sessionId.trim()
        if (id.isEmpty()) throw IOException("세션 정보가 비어 있어요.")
        val endpoint = requireMatchingEndpoint(host)
        withContext(ioDispatcher) {
            try {
                fetchSchedules(endpoint, host, id)
            } catch (err: Throwable) {
                if (err is UnauthorizedSessionException) throw err
                throw IOException(formatSchedulesLoadError(err))
            }
        }
    }

    override suspend fun loadArtifactPreview(
        host: HostProfile,
        artifact: SessionArtifactSummary,
    ): Result<SessionArtifactPreview> = runSuspendCatching {
        val isExec = SessionOverviewFormatter.isExecutableArtifact(
            name = artifact.name,
            mediaType = artifact.mediaType,
            kind = artifact.kind,
            serverFlag = artifact.isExecutable,
        )
        if (isExec) {
            return@runSuspendCatching SessionArtifactPreview(
                artifactId = artifact.id,
                name = artifact.name,
                mediaType = artifact.mediaType,
                unsupportedReason = "실행 파일은 보안상 휴대폰에서 바로 열지 않아요.",
            )
        }
        val endpoint = requireMatchingEndpoint(host)
        val mime = artifact.mediaType.substringBefore(';').trim().lowercase(Locale.ROOT)
        val ext = artifact.name.substringAfterLast('.', "").lowercase(Locale.ROOT)
        val isImage = mime in SAFE_INLINE_IMAGE_TYPES
        val isText = isPreviewableTextMime(mime) || (mime.isBlank() && ext in SAFE_TEXT_EXTENSIONS)
        if (!isImage && !isText) {
            return@runSuspendCatching SessionArtifactPreview(
                artifactId = artifact.id,
                name = artifact.name,
                mediaType = artifact.mediaType,
                unsupportedReason = "이 형식의 파일은 휴대폰에서 바로 미리 볼 수 없어요.",
            )
        }
        if (isImage && artifact.sizeBytes > MAX_IMAGE_PREVIEW_BYTES) {
            return@runSuspendCatching SessionArtifactPreview(
                artifactId = artifact.id,
                name = artifact.name,
                mediaType = artifact.mediaType,
                unsupportedReason = "이미지가 너무 커서 미리보기를 줄이지 못했어요.",
            )
        }
        withContext(ioDispatcher) {
            val response = api.getArtifactContent(endpoint.binding, artifact.id)
            val rawBody = response.body()
            try {
                ensureEndpointUnchanged(endpoint, host)
                if (response.code() == 401) throw UnauthorizedSessionException()
                if (!response.isSuccessful) {
                    throw IOException("결과 파일을 불러오지 못했어요 (HTTP ${response.code()}).")
                }
                val responseBody = rawBody ?: throw IOException("결과 파일 내용이 비어 있어요.")
                val rawHeaderMime = response.headers()["Content-Type"]
                    ?.substringBefore(';')
                    ?.trim()
                    ?.lowercase(Locale.ROOT)
                    .orEmpty()
                val parsedHeaderMime = responseBody.contentType()
                    ?.let { "${it.type}/${it.subtype}".lowercase(Locale.ROOT) }
                    .orEmpty()
                val headerMime = parsedHeaderMime.ifBlank { rawHeaderMime }
                val effectiveMime = headerMime.ifBlank { mime }
                if (SessionOverviewFormatter.isExecutableArtifact(
                        name = artifact.name,
                        mediaType = effectiveMime,
                        kind = artifact.kind,
                        serverFlag = artifact.isExecutable,
                    )
                ) {
                    return@withContext SessionArtifactPreview(
                        artifactId = artifact.id,
                        name = artifact.name,
                        mediaType = effectiveMime,
                        unsupportedReason = "실행 파일은 보안상 휴대폰에서 바로 열지 않아요.",
                    )
                }
                val effectiveIsImage = effectiveMime in SAFE_INLINE_IMAGE_TYPES
                val effectiveIsText = isPreviewableTextMime(effectiveMime) ||
                    (effectiveMime.isBlank() && ext in SAFE_TEXT_EXTENSIONS)
                if (!effectiveIsImage && !effectiveIsText) {
                    return@withContext SessionArtifactPreview(
                        artifactId = artifact.id,
                        name = artifact.name,
                        mediaType = effectiveMime,
                        unsupportedReason = "이 형식의 파일은 휴대폰에서 바로 미리 볼 수 없어요.",
                    )
                }
                if (effectiveIsImage && artifact.sizeBytes > MAX_IMAGE_PREVIEW_BYTES) {
                    return@withContext SessionArtifactPreview(
                        artifactId = artifact.id,
                        name = artifact.name,
                        mediaType = effectiveMime,
                        unsupportedReason = "이미지가 너무 커서 미리보기를 줄이지 못했어요.",
                    )
                }
                val limit = if (effectiveIsImage) MAX_IMAGE_PREVIEW_BYTES else MAX_TEXT_PREVIEW_BYTES
                val (bytes, truncated) = responseBody.byteStream().use { input ->
                    val out = ByteArrayOutputStream()
                    val buf = ByteArray(8192)
                    var total = 0
                    var hitLimit = false
                    while (true) {
                        val read = input.read(buf)
                        if (read <= 0) break
                        val remaining = limit - total
                        if (read > remaining) {
                            out.write(buf, 0, remaining)
                            hitLimit = true
                            break
                        }
                        out.write(buf, 0, read)
                        total += read
                    }
                    out.toByteArray() to hitLimit
                }
                ensureEndpointUnchanged(endpoint, host)
                if (effectiveIsImage) {
                    if (truncated) {
                        SessionArtifactPreview(
                            artifactId = artifact.id,
                            name = artifact.name,
                            mediaType = effectiveMime,
                            unsupportedReason = "이미지가 너무 커서 미리보기를 줄이지 못했어요.",
                        )
                    } else {
                        SessionArtifactPreview(
                            artifactId = artifact.id,
                            name = artifact.name,
                            mediaType = effectiveMime,
                            imageBytes = bytes,
                        )
                    }
                } else {
                    SessionArtifactPreview(
                        artifactId = artifact.id,
                        name = artifact.name,
                        mediaType = effectiveMime,
                        textContent = bytes.toString(Charsets.UTF_8),
                        truncated = truncated,
                    )
                }
            } finally {
                try {
                    rawBody?.close()
                } finally {
                    response.errorBody()?.close()
                }
            }
        }
    }

    override suspend fun loadArtifactHtmlPreview(
        host: HostProfile,
        artifact: SessionArtifactSummary,
        sessionId: String,
        itemId: String,
    ): Result<ArtifactHtmlPreview> = runSuspendCatching {
        val cleanSessionId = sessionId.trim()
        val cleanItemId = itemId.trim()
        if (cleanSessionId.isEmpty() ||
            cleanItemId.isEmpty() ||
            artifact.itemId != cleanItemId ||
            !SessionHtmlArtifacts.isAttributedHtmlTurnArtifact(artifact, cleanSessionId, artifact.threadId)
        ) {
            throw SessionHtmlPreviewError(
                httpStatus = null,
                errorCode = "invalid_attribution",
                message = "HTML 결과를 불러오지 못했어요.",
            )
        }
        val endpoint = requireMatchingEndpoint(host)
        withContext(ioDispatcher) {
            val response = api.getArtifactHtmlPreview(
                host = endpoint.binding,
                artifactId = artifact.id,
                view = "html-preview",
                sessionId = cleanSessionId,
                itemId = cleanItemId,
            )
            try {
                if (response.code() == 401) {
                    if (registry.snapshot() === endpoint &&
                        host.sameHostIdentity(hostRepository.activeProfile.value)
                    ) {
                        sessionExpiry.expire(host)
                    }
                    throw UnauthorizedSessionException()
                }
                ensureEndpointUnchanged(endpoint, host)
                if (!response.isSuccessful) {
                    val status = response.code()
                    val code = parseApiError(response.errorBody()?.string())?.code
                    val message = when {
                        status == 413 || code == "preview_too_large" ->
                            "파일이 커서 미리 볼 수 없어요. 데스크톱에서 원본 파일을 확인해 주세요."
                        code == "preview_changed" || code == "artifact_integrity_mismatch" ->
                            "HTML 결과가 바뀌었거나 무결성 확인에 실패해 표시하지 않았어요."
                        else -> "HTML 결과를 불러오지 못했어요."
                    }
                    throw SessionHtmlPreviewError(httpStatus = status, errorCode = code, message = message)
                }
                val parsed = SessionOverviewMapper.parseArtifactHtmlPreview(
                    obj = response.body(),
                    expectedArtifactId = artifact.id,
                    expectedSessionId = cleanSessionId,
                    expectedItemId = cleanItemId,
                ) ?: throw SessionHtmlPreviewError(
                    httpStatus = response.code(),
                    errorCode = "invalid_html_preview_payload",
                    message = "HTML 결과를 불러오지 못했어요.",
                )
                ensureEndpointUnchanged(endpoint, host)
                parsed
            } finally {
                response.errorBody()?.close()
            }
        }
    }

    override suspend fun confirmScheduleDraft(
        host: HostProfile,
        sessionId: String,
        draft: SessionScheduleDraft,
    ): Result<SessionScheduleMutationResult> {
        val cleanRevision = draft.revision.trim()
        val cleanAutonomy = draft.autonomy.trim()
        if (cleanRevision.isEmpty()) {
            return Result.failure(IllegalArgumentException("초안 버전 정보가 없어 확인할 수 없어요. 새로고침 후 다시 시도해 주세요."))
        }
        if (draft.nextRunsMs.size != 3 || draft.nextRunsMs.any { it <= 0L }) {
            return Result.failure(IllegalArgumentException("다음 실행 시각 3회를 확인하지 못해 켤 수 없어요."))
        }
        if (!SessionOverviewFormatter.isValidTimezone(draft.timezone)) {
            return Result.failure(IllegalArgumentException("시간대 정보가 올바르지 않아 켤 수 없어요."))
        }
        if (cleanAutonomy.isEmpty()) {
            return Result.failure(IllegalArgumentException("실행 권한 정보가 없어 켤 수 없어요. 새로고침 후 다시 시도해 주세요."))
        }
        val payloadKey = "${draft.nextRunsMs.joinToString(",")}|$cleanAutonomy"
        return mutateSchedule(
            host = host,
            sessionId = sessionId,
            action = "confirm_draft",
            targetId = draft.id,
            expectedRevision = cleanRevision,
            payloadKey = payloadKey,
        ) { binding, cleanId, reqId ->
            api.confirmSessionScheduleDraft(
                host = binding,
                sessionId = cleanId,
                draftId = draft.id,
                request = SessionScheduleConfirmDraftRequestDto(
                    requestId = reqId,
                    expectedRevision = cleanRevision,
                    confirmedNextRunsMs = draft.nextRunsMs,
                    confirmedAutonomy = cleanAutonomy,
                ),
            )
        }
    }

    override suspend fun cancelScheduleDraft(
        host: HostProfile,
        sessionId: String,
        draft: SessionScheduleDraft,
    ): Result<SessionScheduleMutationResult> {
        val cleanRevision = draft.revision.trim()
        if (cleanRevision.isEmpty()) {
            return Result.failure(IllegalArgumentException("초안 버전 정보가 없어 취소할 수 없어요."))
        }
        return mutateSchedule(
            host = host,
            sessionId = sessionId,
            action = "cancel_draft",
            targetId = draft.id,
            expectedRevision = cleanRevision,
        ) { binding, cleanId, reqId ->
            api.cancelSessionScheduleDraft(
                host = binding,
                sessionId = cleanId,
                draftId = draft.id,
                request = SessionScheduleActionRequestDto(
                    requestId = reqId,
                    expectedRevision = cleanRevision,
                ),
            )
        }
    }

    override suspend fun pauseSchedule(
        host: HostProfile,
        sessionId: String,
        schedule: SessionScheduleItem,
    ): Result<SessionScheduleMutationResult> {
        val cleanRevision = schedule.revision.trim()
        if (cleanRevision.isEmpty()) {
            return Result.failure(IllegalArgumentException("예약 버전 정보가 없어 일시정지할 수 없어요."))
        }
        return mutateSchedule(
            host = host,
            sessionId = sessionId,
            action = "pause_schedule",
            targetId = schedule.id,
            expectedRevision = cleanRevision,
        ) { binding, cleanId, reqId ->
            api.pauseSessionSchedule(
                host = binding,
                sessionId = cleanId,
                scheduleId = schedule.id,
                request = SessionScheduleActionRequestDto(
                    requestId = reqId,
                    expectedRevision = cleanRevision,
                ),
            )
        }
    }

    override suspend fun resumeSchedule(
        host: HostProfile,
        sessionId: String,
        schedule: SessionScheduleItem,
    ): Result<SessionScheduleMutationResult> {
        val cleanRevision = schedule.revision.trim()
        if (cleanRevision.isEmpty()) {
            return Result.failure(IllegalArgumentException("예약 버전 정보가 없어 다시 켤 수 없어요."))
        }
        return mutateSchedule(
            host = host,
            sessionId = sessionId,
            action = "resume_schedule",
            targetId = schedule.id,
            expectedRevision = cleanRevision,
        ) { binding, cleanId, reqId ->
            api.resumeSessionSchedule(
                host = binding,
                sessionId = cleanId,
                scheduleId = schedule.id,
                request = SessionScheduleActionRequestDto(
                    requestId = reqId,
                    expectedRevision = cleanRevision,
                ),
            )
        }
    }

    override suspend fun runScheduleNow(
        host: HostProfile,
        sessionId: String,
        schedule: SessionScheduleItem,
    ): Result<SessionScheduleMutationResult> {
        val cleanRevision = schedule.revision.trim()
        if (cleanRevision.isEmpty()) {
            return Result.failure(IllegalArgumentException("예약 버전 정보가 없어 지금 실행할 수 없어요."))
        }
        return mutateSchedule(
            host = host,
            sessionId = sessionId,
            action = "run_schedule",
            targetId = schedule.id,
            expectedRevision = cleanRevision,
            inspectRunDecision = true,
        ) { binding, cleanId, reqId ->
            api.runSessionScheduleNow(
                host = binding,
                sessionId = cleanId,
                scheduleId = schedule.id,
                request = SessionScheduleActionRequestDto(
                    requestId = reqId,
                    expectedRevision = cleanRevision,
                ),
            )
        }
    }

    override suspend fun deleteSchedule(
        host: HostProfile,
        sessionId: String,
        schedule: SessionScheduleItem,
    ): Result<SessionScheduleMutationResult> {
        val cleanRevision = schedule.revision.trim()
        if (cleanRevision.isEmpty()) {
            return Result.failure(IllegalArgumentException("예약 버전 정보가 없어 삭제할 수 없어요."))
        }
        return mutateSchedule(
            host = host,
            sessionId = sessionId,
            action = "delete_schedule",
            targetId = schedule.id,
            expectedRevision = cleanRevision,
        ) { binding, cleanId, reqId ->
            api.deleteSessionSchedule(
                host = binding,
                sessionId = cleanId,
                scheduleId = schedule.id,
                request = SessionScheduleActionRequestDto(
                    requestId = reqId,
                    expectedRevision = cleanRevision,
                ),
            )
        }
    }

    private suspend fun fetchSchedules(
        endpoint: ActiveHostEndpoint,
        host: HostProfile,
        sessionId: String,
    ): SessionSchedulesSnapshot {
        val response = api.getSessionSchedules(endpoint.binding, sessionId)
        try {
            if (response.code() == 401) {
                expireHostIfCurrent(endpoint, host)
                throw UnauthorizedSessionException()
            }
            ensureEndpointUnchanged(endpoint, host)
            if (!response.isSuccessful) {
                val apiError = parseApiError(response.errorBody()?.string())
                val code = response.code()
                val fallback = when (code) {
                    403 -> "스레드 자동화를 볼 권한이 없어요."
                    404 -> "대화 또는 예약 정보를 찾지 못했어요."
                    405, 501 -> "현재 서버 버전에서는 스레드 자동화를 지원하지 않아요."
                    503 -> "컴퓨터에서 스레드 자동화 기능이 꺼져 있거나 사용할 수 없어요."
                    else -> "스레드 자동화 목록을 불러오지 못했어요 (HTTP $code)."
                }
                throw IOException(apiError?.message?.takeIf { it.isNotBlank() } ?: fallback)
            }
            val body = response.body() ?: throw IOException("스레드 자동화 응답이 비어 있어요.")
            return SessionOverviewMapper.mapSchedules(body)
        } finally {
            response.errorBody()?.close()
        }
    }

    private fun formatSchedulesLoadError(failure: Throwable?): String =
        SessionOverviewFormatter.sanitizeScheduleErrorMessage(
            raw = failure?.message,
            fallback = "네트워크 오류로 스레드 자동화 목록을 불러오지 못했어요.",
        )

    private fun expireHostIfCurrent(endpoint: ActiveHostEndpoint, host: HostProfile) {
        if (registry.snapshot() === endpoint &&
            host.sameHostIdentity(hostRepository.activeProfile.value)
        ) {
            sessionExpiry.expire(host)
        }
    }

    private fun extractRunRejectionNotice(body: JsonObject?): String? {
        val runObj = body?.get("run") as? JsonObject ?: return null
        val decision = (runObj["decision"] as? JsonPrimitive)?.contentOrNull?.trim()?.lowercase(Locale.ROOT).orEmpty()
        if (decision != "rejected" && decision != "held" && decision != "skipped") return null
        val reason = (runObj["reason"] as? JsonPrimitive)?.contentOrNull?.trim()
        return SessionOverviewFormatter.formatScheduleRunRejectionReason(reason)
    }

    override suspend fun loadSessionAgents(
        host: HostProfile,
        sessionId: String,
        scope: SessionAgentsScope,
        limit: Int,
        cursor: String?,
    ): Result<SessionAgentsPage> = runSuspendCatching {
        val cleanId = sessionId.trim()
        if (cleanId.isEmpty()) throw IOException("세션 정보가 비어 있어요.")
        val endpoint = requireMatchingEndpoint(host)
        val safeLimit = limit.coerceIn(1, 100)
        val cleanCursor = cursor?.trim()?.takeIf { it.isNotEmpty() }
        withContext(ioDispatcher) {
            val response = api.getSessionAgents(
                host = endpoint.binding,
                sessionId = cleanId,
                scope = scope.wire,
                limit = safeLimit,
                cursor = cleanCursor,
            )
            try {
                if (response.code() == 401) {
                    if (registry.snapshot() === endpoint &&
                        host.sameHostIdentity(hostRepository.activeProfile.value)
                    ) {
                        sessionExpiry.expire(host)
                    }
                    throw UnauthorizedSessionException()
                }
                ensureEndpointUnchanged(endpoint, host)
                if (!response.isSuccessful) {
                    val detail = parseApiError(response.errorBody()?.string())
                    val code = detail?.code?.trim()?.lowercase()?.takeIf { it.isNotEmpty() }
                    val message = when {
                        response.code() == 409 && code == "agents_cursor_stale" ->
                            "목록이 바뀌어 처음부터 다시 불러와야 해요."
                        response.code() == 400 && code == "invalid_cursor" ->
                            "이전 페이지 위치가 만료되었어요. 처음부터 다시 불러와 주세요."
                        response.code() == 503 && code == "capability_unavailable" ->
                            "이 서버에서는 에이전트 목록을 지원하지 않아요."
                        response.code() == 404 ->
                            "대화를 찾지 못했어요."
                        else -> detail?.message?.trim()?.takeIf { it.isNotEmpty() }
                            ?: "에이전트 목록을 불러오지 못했어요 (HTTP ${response.code()})."
                    }
                    throw SessionAgentsException(
                        httpStatus = response.code(),
                        errorCode = code,
                        message = message,
                    )
                }
                val body = response.body() ?: throw SessionAgentsException(
                    httpStatus = response.code(),
                    errorCode = "empty_response",
                    message = "에이전트 목록 응답이 비어 있어요.",
                )
                SessionOverviewMapper.mapSessionAgents(body)
            } finally {
                response.errorBody()?.close()
            }
        }
    }

    override suspend fun contextHandoff(
        host: HostProfile,
        sessionId: String,
        request: ContextHandoffRequest,
    ): Result<ContextHandoffResult> = runSuspendCatching {
        val cleanId = sessionId.trim()
        val cleanProvider = request.provider.trim()
        if (cleanId.isEmpty() || cleanProvider.isEmpty()) {
            throw ContextHandoffException(
                httpStatus = 400,
                errorCode = "invalid_request",
                message = "전환할 대화 또는 프로바이더 정보가 비어 있어요.",
            )
        }
        if (!MobileScope.isMobileOwner(host.scope)) {
            throw ContextHandoffException(
                httpStatus = 403,
                errorCode = "readonly_forbidden",
                message = SessionContextHandoffParser.errorMessageKo(403, "readonly_forbidden"),
            )
        }
        val endpoint = requireMatchingEndpoint(host)
        val cleanAccountId = request.accountId?.trim()?.takeIf { it.isNotEmpty() }
        val accountIdJson: JsonElement? = when {
            cleanAccountId != null -> JsonPrimitive(cleanAccountId)
            request.clearAccount -> JsonNull
            else -> null
        }
        val dto = ContextHandoffRequestDto(
            provider = cleanProvider,
            model = request.model?.trim()?.takeIf { it.isNotEmpty() },
            accountId = accountIdJson,
            effort = request.effort?.trim()?.takeIf { it.isNotEmpty() },
            note = request.note?.takeIf { it.isNotBlank() },
        )
        withContext(ioDispatcher) {
            val response = api.contextHandoffSession(
                host = endpoint.binding,
                sessionId = cleanId,
                request = dto,
            )
            try {
                if (response.code() == 401) {
                    if (registry.snapshot() === endpoint &&
                        host.sameHostIdentity(hostRepository.activeProfile.value)
                    ) {
                        sessionExpiry.expire(host)
                    }
                    throw UnauthorizedSessionException()
                }
                ensureEndpointUnchanged(endpoint, host)
                if (!response.isSuccessful) {
                    val detail = parseApiError(response.errorBody()?.string())
                    val code = detail?.code?.trim()?.lowercase()?.takeIf { it.isNotEmpty() }
                    throw ContextHandoffException(
                        httpStatus = response.code(),
                        errorCode = code,
                        message = SessionContextHandoffParser.errorMessageKo(
                            httpStatus = response.code(),
                            errorCode = code,
                            serverMessage = detail?.message,
                        ),
                    )
                }
                val body = response.body() ?: throw ContextHandoffException(
                    httpStatus = response.code(),
                    errorCode = "empty_response",
                    message = "컨텍스트 인계 응답이 비어 있어요.",
                )
                val mappedHandoff = DeskMappers.mapContextHandoff(body.contextHandoff)
                    ?: DeskMappers.mapContextHandoff(body.session?.contextHandoff)
                    ?: throw ContextHandoffException(
                        httpStatus = response.code(),
                        errorCode = "invalid_response",
                        message = "컨텍스트 인계 결과를 해석하지 못했어요.",
                    )
                val mappedSession = body.session?.let { DeskMappers.mapProjectSession(it) }
                    ?.let { session ->
                        if (session.contextHandoff == null) session.copy(contextHandoff = mappedHandoff) else session
                    }
                    ?: throw ContextHandoffException(
                        httpStatus = response.code(),
                        errorCode = "invalid_response",
                        message = "갱신된 대화 정보를 받지 못했어요.",
                    )
                val mappedNotice = DeskMappers.mapContextHandoffNoticeItem(
                    element = body.item,
                    fallbackSessionId = cleanId,
                    fallbackHandoff = mappedHandoff,
                )
                ContextHandoffResult(
                    session = mappedSession,
                    contextHandoff = mappedHandoff,
                    noticeMessage = mappedNotice,
                )
            } finally {
                response.errorBody()?.close()
            }
        }
    }

    private suspend fun mutateSchedule(
        host: HostProfile,
        sessionId: String,
        action: String,
        targetId: String,
        expectedRevision: String,
        payloadKey: String = "",
        inspectRunDecision: Boolean = false,
        call: suspend (com.agentflow.mobile.core.network.interceptor.HostBinding, String, String) -> retrofit2.Response<JsonObject>,
    ): Result<SessionScheduleMutationResult> = runSuspendCatching {
        val cleanId = sessionId.trim()
        if (cleanId.isEmpty()) throw IOException("세션 정보가 비어 있어요.")
        val endpoint = requireMatchingEndpoint(host)
        val requestKey = PendingScheduleRequestKey(
            hostIdentity = host.identityKey(),
            sessionId = cleanId,
            action = action,
            targetId = targetId,
            expectedRevision = expectedRevision,
            payloadKey = payloadKey,
        )
        val reqId = pendingScheduleRequestIds.computeIfAbsent(requestKey) {
            "and-sched-${UUID.randomUUID()}"
        }
        withContext(ioDispatcher) {
            val response = try {
                call(endpoint.binding, cleanId, reqId)
            } catch (err: Throwable) {
                if (err is UnauthorizedSessionException) throw err
                throw IOException(
                    SessionOverviewFormatter.sanitizeScheduleErrorMessage(
                        raw = err.message,
                        fallback = "네트워크 오류로 자동화 요청을 처리하지 못했어요. 다시 시도해 주세요.",
                    ),
                )
            }
            val runRejectionNotice: String?
            try {
                if (response.code() == 401) {
                    pendingScheduleRequestIds.remove(requestKey)
                    expireHostIfCurrent(endpoint, host)
                    throw UnauthorizedSessionException()
                }
                ensureEndpointUnchanged(endpoint, host)
                if (!response.isSuccessful) {
                    val statusCode = response.code()
                    val rawError = response.errorBody()?.string()
                    val apiError = parseApiError(rawError)
                    val errorCode = apiError?.code?.trim()?.lowercase(Locale.ROOT).orEmpty()
                    if (statusCode in 400..499 && statusCode != 408 && statusCode != 429) {
                        pendingScheduleRequestIds.remove(requestKey)
                    }
                    if (statusCode == 409 && errorCode in SCHEDULE_CONFLICT_RELOAD_CODES) {
                        val reloadOutcome = runSuspendCatching { fetchSchedules(endpoint, host, cleanId) }
                        if (reloadOutcome.exceptionOrNull() is UnauthorizedSessionException) {
                            throw reloadOutcome.exceptionOrNull()!!
                        }
                        val conflictMessage = apiError?.message?.takeIf { it.isNotBlank() }
                            ?: when (errorCode) {
                                "schedule_draft_changed" -> "실행 시각이나 권한이 바뀌어 최신 정보로 새로고침했어요. 다시 확인해 주세요."
                                "schedule_draft_closed" -> "이미 처리된 예약 초안이에요. 최신 목록을 확인해 주세요."
                                else -> "다른 곳에서 예약이 바뀌어 최신 정보로 새로고침했어요. 다시 확인해 주세요."
                            }
                        throw SessionScheduleConflictException(
                            errorCode = errorCode,
                            refreshedSnapshot = reloadOutcome.getOrNull(),
                            message = conflictMessage,
                        )
                    }
                    throw IOException(
                        apiError?.message?.takeIf { it.isNotBlank() }
                            ?: "자동화 요청을 처리하지 못했어요 (HTTP $statusCode).",
                    )
                }
                pendingScheduleRequestIds.remove(requestKey)
                runRejectionNotice = if (inspectRunDecision) extractRunRejectionNotice(response.body()) else null
            } finally {
                response.errorBody()?.close()
            }
            val reloadOutcome = runSuspendCatching { fetchSchedules(endpoint, host, cleanId) }
            val reloadFailure = reloadOutcome.exceptionOrNull()
            if (reloadFailure is UnauthorizedSessionException) {
                throw reloadFailure
            }
            val reloadedSnapshot = reloadOutcome.getOrNull()
            if (reloadedSnapshot != null) {
                SessionScheduleMutationResult(
                    snapshot = reloadedSnapshot,
                    noticeTitle = if (runRejectionNotice != null) "지금 실행하지 못했어요" else null,
                    noticeMessage = runRejectionNotice,
                    isErrorNotice = runRejectionNotice != null,
                    reloadFailed = false,
                )
            } else {
                val reloadMessage = if (runRejectionNotice != null) {
                    "최신 예약 목록을 다시 불러오지 못했어요. 다시 시도해 새로고침해 주세요."
                } else {
                    "요청은 서버에 반영됐지만 최신 목록을 다시 불러오지 못했어요. 다시 시도해 새로고침해 주세요."
                }
                SessionScheduleMutationResult(
                    snapshot = null,
                    noticeTitle = if (runRejectionNotice != null) "지금 실행하지 못했어요" else null,
                    noticeMessage = runRejectionNotice,
                    isErrorNotice = runRejectionNotice != null,
                    reloadFailed = true,
                    reloadErrorMessage = reloadMessage,
                )
            }
        }
    }

    private fun requireMatchingEndpoint(host: HostProfile): ActiveHostEndpoint {
        val endpoint = registry.snapshot()
        val active = hostRepository.activeProfile.value
        if (endpoint == null ||
            endpoint.isRevoked ||
            endpoint.baseUrl != host.baseUrl ||
            !host.sameHostIdentity(active) ||
            sessionExpiry.isExpired(host)
        ) {
            if (endpoint?.isRevoked == true || sessionExpiry.isExpired(host)) {
                throw UnauthorizedSessionException()
            }
            throw IOException("연결된 실행 컴퓨터가 바뀌었어요.")
        }
        return endpoint
    }

    private fun ensureEndpointUnchanged(endpoint: ActiveHostEndpoint, host: HostProfile) {
        if (endpoint.isRevoked || sessionExpiry.isExpired(host)) {
            throw UnauthorizedSessionException()
        }
        if (registry.snapshot() !== endpoint || !host.sameHostIdentity(hostRepository.activeProfile.value)) {
            throw IOException("연결된 실행 컴퓨터가 바뀌었어요.")
        }
    }
}
