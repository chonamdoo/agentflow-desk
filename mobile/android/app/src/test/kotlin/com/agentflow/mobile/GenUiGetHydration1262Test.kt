package com.agentflow.mobile

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.width
import androidx.compose.ui.Modifier
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.agui.AgUiActivity
import com.agentflow.mobile.core.agui.AgUiConnectionStatus
import com.agentflow.mobile.core.agui.AgUiEvent
import com.agentflow.mobile.core.agui.AgUiStreamSignal
import com.agentflow.mobile.core.agui.AgUiStreamState
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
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
import com.agentflow.mobile.core.model.ChatModelOption
import com.agentflow.mobile.core.model.ConnectorHealthSummary
import com.agentflow.mobile.core.model.GenUiAllowedKind
import com.agentflow.mobile.core.model.GenUiFormPlacement
import com.agentflow.mobile.core.model.GenUiGateResult
import com.agentflow.mobile.core.model.GenUiLayout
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
import com.agentflow.mobile.domain.usecase.GenUiActivityMapper
import com.agentflow.mobile.domain.usecase.ObserveBotLiveRunUseCase
import com.agentflow.mobile.ui.screens.BotThreadScreen
import com.agentflow.mobile.viewmodel.BotLiveViewModel
import java.io.IOException
import java.util.concurrent.atomic.AtomicInteger
import kotlinx.collections.immutable.persistentListOf
import kotlinx.collections.immutable.persistentMapOf
import kotlinx.collections.immutable.toImmutableList
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.flowOf
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.advanceUntilIdle
import kotlinx.coroutines.test.resetMain
import kotlinx.coroutines.test.runTest
import kotlinx.coroutines.test.setMain
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.jsonObject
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
class GenUiGetHydration1262Test {
    private val mainDispatcher = StandardTestDispatcher()
    private val json = Json { ignoreUnknownKeys = true; isLenient = true }

    @Before
    fun setUp() {
        Dispatchers.setMain(mainDispatcher)
    }

    @After
    fun tearDown() {
        Dispatchers.resetMain()
    }

    private fun sampleBot(id: String, name: String = "Ops Bot") = BotSummary(
        botId = id,
        slug = "ops-$id",
        displayName = name,
        role = "C13A",
        cardState = CardState.IDLE,
        characterState = BotCharacterState.IDLE,
        hueSlot = AgentHueSlot.SLOT_1,
        policyEpoch = 1,
        activeRunId = null,
        stateRaw = "active",
    )

    private fun parseObj(raw: String): JsonObject = json.parseToJsonElement(raw).jsonObject

    private fun fakeHostRepo(baseUrl: String, scope: String = MobileScope.MOBILE_STANDARD.wire): HostConnectionRepository {
        val profile = HostProfile(
            id = "host-1",
            displayName = "Desk",
            baseUrl = baseUrl.trimEnd('/'),
            transportKind = TailscaleTransportKind.TAILSCALE_MAGIC_DNS,
            scope = scope,
            isActive = true,
        )
        return object : HostConnectionRepository {
            override val profiles: StateFlow<List<HostProfile>> = MutableStateFlow(listOf(profile))
            override val activeProfile: StateFlow<HostProfile?> = MutableStateFlow(profile)
            override val vpnState: StateFlow<VpnTransportState> = MutableStateFlow(VpnTransportState())
            override suspend fun saveAndActivateProfile(profile: HostProfile, bearerToken: String?) = Unit
            override suspend fun switchActiveHost(profileId: String): HostProfile? = profile
            override suspend fun removeProfile(profileId: String) = Unit
            override suspend fun pairFromPayload(payload: PairingPayload, deviceLabel: String) = Result.success(profile)
            override suspend fun probeHost(baseUrl: String, bearerToken: String?) = HostProbeResult(reachable = true)
            override suspend fun activeBearerToken(): String = "tok"
            override suspend fun previewHost(baseUrl: String) = HostPreview()
            override suspend fun signOutActiveDevice(): Result<Unit> = Result.success(Unit)
        }
    }

