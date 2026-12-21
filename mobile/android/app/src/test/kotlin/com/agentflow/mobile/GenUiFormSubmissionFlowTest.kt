package com.agentflow.mobile

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.width
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.agui.AgUiConnectionStatus
import com.agentflow.mobile.core.agui.AgUiStreamSignal
import com.agentflow.mobile.core.agui.AgUiStreamState
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.ActionClass
import com.agentflow.mobile.core.model.ActionDescriptor
import com.agentflow.mobile.core.model.AgentHueSlot
import com.agentflow.mobile.core.model.BotApprovalItem
import com.agentflow.mobile.core.model.BotCharacterState
import com.agentflow.mobile.core.model.BotChatSendResult
import com.agentflow.mobile.core.model.BotChatThread
import com.agentflow.mobile.core.model.BotDetailSummary
import com.agentflow.mobile.core.model.BotRoutineSummary
import com.agentflow.mobile.core.model.BotSummary
import com.agentflow.mobile.core.model.BotTemplateCategory
import com.agentflow.mobile.core.model.BotTemplateSummary
import com.agentflow.mobile.core.model.CardState
import com.agentflow.mobile.core.model.ChatModelOption
import com.agentflow.mobile.core.model.ConnectorHealthSummary
import com.agentflow.mobile.core.model.GenUiAllowedKind
import com.agentflow.mobile.core.model.GenUiAlreadySubmittedException
import com.agentflow.mobile.core.model.GenUiFormField
import com.agentflow.mobile.core.model.GenUiGateResult
import com.agentflow.mobile.core.model.GenUiPayload
import com.agentflow.mobile.core.model.GenUiStatus
import com.agentflow.mobile.core.model.GenUiSubmission
import com.agentflow.mobile.core.model.HostPreview
import com.agentflow.mobile.core.model.HostProbeResult
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.PairingPayload
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.core.model.VpnTransportState
import com.agentflow.mobile.core.model.WorkflowRunSummary
import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.data.mapper.DeskMappers
import com.agentflow.mobile.data.repository.GenUiRepositoryImpl
import com.agentflow.mobile.domain.mvi.BotChatComposerState
import com.agentflow.mobile.domain.mvi.BotLiveUiState
import com.agentflow.mobile.domain.mvi.FormSubmitState
import com.agentflow.mobile.domain.mvi.InboxUiState
import com.agentflow.mobile.domain.repository.BotBrowserRepository
import com.agentflow.mobile.domain.repository.BotChatRepository
import com.agentflow.mobile.domain.repository.BotOperationsRepository
import com.agentflow.mobile.domain.repository.BotStreamRepository
import com.agentflow.mobile.domain.repository.GenUiRepository
import com.agentflow.mobile.domain.repository.HostConnectionRepository
import com.agentflow.mobile.domain.repository.UnauthorizedSessionException
import com.agentflow.mobile.domain.usecase.ObserveBotLiveRunUseCase
import com.agentflow.mobile.ui.screens.BotThreadScreen
import com.agentflow.mobile.viewmodel.BotLiveViewModel
import java.io.File
import java.io.IOException
import java.util.concurrent.atomic.AtomicInteger
import kotlinx.collections.immutable.ImmutableMap
import kotlinx.collections.immutable.persistentListOf
import kotlinx.collections.immutable.persistentMapOf
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.flow.flowOf
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.resetMain
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import kotlinx.coroutines.test.setMain
import kotlinx.coroutines.withContext
import okhttp3.OkHttpClient
import okhttp3.mockwebserver.Dispatcher
import okhttp3.mockwebserver.MockResponse
import okhttp3.mockwebserver.MockWebServer
import okhttp3.mockwebserver.RecordedRequest
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@OptIn(ExperimentalCoroutinesApi::class)
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h844dp-xhdpi")
class GenUiFormSubmissionFlowTest {

    @get:Rule
    val composeRule = createComposeRule()

    private val mainDispatcher = StandardTestDispatcher()

    @Before
    fun setUp() {
        Dispatchers.setMain(mainDispatcher)
    }

    @After
    fun tearDown() {
        Dispatchers.resetMain()
    }

    private fun sampleBot(botId: String = "bot-c13a", displayName: String = "Ops Bot") = BotSummary(
        botId = botId,
        slug = "ops",
        displayName = displayName,
        role = "worker",
        cardState = CardState.IDLE,
        characterState = BotCharacterState.IDLE,
        hueSlot = AgentHueSlot.SLOT_1,
        policyEpoch = 1,
        activeRunId = null,
        stateRaw = "active",
    )

    private fun formBlock(
        blockId: String,
        status: String = GenUiStatus.OPEN,
        initialValue: String = "staging",
    ) = GenUiGateResult.Allowed(
        id = "genui:$blockId",
        botDisplayName = "Ops Bot",
        kind = GenUiAllowedKind.FORM,
        title = "배포 대상 확인",
        payload = GenUiPayload(
            fields = persistentListOf(
                GenUiFormField(
                    id = "target",
                    label = "대상",
                    value = initialValue,
                    required = true,
                ),
            ),
        ),
        blockId = blockId,
        status = status,
        submitLabel = "제출",
    )

