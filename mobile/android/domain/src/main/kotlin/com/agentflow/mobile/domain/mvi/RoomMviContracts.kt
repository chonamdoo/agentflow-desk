package com.agentflow.mobile.domain.mvi

import com.agentflow.mobile.domain.repository.HeldExecutionState
import androidx.compose.runtime.Immutable
import com.agentflow.mobile.core.model.BotMessagePhase
import com.agentflow.mobile.core.model.ChatAttachmentDraft
import com.agentflow.mobile.core.model.DeskRealtimeEvent
import com.agentflow.mobile.core.model.RoomCardCommitExecution
import com.agentflow.mobile.core.model.RoomCardCommitResult
import com.agentflow.mobile.core.model.RoomMessage
import com.agentflow.mobile.core.model.RoomMessagesPage
import com.agentflow.mobile.core.model.RoomOwnerCard
import com.agentflow.mobile.core.model.RoomOwnerCardStatus
import com.agentflow.mobile.core.model.RoomProgressState
import com.agentflow.mobile.core.model.RoomReplyTarget
import com.agentflow.mobile.core.model.RoomSendMode
import com.agentflow.mobile.core.model.RoomSummary
import com.agentflow.mobile.domain.repository.PendingRoomDelivery
import com.agentflow.mobile.domain.repository.RoomDeliveryContext
import kotlinx.collections.immutable.ImmutableList
import kotlinx.collections.immutable.ImmutableMap
import kotlinx.collections.immutable.ImmutableSet
import kotlinx.collections.immutable.persistentListOf
import kotlinx.collections.immutable.persistentMapOf
import kotlinx.collections.immutable.persistentSetOf
import kotlinx.collections.immutable.toImmutableList
import kotlinx.collections.immutable.toImmutableSet
import kotlinx.collections.immutable.toPersistentMap

@Immutable
data class RoomComposerDraft(
    val composerInput: String = "",
    val replyTarget: RoomReplyTarget = RoomReplyTarget.Auto,
    val attachments: ImmutableList<ChatAttachmentDraft> = persistentListOf(),
) {
    val isEmpty: Boolean
        get() = composerInput.isEmpty() && replyTarget is RoomReplyTarget.Auto && attachments.isEmpty()
}

data class RoomEditSource(
    val roomId: String,
    val turnSeq: Int,
    val name: String,
    val mode: String,
    val members: ImmutableList<String>,
    val memberCount: Int,
    val coordinatorBotId: String?,
)

fun RoomSummary.editSource() = RoomEditSource(
    roomId,
    turnSeq,
    name,
    mode,
    members.ifEmpty { memberDetails.map { it.botId } }.distinct().toImmutableList(),
    memberCount,
    coordinatorBotId,
)

data class RoomMemberRead(
    val request: Long,
    val opening: RoomEditSource,
    val source: RoomSummary? = null,
    val failed: Boolean = false,
    val changed: Boolean = false,
    val observed: RoomEditSource? = null,
) {
    fun observe(room: RoomSummary): RoomMemberRead {
        if (failed || room.roomId != opening.roomId) return this
        val known = source?.editSource() ?: observed ?: opening
        if (room.turnSeq < known.turnSeq) return this
        val incoming = room.editSource()
        if (incoming == known) return this
        if (source != null) return if (changed) this else copy(changed = true)
        if (observed != null && incoming.turnSeq == observed.turnSeq) return copy(failed = true)
        return copy(changed = true, observed = incoming)
    }

    fun accepts(incoming: RoomSummary): Boolean {
        if (failed || incoming.roomId != opening.roomId || incoming.turnSeq < opening.turnSeq) return false
        val known = observed ?: return true
        return incoming.turnSeq > known.turnSeq || incoming.editSource() == known
    }
}

data class RoomMemberSave(
    val request: Long?,
    val source: RoomEditSource,
    val changed: Boolean = false,
)

data class RoomMemberEdit(
    val source: RoomEditSource,
    val request: Long,
    val name: String? = null,
    val botIds: List<String>? = null,
    val mode: String? = null,
)

@Immutable
data class RoomReadStamp internal constructor(val revision: Long, val order: Long) : Comparable<RoomReadStamp> {
    override fun compareTo(other: RoomReadStamp): Int =
        if (revision == other.revision) order.compareTo(other.order) else revision.compareTo(other.revision)
}

@Immutable
data class RoomReceipt internal constructor(
    val detail: RoomSummary,
    val stamp: RoomReadStamp,
    val closedCards: ImmutableSet<String> = persistentSetOf(),
    val cardStamp: RoomReadStamp? = stamp,
)

@Immutable
data class RoomThreadUiState(
    val heldExecutions: ImmutableMap<String, HeldExecutionState> = persistentMapOf(),
    val delivery: RoomDeliveryContext? = null,
    val pending: PendingRoomDelivery? = null,
    val roomId: String? = null,
    val room: RoomSummary? = null,
    val isLoading: Boolean = false,
    val isSending: Boolean = false,
    val sendingAttachmentCount: Int = 0,
    val isUpdating: Boolean = false,
    val memberSaveRevision: Long = 0,
    val memberSaveError: String? = null,
    val conflictingTurnSeq: Int? = null,
    val memberRead: RoomMemberRead? = null,
    val needsMemberRefresh: Boolean = false,
    val isStopping: Boolean = false,
    val isCreating: Boolean = false,
    val composerInput: String = "",
    val attachments: ImmutableList<ChatAttachmentDraft> = persistentListOf(),
    val selectedSendMode: RoomSendMode = RoomSendMode.STEER,
    val replyTarget: RoomReplyTarget = RoomReplyTarget.Auto,
    val deepDrill: Boolean = false,
    val committingCardIds: ImmutableSet<String> = persistentSetOf(),
    val sendingRoomIds: ImmutableSet<String> = persistentSetOf(),
    val sendingAttachmentCountByRoom: ImmutableMap<String, Int> = persistentMapOf(),
    val committingCardIdsByRoom: ImmutableMap<String, ImmutableSet<String>> = persistentMapOf(),
    val memberSaves: ImmutableMap<String, RoomMemberSave> = persistentMapOf(),
    internal val receivedRooms: ImmutableMap<String, RoomReceipt> = persistentMapOf(),
    internal val receiptRevision: Long = 0,
    val stoppingRoomIds: ImmutableSet<String> = persistentSetOf(),
    val pendingCommitHandoff: RoomCardCommitExecution? = null,
    val errorMessage: String? = null,
    val isAccessForbidden: Boolean = false,
    val isConnectionLost: Boolean = false,
    val activeProgress: RoomProgressState? = null,
    val awaitingReplySinceMs: Long? = null,
    val hasMoreMessages: Boolean = false,
    val nextBeforeSeq: String? = null,
    val isLoadingOlderMessages: Boolean = false,
    val olderMessagesLoadFailed: Boolean = false,
    val draftsByRoomId: ImmutableMap<String, RoomComposerDraft> = persistentMapOf(),
    val terminalChainIds: ImmutableSet<String> = persistentSetOf(),
    val terminalMessageIds: ImmutableSet<String> = persistentSetOf(),
) {
    val updatingRoomIds get() = memberSaves.keys

    fun readStamp(order: Long) = RoomReadStamp(receiptRevision, order)

    fun canReplaceMembers(edit: RoomMemberEdit, snapshot: RoomSummary): Boolean {
        val save = memberSaves[edit.source.roomId] ?: return false
        if (save.changed || save.request != edit.request || save.source != edit.source || snapshot.editSource() != edit.source) return false
        return roomId != edit.source.roomId || !isAccessForbidden
    }
}

object RoomThreadReducer {
    private fun RoomThreadUiState.observeMembers(incoming: RoomSummary?): RoomThreadUiState {
        if (incoming == null) return this
        val read = memberRead?.takeIf { it.opening.roomId == incoming.roomId }?.observe(incoming) ?: memberRead
        val save = memberSaves[incoming.roomId]
        if (save == null || save.changed || incoming.turnSeq < save.source.turnSeq || save.source == incoming.editSource()) {
            return if (read === memberRead) this else copy(memberRead = read)
        }
        return copy(
            memberRead = read,
            memberSaves = (memberSaves + (incoming.roomId to save.copy(changed = true))).toPersistentMap(),
        )
    }

