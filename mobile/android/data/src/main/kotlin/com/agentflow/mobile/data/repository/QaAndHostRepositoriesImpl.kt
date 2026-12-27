package com.agentflow.mobile.data.repository

import android.content.Context
import com.agentflow.mobile.core.model.EvidenceImage
import com.agentflow.mobile.core.model.HostResumeResult
import com.agentflow.mobile.core.model.HostStatus
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.QaArtifact
import com.agentflow.mobile.core.model.QaAttempt
import com.agentflow.mobile.core.model.QaNode
import com.agentflow.mobile.core.model.QaPlatform
import com.agentflow.mobile.core.model.QaRequest
import com.agentflow.mobile.core.model.QaResumeAnchor
import com.agentflow.mobile.core.model.runSuspendCatching
import com.agentflow.mobile.core.network.api.AgentFlowApiService
import com.agentflow.mobile.core.network.dto.EmptyJsonBodyDto
import com.agentflow.mobile.core.network.dto.QaApproveRequestDto
import com.agentflow.mobile.data.mapper.DeskMappers
import com.agentflow.mobile.domain.repository.HostConnectionRepository
import com.agentflow.mobile.domain.repository.HostModeRepository
import com.agentflow.mobile.domain.repository.HostNotConnectedException
import com.agentflow.mobile.domain.repository.QaRepository
import com.agentflow.mobile.domain.repository.QaResumeStore
import com.agentflow.mobile.domain.repository.UnauthorizedSessionException
import dagger.hilt.android.qualifiers.ApplicationContext
import java.security.MessageDigest
import javax.inject.Inject
import javax.inject.Singleton
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.serialization.json.Json

@Singleton
class HostModeRepositoryImpl @Inject constructor(
    private val hostRepository: HostConnectionRepository,
    private val api: AgentFlowApiService,
) : HostModeRepository {

    override suspend fun fetchStatus(): Result<HostStatus> = runSuspendCatching {
        if (hostRepository.activeProfile.value == null) throw HostNotConnectedException()
        val response = api.getHostStatus()
        if (response.code() == 401) throw UnauthorizedSessionException()
        val body = response.body()
        if (!response.isSuccessful || body == null) {
            val code = parseApiError(response.errorBody()?.string())?.code
            throw IllegalStateException(
                "호스트 상태 조회 실패 (HTTP ${response.code()}${code?.let { " · $it" }.orEmpty()})",
            )
        }
        DeskMappers.mapHostStatus(body)
    }

    override suspend fun resume(): Result<HostResumeResult> = runSuspendCatching {
        val active = hostRepository.activeProfile.value ?: throw HostNotConnectedException()
        if (!MobileScope.isMobileOwner(active.scope)) {
            throw IllegalStateException("거부 — 읽기 전용 모바일 세션에서는 호스트를 재개할 수 없습니다 (mobile_scope_denied)")
        }
        val response = api.resumeHost(EmptyJsonBodyDto())
        if (response.code() == 401) throw UnauthorizedSessionException()
        val body = response.body()
        if (response.isSuccessful && body != null) {
            return@runSuspendCatching DeskMappers.mapHostResume(body)
        }
        val error = parseApiError(response.errorBody()?.string())
        val code = error?.code
        val message = when (code) {
            "mobile_scope_denied", "mobile_readonly" ->
                "거부 — 읽기 전용 모바일 세션에서는 호스트를 재개할 수 없습니다 ($code)"
            "host_resume_forbidden" ->
                "거부 — 격리 또는 복원 인수 중에는 재개할 수 없습니다. VM에서 adopt 절차를 완료하세요 ($code)"
            else -> if (response.code() == 403) {
                "거부 — 호스트 재개 권한이 없습니다 (HTTP 403${code?.let { " · $it" }.orEmpty()})"
            } else {
                "호스트 재개 요청 실패 (HTTP ${response.code()}${code?.let { " · $it" }.orEmpty()})"
            }
        }
        throw IllegalStateException(message)
    }
}

