package com.agentflow.mobile.core.model

import androidx.compose.runtime.Immutable

enum class ApprovalReadFailureKind {
    FORBIDDEN,
    SERVER_ERROR,
    OFFLINE,
    MALFORMED_RESPONSE,
}

@Immutable
data class HostSessionKey(
    val hostId: String,
    val baseUrl: String,
    val pairedAtEpochMs: Long,
)

fun HostProfile.toSessionKey(): HostSessionKey = HostSessionKey(
    hostId = id,
    baseUrl = baseUrl,
    pairedAtEpochMs = pairedAtEpochMs,
)

@Immutable
sealed interface ApprovalFeedState {
    @Immutable
    data class Loaded(val items: List<BotApprovalItem>) : ApprovalFeedState {
        val isEmpty: Boolean
            get() = items.isEmpty()
    }

    @Immutable
    data class Error(
        val kind: ApprovalReadFailureKind,
        val message: String,
        val httpStatus: Int? = null,
    ) : ApprovalFeedState
}

@Immutable
data class ApprovalFeedEntry(
    val sessionKey: HostSessionKey,
    val generation: Long,
    val feedState: ApprovalFeedState,
)

@Immutable
sealed interface ApprovalScreenReadState {
    data object Disconnected : ApprovalScreenReadState
    data object AuthExpired : ApprovalScreenReadState
    data object Loading : ApprovalScreenReadState
    data object Authoritative : ApprovalScreenReadState

    @Immutable
    data class Error(
        val kind: ApprovalReadFailureKind,
        val message: String,
        val httpStatus: Int? = null,
    ) : ApprovalScreenReadState
}

enum class ApprovalLifecycleState {
    PENDING,
    DISPATCHING,
    ACCEPTED_AWAITING_SNAPSHOT,
    TERMINAL_CONFLICT,
    REFUSED,
}

enum class ApprovalDispatchOutcomeKind {
    PENDING_RESPONSE,
    ACCEPTED,
    REJECTED_BY_SERVER,
    AMBIGUOUS_NETWORK_ERROR,
    BLOCKED_BEFORE_DISPATCH,
}

@Immutable
data class ApprovalDispatchMetrics(
    val totalDispatchAttempts: Int = 0,
    val acceptedDispatches: Int = 0,
    val failedDispatches: Int = 0,
    val ambiguousDispatches: Int = 0,
    val blockedBeforeDispatch: Int = 0,
    val byApprovalId: Map<String, Int> = emptyMap(),
)

@Immutable
data class ApprovalDispatchRecord(
    val recordId: Long,
    val approvalId: String,
    val action: String,
    val dispatchedToNetwork: Boolean,
    val outcome: ApprovalDispatchOutcomeKind,
    val httpStatus: Int?,
    val errorCode: String?,
    val totalDispatchCountAfter: Int,
)

@Immutable
data class ApprovalDispatchSnapshot(
    val metrics: ApprovalDispatchMetrics = ApprovalDispatchMetrics(),
    val states: Map<String, ApprovalLifecycleState> = emptyMap(),
    val records: List<ApprovalDispatchRecord> = emptyList(),
)