    private fun RoomThreadUiState.tracksRoom(id: String, active: String? = roomId) =
        id == active || id in memberSaves || id in sendingRoomIds || id in committingCardIdsByRoom || id in stoppingRoomIds

    fun receiveDetail(
        state: RoomThreadUiState,
        incoming: RoomSummary?,
        forDisplay: Boolean = true,
        stamp: RoomReadStamp? = null,
        membersOnly: Boolean = false,
    ): RoomThreadUiState {
        if (incoming == null || !state.tracksRoom(incoming.roomId)) return state
        val next = state.observeMembers(incoming)
        if (!forDisplay) return next
        val previous = next.receivedRooms[incoming.roomId]
        if (previous != null && previous.detail.turnSeq > incoming.turnSeq) return next
        val sameTurn = previous?.takeIf { it.detail.turnSeq == incoming.turnSeq }
        val revision = if (stamp == null) next.receiptRevision + 1 else next.receiptRevision
        val started = stamp ?: RoomReadStamp(revision, 0)
        val newerMembers = sameTurn?.takeIf { started < it.stamp }
        val trackedCards = sameTurn?.takeIf { receipt ->
            membersOnly || receipt.cardStamp?.let { started < it } == true
        }
        if (newerMembers != null && trackedCards != null) return next
        val closed = previous?.closedCards ?: persistentSetOf()
        val source = trackedCards?.detail ?: incoming
        val cards = source.ownerCards.mapNotNull { card ->
            if (card.cardId !in closed || card.status.isSettled) card
            else previous?.detail?.ownerCards?.firstOrNull { it.cardId == card.cardId && it.status.isSettled }
        }
        val members = newerMembers?.detail ?: incoming
        val receipt = RoomReceipt(
            incoming.withMembership(members, cards).copy(messages = emptyList()),
            newerMembers?.stamp ?: started,
            closed,
            if (trackedCards != null || membersOnly) sameTurn?.cardStamp else started,
        )
        return next.recordDetail(receipt, revision)
    }

    private fun RoomThreadUiState.recordDetail(receipt: RoomReceipt, revision: Long): RoomThreadUiState {
        val detail = receipt.detail
        return copy(
            receiptRevision = revision,
            receivedRooms = (receivedRooms + (detail.roomId to receipt)).toPersistentMap(),
        )
    }

    fun observeRoomList(
        state: RoomThreadUiState,
        rooms: List<RoomSummary>,
        stamp: RoomReadStamp? = null,
    ): RoomThreadUiState = rooms.fold(state) { current, room ->
        val receipt = current.receivedRooms[room.roomId]
        if (receipt?.detail?.turnSeq == room.turnSeq) {
            receiveDetail(current, receipt.detail.withMembership(room), stamp = stamp, membersOnly = true)
        } else {
            current.observeMembers(room)
        }
    }

    private const val MAX_TERMINAL_IDS: Int = 256
    const val AWAITING_REPLY_CAP_MS: Long = 10 * 60_000L

    fun opening(roomId: String, cached: RoomSummary? = null): RoomThreadUiState =
        RoomThreadUiState(
            roomId = roomId,
            room = cached?.takeIf { it.roomId == roomId }?.copy(replyProgress = null),
            isLoading = true,
        )

    fun switchRoom(
        state: RoomThreadUiState,
        roomId: String,
        cached: RoomSummary? = null,
    ): RoomThreadUiState {
        val savedDrafts = saveDraft(
            drafts = state.draftsByRoomId,
            roomId = state.roomId,
            composerInput = state.composerInput,
            replyTarget = state.replyTarget,
            attachments = state.attachments,
        )
        val restored = savedDrafts[roomId]
        val activeCommitting = state.committingCardIdsByRoom[roomId] ?: persistentSetOf()
        val active = state.roomId?.takeIf { it == roomId }
        val retained = state.receivedRooms.filterKeys { state.tracksRoom(it, active) }
        val restoredRoom = cached?.takeIf { it.roomId == roomId }?.let {
            val received = state.receivedRooms[roomId]?.detail
            if (roomId in retained || (received != null && received.turnSeq > it.turnSeq)) displayRoom(state, it) else it
        }
        return RoomThreadUiState(
            roomId = roomId,
            room = restoredRoom?.copy(replyProgress = null),
            isLoading = true,
            isSending = roomId in state.sendingRoomIds,
            sendingAttachmentCount = state.sendingAttachmentCountByRoom[roomId] ?: 0,
            isUpdating = roomId in state.updatingRoomIds,
            isStopping = roomId in state.stoppingRoomIds,
            isCreating = state.isCreating,
            composerInput = restored?.composerInput.orEmpty(),
            attachments = restored?.attachments ?: persistentListOf(),
            replyTarget = restored?.replyTarget?.let { target ->
                restoredRoom?.let { reconcileReplyTarget(target, it) } ?: target
            } ?: RoomReplyTarget.Auto,
            committingCardIds = activeCommitting,
            sendingRoomIds = state.sendingRoomIds,
            sendingAttachmentCountByRoom = state.sendingAttachmentCountByRoom,
            committingCardIdsByRoom = state.committingCardIdsByRoom,
            memberSaves = state.memberSaves,
            receivedRooms = retained.toPersistentMap(),
            receiptRevision = state.receiptRevision,
            stoppingRoomIds = state.stoppingRoomIds,
            draftsByRoomId = savedDrafts,
        )
    }

    fun loaded(
        state: RoomThreadUiState,
        room: RoomSummary,
        initialPage: RoomMessagesPage? = null,
        pageLoadFailed: Boolean = false,
    ): RoomThreadUiState {
        return displayDetail(receiveDetail(state, room), room, initialPage, pageLoadFailed)
    }

    fun displayDetail(
        state: RoomThreadUiState,
        room: RoomSummary,
        initialPage: RoomMessagesPage? = null,
        pageLoadFailed: Boolean = false,
    ): RoomThreadUiState {
        if (state.roomId != null && state.roomId != room.roomId) return state
        return mergeLoaded(state, displayRoom(state, room), initialPage, pageLoadFailed)
    }

    fun displayRoom(state: RoomThreadUiState, incoming: RoomSummary): RoomSummary {
        val live = state.room?.takeIf { it.roomId == incoming.roomId }
        val latest = state.receivedRooms[incoming.roomId]?.detail
        if (live != null && live.turnSeq > incoming.turnSeq && live.turnSeq >= (latest?.turnSeq ?: live.turnSeq)) {
            return live.copy(messages = incoming.messages)
        }
        if (latest == null || latest.turnSeq < incoming.turnSeq) return incoming
        if (latest.turnSeq > incoming.turnSeq) return latest.copy(messages = incoming.messages)
        return incoming.withMembership(latest, latest.ownerCards)
    }

    private fun RoomSummary.withMembership(latest: RoomSummary, cards: List<RoomOwnerCard> = ownerCards) = copy(
        ownerCards = cards,
        name = latest.name,
        mode = latest.mode,
        members = latest.members,
        memberCount = latest.memberCount,
        memberDetails = latest.memberDetails,
        coordinatorBotId = latest.coordinatorBotId,
    )