    private fun pendingApproval(approvalId: String, blockId: String) = BotApprovalItem(
        approvalId = approvalId,
        botId = "bot-c13a",
        botDisplayName = "Ops Bot",
        runId = "run-1",
        actionId = "genui:$blockId",
        descriptor = ActionDescriptor(
            actionClass = ActionClass.WRITE_EXTERNAL,
            toolName = "genui.submit",
            target = blockId,
            payloadSha256 = "a".repeat(64),
            policyEpoch = 1,
            reversible = false,
            tainted = true,
        ),
        botProseNote = "폼 제출 승인 대기",
        createdAtEpochMs = 1_765_500_000_000L,
        expiresAtEpochMs = 1_765_588_000_000L,
        cardState = CardState.NEEDS_YOU,
        cardId = "apr:$approvalId",
    )

    private fun makeBotLiveViewModel(
        genUi: GenUiRepository,
        deleteHandler: suspend (String) -> Result<Unit> = { Result.success(Unit) },
    ): BotLiveViewModel {
        val bot = sampleBot()
        val streamRepo = object : BotStreamRepository {
            override fun observeBotStream(botId: String, runId: String?): Flow<AgUiStreamSignal> =
                flowOf(AgUiStreamSignal.ConnectionChanged(AgUiConnectionStatus.LIVE))
        }
        val chatRepo = object : TestBotChatRepository {
            override suspend fun loadMessages(botId: String, conversationId: String?) = Result.success(BotChatThread())
            override suspend fun sendMessage(botId: String, prompt: String, conversationId: String?, selection: ChatModelOption?) =
                Result.success(BotChatSendResult())
        }
        val opsRepo = object : TestBotOperationsRepository {
            override suspend fun loadBotDetail(botId: String) = Result.success(BotDetailSummary(bot = sampleBot(botId = botId)))
            override suspend fun toggleBotPaused(botId: String, paused: Boolean) = Result.success(bot)
            override suspend fun toggleRoutinePaused(botId: String, routineId: String, paused: Boolean) =
                Result.failure<BotRoutineSummary>(UnsupportedOperationException())
            override suspend fun completeWorkflowHandoff(runId: String, handoffId: String, approved: Boolean, reason: String?) =
                Result.failure<WorkflowRunSummary>(UnsupportedOperationException())
            override suspend fun loadTemplates() =
                Result.success(emptyList<BotTemplateCategory>() to emptyList<BotTemplateSummary>())
            override suspend fun loadConnectors() = Result.success(emptyList<ConnectorHealthSummary>())
            override suspend fun deleteBot(botId: String) = deleteHandler(botId)
        }
        return BotLiveViewModel(
            observeBotLiveRun = ObserveBotLiveRunUseCase(streamRepo),
            genUi = genUi,
            botChat = chatRepo,
            botBrowser = object : BotBrowserRepository {
                override suspend fun loadScreenshot(botId: String, artifactId: String) =
                    Result.failure<ByteArray>(UnsupportedOperationException())
                override suspend fun resolveWall(botId: String, action: String, runId: String?) =
                    Result.failure<Unit>(UnsupportedOperationException())
            },
            botOperations = opsRepo,
            deskRealtime = UnusedDeskRealtimeRepository,
        )
    }

    @Test
    fun viewModelSeparatesInitial201Duplicate409RestartAndOfflineRetryWithoutDoubleSubmit() = runTest(mainDispatcher) {
        val gate = CompletableDeferred<Result<GenUiSubmission>>()
        val calls = AtomicInteger(0)
        val genUi = object : GenUiRepository {
            override suspend fun submit(botId: String, blockId: String, values: Map<String, String>): Result<GenUiSubmission> {
                val n = calls.incrementAndGet()
                return when (blockId) {
                    "blk-first" -> gate.await()
                    "blk-dup" -> Result.failure(
                        GenUiAlreadySubmittedException(blockId, "block_already_submitted", "이미 보낸 폼입니다 (block_already_submitted)"),
                    )
                    "blk-retry" -> if (n == 3) {
                        Result.failure(IOException("offline"))
                    } else {
                        Result.success(GenUiSubmission(blockId, "apr-retry", "apr:apr-retry", "write_external"))
                    }
                    "blk-401" -> Result.failure(UnauthorizedSessionException())
                    else -> Result.failure(IllegalStateException("unexpected"))
                }
            }
        }
        val vm = makeBotLiveViewModel(genUi)

        val firstBlock = formBlock("blk-first")
        vm.submitForm("bot-c13a", firstBlock, mapOf("target" to "prod"))
        vm.submitForm("bot-c13a", firstBlock, mapOf("target" to "prod"))
        runCurrent()
        assertEquals(1, calls.get())
        assertEquals(FormSubmitState.Submitting, vm.formStates.value[firstBlock.id])

        gate.complete(Result.success(GenUiSubmission("blk-first", "apr-1", "apr:apr-1", "write_external")))
        runCurrent()
        assertEquals(FormSubmitState.Accepted("apr-1"), vm.formStates.value[firstBlock.id])
        assertEquals("apr-1", vm.submittedApprovals.first())

        vm.submitForm("bot-c13a", firstBlock, mapOf("target" to "prod"))
        runCurrent()
        assertEquals(1, calls.get())

        val dupBlock = formBlock("blk-dup")
        vm.submitForm("bot-c13a", dupBlock, mapOf("target" to "prod"))
        runCurrent()
        assertEquals(2, calls.get())
        assertTrue(vm.formStates.value[dupBlock.id] is FormSubmitState.AlreadySubmitted)
        assertEquals("blk-dup", vm.submittedApprovals.first())

        vm.submitForm("bot-c13a", dupBlock, mapOf("target" to "prod"))
        runCurrent()
        assertEquals(2, calls.get())

        val restartBlock = formBlock("blk-restart", status = GenUiStatus.SUBMITTED)
        vm.submitForm("bot-c13a", restartBlock, mapOf("target" to "prod"))
        runCurrent()
        assertEquals(2, calls.get())

        val retryBlock = formBlock("blk-retry")
        vm.submitForm("bot-c13a", retryBlock, mapOf("target" to "prod"))
        runCurrent()
        assertEquals(FormSubmitState.Failed("호스트 연결을 확인한 뒤 다시 시도하세요."), vm.formStates.value[retryBlock.id])
        vm.submitForm("bot-c13a", retryBlock, mapOf("target" to "prod"))
        runCurrent()
        assertEquals(FormSubmitState.Accepted("apr-retry"), vm.formStates.value[retryBlock.id])

        val expiredBlock = formBlock("blk-401")
        vm.submitForm("bot-c13a", expiredBlock, mapOf("target" to "prod"))
        runCurrent()
        assertEquals(FormSubmitState.Failed("연결이 만료됐습니다. 기기를 다시 연결하세요."), vm.formStates.value[expiredBlock.id])
    }