    @Test
    fun repositoryLoadBlocksDecodesBothFormatsFiltersForeignBotAndZeroPostsOn401And403() {
        val server = MockWebServer()
        val postCount = AtomicInteger(0)
        var nextStatus = 200
        server.dispatcher = object : Dispatcher() {
            override fun dispatch(request: RecordedRequest): MockResponse {
                if (request.method == "POST") postCount.incrementAndGet()
                return when (nextStatus) {
                    401 -> MockResponse().setResponseCode(401).setBody("""{"error":{"code":"unauthorized"}}""")
                    403 -> MockResponse().setResponseCode(403).setBody("""{"error":{"code":"forbidden"}}""")
                    else -> MockResponse().setResponseCode(200).setBody(
                        """
                        {
                          "blocks": [
                            {
                              "blockId": "blk-inline",
                              "botId": "bot-a",
                              "kind": "form",
                              "title": "인라인 배포 폼",
                              "status": "open",
                              "fields": [
                                {"id": "target", "label": "Target", "required": true, "value": "staging"}
                              ]
                            },
                            {
                              "blockId": "blk-sheet",
                              "botId": "bot-a",
                              "kind": "form",
                              "title": "시트 배포 폼",
                              "status": "submitted",
                              "approvalId": "apr-sheet-1",
                              "fields": [
                                {"id": "f1", "label": "F1", "value": "v1"},
                                {"id": "f2", "label": "F2", "value": "v2"},
                                {"id": "f3", "label": "F3", "value": "v3"},
                                {"id": "f4", "label": "F4", "value": "v4"}
                              ]
                            },
                            {
                              "blockId": "blk-a2ui",
                              "botId": "bot-a",
                              "status": "open",
                              "title": "A2UI 양식",
                              "a2ui": {
                                "surfaceId": "blk-a2ui",
                                "root": "root",
                                "components": [
                                  {"id": "root", "component": "Card", "child": "col"},
                                  {"id": "col", "component": "Column", "children": ["t_title", "f_env"]},
                                  {"id": "t_title", "component": "Text", "text": "A2UI 양식"},
                                  {"id": "f_env", "component": "TextField", "label": "환경", "value": "prod"}
                                ]
                              }
                            },
                            {
                              "blockId": "blk-foreign",
                              "botId": "bot-b",
                              "kind": "form",
                              "title": "타 봇 양식",
                              "status": "open",
                              "fields": [{"id": "x", "label": "X", "value": "1"}]
                            }
                          ]
                        }
                        """.trimIndent(),
                    )
                }
            }
        }
        server.start()
        try {
            val baseUrl = server.url("/").toString()
            val api = NetworkModule.provideApiService(
                NetworkModule.provideRetrofit(OkHttpClient(), NetworkModule.provideJson())
                    .newBuilder()
                    .baseUrl(baseUrl)
                    .build(),
            )
            val repo = GenUiRepositoryImpl(fakeHostRepo(baseUrl), api)

            val loaded = runBlocking { repo.loadBlocks("bot-a") }.getOrThrow()
            assertEquals(listOf("blk-inline", "blk-sheet", "blk-a2ui"), loaded.map { it["blockId"].toString().trim('"') })
            val evaluated = GenUiActivityMapper.evaluateStoredBlocks("Ops Bot", loaded)
                .filterIsInstance<GenUiGateResult.Allowed>()
            assertEquals(3, evaluated.size)
            val inline = evaluated.first { it.blockId == "blk-inline" }
            assertEquals(GenUiAllowedKind.FORM, inline.kind)
            assertEquals(1, inline.payload.fields.size)
            assertEquals("staging", inline.payload.fields.single().value)
            assertEquals(GenUiFormPlacement.INLINE_WITH_KEYBOARD_BAR, GenUiLayout.formPlacement(inline.payload.fields.size))

            val sheet = evaluated.first { it.blockId == "blk-sheet" }
            assertTrue(sheet.isSubmitted)
            assertEquals("apr-sheet-1", sheet.approvalId)
            assertEquals(GenUiFormPlacement.BOTTOM_SHEET, GenUiLayout.formPlacement(sheet.payload.fields.size))

            val a2ui = evaluated.first { it.blockId == "blk-a2ui" }
            assertEquals(GenUiAllowedKind.FORM, a2ui.kind)
            assertEquals(1, a2ui.payload.fields.size)

            nextStatus = 401
            val err401 = runBlocking { repo.loadBlocks("bot-a") }.exceptionOrNull()
            assertTrue(err401 is UnauthorizedSessionException)

            nextStatus = 403
            val err403 = runBlocking { repo.loadBlocks("bot-a") }.exceptionOrNull()
            assertTrue(err403 is SecurityException)

            assertEquals(0, postCount.get())
        } finally {
            server.shutdown()
        }
    }

    @Test
    fun monotonicMergeNeverRegressesSubmittedToOpenAndIsolatesConversation() {
        val submitted = GenUiActivityMapper.evaluateStoredBlocks(
            "Ops",
            listOf(
                parseObj("""{"blockId":"b1","kind":"form","title":"배포","status":"submitted","approvalId":"apr-9","conversationId":"conv-1","fields":[{"id":"t","label":"T","value":"prod"}]}"""),
            ),
        )
        val staleOpenAndForeignConv = GenUiActivityMapper.evaluateStoredBlocks(
            "Ops",
            listOf(
                parseObj("""{"blockId":"b1","kind":"form","title":"배포","status":"open","conversationId":"conv-1","fields":[{"id":"t","label":"T","value":"prod"}]}"""),
                parseObj("""{"blockId":"b1","kind":"approval_button","title":"위조","conversationId":"conv-1"}"""),
                parseObj("""{"blockId":"b2","kind":"form","title":"다른 대화","status":"open","conversationId":"conv-2","fields":[{"id":"t","label":"T","value":"dev"}]}"""),
                parseObj("""{"blockId":"b_deg","kind":"approval_button","title":"다른 대화 강등","conversationId":"conv-2"}"""),
                parseObj("""{"blockId":"b3","kind":"form","title":"전역","status":"open","fields":[{"id":"t","label":"T","value":"all"}]}"""),
            ),
        )

        val mergedAll = GenUiActivityMapper.mergeMonotonic(
            existing = submitted,
            incoming = staleOpenAndForeignConv,
            activeConversationId = "conv-1",
        )
        assertEquals(2, mergedAll.size)
        val merged = mergedAll.filterIsInstance<GenUiGateResult.Allowed>()
        assertEquals(listOf("b1", "b3"), merged.map { it.blockId })
        val b1 = merged.first { it.blockId == "b1" }
        assertTrue(b1.isSubmitted)
        assertEquals(GenUiStatus.SUBMITTED, b1.status)
        assertEquals("apr-9", b1.approvalId)
    }