    private fun mergeLoaded(
        state: RoomThreadUiState,
        room: RoomSummary,
        initialPage: RoomMessagesPage?,
        pageLoadFailed: Boolean,
    ): RoomThreadUiState {
        val sameRoom = state.room?.roomId == room.roomId
        val nextHasMore: Boolean
        val nextCursor: String?
        val mergedMessages: List<RoomMessage>
        if (initialPage != null) {
            val existingCursorInt = if (sameRoom) state.nextBeforeSeq?.toIntOrNull() else null
            val pageCursorInt = initialPage.nextBeforeSeq?.toIntOrNull()
            val existingMaxSeq = if (sameRoom) state.room!!.messages.mapNotNull { it.seqOrder }.maxOrNull() else null
            val pageMinSeq = initialPage.messages.mapNotNull { it.seqOrder }.minOrNull()
            val isContiguous = existingMaxSeq != null && pageMinSeq != null && pageMinSeq <= existingMaxSeq + 1
            val keepOlderWindow = sameRoom &&
                existingCursorInt != null &&
                isContiguous &&
                (pageCursorInt == null || existingCursorInt < pageCursorInt)
            if (keepOlderWindow) {
                mergedMessages = mergeMessages(state.room!!.messages, initialPage.messages)
                nextHasMore = state.hasMoreMessages
                nextCursor = state.nextBeforeSeq
            } else {
                val retainedExisting = if (sameRoom) {
                    state.room!!.messages.filter { isAtOrAfterCursor(it, initialPage.nextBeforeSeq) }
                } else {
                    emptyList()
                }
                mergedMessages = mergeMessages(retainedExisting, initialPage.messages)
                nextHasMore = initialPage.hasMore
                nextCursor = initialPage.nextBeforeSeq
            }
        } else if (sameRoom) {
            val mergedWindow = mergeMessagesPreservingPagingWindow(
                existingMessages = state.room!!.messages,
                incomingMessages = room.messages,
                hasMoreMessages = state.hasMoreMessages,
                nextBeforeSeq = state.nextBeforeSeq,
            )
            mergedMessages = mergedWindow.messages
            nextHasMore = mergedWindow.hasMoreMessages
            nextCursor = mergedWindow.nextBeforeSeq
        } else {
            mergedMessages = sortMessages(room.messages)
            val fallbackCursor = if (pageLoadFailed) {
                mergedMessages.mapNotNull { it.seqOrder }.minOrNull()?.toString()
            } else {
                null
            }
            nextHasMore = pageLoadFailed && fallbackCursor != null
            nextCursor = fallbackCursor
        }
        val nextTerminalChains = if (room.isCompleted || room.isHalted || room.isArchived) {
            appendBounded(state.terminalChainIds, room.activeChainId)
        } else {
            state.terminalChainIds
        }
        val nextTerminalMsgs = mergedMessages
            .filter { it.status.equals("done", ignoreCase = true) || it.status.equals("failed", ignoreCase = true) }
            .fold(state.terminalMessageIds) { acc, msg -> appendBounded(acc, msg.messageId) }
        val keepProgress = if (room.isRunning) state.activeProgress else null
        val reconciledReplyTarget = reconcileReplyTarget(state.replyTarget, room)
        val updatedDrafts = if (reconciledReplyTarget != state.replyTarget) {
            saveDraft(state.draftsByRoomId, room.roomId, state.composerInput, reconciledReplyTarget, state.attachments)
        } else {
            state.draftsByRoomId
        }
        return state.copy(
            roomId = room.roomId,
            room = room.copy(messages = mergedMessages),
            needsMemberRefresh = false,
            isLoading = false,
            isUpdating = room.roomId in state.updatingRoomIds,
            isStopping = room.roomId in state.stoppingRoomIds,
            isLoadingOlderMessages = false,
            olderMessagesLoadFailed = false,
            hasMoreMessages = nextHasMore,
            nextBeforeSeq = nextCursor,
            replyTarget = reconciledReplyTarget,
            draftsByRoomId = updatedDrafts,
            errorMessage = null,
            isAccessForbidden = false,
            isConnectionLost = false,
            activeProgress = keepProgress,
            awaitingReplySinceMs = if (room.isRunning && !hasReplyAfterLastUserMessage(mergedMessages)) {
                state.awaitingReplySinceMs
            } else {
                null
            },
            terminalChainIds = nextTerminalChains,
            terminalMessageIds = nextTerminalMsgs,
        )
    }

    fun loadingOlderMessagesStarted(state: RoomThreadUiState): RoomThreadUiState =
        state.copy(isLoadingOlderMessages = true, olderMessagesLoadFailed = false)

    fun olderMessagesLoaded(
        state: RoomThreadUiState,
        page: RoomMessagesPage,
    ): RoomThreadUiState {
        val baseRoom = state.room
        if (baseRoom == null || state.roomId != page.roomId) {
            return state.copy(isLoadingOlderMessages = false)
        }
        val merged = mergeMessages(page.messages, baseRoom.messages)
        return state.copy(
            room = baseRoom.copy(messages = merged),
            hasMoreMessages = page.hasMore,
            nextBeforeSeq = page.nextBeforeSeq,
            isLoadingOlderMessages = false,
        )
    }

    fun olderMessagesLoadFailed(state: RoomThreadUiState, roomId: String): RoomThreadUiState =
        if (state.roomId != roomId) state else state.copy(isLoadingOlderMessages = false, olderMessagesLoadFailed = true)

    fun refreshedAfterSend(state: RoomThreadUiState, room: RoomSummary): RoomThreadUiState {
        if (state.roomId != null && state.roomId != room.roomId) return state
        val next = loaded(state, room)
        if (isReplyClosed(room)) return next
        val isIdleSnapshot = !room.isRunning && !room.isAwaitingOwner
        val keepAwaiting = (room.isRunning || isIdleSnapshot) && !hasReplyAfterLastUserMessage(next.room?.messages.orEmpty())
        return next.copy(
            activeProgress = state.activeProgress,
            awaitingReplySinceMs = if (keepAwaiting) state.awaitingReplySinceMs else null,
        )
    }

    fun isAwaitingReplyExpired(sinceMs: Long, nowEpochMs: Long): Boolean =
        nowEpochMs - sinceMs >= AWAITING_REPLY_CAP_MS

    fun expireAwaitingReply(state: RoomThreadUiState, nowEpochMs: Long): RoomThreadUiState {
        val since = state.awaitingReplySinceMs ?: return state
        return if (isAwaitingReplyExpired(since, nowEpochMs)) state.copy(awaitingReplySinceMs = null) else state
    }

    fun loadFailed(
        state: RoomThreadUiState,
        message: String,
        roomId: String? = state.roomId,
        isConnectionLost: Boolean = isConnectivityErrorMessage(message),
        isAccessForbidden: Boolean = false,
    ): RoomThreadUiState {
        if (roomId != null && state.roomId != roomId) return state
        return state.copy(
            isLoading = false,
            errorMessage = message,
            isAccessForbidden = state.isAccessForbidden || isAccessForbidden,
            isConnectionLost = isConnectionLost,
            room = state.room?.copy(replyProgress = null),
        )
    }

    fun editInput(state: RoomThreadUiState, input: String): RoomThreadUiState =
        state.copy(
            composerInput = input,
            errorMessage = null,
            draftsByRoomId = saveDraft(state.draftsByRoomId, state.roomId, input, state.replyTarget, state.attachments),
        )

    fun selectSendMode(state: RoomThreadUiState, mode: RoomSendMode): RoomThreadUiState =
        state.copy(selectedSendMode = mode)

    fun selectReplyTarget(state: RoomThreadUiState, target: RoomReplyTarget): RoomThreadUiState =
        state.copy(
            replyTarget = target,
            draftsByRoomId = saveDraft(state.draftsByRoomId, state.roomId, state.composerInput, target, state.attachments),
        )

    fun canCommitCard(
        state: RoomThreadUiState,
        card: RoomOwnerCard,
        nowEpochMs: Long,
    ): Boolean {
        val cleanId = card.cardId.trim()
        if (cleanId.isEmpty()) return false
        val targetRoomId = card.roomId.trim().ifBlank { state.roomId.orEmpty() }
        if (cleanId in state.committingCardIds) return false
        if (targetRoomId.isNotEmpty() && cleanId in state.committingCardIdsByRoom[targetRoomId].orEmpty()) return false
        return card.isActionable(nowEpochMs)
    }

    fun cardCommitStarted(
        state: RoomThreadUiState,
        cardId: String,
        roomId: String? = state.roomId,
    ): RoomThreadUiState {
        val cleanId = cardId.trim()
        val targetRoomId = roomId?.trim()?.takeIf { it.isNotEmpty() } ?: state.roomId
        val nextByRoom = if (targetRoomId != null) {
            val updatedSet = ((state.committingCardIdsByRoom[targetRoomId] ?: persistentSetOf()) + cleanId).toImmutableSet()
            (state.committingCardIdsByRoom + (targetRoomId to updatedSet)).toPersistentMap()
        } else {
            state.committingCardIdsByRoom
        }
        val activeCommitting = state.roomId?.let { nextByRoom[it] } ?: (state.committingCardIds + cleanId).toImmutableSet()
        return state.copy(
            committingCardIds = activeCommitting,
            committingCardIdsByRoom = nextByRoom,
            errorMessage = if (targetRoomId == null || state.roomId == targetRoomId) null else state.errorMessage,
        )
    }

