package com.agentflow.mobile.e2e

import android.speech.tts.TextToSpeech
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import com.agentflow.mobile.InMemoryHostRepository
import com.agentflow.mobile.core.agui.AgUiReconnectPolicy
import com.agentflow.mobile.core.agui.AgUiSseClient
import com.agentflow.mobile.core.model.AgentHueSlot
import com.agentflow.mobile.core.model.BotCharacterState
import com.agentflow.mobile.core.model.BotSummary
import com.agentflow.mobile.core.model.CardState
import com.agentflow.mobile.core.model.DeskRealtimeEvent
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.core.network.interceptor.DynamicHostInterceptor
import com.agentflow.mobile.core.network.realtime.DeskRealtimeClient
import com.agentflow.mobile.data.repository.BotBrowserRepositoryImpl
import com.agentflow.mobile.data.repository.BotChatRepositoryImpl
import com.agentflow.mobile.data.repository.BotOperationsRepositoryImpl
import com.agentflow.mobile.data.repository.BotStreamRepositoryImpl
import com.agentflow.mobile.data.repository.DeskRealtimeRepositoryImpl
import com.agentflow.mobile.data.repository.GenUiRepositoryImpl
import com.agentflow.mobile.domain.repository.DeskRealtimeRepository
import com.agentflow.mobile.domain.repository.SessionExpiry
import com.agentflow.mobile.domain.usecase.ObserveBotLiveRunUseCase
import com.agentflow.mobile.prefs.DevicePrefsState
import com.agentflow.mobile.ui.ReadFinishedAnswers
import com.agentflow.mobile.ui.botAnswers
import com.agentflow.mobile.ui.projectAnswers
import com.agentflow.mobile.ui.rememberSpeaker
import com.agentflow.mobile.viewmodel.BotLiveViewModel
import com.agentflow.mobile.viewmodel.ProjectSessionViewModel
import java.io.File
import java.util.concurrent.atomic.AtomicInteger
import java.util.concurrent.atomic.AtomicReference
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.onEach
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import org.robolectric.shadows.ShadowTextToSpeech

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h800dp-xhdpi")
class ReadAloudServerTest : WiringServerCase() {
    private var initializedTts: TextToSpeech? = null

    private fun answerWith(text: String) = File(root, "bin/claude").writeText(
        listOf(
            "#!/bin/sh",
            "IFS= read -r first || first=",
            "case \"\$* \$first\" in *--no-session-persistence*) exit 0 ;; esac",
            "printf '%s\\n' '{\"type\":\"assistant\",\"message\":{\"id\":\"msg-1\",\"role\":\"assistant\",\"content\":[{\"type\":\"text\",\"text\":\"$text\"}]}}'",
            "printf '%s\\n' '{\"type\":\"result\",\"subtype\":\"success\",\"result\":\"$text\",\"session_id\":\"cl-1\"}'",
        ).joinToString("\n", postfix = "\n"),
    )

    private fun answerBotWith(text: String) = File(root, "bin/claude").writeText(
        listOf(
            "#!/bin/sh",
            "printf '%s\\n' '{\"result\":\"$text\"}'",
        ).joinToString("\n", postfix = "\n"),
    )

    private fun spokenList(): List<String> {
        val instance = ShadowTextToSpeech.getLastTextToSpeechInstance() ?: return emptyList()
        val engine = shadowOf(instance)
        if (initializedTts !== instance) {
            initializedTts = instance
            engine.onInitListener.onInit(TextToSpeech.SUCCESS)
        }
        return engine.spokenTextList.toList()
    }