    @Test
    fun botSwitchIsolatesFormStatesAndIgnoresLateCompletionFromPreviousBot() = runTest(mainDispatcher) {
        val botAGate = CompletableDeferred<Result<GenUiSubmission>>()
        val genUi = object : GenUiRepository {
            override suspend fun submit(botId: String, blockId: String, values: Map<String, String>): Result<GenUiSubmission> =
                when (botId) {
                    "bot-a" -> botAGate.await()
                    "bot-b" -> Result.success(GenUiSubmission(blockId, "apr-b", "apr:apr-b", "write_external"))
                    else -> Result.failure(IllegalStateException("unexpected bot $botId"))
                }
        }
        val vm = makeBotLiveViewModel(genUi)
        val botA = sampleBot(botId = "bot-a", displayName = "Bot A")
        val botB = sampleBot(botId = "bot-b", displayName = "Bot B")
        val sharedBlock = formBlock("blk-shared")

        vm.attach(botA)
        runCurrent()
        vm.submitForm(botA.botId, sharedBlock, mapOf("target" to "staging"))
        runCurrent()
        assertEquals(FormSubmitState.Submitting, vm.formStates.value[sharedBlock.id])

        vm.attach(botB)
        runCurrent()
        assertTrue(vm.formStates.value.isEmpty())

        botAGate.complete(Result.success(GenUiSubmission(sharedBlock.blockId, "apr-a", "apr:apr-a", "write_external")))
        runCurrent()
        assertTrue(vm.formStates.value.isEmpty())

        vm.submitForm(botB.botId, sharedBlock, mapOf("target" to "prod"))
        runCurrent()
        assertEquals(FormSubmitState.Accepted("apr-b"), vm.formStates.value[sharedBlock.id])

        vm.attach(botA)
        runCurrent()
        assertEquals(FormSubmitState.Accepted("apr-a"), vm.formStates.value[sharedBlock.id])
    }

