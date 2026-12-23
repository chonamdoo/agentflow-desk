package com.agentflow.mobile.core.model

import androidx.compose.runtime.Immutable
import java.io.IOException
import kotlinx.serialization.Serializable

object ConversationRecallContract {
    const val CAPABILITY_SCHEMA_VERSION = 1
    const val QUOTE_CAPABILITY_ID = "sessions.conversation_quote"
    const val APPROVED_RECALL_CAPABILITY_ID = "sessions.approved_recall"
    const val SPEAKER_OWNER = "owner"
    const val TARGET_KIND_NEW_SESSION = "new_session"
    const val VISIBILITY_PRIVATE_SESSION = "private_session"
    const val VISIBILITY_SHARED_ROOM = "shared_room"
    const val MAX_QUOTE_REFS = 8
    const val MAX_QUOTE_BYTES = 16 * 1024
    const val MAX_EXCLUDE_MEMORY_IDS = 64
    const val MAX_QUERY_CHARS = 200
    const val MAX_IDENTIFIER_CHARS = 200
    const val DEFAULT_SEARCH_LIMIT = 20
    const val MAX_SEARCH_LIMIT = 100
    const val DEFAULT_AUDIT_LIMIT = 50
    val ALLOWED_SEARCH_ROLES: Set<String> = setOf("pm", "agent", "orchestrator")
}

@Immutable
sealed interface ConversationRecallCapabilityStatus {
    data object Available : ConversationRecallCapabilityStatus
    data class Unavailable(val reason: String?) : ConversationRecallCapabilityStatus
    data object OldServer : ConversationRecallCapabilityStatus

    val isAvailable: Boolean
        get() = this is Available

    val blockReason: ConversationRecallBlockReason?
        get() = when (this) {
            is Available -> null
            is OldServer -> ConversationRecallBlockReason.OldServer
            is Unavailable -> ConversationRecallBlockReason.fromCapabilityReason(reason)
        }
}

@Immutable
data class ConversationRecallCapabilities(
    val schema: Int? = null,
    val conversationQuote: ConversationRecallCapabilityStatus = ConversationRecallCapabilityStatus.OldServer,
    val approvedRecall: ConversationRecallCapabilityStatus = ConversationRecallCapabilityStatus.OldServer,
) {
    val isQuoteAvailable: Boolean
        get() = schema == ConversationRecallContract.CAPABILITY_SCHEMA_VERSION && conversationQuote.isAvailable

    val isApprovedRecallAvailable: Boolean
        get() = schema == ConversationRecallContract.CAPABILITY_SCHEMA_VERSION && approvedRecall.isAvailable

    companion object {
        val OLD_SERVER = ConversationRecallCapabilities()
        val ALL_AVAILABLE = ConversationRecallCapabilities(
            schema = ConversationRecallContract.CAPABILITY_SCHEMA_VERSION,
            conversationQuote = ConversationRecallCapabilityStatus.Available,
            approvedRecall = ConversationRecallCapabilityStatus.Available,
        )
    }
}

@Immutable
data class OwnerTranscriptSearchHit(
    val sessionId: String,
    val threadId: String,
    val itemId: String,
    val anchorItemId: String,
    val kind: String,
    val speakerOrigin: String,
    val projectId: String?,
    val visibilityScope: String,
    val snippet: String,
    val createdAt: String,
) {
    val id: String
        get() = "$sessionId::$itemId"

    val visibilityLabelKo: String
        get() = ConversationRecallPolicy.visibilityLabelKo(visibilityScope)

    val authorLabelKo: String
        get() = ConversationRecallPolicy.authorLabelKo(speakerOrigin)
}

@Immutable
data class OwnerTranscriptSearchResponse(
    val query: String,
    val hits: List<OwnerTranscriptSearchHit>,
    val nextCursor: String?,
)

@Immutable
@Serializable
data class QuoteRef(
    val sessionId: String,
    val itemId: String,
    val contentRevision: Long,
    val contentSha256: String,
) {
    val id: String
        get() = "$sessionId::$itemId"
}

