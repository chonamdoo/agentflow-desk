package com.agentflow.mobile

import com.agentflow.mobile.core.model.ChatAttachmentDraft
import com.agentflow.mobile.core.model.DeskRealtimeEvent
import com.agentflow.mobile.core.model.RoomCardActionKind
import com.agentflow.mobile.core.model.RoomCardCommitExecution
import com.agentflow.mobile.core.model.RoomCardCommitPrefill
import com.agentflow.mobile.core.model.RoomCardCommitResult
import com.agentflow.mobile.core.model.RoomCardRemoteSettledException
import com.agentflow.mobile.core.model.RoomOwnerCard
import com.agentflow.mobile.core.model.RoomOwnerCardKind
import com.agentflow.mobile.core.model.RoomOwnerCardStatus
import com.agentflow.mobile.core.model.RoomSendMode
import com.agentflow.mobile.core.model.RoomSendResult
import com.agentflow.mobile.core.model.RoomSummary
import com.agentflow.mobile.domain.mvi.RoomThreadReducer
import com.agentflow.mobile.domain.repository.RoomRepository
import com.agentflow.mobile.ui.screens.formatTokenBudgetLabel
import com.agentflow.mobile.viewmodel.RoomThreadViewModel
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.flow.Flow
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
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test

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

        val repo = object : RoomRepository {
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
            ): Result<RoomSummary> = Result.success(activeRoom)
            override suspend fun sendMessage(
                roomId: String,
                content: String,
                turnSeq: Int?,
            ): Result<RoomSendResult> = Result.success(RoomSendResult(room = activeRoom))
            override suspend fun sendMessage(
                roomId: String,
                content: String,
                turnSeq: Int?,
                attachments: List<ChatAttachmentDraft>,
                sendMode: RoomSendMode?,
                resume: Boolean,
            ): Result<RoomSendResult> {
                lastSendMode = sendMode
                lastResume = resume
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
        val beforeRefreshCount = getRoomCount
        vm.commitOwnerCard(remoteSettledCard, RoomCardActionKind.DISMISS, null, null, nowMs)
        runCurrent()
        assertTrue(getRoomCount > beforeRefreshCount)

        val estoppedRoom = activeRoom.copy(state = "ESTOPPED", chainStatus = "halted")
        assertFalse(estoppedRoom.canResume)
    }
}
