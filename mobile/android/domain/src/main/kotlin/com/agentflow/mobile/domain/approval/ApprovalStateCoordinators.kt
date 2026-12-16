package com.agentflow.mobile.domain.approval

import com.agentflow.mobile.core.model.ApprovalDispatchOutcomeKind
import com.agentflow.mobile.core.model.ApprovalDispatchRecord
import com.agentflow.mobile.core.model.ApprovalDispatchSnapshot
import com.agentflow.mobile.core.model.ApprovalFeedEntry
import com.agentflow.mobile.core.model.ApprovalFeedState
import com.agentflow.mobile.core.model.ApprovalLifecycleState
import com.agentflow.mobile.core.model.HostSessionKey
import java.util.concurrent.atomic.AtomicLong
import javax.inject.Inject
import javax.inject.Singleton
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow

@Singleton
class ApprovalFeedStateStore @Inject constructor() {
    private val lock = Any()
    private val generationSeq = AtomicLong(0L)
    private val mutableState = MutableStateFlow<ApprovalFeedEntry?>(null)
    val state: StateFlow<ApprovalFeedEntry?> = mutableState.asStateFlow()

    fun nextGeneration(): Long = generationSeq.incrementAndGet()

    fun record(sessionKey: HostSessionKey, generation: Long, feedState: ApprovalFeedState) {
        synchronized(lock) {
            val current = mutableState.value
            if (current != null && current.sessionKey == sessionKey && generation < current.generation) {
                return
            }
            mutableState.value = ApprovalFeedEntry(
                sessionKey = sessionKey,
                generation = generation,
                feedState = feedState,
            )
        }
    }

    fun recordFetchFailure(sessionKey: HostSessionKey, generation: Long, error: ApprovalFeedState.Error) {
        synchronized(lock) {
            val current = mutableState.value
            if (current != null && current.sessionKey == sessionKey) {
                if (generation < current.generation) return
                if (generation == current.generation && current.feedState is ApprovalFeedState.Error) return
            }
            mutableState.value = ApprovalFeedEntry(
                sessionKey = sessionKey,
                generation = generation,
                feedState = error,
            )
        }
    }

    fun clearForSession(sessionKey: HostSessionKey) {
        synchronized(lock) {
            if (mutableState.value?.sessionKey == sessionKey) {
                mutableState.value = null
            }
        }
    }

    fun reset() {
        synchronized(lock) {
            mutableState.value = null
        }
    }
}

@Singleton
class ApprovalDispatchLedger @Inject constructor() {
    private val lock = Any()
    private val recordSeq = AtomicLong(0L)
    private var sessionGeneration: Long = 0L
    private val inFlightIds = mutableSetOf<String>()
    private val mutableSnapshot = MutableStateFlow(ApprovalDispatchSnapshot())
    val state: StateFlow<ApprovalDispatchSnapshot> = mutableSnapshot.asStateFlow()

    fun snapshot(): ApprovalDispatchSnapshot = mutableSnapshot.value

    fun currentGeneration(): Long = synchronized(lock) { sessionGeneration }

    fun stateOf(approvalId: String): ApprovalLifecycleState =
        mutableSnapshot.value.states[approvalId] ?: ApprovalLifecycleState.PENDING

    fun isInFlight(approvalId: String): Boolean = synchronized(lock) {
        approvalId in inFlightIds
    }

    fun tryBeginFlight(approvalId: String): Boolean = tryBeginFlightForGeneration(approvalId) != null

    fun tryBeginFlightForGeneration(approvalId: String): Long? = synchronized(lock) {
        if (!inFlightIds.add(approvalId)) {
            return null
        }
        val current = mutableSnapshot.value
        mutableSnapshot.value = current.copy(
            states = current.states + (approvalId to ApprovalLifecycleState.DISPATCHING),
        )
        sessionGeneration
    }