    @Test
    fun viewModelDropsLateResponseAcrossBotSwitchHostResetAndRevocationWithZeroPosts() = runTest {
        val botADeferred = CompletableDeferred<Result<List<JsonObject>>>()
        val botBBlocks = listOf(
            parseObj("""{"blockId":"blk-b","botId":"bot-b","kind":"form","title":"Bot B 폼","status":"open","fields":[{"id":"t","label":"T","value":"b"}]}"""),
        )
        val postCount = AtomicInteger(0)
        var failWith: Throwable? = null
        val sseFlow = MutableSharedFlow<AgUiStreamSignal>(extraBufferCapacity = 8)

        val genUiRepo = object : GenUiRepository {
            override suspend fun loadBlocks(botId: String): Result<List<JsonObject>> {
                failWith?.let { return Result.failure(it) }
                return when (botId) {
                    "bot-a" -> botADeferred.await()
                    "bot-b" -> Result.success(botBBlocks)
                    else -> Result.success(emptyList())
                }
            }

            override suspend fun submit(botId: String, blockId: String, values: Map<String, String>): Result<GenUiSubmission> {
                postCount.incrementAndGet()
                return Result.success(GenUiSubmission(blockId, "apr-1", "apr:apr-1", "write_external"))
            }
        }
        val streamRepo = object : BotStreamRepository {
            override fun observeBotStream(botId: String, runId: String?): Flow<AgUiStreamSignal> = sseFlow
        }
        val chatRepo = object : TestBotChatRepository {
            override suspend fun loadMessages(botId: String, conversationId: String?) =
                Result.success(BotChatThread(conversationId = "conv-$botId"))
            override suspend fun sendMessage(botId: String, prompt: String, conversationId: String?, selection: ChatModelOption?) =
                Result.success(BotChatSendResult())
        }
        val vm = BotLiveViewModel(
            observeBotLiveRun = ObserveBotLiveRunUseCase(streamRepo),
            genUi = genUiRepo,
            botChat = chatRepo,
            botBrowser = UnusedBotBrowserRepository,
            botOperations = UnusedBotOperationsRepository,
            deskRealtime = UnusedDeskRealtimeRepository,
        )

        vm.attach(sampleBot("bot-a", "Bot A"))
        advanceUntilIdle()
        vm.attach(sampleBot("bot-b", "Bot B"))
        advanceUntilIdle()

        botADeferred.complete(
            Result.success(
                listOf(parseObj("""{"blockId":"blk-a-late","botId":"bot-a","kind":"form","title":"지연","status":"open","fields":[{"id":"t","label":"T"}]}""")),
            ),
        )
        advanceUntilIdle()

        val blocksOnB = vm.state.value.genUiBlocks.filterIsInstance<GenUiGateResult.Allowed>()
        assertEquals(listOf("blk-b"), blocksOnB.map { it.blockId })

        failWith = IOException("offline")
        vm.refreshHistory("bot-b")
        advanceUntilIdle()
        assertEquals(listOf("blk-b"), vm.state.value.genUiBlocks.filterIsInstance<GenUiGateResult.Allowed>().map { it.blockId })

        failWith = UnauthorizedSessionException()
        vm.refreshHistory("bot-b")
        advanceUntilIdle()
        assertTrue(vm.state.value.genUiBlocks.isEmpty())

        vm.resetConnection()
        advanceUntilIdle()
        assertTrue(vm.state.value.genUiBlocks.isEmpty())
        assertTrue(vm.formStates.value.isEmpty())
        assertEquals(0, postCount.get())
    }

