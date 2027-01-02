package com.agentflow.mobile.viewmodel

import com.agentflow.mobile.domain.repository.HeldExecutionState
import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import com.agentflow.mobile.core.model.ChatAttachmentDraft
import com.agentflow.mobile.core.model.DeskRealtimeEvent
import com.agentflow.mobile.core.model.RoomBotHandoff
import com.agentflow.mobile.core.model.RoomCardActionKind
import com.agentflow.mobile.core.model.RoomCardRemoteSettledException
import com.agentflow.mobile.core.model.RoomOwnerCard
import com.agentflow.mobile.core.model.RoomReplyTarget
import com.agentflow.mobile.core.model.RoomSendMode
import com.agentflow.mobile.core.model.RoomSummary
import com.agentflow.mobile.domain.mvi.RoomMemberEdit
import com.agentflow.mobile.domain.mvi.RoomReadStamp
import com.agentflow.mobile.domain.mvi.editSource
import com.agentflow.mobile.domain.mvi.RoomThreadReducer
import com.agentflow.mobile.domain.mvi.RoomThreadUiState
import com.agentflow.mobile.domain.mvi.formatUserFacingNetworkError
import com.agentflow.mobile.domain.mvi.isConnectivityErrorMessage
import com.agentflow.mobile.domain.repository.AccessForbiddenException
import com.agentflow.mobile.domain.repository.RoomEditConflict
import com.agentflow.mobile.domain.repository.RoomDetailObserver
import com.agentflow.mobile.domain.repository.RoomRepository
import com.agentflow.mobile.domain.repository.PendingRoomDelivery
import com.agentflow.mobile.domain.repository.RoomDeliveryContext
import com.agentflow.mobile.domain.repository.RoomDeliveryDeferred
import com.agentflow.mobile.domain.repository.RoomSubmission
import java.io.IOException
import kotlinx.collections.immutable.persistentListOf
import kotlinx.collections.immutable.toPersistentMap
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.withContext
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

    private var memberReadJob: Job? = null
    private var memberRequest = 0L
    private var loadJob: Job? = null
    private var olderMessagesJob: Job? = null
    private var realtimeJob: Job? = null
    private var awaitingExpiryJob: Job? = null
    private val owners = mutableMapOf<String, RoomDeliveryContext>()
    private var connection = 0L
    private var deliveryRevision = 0L

    fun resetConnection() {
        connection++
        memberReadJob?.cancel()
        loadJob?.cancel()
        olderMessagesJob?.cancel()
        realtimeJob?.cancel()
        awaitingExpiryJob?.cancel()
        owners.clear()
        mutableState.value = RoomThreadUiState()
    }

    fun openRoom(roomId: String, cached: RoomSummary? = null) {
        val current = mutableState.value
        val sameRoom = current.roomId == roomId
        if (sameRoom && current.room?.replyProgress != null) {
            mutableState.value = current.copy(room = current.room?.copy(replyProgress = null))
        }
        if (!sameRoom || current.room == null) {
            memberReadJob?.cancel()
            olderMessagesJob?.cancel()
            val switched = RoomThreadReducer.switchRoom(current, roomId, cached)
            mutableState.value = if (sameRoom) {
                switched.copy(isAccessForbidden = current.isAccessForbidden)
            } else {
                switched
            }
        }
        loadJob?.cancel()
        loadJob = viewModelScope.launch {
            val revision = deliveryRevision
            val (roomResult, pageResult) = coroutineScope {
                val observer = detailObserver(roomId, coroutineContext[Job])
                val roomDeferred = async(observer) {
                    roomRepository.openThread(roomId).onSuccess { snapshot ->
                        if (snapshot.context?.let(roomRepository::isCurrentDelivery) != false) {
                            observer.receive(snapshot.room)
                        }
                    }
                }
                val pageDeferred = async {
                    roomRepository.listRoomMessagesPage(
                        roomId = roomId,
                        beforeSeq = null,
                        limit = RoomRepository.DEFAULT_ROOM_MESSAGES_PAGE_SIZE,
                    )
                }
                roomDeferred.await() to pageDeferred.await()
            }
            ensureActive()
            if (mutableState.value.roomId != roomId) return@launch
            if (revision != deliveryRevision) {
                refresh()
                return@launch
            }
            roomResult
                .onSuccess { thread ->
                    val context = thread.context
                    val previous = owners[roomId]
                    if (context != null) {
                        if (!roomRepository.isCurrentDelivery(context)) return@launch
                        owners[roomId] = context
                    }
                    val currentState = mutableState.value
                    val clean = if (context != null && previous != null && previous != context) {
                        RoomThreadReducer.sendFailed(currentState, "", roomId).copy(
                            composerInput = "",
                            attachments = persistentListOf(),
                            replyTarget = RoomReplyTarget.Auto,
                            draftsByRoomId = (currentState.draftsByRoomId - roomId).toPersistentMap(),
                        )
                    } else {
                        currentState
                    }
                    val pageFailure = pageResult.exceptionOrNull()
                    val pageForbidden = pageFailure is AccessForbiddenException || pageFailure is SecurityException
                    val transientPageFailure = pageFailure != null && pageFailure !is UnsupportedOperationException
                    mutableState.value = RoomThreadReducer.displayDetail(
                        state = clean.copy(
                            delivery = context,
                            pending = if (clean.isSending) clean.pending else thread.pending,
                            heldExecutions = if (clean.delivery == context) clean.heldExecutions else kotlinx.collections.immutable.persistentMapOf(),
                        ),
                        room = thread.room,
                        initialPage = pageResult.getOrNull(),
                        pageLoadFailed = transientPageFailure,
                    ).let { next ->
                        if (pageForbidden || (transientPageFailure && clean.isAccessForbidden)) {
                            next.copy(isAccessForbidden = true)
                        } else {
                            next
                        }
                    }
                }
                .onFailure { error ->
                    val pageFailure = pageResult.exceptionOrNull()
                    val pageForbidden = pageFailure is AccessForbiddenException || pageFailure is SecurityException
                    val msg = formatUserFacingNetworkError(error.message ?: "그룹 대화를 불러오지 못했습니다")
                    val forbidden = error is AccessForbiddenException || error is SecurityException || pageForbidden
                    mutableState.value = RoomThreadReducer.loadFailed(
                        state = mutableState.value,
                        message = msg,
                        roomId = roomId,
                        isConnectionLost = !forbidden && isOfflineError(error, msg),
                        isAccessForbidden = forbidden,
                    )
                }
        }
        if (!sameRoom || realtimeJob?.isActive != true) {
            realtimeJob?.cancel()
            realtimeJob = viewModelScope.launch {
                roomRepository.observeRealtimeEvents().collect { event ->
                    val previous = mutableState.value
                    val updated = RoomThreadReducer.applyRealtime(previous, event)
                    mutableState.value = updated
                    if (event is DeskRealtimeEvent.Reconnected ||
                        (updated !== previous && updated.room !== previous.room)
                    ) {
                        refresh()
                    }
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
                    val forbidden = error is AccessForbiddenException || error is SecurityException
                    mutableState.value = RoomThreadReducer.olderMessagesLoadFailed(mutableState.value, roomId)
                        .let { next ->
                            if (forbidden && next.roomId == roomId) {
                                next.copy(isAccessForbidden = true)
                            } else {
                                next
                            }
                        }
                }
        }
    }

    fun refresh() {
        val current = mutableState.value
        val roomId = current.roomId ?: return
        if (current.errorMessage != null || current.isConnectionLost || current.needsMemberRefresh || current.conflictingTurnSeq != null) {
            mutableState.value = current.copy(isLoading = true)
        }
        openRoom(roomId, current.room)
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
        val expectedConnection = connection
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
                    if (connection != expectedConnection) return@onSuccess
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
                    if (connection != expectedConnection) return@onFailure
                    val msg = formatUserFacingNetworkError(error.message ?: "그룹 대화를 만들지 못했습니다")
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
        val turnSeq = current.room?.takeUnless { resume || it.isCompleted || it.isHalted }?.turnSeq
        deliver(
            RoomSubmission(content, turnSeq, sentAttachments, effectiveSendMode, resume, current.deepDrill.takeIf { it }, current.replyTarget),
        )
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
        deliver(RoomSubmission(effectivePrompt, null, resume = true), consumeText = usedComposerDraft)
    }

    fun checkExecution(context: RoomDeliveryContext, id: String, resume: Boolean) {
        val state = mutableState.value
        if (state.delivery != context || context.roomId != state.roomId || state.isLoading || state.isSending ||
            state.pending != null || state.room?.messages?.none { it.roomId == context.roomId && it.heldClientMessageId == id } != false
        ) return
        val prior = state.heldExecutions[id]
        if (prior is HeldExecutionState.Checking || prior is HeldExecutionState.Accepted ||
            resume != (prior is HeldExecutionState.Resumable)
        ) return
        val checking = HeldExecutionState.Checking()
        val token = (prior as? HeldExecutionState.Resumable)?.token
        mutableState.value = state.copy(heldExecutions = state.heldExecutions.toPersistentMap().putting(id, checking))
        viewModelScope.launch {
            val result = roomRepository.checkHeldExecution(context, id, token).getOrDefault(HeldExecutionState.Unknown)
            val latest = mutableState.value
            if (latest.delivery != context || latest.heldExecutions[id] !== checking) return@launch
            val status = if (roomRepository.isCurrentDelivery(context)) result else HeldExecutionState.Unknown
            mutableState.value = latest.copy(heldExecutions = latest.heldExecutions.toPersistentMap().putting(id, status))
            if (status is HeldExecutionState.Accepted) {
                deliveryRevision++
                refresh()
            }
        }
    }

    fun retryDelivery(record: PendingRoomDelivery) {
        if (!record.canRetry) return
        deliver(retry = record, confirmedResumeToken = null, consumeText = false)
    }

    fun resumeDelivery(record: PendingRoomDelivery, expectedResumeToken: String) {
        if (!record.canRetry) return
        val activeToken = (mutableState.value.heldExecutions[record.id] as? HeldExecutionState.Resumable)?.token
        if (activeToken == null || activeToken != expectedResumeToken) return
        deliver(retry = record, confirmedResumeToken = activeToken, consumeText = false)
    }

    private fun currentDelivery(epoch: Long, context: RoomDeliveryContext): Boolean {
        if (connection != epoch || owners[context.roomId] != context) return false
        deliveryRevision++
        if (roomRepository.isCurrentDelivery(context)) return true
        val failed = RoomThreadReducer.sendFailed(mutableState.value, "연결을 다시 확인해 주세요", context.roomId)
        mutableState.value = if (failed.roomId == context.roomId) failed.copy(delivery = null, pending = null) else failed
        if (failed.roomId == context.roomId) refresh()
        return false
    }

    fun discardDelivery(record: PendingRoomDelivery) {
        val current = mutableState.value
        val context = current.delivery ?: return
        if (current.pending != record || current.isSending || current.roomId != context.roomId) return
        val epoch = connection
        mutableState.value = RoomThreadReducer.sendStarted(current, 0, context.roomId)
        viewModelScope.launch {
            val result = roomRepository.discard(context, record)
            if (!currentDelivery(epoch, context)) return@launch
            val failure = result.exceptionOrNull()
            val error = failure?.message?.let(::formatUserFacingNetworkError)
            val offlineError = failure != null && isOfflineError(failure, error.orEmpty())
            val next = RoomThreadReducer.sendFailed(
                state = mutableState.value,
                message = error.orEmpty(),
                roomId = context.roomId,
                isConnectionLost = mutableState.value.isConnectionLost || offlineError,
            )
            if (next.roomId == context.roomId) {
                val clearedHeld = if (result.isSuccess) next.heldExecutions.toPersistentMap().removing(record.id) else next.heldExecutions
                mutableState.value = next.copy(
                    errorMessage = error,
                    pending = if (result.isSuccess) null else record,
                    heldExecutions = clearedHeld,
                )
                if (result.isFailure) refresh()
            } else {
                mutableState.value = next
            }
        }
    }

    private fun deliver(
        submission: RoomSubmission? = null,
        retry: PendingRoomDelivery? = null,
        confirmedResumeToken: String? = null,
        consumeText: Boolean = true,
    ) {
        val current = mutableState.value
        val context = current.delivery ?: return
        val roomId = context.roomId
        if (current.roomId != roomId || current.pending != retry || current.isSending || roomId in current.sendingRoomIds) return
        val epoch = connection
        val attachments = submission?.attachments.orEmpty()
        val sentIds = attachments.mapTo(mutableSetOf()) { it.id }
        val clearedHeld = if (retry != null) current.heldExecutions.toPersistentMap().removing(retry.id) else current.heldExecutions
        mutableState.value = RoomThreadReducer.sendStarted(current.copy(heldExecutions = clearedHeld), attachments.size, roomId)
        val observer = detailObserver(roomId)
        viewModelScope.launch(observer) {
            val result = when {
                submission != null -> roomRepository.submit(context, submission)
                confirmedResumeToken != null -> roomRepository.resumePendingDelivery(context, requireNotNull(retry), confirmedResumeToken)
                else -> roomRepository.retry(context, requireNotNull(retry))
            }
            if (!currentDelivery(epoch, context)) return@launch
            val error = result.exceptionOrNull()
            val delivered = result.getOrNull()
            var next = mutableState.value
            if (delivered != null || error is RoomDeliveryDeferred) {
                next = RoomThreadReducer.sendSucceeded(
                    state = next,
                    updatedRoom = delivered?.room,
                    sentMessage = delivered?.message,
                    sentAttachmentIds = sentIds,
                    roomId = roomId,
                    sentContent = submission?.content,
                    clearComposerInput = consumeText,
                    resetReplyTarget = submission?.resume == false,
                    detailObserved = observer.observed(delivered?.room),
                )
            }
            if (error != null) {
                val message = formatUserFacingNetworkError(error.message ?: "그룹 메시지를 보내지 못했습니다")
                val offlineError = error !is RoomDeliveryDeferred && isOfflineError(error, message)
                next = RoomThreadReducer.sendFailed(
                    state = next,
                    message = message,
                    roomId = roomId,
                    isConnectionLost = next.isConnectionLost || offlineError,
                )
                if (next.roomId == roomId) {
                    if (error is RoomDeliveryDeferred) {
                        val resumableToken = error.resumableToken
                        val nextHeld = if (resumableToken != null) {
                            next.heldExecutions.toPersistentMap().putting(
                                error.pending.id,
                                HeldExecutionState.Resumable(resumableToken),
                            )
                        } else {
                            next.heldExecutions.toPersistentMap().removing(error.pending.id)
                        }
                        next = next.copy(pending = error.pending, heldExecutions = nextHeld)
                    }
                    messageChannel.trySend(message)
                }
            } else {
                if (next.roomId == roomId) {
                    val cleanedHeld = if (retry != null) next.heldExecutions.toPersistentMap().removing(retry.id) else next.heldExecutions
                    next = next.copy(pending = null, heldExecutions = cleanedHeld)
                }
                mutatedChannel.trySend(roomId)
            }
            mutableState.value = next
            if (next.roomId == roomId) {
                if (delivered != null) {
                    scheduleAwaitingReplyExpiry()
                    if (submission?.resume == true) messageChannel.trySend("그룹 대화를 재개했습니다")
                }
                if (delivered?.room == null || retry != null) refresh()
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
        val epoch = connection
        val observer = detailObserver(roomId)
        viewModelScope.launch(observer) {
            roomRepository.commitRoomCard(
                roomId = roomId,
                cardId = cleanCardId,
                actionKind = actionKind,
                optionId = optionId,
                params = params,
            )
                .onSuccess { result ->
                    if (epoch != connection) return@onSuccess
                    mutableState.value = RoomThreadReducer.cardCommitSucceeded(
                        state = mutableState.value,
                        cardId = cleanCardId,
                        result = result,
                        roomId = roomId,
                        detailObserved = observer.observed(result.room),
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
                    if (epoch != connection) return@onFailure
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
                            readRoom(roomId).onSuccess { refreshed ->
                                if (epoch == connection) {
                                    mutableState.value = RoomThreadReducer.displayDetail(
                                        mutableState.value, refreshed,
                                    )
                                }
                            }
                        }
                    } else {
                        val msg = formatUserFacingNetworkError(error.message ?: "카드 작업을 처리하지 못했습니다.")
                        mutableState.value = RoomThreadReducer.cardCommitFailed(
                            state = mutableState.value,
                            cardId = cleanCardId,
                            message = msg,
                            roomId = roomId,
                            isConnectionLost = mutableState.value.isConnectionLost || isOfflineError(error, msg),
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

    private var readOrder = 0L

    internal fun beginRead(): RoomReadStamp = mutableState.value.readStamp(++readOrder)

    private fun detailObserver(
        roomId: String,
        read: Job? = null,
        forDisplay: Boolean = true,
        membersOnly: Boolean = false,
    ): RoomDetailObserver {
        val epoch = connection
        val started = beginRead()
        return RoomDetailObserver { incoming ->
            if (connection == epoch && incoming.roomId == roomId) {
                mutableState.value = RoomThreadReducer.receiveDetail(
                    mutableState.value, incoming, forDisplay && read?.isActive != false, started, membersOnly,
                )
            }
        }
    }

    private fun RoomDetailObserver.observed(detail: RoomSummary?): Boolean =
        detail != null && received?.editSource() == detail.editSource()

    private suspend fun readRoom(
        roomId: String,
        forDisplay: Boolean = true,
        membersOnly: Boolean = false,
    ): Result<RoomSummary> {
        val observer = detailObserver(roomId, kotlin.coroutines.coroutineContext[Job], forDisplay, membersOnly)
        return withContext(observer) { roomRepository.getRoom(roomId) }.onSuccess(observer.receive)
    }

    internal fun observeRoomList(rooms: List<RoomSummary>, started: RoomReadStamp?): List<RoomSummary> {
        val current = mutableState.value
        val stamp = started ?: current.readStamp(Long.MIN_VALUE)
        val next = RoomThreadReducer.observeRoomList(current, rooms, stamp)
        mutableState.value = next
        return rooms.map { RoomThreadReducer.displayRoom(next, it) }
    }

    fun editMembers(open: Boolean) {
        memberReadJob?.cancel()
        val current = mutableState.value
        if (!open) {
            mutableState.value = current.copy(memberRead = null)
            return
        }
        val roomId = current.roomId ?: return
        if (current.room?.roomId != roomId || current.isAccessForbidden) return
        val request = ++memberRequest
        mutableState.value = RoomThreadReducer.startMemberRead(current, request)
        memberReadJob = viewModelScope.launch {
            val result = readRoom(roomId, membersOnly = true)
            ensureActive()
            val active = mutableState.value
            if (active.memberRead?.request != request || active.roomId != roomId) return@launch
            val error = result.exceptionOrNull()
            val next = RoomThreadReducer.finishMemberRead(active, request, result.getOrNull(), detailObserved = true)
            mutableState.value = if (error is AccessForbiddenException || error is SecurityException) {
                next.copy(isAccessForbidden = true)
            } else {
                next
            }
        }
    }

    fun updateRoom(edit: RoomMemberEdit) {
        val current = mutableState.value
        val roomId = edit.source.roomId
        if (current.roomId != roomId || current.room?.roomId != roomId) return
        if (roomId in current.updatingRoomIds || current.isUpdating) return
        val read = current.memberRead ?: return
        if (read.request != edit.request || read.source?.editSource() != edit.source || current.isAccessForbidden) return
        if (read.changed || current.needsMemberRefresh || current.room?.editSource() != edit.source || edit.source.turnSeq == current.conflictingTurnSeq) {
            mutableState.value = RoomThreadReducer.updateFailed(
                current,
                RoomEditConflict().message.orEmpty(),
                conflictingTurnSeq = current.conflictingTurnSeq,
            )
            refresh()
            return
        }
        val botIds = edit.botIds
        if (botIds != null && botIds.distinct().size < 2) {
            messageChannel.trySend("그룹 대화는 2명 이상의 봇이 필요합니다")
            return
        }
        val activeConnection = connection
        mutableState.value = RoomThreadReducer.updateStarted(current, roomId = roomId)
        viewModelScope.launch {
            val checked = if (botIds != null) readRoom(roomId, forDisplay = false) else null
            if (connection != activeConnection) return@launch
            ensureActive()
            val conflict = checked?.getOrNull()?.let { !mutableState.value.canReplaceMembers(edit, it) } == true
            val failure = checked?.exceptionOrNull()
            val result = when {
                failure != null -> Result.failure(failure)
                conflict -> Result.failure(RoomEditConflict())
                else -> roomRepository.updateRoom(
                    roomId = roomId,
                    name = edit.name,
                    botIds = botIds,
                    mode = edit.mode,
                    turnSeq = edit.source.turnSeq,
                )
            }
            result
                .onSuccess { updated ->
                    if (connection != activeConnection) return@launch
                    deliveryRevision++
                    mutableState.value = RoomThreadReducer.updateSucceeded(mutableState.value, updated, roomId = roomId)
                    if (mutableState.value.roomId == roomId && mutableState.value.needsMemberRefresh) refresh()
                    mutatedChannel.trySend(roomId)
                    messageChannel.trySend("그룹 대화 멤버를 업데이트했습니다")
                }
                .onFailure { error ->
                    if (connection != activeConnection) return@launch
                    val msg = formatUserFacingNetworkError(error.message ?: "그룹 대화 설정을 변경하지 못했습니다")
                    val active = mutableState.value
                    val ownsRead = active.memberRead?.request == edit.request
                    mutableState.value = RoomThreadReducer.updateFailed(
                        state = if (conflict && ownsRead) {
                            active.copy(memberRead = active.memberRead?.copy(changed = true))
                        } else {
                            mutableState.value
                        },
                        message = msg,
                        conflictingTurnSeq = edit.source.turnSeq.takeIf { error is RoomEditConflict && !conflict },
                        roomId = roomId,
                        isConnectionLost = mutableState.value.isConnectionLost || isOfflineError(error, msg),
                    )
                    if (active.roomId == roomId && (ownsRead || active.memberRead == null)) {
                        messageChannel.trySend(msg)
                        if (error is RoomEditConflict || msg.contains("다른 기기") || msg.contains("순서가 바뀌")) {
                            refresh()
                        }
                    }
                }
        }
    }

    fun stopRoom(reason: String? = null, botId: String? = null) {
        val current = mutableState.value
        val roomId = current.roomId ?: current.room?.roomId ?: return
        if (roomId in current.stoppingRoomIds || current.isStopping) return
        mutableState.value = RoomThreadReducer.stopStarted(current, roomId = roomId)
        val started = beginRead()
        val epoch = connection
        viewModelScope.launch {
            roomRepository.stopRoom(roomId = roomId, reason = reason, botId = botId)
                .onSuccess { updated ->
                    if (epoch != connection) return@onSuccess
                    mutableState.value = RoomThreadReducer.stopSucceeded(
                        mutableState.value, updated, roomId, current.room, started,
                    )
                    mutatedChannel.trySend(roomId)
                    val feedback = if (botId.isNullOrBlank()) "그룹 대화를 멈췄습니다" else "선택한 봇과 그룹 대화를 멈췄습니다"
                    messageChannel.trySend(feedback)
                }
                .onFailure { error ->
                    if (epoch != connection) return@onFailure
                    val msg = formatUserFacingNetworkError(error.message ?: "그룹 대화를 멈추지 못했습니다")
                    mutableState.value = RoomThreadReducer.stopFailed(
                        state = mutableState.value,
                        message = msg,
                        roomId = roomId,
                        isConnectionLost = mutableState.value.isConnectionLost || isOfflineError(error, msg),
                    )
                    if (mutableState.value.roomId == roomId) {
                        messageChannel.trySend(msg)
                    }
                }
        }
    }

    private fun isOfflineError(error: Throwable, formattedMessage: String): Boolean =
        error is IOException ||
            isConnectivityErrorMessage(error.message) ||
            isConnectivityErrorMessage(formattedMessage)

    override fun onCleared() {
        memberReadJob?.cancel()
        loadJob?.cancel()
        olderMessagesJob?.cancel()
        realtimeJob?.cancel()
        awaitingExpiryJob?.cancel()
        super.onCleared()
    }
}