    private fun RoomThreadUiState.closeCard(
        id: String?,
        cardId: String,
        settle: (RoomSummary) -> RoomSummary,
    ): RoomThreadUiState {
        if (id == null) return this
        val previous = receivedRooms[id] ?: room?.takeIf { it.roomId == id }?.let {
            RoomReceipt(it.copy(messages = emptyList()), readStamp(0))
        } ?: return this
        val receipt = previous.copy(
            detail = settle(previous.detail),
            closedCards = (previous.closedCards + cardId).toImmutableSet(),
        )
        return copy(receivedRooms = (receivedRooms + (id to receipt)).toPersistentMap())
    }

    fun cardCommitSucceeded(
        state: RoomThreadUiState,
        cardId: String,
        result: RoomCardCommitResult,
        roomId: String? = result.room.roomId,
        detailObserved: Boolean = false,
    ): RoomThreadUiState {
        val cleanId = cardId.trim()
        val targetRoomId = roomId?.trim()?.takeIf { it.isNotEmpty() } ?: result.room.roomId
        val nextByRoom = removeCommittingCard(state.committingCardIdsByRoom, targetRoomId, cleanId)
        val received = if (detailObserved) state else receiveDetail(state, result.room.takeIf { it.roomId == targetRoomId })
        val settled = result.room.ownerCards.firstOrNull { it.cardId == cleanId && it.status.isSettled }
        fun settle(room: RoomSummary) = room.copy(
            ownerCards = room.ownerCards.mapNotNull { card ->
                if (card.cardId == cleanId && !card.status.isSettled) settled else card
            },
        )
        val observed = received.closeCard(targetRoomId, cleanId, ::settle)
        if (state.roomId != null && state.roomId != targetRoomId) {
            return observed.copy(
                committingCardIdsByRoom = nextByRoom,
                committingCardIds = nextByRoom[state.roomId] ?: persistentSetOf(),
            )
        }
        val isDelegated = result.execution?.isAfDelegated == true ||
            (result.delegated == true && !result.afRunId.isNullOrBlank())
        val needsConfirmation = result.execution?.requiresHumanConfirmation == true && !isDelegated
        val activeCommitting = nextByRoom[targetRoomId] ?: persistentSetOf()
        return mergeLoaded(observed, settle(displayRoom(observed, result.room)), null, false).copy(
            committingCardIds = activeCommitting,
            committingCardIdsByRoom = nextByRoom,
            pendingCommitHandoff = if (needsConfirmation) {
                result.execution
            } else {
                state.pendingCommitHandoff
            },
        )
    }

    fun cardCommitSettledRemotely(
        state: RoomThreadUiState,
        cardId: String,
        settledStatus: RoomOwnerCardStatus,
        message: String,
        roomId: String? = state.roomId,
    ): RoomThreadUiState {
        val cleanId = cardId.trim()
        val targetRoomId = roomId?.trim()?.takeIf { it.isNotEmpty() } ?: state.roomId
        val nextByRoom = removeCommittingCard(state.committingCardIdsByRoom, targetRoomId, cleanId)
        fun settle(room: RoomSummary) = room.copy(
            ownerCards = room.ownerCards.map { card ->
                if (card.cardId.trim() == cleanId) card.copy(status = settledStatus) else card
            },
        )
        val observed = state.closeCard(targetRoomId, cleanId, ::settle)
        if (targetRoomId != null && state.roomId != targetRoomId) {
            return observed.copy(
                committingCardIdsByRoom = nextByRoom,
                committingCardIds = state.roomId?.let { nextByRoom[it] } ?: persistentSetOf(),
            )
        }
        return observed.copy(
            room = state.room?.let(::settle),
            committingCardIds = state.roomId?.let { nextByRoom[it] } ?: persistentSetOf(),
            committingCardIdsByRoom = nextByRoom,
            errorMessage = message,
        )
    }

    fun dismissCommitHandoff(state: RoomThreadUiState): RoomThreadUiState =
        state.copy(pendingCommitHandoff = null)

    fun cardCommitFailed(
        state: RoomThreadUiState,
        cardId: String,
        message: String,
        roomId: String? = state.roomId,
        isConnectionLost: Boolean = state.isConnectionLost || isConnectivityErrorMessage(message),
    ): RoomThreadUiState {
        val cleanId = cardId.trim()
        val targetRoomId = roomId?.trim()?.takeIf { it.isNotEmpty() } ?: state.roomId
        val nextByRoom = removeCommittingCard(state.committingCardIdsByRoom, targetRoomId, cleanId)
        if (targetRoomId != null && state.roomId != targetRoomId) {
            return state.copy(
                committingCardIdsByRoom = nextByRoom,
                committingCardIds = state.roomId?.let { nextByRoom[it] } ?: persistentSetOf(),
            )
        }
        return state.copy(
            committingCardIds = state.roomId?.let { nextByRoom[it] } ?: persistentSetOf(),
            committingCardIdsByRoom = nextByRoom,
            errorMessage = message,
            isConnectionLost = isConnectionLost,
        )
    }

    fun addAttachment(state: RoomThreadUiState, attachment: ChatAttachmentDraft): RoomThreadUiState {
        if (state.attachments.size >= ChatAttachmentDraft.MAX_ATTACHMENTS) {
            return state.copy(errorMessage = "첨부 파일은 최대 ${ChatAttachmentDraft.MAX_ATTACHMENTS}개까지 보낼 수 있습니다.")
        }
        val nextTotal = state.attachments.sumOf { it.sizeBytes } + attachment.sizeBytes
        if (nextTotal > ChatAttachmentDraft.MAX_TOTAL_BYTES) {
            return state.copy(errorMessage = "전체 첨부 용량은 최대 12MB까지 보낼 수 있습니다.")
        }
        val nextAttachments = (state.attachments + attachment).toImmutableList()
        return state.copy(
            attachments = nextAttachments,
            draftsByRoomId = saveDraft(state.draftsByRoomId, state.roomId, state.composerInput, state.replyTarget, nextAttachments),
            errorMessage = null,
        )
    }

    fun removeAttachment(state: RoomThreadUiState, attachmentId: String): RoomThreadUiState {
        val nextAttachments = state.attachments.filterNot { it.id == attachmentId }.toImmutableList()
        return state.copy(
            attachments = nextAttachments,
            draftsByRoomId = saveDraft(state.draftsByRoomId, state.roomId, state.composerInput, state.replyTarget, nextAttachments),
            errorMessage = null,
        )
    }

    fun reportAttachmentError(state: RoomThreadUiState, message: String): RoomThreadUiState =
        state.copy(errorMessage = message)

    fun sendStarted(
        state: RoomThreadUiState,
        attachmentCount: Int = state.attachments.size,
        roomId: String? = state.roomId,
    ): RoomThreadUiState {
        val targetRoomId = roomId?.trim()?.takeIf { it.isNotEmpty() } ?: state.roomId
        val nextSendingIds = if (targetRoomId != null) {
            (state.sendingRoomIds + targetRoomId).toImmutableSet()
        } else {
            state.sendingRoomIds
        }
        val nextCounts = if (targetRoomId != null) {
            (state.sendingAttachmentCountByRoom + (targetRoomId to attachmentCount)).toPersistentMap()
        } else {
            state.sendingAttachmentCountByRoom
        }
        val isActive = targetRoomId == null || state.roomId == targetRoomId
        return state.copy(
            isSending = if (isActive) true else state.isSending,
            sendingAttachmentCount = if (isActive) attachmentCount else state.sendingAttachmentCount,
            sendingRoomIds = nextSendingIds,
            sendingAttachmentCountByRoom = nextCounts,
            errorMessage = if (isActive) null else state.errorMessage,
        )
    }

