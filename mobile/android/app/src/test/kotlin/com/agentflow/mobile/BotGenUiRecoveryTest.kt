package com.agentflow.mobile

import com.agentflow.mobile.core.agui.AgUiAmbiguousGenUiException
import com.agentflow.mobile.core.agui.AgUiConnectionStatus
import com.agentflow.mobile.core.agui.AgUiEventParser
import com.agentflow.mobile.core.agui.AgUiStreamSignal
import com.agentflow.mobile.core.model.AgentHueSlot
import com.agentflow.mobile.core.model.BotCharacterState
import com.agentflow.mobile.core.model.BotChatSendResult
import com.agentflow.mobile.core.model.BotChatThread
import com.agentflow.mobile.core.model.BotSummary
import com.agentflow.mobile.core.model.CardState
import com.agentflow.mobile.core.model.ChatModelOption
import com.agentflow.mobile.core.model.GenUiGateResult
import com.agentflow.mobile.core.model.HostPreview
import com.agentflow.mobile.core.model.HostProbeResult
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.PairingPayload
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.core.model.VpnTransportState
import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.data.repository.GenUiRepositoryImpl
import com.agentflow.mobile.domain.repository.BotChatRepository
import com.agentflow.mobile.domain.repository.BotStreamRepository
import com.agentflow.mobile.domain.repository.HostConnectionRepository
import com.agentflow.mobile.domain.usecase.ObserveBotLiveRunUseCase
import com.agentflow.mobile.viewmodel.BotLiveViewModel
import java.io.IOException
import java.util.concurrent.AbstractExecutorService
import java.util.concurrent.TimeUnit
import kotlin.coroutines.EmptyCoroutineContext
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.advanceTimeBy
import kotlinx.coroutines.test.resetMain
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import kotlinx.coroutines.test.setMain
import okhttp3.Dispatcher
import okhttp3.Interceptor
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.OkHttpClient
import okhttp3.Protocol
import okhttp3.Response
import okhttp3.ResponseBody.Companion.toResponseBody
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test

@OptIn(ExperimentalCoroutinesApi::class)
class BotGenUiRecoveryTest {
    private class HeldExecutor(private val dispatcher: CoroutineDispatcher) : AbstractExecutorService() {
        var isHeld = false
        private val waiting = ArrayDeque<Runnable>()

        override fun execute(command: Runnable) {
            if (isHeld) waiting += command else dispatcher.dispatch(EmptyCoroutineContext, command)
        }

        fun release() {
            isHeld = false
            while (waiting.isNotEmpty()) waiting.removeFirst().run()
        }

        override fun shutdown() = Unit
        override fun shutdownNow(): MutableList<Runnable> = mutableListOf()
        override fun isShutdown() = false
        override fun isTerminated() = false
        override fun awaitTermination(timeout: Long, unit: TimeUnit) = true
    }

    private class FakeDesk : Interceptor {
        var cards = emptyList<String>()
        var isOnline = true
        var canList = true
        val posts = mutableListOf<String>()
        var reads = 0
        var attempts = 0

        override fun intercept(chain: Interceptor.Chain): Response {
            attempts += 1
            if (!isOnline) throw IOException("offline")
            val request = chain.request()
            val isPost = request.method == "POST"
            if (!isPost && !canList) throw IOException("list unavailable")
            val body = if (isPost) {
                val blockId = request.url.pathSegments[4]
                posts += "${request.url.pathSegments[2]}/$blockId"
                """{"blockId":"$blockId","approvalId":"apr-1","cardId":"apr:apr-1"}"""
            } else {
                reads += 1
                cards.joinToString(",", """{"blocks":[""", "]}")
            }
            return Response.Builder().request(request).protocol(Protocol.HTTP_1_1)
                .code(if (isPost) 201 else 200).message("OK")
                .body(body.toResponseBody("application/json".toMediaType())).build()
        }
    }

    private class OneHost : HostConnectionRepository {
        private val profile = HostProfile(
            id = "host-1",
            displayName = "Desk",
            baseUrl = "http://desk.test",
            transportKind = TailscaleTransportKind.TAILSCALE_MAGIC_DNS,
            isActive = true,
        )
        override val profiles: StateFlow<List<HostProfile>> = MutableStateFlow(listOf(profile))
        override val activeProfile = MutableStateFlow<HostProfile?>(profile)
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

