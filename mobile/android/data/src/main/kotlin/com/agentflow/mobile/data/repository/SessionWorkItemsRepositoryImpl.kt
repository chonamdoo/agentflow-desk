package com.agentflow.mobile.data.repository

import com.agentflow.mobile.core.model.CreateSessionWorkItemRequest
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.SessionWorkItem
import com.agentflow.mobile.core.model.SessionWorkItemConflictException
import com.agentflow.mobile.core.model.SessionWorkItemForbiddenException
import com.agentflow.mobile.core.model.SessionWorkItemHistoryEntry
import com.agentflow.mobile.core.model.SessionWorkItemHistorySnapshot
import com.agentflow.mobile.core.model.SessionWorkItemStatus
import com.agentflow.mobile.core.model.SessionWorkItemsSnapshot
import com.agentflow.mobile.core.model.TransitionSessionWorkItemRequest
import com.agentflow.mobile.core.model.WorkItemActor
import com.agentflow.mobile.core.model.WorkItemConflictCode
import com.agentflow.mobile.core.model.serverErrorMessageKo
import com.agentflow.mobile.core.network.api.CreateSessionWorkItemBodyDto
import com.agentflow.mobile.core.network.api.SessionWorkItemDto
import com.agentflow.mobile.core.network.api.SessionWorkItemHistoryEntryDto
import com.agentflow.mobile.core.network.api.SessionWorkItemsApi
import com.agentflow.mobile.core.network.api.SessionWorkItemsResponseDto
import com.agentflow.mobile.core.network.api.TransitionSessionWorkItemBodyDto
import com.agentflow.mobile.core.network.interceptor.ActiveHostEndpoint
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.domain.repository.HostConnectionRepository
import com.agentflow.mobile.domain.repository.HostNotConnectedException
import com.agentflow.mobile.domain.repository.SessionExpiry
import com.agentflow.mobile.domain.repository.SessionWorkItemsRepository
import com.agentflow.mobile.domain.repository.UnauthorizedSessionException
import javax.inject.Inject
import javax.inject.Singleton
import kotlinx.coroutines.CancellationException
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json
import retrofit2.Response

private fun HostProfile.sameHostIdentity(other: HostProfile?): Boolean =
    other != null &&
        id == other.id &&
        baseUrl == other.baseUrl &&
        pairedAtEpochMs == other.pairedAtEpochMs

