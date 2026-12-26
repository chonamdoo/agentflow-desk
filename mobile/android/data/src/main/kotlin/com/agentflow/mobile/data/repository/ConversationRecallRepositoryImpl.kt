package com.agentflow.mobile.data.repository

import com.agentflow.mobile.core.model.ApproveRecallMemoryInput
import com.agentflow.mobile.core.model.ApproveRecallMemoryResult
import com.agentflow.mobile.core.model.ConversationRecallApiException
import com.agentflow.mobile.core.model.ConversationRecallCapabilities
import com.agentflow.mobile.core.model.ConversationRecallCapabilityStatus
import com.agentflow.mobile.core.model.ConversationRecallContract
import com.agentflow.mobile.core.model.ConversationRecallPolicy
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.OwnerItemSource
import com.agentflow.mobile.core.model.OwnerTranscriptSearchHit
import com.agentflow.mobile.core.model.OwnerTranscriptSearchResponse
import com.agentflow.mobile.core.model.RecallAuditEntry
import com.agentflow.mobile.core.model.RecallAuditListResponse
import com.agentflow.mobile.core.model.RecallMemory
import com.agentflow.mobile.core.model.RecallMemoryListResponse
import com.agentflow.mobile.core.model.RecallMemoryStatus
import com.agentflow.mobile.core.model.RecallNextSessionPlan
import com.agentflow.mobile.core.model.RecallSkippedMemory
import com.agentflow.mobile.core.model.RevokeRecallMemoryResult
import com.agentflow.mobile.core.network.dto.CapabilityEntryDto
import com.agentflow.mobile.core.network.dto.EmptyJsonBodyDto
import com.agentflow.mobile.core.network.interceptor.ActiveHostEndpoint
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.core.network.interceptor.HostBinding
import com.agentflow.mobile.core.network.recall.ApproveRecallMemoryRequestDto
import com.agentflow.mobile.core.network.recall.ConversationRecallApiService
import com.agentflow.mobile.core.network.recall.RecallMemoryDto
import com.agentflow.mobile.domain.recall.ConversationRecallRepository
import com.agentflow.mobile.domain.repository.HostConnectionRepository
import com.agentflow.mobile.domain.repository.HostNotConnectedException
import com.agentflow.mobile.domain.repository.SessionExpiry
import com.agentflow.mobile.domain.repository.UnauthorizedSessionException
import dagger.Binds
import dagger.Module
import dagger.hilt.InstallIn
import dagger.hilt.components.SingletonComponent
import java.io.IOException
import javax.inject.Inject
import javax.inject.Singleton
import kotlinx.coroutines.CancellationException
import retrofit2.Response

