package com.agentflow.mobile.domain.approval

import com.agentflow.mobile.core.model.ApprovalDispatchMetrics
import com.agentflow.mobile.core.model.ApprovalDispatchRecord
import com.agentflow.mobile.core.model.ApprovalDispatchSnapshot
import com.agentflow.mobile.core.model.ApprovalFeedState
import com.agentflow.mobile.core.model.ApprovalLifecycleState
import javax.inject.Inject
import javax.inject.Singleton
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock

@Singleton
class ApprovalFeedStateStore @Inject constructor() {
    private val mutableState = MutableStateFlow<ApprovalFeedState?>(null)
    val state: StateFlow<ApprovalFeedState?> = mutableState.asStateFlow()

    fun record(feedState: ApprovalFeedState) {
        mutableState.value = feedState
    }

    fun reset() {
        mutableState.value = null
    }
}

@Singleton
class ApprovalDispatchLedger @Inject constructor() {
    private val lock = Mutex()
    private val inFlightIds = mutableSetOf<String>()
    private val mutableSnapshot = MutableStateFlow(ApprovalDispatchSnapshot())
    val state: StateFlow<ApprovalDispatchSnapshot> = mutableSnapshot.asStateFlow()

    fun snapshot(): ApprovalDispatchSnapshot = mutableSnapshot.value

    fun stateOf(approvalId: String): ApprovalLifecycleState =
        mutableSnapshot.value.states[approvalId] ?: ApprovalLifecycleState.PENDING

    suspend fun tryBeginFlight(approvalId: String): Boolean = lock.withLock {
        if (!inFlightIds.add(approvalId)) {
            return@withLock false
        }
        val current = mutableSnapshot.value
        mutableSnapshot.value = current.copy(
            states = current.states + (approvalId to ApprovalLifecycleState.DISPATCHING),
        )
        true
    }

    suspend fun recordBlockedBeforeDispatch(
        approvalId: String,
        action: String,
        nextState: ApprovalLifecycleState?,
        httpStatus: Int? = null,
        errorCode: String? = null,
        releaseFlight: Boolean = false,
    ) = lock.withLock {
        if (releaseFlight) {
            inFlightIds.remove(approvalId)
        }
        val current = mutableSnapshot.value
        val nextMetrics = current.metrics.copy(
            blockedBeforeDispatch = current.metrics.blockedBeforeDispatch + 1,
        )
        val nextStates = if (nextState != null) {
            current.states + (approvalId to nextState)
        } else {
            current.states
        }
        val nextRecord = ApprovalDispatchRecord(
            approvalId = approvalId,
            action = action,
            dispatchedToNetwork = false,
            httpStatus = httpStatus,
            errorCode = errorCode,
            totalDispatchCountAfter = nextMetrics.totalDispatchAttempts,
        )
        mutableSnapshot.value = current.copy(
            metrics = nextMetrics,
            states = nextStates,
            records = (current.records + nextRecord).takeLast(MAX_RECORDS),
        )
    }

    suspend fun recordNetworkDispatch(
        approvalId: String,
        action: String,
        accepted: Boolean,
        httpStatus: Int?,
        errorCode: String?,
        nextState: ApprovalLifecycleState,
    ) = lock.withLock {
        inFlightIds.remove(approvalId)
        val current = mutableSnapshot.value
        val previousForId = current.metrics.byApprovalId[approvalId] ?: 0
        val nextTotal = current.metrics.totalDispatchAttempts + 1
        val nextMetrics = current.metrics.copy(
            totalDispatchAttempts = nextTotal,
            acceptedDispatches = current.metrics.acceptedDispatches + if (accepted) 1 else 0,
            failedDispatches = current.metrics.failedDispatches + if (accepted) 0 else 1,
            byApprovalId = current.metrics.byApprovalId + (approvalId to (previousForId + 1)),
        )
        val nextRecord = ApprovalDispatchRecord(
            approvalId = approvalId,
            action = action,
            dispatchedToNetwork = true,
            httpStatus = httpStatus,
            errorCode = errorCode,
            totalDispatchCountAfter = nextTotal,
        )
        mutableSnapshot.value = current.copy(
            metrics = nextMetrics,
            states = current.states + (approvalId to nextState),
            records = (current.records + nextRecord).takeLast(MAX_RECORDS),
        )
    }

    suspend fun releaseFlightOnException(approvalId: String) = lock.withLock {
        inFlightIds.remove(approvalId)
        val current = mutableSnapshot.value
        if (current.states[approvalId] == ApprovalLifecycleState.DISPATCHING) {
            mutableSnapshot.value = current.copy(
                states = current.states + (approvalId to ApprovalLifecycleState.REFUSED),
            )
        }
    }

    suspend fun reconcileAuthoritativePending(pendingIds: Set<String>) = lock.withLock {
        val current = mutableSnapshot.value
        val retained = current.states.filter { (id, lifecycle) ->
            id in inFlightIds ||
                id in pendingIds ||
                lifecycle == ApprovalLifecycleState.TERMINAL_CONFLICT
        }
        if (retained != current.states) {
            mutableSnapshot.value = current.copy(states = retained)
        }
    }

    suspend fun reset() = lock.withLock {
        inFlightIds.clear()
        mutableSnapshot.value = ApprovalDispatchSnapshot()
    }

    private companion object {
        const val MAX_RECORDS = 128
    }
}
