package com.agentflow.mobile.domain.subagent

import androidx.compose.runtime.Immutable
import com.agentflow.mobile.core.model.DeskRealtimeEvent
import com.agentflow.mobile.core.model.SubagentControlPolicy
import com.agentflow.mobile.core.model.SubagentItem
import com.agentflow.mobile.core.model.SubagentStatus
import com.agentflow.mobile.core.model.SubagentStopErrorKind
import com.agentflow.mobile.core.model.SubagentStopException
import com.agentflow.mobile.core.model.SubagentStopOutcomeStatus
import com.agentflow.mobile.core.model.formatSubagentStopErrorKo
import com.agentflow.mobile.domain.repository.UnauthorizedSessionException
import kotlinx.collections.immutable.ImmutableList
import kotlinx.collections.immutable.ImmutableMap
import kotlinx.collections.immutable.ImmutableSet
import kotlinx.collections.immutable.persistentListOf
import kotlinx.collections.immutable.persistentMapOf
import kotlinx.collections.immutable.persistentSetOf
import kotlinx.collections.immutable.toImmutableList
import kotlinx.collections.immutable.toImmutableMap
import kotlinx.collections.immutable.toImmutableSet

@Immutable
data class SubagentItemNotice(
    val message: String,
    val isError: Boolean,
)

@Immutable
data class SubagentUiState(
    val items: ImmutableList<SubagentItem> = persistentListOf(),
    val stoppingItemIds: ImmutableSet<String> = persistentSetOf(),
    val stopRequestedItemIds: ImmutableSet<String> = persistentSetOf(),
    val stopUnknownItemIds: ImmutableSet<String> = persistentSetOf(),
    val noticesByItemId: ImmutableMap<String, SubagentItemNotice> = persistentMapOf(),
)

sealed interface SubagentStopBeginResult {
    data class Proceed(
        val sessionId: String,
        val itemId: String,
        val controlId: String,
        val uiState: SubagentUiState,
    ) : SubagentStopBeginResult

    data object Denied : SubagentStopBeginResult
}

data class SubagentStopFailureEffect(
    val uiState: SubagentUiState,
    val shouldRefreshSnapshot: Boolean,
    val isUnauthorized: Boolean,
)

class SubagentControlCoordinator {
    private var sessionId: String = ""
    private val expiredControlIds = mutableSetOf<String>()
    private val itemsById = linkedMapOf<String, SubagentItem>()
    private val stoppingControlByItemId = mutableMapOf<String, String>()
    private val stopRequestedItemIds = mutableSetOf<String>()
    private val stopUnknownItemIds = mutableSetOf<String>()
    private val noticesByItemId = mutableMapOf<String, SubagentItemNotice>()

    fun currentState(): SubagentUiState = snapshotUiState()

    fun reset(newSessionId: String): SubagentUiState {
        sessionId = newSessionId
        expiredControlIds.clear()
        itemsById.clear()
        stoppingControlByItemId.clear()
        stopRequestedItemIds.clear()
        stopUnknownItemIds.clear()
        noticesByItemId.clear()
        return snapshotUiState()
    }

    fun clearAllControlIds(): SubagentUiState {
        val inFlightIds = stoppingControlByItemId.keys.toSet()
        stoppingControlByItemId.values.forEach { expiredControlIds.add(it) }
        stoppingControlByItemId.clear()
        val updated = linkedMapOf<String, SubagentItem>()
        for ((id, item) in itemsById) {
            item.controlId?.let { expiredControlIds.add(it) }
            updated[id] = item.withoutControl()
            if (id in inFlightIds && item.status == SubagentStatus.IN_PROGRESS) {
                stopUnknownItemIds.add(id)
                stopRequestedItemIds.remove(id)
                noticesByItemId[id] = SubagentItemNotice(
                    message = "연결이 끊어져 중지 요청 전달 결과를 확인하지 못했습니다. 최신 상태를 확인해 주세요.",
                    isError = true,
                )
            }
        }
        itemsById.clear()
        itemsById.putAll(updated)
        return snapshotUiState()
    }