    fun sendSucceeded(
        state: RoomThreadUiState,
        updatedRoom: RoomSummary?,
        sentMessage: RoomMessage?,
        sentAttachmentIds: Set<String> = emptySet(),
        nowEpochMs: Long = System.currentTimeMillis(),
        roomId: String? = updatedRoom?.roomId ?: sentMessage?.roomId ?: state.roomId,
        sentContent: String? = null,
        clearComposerInput: Boolean = true,
        resetReplyTarget: Boolean = true,
        detailObserved: Boolean = false,
    ): RoomThreadUiState {
        val observed = if (detailObserved) state else receiveDetail(state, updatedRoom)
        val targetRoomId = roomId?.trim()?.takeIf { it.isNotEmpty() } ?: state.roomId
        val nextSendingIds = if (targetRoomId != null) {
            (state.sendingRoomIds - targetRoomId).toImmutableSet()
        } else {
            state.sendingRoomIds
        }
        val nextCounts = if (targetRoomId != null && targetRoomId in state.sendingAttachmentCountByRoom) {
            (state.sendingAttachmentCountByRoom - targetRoomId).toPersistentMap()
        } else {
            state.sendingAttachmentCountByRoom
        }

        if (targetRoomId != null && state.roomId != targetRoomId) {
            val existingDraft = state.draftsByRoomId[targetRoomId]
            val nextDraftForTarget = existingDraft?.let { draft ->
                val clearTargetText = shouldClearDraftText(draft.composerInput, sentContent, clearComposerInput)
                val remainingDraftAttachments = draft.attachments
                    .filterNot { it.id in sentAttachmentIds }
                    .toImmutableList()
                RoomComposerDraft(
                    composerInput = if (clearTargetText) "" else draft.composerInput,
                    replyTarget = if (resetReplyTarget && clearTargetText) RoomReplyTarget.Auto else draft.replyTarget,
                    attachments = remainingDraftAttachments,
                )
            }
            val nextDrafts = when {
                nextDraftForTarget == null || nextDraftForTarget.isEmpty ->
                    if (targetRoomId in state.draftsByRoomId) {
                        (state.draftsByRoomId - targetRoomId).toPersistentMap()
                    } else {
                        state.draftsByRoomId
                    }
                else -> (state.draftsByRoomId + (targetRoomId to nextDraftForTarget)).toPersistentMap()
            }
            return observed.copy(
                sendingRoomIds = nextSendingIds,
                sendingAttachmentCountByRoom = nextCounts,
                draftsByRoomId = nextDrafts,
            )
        }

        val currentRoom = state.room
        var nextHasMore = state.hasMoreMessages
        var nextCursor = state.nextBeforeSeq
        val mergedRoom = when {
            updatedRoom != null -> {
                val baseMessages = if (currentRoom?.roomId == updatedRoom.roomId) {
                    val mergedWindow = mergeMessagesPreservingPagingWindow(
                        existingMessages = currentRoom.messages,
                        incomingMessages = updatedRoom.messages,
                        hasMoreMessages = state.hasMoreMessages,
                        nextBeforeSeq = state.nextBeforeSeq,
                    )
                    nextHasMore = mergedWindow.hasMoreMessages
                    nextCursor = mergedWindow.nextBeforeSeq
                    mergedWindow.messages
                } else {
                    val filteredIncoming = if (state.hasMoreMessages && !state.nextBeforeSeq.isNullOrBlank()) {
                        updatedRoom.messages.filter { isAtOrAfterCursor(it, state.nextBeforeSeq) }
                    } else {
                        updatedRoom.messages
                    }
                    sortMessages(filteredIncoming)
                }
                val finalMessages = if (sentMessage != null) {
                    mergeMessages(baseMessages, sentMessage)
                } else {
                    baseMessages
                }
                displayRoom(observed, updatedRoom).copy(messages = finalMessages)
            }
            currentRoom != null && sentMessage != null -> currentRoom.copy(
                messages = mergeMessages(currentRoom.messages, sentMessage),
            )
            currentRoom != null -> currentRoom.copy(messages = sortMessages(currentRoom.messages))
            else -> null
        }
        val nextTerminalChains = if (mergedRoom != null && mergedRoom.isRunning && mergedRoom.activeChainId != null) {
            (state.terminalChainIds - mergedRoom.activeChainId!!).toImmutableSet()
        } else {
            state.terminalChainIds
        }
        val remainingAttachments = state.attachments
            .filterNot { it.id in sentAttachmentIds }
            .toImmutableList()
        val clearActiveText = shouldClearDraftText(state.composerInput, sentContent, clearComposerInput)
        val nextInput = if (clearActiveText) "" else state.composerInput
        val nextReplyTarget = when {
            resetReplyTarget && clearActiveText -> RoomReplyTarget.Auto
            mergedRoom != null -> reconcileReplyTarget(state.replyTarget, mergedRoom)
            else -> state.replyTarget
        }
        val nextDrafts = saveDraft(
            drafts = state.draftsByRoomId,
            roomId = targetRoomId,
            composerInput = nextInput,
            replyTarget = nextReplyTarget,
            attachments = remainingAttachments,
        )
        return observed.copy(
            room = mergedRoom,
            isSending = false,
            sendingAttachmentCount = 0,
            sendingRoomIds = nextSendingIds,
            sendingAttachmentCountByRoom = nextCounts,
            hasMoreMessages = nextHasMore,
            nextBeforeSeq = nextCursor,
            composerInput = nextInput,
            replyTarget = nextReplyTarget,
            draftsByRoomId = nextDrafts,
            attachments = remainingAttachments,
            errorMessage = null,
            isAccessForbidden = false,
            isConnectionLost = false,
            awaitingReplySinceMs = if (updatedRoom != null && (updatedRoom.isHalted || updatedRoom.isArchived)) {
                null
            } else {
                nowEpochMs
            },
            terminalChainIds = nextTerminalChains,
        )
    }

    fun sendFailed(
        state: RoomThreadUiState,
        message: String,
        roomId: String? = state.roomId,
        isConnectionLost: Boolean = state.isConnectionLost || isConnectivityErrorMessage(message),
    ): RoomThreadUiState {
        val targetRoomId = roomId?.trim()?.takeIf { it.isNotEmpty() } ?: state.roomId
        val nextSendingIds = if (targetRoomId != null) {
            (state.sendingRoomIds - targetRoomId).toImmutableSet()
        } else {
            state.sendingRoomIds
        }
        val nextCounts = if (targetRoomId != null && targetRoomId in state.sendingAttachmentCountByRoom) {
            (state.sendingAttachmentCountByRoom - targetRoomId).toPersistentMap()
        } else {
            state.sendingAttachmentCountByRoom
        }
        if (targetRoomId != null && state.roomId != targetRoomId) {
            return state.copy(
                sendingRoomIds = nextSendingIds,
                sendingAttachmentCountByRoom = nextCounts,
            )
        }
        return state.copy(
            isSending = false,
            sendingAttachmentCount = 0,
            sendingRoomIds = nextSendingIds,
            sendingAttachmentCountByRoom = nextCounts,
            errorMessage = message,
            isConnectionLost = isConnectionLost,
            awaitingReplySinceMs = null,
        )
    }

    fun startMemberRead(state: RoomThreadUiState, request: Long): RoomThreadUiState {
        val room = state.room?.takeIf { it.roomId == state.roomId } ?: return state
        return state.copy(memberRead = RoomMemberRead(request, room.editSource()), memberSaveError = null)
    }

    fun finishMemberRead(
        state: RoomThreadUiState,
        request: Long,
        result: RoomSummary?,
        detailObserved: Boolean = false,
    ): RoomThreadUiState {
        val read = state.memberRead ?: return state
        val live = state.room ?: return state
        if (read.request != request || read.source != null || read.failed ||
            read.opening.roomId != state.roomId || live.roomId != state.roomId
        ) return state
        if (result == null || !read.accepts(result) || live.turnSeq > result.turnSeq ||
            result.turnSeq == state.conflictingTurnSeq || state.isAccessForbidden
        ) return state.copy(memberRead = read.copy(failed = true))
        val observed = if (detailObserved) state else receiveDetail(state, result, membersOnly = true)
        if (displayRoom(observed, result).editSource() != result.editSource()) {
            return observed.copy(memberRead = read.copy(failed = true))
        }
        val latest = if (result.editSource() == live.editSource()) observed else displayDetail(observed, result)
        return latest.copy(
            memberRead = read.copy(source = result, changed = false, observed = null),
            needsMemberRefresh = false,
            conflictingTurnSeq = null,
        )
    }