@Immutable
data class OwnerItemSource(
    val sessionId: String,
    val threadId: String,
    val itemId: String,
    val kind: String,
    val speakerOrigin: String,
    val projectId: String?,
    val visibilityScope: String,
    val contentRevision: Long,
    val contentSha256: String,
    val text: String,
    val createdAt: String,
    val updatedAt: String,
) {
    val id: String
        get() = "$sessionId::$itemId"

    val quoteRef: QuoteRef
        get() = QuoteRef(
            sessionId = sessionId,
            itemId = itemId,
            contentRevision = contentRevision,
            contentSha256 = contentSha256,
        )

    val isPrivateSession: Boolean
        get() = visibilityScope == ConversationRecallContract.VISIBILITY_PRIVATE_SESSION

    val isSharedRoom: Boolean
        get() = visibilityScope == ConversationRecallContract.VISIBILITY_SHARED_ROOM

    val visibilityLabelKo: String
        get() = ConversationRecallPolicy.visibilityLabelKo(visibilityScope)

    val authorLabelKo: String
        get() = ConversationRecallPolicy.authorLabelKo(speakerOrigin)

    fun matchesRevision(ref: QuoteRef): Boolean =
        sessionId == ref.sessionId &&
            itemId == ref.itemId &&
            contentRevision == ref.contentRevision &&
            contentSha256 == ref.contentSha256

    fun matchesRevision(memory: RecallMemory): Boolean =
        sessionId == memory.sourceSessionId &&
            itemId == memory.sourceItemId &&
            contentRevision == memory.contentRevision &&
            contentSha256 == memory.contentSha256
}

@Immutable
data class AttachedQuoteDraft(
    val ref: QuoteRef,
    val previewText: String,
    val speakerOrigin: String,
    val projectId: String?,
    val visibilityScope: String,
    val createdAt: String,
    val hostId: String,
    val sessionTitle: String? = null,
) {
    val id: String
        get() = ref.id

    val visibilityLabelKo: String
        get() = ConversationRecallPolicy.visibilityLabelKo(visibilityScope)

    val authorLabelKo: String
        get() = ConversationRecallPolicy.authorLabelKo(speakerOrigin)

    companion object {
        fun fromSource(
            source: OwnerItemSource,
            hostId: String,
            sessionTitle: String? = null,
        ): AttachedQuoteDraft = AttachedQuoteDraft(
            ref = source.quoteRef,
            previewText = source.text,
            speakerOrigin = source.speakerOrigin,
            projectId = source.projectId,
            visibilityScope = source.visibilityScope,
            createdAt = source.createdAt,
            hostId = hostId,
            sessionTitle = sessionTitle,
        )
    }
}

enum class RecallMemoryStatus(
    val wire: String,
    val labelKo: String,
) {
    ACTIVE("active", "사용 중"),
    REVOKED("revoked", "철회됨"),
    SUPERSEDED("superseded", "대체됨"),
    INVALIDATED("invalidated", "무효"),
    UNKNOWN("unknown", "알 수 없음"),
    ;

    companion object {
        fun fromWire(raw: String?): RecallMemoryStatus = when (raw?.trim()?.lowercase()) {
            "active" -> ACTIVE
            "revoked" -> REVOKED
            "superseded" -> SUPERSEDED
            "invalidated" -> INVALIDATED
            else -> UNKNOWN
        }
    }
}

@Immutable
data class RecallMemory(
    val memoryId: String,
    val approvedBy: String,
    val sourceSessionId: String,
    val sourceItemId: String,
    val contentRevision: Long,
    val contentSha256: String,
    val projectId: String?,
    val targetKind: String,
    val visibilityScope: String,
    val pinned: Boolean,
    val approvedAt: String,
    val status: RecallMemoryStatus,
    val supersedesId: String?,
    val statusReason: String?,
    val updatedAt: String,
) {
    val isActive: Boolean
        get() = status == RecallMemoryStatus.ACTIVE

    val visibilityLabelKo: String
        get() = ConversationRecallPolicy.visibilityLabelKo(visibilityScope)
}

@Immutable
data class RecallSkippedMemory(
    val memoryId: String,
    val reasonCode: String,
) {
    val id: String
        get() = "$memoryId::$reasonCode"

    val reasonLabelKo: String
        get() = ConversationRecallPolicy.skippedReasonLabelKo(reasonCode)
}

