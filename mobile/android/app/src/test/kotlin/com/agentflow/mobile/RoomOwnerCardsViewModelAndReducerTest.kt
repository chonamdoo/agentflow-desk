package com.agentflow.mobile

import com.agentflow.mobile.core.agui.AgUiStreamSignal
import com.agentflow.mobile.core.model.AgentHueSlot
import com.agentflow.mobile.core.model.BotCharacterState
import com.agentflow.mobile.core.model.BotChatSendResult
import com.agentflow.mobile.core.model.BotChatThread
import com.agentflow.mobile.core.model.BotDetailSummary
import com.agentflow.mobile.core.model.BotRoutineSummary
import com.agentflow.mobile.core.model.BotSummary
import com.agentflow.mobile.core.model.BotTemplateCategory
import com.agentflow.mobile.core.model.BotTemplateSummary
import com.agentflow.mobile.core.model.CardState
import com.agentflow.mobile.core.model.ChatAttachmentDraft
import com.agentflow.mobile.core.model.ChatModelOption
import com.agentflow.mobile.core.model.ConnectorHealthSummary
import com.agentflow.mobile.core.model.DeskRealtimeEvent
import com.agentflow.mobile.core.model.GenUiSubmission
import com.agentflow.mobile.core.model.RoomCardActionKind
import com.agentflow.mobile.core.model.RoomCardCommitExecution
import com.agentflow.mobile.core.model.RoomCardCommitPrefill
import com.agentflow.mobile.core.model.RoomCardCommitResult
import com.agentflow.mobile.core.model.RoomCardRemoteSettledException
import com.agentflow.mobile.core.model.RoomMessage
import com.agentflow.mobile.core.model.RoomMemberDetail
import com.agentflow.mobile.core.model.RoomMessagesPage
import com.agentflow.mobile.core.model.RoomOwnerCard
import com.agentflow.mobile.core.model.RoomOwnerCardKind
import com.agentflow.mobile.core.model.RoomOwnerCardStatus
import com.agentflow.mobile.core.model.RoomProgressState
import com.agentflow.mobile.core.model.RoomReplyTarget
import com.agentflow.mobile.core.model.RoomSendMode
import com.agentflow.mobile.core.model.RoomSendResult
import com.agentflow.mobile.core.model.RoomSummary
import com.agentflow.mobile.core.model.WorkflowRunSummary
import com.agentflow.mobile.core.model.formatRoomDurationBadgeKo
import com.agentflow.mobile.domain.mvi.RoomMemberEdit
import com.agentflow.mobile.domain.mvi.editSource
import com.agentflow.mobile.domain.mvi.RoomThreadReducer
import com.agentflow.mobile.domain.repository.BotBrowserRepository
import com.agentflow.mobile.domain.repository.BotChatRepository
import com.agentflow.mobile.domain.repository.BotOperationsRepository
import com.agentflow.mobile.domain.repository.BotStreamRepository
import com.agentflow.mobile.domain.repository.DeskRealtimeRepository
import com.agentflow.mobile.domain.repository.GenUiRepository
import com.agentflow.mobile.domain.repository.HeldExecutionState
import com.agentflow.mobile.domain.repository.RoomDetailObserver
import com.agentflow.mobile.domain.repository.RoomRepository
import com.agentflow.mobile.domain.repository.RoomDeliveryContext
import com.agentflow.mobile.domain.repository.RoomSubmission
import com.agentflow.mobile.domain.repository.RoomThreadSnapshot
import com.agentflow.mobile.domain.repository.PendingRoomDelivery
import com.agentflow.mobile.domain.usecase.ObserveBotLiveRunUseCase
import com.agentflow.mobile.ui.screens.formatTokenBudgetLabel
import com.agentflow.mobile.viewmodel.BotLiveViewModel
import com.agentflow.mobile.viewmodel.RoomThreadViewModel
import java.io.IOException
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.flow.emptyFlow
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.launch
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.resetMain
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import kotlinx.coroutines.test.setMain
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test

internal interface TestRoomRepository : RoomRepository {
    override suspend fun checkHeldExecution(
        context: RoomDeliveryContext,
        id: String,
        resumeToken: String?,
    ): Result<HeldExecutionState> = error("Unexpected checkHeldExecution($id)")

    override suspend fun listRoomMessagesPage(
        roomId: String,
        beforeSeq: String?,
        limit: Int,
    ): Result<RoomMessagesPage> = Result.failure(UnsupportedOperationException("Unexpected listRoomMessagesPage"))

    override suspend fun openThread(roomId: String) = getRoom(roomId).map {
        RoomThreadSnapshot(it, RoomDeliveryContext(roomId, "scope", roomId), null)
    }
    override fun isCurrentDelivery(context: RoomDeliveryContext) = context.slot == context.roomId
    override suspend fun retry(context: RoomDeliveryContext, pending: PendingRoomDelivery): Result<RoomSendResult> =
        error("Unexpected retry")
    override suspend fun discard(context: RoomDeliveryContext, pending: PendingRoomDelivery): Result<Unit> =
        error("Unexpected discard")

    override suspend fun stopRoom(
        roomId: String,
        reason: String?,
        botId: String?,
    ): Result<RoomSummary> = if (!botId.isNullOrBlank()) {
        error("Unexpected stopRoom(botId=$botId)")
    } else {
        stopRoom(roomId, reason)
    }

    override suspend fun commitRoomCard(
        roomId: String,
        cardId: String,
        actionKind: RoomCardActionKind,
        optionId: String?,
        params: Map<String, String>?,
    ): Result<RoomCardCommitResult> = error("Unexpected commitRoomCard($cardId)")
}

@OptIn(ExperimentalCoroutinesApi::class)
class RoomOwnerCardsViewModelAndReducerTest {

    private val mainDispatcher = StandardTestDispatcher()

    @Before
    fun setUp() {
        Dispatchers.setMain(mainDispatcher)
    }

    @After
    fun tearDown() {
        Dispatchers.resetMain()
    }

    @Test
    fun heldExecutionRequiresAnExplicitResumeAndIgnoresDuplicateTaps() = runTest(mainDispatcher) {
        val calls = mutableListOf<String?>()
        var roomReads = 0
        val room = RoomSummary(
            roomId = "r", name = "방", mode = "coordinator", memberCount = 2, turnSeq = 1, maxHops = 6,
            chainStatus = "idle", state = "IDLE",
            messages = listOf(RoomMessage("m", "r", senderRole = "user", heldClientMessageId = "c")),
        )
        val repo = object : TestRoomRepository {
            override suspend fun getRoom(roomId: String): Result<RoomSummary> {
                roomReads++
                return Result.success(room)
            }
            override suspend fun checkHeldExecution(
                context: RoomDeliveryContext,
                id: String,
                resumeToken: String?,
            ): Result<HeldExecutionState> {
                assertEquals("c", id)
                calls.add(resumeToken)
                return Result.success(if (resumeToken == null) HeldExecutionState.Resumable("ticket") else HeldExecutionState.Accepted)
            }
            override suspend fun listRooms() = Result.success(listOf(room))
            override suspend fun createRoom(name: String, botIds: List<String>, mode: String, maxHops: Int?, coordinatorBotId: String?, starterPrompt: String?) = error("createRoom")
            override suspend fun updateRoom(roomId: String, name: String?, botIds: List<String>?, mode: String?, maxHops: Int?, coordinatorBotId: String?, turnSeq: Int) = error("updateRoom")
            override suspend fun submit(context: RoomDeliveryContext, submission: RoomSubmission) = error("submit")
            override suspend fun stopRoom(roomId: String, reason: String?) = error("stopRoom")
            override fun observeRealtimeEvents(): Flow<DeskRealtimeEvent> = emptyFlow()
        }
        val vm = RoomThreadViewModel(repo)
        vm.openRoom("r")
        runCurrent()
        val context = requireNotNull(vm.state.value.delivery)
        vm.checkExecution(context, "c", true)
        vm.checkExecution(context, "other", false)
        runCurrent()
        assertTrue(calls.isEmpty())
        repeat(2) { vm.checkExecution(context, "c", false) }
        runCurrent()
        assertEquals(listOf<String?>(null), calls)
        val readsBeforeResume = roomReads
        repeat(2) { vm.checkExecution(context, "c", true) }
        runCurrent()
        vm.checkExecution(context, "c", true)
        vm.checkExecution(context, "c", false)
        runCurrent()
        assertEquals(listOf(null, "ticket"), calls)
        assertEquals(readsBeforeResume + 1, roomReads)
        assertEquals(HeldExecutionState.Accepted, vm.state.value.heldExecutions["c"])
        vm.resetConnection()
        assertTrue(vm.state.value.heldExecutions.isEmpty())
    }

    @Test
    fun retryDeliverySeparatesStatusCheckFromConfirmedResumeAndClearsTokenOnFailure() = runTest(mainDispatcher) {
        val room = RoomSummary(
            roomId = "r-pending",
            name = "Team",
            mode = "coordinator",
            memberCount = 2,
            turnSeq = 1,
            maxHops = 6,
            chainStatus = "idle",
            state = "IDLE",
        )
        val pending = com.agentflow.mobile.domain.repository.PendingRoomDelivery("cid-1")
        var storedPending: com.agentflow.mobile.domain.repository.PendingRoomDelivery? = pending
        var retryCalls = 0
        var resumeCalls = 0
        var failResume = true
        val repo = object : TestRoomRepository {
            override suspend fun getRoom(roomId: String): Result<RoomSummary> = Result.success(room)
            override suspend fun openThread(roomId: String): Result<com.agentflow.mobile.domain.repository.RoomThreadSnapshot> =
                Result.success(
                    com.agentflow.mobile.domain.repository.RoomThreadSnapshot(
                        room = room,
                        context = RoomDeliveryContext("r-pending", "a".repeat(64), "r-pending"),
                        pending = storedPending,
                    ),
                )

            override suspend fun retry(
                context: RoomDeliveryContext,
                pending: com.agentflow.mobile.domain.repository.PendingRoomDelivery,
            ): Result<RoomSendResult> {
                retryCalls += 1
                return Result.failure(
                    com.agentflow.mobile.domain.repository.RoomDeliveryDeferred(
                        pending = pending,
                        cause = IllegalStateException("resumable"),
                        resumableToken = "tok-1",
                        message = "resumable",
                    ),
                )
            }

            override suspend fun resumePendingDelivery(
                context: RoomDeliveryContext,
                pending: com.agentflow.mobile.domain.repository.PendingRoomDelivery,
                resumeToken: String,
            ): Result<RoomSendResult> {
                resumeCalls += 1
                assertEquals("tok-1", resumeToken)
                return if (failResume) {
                    Result.failure(
                        com.agentflow.mobile.domain.repository.RoomDeliveryDeferred(
                            pending = pending,
                            cause = IllegalStateException("stale"),
                            message = "stale",
                        ),
                    )
                } else {
                    storedPending = null
                    Result.success(RoomSendResult(room = room))
                }
            }

            override suspend fun listRooms() = Result.success(listOf(room))
            override suspend fun createRoom(name: String, botIds: List<String>, mode: String, maxHops: Int?, coordinatorBotId: String?, starterPrompt: String?) = error("createRoom")
            override suspend fun updateRoom(roomId: String, name: String?, botIds: List<String>?, mode: String?, maxHops: Int?, coordinatorBotId: String?, turnSeq: Int) = error("updateRoom")
            override suspend fun submit(context: RoomDeliveryContext, submission: RoomSubmission) = error("submit")
            override suspend fun stopRoom(roomId: String, reason: String?) = error("stopRoom")
            override fun observeRealtimeEvents(): Flow<DeskRealtimeEvent> = emptyFlow()
        }
        val vm = RoomThreadViewModel(repo)
        vm.openRoom("r-pending")
        runCurrent()

        vm.retryDelivery(pending)
        runCurrent()
        assertEquals(1, retryCalls)
        assertEquals(0, resumeCalls)
        assertTrue(vm.state.value.heldExecutions["cid-1"] is HeldExecutionState.Resumable)

        vm.resumeDelivery(pending, "tok-1")
        runCurrent()
        assertEquals(1, retryCalls)
        assertEquals(1, resumeCalls)
        assertEquals(null, vm.state.value.heldExecutions["cid-1"])

        failResume = false
        vm.retryDelivery(pending)
        runCurrent()
        assertEquals(2, retryCalls)
        assertEquals(1, resumeCalls)
        vm.resumeDelivery(pending, "tok-1")
        runCurrent()
        assertEquals(2, resumeCalls)
        assertEquals(null, vm.state.value.pending)
    }