    @Test
    fun resetConnectionClearsPerBotCacheAndBlocksLateInFlightResponseAcrossHostRoundTrip() = runTest(mainDispatcher) {
        val staleGateA = CompletableDeferred<Result<GenUiSubmission>>()
        val calls = AtomicInteger(0)
        val genUi = object : GenUiRepository {
            override suspend fun submit(botId: String, blockId: String, values: Map<String, String>): Result<GenUiSubmission> {
                val n = calls.incrementAndGet()
                return when (n) {
                    1 -> Result.success(GenUiSubmission(blockId, "apr-host-a", "apr:apr-host-a", "write_external"))
                    2 -> Result.success(GenUiSubmission(blockId, "apr-host-b", "apr:apr-host-b", "write_external"))
                    3 -> withContext(NonCancellable) { staleGateA.await() }
                    4 -> Result.success(GenUiSubmission(blockId, "apr-other", "apr:apr-other", "write_external"))
                    else -> Result.success(GenUiSubmission(blockId, "apr-fresh-a", "apr:apr-fresh-a", "write_external"))
                }
            }
        }
        val vm = makeBotLiveViewModel(genUi)
        val receivedApprovals = mutableListOf<String>()
        val collectJob = launch { vm.submittedApprovals.collect { receivedApprovals += it } }
        val botSameId = sampleBot(botId = "bot-same", displayName = "Shared Bot")
        val blockSameId = formBlock("blk-same")
        val otherBlock = formBlock("blk-other")

        vm.attach(botSameId)
        runCurrent()
        vm.submitForm(botSameId.botId, blockSameId, mapOf("target" to "host-a"))
        runCurrent()
        assertEquals(FormSubmitState.Accepted("apr-host-a"), vm.formStates.value[blockSameId.id])
        assertEquals(listOf("apr-host-a"), receivedApprovals)

        vm.resetConnection()
        runCurrent()
        assertTrue(vm.formStates.value.isEmpty())

        vm.attach(botSameId)
        runCurrent()
        assertTrue(vm.formStates.value.isEmpty())
        vm.submitForm(botSameId.botId, blockSameId, mapOf("target" to "host-b"))
        runCurrent()
        assertEquals(FormSubmitState.Accepted("apr-host-b"), vm.formStates.value[blockSameId.id])
        assertEquals(listOf("apr-host-a", "apr-host-b"), receivedApprovals)

        vm.resetConnection()
        runCurrent()
        vm.attach(botSameId)
        runCurrent()
        vm.submitForm(botSameId.botId, blockSameId, mapOf("target" to "host-a-inflight"))
        runCurrent()
        assertEquals(FormSubmitState.Submitting, vm.formStates.value[blockSameId.id])

        vm.resetConnection()
        runCurrent()
        vm.attach(botSameId)
        runCurrent()
        vm.resetConnection()
        runCurrent()
        vm.attach(botSameId)
        runCurrent()

        vm.submitForm(botSameId.botId, otherBlock, mapOf("target" to "other"))
        runCurrent()
        assertEquals(FormSubmitState.Accepted("apr-other"), vm.formStates.value[otherBlock.id])

        staleGateA.complete(Result.success(GenUiSubmission(blockSameId.blockId, "apr-stale-aba", "apr:apr-stale-aba", "write_external")))
        runCurrent()
        assertEquals(null, vm.formStates.value[blockSameId.id])
        assertEquals(listOf("apr-host-a", "apr-host-b", "apr-other"), receivedApprovals)

        vm.submitForm(botSameId.botId, blockSameId, mapOf("target" to "host-a-fresh"))
        runCurrent()
        assertEquals(FormSubmitState.Accepted("apr-fresh-a"), vm.formStates.value[blockSameId.id])
        assertEquals(listOf("apr-host-a", "apr-host-b", "apr-other", "apr-fresh-a"), receivedApprovals)
        collectJob.cancel()
    }

    @Test
    fun deleteBotCancelsAndDropsLateInFlightSubmitForDeletedBot() = runTest(mainDispatcher) {
        val gate = CompletableDeferred<Result<GenUiSubmission>>()
        val genUi = object : GenUiRepository {
            override suspend fun submit(botId: String, blockId: String, values: Map<String, String>): Result<GenUiSubmission> =
                withContext(NonCancellable) { gate.await() }
        }
        val vm = makeBotLiveViewModel(genUi)
        val receivedApprovals = mutableListOf<String>()
        val collectJob = launch { vm.submittedApprovals.collect { receivedApprovals += it } }
        val bot = sampleBot(botId = "bot-del", displayName = "Deleted Bot")
        val block = formBlock("blk-del")

        vm.attach(bot)
        runCurrent()
        vm.submitForm(bot.botId, block, mapOf("target" to "staging"))
        runCurrent()
        assertEquals(FormSubmitState.Submitting, vm.formStates.value[block.id])

        vm.deleteBot(bot.botId)
        runCurrent()
        assertTrue(vm.formStates.value.isEmpty())

        gate.complete(Result.success(GenUiSubmission(block.blockId, "apr-after-delete", "apr:apr-after-delete", "write_external")))
        runCurrent()
        assertTrue(vm.formStates.value.isEmpty())
        assertTrue(receivedApprovals.isEmpty())
        collectJob.cancel()
    }