@Immutable
data class RecallNextSessionPlan(
    val memoryIds: List<String>,
    val skipped: List<RecallSkippedMemory>,
    val totalBytes: Int,
)

@Immutable
data class RecallMemoryListResponse(
    val items: List<RecallMemory>,
    val nextSession: RecallNextSessionPlan?,
)

@Immutable
data class ApproveRecallMemoryInput(
    val sessionId: String,
    val itemId: String,
    val contentRevision: Long,
    val contentSha256: String,
    val pinned: Boolean = false,
    val supersedesId: String? = null,
    val targetKind: String = ConversationRecallContract.TARGET_KIND_NEW_SESSION,
) {
    companion object {
        fun fromSource(
            source: OwnerItemSource,
            pinned: Boolean = false,
            supersedesId: String? = null,
        ): ApproveRecallMemoryInput = ApproveRecallMemoryInput(
            sessionId = source.sessionId,
            itemId = source.itemId,
            contentRevision = source.contentRevision,
            contentSha256 = source.contentSha256,
            pinned = pinned,
            supersedesId = supersedesId,
            targetKind = ConversationRecallContract.TARGET_KIND_NEW_SESSION,
        )
    }
}

@Immutable
data class ApproveRecallMemoryResult(
    val memory: RecallMemory,
    val duplicate: Boolean,
    val supersededId: String?,
)

@Immutable
data class RevokeRecallMemoryResult(
    val memory: RecallMemory,
    val alreadyRevoked: Boolean,
)

@Immutable
data class RecallAuditEntry(
    val auditId: String,
    val actor: String,
    val action: String,
    val sourceSessionId: String?,
    val sourceItemId: String?,
    val memoryId: String?,
    val targetSessionId: String?,
    val clientMessageId: String?,
    val at: String,
    val decision: String,
    val reasonCode: String?,
) {
    val actionLabelKo: String
        get() = ConversationRecallPolicy.auditActionLabelKo(action)

    val decisionLabelKo: String
        get() = ConversationRecallPolicy.auditDecisionLabelKo(decision)
}

@Immutable
data class RecallAuditListResponse(
    val items: List<RecallAuditEntry>,
)

class ConversationRecallApiException(
    val statusCode: Int,
    val code: String,
    val serverMessage: String,
    val capability: String? = null,
    val reason: String? = null,
) : IllegalStateException(
    ConversationRecallPolicy.classifyApiError(
        statusCode = statusCode,
        code = code,
        serverMessage = serverMessage,
        reason = reason,
    ).userFacingMessageKo,
)

@Immutable
sealed interface ConversationRecallBlockReason {
    data object Checking : ConversationRecallBlockReason
    data object Offline : ConversationRecallBlockReason
    data object Unauthorized : ConversationRecallBlockReason
    data object OldServer : ConversationRecallBlockReason
    data object FeatureDisabled : ConversationRecallBlockReason
    data object NotBuilt : ConversationRecallBlockReason
    data object UnsupportedPlatform : ConversationRecallBlockReason
    data object MissingDependency : ConversationRecallBlockReason
    data object Readonly : ConversationRecallBlockReason
    data object RevisionChanged : ConversationRecallBlockReason
    data object HostContextChanged : ConversationRecallBlockReason
    data object SourceRevisionMismatch : ConversationRecallBlockReason
    data object SourceItemNotFound : ConversationRecallBlockReason
    data object ApprovalRevoked : ConversationRecallBlockReason
    data object IdempotencyKeyConflict : ConversationRecallBlockReason
    data object CrossScopeRecallForbidden : ConversationRecallBlockReason
    data object RecallBudgetExceeded : ConversationRecallBlockReason
    data object RecallPermissionDenied : ConversationRecallBlockReason
    data object RecallMemoryNotFound : ConversationRecallBlockReason
    data class RequestFailed(val detail: String?) : ConversationRecallBlockReason