@Singleton
class SessionWorkItemsRepositoryImpl private constructor(
    private val hostRepository: HostConnectionRepository,
    private val api: SessionWorkItemsApi,
    private val registry: ActiveHostRegistry?,
    private val sessionExpiry: SessionExpiry?,
    private val strictHostBinding: Boolean,
) : SessionWorkItemsRepository {

    @Inject
    constructor(
        hostRepository: HostConnectionRepository,
        api: SessionWorkItemsApi,
        registry: ActiveHostRegistry,
        sessionExpiry: SessionExpiry,
    ) : this(
        hostRepository = hostRepository,
        api = api,
        registry = registry,
        sessionExpiry = sessionExpiry,
        strictHostBinding = true,
    )

    constructor(
        hostRepository: HostConnectionRepository,
        api: SessionWorkItemsApi,
    ) : this(
        hostRepository = hostRepository,
        api = api,
        registry = null,
        sessionExpiry = null,
        strictHostBinding = false,
    )

    override suspend fun listWorkItems(sessionId: String): Result<SessionWorkItemsSnapshot> = runCatchingSuspend {
        val guard = requireActiveSession(requireWrite = false)
        val response = api.listWorkItems(sessionId)
        ensureSessionUnchanged(guard)
        val body = unwrapResponse(response, fallbackMessage = "작업 체크리스트를 불러오지 못했습니다")
        ensureResponseSessionMatches(body.sessionId, sessionId)
        mapSnapshot(body, sessionId)
    }

    override suspend fun createWorkItem(
        sessionId: String,
        request: CreateSessionWorkItemRequest,
    ): Result<SessionWorkItemsSnapshot> = runCatchingSuspend {
        val guard = requireActiveSession(requireWrite = true)
        val trimmedTitle = request.title.trim()
        if (trimmedTitle.isEmpty()) {
            throw IllegalArgumentException("작업 제목을 입력해 주세요")
        }
        val response = api.createWorkItem(
            sessionId = sessionId,
            body = CreateSessionWorkItemBodyDto(
                title = trimmedTitle,
                assignee = request.assignee?.trim()?.takeIf { it.isNotEmpty() },
                dependsOn = request.dependsOn.map { it.trim() }.filter { it.isNotEmpty() }.takeIf { it.isNotEmpty() },
                verbatimConstraint = request.verbatimConstraint?.trim()?.takeIf { it.isNotEmpty() },
                idempotencyKey = request.idempotencyKey?.trim()?.takeIf { it.isNotEmpty() },
            ),
        )
        ensureSessionUnchanged(guard)
        val body = unwrapResponse(response, fallbackMessage = "작업 항목을 저장하지 못했습니다")
        ensureResponseSessionMatches(body.sessionId, sessionId)
        mapSnapshot(body, sessionId)
    }

    override suspend fun transitionWorkItem(
        sessionId: String,
        itemId: String,
        request: TransitionSessionWorkItemRequest,
    ): Result<SessionWorkItemsSnapshot> = runCatchingSuspend {
        val guard = requireActiveSession(requireWrite = true)
        val trimmedEvidence = request.evidenceRef?.trim()?.takeIf { it.isNotEmpty() }
        if (request.status == SessionWorkItemStatus.VERIFIED_DONE && trimmedEvidence == null) {
            throw IllegalArgumentException("완료 확인에는 종결 근거를 입력해 주세요")
        }
        val response = api.transitionWorkItem(
            sessionId = sessionId,
            itemId = itemId,
            body = TransitionSessionWorkItemBodyDto(
                status = request.status.wire,
                expectedRevision = request.expectedRevision,
                evidenceRef = trimmedEvidence,
                idempotencyKey = request.idempotencyKey?.trim()?.takeIf { it.isNotEmpty() },
                allowReopen = request.allowReopen,
            ),
        )
        ensureSessionUnchanged(guard)
        val body = unwrapResponse(response, fallbackMessage = "작업 상태를 변경하지 못했습니다")
        ensureResponseSessionMatches(body.sessionId, sessionId)
        mapSnapshot(body, sessionId)
    }

    override suspend fun listHistory(
        sessionId: String,
        itemId: String?,
    ): Result<SessionWorkItemHistorySnapshot> = runCatchingSuspend {
        val guard = requireActiveSession(requireWrite = false)
        val response = if (itemId.isNullOrBlank()) {
            api.listSessionHistory(sessionId)
        } else {
            api.listItemHistory(sessionId, itemId)
        }
        ensureSessionUnchanged(guard)
        val body = unwrapResponse(response, fallbackMessage = "작업 변경 이력을 불러오지 못했습니다")
        ensureResponseSessionMatches(body.sessionId, sessionId)
        SessionWorkItemHistorySnapshot(
            sessionId = body.sessionId.ifBlank { sessionId },
            workItemId = body.workItemId ?: itemId,
            history = body.history.map(::mapHistoryEntry),
            completionAuthority = body.completionAuthority.ifBlank { SessionWorkItemsSnapshot.DEFAULT_COMPLETION_AUTHORITY },
            isRunDoneTruth = body.isRunDoneTruth,
        )
    }

    private data class RequestGuard(
        val host: HostProfile,
        val endpoint: ActiveHostEndpoint?,
        val requireWrite: Boolean,
    )

    private fun requireActiveSession(requireWrite: Boolean): RequestGuard {
        val active = hostRepository.activeProfile.value ?: throw HostNotConnectedException()
        if (sessionExpiry?.isExpired(active) == true) {
            throw UnauthorizedSessionException()
        }
        if (requireWrite && !MobileScope.isMobileOwner(active.scope)) {
            throw SessionWorkItemForbiddenException(
                errorCode = "mobile_readonly_forbidden",
                message = "보기만 권한에서는 작업 항목을 수정할 수 없습니다",
            )
        }
        val endpoint = if (strictHostBinding && registry != null) {
            val snap = registry.snapshot()
                ?: throw IllegalStateException("연결된 실행 컴퓨터가 바뀌었어요.")
            if (snap.isRevoked) {
                throw UnauthorizedSessionException()
            }
            if (snap.baseUrl != active.baseUrl ||
                (snap.hostId != null && snap.hostId != active.id) ||
                (snap.pairedAtEpochMs != 0L && snap.pairedAtEpochMs != active.pairedAtEpochMs)
            ) {
                throw IllegalStateException("연결된 실행 컴퓨터가 바뀌었어요.")
            }
            snap
        } else {
            null
        }
        return RequestGuard(host = active, endpoint = endpoint, requireWrite = requireWrite)
    }

    private fun ensureSessionUnchanged(guard: RequestGuard) {
        val current = hostRepository.activeProfile.value
        if (!guard.host.sameHostIdentity(current)) {
            throw IllegalStateException("연결된 실행 컴퓨터가 바뀌었어요.")
        }
        if (sessionExpiry?.isExpired(guard.host) == true) {
            throw UnauthorizedSessionException()
        }
        if (guard.requireWrite && current != null && !MobileScope.isMobileOwner(current.scope)) {
            throw SessionWorkItemForbiddenException(
                errorCode = "mobile_readonly_forbidden",
                message = "보기만 권한에서는 작업 항목을 수정할 수 없습니다",
            )
        }
        if (strictHostBinding && registry != null) {
            val snap = registry.snapshot()
            if (snap !== guard.endpoint) {
                throw IllegalStateException("연결된 실행 컴퓨터가 바뀌었어요.")
            }
            if (snap != null && snap.isRevoked) {
                throw UnauthorizedSessionException()
            }
            if (snap != null && current != null &&
                ((snap.hostId != null && snap.hostId != current.id) ||
                    (snap.pairedAtEpochMs != 0L && snap.pairedAtEpochMs != current.pairedAtEpochMs))
            ) {
                throw IllegalStateException("연결된 실행 컴퓨터가 바뀌었어요.")
            }
        }
    }

    private fun ensureResponseSessionMatches(responseSessionId: String, requestedSessionId: String) {
        val trimmed = responseSessionId.trim()
        if (trimmed.isNotEmpty() && trimmed != requestedSessionId.trim()) {
            throw IllegalStateException("요청한 대화와 다른 서버 응답이 반환되었습니다.")
        }
    }

    private fun <T> unwrapResponse(response: Response<T>, fallbackMessage: String): T {
        val code = response.code()
        if (code == 401) throw UnauthorizedSessionException()
        val body = response.body()
        if (response.isSuccessful && body != null) return body
        val rawErr = response.errorBody()?.string()
        val envelopeErr = parseApiError(rawErr)
        val parsed = if (envelopeErr != null) {
            WorkItemErrorBody(code = envelopeErr.code, message = envelopeErr.message)
        } else {
            parseErrorBody(rawErr)
        }
        val detail = parsed?.message?.takeIf { it.isNotBlank() }
        if (code == 403) {
            throw SessionWorkItemForbiddenException(
                errorCode = parsed?.code,
                message = detail ?: "권한이 없어 작업 체크리스트를 수정할 수 없습니다 (HTTP 403)",
            )
        }
        if (code == 400 && parsed?.code == WorkItemConflictCode.LIMIT_EXCEEDED.wire) {
            throw IllegalStateException("세션 작업 항목 최대 개수(200건)를 초과했습니다 (HTTP 400)")
        }
        if (code == 409) {
            val canonicalConflict = WorkItemConflictCode.fromWire(parsed?.code)?.messageKo
            val conflictMessage = canonicalConflict ?: when (parsed?.code) {
                "work_item_terminal_revival_blocked" ->
                    "이미 종결된 항목은 다시 열 수 없습니다 (HTTP 409)"
                "work_item_unmet_dependencies" ->
                    "선행 의존 항목이 아직 완료되지 않았습니다 (HTTP 409)"
                "work_item_idempotency_conflict" ->
                    "동일 요청 키로 다른 변경이 감지되었습니다. 새로고침 후 다시 시도해 주세요 (HTTP 409)"
                else -> detail ?: "작업 항목 상태 충돌이 발생했습니다 (HTTP 409)"
            }
            throw SessionWorkItemConflictException(
                errorCode = parsed?.code,
                message = conflictMessage,
            )
        }
        throw IllegalStateException(detail ?: "$fallbackMessage (HTTP $code)")
    }

    private fun mapSnapshot(dto: SessionWorkItemsResponseDto, fallbackSessionId: String): SessionWorkItemsSnapshot =
        SessionWorkItemsSnapshot(
            sessionId = dto.sessionId.ifBlank { fallbackSessionId },
            workItems = dto.workItems.map { mapItem(it, fallbackSessionId) },
            completionAuthority = dto.completionAuthority.ifBlank { SessionWorkItemsSnapshot.DEFAULT_COMPLETION_AUTHORITY },
            isRunDoneTruth = dto.isRunDoneTruth,
            deduplicated = dto.deduplicated,
            seq = dto.seq,
        )

    private fun mapItem(dto: SessionWorkItemDto, fallbackSessionId: String): SessionWorkItem = SessionWorkItem(
        id = dto.id,
        sessionId = dto.sessionId.ifBlank { fallbackSessionId },
        projectId = dto.projectId,
        originTurnSeq = dto.originTurnSeq,
        title = dto.title,
        assignee = dto.assignee,
        dependsOn = dto.dependsOn,
        verbatimConstraint = dto.verbatimConstraint,
        status = SessionWorkItemStatus.fromWire(dto.status),
        evidenceRef = dto.evidenceRef,
        revision = dto.revision,
        createdAt = dto.createdAt,
        updatedAt = dto.updatedAt,
        pinned = dto.pinned ?: false,
        humanProtected = dto.humanProtected ?: false,
        lastEditor = WorkItemActor.fromWire(dto.lastEditor),
    )

    private fun mapHistoryEntry(dto: SessionWorkItemHistoryEntryDto): SessionWorkItemHistoryEntry =
        SessionWorkItemHistoryEntry(
            id = dto.id,
            sessionId = dto.sessionId,
            workItemId = dto.workItemId,
            revision = dto.revision,
            action = dto.action,
            actor = dto.actor,
            fromStatus = dto.fromStatus?.let(SessionWorkItemStatus::fromWire),
            toStatus = SessionWorkItemStatus.fromWire(dto.toStatus),
            title = dto.title,
            assignee = dto.assignee,
            dependsOn = dto.dependsOn,
            verbatimConstraint = dto.verbatimConstraint,
            evidenceRef = dto.evidenceRef,
            idempotencyKey = dto.idempotencyKey,
            createdAt = dto.createdAt,
        )

    private fun parseErrorBody(raw: String?): WorkItemErrorBody? {
        if (raw.isNullOrBlank()) return null
        return runCatching { errorJson.decodeFromString<WorkItemErrorBody>(raw) }.getOrNull()
            ?.let { it.copy(message = serverErrorMessageKo(it.code, it.message)) }
    }

    private inline fun <T> runCatchingSuspend(block: () -> T): Result<T> = try {
        Result.success(block())
    } catch (e: CancellationException) {
        throw e
    } catch (e: Throwable) {
        Result.failure(e)
    }

    @Serializable
    private data class WorkItemErrorBody(
        val error: String? = null,
        val code: String? = null,
        val message: String? = null,
    )

    private companion object {
        val errorJson = Json { ignoreUnknownKeys = true }
    }
}