@Singleton
class QaRepositoryImpl @Inject constructor(
    private val hostRepository: HostConnectionRepository,
    private val api: AgentFlowApiService,
) : QaRepository {

    override suspend fun listRequests(projectId: String?, afRun: String?): Result<List<QaRequest>> = runSuspendCatching {
        requireHost()
        val response = api.getQaRequests(projectId = projectId, afRun = afRun)
        if (response.code() == 401) throw UnauthorizedSessionException()
        val body = response.body()
        if (!response.isSuccessful || body == null) {
            throw IllegalStateException(qaError("QA 요청 목록 조회 실패", response.code(), response.errorBody()?.string()))
        }
        body.requests.map(DeskMappers::mapQaRequest)
    }

    override suspend fun getRequest(requestId: String): Result<QaRequest> = runSuspendCatching {
        requireHost()
        val response = api.getQaRequest(requestId)
        if (response.code() == 401) throw UnauthorizedSessionException()
        val body = response.body()
        if (!response.isSuccessful || body == null) {
            throw IllegalStateException(qaError("QA 요청 조회 실패", response.code(), response.errorBody()?.string()))
        }
        DeskMappers.mapQaRequest(body)
    }

    override suspend fun approveRequest(requestId: String, expectedPayloadSha256: String): Result<QaRequest> =
        runSuspendCatching {
            requireMobileOwner("QA 승인")
            val response = api.approveQaRequest(requestId, QaApproveRequestDto(expectedPayloadSha256))
            if (response.code() == 401) throw UnauthorizedSessionException()
            val body = response.body()
            if (!response.isSuccessful || body == null) {
                throw IllegalStateException(qaError("QA 승인 실패", response.code(), response.errorBody()?.string()))
            }
            DeskMappers.mapQaRequest(body)
        }

    override suspend fun discardRequest(requestId: String): Result<QaRequest> =
        runSuspendCatching {
            requireMobileOwner("QA 초안 버리기")
            val response = api.discardQaRequest(requestId, EmptyJsonBodyDto())
            if (response.code() == 401) throw UnauthorizedSessionException()
            val body = response.body()
            if (!response.isSuccessful || body == null) {
                throw IllegalStateException(qaError("QA 초안 버리기 실패", response.code(), response.errorBody()?.string()))
            }
            DeskMappers.mapQaRequest(body)
        }

    override suspend fun cancelAttempt(requestId: String, platform: QaPlatform, attempt: Int): Result<QaAttempt> =
        runSuspendCatching {
            requireMobileOwner("QA 취소")
            val response = api.cancelQaAttempt(requestId, platform.wire, attempt, EmptyJsonBodyDto())
            if (response.code() == 401) throw UnauthorizedSessionException()
            val body = response.body()
            if (!response.isSuccessful || body == null) {
                throw IllegalStateException(qaError("QA 취소 요청 실패", response.code(), response.errorBody()?.string()))
            }
            DeskMappers.mapQaAttempt(body, requestId)
        }

    override suspend fun rerunPlatform(requestId: String, platform: QaPlatform): Result<QaAttempt> =
        runSuspendCatching {
            requireMobileOwner("QA 다시 실행")
            val response = api.rerunQaPlatform(requestId, platform.wire, EmptyJsonBodyDto())
            if (response.code() == 401) throw UnauthorizedSessionException()
            val body = response.body()
            if (!response.isSuccessful || body == null) {
                throw IllegalStateException(qaError("QA 다시 실행 실패", response.code(), response.errorBody()?.string()))
            }
            DeskMappers.mapQaAttempt(body, requestId)
        }

    override suspend fun downloadArtifact(
        requestId: String,
        platform: QaPlatform,
        attempt: Int,
        artifact: QaArtifact,
    ): Result<EvidenceImage> = runSuspendCatching {
        requireHost()
        val response = api.downloadQaArtifact(requestId, platform.wire, attempt, artifact.artifactId)
        if (response.code() == 401) throw UnauthorizedSessionException()
        val body = response.body()
        if (!response.isSuccessful || body == null) {
            throw IllegalStateException(qaError("QA 증거 다운로드 실패", response.code(), response.errorBody()?.string()))
        }
        val bytes = body.bytes()
        val computedSha = sha256Hex(bytes)
        val headerSha = response.headers()["X-Content-SHA256"]?.trim()?.takeIf { it.isNotEmpty() }
        val matchesHeader = headerSha == null || computedSha.equals(headerSha, ignoreCase = true)
        val matchesArtifact = artifact.sha256.isBlank() || computedSha.equals(artifact.sha256.trim(), ignoreCase = true)
        val mime = response.headers()["Content-Type"]?.substringBefore(';')?.trim().orEmpty().ifBlank { artifact.mimeType }
        EvidenceImage(
            bytes = bytes,
            mimeType = mime,
            sha256 = computedSha,
            matchesRecorded = matchesHeader && matchesArtifact,
        )
    }

    override suspend fun listNodes(): Result<List<QaNode>> = runSuspendCatching {
        requireHost()
        val response = api.getQaNodes()
        if (response.code() == 401) throw UnauthorizedSessionException()
        if (response.code() == 404 || response.code() == 405) return@runSuspendCatching emptyList()
        val body = response.body()
        if (!response.isSuccessful || body == null) {
            throw IllegalStateException(qaError("QA 노드 목록 조회 실패", response.code(), response.errorBody()?.string()))
        }
        body.nodes.map(DeskMappers::mapQaNode)
    }

    private fun requireHost() {
        if (hostRepository.activeProfile.value == null) throw HostNotConnectedException()
    }

    private fun requireMobileOwner(actionLabel: String) {
        val active = hostRepository.activeProfile.value ?: throw HostNotConnectedException()
        if (!MobileScope.isMobileOwner(active.scope)) {
            throw IllegalStateException("거부 — 읽기 전용 모바일 세션에서는 $actionLabel 요청을 보낼 수 없습니다 (mobile_scope_denied)")
        }
    }

    private fun qaError(fallback: String, httpCode: Int, rawErrorBody: String?): String {
        val error = parseApiError(rawErrorBody)
        val code = error?.code
        mapInvalidDateTimeError(code)?.let { return it }
        return when (code) {
            "mobile_scope_denied", "mobile_readonly" ->
                "거부 — 읽기 전용 모바일 세션에서는 실행할 수 없습니다 ($code)"
            "payload_mismatch" ->
                "거부 — 승인 대상 해시가 바뀌었습니다. 최신 요청을 다시 불러오세요 ($code)"
            "pr_commit_missing" ->
                "PR 커밋을 찾을 수 없어 QA 요청을 진행할 수 없습니다 ($code)"
            "evidence_missing" ->
                "필수 증거 파일이 확인되지 않았습니다 ($code)"
            "qa_request_not_draft" ->
                "초안 상태가 아니어서 버릴 수 없습니다 ($code)"
            "qa_request_spec_mismatch" ->
                "같은 run의 기존 QA 요청과 사양이 다릅니다 ($code)"
            else -> if (httpCode == 403) {
                "거부 — 권한이 없습니다 (HTTP 403${code?.let { " · $it" }.orEmpty()})"
            } else {
                "$fallback (HTTP $httpCode${code?.let { " · $it" }.orEmpty()})"
            }
        }
    }

    private fun sha256Hex(bytes: ByteArray): String =
        MessageDigest.getInstance("SHA-256").digest(bytes).joinToString("") { "%02x".format(it) }
}