    val userFacingMessageKo: String
        get() = when (this) {
            is Checking -> "서버 기능을 확인하는 중입니다."
            is Offline -> "서버와 연결이 끊겨 확인할 수 없습니다."
            is Unauthorized -> ConnectionExpiredNotice.MESSAGE_KO
            is OldServer -> "이 서버는 이 기능을 지원하지 않습니다(구형 서버)."
            is FeatureDisabled -> "서버에서 이 기능이 꺼져 있습니다."
            is NotBuilt -> "이 서버에는 이 기능이 포함되어 있지 않습니다."
            is UnsupportedPlatform -> "이 플랫폼에서는 지원하지 않습니다."
            is MissingDependency -> "서버에 필요한 구성 요소가 없습니다."
            is Readonly -> "읽기 전용 연결에서는 인용 전송이나 승인 기억 조회·변경을 할 수 없습니다."
            is RevisionChanged,
            is SourceRevisionMismatch,
            -> "원문이 바뀌었습니다. 원문을 다시 확인하고 선택해 주세요."
            is HostContextChanged -> "연결된 Desk 호스트나 프로젝트가 바뀌어 선택을 초기화했습니다."
            is SourceItemNotFound -> "원문이 삭제됐거나 찾을 수 없습니다."
            is ApprovalRevoked -> "승인이 철회됐습니다."
            is IdempotencyKeyConflict -> "같은 요청 키로 다른 내용을 보냈습니다. 새로 다시 보내 주세요."
            is CrossScopeRecallForbidden -> "다른 프로젝트나 공개 범위로는 가져갈 수 없습니다."
            is RecallBudgetExceeded -> "인용 또는 기억 한도(16KiB · 최대 8건)를 넘었습니다. 줄여서 다시 선택해 주세요."
            is RecallPermissionDenied -> "이 원문을 사용할 권한이 없습니다."
            is RecallMemoryNotFound -> "승인한 기억을 찾을 수 없습니다."
            is RequestFailed -> {
                val trimmed = detail?.trim().orEmpty()
                trimmed.ifEmpty { "요청을 처리하지 못했습니다." }
            }
        }

    companion object {
        fun fromCapabilityReason(raw: String?): ConversationRecallBlockReason = when (raw?.trim()?.lowercase()) {
            "not_built" -> NotBuilt
            "unsupported_platform" -> UnsupportedPlatform
            "missing_dependency" -> MissingDependency
            else -> FeatureDisabled
        }
    }
}

@Immutable
sealed interface ConversationRecallGate {
    data class Allowed(val capabilityId: String) : ConversationRecallGate
    data class Blocked(val reason: ConversationRecallBlockReason) : ConversationRecallGate

    val isAllowed: Boolean
        get() = this is Allowed

    val blockReason: ConversationRecallBlockReason?
        get() = (this as? Blocked)?.reason
}

object ConversationRecallPolicy {
    private val recallSpecificCodes: Set<String> = setOf(
        "source_revision_mismatch",
        "source_item_not_found",
        "approval_revoked",
        "idempotency_key_conflict",
        "cross_scope_recall_forbidden",
        "recall_budget_exceeded",
        "recall_permission_denied",
        "recall_memory_not_found",
    )

    fun isValidSha256Hex(raw: String): Boolean =
        raw.length == 64 && raw.all { ch -> ch in '0'..'9' || ch in 'a'..'f' }

    fun isValidMemoryId(raw: String): Boolean {
        val trimmed = raw.trim()
        if (trimmed.isEmpty() || trimmed.length > ConversationRecallContract.MAX_IDENTIFIER_CHARS) {
            return false
        }
        return trimmed.all { ch ->
            ch in '0'..'9' || ch in 'A'..'Z' || ch in 'a'..'z' || ch == '-' || ch == '_'
        }
    }