    @Test
    fun deleteBotLateSuccessAndFailureAcrossResetConnectionPreserveNewHostSubmitAndState() = runTest(mainDispatcher) {
        val deleteSuccessGateA = CompletableDeferred<Result<Unit>>()
        val deleteFailureGateA = CompletableDeferred<Result<Unit>>()
        val deleteCallIndex = AtomicInteger(0)
        val submitGateB = CompletableDeferred<Result<GenUiSubmission>>()
        val genUi = object : GenUiRepository {
            override suspend fun submit(botId: String, blockId: String, values: Map<String, String>): Result<GenUiSubmission> =
                if (blockId == "blk-host-b") {
                    submitGateB.await()
                } else {
                    Result.success(GenUiSubmission(blockId, "apr-host-b-2", "apr:apr-host-b-2", "write_external"))
                }
        }
        val vm = makeBotLiveViewModel(genUi) {
            val idx = deleteCallIndex.incrementAndGet()
            withContext(NonCancellable) {
                if (idx == 1) deleteSuccessGateA.await() else deleteFailureGateA.await()
            }
        }
        val bot = sampleBot(botId = "bot-same", displayName = "Shared Bot")
        val blockB = formBlock("blk-host-b")
        val blockB2 = formBlock("blk-host-b-2")

        vm.attach(bot)
        runCurrent()
        vm.deleteBot(bot.botId)
        runCurrent()
        assertTrue(vm.state.value.isDeletingBot)

        vm.resetConnection()
        runCurrent()
        val deletedEvents = mutableListOf<String>()
        val effects = mutableListOf<String>()
        val approvals = mutableListOf<String>()
        val c1 = launch { vm.deletedBots.collect { deletedEvents += it } }
        val c2 = launch { vm.messages.collect { effects += it } }
        val c3 = launch { vm.submittedApprovals.collect { approvals += it } }

        vm.attach(bot)
        runCurrent()
        vm.submitForm(bot.botId, blockB, mapOf("target" to "host-b"))
        runCurrent()
        assertEquals(FormSubmitState.Submitting, vm.formStates.value[blockB.id])

        deleteSuccessGateA.complete(Result.success(Unit))
        runCurrent()
        assertEquals("bot-same", vm.state.value.bot?.botId)
        assertEquals(false, vm.state.value.isDeletingBot)
        assertEquals(null, vm.state.value.detailError)
        assertEquals(FormSubmitState.Submitting, vm.formStates.value[blockB.id])
        assertTrue(deletedEvents.isEmpty())
        assertTrue(effects.isEmpty())

        submitGateB.complete(Result.success(GenUiSubmission(blockB.blockId, "apr-host-b", "apr:apr-host-b", "write_external")))
        runCurrent()
        assertEquals(FormSubmitState.Accepted("apr-host-b"), vm.formStates.value[blockB.id])
        assertEquals(listOf("apr-host-b"), approvals)
        effects.clear()

        vm.deleteBot(bot.botId)
        runCurrent()
        vm.resetConnection()
        runCurrent()
        vm.attach(bot)
        runCurrent()
        vm.submitForm(bot.botId, blockB2, mapOf("target" to "host-b-2"))
        runCurrent()
        assertEquals(FormSubmitState.Accepted("apr-host-b-2"), vm.formStates.value[blockB2.id])
        effects.clear()

        deleteFailureGateA.complete(Result.failure(IOException("stale-host-a-delete-error")))
        runCurrent()
        assertEquals("bot-same", vm.state.value.bot?.botId)
        assertEquals(false, vm.state.value.isDeletingBot)
        assertEquals(null, vm.state.value.detailError)
        assertEquals(FormSubmitState.Accepted("apr-host-b-2"), vm.formStates.value[blockB2.id])
        assertTrue(deletedEvents.isEmpty())
        assertTrue(effects.isEmpty())

        c1.cancel()
        c2.cancel()
        c3.cancel()
    }

    @Test
    fun resetConnectionDrainsBufferedSubmittedDeletedAndEffectChannels() = runTest(mainDispatcher) {
        val calls = AtomicInteger(0)
        val genUi = object : GenUiRepository {
            override suspend fun submit(botId: String, blockId: String, values: Map<String, String>): Result<GenUiSubmission> {
                val n = calls.incrementAndGet()
                return Result.success(GenUiSubmission(blockId, "apr-$n", "apr:apr-$n", "write_external"))
            }
        }
        val vm = makeBotLiveViewModel(genUi)
        val bot = sampleBot(botId = "bot-drain", displayName = "Drain Bot")
        val block = formBlock("blk-drain")

        vm.attach(bot)
        runCurrent()
        vm.submitForm(bot.botId, block, mapOf("target" to "old-host"))
        runCurrent()
        vm.deleteBot(bot.botId)
        runCurrent()

        vm.resetConnection()
        runCurrent()

        val approvals = mutableListOf<String>()
        val deleted = mutableListOf<String>()
        val effects = mutableListOf<String>()
        val c1 = launch { vm.submittedApprovals.collect { approvals += it } }
        val c2 = launch { vm.deletedBots.collect { deleted += it } }
        val c3 = launch { vm.messages.collect { effects += it } }
        runCurrent()

        assertTrue(approvals.isEmpty())
        assertTrue(deleted.isEmpty())
        assertTrue(effects.isEmpty())

        vm.attach(bot)
        runCurrent()
        vm.submitForm(bot.botId, block, mapOf("target" to "new-host"))
        runCurrent()
        assertEquals(listOf("apr-2"), approvals)
        assertTrue(deleted.isEmpty())
        assertEquals(listOf("접수했습니다 · 승인 카드로 올라갔습니다"), effects)

        c1.cancel()
        c2.cancel()
        c3.cancel()
    }