    @Test
    fun retryDeliveryNeverResumesWithoutExplicitMatchingToken() = runTest(mainDispatcher) {
        val room = RoomSummary(
            roomId = "r-race",
            name = "Race Guard",
            mode = "coordinator",
            memberCount = 2,
            turnSeq = 1,
            maxHops = 6,
            chainStatus = "idle",
            state = "IDLE",
        )
        val pending = com.agentflow.mobile.domain.repository.PendingRoomDelivery("cid-race")
        var retryCalls = 0
        var resumeCalls = 0
        val repo = object : TestRoomRepository {
            override suspend fun getRoom(roomId: String): Result<RoomSummary> = Result.success(room)
            override suspend fun openThread(roomId: String): Result<com.agentflow.mobile.domain.repository.RoomThreadSnapshot> =
                Result.success(
                    com.agentflow.mobile.domain.repository.RoomThreadSnapshot(
                        room = room,
                        context = RoomDeliveryContext("r-race", "b".repeat(64), "r-race"),
                        pending = pending,
                    ),
                )

            override suspend fun retry(
                context: RoomDeliveryContext,
                pending: com.agentflow.mobile.domain.repository.PendingRoomDelivery,
            ): Result<RoomSendResult> {
                retryCalls += 1
                return Result.failure(
                    com.agentflow.mobile.domain.repository.RoomDeliveryDeferred(
                        pending = pending,
                        cause = IllegalStateException("resumable"),
                        resumableToken = "tok-race",
                        message = "resumable",
                    ),
                )
            }

            override suspend fun resumePendingDelivery(
                context: RoomDeliveryContext,
                pending: com.agentflow.mobile.domain.repository.PendingRoomDelivery,
                resumeToken: String,
            ): Result<RoomSendResult> {
                resumeCalls += 1
                assertEquals("tok-race", resumeToken)
                return Result.failure(
                    com.agentflow.mobile.domain.repository.RoomDeliveryDeferred(
                        pending = pending,
                        cause = IllegalStateException("expired"),
                        message = "expired",
                    ),
                )
            }

            override suspend fun listRooms() = Result.success(listOf(room))
            override suspend fun createRoom(name: String, botIds: List<String>, mode: String, maxHops: Int?, coordinatorBotId: String?, starterPrompt: String?) = error("createRoom")
            override suspend fun updateRoom(roomId: String, name: String?, botIds: List<String>?, mode: String?, maxHops: Int?, coordinatorBotId: String?, turnSeq: Int) = error("updateRoom")
            override suspend fun submit(context: RoomDeliveryContext, submission: RoomSubmission) = error("submit")
            override suspend fun stopRoom(roomId: String, reason: String?) = error("stopRoom")
            override fun observeRealtimeEvents(): Flow<DeskRealtimeEvent> = emptyFlow()
        }
        val vm = RoomThreadViewModel(repo)
        vm.openRoom("r-race")
        runCurrent()

        vm.retryDelivery(pending)
        runCurrent()
        assertEquals(1, retryCalls)
        assertEquals(0, resumeCalls)
        assertEquals(
            "tok-race",
            (vm.state.value.heldExecutions["cid-race"] as? HeldExecutionState.Resumable)?.token,
        )

        vm.retryDelivery(pending)
        runCurrent()
        assertEquals(2, retryCalls)
        assertEquals(0, resumeCalls)

        vm.resumeDelivery(pending, "tok-mismatch")
        runCurrent()
        assertEquals(2, retryCalls)
        assertEquals(0, resumeCalls)

        vm.resumeDelivery(pending, "tok-race")
        runCurrent()
        assertEquals(2, retryCalls)
        assertEquals(1, resumeCalls)
        assertEquals(null, vm.state.value.heldExecutions["cid-race"])

        vm.resumeDelivery(pending, "tok-race")
        runCurrent()
        assertEquals(2, retryCalls)
        assertEquals(1, resumeCalls)
    }

    @Test
    fun viewModelWiresSendModeResumePerBotStopAndPreventsDoubleCommit() = runTest(mainDispatcher) {
        val commitGate = CompletableDeferred<RoomCardCommitResult>()
        var lastSendMode: RoomSendMode? = null
        var lastResume: Boolean? = null
        var lastStoppedBotId: String? = null
        var commitCount = 0
        var getRoomCount = 0

        val pendingCard = RoomOwnerCard(
            cardId = "card-pending",
            kind = RoomOwnerCardKind.ACTION_PROPOSAL,
            roomId = "room-1",
            chainId = "chain-1",
            reason = "리서치 완료",
            status = RoomOwnerCardStatus.PENDING,
            expiresAtEpochMs = 2_000_000_000_000L,
        )
        val expiredCard = pendingCard.copy(
            cardId = "card-expired",
            expiresAtEpochMs = 1_000L,
        )
        val settledCard = pendingCard.copy(
            cardId = "card-done",
            status = RoomOwnerCardStatus.COMMITTED,
        )
        val activeRoom = RoomSummary(
            roomId = "room-1",
            name = "기획 룸",
            mode = "coordinator",
            memberCount = 2,
            turnSeq = 2,
            maxHops = 6,
            chainStatus = "running",
            state = "TURN_ACTIVE",
            turnOwner = "bot-a",
            activeChainTokensUsed = 1_200L,
            activeChainTokenBudget = 50_000L,
            ownerCards = listOf(pendingCard, expiredCard, settledCard),
        )
        val settledRoom = activeRoom.copy(
            ownerCards = listOf(
                pendingCard.copy(
                    status = RoomOwnerCardStatus.COMMITTED,
                    committedAction = "save_research_artifact",
                    committedRef = "doc_1",
                ),
                expiredCard,
                settledCard,
            ),
        )

        val repo = object : TestRoomRepository {
            override suspend fun listRooms(): Result<List<RoomSummary>> = Result.success(listOf(activeRoom))
            override suspend fun getRoom(roomId: String): Result<RoomSummary> {
                getRoomCount += 1
                return Result.success(activeRoom)
            }
            override suspend fun createRoom(
                name: String,
                botIds: List<String>,
                mode: String,
                maxHops: Int?,
                coordinatorBotId: String?,
                starterPrompt: String?,
            ): Result<RoomSummary> = Result.success(activeRoom)
            override suspend fun updateRoom(
                roomId: String,
                name: String?,
                botIds: List<String>?,
                mode: String?,
                maxHops: Int?,
                coordinatorBotId: String?,
                turnSeq: Int,
            ): Result<RoomSummary> = Result.success(activeRoom)
            override suspend fun submit(context: RoomDeliveryContext, submission: RoomSubmission): Result<RoomSendResult> {
                lastSendMode = submission.sendMode
                lastResume = submission.resume
                return Result.success(RoomSendResult(room = activeRoom))
            }
            override suspend fun stopRoom(roomId: String, reason: String?): Result<RoomSummary> =
                Result.success(activeRoom)
            override suspend fun stopRoom(
                roomId: String,
                reason: String?,
                botId: String?,
            ): Result<RoomSummary> {
                lastStoppedBotId = botId
                return Result.success(activeRoom.copy(state = "HALTED", chainStatus = "halted"))
            }
            override suspend fun commitRoomCard(
                roomId: String,
                cardId: String,
                actionKind: RoomCardActionKind,
                optionId: String?,
                params: Map<String, String>?,
            ): Result<RoomCardCommitResult> {
                commitCount += 1
                if (cardId == "card-remote-settled") {
                    return Result.failure(
                        RoomCardRemoteSettledException(
                            cardId = cardId,
                            settledStatus = RoomOwnerCardStatus.COMMITTED,
                            message = "이미 처리된 카드입니다.",
                        ),
                    )
                }
                return Result.success(commitGate.await())
            }
            override fun observeRealtimeEvents(): Flow<DeskRealtimeEvent> = emptyFlow()
        }

        val vm = RoomThreadViewModel(repo)
        vm.openRoom("room-1", activeRoom)
        runCurrent()

        vm.selectSendMode(RoomSendMode.STOP_AND_SEND)
        vm.editInput("새 방향으로 바꿔 주세요")
        vm.sendMessage()
        runCurrent()
        assertEquals(RoomSendMode.STOP_AND_SEND, lastSendMode)
        assertEquals(false, lastResume)

        vm.stopRoom(botId = "bot-a")
        runCurrent()
        assertEquals("bot-a", lastStoppedBotId)

        vm.resumeRoom()
        runCurrent()
        assertEquals(true, lastResume)

        val nowMs = 1_796_214_000_000L
        assertFalse(RoomThreadReducer.canCommitCard(vm.state.value, expiredCard, nowMs))
        assertFalse(RoomThreadReducer.canCommitCard(vm.state.value, settledCard, nowMs))
        assertTrue(RoomThreadReducer.canCommitCard(vm.state.value, pendingCard, nowMs))

        var receivedHandoffBotId: String? = null
        val handoffJob = launch {
            receivedHandoffBotId = vm.botHandoffs.first().botId
        }
        vm.commitOwnerCard(pendingCard, RoomCardActionKind.CONTINUE_WITH_BOT, "opt-1", null, nowMs)
        vm.commitOwnerCard(pendingCard, RoomCardActionKind.CONTINUE_WITH_BOT, "opt-1", null, nowMs)
        runCurrent()
        assertEquals(1, commitCount)
        assertTrue("card-pending" in vm.state.value.committingCardIds)

        commitGate.complete(
            RoomCardCommitResult(
                room = settledRoom,
                execution = RoomCardCommitExecution(
                    actionKind = RoomCardActionKind.CONTINUE_WITH_BOT,
                    targetSurface = "bot_chat",
                    prefill = RoomCardCommitPrefill(botId = "bot-b", prompt = "이어서 작업"),
                    committedRef = "bot:bot-b",
                ),
            ),
        )
        runCurrent()
        handoffJob.cancel()
        assertFalse("card-pending" in vm.state.value.committingCardIds)
        assertEquals("bot-b", receivedHandoffBotId)
        assertEquals(RoomOwnerCardStatus.COMMITTED, vm.state.value.room?.ownerCards?.first()?.status)
        assertEquals("토큰 1,200 / 50,000", formatTokenBudgetLabel(1_200L, 50_000L))

        val remoteSettledCard = pendingCard.copy(cardId = "card-remote-settled")
        val roomWithRemoteCard = activeRoom.copy(ownerCards = listOf(remoteSettledCard))
        val remoteRefreshGate = CompletableDeferred<RoomSummary>()
        var remoteResumeCalls = 0
        val remoteRepo = object : RoomRepository by repo {
            override suspend fun getRoom(roomId: String): Result<RoomSummary> =
                Result.success(remoteRefreshGate.await())
            override suspend fun openThread(roomId: String) = getRoom(roomId).map {
                RoomThreadSnapshot(it, RoomDeliveryContext(roomId, "scope", roomId), null)
            }
            override suspend fun submit(context: RoomDeliveryContext, submission: RoomSubmission): Result<RoomSendResult> {
                if (submission.resume) remoteResumeCalls += 1
                return Result.success(RoomSendResult(room = roomWithRemoteCard))
            }
        }
        val remoteVm = RoomThreadViewModel(remoteRepo)
        remoteVm.openRoom("room-1", roomWithRemoteCard)
        remoteVm.commitOwnerCard(remoteSettledCard, RoomCardActionKind.DISMISS, null, null, nowMs)
        runCurrent()
        assertFalse("card-remote-settled" in remoteVm.state.value.committingCardIds)
        assertEquals(
            RoomOwnerCardStatus.COMMITTED,
            remoteVm.state.value.room?.ownerCards?.first { it.cardId == "card-remote-settled" }?.status,
        )
        remoteRefreshGate.complete(
            roomWithRemoteCard.copy(
                state = "ESTOPPED",
                chainStatus = "halted",
                ownerCards = listOf(remoteSettledCard.copy(status = RoomOwnerCardStatus.COMMITTED)),
            ),
        )
        runCurrent()
        assertFalse(remoteVm.state.value.room!!.canResume)
        remoteVm.resumeRoom()
        runCurrent()
        assertEquals(0, remoteResumeCalls)
    }

