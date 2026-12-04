package com.agentflow.mobile.viewmodel

import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import com.agentflow.mobile.core.model.ChatAttachmentDraft
import com.agentflow.mobile.core.model.RoomBotHandoff
import com.agentflow.mobile.core.model.RoomCardActionKind
import com.agentflow.mobile.core.model.RoomCardRemoteSettledException
import com.agentflow.mobile.core.model.RoomOwnerCard
import com.agentflow.mobile.core.model.RoomReplyTarget
import com.agentflow.mobile.core.model.RoomSendMode
import com.agentflow.mobile.core.model.RoomSummary
import com.agentflow.mobile.domain.mvi.RoomThreadReducer
import com.agentflow.mobile.domain.mvi.RoomThreadUiState
import com.agentflow.mobile.domain.repository.RoomRepository
import dagger.hilt.android.lifecycle.HiltViewModel
import javax.inject.Inject
import kotlinx.coroutines.Job
import kotlinx.coroutines.async
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.receiveAsFlow
import kotlinx.coroutines.launch

@HiltViewModel
class RoomThreadViewModel @Inject constructor(
    private val roomRepository: RoomRepository,
) : ViewModel() {

    private val mutableState = MutableStateFlow(RoomThreadUiState())
    val state: StateFlow<RoomThreadUiState> = mutableState.asStateFlow()

    private val messageChannel = Channel<String>(Channel.BUFFERED)
    val messages: Flow<String> = messageChannel.receiveAsFlow()

    private val createdRoomChannel = Channel<String>(Channel.BUFFERED)
    val roomCreated: Flow<String> = createdRoomChannel.receiveAsFlow()

    private val mutatedChannel = Channel<String>(Channel.BUFFERED)
    val roomMutated: Flow<String> = mutatedChannel.receiveAsFlow()

    private val botHandoffChannel = Channel<RoomBotHandoff>(Channel.BUFFERED)
    val botHandoffs: Flow<RoomBotHandoff> = botHandoffChannel.receiveAsFlow()

    private var loadJob: Job? = null
    private var olderMessagesJob: Job? = null
    private var realtimeJob: Job? = null
    private var awaitingExpiryJob: Job? = null

    fun openRoom(roomId: String, cached: RoomSummary? = null) {
        val current = mutableState.value
        val sameRoom = current.roomId == roomId
        if (!sameRoom || current.room == null) {
            olderMessagesJob?.cancel()
            mutableState.value = RoomThreadReducer.switchRoom(current, roomId, cached)
        }
        loadJob?.cancel()
        loadJob = viewModelScope.launch {
            val (roomResult, pageResult) = coroutineScope {
                val roomDeferred = async { roomRepository.getRoom(roomId) }
                val pageDeferred = async {
                    roomRepository.listRoomMessagesPage(
                        roomId = roomId,
                        beforeSeq = null,
                        limit = RoomRepository.DEFAULT_ROOM_MESSAGES_PAGE_SIZE,
                    )
                }
                roomDeferred.await() to pageDeferred.await()
            }
            roomResult
                .onSuccess { room ->
                    val pageFailure = pageResult.exceptionOrNull()
                    val transientPageFailure = pageFailure != null && pageFailure !is UnsupportedOperationException
                    mutableState.value = RoomThreadReducer.loaded(
                        state = mutableState.value,
                        room = room,
                        initialPage = pageResult.getOrNull(),
                        pageLoadFailed = transientPageFailure,
                    )
                }
                .onFailure { error ->
                    val msg = error.message ?: "그룹 대화를 불러오지 못했습니다"
                    mutableState.value = RoomThreadReducer.loadFailed(mutableState.value, msg, roomId = roomId)
                }
        }
        if (!sameRoom || realtimeJob?.isActive != true) {
            realtimeJob?.cancel()
            realtimeJob = viewModelScope.launch {
                roomRepository.observeRealtimeEvents().collect { event ->
                    mutableState.value = RoomThreadReducer.applyRealtime(mutableState.value, event)
                }
            }
        }
    }

    fun loadOlderMessages() {
        val current = mutableState.value
        val roomId = current.roomId ?: current.room?.roomId ?: return
        val beforeSeq = current.nextBeforeSeq?.trim()?.takeIf { it.isNotEmpty() } ?: return
        if (!current.hasMoreMessages || current.isLoadingOlderMessages) return
        mutableState.value = RoomThreadReducer.loadingOlderMessagesStarted(current)
        olderMessagesJob?.cancel()
        olderMessagesJob = viewModelScope.launch {
            roomRepository.listRoomMessagesPage(
                roomId = roomId,
                beforeSeq = beforeSeq,
                limit = RoomRepository.DEFAULT_ROOM_MESSAGES_PAGE_SIZE,
            )
                .onSuccess { page ->
                    mutableState.value = RoomThreadReducer.olderMessagesLoaded(mutableState.value, page)
                }
                .onFailure { error ->
                    val msg = error.message ?: "이전 메시지를 불러오지 못했습니다"
                    mutableState.value = RoomThreadReducer.olderMessagesLoadFailed(
                        state = mutableState.value,
                        message = msg,
                        roomId = roomId,
                    )
                    if (mutableState.value.roomId == roomId) {
                        messageChannel.trySend(msg)
                    }
                }
        }
    }

    fun refresh() {
        val roomId = mutableState.value.roomId ?: return
        openRoom(roomId, mutableState.value.room)
    }

    fun editInput(text: String) {
        mutableState.value = RoomThreadReducer.editInput(mutableState.value, text)
    }

    fun selectSendMode(mode: RoomSendMode) {
        mutableState.value = RoomThreadReducer.selectSendMode(mutableState.value, mode)
    }

    fun selectReplyTarget(target: RoomReplyTarget) {
        mutableState.value = RoomThreadReducer.selectReplyTarget(mutableState.value, target)
    }

    fun replyToBot(botId: String, botName: String) {
        val cleanId = botId.trim()
        if (cleanId.isEmpty()) return
        val cleanName = botName.trim().ifBlank { cleanId }
        selectReplyTarget(RoomReplyTarget.Bot(botId = cleanId, botName = cleanName))
    }

    fun addAttachment(attachment: ChatAttachmentDraft) {
        mutableState.value = RoomThreadReducer.addAttachment(mutableState.value, attachment)
    }

    fun removeAttachment(attachmentId: String) {
        mutableState.value = RoomThreadReducer.removeAttachment(mutableState.value, attachmentId)
    }

    fun reportAttachmentError(message: String) {
        mutableState.value = RoomThreadReducer.reportAttachmentError(mutableState.value, message)
    }

    fun insertMention(handle: String) {
        val updated = RoomThreadReducer.applyAtMention(mutableState.value.composerInput, handle)
        mutableState.value = RoomThreadReducer.editInput(mutableState.value, updated)
    }

    fun createRoom(
        name: String,
        botIds: List<String>,
        mode: String = "coordinator",
        maxHops: Int? = null,
        coordinatorBotId: String? = null,
        starterPrompt: String? = null,
    ) {
        val cleanMembers = botIds.map { it.trim() }.filter { it.isNotEmpty() }.distinct()
        if (cleanMembers.size < 2) {
            messageChannel.trySend("그룹 대화는 2명 이상의 봇을 선택해야 합니다")
            return
        }
        if (mutableState.value.isCreating) return
        mutableState.value = mutableState.value.copy(isCreating = true, errorMessage = null)
        viewModelScope.launch {
            roomRepository.createRoom(
                name = name,
                botIds = cleanMembers,
                mode = mode,
                maxHops = maxHops,
                coordinatorBotId = coordinatorBotId,
                starterPrompt = starterPrompt,
            )
                .onSuccess { room ->
                    val switched = RoomThreadReducer.switchRoom(
                        state = mutableState.value.copy(isCreating = false),
                        roomId = room.roomId,
                        cached = room,
                    )
                    mutableState.value = RoomThreadReducer.loaded(switched, room)
                    mutatedChannel.trySend(room.roomId)
                    createdRoomChannel.trySend(room.roomId)
                    messageChannel.trySend("그룹 대화를 만들었습니다")
                }
                .onFailure { error ->
                    val msg = error.message ?: "그룹 대화를 만들지 못했습니다"
                    mutableState.value = mutableState.value.copy(isCreating = false, errorMessage = msg)
                    messageChannel.trySend(msg)
                }
        }
    }

    fun toggleDeepDrill() {
        val current = mutableState.value
        mutableState.value = current.copy(deepDrill = !current.deepDrill)
    }

    fun sendMessage(
        sendModeOverride: RoomSendMode? = null,
        resume: Boolean = false,
    ) {
        val current = mutableState.value
        val roomId = current.roomId ?: current.room?.roomId ?: return
        val content = current.composerInput.trim()
        val sentAttachments = current.attachments
        if ((!resume && content.isEmpty() && sentAttachments.isEmpty()) || roomId in current.sendingRoomIds || current.isSending) return
        val effectiveSendMode = when {
            sendModeOverride != null -> sendModeOverride
            current.room?.isRunning == true -> current.selectedSendMode
            else -> null
        }
        val sentIds = sentAttachments.mapTo(mutableSetOf()) { it.id }
        mutableState.value = RoomThreadReducer.sendStarted(current, sentAttachments.size, roomId = roomId)
        viewModelScope.launch {
            val turnSeq = if (resume || current.room?.isCompleted == true || current.room?.isHalted == true) {
                null
            } else {
                current.room?.turnSeq
            }
            roomRepository.sendMessage(
                roomId = roomId,
                content = content,
                turnSeq = turnSeq,
                attachments = sentAttachments,
                sendMode = effectiveSendMode,
                resume = resume,
                deepDrill = current.deepDrill.takeIf { it },
                replyTarget = current.replyTarget,
            )
                .onSuccess { result ->
                    mutableState.value = RoomThreadReducer.sendSucceeded(
                        state = mutableState.value,
                        updatedRoom = result.room,
                        sentMessage = result.message,
                        sentAttachmentIds = sentIds,
                        roomId = roomId,
                        sentContent = content,
                    )
                    if (mutableState.value.roomId == roomId) {
                        scheduleAwaitingReplyExpiry()
                    }
                    mutatedChannel.trySend(roomId)
                    if (result.room == null && mutableState.value.roomId == roomId) {
                        roomRepository.getRoom(roomId).onSuccess { refreshed ->
                            mutableState.value = RoomThreadReducer.refreshedAfterSend(mutableState.value, refreshed)
                        }
                    }
                }
                .onFailure { error ->
                    val msg = error.message ?: "그룹 메시지를 보내지 못했습니다"
                    mutableState.value = RoomThreadReducer.sendFailed(mutableState.value, msg, roomId = roomId)
                    if (mutableState.value.roomId == roomId) {
                        messageChannel.trySend(msg)
                    }
                }
        }
    }

    fun resumeRoom(prompt: String? = null) {
        val current = mutableState.value
        val roomId = current.roomId ?: current.room?.roomId ?: return
        if (roomId in current.sendingRoomIds || current.isSending) return
        val activeRoom = current.room
        if (activeRoom != null && !activeRoom.canResume) {
            messageChannel.trySend("현재 상태에서는 그룹 대화를 재개할 수 없습니다.")
            return
        }
        val explicitPrompt = prompt?.trim()?.takeIf { it.isNotEmpty() }
        val usedComposerDraft = explicitPrompt == null && current.composerInput.isNotBlank()
        val effectivePrompt = explicitPrompt
            ?: current.composerInput.trim().ifBlank { "계속 진행해 주세요." }
        mutableState.value = RoomThreadReducer.sendStarted(current, 0, roomId = roomId)
        viewModelScope.launch {
            roomRepository.sendMessage(
                roomId = roomId,
                content = effectivePrompt,
                turnSeq = null,
                attachments = emptyList(),
                sendMode = null,
                resume = true,
            )
                .onSuccess { result ->
                    mutableState.value = RoomThreadReducer.sendSucceeded(
                        state = mutableState.value,
                        updatedRoom = result.room,
                        sentMessage = result.message,
                        roomId = roomId,
                        sentContent = if (usedComposerDraft) effectivePrompt else null,
                        clearComposerInput = usedComposerDraft,
                        resetReplyTarget = false,
                    )
                    if (mutableState.value.roomId == roomId) {
                        scheduleAwaitingReplyExpiry()
                    }
                    mutatedChannel.trySend(roomId)
                    messageChannel.trySend("그룹 대화를 재개했습니다")
                    if (result.room == null && mutableState.value.roomId == roomId) {
                        roomRepository.getRoom(roomId).onSuccess { refreshed ->
                            mutableState.value = RoomThreadReducer.refreshedAfterSend(mutableState.value, refreshed)
                        }
                    }
                }
                .onFailure { error ->
                    val msg = error.message ?: "그룹 대화를 재개하지 못했습니다"
                    mutableState.value = RoomThreadReducer.sendFailed(mutableState.value, msg, roomId = roomId)
                    if (mutableState.value.roomId == roomId) {
                        messageChannel.trySend(msg)
                    }
                }
        }
    }

    fun dismissCommitHandoff() {
        mutableState.value = RoomThreadReducer.dismissCommitHandoff(mutableState.value)
    }

    fun commitOwnerCard(
        card: RoomOwnerCard,
        actionKind: RoomCardActionKind,
        optionId: String? = null,
        params: Map<String, String>? = null,
        nowEpochMs: Long = System.currentTimeMillis(),
    ) {
        val current = mutableState.value
        val roomId = current.roomId ?: current.room?.roomId ?: return
        val cleanCardId = card.cardId.trim()
        if (cleanCardId.isEmpty() || !RoomThreadReducer.canCommitCard(current, card, nowEpochMs)) return
        mutableState.value = RoomThreadReducer.cardCommitStarted(current, cleanCardId, roomId = roomId)
        viewModelScope.launch {
            roomRepository.commitRoomCard(
                roomId = roomId,
                cardId = cleanCardId,
                actionKind = actionKind,
                optionId = optionId,
                params = params,
            )
                .onSuccess { result ->
                    mutableState.value = RoomThreadReducer.cardCommitSucceeded(
                        state = mutableState.value,
                        cardId = cleanCardId,
                        result = result,
                        roomId = roomId,
                    )
                    mutatedChannel.trySend(roomId)
                    val execution = result.execution
                    val confirmedAction = execution?.actionKind ?: actionKind
                    if (mutableState.value.roomId == roomId && confirmedAction == RoomCardActionKind.CONTINUE_WITH_BOT) {
                        val targetBotId = execution?.resolvedBotId(card.botId) ?: card.botId
                        if (!targetBotId.isNullOrBlank()) {
                            botHandoffChannel.trySend(
                                RoomBotHandoff(
                                    botId = targetBotId,
                                    displayName = execution?.prefill?.displayName,
                                    prompt = execution?.prefill?.prompt,
                                ),
                            )
                        }
                    }
                    val delegatedRunId = execution?.afRunId?.trim()?.takeIf { execution.delegated == true && it.isNotEmpty() }
                        ?: result.afRunId?.trim()?.takeIf { result.delegated == true && it.isNotEmpty() }
                    val feedback = if (confirmedAction == RoomCardActionKind.START_CODING_NEW_BRANCH && delegatedRunId != null) {
                        "af 코딩 실행을 시작했습니다 ($delegatedRunId)."
                    } else {
                        execution?.settledFeedbackKo
                            ?: if (actionKind == RoomCardActionKind.DISMISS) {
                                "제안 카드를 닫았습니다."
                            } else {
                                actionKind.settledLabelKo
                            }
                    }
                    messageChannel.trySend(feedback)
                }
                .onFailure { error ->
                    if (error is RoomCardRemoteSettledException) {
                        mutableState.value = RoomThreadReducer.cardCommitSettledRemotely(
                            state = mutableState.value,
                            cardId = error.cardId.trim().ifBlank { cleanCardId },
                            settledStatus = error.settledStatus,
                            message = error.message,
                            roomId = roomId,
                        )
                        if (mutableState.value.roomId == roomId) {
                            messageChannel.trySend(error.message)
                            roomRepository.getRoom(roomId).onSuccess { refreshed ->
                                mutableState.value = RoomThreadReducer.loaded(mutableState.value, refreshed)
                            }
                        }
                    } else {
                        val msg = error.message ?: "카드 작업을 처리하지 못했습니다."
                        mutableState.value = RoomThreadReducer.cardCommitFailed(
                            state = mutableState.value,
                            cardId = cleanCardId,
                            message = msg,
                            roomId = roomId,
                        )
                        if (mutableState.value.roomId == roomId) {
                            messageChannel.trySend(msg)
                        }
                    }
                }
        }
    }

    private fun scheduleAwaitingReplyExpiry() {
        awaitingExpiryJob?.cancel()
        if (mutableState.value.awaitingReplySinceMs == null) return
        awaitingExpiryJob = viewModelScope.launch {
            delay(RoomThreadReducer.AWAITING_REPLY_CAP_MS)
            mutableState.value = RoomThreadReducer.expireAwaitingReply(mutableState.value, System.currentTimeMillis())
        }
    }

    fun updateRoom(
        name: String? = null,
        botIds: List<String>? = null,
        mode: String? = null,
    ) {
        val current = mutableState.value
        val roomId = current.roomId ?: current.room?.roomId ?: return
        if (roomId in current.updatingRoomIds || current.isUpdating) return
        if (botIds != null && botIds.distinct().size < 2) {
            messageChannel.trySend("그룹 대화는 2명 이상의 봇이 필요합니다")
            return
        }
        mutableState.value = RoomThreadReducer.updateStarted(current, roomId = roomId)
        viewModelScope.launch {
            roomRepository.updateRoom(
                roomId = roomId,
                name = name,
                botIds = botIds,
                mode = mode,
            )
                .onSuccess { updated ->
                    mutableState.value = RoomThreadReducer.updateSucceeded(mutableState.value, updated, roomId = roomId)
                    mutatedChannel.trySend(roomId)
                    messageChannel.trySend("그룹 대화 멤버를 업데이트했습니다")
                }
                .onFailure { error ->
                    val msg = error.message ?: "그룹 대화 설정을 변경하지 못했습니다"
                    mutableState.value = RoomThreadReducer.updateFailed(mutableState.value, msg, roomId = roomId)
                    if (mutableState.value.roomId == roomId) {
                        messageChannel.trySend(msg)
                    }
                }
        }
    }

    fun stopRoom(reason: String? = null, botId: String? = null) {
        val current = mutableState.value
        val roomId = current.roomId ?: current.room?.roomId ?: return
        if (roomId in current.stoppingRoomIds || current.isStopping) return
        mutableState.value = RoomThreadReducer.stopStarted(current, roomId = roomId)
        viewModelScope.launch {
            roomRepository.stopRoom(roomId = roomId, reason = reason, botId = botId)
                .onSuccess { updated ->
                    mutableState.value = RoomThreadReducer.stopSucceeded(mutableState.value, updated, roomId = roomId)
                    mutatedChannel.trySend(roomId)
                    val feedback = if (botId.isNullOrBlank()) "그룹 대화를 멈췄습니다" else "선택한 봇을 멈췄습니다"
                    messageChannel.trySend(feedback)
                }
                .onFailure { error ->
                    val msg = error.message ?: "그룹 대화를 멈추지 못했습니다"
                    mutableState.value = RoomThreadReducer.stopFailed(mutableState.value, msg, roomId = roomId)
                    if (mutableState.value.roomId == roomId) {
                        messageChannel.trySend(msg)
                    }
                }
        }
    }

    override fun onCleared() {
        loadJob?.cancel()
        olderMessagesJob?.cancel()
        realtimeJob?.cancel()
        awaitingExpiryJob?.cancel()
        super.onCleared()
    }
}