    private val mainDispatcher = StandardTestDispatcher()
    private val desk = FakeDesk()
    private val host = OneHost()
    private val executor = HeldExecutor(mainDispatcher)
    private val stream = MutableSharedFlow<AgUiStreamSignal>(extraBufferCapacity = 16)
    private val genUi by lazy {
        val client = OkHttpClient.Builder().dispatcher(Dispatcher(executor)).addInterceptor(desk).build()
        val retrofit = NetworkModule.provideRetrofit(client, NetworkModule.provideJson())
            .newBuilder().baseUrl("http://desk.test/").build()
        GenUiRepositoryImpl(host, NetworkModule.provideApiService(retrofit))
    }
    private val vm by lazy {
        val streams = object : BotStreamRepository {
            override fun observeBotStream(botId: String, runId: String?): Flow<AgUiStreamSignal> = stream
        }
        val chat = object : TestBotChatRepository {
            override suspend fun loadMessages(botId: String, conversationId: String?) = Result.success(BotChatThread())
            override suspend fun sendMessage(botId: String, prompt: String, conversationId: String?, selection: ChatModelOption?) =
                Result.success(BotChatSendResult())
        }
        BotLiveViewModel(
            observeBotLiveRun = ObserveBotLiveRunUseCase(streams),
            genUi = genUi,
            botChat = chat,
            botBrowser = UnusedBotBrowserRepository,
            botOperations = UnusedBotOperationsRepository,
            deskRealtime = UnusedDeskRealtimeRepository,
        )
    }

    private val ambiguous =
        """{"type":"ACTIVITY_SNAPSHOT","activityType":"genui","messageId":"genui:saved","content":{},"meta":1 2,"botId""""
    private val noTarget = """{"type":"ACTIVITY_SNAPSHOT","activityType":"genui","content":{},"timestamp":1}"""
    private val mixedOwner =
        """{"type":"ACTIVITY_SNAPSHOT","activityType":"genui","messageId":"genui:saved","content":{"botId":"bot-a","botId":null},"timestamp":1}"""
    private val definite =
        """{"type":"ACTIVITY_SNAPSHOT","activityType":"genui","messageId":"genui:saved","content":{"meta":{"messageId":"genui:other"}}"""

    @Before
    fun setUp() = Dispatchers.setMain(mainDispatcher)

    @After
    fun tearDown() = Dispatchers.resetMain()

    private fun card(id: String, bot: String = "bot-a", status: String = "open", title: String = "배포") =
        """{"blockId":"$id","botId":"$bot","status":"$status","kind":"form","title":"$title","fields":[{"id":"t","label":"T","value":"v"}]}"""

    private fun snapshot(id: String, title: String = "배포", timestamp: Long = 10L) =
        """{"type":"ACTIVITY_SNAPSHOT","activityType":"genui","messageId":"genui:$id","content":${card(id, title = title)},"timestamp":$timestamp}"""

    private fun bot(id: String) = BotSummary(
        botId = id,
        slug = id,
        displayName = "작업 봇",
        role = "worker",
        cardState = CardState.IDLE,
        characterState = BotCharacterState.IDLE,
        hueSlot = AgentHueSlot.SLOT_1,
        policyEpoch = 1,
    )

    private fun withThread(test: suspend TestScope.() -> Unit) = runTest(mainDispatcher) {
        desk.cards = listOf(card("saved"), card("other"))
        vm.attach(bot("bot-a"))
        runCurrent()
        receive(AgUiStreamSignal.ConnectionChanged(AgUiConnectionStatus.LIVE))
        assertEquals(listOf("saved", "other"), shown().map { it.blockId })
        test()
        vm.resetConnection()
        runCurrent()
    }

    private suspend fun TestScope.receive(signal: AgUiStreamSignal) {
        stream.emit(signal)
        runCurrent()
    }

    private suspend fun TestScope.receive(frame: String): Unit = receive(
        runCatching { AgUiStreamSignal.EventReceived(AgUiEventParser.parse(frame, "bot-a")) }.getOrElse { error ->
            if (error is AgUiAmbiguousGenUiException) {
                AgUiStreamSignal.GenUiAmbiguous
            } else {
                AgUiStreamSignal.StreamError(error.message.orEmpty(), willRetry = false)
            }
        },
    )