    fun canonicalizeQuoteRefs(refs: List<QuoteRef>): List<QuoteRef> {
        val seen = LinkedHashSet<String>()
        val result = ArrayList<QuoteRef>(minOf(refs.size, ConversationRecallContract.MAX_QUOTE_REFS))
        for (ref in refs) {
            val sid = ref.sessionId.trim()
            val iid = ref.itemId.trim()
            val sha = ref.contentSha256.trim()
            if (sid.isEmpty() ||
                sid.length > ConversationRecallContract.MAX_IDENTIFIER_CHARS ||
                iid.isEmpty() ||
                iid.length > ConversationRecallContract.MAX_IDENTIFIER_CHARS ||
                ref.contentRevision < 1L ||
                !isValidSha256Hex(sha)
            ) {
                continue
            }
            val key = "$sid::$iid"
            if (seen.add(key)) {
                result.add(
                    QuoteRef(
                        sessionId = sid,
                        itemId = iid,
                        contentRevision = ref.contentRevision,
                        contentSha256 = sha,
                    ),
                )
            }
            if (result.size == ConversationRecallContract.MAX_QUOTE_REFS) {
                break
            }
        }
        return result
    }

    fun validateQuoteRefsForSend(refs: List<QuoteRef>): List<QuoteRef> {
        if (refs.size > ConversationRecallContract.MAX_QUOTE_REFS) {
            throw ConversationRecallApiException(
                statusCode = 422,
                code = "recall_budget_exceeded",
                serverMessage = "Quoted references exceed the maximum of ${ConversationRecallContract.MAX_QUOTE_REFS} items per request.",
            )
        }
        val canonical = ArrayList<QuoteRef>(refs.size)
        val seen = LinkedHashSet<String>()
        for (ref in refs) {
            val sid = ref.sessionId.trim()
            val iid = ref.itemId.trim()
            val sha = ref.contentSha256.trim()
            if (sid.isEmpty() ||
                sid.length > ConversationRecallContract.MAX_IDENTIFIER_CHARS ||
                iid.isEmpty() ||
                iid.length > ConversationRecallContract.MAX_IDENTIFIER_CHARS ||
                ref.contentRevision < 1L ||
                !isValidSha256Hex(sha)
            ) {
                throw IllegalArgumentException("인용 참조 형식이 올바르지 않아 요청을 중단했습니다.")
            }
            val key = "$sid::$iid"
            if (seen.add(key)) {
                canonical.add(
                    QuoteRef(
                        sessionId = sid,
                        itemId = iid,
                        contentRevision = ref.contentRevision,
                        contentSha256 = sha,
                    ),
                )
            }
        }
        return canonical
    }

    fun intersectVerifiedQuotesWithConsent(
        verified: List<QuoteRef>,
        currentAttached: List<AttachedQuoteDraft>,
    ): List<QuoteRef> {
        if (verified.isEmpty() || currentAttached.isEmpty()) return emptyList()
        val consentById = currentAttached.associateBy { it.ref.id }
        val allowed = verified.filter { verifiedRef ->
            val consented = consentById[verifiedRef.id]?.ref ?: return@filter false
            consented.contentRevision == verifiedRef.contentRevision &&
                consented.contentSha256 == verifiedRef.contentSha256
        }
        return canonicalizeQuoteRefs(allowed)
    }

    fun validateExcludeMemoryIds(ids: Collection<String>): List<String> {
        if (ids.size > ConversationRecallContract.MAX_EXCLUDE_MEMORY_IDS) {
            throw IllegalArgumentException("제외할 기억은 최대 64개까지 선택할 수 있습니다.")
        }
        val unique = HashSet<String>(ids.size)
        for (raw in ids) {
            val trimmed = raw.trim()
            if (!isValidMemoryId(trimmed)) {
                throw IllegalArgumentException("유효하지 않은 기억 식별자가 포함되어 있어 요청을 중단했습니다.")
            }
            unique.add(trimmed)
        }
        return unique.sorted()
    }

    fun validatedSendableExcludeMemoryIds(
        excluded: Set<String>,
        plannedIds: List<String>,
    ): List<String> {
        val validated = validateExcludeMemoryIds(excluded)
        if (validated.isEmpty() || plannedIds.isEmpty()) return emptyList()
        val plannedSet = plannedIds.toSet()
        return validated.filter { it in plannedSet }
    }

    fun isRecallSpecificErrorCode(
        code: String?,
        capability: String?,
    ): Boolean {
        val rawCode = code?.trim()?.lowercase().orEmpty()
        if (rawCode.isEmpty()) return false
        if (rawCode == "capability_unavailable") {
            return capability == ConversationRecallContract.QUOTE_CAPABILITY_ID ||
                capability == ConversationRecallContract.APPROVED_RECALL_CAPABILITY_ID
        }
        return rawCode in recallSpecificCodes
    }