    @Test
    fun sseStaleOpenEventNeverRegressesHydratedSubmittedBlock() = runTest {
        val sseFlow = MutableSharedFlow<AgUiStreamSignal>(extraBufferCapacity = 8)
        val genUiRepo = object : GenUiRepository {
            override suspend fun loadBlocks(botId: String): Result<List<JsonObject>> = Result.success(
                listOf(
                    parseObj("""{"blockId":"blk-1","botId":"bot-a","kind":"form","title":"배포","status":"submitted","approvalId":"apr-77","fields":[{"id":"t","label":"T","value":"prod"}]}"""),
                ),
            )
            override suspend fun submit(botId: String, blockId: String, values: Map<String, String>): Result<GenUiSubmission> =
                Result.failure(AssertionError("submit must not be called"))
        }
        val streamRepo = object : BotStreamRepository {
            override fun observeBotStream(botId: String, runId: String?): Flow<AgUiStreamSignal> = sseFlow
        }
        val chatRepo = object : TestBotChatRepository {
            override suspend fun loadMessages(botId: String, conversationId: String?) = Result.success(BotChatThread())
            override suspend fun sendMessage(botId: String, prompt: String, conversationId: String?, selection: ChatModelOption?) =
                Result.success(BotChatSendResult())
        }
        val vm = BotLiveViewModel(
            observeBotLiveRun = ObserveBotLiveRunUseCase(streamRepo),
            genUi = genUiRepo,
            botChat = chatRepo,
            botBrowser = UnusedBotBrowserRepository,
            botOperations = UnusedBotOperationsRepository,
            deskRealtime = UnusedDeskRealtimeRepository,
        )
        vm.attach(sampleBot("bot-a"))
        advanceUntilIdle()

        val initial = vm.state.value.genUiBlocks.filterIsInstance<GenUiGateResult.Allowed>().single()
        assertTrue(initial.isSubmitted)
        assertEquals("apr-77", initial.approvalId)

        sseFlow.emit(AgUiStreamSignal.ConnectionChanged(AgUiConnectionStatus.LIVE))
        sseFlow.emit(
            AgUiStreamSignal.EventReceived(
                AgUiEvent.ActivitySnapshot(
                    messageId = "genui:blk-1",
                    activityType = GenUiActivityMapper.ACTIVITY_TYPE,
                    content = parseObj("""{"blockId":"blk-1","kind":"form","title":"배포","status":"open","fields":[{"id":"t","label":"T","value":"prod"}]}"""),
                    replace = true,
                    timestamp = 100L,
                ),
            ),
        )
        advanceUntilIdle()

        val afterSse = vm.state.value.genUiBlocks.filterIsInstance<GenUiGateResult.Allowed>().single()
        assertTrue(afterSse.isSubmitted)
        assertEquals("apr-77", afterSse.approvalId)
    }

    @Test
    fun streamResetNeverReopensAClosedCardFromTheCachedCopy() = runTest {
        val raw = """{"blockId":"blk-1","botId":"bot-a","kind":"form","title":"배포","status":"open","fields":[{"id":"t","label":"T","value":"prod"}]}"""
        val postCount = AtomicInteger(0)
        val sseFlow = MutableSharedFlow<AgUiStreamSignal>(extraBufferCapacity = 8)
        val genUiRepo = object : GenUiRepository {
            override suspend fun loadBlocks(botId: String): Result<List<JsonObject>> = Result.success(listOf(parseObj(raw)))
            override suspend fun submit(botId: String, blockId: String, values: Map<String, String>): Result<GenUiSubmission> {
                postCount.incrementAndGet()
                return Result.failure(AssertionError("submit must not be called"))
            }
        }
        val streamRepo = object : BotStreamRepository {
            override fun observeBotStream(botId: String, runId: String?): Flow<AgUiStreamSignal> = sseFlow
        }
        val chatRepo = object : TestBotChatRepository {
            override suspend fun loadMessages(botId: String, conversationId: String?) = Result.success(BotChatThread())
            override suspend fun sendMessage(botId: String, prompt: String, conversationId: String?, selection: ChatModelOption?) =
                Result.success(BotChatSendResult())
        }
        val vm = BotLiveViewModel(
            observeBotLiveRun = ObserveBotLiveRunUseCase(streamRepo),
            genUi = genUiRepo,
            botChat = chatRepo,
            botBrowser = UnusedBotBrowserRepository,
            botOperations = UnusedBotOperationsRepository,
            deskRealtime = UnusedDeskRealtimeRepository,
        )
        vm.attach(sampleBot("bot-a"))
        advanceUntilIdle()
        fun allowed() = vm.state.value.genUiBlocks.filterIsInstance<GenUiGateResult.Allowed>()
        assertTrue(allowed().single().isOpen)

        fun snapshot(extra: String, replace: Boolean, timestamp: Long) = AgUiEvent.ActivitySnapshot(
            messageId = "genui:blk-1",
            activityType = GenUiActivityMapper.ACTIVITY_TYPE,
            content = parseObj(raw.dropLast(1) + extra + "}"),
            replace = replace,
            timestamp = timestamp,
            botId = "bot-a",
        )
        val events = listOf(
            snapshot(",\"messages\":[]", replace = true, timestamp = 100L),
            AgUiEvent.StateSnapshot(JsonObject(emptyMap()), 101L),
            snapshot("", replace = false, timestamp = 102L),
        )
        for (event in events) {
            sseFlow.emit(AgUiStreamSignal.EventReceived(event))
            advanceUntilIdle()
            assertTrue("$event", allowed().isEmpty())
            assertEquals("$event", 1, vm.state.value.genUiBlocks.size)
        }
        assertEquals(0, postCount.get())

        vm.refreshHistory("bot-a")
        advanceUntilIdle()
        assertTrue(allowed().single().isOpen)
    }

