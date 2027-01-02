package com.agentflow.mobile.data.repository

import com.agentflow.mobile.core.model.ArtifactHtmlPreview
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.SessionArtifactPreview
import com.agentflow.mobile.core.model.SessionArtifactSummary
import com.agentflow.mobile.core.model.SessionDiffSummary
import com.agentflow.mobile.core.model.SessionFlowSnapshot
import com.agentflow.mobile.core.model.SessionGithubLinks
import com.agentflow.mobile.core.model.SessionHtmlArtifacts
import com.agentflow.mobile.core.model.SessionHtmlPreviewError
import com.agentflow.mobile.core.model.SessionOverviewData
import com.agentflow.mobile.core.model.SessionOverviewFormatter
import com.agentflow.mobile.core.model.SessionScheduleDraft
import com.agentflow.mobile.core.model.SessionScheduleItem
import com.agentflow.mobile.core.model.SessionSchedulesSnapshot
import com.agentflow.mobile.core.model.runSuspendCatching
import com.agentflow.mobile.core.network.api.AgentFlowApiService
import com.agentflow.mobile.core.network.dto.DiffRequestDto
import com.agentflow.mobile.core.network.dto.SessionScheduleActionRequestDto
import com.agentflow.mobile.core.network.dto.SessionScheduleConfirmDraftRequestDto
import com.agentflow.mobile.core.network.interceptor.ActiveHostEndpoint
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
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
import javax.inject.Inject
import javax.inject.Singleton
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.async
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.withContext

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