    private fun TestScope.pass(millis: Long) {
        advanceTimeBy(millis)
        runCurrent()
    }

    private fun shown() = vm.state.value.genUiBlocks.filterIsInstance<GenUiGateResult.Allowed>()

    private fun isLocked(id: String): Boolean {
        val hold = vm.state.value.genUiHold
        assertEquals(genUi.currentHold(genUi.threadFor("bot-a")), hold)
        return hold.covers(id)
    }

    private fun withReplayedThread(test: suspend TestScope.() -> Unit) = runTest(mainDispatcher) {
        desk.canList = false
        desk.cards = listOf(card("saved", title = "최신"))
        vm.attach(bot("bot-a"))
        runCurrent()
        receive(AgUiStreamSignal.ConnectionChanged(AgUiConnectionStatus.LIVE))
        receive(snapshot("saved", title = "이전"))
        test()
        vm.resetConnection()
        runCurrent()
    }

    private fun TestScope.tap(form: GenUiGateResult.Allowed, botId: String = "bot-a") {
        vm.submitForm(botId, form, mapOf("t" to "v"))
        runCurrent()
    }

    private fun form(id: String) = shown().single { it.blockId == id }

    @Test
    fun anAmbiguousFrameKeepsTheScreenLocksTheThreadAndReopensAfterANewRead() {
        withThread {
            for (frame in listOf(ambiguous, noTarget)) {
                val before = vm.state.value
                receive(frame)
                assertEquals(before.genUiBlocks, vm.state.value.genUiBlocks)
                assertEquals(before.streamState, vm.state.value.streamState)
                assertTrue(isLocked("saved") && isLocked("other"))
                assertFalse(genUi.currentHold(genUi.threadFor("bot-b")).isActive)
                tap(form("saved"))
                assertEquals(emptyList<String>(), desk.posts)
                pass(250)
                assertFalse(isLocked("saved") || isLocked("other"))
            }
            tap(form("saved"))
            tap(form("saved"))
            assertEquals(listOf("bot-a/saved"), desk.posts)
        }
    }

    @Test
    fun aMixedOwnerKeepsTheOpenCardAndLocksTheWholeThreadUntilANewRead() = withThread {
        receive(snapshot("saved"))
        for (frame in listOf(mixedOwner, mixedOwner.replace("\"timestamp\":1", "\"timestamp\":null"))) {
            val before = vm.state.value
            receive(frame)
            assertEquals(before.genUiBlocks, vm.state.value.genUiBlocks)
            assertEquals(before.streamState, vm.state.value.streamState)
            assertTrue(isLocked("saved") && isLocked("other"))
            assertFalse(genUi.currentHold(genUi.threadFor("bot-b")).isActive)
            tap(form("saved"))
            tap(form("other"))
            assertEquals(emptyList<String>(), desk.posts)
            pass(250)
            assertFalse(isLocked("saved") || isLocked("other"))
        }
        tap(form("saved"))
        tap(form("other"))
        assertEquals(listOf("bot-a/saved", "bot-a/other"), desk.posts)
    }

    @Test
    fun aMixedOwnerCreatesNoCardAndACleanFrameStaysLockedUntilTheListConfirmsIt() = runTest(mainDispatcher) {
        desk.canList = false
        desk.cards = listOf(card("saved"), card("other"))
        vm.attach(bot("bot-a"))
        runCurrent()
        receive(AgUiStreamSignal.ConnectionChanged(AgUiConnectionStatus.LIVE))
        receive(snapshot("other"))
        val before = vm.state.value
        assertEquals(listOf("other"), shown().map { it.blockId })

        receive(mixedOwner)
        assertEquals(before.genUiBlocks, vm.state.value.genUiBlocks)
        assertEquals(before.streamState, vm.state.value.streamState)
        assertTrue(isLocked("saved") && isLocked("other"))

        receive(snapshot("saved"))
        assertTrue(form("saved").isOpen)
        pass(60_000)
        assertTrue(isLocked("saved") && isLocked("other"))
        tap(form("saved"))
        tap(form("other"))
        assertEquals(emptyList<String>(), desk.posts)

        desk.canList = true
        pass(30_000)
        assertFalse(isLocked("saved") || isLocked("other"))
        tap(form("saved"))
        assertEquals(listOf("bot-a/saved"), desk.posts)
        vm.resetConnection()
        runCurrent()
    }

