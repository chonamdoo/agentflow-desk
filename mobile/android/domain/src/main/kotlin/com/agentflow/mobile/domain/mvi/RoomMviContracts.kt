package com.agentflow.mobile.domain.mvi

import androidx.compose.runtime.Immutable
import com.agentflow.mobile.core.model.BotMessagePhase
import com.agentflow.mobile.core.model.ChatAttachmentDraft
import com.agentflow.mobile.core.model.DeskRealtimeEvent
import com.agentflow.mobile.core.model.RoomCardCommitExecution
import com.agentflow.mobile.core.model.RoomCardCommitResult
import com.agentflow.mobile.core.model.RoomMessage
import com.agentflow.mobile.core.model.RoomOwnerCard
import com.agentflow.mobile.core.model.RoomOwnerCardStatus
import com.agentflow.mobile.core.model.RoomProgressState
import com.agentflow.mobile.core.model.RoomSendMode
import com.agentflow.mobile.core.model.RoomSummary
import kotlinx.collections.immutable.ImmutableList
import kotlinx.collections.immutable.ImmutableSet
import kotlinx.collections.immutable.persistentListOf
import kotlinx.collections.immutable.persistentSetOf
import kotlinx.collections.immutable.toImmutableList
import kotlinx.collections.immutable.toImmutableSet

@Immutable
data class RoomThreadUiState(
    val roomId: String? = null,
    val room: RoomSummary? = null,
    val isLoading: Boolean = false,
    val isSending: Boolean = false,
    val sendingAttachmentCount: Int = 0,
    val isUpdating: Boolean = false,
    val isStopping: Boolean = false,
    val isCreating: Boolean = false,
    val composerInput: String = "",
    val attachments: ImmutableList<ChatAttachmentDraft> = persistentListOf(),
    val selectedSendMode: RoomSendMode = RoomSendMode.STEER,
    val deepDrill: Boolean = false,
    val committingCardIds: ImmutableSet<String> = persistentSetOf(),
    val pendingCommitHandoff: RoomCardCommitExecution? = null,
    val errorMessage: String? = null,
    val activeProgress: RoomProgressState? = null,
    val awaitingReplySinceMs: Long? = null,
    val terminalChainIds: ImmutableSet<String> = persistentSetOf(),
    val terminalMessageIds: ImmutableSet<String> = persistentSetOf(),
)

object RoomThreadReducer {
    private const val MAX_TERMINAL_IDS: Int = 256
    const val AWAITING_REPLY_CAP_MS: Long = 10 * 60_000L

    fun opening(roomId: String, cached: RoomSummary? = null): RoomThreadUiState =
        RoomThreadUiState(
            roomId = roomId,
            room = cached?.takeIf { it.roomId == roomId },
            isLoading = true,
        )