@Singleton
class ConversationRecallRepositoryImpl @Inject constructor(
    private val hostRepository: HostConnectionRepository,
    private val api: ConversationRecallApiService,
    private val registry: ActiveHostRegistry,
    private val sessionExpiry: SessionExpiry,
) : ConversationRecallRepository {

    override suspend fun loadCapabilities(): Result<ConversationRecallCapabilities> =
        execute(requireWrite = false) { binding ->
            val body = unwrapResponse(api.getSnapshotCapabilities(binding))
            val caps = body.capabilities
            if (caps == null || caps.schema != ConversationRecallContract.CAPABILITY_SCHEMA_VERSION) {
                return@execute ConversationRecallCapabilities.OLD_SERVER
            }
            ConversationRecallCapabilities(
                schema = caps.schema,
                conversationQuote = mapCapabilityStatus(caps.items[ConversationRecallContract.QUOTE_CAPABILITY_ID]),
                approvedRecall = mapCapabilityStatus(caps.items[ConversationRecallContract.APPROVED_RECALL_CAPABILITY_ID]),
            )
        }

    override suspend fun searchOwnerTranscripts(
        query: String,
        projectId: String?,
        sessionId: String?,
        role: String?,
        includeArchived: Boolean,
        limit: Int,
        cursor: String?,
    ): Result<OwnerTranscriptSearchResponse> = execute(requireWrite = false) { binding ->
        val trimmedQuery = query.trim()
        if (trimmedQuery.isEmpty() || trimmedQuery.length > ConversationRecallContract.MAX_QUERY_CHARS) {
            throw IllegalArgumentException("검색어는 1자 이상 200자 이하로 입력해 주세요.")
        }
        val cleanRole = role?.trim()?.takeIf { it.isNotEmpty() }
        if (cleanRole != null && cleanRole !in ConversationRecallContract.ALLOWED_SEARCH_ROLES) {
            throw IllegalArgumentException("지원하지 않는 세션 역할 필터입니다.")
        }
        val clampedLimit = limit.coerceIn(1, ConversationRecallContract.MAX_SEARCH_LIMIT)
        val body = unwrapResponse(
            api.searchOwnerTranscripts(
                query = trimmedQuery,
                speaker = ConversationRecallContract.SPEAKER_OWNER,
                projectId = normalizedOptionalId(projectId, "프로젝트"),
                sessionId = normalizedOptionalId(sessionId, "세션"),
                role = cleanRole,
                includeArchived = includeArchived,
                limit = clampedLimit,
                cursor = cursor?.trim()?.takeIf { it.isNotEmpty() },
                binding = binding,
            ),
        )
        OwnerTranscriptSearchResponse(
            query = body.query,
            hits = body.hits.map { dto ->
                OwnerTranscriptSearchHit(
                    sessionId = dto.sessionId,
                    threadId = dto.threadId,
                    itemId = dto.itemId,
                    anchorItemId = dto.anchorItemId,
                    kind = dto.kind,
                    speakerOrigin = dto.speakerOrigin,
                    projectId = dto.projectId,
                    visibilityScope = dto.visibilityScope,
                    snippet = dto.snippet,
                    createdAt = dto.createdAt,
                )
            },
            nextCursor = body.nextCursor,
        )
    }

    override suspend fun fetchItemSource(
        sessionId: String,
        itemId: String,
    ): Result<OwnerItemSource> = execute(requireWrite = false) { binding ->
        val cleanSession = normalizeRequiredId(sessionId, "세션")
        val cleanItem = normalizeRequiredId(itemId, "메시지")
        val body = unwrapResponse(api.getItemSource(cleanSession, cleanItem, binding))
        if (body.sessionId != cleanSession ||
            body.itemId != cleanItem ||
            body.contentRevision < 1L ||
            !ConversationRecallPolicy.isValidSha256Hex(body.contentSha256)
        ) {
            throw IllegalStateException("원문 응답의 식별자 또는 원문 판 정보가 올바르지 않습니다.")
        }
        OwnerItemSource(
            sessionId = body.sessionId,
            threadId = body.threadId,
            itemId = body.itemId,
            kind = body.kind,
            speakerOrigin = body.speakerOrigin,
            projectId = body.projectId,
            visibilityScope = body.visibilityScope,
            contentRevision = body.contentRevision,
            contentSha256 = body.contentSha256,
            text = body.text,
            createdAt = body.createdAt,
            updatedAt = body.updatedAt,
        )
    }

    override suspend fun listMemories(
        projectId: String?,
        excludeMemoryIds: List<String>,
    ): Result<RecallMemoryListResponse> = execute(requireWrite = true) { binding ->
        val validatedExcludes = ConversationRecallPolicy.validateExcludeMemoryIds(excludeMemoryIds)
        val excludesQuery = validatedExcludes.takeIf { it.isNotEmpty() }?.joinToString(",")
        val body = unwrapResponse(
            api.listMemories(
                projectId = normalizedOptionalId(projectId, "프로젝트"),
                excludeMemoryIds = excludesQuery,
                binding = binding,
            ),
        )
        RecallMemoryListResponse(
            items = body.items.map(::mapMemory),
            nextSession = body.nextSession?.let { plan ->
                RecallNextSessionPlan(
                    memoryIds = plan.memoryIds,
                    skipped = plan.skipped.map { skipped ->
                        RecallSkippedMemory(
                            memoryId = skipped.memoryId,
                            reasonCode = skipped.reasonCode,
                        )
                    },
                    totalBytes = plan.totalBytes,
                )
            },
        )
    }

    override suspend fun getMemory(memoryId: String): Result<RecallMemory> =
        execute(requireWrite = true) { binding ->
            val trimmed = memoryId.trim()
            if (!ConversationRecallPolicy.isValidMemoryId(trimmed)) {
                throw IllegalArgumentException("유효하지 않은 기억 식별자입니다.")
            }
            val body = unwrapResponse(api.getMemory(trimmed, binding))
            mapMemory(body.memory)
        }

    override suspend fun approveMemory(
        input: ApproveRecallMemoryInput,
    ): Result<ApproveRecallMemoryResult> = execute(requireWrite = true) { binding ->
        val cleanSession = normalizeRequiredId(input.sessionId, "세션")
        val cleanItem = normalizeRequiredId(input.itemId, "메시지")
        val cleanSha = input.contentSha256.trim()
        if (input.contentRevision < 1L || !ConversationRecallPolicy.isValidSha256Hex(cleanSha)) {
            throw IllegalArgumentException("승인할 원문의 식별자와 원문 판 정보를 확인해 주세요.")
        }
        val cleanSupersedes = input.supersedesId?.trim()?.takeIf { it.isNotEmpty() }
        if (cleanSupersedes != null && !ConversationRecallPolicy.isValidMemoryId(cleanSupersedes)) {
            throw IllegalArgumentException("대체 대상 기억 식별자가 올바르지 않습니다.")
        }
        val body = unwrapResponse(
            api.approveMemory(
                request = ApproveRecallMemoryRequestDto(
                    sessionId = cleanSession,
                    itemId = cleanItem,
                    contentRevision = input.contentRevision,
                    contentSha256 = cleanSha,
                    pinned = input.pinned,
                    supersedesId = cleanSupersedes,
                    targetKind = input.targetKind.ifBlank { ConversationRecallContract.TARGET_KIND_NEW_SESSION },
                ),
                binding = binding,
            ),
        )
        ApproveRecallMemoryResult(
            memory = mapMemory(body.memory),
            duplicate = body.duplicate,
            supersededId = body.supersededId,
        )
    }

    override suspend fun revokeMemory(memoryId: String): Result<RevokeRecallMemoryResult> =
        execute(requireWrite = true) { binding ->
            val trimmed = memoryId.trim()
            if (!ConversationRecallPolicy.isValidMemoryId(trimmed)) {
                throw IllegalArgumentException("유효하지 않은 기억 식별자입니다.")
            }
            val body = unwrapResponse(api.revokeMemory(trimmed, EmptyJsonBodyDto(), binding))
            RevokeRecallMemoryResult(
                memory = mapMemory(body.memory),
                alreadyRevoked = body.alreadyRevoked,
            )
        }

    override suspend fun listAudit(limit: Int): Result<RecallAuditListResponse> =
        execute(requireWrite = false) { binding ->
            val clampedLimit = limit.coerceAtLeast(1)
            val body = unwrapResponse(api.listAudit(clampedLimit, binding))
            RecallAuditListResponse(
                items = body.items.map { dto ->
                    RecallAuditEntry(
                        auditId = dto.auditId,
                        actor = dto.actor,
                        action = dto.action,
                        sourceSessionId = dto.sourceSessionId,
                        sourceItemId = dto.sourceItemId,
                        memoryId = dto.memoryId,
                        targetSessionId = dto.targetSessionId,
                        clientMessageId = dto.clientMessageId,
                        at = dto.at,
                        decision = dto.decision,
                        reasonCode = dto.reasonCode,
                    )
                },
            )
        }

    private suspend fun <T> execute(
        requireWrite: Boolean,
        operation: suspend (HostBinding) -> T,
    ): Result<T> {
        val active = hostRepository.activeProfile.value
            ?: return Result.failure(HostNotConnectedException())
        val endpoint = registry.snapshot()?.takeIf { it.baseUrl == active.baseUrl }
            ?: return Result.failure(
                ConversationRecallApiException(
                    statusCode = 409,
                    code = "host_context_changed",
                    serverMessage = "연결된 Nara 호스트가 바뀌었습니다.",
                ),
            )
        if (sessionExpiry.isExpired(active) || endpoint.isRevoked) {
            return Result.failure(UnauthorizedSessionException())
        }
        if (requireWrite && !MobileScope.isMobileOwner(active.scope)) {
            return Result.failure(
                ConversationRecallApiException(
                    statusCode = 403,
                    code = "forbidden",
                    serverMessage = "읽기 전용 연결에서는 승인 기억 조회나 변경을 할 수 없습니다.",
                ),
            )
        }
        return try {
            val value = operation(endpoint.binding)
            if (!isSameHost(active, endpoint)) {
                return Result.failure(
                    ConversationRecallApiException(
                        statusCode = 409,
                        code = "host_context_changed",
                        serverMessage = "연결된 Nara 호스트가 바뀌었습니다.",
                    ),
                )
            }
            Result.success(value)
        } catch (cancel: CancellationException) {
            throw cancel
        } catch (unauth: UnauthorizedSessionException) {
            if (isSameHost(active, endpoint)) {
                registry.notifyUnauthorized(endpoint)
                sessionExpiry.expire(active)
            }
            Result.failure(unauth)
        } catch (e: Throwable) {
            Result.failure(e)
        }
    }

    private fun <T> unwrapResponse(response: Response<T>): T {
        if (response.isSuccessful) {
            return response.body()
                ?: throw IllegalStateException("서버에서 응답 본문을 받지 못했습니다.")
        }
        val errRaw = response.errorBody()?.string()
        val detail = parseApiError(errRaw)
        if (response.code() == 401) {
            throw UnauthorizedSessionException(
                detail?.message?.takeIf { it.isNotBlank() }
                    ?: "기기 인증이 만료됐거나 해제됐습니다. 기기를 다시 연결해 주세요.",
            )
        }
        throw ConversationRecallApiException(
            statusCode = response.code(),
            code = detail?.code?.takeIf { it.isNotBlank() } ?: "http_${response.code()}",
            serverMessage = detail?.message?.takeIf { it.isNotBlank() } ?: "HTTP ${response.code()}",
            capability = detail?.capability?.takeIf { it.isNotBlank() },
            reason = detail?.reason?.takeIf { it.isNotBlank() },
        )
    }

    private fun isSameHost(
        expectedHost: HostProfile,
        expectedEndpoint: ActiveHostEndpoint,
    ): Boolean {
        val currentHost = hostRepository.activeProfile.value ?: return false
        val currentEndpoint = registry.snapshot() ?: return false
        return currentHost.id == expectedHost.id &&
            currentHost.baseUrl == expectedHost.baseUrl &&
            currentHost.scope == expectedHost.scope &&
            currentHost.pairedAtEpochMs == expectedHost.pairedAtEpochMs &&
            currentEndpoint === expectedEndpoint
    }

    private fun mapCapabilityStatus(entry: CapabilityEntryDto?): ConversationRecallCapabilityStatus {
        if (entry == null) {
            return ConversationRecallCapabilityStatus.Unavailable("disabled")
        }
        return if (entry.state.equals("available", ignoreCase = true)) {
            ConversationRecallCapabilityStatus.Available
        } else {
            ConversationRecallCapabilityStatus.Unavailable(entry.reason)
        }
    }

    private fun mapMemory(dto: RecallMemoryDto): RecallMemory = RecallMemory(
        memoryId = dto.memoryId,
        approvedBy = dto.approvedBy,
        sourceSessionId = dto.sourceSessionId,
        sourceItemId = dto.sourceItemId,
        contentRevision = dto.contentRevision,
        contentSha256 = dto.contentSha256,
        projectId = dto.projectId,
        targetKind = dto.targetKind,
        visibilityScope = dto.visibilityScope,
        pinned = dto.pinned,
        approvedAt = dto.approvedAt,
        status = RecallMemoryStatus.fromWire(dto.status),
        supersedesId = dto.supersedesId,
        statusReason = dto.statusReason,
        updatedAt = dto.updatedAt,
    )

    private fun normalizedOptionalId(raw: String?, label: String): String? {
        val trimmed = raw?.trim().orEmpty()
        if (trimmed.isEmpty()) {
            return null
        }
        if (trimmed.length > ConversationRecallContract.MAX_IDENTIFIER_CHARS) {
            throw IllegalArgumentException("유효하지 않은 ${label} 식별자입니다.")
        }
        return trimmed
    }

    private fun normalizeRequiredId(raw: String, label: String): String {
        val trimmed = raw.trim()
        if (trimmed.isEmpty() ||
            trimmed.length > ConversationRecallContract.MAX_IDENTIFIER_CHARS ||
            trimmed.contains('/') ||
            trimmed.contains('?') ||
            trimmed.contains('#')
        ) {
            throw IllegalArgumentException("유효하지 않은 ${label} 식별자입니다.")
        }
        return trimmed
    }
}

@Module
@InstallIn(SingletonComponent::class)
abstract class ConversationRecallDataModule {
    @Binds
    @Singleton
    abstract fun bindConversationRecallRepository(
        impl: ConversationRecallRepositoryImpl,
    ): ConversationRecallRepository
}