    @Test
    fun aSentFormIsNeverSentAgainFromAnotherMessageOrAfterAReset() = runTest {
        fun raw(blockId: String) =
            """{"blockId":"$blockId","botId":"bot-a","kind":"form","title":"배포","status":"open","fields":[{"id":"t","label":"T","value":"prod"}]}"""
        val posted = mutableListOf<String>()
        val submitGate = CompletableDeferred<Unit>()
        val sseFlow = MutableSharedFlow<AgUiStreamSignal>(extraBufferCapacity = 8)
        val genUiRepo = object : GenUiRepository {
            override suspend fun loadBlocks(botId: String): Result<List<JsonObject>> = Result.success(listOf(parseObj(raw("blk-1"))))
            override suspend fun submit(botId: String, blockId: String, values: Map<String, String>): Result<GenUiSubmission> {
                posted += blockId
                submitGate.await()
                return Result.success(GenUiSubmission(blockId, "apr-$blockId", "apr:apr-$blockId", "write_external"))
            }
        }
        val streamRepo = object : BotStreamRepository {
            override fun observeBotStream(botId: String, runId: String?): Flow<AgUiStreamSignal> = sseFlow
        }
        val chatRepo = object : TestBotChatRepository {
            override suspend fun loadMessages(botId: String, conversationId: String?) = Result.success(BotChatThread())
            override suspend fun sendMessage(botId: String, prompt: String, conversationId: String?, selection: ChatModelOption?) =
                Result.success(BotChatSendResult())
        }
        val vm = BotLiveViewModel(
            observeBotLiveRun = ObserveBotLiveRunUseCase(streamRepo),
            genUi = genUiRepo,
            botChat = chatRepo,
            botBrowser = UnusedBotBrowserRepository,
            botOperations = UnusedBotOperationsRepository,
            deskRealtime = UnusedDeskRealtimeRepository,
        )
        vm.attach(sampleBot("bot-a"))
        advanceUntilIdle()

        fun shown(blockId: String) =
            vm.state.value.genUiBlocks.filterIsInstance<GenUiGateResult.Allowed>().single { it.blockId == blockId }
        fun snapshot(messageId: String, blockId: String, timestamp: Long) = AgUiEvent.ActivitySnapshot(
            messageId = messageId,
            activityType = GenUiActivityMapper.ACTIVITY_TYPE,
            content = parseObj(raw(blockId)),
            replace = true,
            timestamp = timestamp,
            botId = "bot-a",
        )
        suspend fun receive(event: AgUiEvent) {
            sseFlow.emit(AgUiStreamSignal.EventReceived(event))
            advanceUntilIdle()
        }

        receive(snapshot("genui:msg-1", "blk-1", 100L))
        vm.submitForm("bot-a", shown("blk-1"), mapOf("t" to "v"))
        advanceUntilIdle()
        assertEquals(listOf("blk-1"), posted)

        receive(snapshot("genui:msg-2", "blk-1", 101L))
        assertEquals(FormSubmitState.Submitting, vm.formStates.value[shown("blk-1").id])
        vm.submitForm("bot-a", shown("blk-1"), mapOf("t" to "v"))
        advanceUntilIdle()
        assertEquals(listOf("blk-1"), posted)

        submitGate.complete(Unit)
        advanceUntilIdle()
        val replays = listOf(
            AgUiEvent.StateSnapshot(JsonObject(emptyMap()), 102L),
            snapshot("genui:msg-3", "blk-1", 103L),
        )
        for (event in replays) {
            receive(event)
            assertEquals("$event", FormSubmitState.Accepted("apr-blk-1"), vm.formStates.value[shown("blk-1").id])
            vm.submitForm("bot-a", shown("blk-1"), mapOf("t" to "v"))
            advanceUntilIdle()
            assertEquals("$event", listOf("blk-1"), posted)
        }

        receive(AgUiEvent.StateSnapshot(JsonObject(emptyMap()), 104L))
        receive(snapshot("genui:msg-1", "blk-2", 105L))
        assertEquals(null, vm.formStates.value[shown("blk-2").id])
        vm.submitForm("bot-a", shown("blk-2"), mapOf("t" to "v"))
        advanceUntilIdle()
        assertEquals(listOf("blk-1", "blk-2"), posted)
    }