    fun reconcileSnapshot(
        targetSessionId: String,
        snapshotItems: List<SubagentItem>,
    ): SubagentUiState {
        if (targetSessionId != sessionId) {
            reset(targetSessionId)
        }
        val validated = SubagentControlPolicy.validateControls(targetSessionId, snapshotItems)
        val nextById = validated.associateBy { it.itemId }
        for ((prevId, prevItem) in itemsById) {
            val nextItem = nextById[prevId]
            val sameRunningTarget = nextItem != null &&
                nextItem.status == SubagentStatus.IN_PROGRESS &&
                nextItem.childThreadId == prevItem.childThreadId
            if (!sameRunningTarget) {
                prevItem.controlId?.let { expiredControlIds.add(it) }
                if (nextItem == null || nextItem.status.isTerminal) {
                    stoppingControlByItemId.remove(prevId)
                    stopRequestedItemIds.remove(prevId)
                    stopUnknownItemIds.remove(prevId)
                    noticesByItemId.remove(prevId)
                }
            }
        }
        itemsById.clear()
        for (item in validated) {
            val blockedByLifecycle = item.itemId in stopRequestedItemIds ||
                item.itemId in stopUnknownItemIds ||
                item.itemId in stoppingControlByItemId ||
                (item.controlId != null && item.controlId in expiredControlIds)
            val reconciled = if (blockedByLifecycle) item.withoutControl() else item
            itemsById[reconciled.itemId] = reconciled
        }
        return snapshotUiState()
    }

    fun applyRealtimeEvent(event: DeskRealtimeEvent.SubagentItemUpdated): SubagentUiState? {
        if (sessionId.isEmpty() || event.sessionId != sessionId) return null
        val incoming = event.item
        val previous = itemsById[incoming.itemId]
        val mergedBase = if (previous != null) {
            incoming.copy(
                parentThreadId = incoming.parentThreadId.ifBlank { previous.parentThreadId },
                childThreadId = incoming.childThreadId.ifBlank { previous.childThreadId },
                title = if (incoming.title == "하위 에이전트" && previous.title.isNotBlank()) previous.title else incoming.title,
                agentType = incoming.agentType ?: previous.agentType,
                model = incoming.model ?: previous.model,
                summary = incoming.summary ?: previous.summary,
                stats = incoming.stats ?: previous.stats,
                position = if (incoming.position > 0) incoming.position else previous.position,
                createdAtEpochMs = if (previous.createdAtEpochMs > 0L) previous.createdAtEpochMs else incoming.createdAtEpochMs,
            )
        } else {
            incoming
        }

        if (mergedBase.status.isTerminal) {
            previous?.controlId?.let { expiredControlIds.add(it) }
            incoming.controlId?.let { expiredControlIds.add(it) }
            stoppingControlByItemId.remove(mergedBase.itemId)
            stopRequestedItemIds.remove(mergedBase.itemId)
            stopUnknownItemIds.remove(mergedBase.itemId)
            noticesByItemId.remove(mergedBase.itemId)
            itemsById[mergedBase.itemId] = mergedBase.withoutControl()
            return snapshotUiState()
        }

        val validControlId = SubagentControlPolicy.sanitizeControlId(
            sessionId = sessionId,
            status = mergedBase.status,
            controllable = mergedBase.controllable,
            rawControlId = mergedBase.controlId,
        )
        val blockedByLifecycle = validControlId == null ||
            validControlId in expiredControlIds ||
            mergedBase.itemId in stopRequestedItemIds ||
            mergedBase.itemId in stopUnknownItemIds ||
            mergedBase.itemId in stoppingControlByItemId

        val duplicateOwnerIds = if (!blockedByLifecycle) {
            itemsById.values
                .filter { it.itemId != mergedBase.itemId && it.controlId == validControlId }
                .map { it.itemId }
        } else {
            emptyList()
        }
        if (duplicateOwnerIds.isNotEmpty() && validControlId != null) {
            expiredControlIds.add(validControlId)
            duplicateOwnerIds.forEach { dupId ->
                itemsById[dupId]?.let { itemsById[dupId] = it.withoutControl() }
            }
        }
        val finalItem = if (blockedByLifecycle || duplicateOwnerIds.isNotEmpty()) {
            mergedBase.withoutControl()
        } else {
            mergedBase.copy(controllable = true, controlId = validControlId)
        }
        itemsById[finalItem.itemId] = finalItem
        return snapshotUiState()
    }

    fun beginStop(
        itemId: String,
        canWrite: Boolean,
        isOffline: Boolean,
        authExpired: Boolean,
        isArchived: Boolean,
        parentTurnActive: Boolean = true,
    ): SubagentStopBeginResult {
        val item = itemsById[itemId] ?: return SubagentStopBeginResult.Denied
        val allowed = SubagentControlPolicy.canShowStopControl(
            item = item,
            canWrite = canWrite,
            isOffline = isOffline,
            authExpired = authExpired,
            isArchived = isArchived,
            isStopping = itemId in stoppingControlByItemId,
            isStopRequested = itemId in stopRequestedItemIds,
            isStopUnknown = itemId in stopUnknownItemIds,
            parentTurnActive = parentTurnActive,
        )
        if (!allowed) return SubagentStopBeginResult.Denied
        val controlId = item.controlId ?: return SubagentStopBeginResult.Denied
        if (controlId in expiredControlIds) return SubagentStopBeginResult.Denied
        stoppingControlByItemId[itemId] = controlId
        noticesByItemId.remove(itemId)
        return SubagentStopBeginResult.Proceed(
            sessionId = sessionId,
            itemId = itemId,
            controlId = controlId,
            uiState = snapshotUiState(),
        )
    }

