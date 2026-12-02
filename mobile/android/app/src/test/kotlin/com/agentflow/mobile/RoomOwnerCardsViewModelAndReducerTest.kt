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
import com.agentflow.mobile.core.model.RoomOwnerCard
import com.agentflow.mobile.core.model.RoomOwnerCardKind
import com.agentflow.mobile.core.model.RoomOwnerCardStatus
import com.agentflow.mobile.core.model.RoomSendMode
import com.agentflow.mobile.core.model.RoomSendResult
import com.agentflow.mobile.core.model.RoomSummary
import com.agentflow.mobile.core.model.WorkflowRunSummary
import com.agentflow.mobile.domain.mvi.RoomThreadReducer
import com.agentflow.mobile.domain.repository.BotBrowserRepository
import com.agentflow.mobile.domain.repository.BotChatRepository
import com.agentflow.mobile.domain.repository.BotOperationsRepository
import com.agentflow.mobile.domain.repository.BotStreamRepository
import com.agentflow.mobile.domain.repository.DeskRealtimeRepository
import com.agentflow.mobile.domain.repository.GenUiRepository
import com.agentflow.mobile.domain.repository.RoomRepository
import com.agentflow.mobile.domain.usecase.ObserveBotLiveRunUseCase
import com.agentflow.mobile.ui.screens.formatTokenBudgetLabel
import com.agentflow.mobile.viewmodel.BotLiveViewModel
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
import org.junit.Assert.assertNull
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
        val roomWithRemoteCard = activeRoom.copy(ownerCards = listOf(remoteSettledCard))
        val remoteRefreshGate = CompletableDeferred<RoomSummary>()
        var remoteResumeCalls = 0
        val remoteRepo = object : RoomRepository by repo {
            override suspend fun getRoom(roomId: String): Result<RoomSummary> =
                Result.success(remoteRefreshGate.await())
            override suspend fun sendMessage(
                roomId: String,
                content: String,
                turnSeq: Int?,
                attachments: List<ChatAttachmentDraft>,
                sendMode: RoomSendMode?,
                resume: Boolean,
            ): Result<RoomSendResult> {
                if (resume) remoteResumeCalls += 1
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
            botChat = object : BotChatRepository {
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
            botOperations = object : BotOperationsRepository {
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
}