    @Test
    fun terminalFourAndUnknownStatusesBlockEditingSubmitAndClosedToOpenRegression() = runTest {
        val statuses = listOf(
            GenUiStatus.DISMISSED,
            GenUiStatus.CLOSED,
            GenUiStatus.EXPIRED,
            GenUiStatus.CANCELLED,
            "archived",
            "",
        )
        val rawBlocks = statuses.mapIndexed { idx, status ->
            parseObj("""{"blockId":"blk-$idx","botId":"bot-a","kind":"form","title":"종료 $idx","status":"$status","fields":[{"id":"t","label":"T","value":"v"}]}""")
        }
        val evaluated = GenUiActivityMapper.evaluateStoredBlocks("Ops", rawBlocks)
            .filterIsInstance<GenUiGateResult.Allowed>()
        assertEquals(statuses.size, evaluated.size)
        evaluated.forEach { block ->
            assertEquals(false, block.isOpen)
        }
        assertEquals(4, evaluated.count { it.isTerminal })

        val postCount = AtomicInteger(0)
        val sseFlow = MutableSharedFlow<AgUiStreamSignal>(extraBufferCapacity = 8)
        val genUiRepo = object : GenUiRepository {
            override suspend fun loadBlocks(botId: String): Result<List<JsonObject>> = Result.success(rawBlocks)
            override suspend fun submit(botId: String, blockId: String, values: Map<String, String>): Result<GenUiSubmission> {
                postCount.incrementAndGet()
                return Result.success(GenUiSubmission(blockId, "apr-x", "apr:apr-x", "write_external"))
            }
        }
        val streamRepo = object : BotStreamRepository {
            override fun observeBotStream(botId: String, runId: String?): Flow<AgUiStreamSignal> = sseFlow
        }
        val chatRepo = object : TestBotChatRepository {
            override suspend fun loadMessages(botId: String, conversationId: String?) = Result.success(BotChatThread())
            override suspend fun sendMessage(botId: String, prompt: String, conversationId: String?, selection: ChatModelOption?) =
                Result.success(BotChatSendResult())
        }
        val vm = BotLiveViewModel(
            observeBotLiveRun = ObserveBotLiveRunUseCase(streamRepo),
            genUi = genUiRepo,
            botChat = chatRepo,
            botBrowser = UnusedBotBrowserRepository,
            botOperations = UnusedBotOperationsRepository,
            deskRealtime = UnusedDeskRealtimeRepository,
        )
        vm.attach(sampleBot("bot-a"))
        advanceUntilIdle()

        evaluated.forEach { block ->
            vm.submitForm("bot-a", block, mapOf("t" to "v"))
        }
        advanceUntilIdle()
        assertEquals(0, postCount.get())
        assertTrue(vm.formStates.value.isEmpty())

        sseFlow.emit(
            AgUiStreamSignal.EventReceived(
                AgUiEvent.ActivitySnapshot(
                    messageId = "genui:blk-1",
                    activityType = GenUiActivityMapper.ACTIVITY_TYPE,
                    content = parseObj("""{"blockId":"blk-1","kind":"form","title":"종료 1","status":"open","fields":[{"id":"t","label":"T","value":"v"}]}"""),
                    replace = true,
                    timestamp = 50L,
                ),
            ),
        )
        advanceUntilIdle()
        val closedBlock = vm.state.value.genUiBlocks.filterIsInstance<GenUiGateResult.Allowed>().first { it.blockId == "blk-1" }
        assertEquals(GenUiStatus.CLOSED, closedBlock.status)
        assertEquals(false, closedBlock.isOpen)
    }

    @Test
    fun authFailure401And403SuppressCachedSseAcrossSubsequentSignalsUntilFreshGetRecovery() = runTest {
        val sseFlow = MutableSharedFlow<AgUiStreamSignal>(extraBufferCapacity = 16)
        val postCount = AtomicInteger(0)
        var nextLoadResult: Result<List<JsonObject>> = Result.success(emptyList())

        val genUiRepo = object : GenUiRepository {
            override suspend fun loadBlocks(botId: String): Result<List<JsonObject>> = nextLoadResult
            override suspend fun submit(botId: String, blockId: String, values: Map<String, String>): Result<GenUiSubmission> {
                postCount.incrementAndGet()
                return Result.success(GenUiSubmission(blockId, "apr-x", "apr:apr-x", "write_external"))
            }
        }
        val streamRepo = object : BotStreamRepository {
            override fun observeBotStream(botId: String, runId: String?): Flow<AgUiStreamSignal> = sseFlow
        }
        val chatRepo = object : TestBotChatRepository {
            override suspend fun loadMessages(botId: String, conversationId: String?) = Result.success(BotChatThread())
            override suspend fun sendMessage(botId: String, prompt: String, conversationId: String?, selection: ChatModelOption?) =
                Result.success(BotChatSendResult())
        }
        val vm = BotLiveViewModel(
            observeBotLiveRun = ObserveBotLiveRunUseCase(streamRepo),
            genUi = genUiRepo,
            botChat = chatRepo,
            botBrowser = UnusedBotBrowserRepository,
            botOperations = UnusedBotOperationsRepository,
            deskRealtime = UnusedDeskRealtimeRepository,
        )
        vm.attach(sampleBot("bot-a"))
        advanceUntilIdle()

        sseFlow.emit(
            AgUiStreamSignal.EventReceived(
                AgUiEvent.ActivitySnapshot(
                    messageId = "genui:blk-sse",
                    activityType = GenUiActivityMapper.ACTIVITY_TYPE,
                    content = parseObj("""{"blockId":"blk-sse","kind":"form","title":"SSE 폼","status":"open","fields":[{"id":"t","label":"T","value":"v"}]}"""),
                    replace = true,
                    timestamp = 100L,
                ),
            ),
        )
        advanceUntilIdle()
        val cachedBeforeDeny = vm.state.value.genUiBlocks.filterIsInstance<GenUiGateResult.Allowed>().single()
        assertEquals("blk-sse", cachedBeforeDeny.blockId)

        nextLoadResult = Result.failure(SecurityException("HTTP 403"))
        vm.refreshHistory("bot-a")
        advanceUntilIdle()
        assertTrue(vm.state.value.genUiBlocks.isEmpty())

        sseFlow.emit(AgUiStreamSignal.ConnectionChanged(AgUiConnectionStatus.LIVE))
        sseFlow.emit(AgUiStreamSignal.ConnectionChanged(AgUiConnectionStatus.RECONNECTING))
        advanceUntilIdle()
        assertTrue(vm.state.value.genUiBlocks.isEmpty())

        vm.submitForm("bot-a", cachedBeforeDeny, mapOf("t" to "v"))
        advanceUntilIdle()
        assertEquals(0, postCount.get())

        nextLoadResult = Result.failure(UnauthorizedSessionException())
        vm.refreshHistory("bot-a")
        advanceUntilIdle()
        sseFlow.emit(AgUiStreamSignal.ConnectionChanged(AgUiConnectionStatus.LIVE))
        advanceUntilIdle()
        assertTrue(vm.state.value.genUiBlocks.isEmpty())
        assertEquals(0, postCount.get())

        nextLoadResult = Result.success(emptyList())
        vm.refreshHistory("bot-a")
        advanceUntilIdle()
        assertTrue(vm.state.value.genUiBlocks.isEmpty())

        nextLoadResult = Result.success(
            listOf(
                parseObj("""{"blockId":"blk-fresh","botId":"bot-a","kind":"form","title":"회복 폼","status":"closed","fields":[{"id":"t","label":"T","value":"v"}]}"""),
            ),
        )
        vm.refreshHistory("bot-a")
        advanceUntilIdle()
        val recovered = vm.state.value.genUiBlocks.filterIsInstance<GenUiGateResult.Allowed>()
        assertEquals(listOf("blk-fresh"), recovered.map { it.blockId })
        assertEquals(GenUiStatus.CLOSED, recovered.single().status)

        sseFlow.emit(
            AgUiStreamSignal.EventReceived(
                AgUiEvent.ActivitySnapshot(
                    messageId = "genui:blk-fresh",
                    activityType = GenUiActivityMapper.ACTIVITY_TYPE,
                    content = parseObj("""{"blockId":"blk-fresh","kind":"form","title":"회복 폼","status":"open","fields":[{"id":"t","label":"T","value":"v"}]}"""),
                    replace = true,
                    timestamp = 90L,
                ),
            ),
        )
        advanceUntilIdle()
        val afterOldSse = vm.state.value.genUiBlocks.filterIsInstance<GenUiGateResult.Allowed>().single()
        assertEquals(GenUiStatus.CLOSED, afterOldSse.status)
        assertEquals(false, afterOldSse.isOpen)
        assertEquals(0, postCount.get())
    }