    @Test
    fun botLiveViewModelConsumesStagedHandoffDraftOnceAcrossBotSwitchSendAndReentry() = runTest(mainDispatcher) {
        val botA = BotSummary(
            botId = "bot-a",
            slug = "bot-a",
            displayName = "봇 A",
            role = "worker",
            cardState = CardState.IDLE,
            characterState = BotCharacterState.IDLE,
            hueSlot = AgentHueSlot.SLOT_1,
            policyEpoch = 1,
        )
        val botB = botA.copy(botId = "bot-b", slug = "bot-b", displayName = "봇 B")
        val sentPrompts = mutableListOf<String>()
        val botLiveVm = BotLiveViewModel(
            observeBotLiveRun = ObserveBotLiveRunUseCase(object : BotStreamRepository {
                override fun observeBotStream(botId: String, runId: String?): Flow<AgUiStreamSignal> = emptyFlow()
            }),
            genUi = object : GenUiRepository {
                override suspend fun submit(botId: String, blockId: String, values: Map<String, String>) =
                    Result.failure<GenUiSubmission>(UnsupportedOperationException())
            },
            botChat = object : TestBotChatRepository {
                override suspend fun loadMessages(botId: String, conversationId: String?) =
                    Result.success(BotChatThread())
                override suspend fun sendMessage(
                    botId: String,
                    prompt: String,
                    conversationId: String?,
                    selection: ChatModelOption?,
                ): Result<BotChatSendResult> {
                    sentPrompts += prompt
                    return Result.success(
                        BotChatSendResult(
                            conversationId = conversationId ?: "conv-1",
                            linkedRunId = "run-after-send",
                        ),
                    )
                }
            },
            botBrowser = object : BotBrowserRepository {
                override suspend fun loadScreenshot(botId: String, artifactId: String) =
                    Result.failure<ByteArray>(UnsupportedOperationException())
                override suspend fun resolveWall(botId: String, action: String, runId: String?) =
                    Result.success(Unit)
            },
            botOperations = object : TestBotOperationsRepository {
                override suspend fun loadBotDetail(botId: String) =
                    Result.failure<BotDetailSummary>(UnsupportedOperationException())
                override suspend fun toggleBotPaused(botId: String, paused: Boolean) =
                    Result.failure<BotSummary>(UnsupportedOperationException())
                override suspend fun toggleRoutinePaused(botId: String, routineId: String, paused: Boolean) =
                    Result.failure<BotRoutineSummary>(UnsupportedOperationException())
                override suspend fun completeWorkflowHandoff(
                    runId: String,
                    handoffId: String,
                    approved: Boolean,
                    reason: String?,
                ) = Result.failure<WorkflowRunSummary>(UnsupportedOperationException())
                override suspend fun loadTemplates() =
                    Result.failure<Pair<List<BotTemplateCategory>, List<BotTemplateSummary>>>(UnsupportedOperationException())
                override suspend fun loadConnectors() =
                    Result.failure<List<ConnectorHealthSummary>>(UnsupportedOperationException())
            },
            deskRealtime = object : DeskRealtimeRepository {
                override fun observeEvents(): Flow<DeskRealtimeEvent> = emptyFlow()
            },
        )
        botLiveVm.attach(botA)
        botLiveVm.editChatInput("이전 봇 입력")
        runCurrent()

        botLiveVm.stageHandoffDraft(botB.botId, "  그룹 토론 결과 이어가기  ")
        botLiveVm.attach(botB)
        runCurrent()
        assertEquals("그룹 토론 결과 이어가기", botLiveVm.composerState.value.input)
        assertNull(botLiveVm.consumeStagedHandoffDraft(botB.botId))

        botLiveVm.sendChatMessage(botB.botId)
        runCurrent()
        assertEquals(listOf("그룹 토론 결과 이어가기"), sentPrompts)
        assertEquals("", botLiveVm.composerState.value.input)

        val botBRunning = botB.copy(activeRunId = "run-after-send")
        botLiveVm.attach(botBRunning)
        runCurrent()
        assertEquals("", botLiveVm.composerState.value.input)

        botLiveVm.attach(botA)
        runCurrent()
        botLiveVm.attach(botBRunning)
        runCurrent()
        assertEquals("", botLiveVm.composerState.value.input)

        botLiveVm.editChatInput("직접 입력 중인 메모")
        botLiveVm.stageHandoffDraft(botB.botId, "덮어쓰면 안 되는 프롬프트")
        botLiveVm.attach(botBRunning.copy(activeRunId = "run-2"))
        runCurrent()
        assertEquals("직접 입력 중인 메모", botLiveVm.composerState.value.input)
        assertNull(botLiveVm.consumeStagedHandoffDraft(botB.botId))
    }

    @Test
    fun roomThreadViewModelManagesReplyTargetTransitionsAndAfDelegatedCardCommit() = runTest(mainDispatcher) {
        val sentReplyTargets = mutableListOf<RoomReplyTarget?>()
        val room1 = RoomSummary(
            roomId = "room-1",
            name = "기획 회의실",
            mode = "coordinator",
            memberCount = 2,
            turnSeq = 1,
            maxHops = 6,
            chainStatus = "idle",
            state = "IDLE",
            members = listOf("bot-a", "bot-b"),
            workspacePath = "/tmp/rooms/room-1",
            workspaceLabel = "agentflow-room-1",
        )
        val room2 = room1.copy(
            roomId = "room-2",
            name = "리뷰 회의실",
            members = listOf("bot-c", "bot-d"),
        )
        val pendingCodingCard = RoomOwnerCard(
            cardId = "card-af-1",
            kind = RoomOwnerCardKind.ACTION_PROPOSAL,
            roomId = "room-1",
            chainId = "chain-1",
            reason = "코딩 착수",
            status = RoomOwnerCardStatus.PENDING,
            expiresAtEpochMs = 2_000_000_000_000L,
        )
        val pendingPrefillCard = pendingCodingCard.copy(cardId = "card-prefill-1")

        val repo = object : TestRoomRepository {
            override suspend fun listRooms(): Result<List<RoomSummary>> = Result.success(listOf(room1, room2))
            override suspend fun getRoom(roomId: String): Result<RoomSummary> =
                Result.success(if (roomId == "room-2") room2 else room1)
            override suspend fun createRoom(
                name: String,
                botIds: List<String>,
                mode: String,
                maxHops: Int?,
                coordinatorBotId: String?,
                starterPrompt: String?,
            ): Result<RoomSummary> = Result.success(room1)
            override suspend fun updateRoom(
                roomId: String,
                name: String?,
                botIds: List<String>?,
                mode: String?,
                maxHops: Int?,
                coordinatorBotId: String?,
                turnSeq: Int,
            ): Result<RoomSummary> = Result.success(room1)
            override suspend fun submit(context: RoomDeliveryContext, submission: RoomSubmission): Result<RoomSendResult> {
                sentReplyTargets += submission.replyTarget
                return Result.success(RoomSendResult(room = room1))
            }
            override suspend fun stopRoom(roomId: String, reason: String?): Result<RoomSummary> =
                Result.success(room1)
            override suspend fun commitRoomCard(
                roomId: String,
                cardId: String,
                actionKind: RoomCardActionKind,
                optionId: String?,
                params: Map<String, String>?,
            ): Result<RoomCardCommitResult> {
                return if (cardId == "card-af-1") {
                    Result.success(
                        RoomCardCommitResult(
                            room = room1,
                            delegated = true,
                            afRunId = "af-run-901",
                            execution = RoomCardCommitExecution(
                                actionKind = RoomCardActionKind.START_CODING_NEW_BRANCH,
                                requiresHumanConfirmation = true,
                                delegated = true,
                                afRunId = "af-run-901",
                            ),
                        ),
                    )
                } else {
                    Result.success(
                        RoomCardCommitResult(
                            room = room1,
                            execution = RoomCardCommitExecution(
                                actionKind = RoomCardActionKind.START_CODING_NEW_BRANCH,
                                requiresHumanConfirmation = true,
                                prefill = RoomCardCommitPrefill(
                                    projectName = "agentflow-desk",
                                    branchName = "feat/p2",
                                    task = "구현 시작",
                                ),
                            ),
                        ),
                    )
                }
            }
            override fun observeRealtimeEvents(): Flow<DeskRealtimeEvent> = emptyFlow()
        }

        val vm = RoomThreadViewModel(repo)
        vm.openRoom("room-1", room1)
        runCurrent()

        assertEquals(RoomReplyTarget.Auto, vm.state.value.replyTarget)
        assertEquals("답장: 자동", vm.state.value.replyTarget.chipLabelKo)

        vm.replyToBot("bot-a", "긴 한글 이름을 가진 아키텍처 설계 봇")
        assertEquals(
            RoomReplyTarget.Bot(botId = "bot-a", botName = "긴 한글 이름을 가진 아키텍처 설계 봇"),
            vm.state.value.replyTarget,
        )
        assertEquals("답장: 긴 한글 이름을 가진 아키텍처 설계 봇", vm.state.value.replyTarget.chipLabelKo)
        vm.editInput("설계 검토해 주세요")
        vm.sendMessage()
        runCurrent()

        vm.selectReplyTarget(RoomReplyTarget.All)
        assertEquals("답장: 모든 봇", vm.state.value.replyTarget.chipLabelKo)
        vm.editInput("전체 의견 부탁")
        vm.sendMessage()
        runCurrent()

        vm.selectReplyTarget(RoomReplyTarget.Auto)
        vm.editInput("자동 분배")
        vm.sendMessage()
        runCurrent()

        assertEquals(
            listOf(
                RoomReplyTarget.Bot(botId = "bot-a", botName = "긴 한글 이름을 가진 아키텍처 설계 봇"),
                RoomReplyTarget.All,
                RoomReplyTarget.Auto,
            ),
            sentReplyTargets,
        )

        vm.replyToBot("bot-a", "설계 봇")
        val prunedRoom = room1.copy(members = listOf("bot-b", "bot-c"))
        val reconciled = RoomThreadReducer.loaded(vm.state.value, prunedRoom)
        assertEquals(RoomReplyTarget.Auto, reconciled.replyTarget)

        vm.openRoom("room-2", room2)
        runCurrent()
        assertEquals(RoomReplyTarget.Auto, vm.state.value.replyTarget)

        vm.openRoom("room-1", room1)
        runCurrent()
        val receivedMessages = mutableListOf<String>()
        val msgJob = launch {
            vm.messages.collect { receivedMessages += it }
        }
        val nowMs = 1_796_214_000_000L
        vm.commitOwnerCard(pendingCodingCard, RoomCardActionKind.START_CODING_NEW_BRANCH, "opt-af", null, nowMs)
        runCurrent()
        assertTrue(receivedMessages.last().contains("af-run-901"))
        assertNull(vm.state.value.pendingCommitHandoff)

        vm.commitOwnerCard(pendingPrefillCard, RoomCardActionKind.START_CODING_NEW_BRANCH, "opt-pre", null, nowMs)
        runCurrent()
        assertEquals("feat/p2", vm.state.value.pendingCommitHandoff?.prefill?.branchName)
        assertTrue(receivedMessages.last().contains("초안"))
        msgJob.cancel()

        assertEquals("3s 작업 완료", formatRoomDurationBadgeKo(3200L))
        assertEquals("1s 작업 완료", formatRoomDurationBadgeKo(450L))
        assertEquals("0s 작업 완료", formatRoomDurationBadgeKo(0L))
        assertNull(formatRoomDurationBadgeKo(null))
        assertNull(formatRoomDurationBadgeKo(-1L))
    }