    fun updateStarted(
        state: RoomThreadUiState,
        roomId: String? = state.roomId,
    ): RoomThreadUiState {
        val targetRoomId = roomId?.trim()?.takeIf { it.isNotEmpty() } ?: state.roomId
        val room = state.room?.takeIf { it.roomId == targetRoomId } ?: return state
        val read = state.memberRead
        val save = RoomMemberSave(read?.request, (read?.source ?: room).editSource(), changed = read?.changed == true)
        return state.copy(
            isUpdating = true,
            memberSaves = (state.memberSaves + (room.roomId to save)).toPersistentMap(),
            errorMessage = null,
        )
    }

    fun updateSucceeded(
        state: RoomThreadUiState,
        updatedRoom: RoomSummary,
        roomId: String = updatedRoom.roomId,
    ): RoomThreadUiState {
        val remaining = (state.memberSaves - roomId).toPersistentMap()
        val save = state.memberSaves[roomId]
        if (state.roomId != null && state.roomId != roomId) {
            val finished = state.copy(memberSaves = remaining, isUpdating = state.roomId in remaining)
            if (save == null || save.changed || updatedRoom.turnSeq < save.source.turnSeq) return finished
            return receiveDetail(finished, updatedRoom)
        }
        val current = state.room?.takeIf { it.roomId == roomId }
        val ownsEditor = save?.request == null || state.memberRead?.request == save.request
        val finished = state.copy(memberSaves = remaining, isUpdating = false)
        val next = if (ownsEditor) finished.copy(
            memberSaveRevision = state.memberSaveRevision + 1,
            memberSaveError = null,
            conflictingTurnSeq = null,
        ) else finished
        val newerEdit = next.memberRead?.source
        if (save != null && !ownsEditor && newerEdit != null &&
            newerEdit.turnSeq > maxOf(save.source.turnSeq, updatedRoom.turnSeq)
        ) return next
        if (save?.changed == true || (save != null && updatedRoom.turnSeq < save.source.turnSeq) ||
            (current != null && (current.turnSeq > updatedRoom.turnSeq ||
                (current.turnSeq == updatedRoom.turnSeq && (!ownsEditor || current.editSource() != updatedRoom.editSource()))))
        ) return next.copy(needsMemberRefresh = true)
        return loaded(next, updatedRoom)
    }

    fun updateFailed(
        state: RoomThreadUiState,
        message: String,
        roomId: String? = state.roomId,
        isConnectionLost: Boolean = state.isConnectionLost || isConnectivityErrorMessage(message),
        conflictingTurnSeq: Int? = null,
    ): RoomThreadUiState {
        val targetRoomId = roomId?.trim()?.takeIf { it.isNotEmpty() } ?: state.roomId
        val remaining = targetRoomId?.let { (state.memberSaves - it).toPersistentMap() } ?: state.memberSaves
        val request = state.memberSaves[targetRoomId]?.request
        if ((targetRoomId != null && state.roomId != targetRoomId) ||
            (request != null && state.memberRead?.request != request)
        ) {
            return state.copy(memberSaves = remaining, isUpdating = state.roomId in remaining)
        }
        return state.copy(
            isUpdating = false,
            memberSaveRevision = state.memberSaveRevision + 1,
            memberSaveError = message,
            conflictingTurnSeq = conflictingTurnSeq,
            memberRead = if (conflictingTurnSeq == null) state.memberRead else state.memberRead?.copy(changed = true),
            memberSaves = remaining,
            errorMessage = message,
            isConnectionLost = isConnectionLost,
        )
    }

    fun stopStarted(
        state: RoomThreadUiState,
        roomId: String? = state.roomId,
    ): RoomThreadUiState {
        val targetRoomId = roomId?.trim()?.takeIf { it.isNotEmpty() } ?: state.roomId
        val nextStoppingIds = if (targetRoomId != null) {
            (state.stoppingRoomIds + targetRoomId).toImmutableSet()
        } else {
            state.stoppingRoomIds
        }
        val isActive = targetRoomId == null || state.roomId == targetRoomId
        return state.copy(
            isStopping = if (isActive) true else state.isStopping,
            stoppingRoomIds = nextStoppingIds,
            errorMessage = if (isActive) null else state.errorMessage,
        )
    }

    fun stopSucceeded(
        state: RoomThreadUiState,
        updatedRoom: RoomSummary,
        roomId: String = updatedRoom.roomId,
        requested: RoomSummary? = null,
        stamp: RoomReadStamp? = null,
    ): RoomThreadUiState {
        val nextStoppingIds = (state.stoppingRoomIds - roomId).toImmutableSet()
        if (state.roomId != null && state.roomId != roomId) {
            return receiveDetail(state, updatedRoom, stamp = stamp).copy(
                stoppingRoomIds = nextStoppingIds,
                isStopping = state.roomId in nextStoppingIds,
            )
        }
        val live = state.room?.takeIf { it.roomId == roomId }
        val stopped = if (live != null && live.turnSeq > updatedRoom.turnSeq) {
            if (!updatedRoom.isHalted || requested?.editSource() != live.editSource() ||
                requested.activeChainId != live.activeChainId
            ) return state.copy(stoppingRoomIds = nextStoppingIds, isStopping = false)
            live.copy(state = updatedRoom.state, chainStatus = updatedRoom.chainStatus, haltReason = updatedRoom.haltReason)
        } else {
            updatedRoom
        }
        val observed = receiveDetail(state, stopped, stamp = stamp)
        return displayDetail(observed.copy(stoppingRoomIds = nextStoppingIds), stopped).copy(
            activeProgress = null,
            awaitingReplySinceMs = null,
            terminalChainIds = appendBounded(state.terminalChainIds, stopped.activeChainId ?: state.room?.activeChainId),
        )
    }

    fun stopFailed(
        state: RoomThreadUiState,
        message: String,
        roomId: String? = state.roomId,
        isConnectionLost: Boolean = state.isConnectionLost || isConnectivityErrorMessage(message),
    ): RoomThreadUiState {
        val targetRoomId = roomId?.trim()?.takeIf { it.isNotEmpty() } ?: state.roomId
        val nextStoppingIds = if (targetRoomId != null) {
            (state.stoppingRoomIds - targetRoomId).toImmutableSet()
        } else {
            state.stoppingRoomIds
        }
        if (targetRoomId != null && state.roomId != targetRoomId) {
            return state.copy(
                stoppingRoomIds = nextStoppingIds,
                isStopping = state.roomId in nextStoppingIds,
            )
        }
        return state.copy(
            isStopping = false,
            stoppingRoomIds = nextStoppingIds,
            errorMessage = message,
            isConnectionLost = isConnectionLost,
        )
    }

    fun applyRealtime(state: RoomThreadUiState, event: DeskRealtimeEvent): RoomThreadUiState {
        if (event is DeskRealtimeEvent.RoomUpdated) {
            val save = state.memberSaves[event.roomId]
            if (save != null && !save.changed && (event.turnSeq ?: save.source.turnSeq) >= save.source.turnSeq &&
                ((event.turnSeq != null && event.turnSeq != save.source.turnSeq) ||
                    (event.members != null && event.members != save.source.members) ||
                    (!event.name.isNullOrBlank() && event.name != save.source.name) ||
                    (!event.mode.isNullOrBlank() && event.mode != save.source.mode))
            ) {
                val changed = (state.memberSaves + (event.roomId to save.copy(changed = true))).toPersistentMap()
                return applyRoomEvent(state.copy(memberSaves = changed), event)
            }
        }
        return applyRoomEvent(state, event)
    }