    fun isRecallSendError(
        error: Throwable,
        sentQuotes: Boolean,
        sentExcludes: Boolean,
    ): Boolean {
        if (!sentQuotes && !sentExcludes) return false
        if (error is ConversationRecallApiException) {
            val normalizedCode = error.code.trim().lowercase()
            if (normalizedCode == "capability_unavailable") {
                return (sentQuotes && error.capability == ConversationRecallContract.QUOTE_CAPABILITY_ID) ||
                    (sentExcludes && error.capability == ConversationRecallContract.APPROVED_RECALL_CAPABILITY_ID)
            }
            return normalizedCode in recallSpecificCodes
        }
        return false
    }

    fun evaluateQuoteGate(
        capabilities: ConversationRecallCapabilities?,
        isConnected: Boolean,
        authExpired: Boolean,
        scope: String?,
        forWrite: Boolean,
    ): ConversationRecallGate {
        if (authExpired) {
            return ConversationRecallGate.Blocked(ConversationRecallBlockReason.Unauthorized)
        }
        if (!isConnected || scope.isNullOrBlank()) {
            return ConversationRecallGate.Blocked(ConversationRecallBlockReason.Offline)
        }
        if (forWrite && !MobileScope.isMobileOwner(scope)) {
            return ConversationRecallGate.Blocked(ConversationRecallBlockReason.Readonly)
        }
        if (capabilities == null) {
            return ConversationRecallGate.Blocked(ConversationRecallBlockReason.Checking)
        }
        if (capabilities.isQuoteAvailable) {
            return ConversationRecallGate.Allowed(ConversationRecallContract.QUOTE_CAPABILITY_ID)
        }
        return ConversationRecallGate.Blocked(
            capabilities.conversationQuote.blockReason ?: ConversationRecallBlockReason.OldServer,
        )
    }

    fun evaluateApprovedRecallGate(
        capabilities: ConversationRecallCapabilities?,
        isConnected: Boolean,
        authExpired: Boolean,
        scope: String?,
    ): ConversationRecallGate {
        if (authExpired) {
            return ConversationRecallGate.Blocked(ConversationRecallBlockReason.Unauthorized)
        }
        if (!isConnected || scope.isNullOrBlank()) {
            return ConversationRecallGate.Blocked(ConversationRecallBlockReason.Offline)
        }
        if (!MobileScope.isMobileOwner(scope)) {
            return ConversationRecallGate.Blocked(ConversationRecallBlockReason.Readonly)
        }
        if (capabilities == null) {
            return ConversationRecallGate.Blocked(ConversationRecallBlockReason.Checking)
        }
        if (capabilities.isApprovedRecallAvailable) {
            return ConversationRecallGate.Allowed(ConversationRecallContract.APPROVED_RECALL_CAPABILITY_ID)
        }
        return ConversationRecallGate.Blocked(
            capabilities.approvedRecall.blockReason ?: ConversationRecallBlockReason.OldServer,
        )
    }

    fun classifyApiError(
        statusCode: Int,
        code: String?,
        serverMessage: String?,
        reason: String? = null,
    ): ConversationRecallBlockReason {
        val normalized = code?.trim()?.lowercase().orEmpty()
        if (statusCode == 401 || normalized == "unauthorized" || normalized == "sign_in_required") {
            return ConversationRecallBlockReason.Unauthorized
        }
        if (normalized == "capability_unavailable") {
            return ConversationRecallBlockReason.fromCapabilityReason(reason)
        }
        return classifyCode(normalized.ifEmpty { "http_$statusCode" }, fallbackMessage = serverMessage)
    }