    @Test
    fun roomThreadViewModelPagesLatestMessagesAndPrependsOlderPageWithoutDuplicates() = runTest(mainDispatcher) {
        val pageRequests = mutableListOf<Pair<String?, Int>>()
        val msg38 = RoomMessage(messageId = "m-38", roomId = "room-big", senderRole = "user", content = "38", turnSeq = 18, seqOrder = 38, createdAtEpochMs = 1_038L)
        val msg39 = RoomMessage(messageId = "m-39", roomId = "room-big", senderRole = "user", content = "39", turnSeq = 19, seqOrder = 39, createdAtEpochMs = 1_039L)
        val msg40 = RoomMessage(messageId = "m-40", roomId = "room-big", senderRole = "assistant", senderBotId = "bot-a", content = "40", turnSeq = 19, seqOrder = 40, createdAtEpochMs = 1_040L)
        val msg41 = RoomMessage(messageId = "m-41", roomId = "room-big", senderRole = "user", content = "41", turnSeq = 20, seqOrder = 41, createdAtEpochMs = 1_041L)
        val msg42 = RoomMessage(messageId = "m-42", roomId = "room-big", senderRole = "assistant", senderBotId = "bot-b", content = "42", turnSeq = 20, seqOrder = 42, createdAtEpochMs = 1_042L)
        val roomBig = RoomSummary(
            roomId = "room-big",
            name = "대형 회의실",
            mode = "coordinator",
            memberCount = 2,
            turnSeq = 20,
            maxHops = 6,
            chainStatus = "idle",
            state = "IDLE",
            members = listOf("bot-a", "bot-b"),
            messages = listOf(msg38, msg39, msg40, msg41, msg42),
        )

        var olderReachable = false
        val repo = object : TestRoomRepository {
            override suspend fun listRooms(): Result<List<RoomSummary>> = Result.success(listOf(roomBig))
            override suspend fun getRoom(roomId: String): Result<RoomSummary> = Result.success(roomBig)
            override suspend fun listRoomMessagesPage(
                roomId: String,
                beforeSeq: String?,
                limit: Int,
            ): Result<RoomMessagesPage> {
                if (beforeSeq != null && !olderReachable) return Result.failure(java.io.IOException("timeout"))
                pageRequests += beforeSeq to limit
                return if (beforeSeq == null) {
                    Result.success(
                        RoomMessagesPage(
                            roomId = roomId,
                            messages = listOf(msg41, msg42),
                            hasMore = true,
                            nextBeforeSeq = "41",
                            totalCount = 5,
                        ),
                    )
                } else {
                    Result.success(
                        RoomMessagesPage(
                            roomId = roomId,
                            messages = listOf(msg39, msg40, msg41),
                            hasMore = false,
                            nextBeforeSeq = null,
                            totalCount = 5,
                        ),
                    )
                }
            }
            override suspend fun createRoom(
                name: String,
                botIds: List<String>,
                mode: String,
                maxHops: Int?,
                coordinatorBotId: String?,
                starterPrompt: String?,
            ): Result<RoomSummary> = Result.success(roomBig)
            override suspend fun updateRoom(
                roomId: String,
                name: String?,
                botIds: List<String>?,
                mode: String?,
                maxHops: Int?,
                coordinatorBotId: String?,
                turnSeq: Int,
            ): Result<RoomSummary> = Result.success(roomBig)
            override suspend fun submit(context: RoomDeliveryContext, submission: RoomSubmission) =
                Result.success(RoomSendResult(room = roomBig))
            override suspend fun stopRoom(roomId: String, reason: String?): Result<RoomSummary> =
                Result.success(roomBig)
            override fun observeRealtimeEvents(): Flow<DeskRealtimeEvent> = emptyFlow()
        }

        val vm = RoomThreadViewModel(repo)
        vm.openRoom("room-big", roomBig)
        runCurrent()

        assertEquals(listOf("m-41", "m-42"), vm.state.value.room?.messages?.map { it.messageId })
        assertTrue(vm.state.value.hasMoreMessages)
        assertEquals("41", vm.state.value.nextBeforeSeq)
        assertFalse(vm.state.value.isLoadingOlderMessages)

        vm.loadOlderMessages()
        runCurrent()
        assertTrue(vm.state.value.olderMessagesLoadFailed)
        assertNull(vm.state.value.errorMessage)
        assertTrue(vm.state.value.hasMoreMessages)

        olderReachable = true
        vm.loadOlderMessages()
        runCurrent()
        assertFalse(vm.state.value.olderMessagesLoadFailed)

        assertEquals(listOf("m-39", "m-40", "m-41", "m-42"), vm.state.value.room?.messages?.map { it.messageId })
        assertFalse(vm.state.value.hasMoreMessages)
        assertNull(vm.state.value.nextBeforeSeq)
        assertFalse(vm.state.value.isLoadingOlderMessages)

        vm.loadOlderMessages()
        runCurrent()
        assertEquals(
            listOf(
                null to RoomRepository.DEFAULT_ROOM_MESSAGES_PAGE_SIZE,
                "41" to RoomRepository.DEFAULT_ROOM_MESSAGES_PAGE_SIZE,
            ),
            pageRequests,
        )
    }

    @Test
    fun roomThreadViewModelPreservesDraftAndReplyTargetPerRoomAcrossSwitchesAndClearsOnSend() = runTest(mainDispatcher) {
        var failNextSend = false
        val room1 = RoomSummary(
            roomId = "room-1",
            name = "기획실",
            mode = "coordinator",
            memberCount = 2,
            turnSeq = 1,
            maxHops = 6,
            chainStatus = "idle",
            state = "IDLE",
            members = listOf("bot-a", "bot-b"),
        )
        val room2 = room1.copy(
            roomId = "room-2",
            name = "디자인실",
            members = listOf("bot-c", "bot-d"),
        )

        val repo = object : TestRoomRepository {
            override suspend fun listRooms(): Result<List<RoomSummary>> = Result.success(listOf(room1, room2))
            override suspend fun getRoom(roomId: String): Result<RoomSummary> =
                Result.success(if (roomId == "room-2") room2 else room1)
            override suspend fun createRoom(
                name: String,
                botIds: List<String>,
                mode: String,
                maxHops: Int?,
                coordinatorBotId: String?,
                starterPrompt: String?,
            ): Result<RoomSummary> = Result.success(room1)
            override suspend fun updateRoom(
                roomId: String,
                name: String?,
                botIds: List<String>?,
                mode: String?,
                maxHops: Int?,
                coordinatorBotId: String?,
                turnSeq: Int,
            ): Result<RoomSummary> = Result.success(room1)
            override suspend fun submit(context: RoomDeliveryContext, submission: RoomSubmission): Result<RoomSendResult> {
                val roomId = context.roomId
                if (failNextSend) {
                    failNextSend = false
                    return Result.failure(IllegalStateException("전송 실패"))
                }
                return Result.success(RoomSendResult(room = if (roomId == "room-2") room2 else room1))
            }
            override suspend fun stopRoom(roomId: String, reason: String?): Result<RoomSummary> =
                Result.success(room1)
            override fun observeRealtimeEvents(): Flow<DeskRealtimeEvent> = emptyFlow()
        }

        val vm = RoomThreadViewModel(repo)
        vm.openRoom("room-1", room1)
        runCurrent()

        vm.editInput("기획실 작성 중인 초안")
        vm.replyToBot("bot-a", "설계 봇")

        vm.openRoom("room-2", room2)
        runCurrent()
        assertEquals("", vm.state.value.composerInput)
        assertEquals(RoomReplyTarget.Auto, vm.state.value.replyTarget)

        vm.editInput("디자인실 작성 중인 초안")
        vm.selectReplyTarget(RoomReplyTarget.All)

        vm.openRoom("room-1", room1)
        runCurrent()
        assertEquals("기획실 작성 중인 초안", vm.state.value.composerInput)
        assertEquals(RoomReplyTarget.Bot("bot-a", "설계 봇"), vm.state.value.replyTarget)

        vm.openRoom("room-2", room2)
        runCurrent()
        assertEquals("디자인실 작성 중인 초안", vm.state.value.composerInput)
        assertEquals(RoomReplyTarget.All, vm.state.value.replyTarget)

        failNextSend = true
        vm.sendMessage()
        runCurrent()
        assertEquals("디자인실 작성 중인 초안", vm.state.value.composerInput)
        assertEquals(RoomReplyTarget.All, vm.state.value.replyTarget)

        vm.sendMessage()
        runCurrent()
        assertEquals("", vm.state.value.composerInput)
        assertEquals(RoomReplyTarget.Auto, vm.state.value.replyTarget)
        assertFalse("room-2" in vm.state.value.draftsByRoomId)

        vm.openRoom("room-1", room1)
        runCurrent()
        assertEquals("기획실 작성 중인 초안", vm.state.value.composerInput)
        assertEquals(RoomReplyTarget.Bot("bot-a", "설계 봇"), vm.state.value.replyTarget)

        vm.openRoom("room-2", room2)
        runCurrent()
        assertEquals("", vm.state.value.composerInput)
        assertEquals(RoomReplyTarget.Auto, vm.state.value.replyTarget)
    }