    @Test
    @Config(sdk = [34], qualifiers = "w360dp-h1800dp-xhdpi")
    fun botThreadScreenDistinguishesInitial201Duplicate409AndRestartSubmittedStates() {
        val acceptedBlock = formBlock("blk-201")
        val duplicateBlock = formBlock("blk-409")
        val restartBlock = formBlock("blk-restart", status = GenUiStatus.SUBMITTED)
        val live = BotLiveUiState(
            bot = sampleBot(),
            streamState = AgUiStreamState(connectionStatus = AgUiConnectionStatus.LIVE),
            genUiBlocks = persistentListOf(acceptedBlock, duplicateBlock, restartBlock),
        )
        val approvals = persistentListOf(
            pendingApproval("apr-201", "blk-201"),
            pendingApproval("apr-409", "blk-409"),
            pendingApproval("apr-restart", "blk-restart"),
        )
        val openedApprovals = mutableListOf<String>()

        composeRule.setContent {
            AgentFlowTheme(darkTheme = true) {
                Box(modifier = Modifier.width(360.dp).height(1600.dp)) {
                    BotThreadScreen(
                        bot = sampleBot(),
                        live = live,
                        composerStateFlow = MutableStateFlow(BotChatComposerState()),
                        approvals = approvals,
                        inbox = InboxUiState(),
                        nowMs = 1_765_500_000_000L,
                        dispatchInbox = {},
                        formStates = persistentMapOf(
                            acceptedBlock.id to FormSubmitState.Accepted("apr-201"),
                            duplicateBlock.id to FormSubmitState.AlreadySubmitted("이미 보낸 폼입니다 (block_already_submitted)"),
                        ),
                        onSubmitForm = { _, _ -> },
                        onLoadModels = { Result.success(emptyList()) },
                        onSelectModel = {},
                        canToggleMcp = true,
                        onOpenApproval = { openedApprovals += it },
                        onBack = {},
                        scope = MobileScope.MOBILE_STANDARD.wire,
                    )
                }
            }
        }
        composeRule.waitForIdle()

        composeRule.onNodeWithText("보낸 값").assertIsDisplayed()
        composeRule.onNodeWithText("이미 제출된 양식").assertIsDisplayed()
        composeRule.onNodeWithText("제출된 양식").assertIsDisplayed()
        composeRule.onNodeWithText("최초 제출 접수됨 · 승인 대기").assertIsDisplayed()
        composeRule.onNodeWithText("이미 제출됨 · 중복 차단").assertIsDisplayed()
        composeRule.onNodeWithText("제출 기록됨 · 재전송 불가").assertIsDisplayed()
        composeRule.onAllNodesWithText("보내기").assertCountEquals(0)
        composeRule.onAllNodesWithText("제출").assertCountEquals(0)
        composeRule.onAllNodesWithText("승인 카드 열기").assertCountEquals(3)
        composeRule.onAllNodesWithText("승인 카드 열기")[0].assertIsEnabled().performClick()
        composeRule.onAllNodesWithText("승인 카드 열기")[1].assertIsEnabled().performClick()
        composeRule.onAllNodesWithText("승인 카드 열기")[2].assertIsEnabled().performClick()
        assertEquals(listOf("apr-201", "apr-409", "apr-restart"), openedApprovals)
    }

    @Test
    fun botThreadScreenHidesRejectedLocalInputOn409AlreadySubmitted() {
        val dupBlock = formBlock("blk-409-local", initialValue = "prod-rejected-local")
        val live = BotLiveUiState(
            bot = sampleBot(),
            streamState = AgUiStreamState(connectionStatus = AgUiConnectionStatus.LIVE),
            genUiBlocks = persistentListOf(dupBlock),
        )
        val approvals = persistentListOf(pendingApproval("apr-409-local", "blk-409-local"))
        var currentFormStates by mutableStateOf<ImmutableMap<String, FormSubmitState>>(persistentMapOf())

        composeRule.setContent {
            AgentFlowTheme(darkTheme = true) {
                Box(modifier = Modifier.width(360.dp).height(900.dp)) {
                    BotThreadScreen(
                        bot = sampleBot(),
                        live = live,
                        composerStateFlow = MutableStateFlow(BotChatComposerState()),
                        approvals = approvals,
                        inbox = InboxUiState(),
                        nowMs = 1_765_500_000_000L,
                        dispatchInbox = {},
                        formStates = currentFormStates,
                        onSubmitForm = { block, _ ->
                            currentFormStates = persistentMapOf(
                                block.id to FormSubmitState.AlreadySubmitted("이미 보낸 폼입니다 (block_already_submitted)"),
                            )
                        },
                        onLoadModels = { Result.success(emptyList()) },
                        onSelectModel = {},
                        canToggleMcp = true,
                        onOpenApproval = {},
                        onBack = {},
                        scope = MobileScope.MOBILE_STANDARD.wire,
                    )
                }
            }
        }
        composeRule.waitForIdle()

        composeRule.onNodeWithText("제출").assertIsEnabled().performClick()
        composeRule.waitForIdle()

        composeRule.onNodeWithText("이미 제출된 양식").assertIsDisplayed()
        composeRule.onNodeWithText("이미 제출됨 · 중복 차단").assertIsDisplayed()
        composeRule.onAllNodesWithText("prod-rejected-local").assertCountEquals(0)
        composeRule.onAllNodesWithText("보낸 값").assertCountEquals(0)
    }