    @Test
    fun deleteBotClearsPerBotGenUiDenyCutoffAndHydratedBlocksBeforeReattach() = runTest {
        val sseFlow = MutableSharedFlow<AgUiStreamSignal>(replay = 0, extraBufferCapacity = 16)
        val postCount = AtomicInteger(0)
        val loadCount = AtomicInteger(0)
        var nextLoadResult: Result<List<JsonObject>> = Result.success(
            listOf(
                parseObj("""{"blockId":"blk-before-del","botId":"bot-a","kind":"form","title":"삭제 전 폼","status":"open","fields":[{"id":"t","label":"T","value":"v"}]}"""),
            ),
        )
        val genUiRepo = object : GenUiRepository {
            override suspend fun loadBlocks(botId: String): Result<List<JsonObject>> {
                loadCount.incrementAndGet()
                return nextLoadResult
            }
            override suspend fun submit(botId: String, blockId: String, values: Map<String, String>): Result<GenUiSubmission> {
                postCount.incrementAndGet()
                return Result.success(GenUiSubmission(blockId, "apr-after-del", "apr:apr-after-del", "write_external"))
            }
        }
        val streamRepo = object : BotStreamRepository {
            override fun observeBotStream(botId: String, runId: String?): Flow<AgUiStreamSignal> = sseFlow
        }
        val chatRepo = object : TestBotChatRepository {
            override suspend fun loadMessages(botId: String, conversationId: String?) = Result.success(BotChatThread())
            override suspend fun sendMessage(botId: String, prompt: String, conversationId: String?, selection: ChatModelOption?) =
                Result.success(BotChatSendResult())
        }
        val opsRepo = object : TestBotOperationsRepository {
            override suspend fun loadBotDetail(botId: String) = Result.success(BotDetailSummary(bot = sampleBot(botId)))
            override suspend fun toggleBotPaused(botId: String, paused: Boolean) = Result.success(sampleBot(botId))
            override suspend fun toggleRoutinePaused(botId: String, routineId: String, paused: Boolean) =
                Result.failure<BotRoutineSummary>(UnsupportedOperationException())
            override suspend fun completeWorkflowHandoff(runId: String, handoffId: String, approved: Boolean, reason: String?) =
                Result.failure<WorkflowRunSummary>(UnsupportedOperationException())
            override suspend fun loadTemplates() =
                Result.success(emptyList<BotTemplateCategory>() to emptyList<BotTemplateSummary>())
            override suspend fun loadConnectors() = Result.success(emptyList<ConnectorHealthSummary>())
            override suspend fun deleteBot(botId: String) = Result.success(Unit)
        }
        val vm = BotLiveViewModel(
            observeBotLiveRun = ObserveBotLiveRunUseCase(streamRepo),
            genUi = genUiRepo,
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

        vm.attach(sampleBot("bot-a"))
        advanceUntilIdle()
        assertEquals(1, loadCount.get())
        sseFlow.emit(
            AgUiStreamSignal.EventReceived(
                AgUiEvent.ActivitySnapshot(
                    messageId = "genui:blk-reused",
                    activityType = GenUiActivityMapper.ACTIVITY_TYPE,
                    content = parseObj("""{"blockId":"blk-reused","kind":"form","title":"재사용 ID 폼","status":"open","fields":[{"id":"t","label":"T","value":"v"}]}"""),
                    replace = true,
                    timestamp = 100L,
                ),
            ),
        )
        advanceUntilIdle()
        assertEquals(
            setOf("blk-before-del", "blk-reused"),
            vm.state.value.genUiBlocks.filterIsInstance<GenUiGateResult.Allowed>().map { it.blockId }.toSet(),
        )

        val beforeSameBotReconnect = loadCount.get()
        sseFlow.emit(AgUiStreamSignal.ConnectionChanged(AgUiConnectionStatus.FAILED))
        advanceUntilIdle()
        vm.attach(sampleBot("bot-a"))
        advanceUntilIdle()
        assertEquals(beforeSameBotReconnect + 1, loadCount.get())

        nextLoadResult = Result.failure(SecurityException("HTTP 403"))
        vm.refreshHistory("bot-a")
        advanceUntilIdle()
        assertTrue(vm.state.value.genUiBlocks.isEmpty())

        vm.deleteBot("bot-a")
        advanceUntilIdle()
        assertTrue(vm.state.value.genUiBlocks.isEmpty())

        nextLoadResult = Result.success(emptyList())
        vm.attach(sampleBot("bot-a"))
        advanceUntilIdle()
        assertTrue(vm.state.value.genUiBlocks.isEmpty())

        sseFlow.emit(
            AgUiStreamSignal.EventReceived(
                AgUiEvent.ActivitySnapshot(
                    messageId = "genui:blk-reused",
                    activityType = GenUiActivityMapper.ACTIVITY_TYPE,
                    content = parseObj("""{"blockId":"blk-reused","kind":"form","title":"재사용 ID 폼","status":"open","fields":[{"id":"t","label":"T","value":"v"}]}"""),
                    replace = true,
                    timestamp = 100L,
                ),
            ),
        )
        advanceUntilIdle()
        val reattached = vm.state.value.genUiBlocks.filterIsInstance<GenUiGateResult.Allowed>()
        assertEquals(listOf("blk-reused"), reattached.map { it.blockId })
        vm.submitForm("bot-a", reattached.single(), mapOf("t" to "v"))
        advanceUntilIdle()
        assertEquals(1, postCount.get())
    }
}

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class GenUiTerminalStatusesUi1262Test {
    @get:Rule
    val composeRule = createComposeRule()

    @Test
    fun botThreadScreenHidesEditableAndSubmitUiForAllFourTerminalAndUnknownStatuses() {
        val statuses = listOf(
            GenUiStatus.DISMISSED,
            GenUiStatus.CLOSED,
            GenUiStatus.EXPIRED,
            GenUiStatus.CANCELLED,
            "archived",
            "",
        )
        val json = Json { ignoreUnknownKeys = true }
        val blocks = GenUiActivityMapper.evaluateStoredBlocks(
            "Ops Bot",
            statuses.mapIndexed { idx, status ->
                json.parseToJsonElement(
                    """{"blockId":"blk-term-$idx","botId":"bot-a","kind":"form","title":"종료 폼 $idx","status":"$status","fields":[{"id":"target","label":"Target $idx","value":"v$idx"}]}""",
                ).jsonObject
            },
        )
        val bot = BotSummary(
            botId = "bot-a",
            slug = "ops-bot",
            displayName = "Ops Bot",
            role = "Ops",
            cardState = CardState.IDLE,
            characterState = BotCharacterState.IDLE,
            hueSlot = AgentHueSlot.SLOT_1,
            policyEpoch = 1,
        )
        composeRule.setContent {
            AgentFlowTheme(darkTheme = true) {
                Box(modifier = Modifier.width(360.dp).height(1200.dp)) {
                    BotThreadScreen(
                        bot = bot,
                        live = BotLiveUiState(
                            bot = bot,
                            streamState = AgUiStreamState(connectionStatus = AgUiConnectionStatus.LIVE),
                            genUiBlocks = blocks.toImmutableList(),
                        ),
                        composerStateFlow = MutableStateFlow(BotChatComposerState()),
                        approvals = persistentListOf(),
                        inbox = InboxUiState(),
                        nowMs = 1_765_500_000_000L,
                        dispatchInbox = {},
                        formStates = persistentMapOf(),
                        onSubmitForm = { _, _ -> throw AssertionError("submit must not be invoked") },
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
        composeRule.onAllNodesWithText("보내기").assertCountEquals(0)
        composeRule.onAllNodesWithText("보내면 승인 카드로 올라갑니다").assertCountEquals(0)
        composeRule.onAllNodesWithText("제출된 양식").assertCountEquals(0)
        statuses.indices.forEach { idx ->
            composeRule.onAllNodesWithText("Target $idx").assertCountEquals(0)
        }
    }
}