    fun loaded(state: RoomThreadUiState, room: RoomSummary): RoomThreadUiState {
        val mergedMessages = if (state.room?.roomId == room.roomId) {
            mergeMessages(state.room.messages, room.messages)
        } else {
            sortMessages(room.messages)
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
        return state.copy(
            roomId = room.roomId,
            room = room.copy(messages = mergedMessages),
            isLoading = false,
            isUpdating = false,
            isStopping = false,
            errorMessage = null,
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

    fun refreshedAfterSend(state: RoomThreadUiState, room: RoomSummary): RoomThreadUiState {
        val next = loaded(state, room)
        if (isReplyClosed(room)) return next
        val isIdleSnapshot = !room.isRunning && !room.isAwaitingOwner
        val keepAwaiting = (room.isRunning || isIdleSnapshot) && !hasReplyAfterLastUserMessage(room.messages)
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

    fun loadFailed(state: RoomThreadUiState, message: String): RoomThreadUiState =
        state.copy(isLoading = false, errorMessage = message)

    fun editInput(state: RoomThreadUiState, input: String): RoomThreadUiState =
        state.copy(composerInput = input, errorMessage = null)

    fun selectSendMode(state: RoomThreadUiState, mode: RoomSendMode): RoomThreadUiState =
        state.copy(selectedSendMode = mode)

    fun canCommitCard(
        state: RoomThreadUiState,
        card: RoomOwnerCard,
        nowEpochMs: Long,
    ): Boolean {
        if (card.cardId in state.committingCardIds) return false
        return card.isActionable(nowEpochMs)
    }

    fun cardCommitStarted(state: RoomThreadUiState, cardId: String): RoomThreadUiState =
        state.copy(
            committingCardIds = (state.committingCardIds + cardId).toImmutableSet(),
            errorMessage = null,
        )

    fun cardCommitSucceeded(
        state: RoomThreadUiState,
        cardId: String,
        result: RoomCardCommitResult,
    ): RoomThreadUiState =
        loaded(state, result.room).copy(
            committingCardIds = (state.committingCardIds - cardId).toImmutableSet(),
            pendingCommitHandoff = if (result.execution?.requiresHumanConfirmation == true) {
                result.execution
            } else {
                state.pendingCommitHandoff
            },
        )

    fun cardCommitSettledRemotely(
        state: RoomThreadUiState,
        cardId: String,
        settledStatus: RoomOwnerCardStatus,
        message: String,
    ): RoomThreadUiState {
        val updatedRoom = state.room?.let { room ->
            room.copy(
                ownerCards = room.ownerCards.map { card ->
                    if (card.cardId == cardId) card.copy(status = settledStatus) else card
                },
            )
        }
        return state.copy(
            room = updatedRoom,
            committingCardIds = (state.committingCardIds - cardId).toImmutableSet(),
            errorMessage = message,
        )
    }

    fun dismissCommitHandoff(state: RoomThreadUiState): RoomThreadUiState =
        state.copy(pendingCommitHandoff = null)

    fun cardCommitFailed(
        state: RoomThreadUiState,
        cardId: String,
        message: String,
    ): RoomThreadUiState =
        state.copy(
            committingCardIds = (state.committingCardIds - cardId).toImmutableSet(),
            errorMessage = message,
        )

    fun addAttachment(state: RoomThreadUiState, attachment: ChatAttachmentDraft): RoomThreadUiState {
        if (state.attachments.size >= ChatAttachmentDraft.MAX_ATTACHMENTS) {
            return state.copy(errorMessage = "첨부 파일은 최대 ${ChatAttachmentDraft.MAX_ATTACHMENTS}개까지 보낼 수 있습니다.")
        }
        val nextTotal = state.attachments.sumOf { it.sizeBytes } + attachment.sizeBytes
        if (nextTotal > ChatAttachmentDraft.MAX_TOTAL_BYTES) {
            return state.copy(errorMessage = "전체 첨부 용량은 최대 12MB까지 보낼 수 있습니다.")
        }
        return state.copy(
            attachments = (state.attachments + attachment).toImmutableList(),
            errorMessage = null,
        )
    }

    fun removeAttachment(state: RoomThreadUiState, attachmentId: String): RoomThreadUiState =
        state.copy(
            attachments = state.attachments.filterNot { it.id == attachmentId }.toImmutableList(),
            errorMessage = null,
        )

    fun reportAttachmentError(state: RoomThreadUiState, message: String): RoomThreadUiState =
        state.copy(errorMessage = message)

    fun sendStarted(state: RoomThreadUiState, attachmentCount: Int = state.attachments.size): RoomThreadUiState =
        state.copy(isSending = true, sendingAttachmentCount = attachmentCount, errorMessage = null)

    fun sendSucceeded(
        state: RoomThreadUiState,
        updatedRoom: RoomSummary?,
        sentMessage: RoomMessage?,
        sentAttachmentIds: Set<String> = emptySet(),
        nowEpochMs: Long = System.currentTimeMillis(),
    ): RoomThreadUiState {
        val baseRoom = updatedRoom ?: state.room
        val mergedRoom = when {
            baseRoom == null -> null
            sentMessage != null -> baseRoom.copy(
                messages = mergeMessages(baseRoom.messages, sentMessage),
            )
            else -> baseRoom.copy(messages = sortMessages(baseRoom.messages))
        }
        val nextTerminalChains = if (mergedRoom != null && mergedRoom.isRunning && mergedRoom.activeChainId != null) {
            (state.terminalChainIds - mergedRoom.activeChainId!!).toImmutableSet()
        } else {
            state.terminalChainIds
        }
        val remainingAttachments = if (sentAttachmentIds.isEmpty()) {
            persistentListOf()
        } else {
            state.attachments.filterNot { it.id in sentAttachmentIds }.toImmutableList()
        }
        return state.copy(
            room = mergedRoom,
            isSending = false,
            sendingAttachmentCount = 0,
            composerInput = "",
            attachments = remainingAttachments,
            errorMessage = null,
            awaitingReplySinceMs = if (updatedRoom != null && (updatedRoom.isHalted || updatedRoom.isArchived)) {
                null
            } else {
                nowEpochMs
            },
            terminalChainIds = nextTerminalChains,
        )
    }

    fun sendFailed(state: RoomThreadUiState, message: String): RoomThreadUiState =
        state.copy(isSending = false, sendingAttachmentCount = 0, errorMessage = message, awaitingReplySinceMs = null)

    fun updateStarted(state: RoomThreadUiState): RoomThreadUiState =
        state.copy(isUpdating = true, errorMessage = null)

    fun updateFailed(state: RoomThreadUiState, message: String): RoomThreadUiState =
        state.copy(isUpdating = false, errorMessage = message)

    fun stopStarted(state: RoomThreadUiState): RoomThreadUiState =
        state.copy(isStopping = true, errorMessage = null)

    fun stopSucceeded(state: RoomThreadUiState, updatedRoom: RoomSummary): RoomThreadUiState =
        loaded(state, updatedRoom).copy(
            activeProgress = null,
            awaitingReplySinceMs = null,
            terminalChainIds = appendBounded(state.terminalChainIds, updatedRoom.activeChainId ?: state.room?.activeChainId),
        )

    fun stopFailed(state: RoomThreadUiState, message: String): RoomThreadUiState =
        state.copy(isStopping = false, errorMessage = message)

    fun applyRealtime(state: RoomThreadUiState, event: DeskRealtimeEvent): RoomThreadUiState {
        val currentRoom = state.room
        val targetRoomId = state.roomId ?: currentRoom?.roomId ?: return state

        return when (event) {
            is DeskRealtimeEvent.RoomMessageReceived -> {
                if (event.roomId != targetRoomId) return state
                val base = currentRoom ?: return state
                val nextState = event.state?.takeIf { it.isNotBlank() } ?: base.state
                val nextTurnSeq = event.turnSeq ?: base.turnSeq
                val nextChainId = event.chainId?.takeIf { it.isNotBlank() } ?: base.activeChainId
                val nextMessages = mergeMessages(base.messages, event.message)
                val updated = base.copy(
                    state = nextState,
                    chainStatus = deriveChainStatus(nextState, base.chainStatus),
                    turnSeq = nextTurnSeq,
                    activeChainId = nextChainId,
                    messages = nextMessages,
                )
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
                val nextState = event.state?.takeIf { it.isNotBlank() } ?: base.state
                val nextMembers = event.members ?: base.members
                val nextChainStatus = deriveChainStatus(nextState, base.chainStatus)
                val updated = base.copy(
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
                val nextState = event.state.ifBlank { "COMPLETED" }
                val terminalChain = event.chainId ?: base.activeChainId
                val updated = base.copy(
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
        if (winner === incoming && incoming.toolEvents.isEmpty() && local.toolEvents.isNotEmpty()) {
            return incoming.copy(toolEvents = local.toolEvents)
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
        messages.sortedWith(compareBy<RoomMessage> { it.turnSeq }.thenBy { it.createdAtEpochMs }.thenBy { it.messageId })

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
