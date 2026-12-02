package com.agentflow.mobile

import com.agentflow.mobile.core.model.ChatAttachmentDraft
import com.agentflow.mobile.core.model.DeskRealtimeEvent
import com.agentflow.mobile.core.model.RoomCardActionKind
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
        val commitGate = CompletableDeferred<RoomSummary>()
        var lastSendMode: RoomSendMode? = null
        var lastResume: Boolean? = null
        var lastStoppedBotId: String? = null
        var commitCount = 0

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
            override suspend fun getRoom(roomId: String): Result<RoomSummary> = Result.success(activeRoom)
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
            ): Result<RoomSummary> {
                commitCount += 1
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

        vm.commitOwnerCard(pendingCard, RoomCardActionKind.SAVE_RESEARCH_ARTIFACT, "opt-1", mapOf("title" to "Doc"), nowMs)
        vm.commitOwnerCard(pendingCard, RoomCardActionKind.SAVE_RESEARCH_ARTIFACT, "opt-1", mapOf("title" to "Doc"), nowMs)
        runCurrent()
        assertEquals(1, commitCount)
        assertTrue("card-pending" in vm.state.value.committingCardIds)

        commitGate.complete(settledRoom)
        runCurrent()
        assertFalse("card-pending" in vm.state.value.committingCardIds)
        assertEquals(RoomOwnerCardStatus.COMMITTED, vm.state.value.room?.ownerCards?.first()?.status)
        assertEquals("토큰 1,200 / 50,000", formatTokenBudgetLabel(1_200L, 50_000L))
    }
}