    @Test
    fun aRealAnswerIsReadOnceAndAnswersFromWhileAwayAreNot() {
        answerWith("먼저 받은 답이에요.")
        val sessionId = createSession("읽어 주기")
        val owner = Device(pairedToken(MobileScope.MOBILE_STANDARD), MobileScope.MOBILE_STANDARD.wire)
        val staleReadonly = Device(pairedToken(MobileScope.MOBILE_READONLY), MobileScope.MOBILE_STANDARD.wire)
        assertTrue(runBlocking { staleReadonly.sessions.sendMessage(sessionId, "보면 안 되는 말") }.isFailure)
        fun stored() = call("GET", "/api/sessions/$sessionId").toString()
        fun sendElsewhere(text: String) = runBlocking { owner.sessions.sendMessage(sessionId, text) }.getOrThrow()
        sendElsewhere("첫 지시")
        await { "먼저 받은 답이에요." in stored() }

        val conversation = ProjectSessionViewModel(owner.sessions)
        compose.setContent {
            val state by conversation.state.collectAsState()
            ReadFinishedAnswers(
                screen = sessionId,
                conversation = sessionId,
                loaded = state.sessionId == sessionId && !state.isLoading,
                loadEpoch = state.historyEpoch,
                stopped = state.isInterrupting,
                answers = projectAnswers(state.messages),
                prefs = DevicePrefsState(readAloud = true),
                speaker = rememberSpeaker(),
            )
        }
        fun shows(text: String) = conversation.state.value.messages.any { it.content == text }
        compose.runOnIdle { conversation.openSession(sessionId) }
        await { shows("먼저 받은 답이에요.") }
        assertEquals(emptyList<String>(), spokenList())

        answerWith("회의를 정리했어요.")
        compose.runOnIdle { conversation.editInput("정리해 줘") }
        compose.runOnIdle { conversation.sendMessage() }
        await { spokenList() == listOf("회의를 정리했어요.") }

        compose.runOnIdle { conversation.setVisible(sessionId, false) }
        answerWith("자리를 비운 사이의 답이에요.")
        sendElsewhere("하나 더")
        await { "자리를 비운 사이의 답이에요." in stored() }
        compose.runOnIdle { conversation.setVisible(sessionId, true) }
        await { shows("자리를 비운 사이의 답이에요.") }
        compose.waitForIdle()
        assertEquals(listOf("회의를 정리했어요."), spokenList())
        compose.runOnIdle { conversation.closeSession(sessionId) }
    }