    @Test
    fun ownerNamesInNestedDataLockOnlyTheNamedCard() = withThread {
        receive(definite.replace("\"messageId\":\"genui:other\"", "\"botId\":\"bot-a\",\"botId\":null"))
        assertTrue(isLocked("saved"))
        assertFalse(isLocked("other"))
        tap(form("saved"))
        assertEquals(emptyList<String>(), desk.posts)
        tap(form("other"))
        assertEquals(listOf("bot-a/other"), desk.posts)
    }

    @Test
    fun aDefiniteTargetStaysOnScreenButLocksOnlyThatCardUntilTheNextRead() = withThread {
        desk.cards = listOf(card("saved", title = "최신"), card("other"))
        receive(snapshot("saved", title = "이전"))
        val before = vm.state.value.genUiBlocks
        receive(definite)
        assertEquals(before, vm.state.value.genUiBlocks)
        assertEquals("이전", form("saved").title)
        assertTrue(isLocked("saved"))
        assertFalse(isLocked("other"))
        tap(form("saved"))
        assertEquals(emptyList<String>(), desk.posts)
        tap(form("other"))
        assertEquals(listOf("bot-a/other"), desk.posts)

        pass(250)
        assertEquals(listOf("saved", "other"), shown().map { it.blockId })
        assertEquals("최신", form("saved").title)
        assertFalse(isLocked("saved"))
        tap(form("saved"))
        assertEquals(listOf("bot-a/other", "bot-a/saved"), desk.posts)
    }

    @Test
    fun aFrameNamingTwoCardsLocksTheWholeThread() = withThread {
        receive(snapshot("saved"))
        val before = vm.state.value.genUiBlocks
        receive(
            """{"type":"ACTIVITY_SNAPSHOT","activityType":"genui","messageId":"genui:saved","content":${card("other")},"timestamp":11}""",
        )
        assertEquals(before, vm.state.value.genUiBlocks)
        assertTrue(isLocked("saved") && isLocked("other"))
        tap(form("other"))
        assertEquals(emptyList<String>(), desk.posts)
    }

    @Test
    fun frequentUpdatesOfAnotherCardDoNotDelayRecovery() = withThread {
        receive(ambiguous)
        repeat(5) { index ->
            pass(200)
            receive(snapshot("other", title = "갱신 $index", timestamp = 20L + index))
            assertEquals(index == 0, isLocked("saved"))
        }
        tap(form("saved"))
        assertEquals(listOf("bot-a/saved"), desk.posts)
    }

    @Test
    fun aDefiniteTargetKnownOnlyFromTheListIsLockedToo() = withThread {
        receive(definite)
        assertEquals(listOf("saved", "other"), shown().map { it.blockId })
        assertTrue(isLocked("saved"))
        assertFalse(isLocked("other"))
        tap(form("saved"))
        assertEquals(emptyList<String>(), desk.posts)
        pass(250)
        tap(form("saved"))
        assertEquals(listOf("bot-a/saved"), desk.posts)
    }

    @Test
    fun aReadAlreadyInFlightDoesNotReopenTheThread() = withThread {
        executor.isHeld = true
        vm.refreshHistory("bot-a")
        runCurrent()
        receive(ambiguous)
        val reads = desk.reads
        executor.release()
        runCurrent()
        assertEquals(reads + 1, desk.reads)
        assertTrue(isLocked("saved"))
        tap(form("saved"))
        assertEquals(emptyList<String>(), desk.posts)

        pass(250)
        assertFalse(isLocked("saved"))
    }

    @Test
    fun theLockOutlastsBeingOfflineAndLiftsWhenTheStreamIsLiveAgain() = withThread {
        desk.isOnline = false
        receive(ambiguous)
        receive(AgUiStreamSignal.ConnectionChanged(AgUiConnectionStatus.RECONNECTING))
        pass(60_000)
        assertTrue(isLocked("saved"))
        tap(form("saved"))
        assertEquals(emptyList<String>(), desk.posts)

        desk.isOnline = true
        receive(AgUiStreamSignal.ConnectionChanged(AgUiConnectionStatus.LIVE))
        assertFalse(isLocked("saved"))
        tap(form("saved"))
        assertEquals(listOf("bot-a/saved"), desk.posts)
    }

