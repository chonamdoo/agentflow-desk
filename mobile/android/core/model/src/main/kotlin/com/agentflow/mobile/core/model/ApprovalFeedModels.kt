package com.agentflow.mobile.core.model

import androidx.compose.runtime.Immutable

enum class ApprovalReadFailureKind {
    FORBIDDEN,
    SERVER_ERROR,
    OFFLINE,
    MALFORMED_RESPONSE,
}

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

@Immutable
data class ApprovalDispatchMetrics(
    val totalDispatchAttempts: Int = 0,
    val acceptedDispatches: Int = 0,
    val failedDispatches: Int = 0,
    val blockedBeforeDispatch: Int = 0,
    val byApprovalId: Map<String, Int> = emptyMap(),
)

@Immutable
data class ApprovalDispatchRecord(
    val approvalId: String,
    val action: String,
    val dispatchedToNetwork: Boolean,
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