    @Test
    fun roomThreadViewModelGuardsStaleRoomMutationsPreservesAttachmentsAndInFlightFlags() = runTest(mainDispatcher) {
        val sendAGate = CompletableDeferred<RoomSendResult>()
        val commitAGate = CompletableDeferred<RoomCardCommitResult>()
        var sendACalls = 0
        var commitACalls = 0
        val attA = ChatAttachmentDraft(
            id = "att-a1",
            name = "spec-a.png",
            mimeType = "image/png",
            sizeBytes = 1024L,
            dataBase64 = "AA==",
        )
        val attB = ChatAttachmentDraft(
            id = "att-b1",
            name = "spec-b.png",
            mimeType = "image/png",
            sizeBytes = 2048L,
            dataBase64 = "BB==",
        )
        val cardA = RoomOwnerCard(
            cardId = "  card-a1  ",
            kind = RoomOwnerCardKind.ACTION_PROPOSAL,
            roomId = "room-a",
            chainId = "chain-a",
            reason = "코딩 시작",
            status = RoomOwnerCardStatus.PENDING,
            expiresAtEpochMs = 2_000_000_000_000L,
        )
        val roomA = RoomSummary(
            roomId = "room-a",
            name = "방 A",
            mode = "coordinator",
            memberCount = 2,
            turnSeq = 1,
            maxHops = 6,
            chainStatus = "halted",
            state = "HALTED",
            members = listOf("bot-a", "bot-b"),
            ownerCards = listOf(cardA),
        )
        val roomB = RoomSummary(
            roomId = "room-b",
            name = "방 B",
            mode = "coordinator",
            memberCount = 2,
            turnSeq = 1,
            maxHops = 6,
            chainStatus = "idle",
            state = "IDLE",
            members = listOf("bot-c", "bot-d"),
        )

        val repo = object : TestRoomRepository {
            override suspend fun listRooms(): Result<List<RoomSummary>> = Result.success(listOf(roomA, roomB))
            override suspend fun getRoom(roomId: String): Result<RoomSummary> =
                Result.success(if (roomId == "room-b") roomB else roomA)
            override suspend fun createRoom(
                name: String,
                botIds: List<String>,
                mode: String,
                maxHops: Int?,
                coordinatorBotId: String?,
                starterPrompt: String?,
            ): Result<RoomSummary> = Result.success(roomA)
            override suspend fun updateRoom(
                roomId: String,
                name: String?,
                botIds: List<String>?,
                mode: String?,
                maxHops: Int?,
                coordinatorBotId: String?,
                turnSeq: Int,
            ): Result<RoomSummary> = Result.success(roomA)
            override suspend fun submit(context: RoomDeliveryContext, submission: RoomSubmission): Result<RoomSendResult> {
                val roomId = context.roomId
                if (roomId == "room-a" && !submission.resume) {
                    sendACalls += 1
                    return Result.success(sendAGate.await())
                }
                return Result.success(RoomSendResult(room = if (roomId == "room-b") roomB else roomA))
            }
            override suspend fun stopRoom(roomId: String, reason: String?): Result<RoomSummary> =
                Result.success(roomA)
            override suspend fun commitRoomCard(
                roomId: String,
                cardId: String,
                actionKind: RoomCardActionKind,
                optionId: String?,
                params: Map<String, String>?,
            ): Result<RoomCardCommitResult> {
                commitACalls += 1
                return Result.success(commitAGate.await())
            }
            override fun observeRealtimeEvents(): Flow<DeskRealtimeEvent> = emptyFlow()
        }

        val vm = RoomThreadViewModel(repo)
        val handoffs = mutableListOf<String>()
        val handoffJob = launch {
            vm.botHandoffs.collect { handoffs += it.botId }
        }

        vm.openRoom("room-a", roomA)
        runCurrent()
        vm.editInput("A 메시지")
        vm.addAttachment(attA)
        vm.replyToBot("bot-a", "봇 A")
        vm.sendMessage()
        val nowMs = 1_796_214_000_000L
        vm.commitOwnerCard(cardA, RoomCardActionKind.CONTINUE_WITH_BOT, "opt-1", null, nowMs)
        runCurrent()
        assertEquals(1, sendACalls)
        assertEquals(1, commitACalls)

        vm.openRoom("room-b", roomB)
        runCurrent()
        assertFalse(vm.state.value.isSending)
        assertTrue(vm.state.value.committingCardIds.isEmpty())
        vm.editInput("B 초안")
        vm.addAttachment(attB)
        vm.selectReplyTarget(RoomReplyTarget.All)

        vm.openRoom("room-a", roomA)
        runCurrent()
        assertTrue(vm.state.value.isSending)
        assertTrue("card-a1" in vm.state.value.committingCardIds)
        vm.sendMessage()
        vm.commitOwnerCard(cardA, RoomCardActionKind.CONTINUE_WITH_BOT, "opt-1", null, nowMs)
        runCurrent()
        assertEquals(1, sendACalls)
        assertEquals(1, commitACalls)

        vm.openRoom("room-b", roomB)
        runCurrent()
        assertEquals("B 초안", vm.state.value.composerInput)
        assertEquals(listOf("att-b1"), vm.state.value.attachments.map { it.id })
        assertEquals(RoomReplyTarget.All, vm.state.value.replyTarget)

        sendAGate.complete(RoomSendResult(room = roomA))
        commitAGate.complete(
            RoomCardCommitResult(
                room = roomA,
                execution = RoomCardCommitExecution(
                    actionKind = RoomCardActionKind.CONTINUE_WITH_BOT,
                    requiresHumanConfirmation = true,
                    prefill = RoomCardCommitPrefill(botId = "bot-a", prompt = "A 이어가기"),
                ),
            ),
        )
        runCurrent()

        assertEquals("room-b", vm.state.value.roomId)
        assertEquals("room-b", vm.state.value.room?.roomId)
        assertEquals("B 초안", vm.state.value.composerInput)
        assertEquals(listOf("att-b1"), vm.state.value.attachments.map { it.id })
        assertEquals(RoomReplyTarget.All, vm.state.value.replyTarget)
        assertNull(vm.state.value.pendingCommitHandoff)
        assertTrue(handoffs.isEmpty())
        assertFalse("room-a" in vm.state.value.sendingRoomIds)
        assertFalse("room-a" in vm.state.value.committingCardIdsByRoom)
        assertFalse("room-a" in vm.state.value.draftsByRoomId)

        vm.openRoom("room-a", roomA)
        runCurrent()
        assertEquals("", vm.state.value.composerInput)
        assertTrue(vm.state.value.attachments.isEmpty())
        vm.replyToBot("bot-b", "봇 B")
        vm.resumeRoom("재개 지시")
        runCurrent()
        assertEquals(RoomReplyTarget.Bot("bot-b", "봇 B"), vm.state.value.replyTarget)
        handoffJob.cancel()
    }

    @Test
    fun roomReducerPreservesPagingWindowPreventsGapAndReconcilesPausedMember() {
        val m10 = RoomMessage(messageId = "m-10", roomId = "r1", senderRole = "user", content = "10", turnSeq = 5, seqOrder = 10)
        val m41 = RoomMessage(messageId = "m-41", roomId = "r1", senderRole = "user", content = "41", turnSeq = 20, seqOrder = 41)
        val m42 = RoomMessage(messageId = "m-42", roomId = "r1", senderRole = "assistant", senderBotId = "bot-a", content = "42", turnSeq = 20, seqOrder = 42)
        val m43 = RoomMessage(messageId = "m-43", roomId = "r1", senderRole = "user", content = "43", turnSeq = 21, seqOrder = 43)
        val m95 = RoomMessage(messageId = "m-95", roomId = "r1", senderRole = "assistant", senderBotId = "bot-a", content = "95", turnSeq = 47, seqOrder = 95)

        val baseRoom = RoomSummary(
            roomId = "r1",
            name = "페이징 룸",
            mode = "coordinator",
            memberCount = 2,
            turnSeq = 20,
            maxHops = 6,
            chainStatus = "idle",
            state = "IDLE",
            members = listOf("bot-a", "bot-b"),
            memberDetails = listOf(
                RoomMemberDetail(botId = "bot-a", displayName = "봇 A", state = "active"),
                RoomMemberDetail(botId = "bot-b", displayName = "봇 B", state = "paused"),
            ),
            messages = listOf(m10, m41, m42),
        )

        val initial = RoomThreadReducer.switchRoom(RoomThreadReducer.opening("r1"), "r1")
            .let { RoomThreadReducer.selectReplyTarget(it, RoomReplyTarget.Bot("bot-b", "봇 B")) }
        val loaded = RoomThreadReducer.loaded(
            state = initial,
            room = baseRoom,
            initialPage = RoomMessagesPage(
                roomId = "r1",
                messages = listOf(m41, m42),
                hasMore = true,
                nextBeforeSeq = "41",
            ),
        )
        assertEquals(RoomReplyTarget.Auto, loaded.replyTarget)
        assertEquals(listOf("m-41", "m-42"), loaded.room?.messages?.map { it.messageId })

        val afterSend = RoomThreadReducer.sendSucceeded(
            state = loaded,
            updatedRoom = baseRoom.copy(messages = listOf(m10, m41, m42, m43)),
            sentMessage = m43,
            roomId = "r1",
        )
        assertEquals(listOf("m-41", "m-42", "m-43"), afterSend.room?.messages?.map { it.messageId })
        assertTrue(afterSend.hasMoreMessages)
        assertEquals("41", afterSend.nextBeforeSeq)

        val afterGapRefresh = RoomThreadReducer.loaded(
            state = afterSend,
            room = baseRoom.copy(messages = listOf(m95)),
            initialPage = RoomMessagesPage(
                roomId = "r1",
                messages = listOf(m95),
                hasMore = true,
                nextBeforeSeq = "95",
            ),
        )
        assertEquals(listOf("m-95"), afterGapRefresh.room?.messages?.map { it.messageId })
        assertEquals("95", afterGapRefresh.nextBeforeSeq)

        val afterTransientPageFail = RoomThreadReducer.loaded(
            state = RoomThreadReducer.opening("r1"),
            room = baseRoom,
            initialPage = null,
            pageLoadFailed = true,
        )
        assertTrue(afterTransientPageFail.hasMoreMessages)
        assertEquals("10", afterTransientPageFail.nextBeforeSeq)

        val afterPostSendGap = RoomThreadReducer.sendSucceeded(
            state = loaded,
            updatedRoom = baseRoom.copy(messages = listOf(m95)),
            sentMessage = null,
            roomId = "r1",
        )
        assertEquals(listOf("m-95"), afterPostSendGap.room?.messages?.map { it.messageId })
        assertTrue(afterPostSendGap.hasMoreMessages)
        assertEquals("95", afterPostSendGap.nextBeforeSeq)

        val targetedState = RoomThreadReducer.selectReplyTarget(loaded, RoomReplyTarget.Bot("bot-a", "봇 A"))
        val afterRealtimeMemberRemoved = RoomThreadReducer.applyRealtime(
            state = targetedState,
            event = DeskRealtimeEvent.RoomUpdated(
                roomId = "r1",
                members = listOf("bot-c", "bot-d"),
                timestampEpochMs = 1_796_214_500_000L,
            ),
        )
        assertEquals(RoomReplyTarget.Auto, afterRealtimeMemberRemoved.replyTarget)
    }