    @Test
    fun botThreadScreenOpensBottomSheetAfterBotTransitionFromNullAndAcrossBots() {
        val botA = sampleBot(botId = "bot-a", displayName = "Bot A")
        val botB = sampleBot(botId = "bot-b", displayName = "Bot B")
        fun sheetBlock(botName: String) = GenUiGateResult.Allowed(
            id = "genui:blk-sheet",
            botDisplayName = botName,
            kind = GenUiAllowedKind.FORM,
            title = "상세 배포 입력",
            payload = GenUiPayload(
                fields = persistentListOf(
                    GenUiFormField(id = "f1", label = "대상", value = "staging", required = true),
                    GenUiFormField(id = "f2", label = "리전", value = "ap-northeast-2", required = true),
                    GenUiFormField(id = "f3", label = "버전", value = "1.0.0", required = true),
                    GenUiFormField(id = "f4", label = "사유", value = "release", required = true),
                ),
            ),
            blockId = "blk-sheet",
            status = GenUiStatus.OPEN,
            submitLabel = "제출",
        )
        var currentBot by mutableStateOf<BotSummary?>(null)
        var currentLive by mutableStateOf(
            BotLiveUiState(
                bot = null,
                streamState = AgUiStreamState(connectionStatus = AgUiConnectionStatus.LIVE),
                genUiBlocks = persistentListOf(),
            ),
        )

        composeRule.setContent {
            AgentFlowTheme(darkTheme = true) {
                Box(modifier = Modifier.width(360.dp).height(900.dp)) {
                    BotThreadScreen(
                        bot = currentBot,
                        live = currentLive,
                        composerStateFlow = MutableStateFlow(BotChatComposerState()),
                        approvals = persistentListOf(),
                        inbox = InboxUiState(),
                        nowMs = 1_765_500_000_000L,
                        dispatchInbox = {},
                        formStates = persistentMapOf(),
                        onSubmitForm = { _, _ -> },
                        onLoadModels = { Result.success(emptyList()) },
                        onSelectModel = {},
                        canToggleMcp = true,
                        onOpenApproval = {},
                        onBack = {},
                        scope = MobileScope.MOBILE_STANDARD.wire,
                    )
                }
            }
        }
        composeRule.waitForIdle()

        composeRule.runOnIdle {
            currentBot = botA
            currentLive = BotLiveUiState(
                bot = botA,
                streamState = AgUiStreamState(connectionStatus = AgUiConnectionStatus.LIVE),
                genUiBlocks = persistentListOf(sheetBlock(botA.displayName)),
            )
        }
        composeRule.waitForIdle()
        composeRule.onAllNodesWithText("보내면 승인 카드로 올라갑니다").assertCountEquals(0)
        composeRule.onNodeWithText("4개 항목 · 4개 채움").performClick()
        composeRule.waitForIdle()
        composeRule.onNodeWithText("보내면 승인 카드로 올라갑니다").assertIsDisplayed()
        composeRule.onAllNodesWithText("Bot A 봇이 그린 화면").assertCountEquals(2)

        composeRule.runOnIdle {
            currentBot = botB
            currentLive = BotLiveUiState(
                bot = botB,
                streamState = AgUiStreamState(connectionStatus = AgUiConnectionStatus.LIVE),
                genUiBlocks = persistentListOf(sheetBlock(botB.displayName)),
            )
        }
        composeRule.waitForIdle()
        composeRule.onAllNodesWithText("보내면 승인 카드로 올라갑니다").assertCountEquals(0)
        composeRule.onNodeWithText("4개 항목 · 4개 채움").performClick()
        composeRule.waitForIdle()
        composeRule.onNodeWithText("보내면 승인 카드로 올라갑니다").assertIsDisplayed()
        composeRule.onAllNodesWithText("Bot B 봇이 그린 화면").assertCountEquals(2)
    }