    fun onStopAccepted(
        itemId: String,
        controlId: String,
        outcome: SubagentStopOutcomeStatus,
    ): SubagentUiState {
        expiredControlIds.add(controlId)
        if (stoppingControlByItemId[itemId] == controlId) {
            stoppingControlByItemId.remove(itemId)
        }
        val current = itemsById[itemId]
        if (current != null && (current.controlId == controlId || current.controlId == null)) {
            itemsById[itemId] = current.withoutControl()
        }
        if (current?.status == SubagentStatus.IN_PROGRESS) {
            when (outcome) {
                SubagentStopOutcomeStatus.REQUESTED -> {
                    stopRequestedItemIds.add(itemId)
                    stopUnknownItemIds.remove(itemId)
                    noticesByItemId[itemId] = SubagentItemNotice(
                        message = "중지 요청을 접수했습니다. 종료 반영을 기다리는 중입니다.",
                        isError = false,
                    )
                }
                SubagentStopOutcomeStatus.UNKNOWN -> {
                    stopUnknownItemIds.add(itemId)
                    stopRequestedItemIds.remove(itemId)
                    noticesByItemId[itemId] = SubagentItemNotice(
                        message = "중지 요청 전달 결과를 확인하지 못했습니다. 자동 재시도 없이 최신 상태를 확인해 주세요.",
                        isError = true,
                    )
                }
            }
        }
        return snapshotUiState()
    }

    fun onStopFailed(
        itemId: String,
        controlId: String,
        error: Throwable,
    ): SubagentStopFailureEffect {
        if (stoppingControlByItemId[itemId] == controlId) {
            stoppingControlByItemId.remove(itemId)
        }
        if (error is UnauthorizedSessionException) {
            clearAllControlIds()
            noticesByItemId[itemId] = SubagentItemNotice(
                message = formatSubagentStopErrorKo(SubagentStopErrorKind.UNAUTHORIZED),
                isError = true,
            )
            return SubagentStopFailureEffect(
                uiState = snapshotUiState(),
                shouldRefreshSnapshot = false,
                isUnauthorized = true,
            )
        }
        val kind = (error as? SubagentStopException)?.kind ?: SubagentStopErrorKind.OTHER
        val message = error.message?.trim()?.takeIf { it.isNotEmpty() }
            ?: formatSubagentStopErrorKo(kind)
        var shouldRefresh = false
        when (kind) {
            SubagentStopErrorKind.STALE -> {
                invalidateControl(itemId, controlId)
                shouldRefresh = true
            }
            SubagentStopErrorKind.NOT_CONTROLLABLE -> {
                invalidateControl(itemId, controlId)
            }
            SubagentStopErrorKind.FORBIDDEN, SubagentStopErrorKind.UNAUTHORIZED -> {
                clearAllControlIds()
            }
            SubagentStopErrorKind.NOT_FOUND -> {
                invalidateControl(itemId, controlId)
                shouldRefresh = true
            }
            SubagentStopErrorKind.INVALID_REQUEST -> {
                invalidateControl(itemId, controlId)
            }
            SubagentStopErrorKind.RUNNER_UNAVAILABLE,
            SubagentStopErrorKind.DATABASE_ERROR,
            SubagentStopErrorKind.OTHER,
            -> Unit
        }
        noticesByItemId[itemId] = SubagentItemNotice(
            message = message,
            isError = true,
        )
        return SubagentStopFailureEffect(
            uiState = snapshotUiState(),
            shouldRefreshSnapshot = shouldRefresh,
            isUnauthorized = kind == SubagentStopErrorKind.UNAUTHORIZED,
        )
    }

    fun dismissNotice(itemId: String): SubagentUiState {
        noticesByItemId.remove(itemId)
        return snapshotUiState()
    }

    private fun invalidateControl(itemId: String, controlId: String) {
        expiredControlIds.add(controlId)
        val current = itemsById[itemId]
        if (current != null && current.controlId == controlId) {
            itemsById[itemId] = current.withoutControl()
        }
    }

    private fun snapshotUiState(): SubagentUiState = SubagentUiState(
        items = itemsById.values.toList().toImmutableList(),
        stoppingItemIds = stoppingControlByItemId.keys.toSet().toImmutableSet(),
        stopRequestedItemIds = stopRequestedItemIds.toSet().toImmutableSet(),
        stopUnknownItemIds = stopUnknownItemIds.toSet().toImmutableSet(),
        noticesByItemId = noticesByItemId.toMap().toImmutableMap(),
    )
}