    @Test
    fun olderResponseDoesNotReplaceNewMembersOrRestoreProcessedCards() {
        val pending = RoomOwnerCard(cardId = "x", roomId = "r")
        val base = RoomSummary(
            roomId = "r", name = "방", mode = "normal", memberCount = 2, turnSeq = 7,
            maxHops = 6, chainStatus = "running", state = "ACTIVE", members = listOf("a", "b"), ownerCards = listOf(pending),
        )
        val extra = base.copy(memberCount = 3, members = base.members + "c")
        val start = RoomThreadReducer.opening("r", base)
        val list = RoomThreadReducer.observeRoomList(
            RoomThreadReducer.receiveDetail(start, base.copy(ownerCards = emptyList()), stamp = start.readStamp(1)),
            listOf(extra),
            start.readStamp(3),
        )
        val projected = RoomThreadReducer.receiveDetail(list, base, stamp = list.readStamp(2))
        val restored = RoomThreadReducer.displayRoom(projected, base)
        assertEquals(extra.members, restored.members)
        assertEquals(base.ownerCards, restored.ownerCards)
        val received = RoomThreadReducer.receiveDetail(start, extra, stamp = start.readStamp(3))
        val stopped = RoomThreadReducer.stopSucceeded(
            received, base.copy(state = "HALTED"), requested = base, stamp = start.readStamp(1),
        )
        assertEquals(extra.members, stopped.room?.members)
        assertEquals("HALTED", stopped.room?.state)
        val delayed = RoomThreadReducer.observeRoomList(received, listOf(base), start.readStamp(1))
        assertEquals(extra.members, RoomThreadReducer.displayDetail(delayed, extra).room?.members)
        val slow = RoomThreadReducer.startMemberRead(start, 6)
        val fresh = RoomThreadReducer.receiveDetail(slow, extra, stamp = start.readStamp(3))
        val old = RoomThreadReducer.receiveDetail(fresh, base, stamp = start.readStamp(2))
        assertNull(RoomThreadReducer.finishMemberRead(old, 6, base, detailObserved = true).memberRead?.source)
        assertEquals(extra.members, RoomThreadReducer.displayDetail(old, base).room?.members)
        val reading = RoomThreadReducer.startMemberRead(RoomThreadReducer.cardCommitStarted(received, "x"), 9)
        val settled = RoomThreadReducer.cardCommitSucceeded(reading, "x", RoomCardCommitResult(extra))
        val late = RoomThreadReducer.finishMemberRead(settled, 9, extra)
        val message = DeskRealtimeEvent.RoomMessageReceived(
            roomId = "r", turnSeq = 7, message = RoomMessage("latest", "r", senderRole = "user"),
            timestampEpochMs = 1_000L,
        )
        val displayed = RoomThreadReducer.applyRealtime(late.copy(memberRead = null), message)
        assertFalse(displayed.room?.ownerCards?.any { it.cardId == "x" && !it.status.isSettled } == true)
        val away = RoomThreadReducer.switchRoom(RoomThreadReducer.sendStarted(displayed), "elsewhere")
        val delivered = RoomThreadReducer.sendSucceeded(away, extra.copy(turnSeq = 8), null)
        val returned = RoomThreadReducer.switchRoom(delivered, "r", base)
        assertEquals(extra.members, returned.room?.members)
        assertEquals(8, returned.room?.turnSeq)
    }

    @Test
    fun terminalMessageDuringRefreshReconcilesRecipientAndProgressWithoutLosingDraft() {
        val base = RoomSummary(
            roomId = "r", name = "방", mode = "normal", memberCount = 3, turnSeq = 7,
            maxHops = 6, chainStatus = "running", state = "ACTIVE", members = listOf("a", "b", "c"),
        )
        val current = RoomThreadReducer.selectReplyTarget(
            RoomThreadReducer.opening("r", base).copy(
                composerInput = "수정 중",
                activeProgress = RoomProgressState(roomId = "r", botId = "a", displayName = "A"),
                awaitingReplySinceMs = 123,
            ),
            RoomReplyTarget.Bot("c", "C"),
        )
        val removed = base.copy(turnSeq = 8, members = listOf("a", "b"), memberCount = 2)
        val received = RoomThreadReducer.receiveDetail(current, removed)
        for (seq in listOf(8, 7)) {
            val next = RoomThreadReducer.applyRealtime(
                received,
                DeskRealtimeEvent.RoomMessageReceived(
                    roomId = "r", turnSeq = seq, timestampEpochMs = 2_000L,
                    message = RoomMessage("done", "r", senderRole = "assistant", senderBotId = "a"),
                ),
            )
            assertEquals(removed.members, next.room?.members)
            assertEquals(removed.turnSeq, next.room?.turnSeq)
            assertEquals(RoomReplyTarget.Auto, next.replyTarget)
            assertEquals(RoomReplyTarget.Auto, next.draftsByRoomId["r"]?.replyTarget)
            assertEquals("수정 중", next.draftsByRoomId["r"]?.composerInput)
            assertNull(next.activeProgress)
            assertNull(next.awaitingReplySinceMs)
            assertTrue("done" in next.terminalMessageIds)
        }
    }

    @Test
    fun realtimeMessageKeepsNewMembersAndNextCardWhileCommitWaitsForProgress() {
        val room1 = RoomSummary(
            roomId = "r", name = "방", mode = "normal", memberCount = 2, turnSeq = 1,
            maxHops = 6, chainStatus = "idle", state = "IDLE", members = listOf("bot-a", "bot-b"),
        )
        val pending = RoomOwnerCard(cardId = "approval", roomId = room1.roomId)
        val nextCard = pending.copy(cardId = "next")
        val raw = room1.copy(turnSeq = 2, members = room1.members + "bot-c", memberCount = 3, ownerCards = listOf(nextCard))
        val beforeMessage = RoomThreadReducer.receiveDetail(
            RoomThreadReducer.opening(room1.roomId, room1.copy(ownerCards = listOf(pending))),
            raw,
        )
        val withMessage = RoomThreadReducer.applyRealtime(
            beforeMessage,
            DeskRealtimeEvent.RoomMessageReceived(
                roomId = room1.roomId,
                turnSeq = raw.turnSeq,
                message = RoomMessage("latest", room1.roomId, senderRole = "user"),
                timestampEpochMs = 2_000L,
            ),
        )
        val withResult = RoomThreadReducer.cardCommitSucceeded(
            withMessage, pending.cardId, RoomCardCommitResult(raw), detailObserved = true,
        )
        assertEquals(raw.members, withResult.room?.members)
        assertEquals(listOf(nextCard), withResult.room?.ownerCards)
        assertTrue(withResult.room?.messages?.any { it.messageId == "latest" } == true)
        val canceled = RoomThreadReducer.receiveDetail(withResult, raw.copy(members = room1.members), forDisplay = false)
        assertEquals(raw.members, RoomThreadReducer.displayDetail(canceled, raw).room?.members)
    }