    @Test
    fun realServerOrLoopbackHttpJourneyDecodes201Separates409AndMatchesC17ApprovalList() {
        val liveUrl = System.getenv("AF_LIVE_GENUI_BASE_URL")?.trim()?.takeIf { it.isNotEmpty() }
        val liveToken = System.getenv("AF_LIVE_GENUI_TOKEN")?.trim()?.takeIf { it.isNotEmpty() }
        val liveBotId = System.getenv("AF_LIVE_GENUI_BOT_ID")?.trim()?.takeIf { it.isNotEmpty() } ?: "bot-c13a"
        val liveBlockId = System.getenv("AF_LIVE_GENUI_BLOCK_ID")?.trim()?.takeIf { it.isNotEmpty() } ?: "blk-c13a-live"
        val mockServer = if (liveUrl == null) MockWebServer() else null
        val validToken = liveToken ?: "local_c13a_token"
        val serverSubmits = AtomicInteger(0)
        if (mockServer != null) {
            mockServer.dispatcher = object : Dispatcher() {
                override fun dispatch(request: RecordedRequest): MockResponse {
                    if (request.getHeader("Authorization") != "Bearer $validToken") {
                        return MockResponse().setResponseCode(401).setBody("""{"error":{"code":"unauthorized","message":"bad token"}}""")
                    }
                    return when (request.path) {
                        "/api/bots/$liveBotId/genui/$liveBlockId/submit" -> {
                            val count = serverSubmits.incrementAndGet()
                            if (count == 1) {
                                MockResponse().setResponseCode(201).setBody(
                                    """
                                    {
                                      "blockId": "$liveBlockId",
                                      "approvalId": "apr-live-1",
                                      "cardId": "apr:apr-live-1",
                                      "runId": "run-live-1",
                                      "actionClass": "write_external",
                                      "payloadSha256": "${"b".repeat(64)}",
                                      "policyEpoch": 1,
                                      "expiresAt": 1765588000000,
                                      "values": {"target": "staging"}
                                    }
                                    """.trimIndent(),
                                )
                            } else {
                                MockResponse().setResponseCode(409).setBody(
                                    """{"error":{"code":"block_already_submitted","message":"GenUI block already submitted"}}""",
                                )
                            }
                        }
                        "/api/bots/approvals" -> MockResponse().setResponseCode(200).setBody(
                            """
                            {
                              "approvals": [
                                {
                                  "approvalId": "apr-live-1",
                                  "cardId": "apr:apr-live-1",
                                  "botId": "$liveBotId",
                                  "botName": "Ops Bot",
                                  "runId": "run-live-1",
                                  "actionId": "genui:$liveBlockId",
                                  "actionClass": "write_external",
                                  "status": "pending",
                                  "payloadSha256": "${"b".repeat(64)}",
                                  "policyEpoch": 1,
                                  "createdAt": 1765500000000,
                                  "expiresAt": 1765588000000
                                }
                              ],
                              "cards": []
                            }
                            """.trimIndent(),
                        )
                        else -> MockResponse().setResponseCode(404)
                    }
                }
            }
            mockServer.start()
        }

        try {
            val baseUrl = (liveUrl ?: mockServer!!.url("/").toString()).trimEnd('/') + "/"
            val httpCodes = mutableListOf<Int>()
            val client = OkHttpClient.Builder()
                .addInterceptor { chain ->
                    val req = chain.request().newBuilder()
                        .header("Authorization", "Bearer $validToken")
                        .build()
                    val resp = chain.proceed(req)
                    httpCodes += resp.code
                    resp
                }
                .build()
            val api = NetworkModule.provideApiService(
                NetworkModule.provideRetrofit(client, NetworkModule.provideJson())
                    .newBuilder()
                    .baseUrl(baseUrl)
                    .build(),
            )
            val hostRepo = object : HostConnectionRepository {
                private val profile = HostProfile(
                    id = "live-c13a",
                    displayName = "live-host",
                    baseUrl = baseUrl.trimEnd('/'),
                    transportKind = TailscaleTransportKind.TAILSCALE_MAGIC_DNS,
                    scope = "mobile:standard",
                    isActive = true,
                )
                override val profiles: StateFlow<List<HostProfile>> = MutableStateFlow(listOf(profile))
                override val activeProfile: StateFlow<HostProfile?> = MutableStateFlow(profile)
                override val vpnState: StateFlow<VpnTransportState> = MutableStateFlow(VpnTransportState())
                override suspend fun saveAndActivateProfile(profile: HostProfile, bearerToken: String?) = Unit
                override suspend fun switchActiveHost(profileId: String): HostProfile? = profile
                override suspend fun removeProfile(profileId: String) = Unit
                override suspend fun pairFromPayload(payload: PairingPayload, deviceLabel: String) = Result.success(profile)
                override suspend fun probeHost(baseUrl: String, bearerToken: String?) = HostProbeResult(reachable = true)
                override suspend fun activeBearerToken(): String = validToken
                override suspend fun previewHost(baseUrl: String) = HostPreview()
                override suspend fun signOutActiveDevice(): Result<Unit> = Result.success(Unit)
            }

            val repo = GenUiRepositoryImpl(hostRepo, api)
            val first = runBlocking { repo.submit(liveBotId, liveBlockId, mapOf("target" to "staging")) }.getOrThrow()
            assertTrue(first.approvalId.isNotBlank())
            assertEquals("apr:${first.approvalId}", first.cardId)

            val otherDevice = GenUiRepositoryImpl(hostRepo, api)
            val dupError = runBlocking { otherDevice.submit(liveBotId, liveBlockId, mapOf("target" to "staging")) }.exceptionOrNull()
            assertTrue(dupError is GenUiAlreadySubmittedException)
            assertEquals("block_already_submitted", (dupError as GenUiAlreadySubmittedException).errorCode)

            val approvalsResp = runBlocking { api.getBotApprovals() }
            assertEquals(200, approvalsResp.code())
            val approvalsBody = approvalsResp.body()!!
            val cardsById = approvalsBody.cards.associateBy { it.approvalId }
            val approvals = approvalsBody.approvals.map { dto -> DeskMappers.mapApproval(dto, cardsById[dto.approvalId]) }
            val matchingApprovals = approvals.filter { it.actionId == "genui:$liveBlockId" }
            assertEquals(1, matchingApprovals.size)
            assertEquals(first.approvalId, matchingApprovals.single().approvalId)
            assertEquals(listOf(201, 409, 200), httpCodes)

            val evidencePath = System.getenv("AF_LIVE_GENUI_EVIDENCE_PATH")
            if (!evidencePath.isNullOrBlank()) {
                val receipt = """{"mode":"${if (liveUrl != null) "real_server" else "loopback"}","baseUrl":"$baseUrl","botId":"$liveBotId","blockId":"$liveBlockId","approvalId":"${first.approvalId}","httpCodes":$httpCodes,"matchingPendingApprovals":${matchingApprovals.size},"duplicateCode":"${dupError.errorCode}"}"""
                File(evidencePath).apply {
                    parentFile?.mkdirs()
                    writeText(receipt)
                }
            }
        } finally {
            mockServer?.shutdown()
        }
    }
}