    private fun applyRoomEvent(state: RoomThreadUiState, event: DeskRealtimeEvent): RoomThreadUiState {
        val targetRoomId = state.roomId ?: state.room?.roomId ?: return state
        val currentRoom = when (event) {
            is DeskRealtimeEvent.RoomMessageReceived, is DeskRealtimeEvent.RoomUpdated,
            is DeskRealtimeEvent.RoomCompleted, is DeskRealtimeEvent.RoomHalted -> state.room?.let { displayRoom(state, it) }
            else -> state.room
        }

        val next = when (event) {
            is DeskRealtimeEvent.Reconnected -> state.copy(
                isConnectionLost = false,
                room = currentRoom?.copy(replyProgress = null),
            )
            is DeskRealtimeEvent.RoomMessageReceived -> {
                if (event.roomId != targetRoomId) return state
                val base = currentRoom ?: return state
                val nextState = event.state?.takeIf { it.isNotBlank() } ?: base.state
                val nextTurnSeq = event.turnSeq ?: base.turnSeq
                val nextChainId = event.chainId?.takeIf { it.isNotBlank() } ?: base.activeChainId
                val nextMessages = mergeMessages(base.messages, event.message)
                val updated = if (nextTurnSeq < base.turnSeq) {
                    base.copy(messages = nextMessages)
                } else {
                    base.copy(
                        replyProgress = null,
                        state = nextState,
                        chainStatus = deriveChainStatus(nextState, base.chainStatus),
                        turnSeq = nextTurnSeq,
                        activeChainId = nextChainId,
                        messages = nextMessages,
                    )
                }
                val isMessageTerminal = event.message.status.equals("done", ignoreCase = true) ||
                    event.message.status.equals("failed", ignoreCase = true)
                val clearProgress = isMessageTerminal &&
                    state.activeProgress != null &&
                    state.activeProgress.botId == event.message.senderBotId
                state.copy(
                    room = updated,
                    activeProgress = if (clearProgress) null else state.activeProgress,
                    awaitingReplySinceMs = if (event.message.isAssistant) null else state.awaitingReplySinceMs,
                    terminalMessageIds = if (isMessageTerminal) {
                        appendBounded(state.terminalMessageIds, event.message.messageId)
                    } else {
                        state.terminalMessageIds
                    },
                )
            }

            is DeskRealtimeEvent.RoomUpdated -> {
                if (event.roomId != targetRoomId) return state
                val base = currentRoom ?: return state
                if ((event.turnSeq ?: base.turnSeq) < base.turnSeq) return state
                val nextState = event.state?.takeIf { it.isNotBlank() } ?: base.state
                val nextMembers = event.members ?: base.members
                val nextChainStatus = deriveChainStatus(nextState, base.chainStatus)
                val updated = base.copy(
                    replyProgress = null,
                    name = event.name?.takeIf { it.isNotBlank() } ?: base.name,
                    mode = event.mode?.takeIf { it.isNotBlank() } ?: base.mode,
                    state = nextState,
                    chainStatus = nextChainStatus,
                    turnOwner = event.turnOwner ?: base.turnOwner,
                    turnSeq = event.turnSeq ?: base.turnSeq,
                    hopCount = event.hopCount ?: base.hopCount,
                    maxHops = event.maxHops ?: base.maxHops,
                    activeChainId = event.activeChainId ?: base.activeChainId,
                    haltReason = event.haltReason ?: if (nextChainStatus == "running") null else base.haltReason,
                    members = nextMembers,
                    memberDetails = if (event.members != null) {
                        base.memberDetails.filter { it.botId in nextMembers }
                    } else {
                        base.memberDetails
                    },
                    memberCount = if (nextMembers.isNotEmpty()) nextMembers.size else base.memberCount,
                )
                val nextTerminalChains = if (updated.isCompleted || updated.isHalted || updated.isArchived) {
                    appendBounded(state.terminalChainIds, updated.activeChainId)
                } else if (updated.isRunning && updated.activeChainId != null) {
                    (state.terminalChainIds - updated.activeChainId!!).toImmutableSet()
                } else {
                    state.terminalChainIds
                }
                state.copy(
                    room = updated,
                    activeProgress = if (updated.isRunning) state.activeProgress else null,
                    awaitingReplySinceMs = if (isReplyClosed(updated) || updated.isAwaitingOwner) {
                        null
                    } else {
                        state.awaitingReplySinceMs
                    },
                    terminalChainIds = nextTerminalChains,
                )
            }

            is DeskRealtimeEvent.RoomCompleted -> {
                if (event.roomId != targetRoomId) return state
                val base = currentRoom ?: return state
                val sequence = event.turnSeq ?: base.turnSeq
                if (sequence < base.turnSeq || (event.chainId != null && base.activeChainId != null &&
                        event.chainId != base.activeChainId && sequence == base.turnSeq)
                ) return state
                val nextState = event.state.ifBlank { "COMPLETED" }
                val terminalChain = event.chainId ?: base.activeChainId
                val updated = base.copy(
                    replyProgress = null,
                    state = nextState,
                    chainStatus = "completed",
                    turnSeq = event.turnSeq ?: base.turnSeq,
                    hopCount = event.hopCount ?: base.hopCount,
                    turnOwner = null,
                    activeChainId = terminalChain,
                )
                state.copy(
                    room = updated,
                    activeProgress = null,
                    awaitingReplySinceMs = null,
                    terminalChainIds = appendBounded(state.terminalChainIds, terminalChain),
                )
            }

            is DeskRealtimeEvent.RoomHalted -> {
                if (event.roomId != targetRoomId) return state
                val base = currentRoom ?: return state
                val nextState = event.state?.takeIf { it.isNotBlank() } ?: "HALTED"
                val terminalChain = event.chainId ?: base.activeChainId
                val updated = base.copy(
                    replyProgress = null,
                    state = nextState,
                    chainStatus = "halted",
                    haltReason = event.reason?.takeIf { it.isNotBlank() } ?: base.haltReason,
                    turnOwner = null,
                    activeChainId = terminalChain,
                )
                state.copy(
                    room = updated,
                    activeProgress = null,
                    awaitingReplySinceMs = null,
                    terminalChainIds = appendBounded(state.terminalChainIds, terminalChain),
                )
            }

            is DeskRealtimeEvent.RoomProgressReceived -> {
                val progress = event.progress
                if (progress.roomId != targetRoomId) return state
                val incomingChain = progress.chainId?.trim().orEmpty()
                if (incomingChain.isNotEmpty() && incomingChain in state.terminalChainIds) {
                    return state
                }
                if (currentRoom != null && (currentRoom.isCompleted || currentRoom.isHalted || currentRoom.isArchived)) {
                    val activeChain = currentRoom.activeChainId?.trim().orEmpty()
                    if (incomingChain.isEmpty() || activeChain.isEmpty() || incomingChain == activeChain) {
                        return state
                    }
                }
                val prev = state.activeProgress
                val nextTimestamp = maxOf(prev?.updatedAtEpochMs ?: 0L, progress.updatedAtEpochMs)
                val mergedProgress = progress.copy(
                    label = progress.label.trim().ifBlank { prev?.label.orEmpty() },
                    updatedAtEpochMs = nextTimestamp,
                )
                state.copy(activeProgress = mergedProgress, awaitingReplySinceMs = null)
            }

            else -> state
        }
        if (next.room === state.room || event is DeskRealtimeEvent.Reconnected) return next
        val memberPatch = event is DeskRealtimeEvent.RoomUpdated &&
            (event.members != null || !event.name.isNullOrBlank() || !event.mode.isNullOrBlank())
        val room = next.room ?: return next
        val observed = when {
            memberPatch -> receiveDetail(next, room, membersOnly = true)
            room.turnSeq != currentRoom?.turnSeq -> next.observeMembers(room)
            else -> next
        }
        val recipient = reconcileReplyTarget(observed.replyTarget, room)
        return if (recipient == observed.replyTarget) observed else selectReplyTarget(observed, recipient)
    }

    fun extractAtMentionQuery(input: String): String? {
        val atIndex = input.lastIndexOf('@')
        if (atIndex < 0) return null
        if (atIndex > 0 && !input[atIndex - 1].isWhitespace()) return null
        val tail = input.substring(atIndex + 1)
        if (tail.any { it.isWhitespace() }) return null
        return tail
    }