    fun classifyError(error: Throwable): ConversationRecallBlockReason = when (error) {
        is ConversationRecallApiException -> classifyApiError(
            statusCode = error.statusCode,
            code = error.code,
            serverMessage = error.serverMessage,
            reason = error.reason,
        )
        is IOException -> ConversationRecallBlockReason.Offline
        else -> {
            val className = error::class.simpleName.orEmpty()
            when (className) {
                "UnauthorizedSessionException" -> ConversationRecallBlockReason.Unauthorized
                "HostNotConnectedException" -> ConversationRecallBlockReason.Offline
                else -> ConversationRecallBlockReason.RequestFailed(error.message)
            }
        }
    }

    fun classifyCode(
        code: String,
        fallbackMessage: String? = null,
    ): ConversationRecallBlockReason = when (code.trim().lowercase()) {
        "unauthorized", "sign_in_required" -> ConversationRecallBlockReason.Unauthorized
        "capability_unavailable" -> ConversationRecallBlockReason.FeatureDisabled
        "forbidden", "mobile_readonly", "mobile_scope_denied", "readonly_scope" -> ConversationRecallBlockReason.Readonly
        "source_revision_mismatch" -> ConversationRecallBlockReason.SourceRevisionMismatch
        "source_item_not_found" -> ConversationRecallBlockReason.SourceItemNotFound
        "approval_revoked" -> ConversationRecallBlockReason.ApprovalRevoked
        "idempotency_key_conflict" -> ConversationRecallBlockReason.IdempotencyKeyConflict
        "cross_scope_recall_forbidden" -> ConversationRecallBlockReason.CrossScopeRecallForbidden
        "recall_budget_exceeded" -> ConversationRecallBlockReason.RecallBudgetExceeded
        "recall_permission_denied" -> ConversationRecallBlockReason.RecallPermissionDenied
        "recall_memory_not_found" -> ConversationRecallBlockReason.RecallMemoryNotFound
        "host_context_changed" -> ConversationRecallBlockReason.HostContextChanged
        "http_404", "not_found" -> ConversationRecallBlockReason.OldServer
        else -> ConversationRecallBlockReason.RequestFailed(fallbackMessage)
    }

    fun visibilityLabelKo(raw: String): String = when (raw.trim().lowercase()) {
        ConversationRecallContract.VISIBILITY_PRIVATE_SESSION -> "개인 대화"
        ConversationRecallContract.VISIBILITY_SHARED_ROOM -> "공유 방"
        else -> raw.ifBlank { "알 수 없음" }
    }

    fun authorLabelKo(raw: String): String = when (raw.trim().lowercase()) {
        ConversationRecallContract.SPEAKER_OWNER -> "나(소유자)"
        else -> raw.ifBlank { "작성자 미확인" }
    }

    fun skippedReasonLabelKo(code: String): String = when (code.trim().lowercase()) {
        "excluded_this_request" -> "이번에는 뺌"
        "quoted_this_request" -> "이번만 인용과 중복"
        "duplicate_content" -> "같은 내용 중복"
        "recall_budget_exceeded" -> "예산 초과"
        "source_revision_mismatch" -> "원문 변경됨"
        "source_item_not_found" -> "원문 없음"
        "approval_revoked" -> "철회됨"
        "approval_superseded" -> "대체됨"
        "approval_invalidated" -> "무효 처리됨"
        "cross_scope_recall_forbidden" -> "범위 불일치"
        "recall_permission_denied" -> "권한 없음"
        "not_first_delivery" -> "첫 전달 아님"
        "memory_fallback_withheld" -> "대체 실행 보류"
        else -> code
    }

    fun auditActionLabelKo(action: String): String = when (action.trim().lowercase()) {
        "search_owner" -> "내 지시 검색"
        "source_read" -> "원문 조회"
        "one_shot_quote" -> "이번만 인용"
        "memory_approve" -> "기억 승인"
        "memory_supersede" -> "기억 대체"
        "memory_revoke" -> "기억 철회"
        "memory_recall_plan" -> "새 대화 회상 계획"
        "memory_recall_deliver" -> "새 대화 회상 전달"
        "audit_read" -> "감사 기록 조회"
        else -> action
    }

    fun auditDecisionLabelKo(decision: String): String = when (decision.trim().lowercase()) {
        "allow" -> "허용"
        "deny" -> "거절"
        "revoke" -> "철회"
        "invalidate" -> "무효"
        else -> decision
    }
}