class InMemoryQaResumeStore : QaResumeStore {
    private val state = MutableStateFlow<QaResumeAnchor?>(null)
    override val current: StateFlow<QaResumeAnchor?> = state.asStateFlow()

    override fun save(anchor: QaResumeAnchor) {
        state.value = anchor
    }

    override fun clear() {
        state.value = null
    }
}

@Singleton
class SharedPrefsQaResumeStore @Inject constructor(
    @ApplicationContext context: Context,
) : QaResumeStore {
    private val prefs = context.getSharedPreferences("agentflow_qa_resume_anchor", Context.MODE_PRIVATE)
    private val json = Json { ignoreUnknownKeys = true }
    private val state = MutableStateFlow(loadPersisted())
    override val current: StateFlow<QaResumeAnchor?> = state.asStateFlow()

    override fun save(anchor: QaResumeAnchor) {
        prefs.edit().putString(KEY, json.encodeToString(QaResumeAnchor.serializer(), anchor)).apply()
        state.value = anchor
    }

    override fun clear() {
        prefs.edit().remove(KEY).apply()
        state.value = null
    }

    private fun loadPersisted(): QaResumeAnchor? {
        val raw = prefs.getString(KEY, null) ?: return null
        return runCatching { json.decodeFromString(QaResumeAnchor.serializer(), raw) }.getOrNull()
    }

    private companion object {
        const val KEY = "qa_resume_anchor_json"
    }
}