    @Test
    fun round3FixesPreserveNewlyTypedDraftAttachmentsAndInFlightFlagsAcrossLoaded() = runTest(mainDispatcher) {
        val sendGate = CompletableDeferred<RoomSendResult>()
        val attNew = ChatAttachmentDraft(
            id = "att-new",
            name = "new-attachment.png",
            mimeType = "image/png",
            sizeBytes = 512L,
            dataBase64 = "CC==",
        )
        val room1 = RoomSummary(
            roomId = "room-1",
            name = "방 1",
            mode = "coordinator",
            memberCount = 2,
            turnSeq = 1,
            maxHops = 6,
            chainStatus = "idle",
            state = "IDLE",
            members = listOf("bot-a", "bot-b"),
        )
        val incoming = CompletableDeferred<RoomSummary>()
        val progress = CompletableDeferred<Unit>()
        val preflight = CompletableDeferred<RoomSummary>()
        var overlap = false
        var checking = false
        var updates = 0
        val repo = object : TestRoomRepository {
            override suspend fun openThread(roomId: String): Result<RoomThreadSnapshot> =
                if (!overlap) super.openThread(roomId)
                else {
                    val detail = incoming.await()
                    requireNotNull(kotlin.coroutines.coroutineContext[RoomDetailObserver]).receive(detail)
                    progress.await()
                    Result.success(RoomThreadSnapshot(detail, RoomDeliveryContext(roomId, "scope", roomId), null))
                }
            override suspend fun listRooms(): Result<List<RoomSummary>> = Result.success(listOf(room1))
            override suspend fun getRoom(roomId: String): Result<RoomSummary> =
                Result.success(if (checking) preflight.await() else room1)
            override suspend fun createRoom(
                name: String,
                botIds: List<String>,
                mode: String,
                maxHops: Int?,
                coordinatorBotId: String?,
                starterPrompt: String?,
            ): Result<RoomSummary> = Result.success(room1)
            override suspend fun updateRoom(
                roomId: String,
                name: String?,
                botIds: List<String>?,
                mode: String?,
                maxHops: Int?,
                coordinatorBotId: String?,
                turnSeq: Int,
            ): Result<RoomSummary> {
                updates++
                return Result.success(room1)
            }
            override suspend fun submit(context: RoomDeliveryContext, submission: RoomSubmission): Result<RoomSendResult> = Result.success(sendGate.await())
            override suspend fun stopRoom(roomId: String, reason: String?): Result<RoomSummary> =
                Result.success(room1)
            override fun observeRealtimeEvents(): Flow<DeskRealtimeEvent> = emptyFlow()
        }

        val vm = RoomThreadViewModel(repo)
        vm.openRoom("room-1", room1)
        runCurrent()

        vm.editInput("첫 번째 메시지")
        vm.sendMessage()
        runCurrent()

        vm.editInput("전송 중 새로 입력한 초안")
        vm.addAttachment(attNew)
        vm.replyToBot("bot-a", "봇 A")

        sendGate.complete(RoomSendResult(room = room1))
        runCurrent()

        assertEquals("전송 중 새로 입력한 초안", vm.state.value.composerInput)
        assertEquals(listOf("att-new"), vm.state.value.attachments.map { it.id })
        assertEquals(RoomReplyTarget.Bot("bot-a", "봇 A"), vm.state.value.replyTarget)

        val updatingAndStopping = RoomThreadReducer.stopStarted(
            RoomThreadReducer.updateStarted(vm.state.value, roomId = "room-1"),
            roomId = "room-1",
        )
        val afterConcurrentLoaded = RoomThreadReducer.loaded(updatingAndStopping, room1)
        assertTrue(afterConcurrentLoaded.isUpdating)
        assertTrue(afterConcurrentLoaded.isStopping)
        assertTrue("room-1" in afterConcurrentLoaded.updatingRoomIds)
        assertTrue("room-1" in afterConcurrentLoaded.stoppingRoomIds)

        val saved = room1.copy(turnSeq = room1.turnSeq + 1, members = listOf("bot-a", "bot-b"), memberCount = 2)
        val otherDevice = saved.copy(members = saved.members + "bot-c", memberCount = 3)
        val editing = RoomThreadReducer.finishMemberRead(RoomThreadReducer.startMemberRead(vm.state.value, 11), 11, room1)
        val submitted = RoomThreadReducer.updateStarted(editing)
        val reopened = RoomThreadReducer.startMemberRead(submitted, 12)
        val newer = otherDevice.copy(turnSeq = otherDevice.turnSeq + 1)
        val advanced = RoomThreadReducer.loaded(reopened, newer)
        val stopped = RoomThreadReducer.stopSucceeded(advanced, room1)
        val outOfOrder = RoomThreadReducer.finishMemberRead(stopped, 12, otherDevice)
        assertNull(outOfOrder.memberRead?.source)
        assertEquals(newer.turnSeq, outOfOrder.room?.turnSeq)
        val edit = RoomMemberEdit(room1.editSource(), 11, botIds = listOf("bot-a", "bot-b", "bot-d"))
        val away = RoomThreadReducer.switchRoom(submitted.copy(memberRead = null), "room-2")
        val sameTurn = room1.copy(members = room1.members + "bot-c", memberCount = 3)
        val card = RoomThreadReducer.cardCommitSucceeded(away, "approval", RoomCardCommitResult(sameTurn))
        assertEquals(away.room, card.room)
        assertFalse(card.canReplaceMembers(edit, room1))
        val listed = RoomThreadReducer.observeRoomList(away, listOf(sameTurn))
        assertFalse(listed.canReplaceMembers(edit, room1))
        val duringRead = RoomThreadReducer.observeRoomList(reopened, listOf(sameTurn))
        val reconnect = RoomThreadReducer.applyRealtime(
            duringRead,
            DeskRealtimeEvent.Reconnected(reason = "ws", timestampEpochMs = 1_000L),
        )
        val latestRead = RoomThreadReducer.finishMemberRead(reconnect, 12, sameTurn)
        assertEquals(sameTurn, latestRead.memberRead?.source)
        val slowPage = RoomThreadReducer.displayDetail(latestRead, room1)
        assertFalse(requireNotNull(slowPage.memberRead).changed)
        assertEquals(sameTurn.members, slowPage.room?.members)
        val lateCard = RoomThreadReducer.cardCommitSucceeded(
            latestRead,
            "approval",
            RoomCardCommitResult(room1),
            detailObserved = true,
        )
        assertEquals(sameTurn.members, lateCard.room?.members)
        assertFalse(requireNotNull(lateCard.memberRead).changed)
        val retry = RoomThreadReducer.sendSucceeded(latestRead, room1, null, detailObserved = true)
        assertEquals(sameTurn.members, retry.room?.members)
        assertFalse(requireNotNull(retry.memberRead).changed)
        val freshSave = RoomThreadReducer.updateStarted(latestRead)
        val movedAway = RoomThreadReducer.switchRoom(freshSave, "room-2")
        val staleCard = RoomThreadReducer.cardCommitSucceeded(
            movedAway,
            "approval",
            RoomCardCommitResult(room1),
            detailObserved = true,
        )
        val freshEdit = edit.copy(source = sameTurn.editSource(), request = 12)
        assertTrue(staleCard.canReplaceMembers(freshEdit, sameTurn))
        val returned = RoomThreadReducer.switchRoom(movedAway, room1.roomId)
        val afterCard = RoomThreadReducer.cardCommitSucceeded(
            returned, "approval", RoomCardCommitResult(room1), detailObserved = true,
        )
        assertTrue(afterCard.canReplaceMembers(freshEdit, sameTurn))
        val afterSend = RoomThreadReducer.sendSucceeded(afterCard, room1, null, detailObserved = true)
        assertTrue(afterSend.canReplaceMembers(freshEdit, sameTurn))
        assertEquals(sameTurn.members, afterSend.room?.members)
        val failedRead = RoomThreadReducer.finishMemberRead(
            RoomThreadReducer.startMemberRead(vm.state.value, 13), 13, null,
        )
        val gotMembers = RoomThreadReducer.receiveDetail(failedRead, sameTurn)
        val afterFailedRead = RoomThreadReducer.sendSucceeded(gotMembers, sameTurn, null, detailObserved = true)
        assertEquals(sameTurn.members, afterFailedRead.room?.members)
        assertTrue(requireNotNull(afterFailedRead.memberRead).failed)
        val pending = RoomOwnerCard(cardId = "approval", roomId = room1.roomId)
        val completed = newer.copy(ownerCards = listOf(pending))
        val lateSuccess = RoomThreadReducer.cardCommitSucceeded(
            RoomThreadReducer.loaded(afterFailedRead, completed),
            pending.cardId,
            RoomCardCommitResult(room1.copy(ownerCards = listOf(pending.copy(status = RoomOwnerCardStatus.COMMITTED)))),
        )
        assertEquals(completed.turnSeq, lateSuccess.room?.turnSeq)
        assertEquals(RoomOwnerCardStatus.COMMITTED, lateSuccess.room?.ownerCards?.single()?.status)
        val latePost = RoomThreadReducer.sendSucceeded(lateSuccess, completed, null, detailObserved = true)
        assertEquals(RoomOwnerCardStatus.COMMITTED, latePost.room?.ownerCards?.single()?.status)
        val nextCard = pending.copy(cardId = "next")
        val laterRead = RoomThreadReducer.loaded(lateSuccess, completed.copy(ownerCards = listOf(nextCard)))
        val oldDelivery = RoomThreadReducer.sendSucceeded(laterRead, completed, null, detailObserved = true)
        assertEquals(listOf(nextCard), oldDelivery.room?.ownerCards)
        val listedDuringRead = RoomThreadReducer.observeRoomList(reopened, listOf(newer))
        assertNull(RoomThreadReducer.finishMemberRead(listedDuringRead, 12, saved).memberRead?.source)
        assertEquals(newer, RoomThreadReducer.finishMemberRead(listedDuringRead, 12, newer).memberRead?.source)
        val fromCache = RoomThreadReducer.switchRoom(movedAway, room1.roomId, room1)
        assertTrue(fromCache.canReplaceMembers(freshEdit, sameTurn))
        assertEquals(sameTurn.members, fromCache.room?.members)
        val reloaded = RoomThreadReducer.switchRoom(
            RoomThreadReducer.updateSucceeded(away, sameTurn),
            room1.roomId,
            sameTurn,
        )
        assertEquals(sameTurn.members, reloaded.room?.members)
        val back = RoomThreadReducer.switchRoom(listed, room1.roomId, sameTurn)
        assertEquals(sameTurn.members, back.room?.members)
        val awayAgain = RoomThreadReducer.switchRoom(back, "room-2")
        assertFalse(awayAgain.canReplaceMembers(edit, room1))
        val moved = RoomThreadReducer.loaded(reopened, otherDevice)
        val ready = RoomThreadReducer.finishMemberRead(moved, 12, newer)
        val oldConflict = RoomThreadReducer.updateFailed(ready, "이전 저장", conflictingTurnSeq = room1.turnSeq)
        assertEquals(newer, oldConflict.memberRead?.source)
        assertFalse(requireNotNull(oldConflict.memberRead).changed)
        assertNull(oldConflict.memberSaveError)
        assertNull(oldConflict.conflictingTurnSeq)
        assertFalse(oldConflict.isUpdating)
        val olderSuccess = RoomThreadReducer.updateSucceeded(ready, saved)
        assertEquals(ready.memberRead, olderSuccess.memberRead)
        assertFalse(olderSuccess.needsMemberRefresh)
        assertEquals(newer.members, olderSuccess.room?.members)
        val received = RoomThreadReducer.loaded(afterConcurrentLoaded, otherDevice)
        val delayed = RoomThreadReducer.updateSucceeded(received, saved)
        assertEquals(otherDevice.members, delayed.room?.members)
        assertTrue(delayed.needsMemberRefresh)
        assertFalse(RoomThreadReducer.loaded(delayed, otherDevice).needsMemberRefresh)
        assertFalse(delayed.isUpdating)
        assertTrue(delayed.isStopping)
        assertEquals("전송 중 새로 입력한 초안", delayed.composerInput)

        val afterUpdateDone = RoomThreadReducer.updateSucceeded(afterConcurrentLoaded, room1, roomId = "room-1")
        assertFalse(afterUpdateDone.isUpdating)
        assertTrue(afterUpdateDone.isStopping)

        val afterStopDone = RoomThreadReducer.stopSucceeded(afterUpdateDone, room1, roomId = "room-1")
        assertFalse(afterStopDone.isStopping)

        overlap = true
        vm.refresh()
        runCurrent()
        vm.editMembers(true)
        runCurrent()
        checking = true
        vm.updateRoom(edit.copy(request = requireNotNull(vm.state.value.memberRead).request))
        runCurrent()
        val detail = room1.copy(
            members = room1.members + "bot-c", memberCount = 3,
            messages = listOf(RoomMessage("new-detail", room1.roomId)),
            ownerCards = listOf(RoomOwnerCard(cardId = "approval", roomId = room1.roomId)),
        )
        incoming.complete(detail)
        runCurrent()
        assertTrue(requireNotNull(vm.state.value.memberSaves[room1.roomId]).changed)
        assertTrue(vm.state.value.room?.ownerCards.isNullOrEmpty())
        progress.complete(Unit)
        runCurrent()
        assertEquals(detail.ownerCards, vm.state.value.room?.ownerCards)
        assertTrue(vm.state.value.room?.messages.orEmpty().any { it.messageId == "new-detail" })
        preflight.complete(room1)
        runCurrent()
        assertEquals(0, updates)
        assertTrue(requireNotNull(vm.state.value.memberRead).changed)
        assertEquals("전송 중 새로 입력한 초안", vm.state.value.composerInput)
        assertEquals(listOf(attNew), vm.state.value.attachments)

        val older = room1.copy(turnSeq = room1.turnSeq - 1, members = listOf("old"))
        assertTrue(RoomThreadReducer.observeRoomList(away, listOf(older)).canReplaceMembers(edit, room1))
        val observedSave = RoomThreadReducer.observeRoomList(submitted.copy(memberRead = null), listOf(otherDevice))
        val afterList = RoomThreadReducer.updateSucceeded(observedSave, saved)
        assertTrue(afterList.needsMemberRefresh)
        assertEquals(room1.members, afterList.room?.members)
    }