    fun recordBlockedBeforeDispatch(
        approvalId: String,
        action: String,
        nextState: ApprovalLifecycleState?,
        httpStatus: Int? = null,
        errorCode: String? = null,
        releaseFlight: Boolean = false,
        expectedGeneration: Long? = null,
    ) {
        synchronized(lock) {
            if (expectedGeneration != null && expectedGeneration != sessionGeneration) {
                return
            }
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
                recordId = recordSeq.incrementAndGet(),
                approvalId = approvalId,
                action = action,
                dispatchedToNetwork = false,
                outcome = ApprovalDispatchOutcomeKind.BLOCKED_BEFORE_DISPATCH,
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
    }

    fun beginNetworkDispatch(
        approvalId: String,
        action: String,
    ): Long = requireNotNull(beginNetworkDispatchForGeneration(approvalId, action, null))

    fun beginNetworkDispatchForGeneration(
        approvalId: String,
        action: String,
        expectedGeneration: Long?,
    ): Long? = synchronized(lock) {
        if (expectedGeneration != null && expectedGeneration != sessionGeneration) {
            return null
        }
        val current = mutableSnapshot.value
        val previousForId = current.metrics.byApprovalId[approvalId] ?: 0
        val nextTotal = current.metrics.totalDispatchAttempts + 1
        val nextMetrics = current.metrics.copy(
            totalDispatchAttempts = nextTotal,
            byApprovalId = current.metrics.byApprovalId + (approvalId to (previousForId + 1)),
        )
        val id = recordSeq.incrementAndGet()
        val nextRecord = ApprovalDispatchRecord(
            recordId = id,
            approvalId = approvalId,
            action = action,
            dispatchedToNetwork = true,
            outcome = ApprovalDispatchOutcomeKind.PENDING_RESPONSE,
            httpStatus = null,
            errorCode = null,
            totalDispatchCountAfter = nextTotal,
        )
        mutableSnapshot.value = current.copy(
            metrics = nextMetrics,
            states = current.states + (approvalId to ApprovalLifecycleState.DISPATCHING),
            records = (current.records + nextRecord).takeLast(MAX_RECORDS),
        )
        id
    }

    fun completeNetworkDispatch(
        recordId: Long,
        approvalId: String,
        outcome: ApprovalDispatchOutcomeKind,
        httpStatus: Int?,
        errorCode: String?,
        nextState: ApprovalLifecycleState,
        expectedGeneration: Long? = null,
    ) {
        synchronized(lock) {
            if (expectedGeneration != null && expectedGeneration != sessionGeneration) {
                return
            }
            inFlightIds.remove(approvalId)
            val current = mutableSnapshot.value
            val nextMetrics = current.metrics.copy(
                acceptedDispatches = current.metrics.acceptedDispatches +
                    if (outcome == ApprovalDispatchOutcomeKind.ACCEPTED) 1 else 0,
                failedDispatches = current.metrics.failedDispatches +
                    if (outcome == ApprovalDispatchOutcomeKind.REJECTED_BY_SERVER) 1 else 0,
                ambiguousDispatches = current.metrics.ambiguousDispatches +
                    if (outcome == ApprovalDispatchOutcomeKind.AMBIGUOUS_NETWORK_ERROR) 1 else 0,
            )
            val updatedRecords = current.records.map { record ->
                if (record.recordId == recordId) {
                    record.copy(
                        outcome = outcome,
                        httpStatus = httpStatus,
                        errorCode = errorCode,
                    )
                } else {
                    record
                }
            }
            mutableSnapshot.value = current.copy(
                metrics = nextMetrics,
                states = current.states + (approvalId to nextState),
                records = updatedRecords,
            )
        }
    }

    fun releaseFlightOnException(
        approvalId: String,
        expectedGeneration: Long? = null,
    ) {
        synchronized(lock) {
            if (expectedGeneration != null && expectedGeneration != sessionGeneration) {
                return
            }
            inFlightIds.remove(approvalId)
            val current = mutableSnapshot.value
            if (current.states[approvalId] == ApprovalLifecycleState.DISPATCHING) {
                mutableSnapshot.value = current.copy(
                    states = current.states + (approvalId to ApprovalLifecycleState.REFUSED),
                )
            }
        }
    }

    fun reconcileAuthoritativePending(
        pendingIds: Set<String>,
        expectedGeneration: Long? = null,
    ) {
        synchronized(lock) {
            if (expectedGeneration != null && expectedGeneration != sessionGeneration) {
                return
            }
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
    }

    fun reset() {
        synchronized(lock) {
            sessionGeneration += 1L
            inFlightIds.clear()
            mutableSnapshot.value = ApprovalDispatchSnapshot()
        }
    }

    private companion object {
        const val MAX_RECORDS = 128
    }
}