@Singleton
class SessionOverviewRepositoryImpl internal constructor(
    private val hostRepository: HostConnectionRepository,
    private val api: AgentFlowApiService,
    private val workspace: Workspace,
    private val registry: ActiveHostRegistry,
    private val sessionExpiry: SessionExpiry,
    private val ioDispatcher: CoroutineDispatcher,
) : SessionOverviewRepository {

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
                                if (registry.snapshot() === endpoint &&
                                    host.sameHostIdentity(hostRepository.activeProfile.value)
                                ) {
                                    sessionExpiry.expire(host)
                                }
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
            val schedulesDeferred = async {
                runSuspendCatching {
                    val response = api.getSessionSchedules(binding, id)
                    try {
                        when {
                            response.isSuccessful -> SessionOverviewMapper.mapSchedules(response.body())
                            response.code() == 403 || response.code() == 404 || response.code() == 405 || response.code() == 501 ->
                                SessionSchedulesSnapshot()
                            else -> null
                        }
                    } finally {
                        response.errorBody()?.close()
                    }
                }.getOrNull()
            }
            val flowResult = flowDeferred.await()
            val artifactsOutcome = artifactsDeferred.await()
            val githubResult = githubDeferred.await()
            val diffResult = diffDeferred.await()
            val schedulesResult = schedulesDeferred.await()
            ensureEndpointUnchanged(endpoint, host)
            val artifactsFailure = artifactsOutcome.exceptionOrNull()
            if (artifactsFailure is UnauthorizedSessionException) {
                throw artifactsFailure
            }
            val artifactsResult = artifactsOutcome.getOrNull()
            if (flowResult == null && artifactsResult == null && githubResult == null && diffResult == null && schedulesResult == null) {
                throw IOException("요약 정보를 불러오지 못했어요.")
            }
            SessionOverviewData(
                sessionId = id,
                flow = flowResult ?: base?.flow ?: SessionFlowSnapshot(),
                artifacts = artifactsResult ?: base?.artifacts.orEmpty(),
                github = githubResult ?: base?.github ?: SessionGithubLinks(),
                diff = diffResult ?: base?.diff,
                schedules = schedulesResult ?: base?.schedules ?: SessionSchedulesSnapshot(),
                artifactsRefreshFailed = artifactsResult == null,
            )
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
    ): Result<SessionSchedulesSnapshot> = mutateSchedule(host, sessionId) { binding, cleanId, reqId ->
        api.confirmSessionScheduleDraft(
            host = binding,
            sessionId = cleanId,
            draftId = draft.id,
            request = SessionScheduleConfirmDraftRequestDto(
                requestId = reqId,
                expectedRevision = draft.revision,
                confirmedNextRunsMs = draft.nextRunsMs,
                confirmedAutonomy = draft.autonomy.ifBlank { "auto" },
            ),
        )
    }

    override suspend fun cancelScheduleDraft(
        host: HostProfile,
        sessionId: String,
        draft: SessionScheduleDraft,
    ): Result<SessionSchedulesSnapshot> = mutateSchedule(host, sessionId) { binding, cleanId, reqId ->
        api.cancelSessionScheduleDraft(
            host = binding,
            sessionId = cleanId,
            draftId = draft.id,
            request = SessionScheduleActionRequestDto(
                requestId = reqId,
                expectedRevision = draft.revision,
            ),
        )
    }

    override suspend fun pauseSchedule(
        host: HostProfile,
        sessionId: String,
        schedule: SessionScheduleItem,
    ): Result<SessionSchedulesSnapshot> = mutateSchedule(host, sessionId) { binding, cleanId, reqId ->
        api.pauseSessionSchedule(
            host = binding,
            sessionId = cleanId,
            scheduleId = schedule.id,
            request = SessionScheduleActionRequestDto(
                requestId = reqId,
                expectedRevision = schedule.revision,
            ),
        )
    }

    override suspend fun resumeSchedule(
        host: HostProfile,
        sessionId: String,
        schedule: SessionScheduleItem,
    ): Result<SessionSchedulesSnapshot> = mutateSchedule(host, sessionId) { binding, cleanId, reqId ->
        api.resumeSessionSchedule(
            host = binding,
            sessionId = cleanId,
            scheduleId = schedule.id,
            request = SessionScheduleActionRequestDto(
                requestId = reqId,
                expectedRevision = schedule.revision,
            ),
        )
    }

    override suspend fun runScheduleNow(
        host: HostProfile,
        sessionId: String,
        schedule: SessionScheduleItem,
    ): Result<SessionSchedulesSnapshot> = mutateSchedule(host, sessionId) { binding, cleanId, reqId ->
        api.runSessionScheduleNow(
            host = binding,
            sessionId = cleanId,
            scheduleId = schedule.id,
            request = SessionScheduleActionRequestDto(
                requestId = reqId,
                expectedRevision = schedule.revision,
            ),
        )
    }

    private suspend fun mutateSchedule(
        host: HostProfile,
        sessionId: String,
        call: suspend (com.agentflow.mobile.core.network.interceptor.HostBinding, String, String) -> retrofit2.Response<kotlinx.serialization.json.JsonObject>,
    ): Result<SessionSchedulesSnapshot> = runSuspendCatching {
        val cleanId = sessionId.trim()
        if (cleanId.isEmpty()) throw IOException("세션 정보가 비어 있어요.")
        val endpoint = requireMatchingEndpoint(host)
        val reqId = "and-sched-${UUID.randomUUID()}"
        withContext(ioDispatcher) {
            val response = call(endpoint.binding, cleanId, reqId)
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
                    val serverMsg = parseApiError(response.errorBody()?.string())?.message
                    throw IOException(serverMsg?.takeIf { it.isNotBlank() } ?: "자동화 요청을 처리하지 못했어요 (HTTP ${response.code()}).")
                }
            } finally {
                response.errorBody()?.close()
            }
            val reloaded = api.getSessionSchedules(endpoint.binding, cleanId)
            try {
                if (reloaded.code() == 401) throw UnauthorizedSessionException()
                ensureEndpointUnchanged(endpoint, host)
                if (!reloaded.isSuccessful) {
                    throw IOException("자동화 상태를 다시 불러오지 못했어요.")
                }
                SessionOverviewMapper.mapSchedules(reloaded.body())
            } finally {
                reloaded.errorBody()?.close()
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