    @Test
    fun roomConnectionLostFlagSurvivesEditInputAndClearsOnLoadOrReconnect() = runTest(mainDispatcher) {
        val room1 = RoomSummary(
            roomId = "room-conn",
            name = "연결 테스트 방",
            mode = "coordinator",
            memberCount = 2,
            turnSeq = 1,
            maxHops = 6,
            chainStatus = "idle",
            state = "IDLE",
            members = listOf("bot-a", "bot-b"),
        )
        var failOpen = false
        val realtime = MutableSharedFlow<DeskRealtimeEvent>(extraBufferCapacity = 4)
        val repo = object : TestRoomRepository {
            override suspend fun listRooms(): Result<List<RoomSummary>> = Result.success(listOf(room1))
            override suspend fun getRoom(roomId: String): Result<RoomSummary> =
                if (failOpen) Result.failure(IOException("Failed to connect")) else Result.success(room1)
            override suspend fun createRoom(
                name: String,
                botIds: List<String>,
                mode: String,
                maxHops: Int?,
                coordinatorBotId: String?,
                starterPrompt: String?,
            ): Result<RoomSummary> = Result.success(room1)
            override suspend fun updateRoom(
                roomId: String,
                name: String?,
                botIds: List<String>?,
                mode: String?,
                maxHops: Int?,
                coordinatorBotId: String?,
                turnSeq: Int,
            ): Result<RoomSummary> = Result.success(room1)
            override suspend fun submit(context: RoomDeliveryContext, submission: RoomSubmission): Result<RoomSendResult> =
                Result.success(RoomSendResult(room = room1))
            override suspend fun stopRoom(roomId: String, reason: String?): Result<RoomSummary> = Result.success(room1)
            override fun observeRealtimeEvents(): Flow<DeskRealtimeEvent> = realtime
        }

        val vm = RoomThreadViewModel(repo)
        vm.openRoom("room-conn", room1)
        runCurrent()
        assertFalse(vm.state.value.isConnectionLost)

        failOpen = true
        vm.refresh()
        runCurrent()
        assertTrue(vm.state.value.isConnectionLost)

        vm.editInput("연결 끊긴 상태에서 작성")
        assertTrue(vm.state.value.isConnectionLost)
        assertNull(vm.state.value.errorMessage)
        assertEquals("연결 끊긴 상태에서 작성", vm.state.value.composerInput)

        val reconnectedState = RoomThreadReducer.applyRealtime(
            vm.state.value,
            DeskRealtimeEvent.Reconnected(reason = "ws", timestampEpochMs = 1_000L),
        )
        assertFalse(reconnectedState.isConnectionLost)

        failOpen = false
        vm.refresh()
        runCurrent()
        assertFalse(vm.state.value.isConnectionLost)
        assertEquals("연결 끊긴 상태에서 작성", vm.state.value.composerInput)
    }

    @Test
    fun roomUpdateStopAndCardCommitConnectivityFailuresPreserveConnectionLostAfterEditInput() = runTest(mainDispatcher) {
        val pendingCard = RoomOwnerCard(
            cardId = "card-offline-1",
            kind = RoomOwnerCardKind.ACTION_PROPOSAL,
            roomId = "room-ops-offline",
            chainId = "chain-1",
            reason = "연결 확인",
            status = RoomOwnerCardStatus.PENDING,
            expiresAtEpochMs = 2_000_000_000_000L,
        )
        val room1 = RoomSummary(
            roomId = "room-ops-offline",
            name = "연결 오류 방",
            mode = "coordinator",
            memberCount = 2,
            turnSeq = 1,
            maxHops = 6,
            chainStatus = "running",
            state = "TURN_ACTIVE",
            members = listOf("bot-a", "bot-b"),
            ownerCards = listOf(pendingCard),
        )
        val offlineMessage = "호스트에 연결할 수 없습니다. 데스크톱 상태를 확인한 뒤 다시 시도해 주세요."
        val baseState = RoomThreadReducer.loaded(RoomThreadReducer.opening(room1.roomId, room1), room1)

        val afterUpdateFail = RoomThreadReducer.updateFailed(baseState, offlineMessage, roomId = room1.roomId)
        assertTrue(afterUpdateFail.isConnectionLost)
        val afterUpdateEdit = RoomThreadReducer.editInput(afterUpdateFail, "수정 실패 후 초안")
        assertTrue(afterUpdateEdit.isConnectionLost)
        assertNull(afterUpdateEdit.errorMessage)

        val afterStopFail = RoomThreadReducer.stopFailed(baseState, offlineMessage, roomId = room1.roomId)
        assertTrue(afterStopFail.isConnectionLost)
        val afterStopEdit = RoomThreadReducer.editInput(afterStopFail, "중지 실패 후 초안")
        assertTrue(afterStopEdit.isConnectionLost)
        assertNull(afterStopEdit.errorMessage)

        val afterCommitFail = RoomThreadReducer.cardCommitFailed(baseState, pendingCard.cardId, offlineMessage, roomId = room1.roomId)
        assertTrue(afterCommitFail.isConnectionLost)
        val afterCommitEdit = RoomThreadReducer.editInput(afterCommitFail, "카드 실패 후 초안")
        assertTrue(afterCommitEdit.isConnectionLost)
        assertNull(afterCommitEdit.errorMessage)

        assertFalse(RoomThreadReducer.updateFailed(baseState, "권한이 없습니다", roomId = room1.roomId).isConnectionLost)
        assertFalse(RoomThreadReducer.stopFailed(baseState, "이미 중지되었습니다", roomId = room1.roomId).isConnectionLost)
        assertFalse(RoomThreadReducer.cardCommitFailed(baseState, pendingCard.cardId, "만료된 카드입니다", roomId = room1.roomId).isConnectionLost)

        val repo = object : TestRoomRepository {
            override suspend fun listRooms(): Result<List<RoomSummary>> = Result.success(listOf(room1))
            override suspend fun getRoom(roomId: String): Result<RoomSummary> = Result.success(room1)
            override suspend fun createRoom(
                name: String,
                botIds: List<String>,
                mode: String,
                maxHops: Int?,
                coordinatorBotId: String?,
                starterPrompt: String?,
            ): Result<RoomSummary> = Result.success(room1)
            override suspend fun updateRoom(
                roomId: String,
                name: String?,
                botIds: List<String>?,
                mode: String?,
                maxHops: Int?,
                coordinatorBotId: String?,
                turnSeq: Int,
            ): Result<RoomSummary> = Result.failure(IOException("Failed to connect"))
            override suspend fun submit(context: RoomDeliveryContext, submission: RoomSubmission): Result<RoomSendResult> =
                Result.success(RoomSendResult(room = room1))
            override suspend fun stopRoom(roomId: String, reason: String?): Result<RoomSummary> =
                Result.failure(IOException("Connection reset"))
            override suspend fun commitRoomCard(
                roomId: String,
                cardId: String,
                actionKind: RoomCardActionKind,
                optionId: String?,
                params: Map<String, String>?,
            ): Result<RoomCardCommitResult> = Result.failure(IOException("Network unreachable"))
            override fun observeRealtimeEvents(): Flow<DeskRealtimeEvent> = emptyFlow()
        }

        val vm = RoomThreadViewModel(repo)
        vm.openRoom(room1.roomId, room1)
        runCurrent()
        assertFalse(vm.state.value.isConnectionLost)

        vm.editMembers(true)
        runCurrent()
        vm.updateRoom(RoomMemberEdit(room1.editSource(), requireNotNull(vm.state.value.memberRead).request, name = "변경 이름"))
        runCurrent()
        assertTrue(vm.state.value.isConnectionLost)
        vm.editInput("업데이트 실패 후 입력")
        assertTrue(vm.state.value.isConnectionLost)
        assertNull(vm.state.value.errorMessage)

        vm.refresh()
        runCurrent()
        assertFalse(vm.state.value.isConnectionLost)

        vm.stopRoom()
        runCurrent()
        assertTrue(vm.state.value.isConnectionLost)
        vm.editInput("중지 실패 후 입력")
        assertTrue(vm.state.value.isConnectionLost)
        assertNull(vm.state.value.errorMessage)

        vm.refresh()
        runCurrent()
        assertFalse(vm.state.value.isConnectionLost)

        vm.commitOwnerCard(pendingCard, RoomCardActionKind.DISMISS, null, null, 1_796_214_000_000L)
        runCurrent()
        assertTrue(vm.state.value.isConnectionLost)
        vm.editInput("카드 커밋 실패 후 입력")
        assertTrue(vm.state.value.isConnectionLost)
        assertNull(vm.state.value.errorMessage)

        vm.refresh()
        runCurrent()
        assertFalse(vm.state.value.isConnectionLost)
    }

    @Test
    fun roomThreadViewModelUnifiesOfflineDetectionWithScreenContractsConnectivityMessages() = runTest(mainDispatcher) {
        val room1 = RoomSummary(
            roomId = "room-offline-unified",
            name = "연결 판정 통일 방",
            mode = "coordinator",
            memberCount = 2,
            turnSeq = 1,
            maxHops = 6,
            chainStatus = "idle",
            state = "IDLE",
            members = listOf("bot-a", "bot-b"),
        )
        var nextError: Throwable? = null
        val repo = object : TestRoomRepository {
            override suspend fun listRooms(): Result<List<RoomSummary>> = Result.success(listOf(room1))
            override suspend fun getRoom(roomId: String): Result<RoomSummary> =
                nextError?.let { Result.failure(it) } ?: Result.success(room1)
            override suspend fun createRoom(
                name: String,
                botIds: List<String>,
                mode: String,
                maxHops: Int?,
                coordinatorBotId: String?,
                starterPrompt: String?,
            ): Result<RoomSummary> = Result.success(room1)
            override suspend fun updateRoom(
                roomId: String,
                name: String?,
                botIds: List<String>?,
                mode: String?,
                maxHops: Int?,
                coordinatorBotId: String?,
                turnSeq: Int,
            ): Result<RoomSummary> = nextError?.let { Result.failure(it) } ?: Result.success(room1)
            override suspend fun submit(context: RoomDeliveryContext, submission: RoomSubmission): Result<RoomSendResult> =
                Result.success(RoomSendResult(room = room1))
            override suspend fun stopRoom(roomId: String, reason: String?): Result<RoomSummary> = Result.success(room1)
            override fun observeRealtimeEvents(): Flow<DeskRealtimeEvent> = emptyFlow()
        }

        val vm = RoomThreadViewModel(repo)
        vm.openRoom(room1.roomId, room1)
        runCurrent()
        assertFalse(vm.state.value.isConnectionLost)

        nextError = IllegalStateException("현재 오프라인 상태입니다")
        vm.refresh()
        runCurrent()
        assertTrue(vm.state.value.isConnectionLost)

        nextError = null
        vm.refresh()
        runCurrent()
        assertFalse(vm.state.value.isConnectionLost)

        vm.editMembers(true)
        runCurrent()
        val request = requireNotNull(vm.state.value.memberRead).request
        nextError = IllegalStateException("요청 시간 초과가 발생했습니다")
        vm.updateRoom(RoomMemberEdit(room1.editSource(), request, name = "시간 초과 확인"))
        runCurrent()
        assertTrue(vm.state.value.isConnectionLost)

        nextError = null
        vm.refresh()
        runCurrent()
        assertFalse(vm.state.value.isConnectionLost)

        nextError = IllegalStateException("연결 끊김")
        vm.updateRoom(RoomMemberEdit(room1.editSource(), request, name = "연결 끊김 확인"))
        runCurrent()
        assertTrue(vm.state.value.isConnectionLost)

        nextError = null
        vm.refresh()
        runCurrent()
        assertFalse(vm.state.value.isConnectionLost)

        nextError = IllegalStateException("권한이 없습니다")
        vm.updateRoom(RoomMemberEdit(room1.editSource(), request, name = "비연결 오류"))
        runCurrent()
        assertFalse(vm.state.value.isConnectionLost)
    }
}