    @Test
    fun theLockOutlastsLeavingTheThread() = withThread {
        receive(ambiguous)
        vm.setVisible("bot-a", false)
        val reads = desk.reads
        pass(60_000)
        assertEquals(reads, desk.reads)
        assertTrue(genUi.currentHold(genUi.threadFor("bot-a")).covers("saved"))

        vm.setVisible("bot-a", true)
        runCurrent()
        pass(250)
        assertFalse(isLocked("saved"))
    }

    @Test
    fun replayedOrMissingCardsStayLockedWhileListedCardsReopen() = withThread {
        desk.cards = listOf(card("other"))
        receive(ambiguous)
        receive(snapshot("saved"))
        assertTrue(isLocked("saved"))
        pass(250)
        assertTrue(isLocked("saved"))
        assertFalse(isLocked("other"))
        receive(snapshot("saved", timestamp = 11L))
        pass(250)
        tap(form("saved"))
        tap(form("other"))
        assertEquals(listOf("bot-a/other"), desk.posts)
    }

    @Test
    fun aCardSubmittedElsewhereStaysClosedAfterRecovery() = withThread {
        receive(ambiguous)
        desk.cards = listOf(card("saved", status = "submitted"), card("other"))
        pass(250)
        assertTrue(form("saved").isSubmitted)
        assertTrue(isLocked("saved"))
        receive(snapshot("saved"))
        assertTrue(form("saved").isSubmitted)
        tap(form("saved"))
        assertEquals(emptyList<String>(), desk.posts)
    }

    @Test
    fun aHealthyCardStaysUsableWhileTheListIsUnavailable() = withReplayedThread {
        receive(snapshot("saved", title = "갱신", timestamp = 11L))
        assertFalse(isLocked("saved"))
        pass(60_000)
        assertEquals(1, desk.attempts)
        tap(form("saved"))
        assertEquals(listOf("bot-a/saved"), desk.posts)
    }

    @Test
    fun aDamagedCardWaitsForTheListAndKeepsItsLastScreen() = withReplayedThread {
        receive(definite)
        assertEquals("이전", form("saved").title)
        assertTrue(isLocked("saved"))
        pass(60_000)
        assertEquals(8, desk.attempts)
        assertEquals("이전", form("saved").title)
        assertTrue(isLocked("saved"))
        tap(form("saved"))
        assertEquals(emptyList<String>(), desk.posts)

        desk.canList = true
        pass(30_000)
        assertEquals(1, desk.reads)
        assertEquals("최신", form("saved").title)
        assertFalse(isLocked("saved"))
        tap(form("saved"))
        assertEquals(listOf("bot-a/saved"), desk.posts)
    }

    @Test
    fun anOldFrameReplayedAfterASingleCardRecoveryLocksThatCardAgain() = withThread {
        desk.cards = listOf(card("saved", title = "최신"), card("other"))
        receive(definite)
        pass(250)
        assertFalse(isLocked("saved"))

        desk.canList = false
        receive(snapshot("other", title = "갱신"))
        receive(snapshot("saved", title = "이전"))
        assertTrue(isLocked("saved"))
        assertFalse(isLocked("other"))
        tap(form("saved"))
        assertEquals(emptyList<String>(), desk.posts)
        desk.canList = true
        pass(1_000)
        assertEquals("최신", form("saved").title)
        assertFalse(isLocked("saved"))
    }

    @Test
    fun anOldFrameReplayedAfterRecoveryLocksTheCardUntilTheHostConfirmsIt() = withThread {
        desk.cards = listOf(card("saved", title = "최신"), card("other"))
        receive(ambiguous)
        pass(250)
        assertEquals("최신", form("saved").title)
        assertFalse(isLocked("saved"))

        receive(snapshot("saved", title = "이전"))
        assertTrue(isLocked("saved"))
        assertFalse(isLocked("other"))
        tap(form("saved"))
        assertEquals(emptyList<String>(), desk.posts)
        pass(250)
        assertEquals("최신", form("saved").title)
        assertFalse(isLocked("saved"))
    }