    @Test
    fun aRealBotAnswerIsReadOnceAndRepliesAcrossReconnectAreNot() {
        answerBotWith("먼저 받은 봇 답이에요.")
        call(
            "PATCH",
            "/api/settings",
            """{"providers":{"allowlist":[{"provider":"claude","account":"default","model":"claude-test-model"}]}}""",
        )
        val botId = "read-aloud-bot"
        call(
            "POST",
            "/api/bots",
            """{"botId":"$botId","slug":"$botId","displayName":"낭독 봇","role":"reviewer","agentHarness":"claude","model":"claude-test-model"}""",
        )
        val ownerToken = pairedToken(MobileScope.MOBILE_STANDARD)
        val owner = Device(ownerToken, MobileScope.MOBILE_STANDARD.wire)
        val readonlyToken = pairedToken(MobileScope.MOBILE_READONLY)
        val readonlyDevice = Device(readonlyToken, MobileScope.MOBILE_STANDARD.wire)

        val ownerHosts = InMemoryHostRepository(listOf(owner.host), ownerToken)
        val ownerRegistry = ActiveHostRegistry().apply {
            update(owner.host.baseUrl, ownerToken, owner.host.id, owner.host.pairedAtEpochMs)
        }
        val ownerExpiry = SessionExpiry()
        val ownerHttp = NetworkModule.provideOkHttpClient(DynamicHostInterceptor(ownerRegistry))
        val ownerApi = NetworkModule.provideApiService(NetworkModule.provideRetrofit(ownerHttp, json))
        val ownerBotChat = BotChatRepositoryImpl(ownerHosts, ownerApi, ownerRegistry)
        val botStream = BotStreamRepositoryImpl(
            ownerHosts,
            AgUiSseClient(ownerHttp, AgUiReconnectPolicy(initialDelayMs = 500L, maxDelayMs = 1_000L)),
            ownerRegistry,
            ownerExpiry,
        )
        val connectedCount = AtomicInteger(0)
        val disconnectedCount = AtomicInteger(0)
        val reconnectedCount = AtomicInteger(0)
        val reconnectGate = AtomicReference<CompletableDeferred<Unit>?>(null)
        val rawBotRealtime = DeskRealtimeRepositoryImpl(
            ownerHosts,
            DeskRealtimeClient(ownerHttp, initialReconnectDelayMs = 500L, maxReconnectDelayMs = 1_000L),
            ownerRegistry,
            ownerExpiry,
        )
        val botRealtime = object : DeskRealtimeRepository {
            override fun observeEvents(): Flow<DeskRealtimeEvent> = rawBotRealtime.observeEvents()
            override fun observePersonalEvents(): Flow<DeskRealtimeEvent> =
                rawBotRealtime.observePersonalEvents().onEach { event ->
                    when (event) {
                        is DeskRealtimeEvent.Disconnected -> disconnectedCount.incrementAndGet()
                        is DeskRealtimeEvent.Reconnected -> if (!event.sameConnection) {
                            if (event.reason == "ws_connected") {
                                connectedCount.incrementAndGet()
                            } else {
                                reconnectGate.get()?.await()
                                reconnectedCount.incrementAndGet()
                            }
                        }
                        else -> Unit
                    }
                }
        }
        val botVm = BotLiveViewModel(
            observeBotLiveRun = ObserveBotLiveRunUseCase(botStream),
            genUi = GenUiRepositoryImpl(ownerHosts, ownerApi, ownerRegistry),
            botChat = ownerBotChat,
            botBrowser = BotBrowserRepositoryImpl(ownerHosts, ownerApi),
            botOperations = BotOperationsRepositoryImpl(ownerHosts, ownerApi),
            deskRealtime = botRealtime,
        )

        val readonlyHosts = InMemoryHostRepository(listOf(readonlyDevice.host), readonlyToken)
        val readonlyRegistry = ActiveHostRegistry().apply {
            update(readonlyDevice.host.baseUrl, readonlyToken, readonlyDevice.host.id, readonlyDevice.host.pairedAtEpochMs)
        }
        val readonlyHttp = NetworkModule.provideOkHttpClient(DynamicHostInterceptor(readonlyRegistry))
        val readonlyApi = NetworkModule.provideApiService(NetworkModule.provideRetrofit(readonlyHttp, json))
        val readonlyBotChat = BotChatRepositoryImpl(readonlyHosts, readonlyApi, readonlyRegistry)
        assertTrue(runBlocking { readonlyBotChat.sendMessage(botId, "보면 안 되는 봇 말", null, null) }.isFailure)

        fun storedBotMessages(convId: String? = null): String {
            val query = convId?.let { "?conversationId=$it" }.orEmpty()
            return call("GET", "/api/bots/$botId/messages$query").toString()
        }

        val initialConvId = runBlocking { ownerBotChat.sendMessage(botId, "첫 봇 지시", null, null) }
            .getOrThrow()
            .conversationId
        await { "먼저 받은 봇 답이에요." in storedBotMessages(initialConvId) }

        val botSummary = BotSummary(
            botId = botId,
            slug = botId,
            displayName = "낭독 봇",
            role = "reviewer",
            cardState = CardState.QUEUED,
            characterState = BotCharacterState.WORKING,
            hueSlot = AgentHueSlot.SLOT_1,
            policyEpoch = 1,
        )
        compose.setContent {
            val state by botVm.state.collectAsState()
            ReadFinishedAnswers(
                screen = botId,
                conversation = state.conversationId,
                loaded = state.bot?.botId == botId && !state.isLoadingHistory,
                loadEpoch = state.historyEpoch,
                stopped = state.conversationStop?.phase?.isInProgress == true,
                answers = botAnswers(state.chatMessages),
                prefs = DevicePrefsState(readAloud = true),
                speaker = rememberSpeaker(),
            )
        }
        fun showsBot(text: String) = botAnswers(botVm.state.value.chatMessages).any { it.markdown == text }
        compose.runOnIdle { botVm.attach(botSummary) }
        await { showsBot("먼저 받은 봇 답이에요.") }
        assertEquals(emptyList<String>(), spokenList())

        answerBotWith("봇이 보고서를 마쳤어요.")
        compose.runOnIdle { botVm.editChatInput("보고서 써 줘") }
        compose.runOnIdle { botVm.sendChatMessage(botId) }
        await { spokenList() == listOf("봇이 보고서를 마쳤어요.") }

        await { connectedCount.get() >= 1 && !botVm.state.value.isLoadingHistory }
        val activeConvId = botVm.state.value.conversationId
        val epochBeforeRestart = botVm.state.value.historyEpoch
        val disconnectsBefore = disconnectedCount.get()
        val reconnectsBefore = reconnectedCount.get()
        val allowReconnect = CompletableDeferred<Unit>()
        reconnectGate.set(allowReconnect)
        answerBotWith("재연결 중에 도착한 봇 답이에요.")
        try {
            restartDesk()
            await { disconnectedCount.get() > disconnectsBefore }
            runBlocking { ownerBotChat.sendMessage(botId, "끊긴 사이 봇 지시", activeConvId, null) }.getOrThrow()
            await { "재연결 중에 도착한 봇 답이에요." in storedBotMessages(activeConvId) }
        } finally {
            reconnectGate.set(null)
            allowReconnect.complete(Unit)
        }
        await {
            reconnectedCount.get() > reconnectsBefore &&
                !botVm.state.value.isLoadingHistory &&
                botVm.state.value.historyEpoch >= epochBeforeRestart + 2 &&
                showsBot("재연결 중에 도착한 봇 답이에요.")
        }
        compose.waitForIdle()
        assertEquals(listOf("봇이 보고서를 마쳤어요."), spokenList())

        answerBotWith("재연결 뒤 새 봇 답이에요.")
        compose.runOnIdle { botVm.editChatInput("다시 확인해 줘") }
        compose.runOnIdle { botVm.sendChatMessage(botId) }
        await { spokenList() == listOf("봇이 보고서를 마쳤어요.", "재연결 뒤 새 봇 답이에요.") }
        compose.runOnIdle { botVm.setVisible(botId, false) }
        compose.runOnIdle { botVm.resetConnection() }
    }
}