    fun applyAtMention(input: String, mentionHandle: String): String {
        val cleanHandle = mentionHandle.trim().removePrefix("@")
        if (cleanHandle.isEmpty()) return input
        val query = extractAtMentionQuery(input)
        return if (query != null) {
            val atIndex = input.lastIndexOf('@')
            input.substring(0, atIndex) + "@$cleanHandle "
        } else {
            val prefix = when {
                input.isEmpty() -> ""
                input.last().isWhitespace() -> input
                else -> "$input "
            }
            "$prefix@$cleanHandle "
        }
    }

    private fun mergeMessages(existing: List<RoomMessage>, incoming: RoomMessage): List<RoomMessage> =
        mergeMessages(existing, listOf(incoming))

    private fun mergeMessages(existing: List<RoomMessage>, incoming: List<RoomMessage>): List<RoomMessage> {
        val byId = LinkedHashMap<String, RoomMessage>()
        existing.forEach { byId[it.messageId] = it }
        incoming.forEach { candidate ->
            byId[candidate.messageId] = pickRoomMessage(byId[candidate.messageId], candidate)
        }
        return sortMessages(byId.values.toList())
    }

    private fun pickRoomMessage(local: RoomMessage?, incoming: RoomMessage): RoomMessage {
        if (local == null) return incoming
        val localRevision = local.contentRevision ?: 0L
        val incomingRevision = incoming.contentRevision ?: 0L
        val winner = when {
            incomingRevision != localRevision -> if (incomingRevision > localRevision) incoming else local
            BotMessagePhase.fromWire(local.status).isFinal && !BotMessagePhase.fromWire(incoming.status).isFinal -> local
            else -> incoming
        }
        if (winner === incoming) {
            val mergedTools = if (incoming.toolEvents.isEmpty() && local.toolEvents.isNotEmpty()) {
                local.toolEvents
            } else {
                incoming.toolEvents
            }
            val mergedDuration = incoming.durationMs ?: local.durationMs
            if (mergedTools !== incoming.toolEvents || mergedDuration != incoming.durationMs) {
                return incoming.copy(toolEvents = mergedTools, durationMs = mergedDuration)
            }
        }
        return winner
    }

    private fun isReplyClosed(room: RoomSummary): Boolean =
        room.isCompleted || room.isHalted || room.isArchived

    private fun hasReplyAfterLastUserMessage(messages: List<RoomMessage>): Boolean {
        val sorted = sortMessages(messages)
        val lastUserIndex = sorted.indexOfLast { it.isUser }
        if (lastUserIndex < 0) return false
        return sorted.drop(lastUserIndex + 1).any { it.isAssistant }
    }

    private fun sortMessages(messages: List<RoomMessage>): List<RoomMessage> =
        messages.sortedWith(
            compareBy<RoomMessage> { it.seqOrder ?: Int.MAX_VALUE }
                .thenBy { it.turnSeq }
                .thenBy { it.createdAtEpochMs }
                .thenBy { it.messageId },
        )

    private fun isAtOrAfterCursor(message: RoomMessage, cursor: String?): Boolean {
        val cursorSeq = cursor?.trim()?.toIntOrNull() ?: return true
        val msgSeq = message.seqOrder ?: return true
        return msgSeq >= cursorSeq
    }

    private data class PagedMessagesMerge(
        val messages: List<RoomMessage>,
        val hasMoreMessages: Boolean,
        val nextBeforeSeq: String?,
    )

    private fun mergeMessagesPreservingPagingWindow(
        existingMessages: List<RoomMessage>,
        incomingMessages: List<RoomMessage>,
        hasMoreMessages: Boolean,
        nextBeforeSeq: String?,
    ): PagedMessagesMerge {
        val filteredIncoming = if (hasMoreMessages && !nextBeforeSeq.isNullOrBlank()) {
            incomingMessages.filter { isAtOrAfterCursor(it, nextBeforeSeq) }
        } else {
            incomingMessages
        }
        val existingMaxSeq = existingMessages.mapNotNull { it.seqOrder }.maxOrNull()
        val incomingMinSeq = filteredIncoming.mapNotNull { it.seqOrder }.minOrNull()
        val hasGap = hasMoreMessages &&
            existingMaxSeq != null &&
            incomingMinSeq != null &&
            incomingMinSeq > existingMaxSeq + 1
        return if (hasGap) {
            PagedMessagesMerge(
                messages = sortMessages(filteredIncoming),
                hasMoreMessages = true,
                nextBeforeSeq = incomingMinSeq.toString(),
            )
        } else {
            PagedMessagesMerge(
                messages = mergeMessages(existingMessages, filteredIncoming),
                hasMoreMessages = hasMoreMessages,
                nextBeforeSeq = nextBeforeSeq,
            )
        }
    }

    private fun shouldClearDraftText(
        currentText: String,
        sentContent: String?,
        clearComposerInput: Boolean,
    ): Boolean {
        if (!clearComposerInput) return false
        val expected = sentContent?.trim() ?: return true
        return currentText.trim() == expected
    }

    private fun reconcileReplyTarget(
        target: RoomReplyTarget,
        room: RoomSummary,
    ): RoomReplyTarget {
        if (target !is RoomReplyTarget.Bot) return target
        val inactiveMemberIds = room.memberDetails
            .filter {
                it.state.equals("paused", ignoreCase = true) ||
                    it.state.equals("archived", ignoreCase = true) ||
                    it.state.equals("disabled", ignoreCase = true)
            }
            .map { it.botId }
            .toSet()
        val candidateMemberIds = if (room.members.isNotEmpty()) {
            room.members.toSet()
        } else {
            room.memberDetails.map { it.botId }.toSet()
        }
        val activeMemberIds = candidateMemberIds - inactiveMemberIds
        return if ((activeMemberIds.isNotEmpty() || inactiveMemberIds.isNotEmpty()) && target.botId !in activeMemberIds) {
            RoomReplyTarget.Auto
        } else {
            target
        }
    }

    private fun removeCommittingCard(
        committingByRoom: ImmutableMap<String, ImmutableSet<String>>,
        roomId: String?,
        cleanCardId: String,
    ): ImmutableMap<String, ImmutableSet<String>> {
        val cleanRoomId = roomId?.trim()?.takeIf { it.isNotEmpty() } ?: return committingByRoom
        val existing = committingByRoom[cleanRoomId] ?: return committingByRoom
        val remaining = (existing - cleanCardId).toImmutableSet()
        return if (remaining.isEmpty()) {
            (committingByRoom - cleanRoomId).toPersistentMap()
        } else {
            (committingByRoom + (cleanRoomId to remaining)).toPersistentMap()
        }
    }

    private fun saveDraft(
        drafts: ImmutableMap<String, RoomComposerDraft>,
        roomId: String?,
        composerInput: String,
        replyTarget: RoomReplyTarget,
        attachments: ImmutableList<ChatAttachmentDraft>,
    ): ImmutableMap<String, RoomComposerDraft> {
        val cleanId = roomId?.trim()?.takeIf { it.isNotEmpty() } ?: return drafts
        val candidate = RoomComposerDraft(
            composerInput = composerInput,
            replyTarget = replyTarget,
            attachments = attachments,
        )
        return if (candidate.isEmpty) {
            if (cleanId in drafts) (drafts - cleanId).toPersistentMap() else drafts
        } else {
            (drafts + (cleanId to candidate)).toPersistentMap()
        }
    }

    private fun deriveChainStatus(state: String, fallback: String): String = when (state.trim().uppercase()) {
        "TURN_ACTIVE", "ROUTING", "AWAITING_OWNER" -> "running"
        "COMPLETED" -> "completed"
        "HALTED_LOOP", "HALTED_BUDGET", "ESTOPPED", "HALTED" -> "halted"
        "ARCHIVED" -> "archived"
        "IDLE" -> "idle"
        else -> fallback
    }

    private fun appendBounded(existing: ImmutableSet<String>, id: String?): ImmutableSet<String> {
        val clean = id?.trim().orEmpty()
        if (clean.isEmpty() || clean in existing) return existing
        val list = existing.toMutableList()
        list.add(clean)
        while (list.size > MAX_TERMINAL_IDS) {
            list.removeAt(0)
        }
        return list.toImmutableSet()
    }
}