    @Test
    fun recoveryShowsTheOptionsOfTheLatestRead() = withThread {
        fun choice(optionId: String) =
            """{"blockId":"pick","botId":"bot-a","status":"open","kind":"choice_list","title":"고르기","options":[{"id":"$optionId","title":"$optionId"}]}"""
        desk.cards = listOf(choice("old"))
        vm.refreshHistory("bot-a")
        runCurrent()
        assertEquals(listOf("old"), form("pick").payload.options.map { it.id })

        desk.cards = listOf(choice("new"))
        receive(ambiguous)
        assertEquals(listOf("old"), form("pick").payload.options.map { it.id })
        assertTrue(isLocked("pick"))
        pass(250)
        assertEquals(listOf("new"), form("pick").payload.options.map { it.id })
        assertFalse(isLocked("pick"))
    }

    @Test
    fun aFrameOrTapFromThePreviousHostDoesNotTouchTheNewOne() = withThread {
        val opened = genUi.threadFor("bot-a")
        val stale = form("saved")
        host.activeProfile.value = host.activeProfile.value!!.copy(id = "host-2")
        receive(ambiguous)
        assertTrue(genUi.currentHold(opened).covers("saved"))
        assertFalse(genUi.currentHold(genUi.threadFor("bot-a")).isActive)
        tap(form("other"))
        vm.resetConnection()
        tap(stale)
        assertEquals(emptyList<String>(), desk.posts)

        vm.attach(bot("bot-a"))
        runCurrent()
        assertFalse(isLocked("saved"))
        tap(form("saved"))
        assertEquals(listOf("bot-a/saved"), desk.posts)
    }

    @Test
    fun aFormOpenedOnThePreviousHostNeverReachesTheNewOne() = withThread {
        val opened = vm.state.value
        val stale = form("saved")
        val origin = vm.formOrigin(opened, null)
        assertEquals(genUi.threadFor("bot-a"), origin)
        host.activeProfile.value = host.activeProfile.value!!.copy(id = "host-2")
        vm.attach(bot("bot-a"))
        runCurrent()
        assertTrue(form("saved").isOpen)
        assertEquals(origin, vm.formOrigin(opened, origin))
        vm.submitForm("bot-a", stale, mapOf("t" to "이전 호스트 값"), origin)
        runCurrent()
        assertEquals(emptyList<String>(), desk.posts)
        assertTrue(vm.formStates.value.isEmpty())

        val current = vm.formOrigin(vm.state.value, origin)
        assertEquals(genUi.threadFor("bot-a"), current)
        vm.submitForm("bot-a", form("saved"), mapOf("t" to "새 값"), current)
        runCurrent()
        assertEquals(listOf("bot-a/saved"), desk.posts)

        vm.attach(bot("bot-b"))
        runCurrent()
        tap(stale.copy(id = "genui:late", blockId = "late"))
        assertEquals(listOf("bot-a/saved"), desk.posts)
    }

    @Test
    fun attachingTheSameBotOnANewHostStartsOver() = withThread {
        tap(form("saved"))
        host.activeProfile.value = host.activeProfile.value!!.copy(id = "host-2")
        vm.attach(bot("bot-a"))
        runCurrent()
        assertTrue(vm.formStates.value.isEmpty())
        tap(form("saved"))
        assertEquals(listOf("bot-a/saved", "bot-a/saved"), desk.posts)
    }

    @Test
    fun anotherBotStaysUsableWhileTheThreadIsLocked() = withThread {
        desk.isOnline = false
        receive(ambiguous)
        desk.isOnline = true
        desk.canList = false
        vm.attach(bot("bot-b"))
        runCurrent()
        stream.emit(
            AgUiStreamSignal.EventReceived(
                AgUiEventParser.parse(snapshot("theirs").replace("bot-a", "bot-b"), "bot-b"),
            ),
        )
        runCurrent()
        tap(form("theirs"), botId = "bot-b")
        assertEquals(listOf("bot-b/theirs"), desk.posts)
        assertTrue(genUi.currentHold(genUi.threadFor("bot-a")).covers("saved"))
    }
}
