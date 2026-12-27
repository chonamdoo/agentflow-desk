package com.agentflow.mobile

import android.graphics.Bitmap
import android.graphics.Canvas
import android.view.WindowManager
import androidx.activity.ComponentActivity
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.requiredWidth
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.test.SemanticsNodeInteraction
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.hasSetTextAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.v2.createAndroidComposeRule
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performImeAction
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.BotChatRole
import com.agentflow.mobile.core.model.HostMode
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.ProjectSessionMessage
import com.agentflow.mobile.core.model.ProjectSessionSummary
import com.agentflow.mobile.core.model.SecretRequest
import com.agentflow.mobile.core.model.SecretRequestCopy
import com.agentflow.mobile.core.model.SecretRequestField
import com.agentflow.mobile.core.model.SecretRequestLock
import com.agentflow.mobile.core.model.SecretRequestStatus
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.core.network.interceptor.DynamicHostInterceptor
import com.agentflow.mobile.data.repository.SecretRequestRepositoryImpl
import com.agentflow.mobile.domain.repository.SessionExpiry
import com.agentflow.mobile.ui.screens.ProjectSessionScreen
import com.agentflow.mobile.ui.screens.SecretDrafts
import com.agentflow.mobile.ui.screens.SecretRequestCard
import com.agentflow.mobile.ui.screens.SecureWindows
import com.agentflow.mobile.ui.screens.sessionTranscriptRows
import com.agentflow.mobile.viewmodel.ProjectSessionUiState
import com.agentflow.mobile.viewmodel.SecretRequestViewModel
import java.io.File
import java.util.concurrent.CopyOnWriteArrayList
import kotlinx.collections.immutable.toImmutableList
import okhttp3.mockwebserver.Dispatcher
import okhttp3.mockwebserver.MockResponse
import okhttp3.mockwebserver.MockWebServer
import okhttp3.mockwebserver.RecordedRequest
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w430dp-h1400dp-xhdpi")
@GraphicsMode(GraphicsMode.Mode.NATIVE)
class SecretRequestCardTest {
    @get:Rule
    val compose = createAndroidComposeRule<ComponentActivity>()

    private val server = MockWebServer()
    private val answers = CopyOnWriteArrayList<String>()

    @Volatile
    private var status = "pending"

    @Volatile
    private var listFailure: String? = null

    @Volatile
    private var answerReply: () -> MockResponse = { MockResponse().setResponseCode(500) }
    private var archived by mutableStateOf(false)
    private var offline by mutableStateOf(false)
    private var screenShown by mutableStateOf(true)
    private lateinit var vm: SecretRequestViewModel
    private val value = "plain-value-9f8e"

    @Before
    fun setUp() {
        server.dispatcher = object : Dispatcher() {
            override fun dispatch(request: RecordedRequest): MockResponse = if (request.method == "POST") {
                answers += request.body.readUtf8()
                answerReply()
            } else {
                listFailure?.let { refusal(403, it) } ?: MockResponse().setBody(listing())
            }
        }
        server.start()
    }

    @After
    fun tearDown() = server.shutdown()

    private fun refusal(http: Int, code: String) =
        MockResponse().setResponseCode(http).setBody("""{"error":{"code":"$code","message":"server words"}}""")

    private fun listing() =
        """{"sessionId":"s1","secretRequests":[{"requestId":"sr_1","sessionId":"s1","label":"배포 키를 넣어 주세요","reason":"배포에 써요",
            "url":"https://a.example/keys","templateId":"af.secret.request","status":"$status","createdAt":"2026-12-28T01:02:03+00:00",
            "fields":[{"name":"key","label":"API 키","secret":true,"optional":false},
                      {"name":"mail","label":"이메일","secret":false,"optional":true}]}]}"""

    private fun show(scope: MobileScope = MobileScope.MOBILE_STANDARD) {
        val host = HostProfile(
            id = "h1",
            displayName = "desk",
            baseUrl = server.url("/").toString().trimEnd('/'),
            transportKind = TailscaleTransportKind.LAN_FALLBACK,
            scope = scope.wire,
            isActive = true,
        )
        val registry = ActiveHostRegistry().apply { update(host.baseUrl, "tok", host.id, host.pairedAtEpochMs) }
        val json = NetworkModule.provideJson()
        val http = NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry))
        vm = SecretRequestViewModel(
            SecretRequestRepositoryImpl(
                InMemoryHostRepository(listOf(host)),
                registry,
                NetworkModule.provideSecretRequestApi(NetworkModule.provideRetrofit(http, json)),
                SessionExpiry(),
                json,
            ),
        )
        vm.bind(host, "s1")
        compose.setContent {
            val secrets by vm.state.collectAsState()
            AgentFlowTheme {
                if (screenShown) {
                    ProjectSessionScreen(
                        state = ProjectSessionUiState(
                            sessionId = "s1",
                            session = ProjectSessionSummary(
                                sessionId = "s1",
                                projectId = "p1",
                                title = "배포",
                                status = if (archived) "archived" else "running",
                                provider = "unseen-provider",
                                model = "unseen-model-1",
                            ),
                        ),
                        scope = host.scope,
                        estopActive = false,
                        hostMode = HostMode.NORMAL,
                        isOffline = offline,
                        onEditInput = {},
                        onSendMessage = {},
                        onLoadModels = { Result.success(emptyList()) },
                        onSelectModel = {},
                        onRetry = {},
                        onBack = {},
                        secretRequests = secrets,
                        secretRequestActions = vm.actions,
                    )
                }
            }
        }
    }

    private fun tag(name: String) = compose.onNodeWithTag("secret-request-$name")

    private fun keyField() = tag("field-sr_1-key")

    private fun awaitText(text: String) = compose.waitUntil(10_000) {
        compose.onAllNodesWithText(text).fetchSemanticsNodes().isNotEmpty()
    }

    private fun isSecure(): Boolean = compose.runOnIdle {
        compose.activity.window.attributes.flags and WindowManager.LayoutParams.FLAG_SECURE != 0
    }

    private fun assertNoAnswerError() {
        compose.onAllNodesWithTag("secret-request-error-sr_1").assertCountEquals(0)
        assertEquals(emptyMap<String, String>(), vm.state.value.answerErrors)
    }

    private fun shownText(node: SemanticsNodeInteraction): String =
        node.fetchSemanticsNode().config[SemanticsProperties.EditableText].text

    @Test
    fun savingMasksProtectsSendsOnceAndForgetsTheValue() {
        answerReply = {
            status = "saved"
            MockResponse().setBody("""{"status":"saved","answeredAt":"2026-12-28T01:03:00+00:00"}""")
        }
        show()
        awaitText("배포 키를 넣어 주세요")
        assertTrue(isSecure())
        tag("save-sr_1").performScrollTo().assertIsNotEnabled()

        keyField().performScrollTo().performTextInput(value)
        assertTrue(keyField().fetchSemanticsNode().config.contains(SemanticsProperties.Password))
        assertEquals("•".repeat(value.length), shownText(keyField()))
        tag("reveal-sr_1-key").performClick()
        assertEquals(value, shownText(keyField()))
        tag("reveal-sr_1-key").performClick()
        assertEquals("•".repeat(value.length), shownText(keyField()))

        offline = true
        tag("save-sr_1").assertIsNotEnabled()
        tag("decline-sr_1").assertIsNotEnabled()
        tag("reveal-sr_1-key").assertIsNotEnabled()
        offline = false
        tag("save-sr_1").performScrollTo().assertIsEnabled().performClick()
        awaitText("보안 저장됨 · 원문 비공개")

        assertEquals(listOf("""{"answer":{"type":"save","values":{"key":"$value"}}}"""), answers.toList())
        compose.onAllNodes(hasText(value, substring = true)).assertCountEquals(0)
        compose.onAllNodesWithTag("secret-request-sr_1").assertCountEquals(0)
        assertNoAnswerError()
        assertFalse(value in vm.state.value.toString())
        assertFalse(isSecure())
    }

    @Test
    fun aRefusedSaveClearsTheValueExplainsAndTheDoneKeySendsAgain() {
        answerReply = { refusal(400, "invalid_value") }
        show()
        awaitText("배포 키를 넣어 주세요")
        keyField().performScrollTo().performTextInput(value)
        tag("field-sr_1-mail").performScrollTo().performImeAction()
        awaitText(SecretRequestCopy.answerFailure("invalid_value"))
        assertEquals("", shownText(keyField()))
        tag("save-sr_1").assertIsNotEnabled()

        answerReply = {
            status = "cancelled"
            refusal(409, "agent_stopped")
        }
        keyField().performScrollTo().performTextInput(value)
        tag("save-sr_1").performScrollTo().performClick()
        awaitText("요청 종료됨")
        awaitText(SecretRequestCopy.answerFailure("agent_stopped"))
        assertFalse(isSecure())
    }

    @Test
    fun decliningAndLeavingTheScreenForgetTheTypedValue() {
        answerReply = {
            status = "declined"
            MockResponse().setBody("""{"status":"declined","answeredAt":"2026-12-28T01:03:00+00:00"}""")
        }
        show()
        awaitText("배포 키를 넣어 주세요")
        keyField().performScrollTo().performTextInput(value)
        screenShown = false
        assertFalse(isSecure())
        screenShown = true
        awaitText("배포 키를 넣어 주세요")
        assertTrue(isSecure())
        assertEquals("", shownText(keyField()))

        keyField().performScrollTo().performTextInput(value)
        tag("decline-sr_1").performScrollTo().performClick()
        awaitText("거절됨")
        assertEquals(listOf("""{"answer":{"type":"decline"}}"""), answers.toList())
        assertNoAnswerError()
        assertFalse(isSecure())
    }

    @Test
    fun lockedRequestsShowTheReasonWithoutFieldsOrButtons() {
        fun assertLocked(lock: SecretRequestLock) {
            awaitText(lock.reason)
            compose.onAllNodes(hasSetTextAction() and hasText("API 키")).assertCountEquals(0)
            listOf("field-sr_1-key", "save-sr_1", "decline-sr_1").forEach {
                compose.onAllNodesWithTag("secret-request-$it").assertCountEquals(0)
            }
            assertFalse(isSecure())
        }
        show()
        awaitText("배포 키를 넣어 주세요")
        answerReply = {
            listFailure = "owner_required"
            refusal(403, "owner_required")
        }
        keyField().performScrollTo().performTextInput(value)
        tag("save-sr_1").performScrollTo().performClick()
        assertLocked(SecretRequestLock.TURNED_OFF)
        listFailure = "forbidden"
        vm.refresh()
        assertLocked(SecretRequestLock.OWNER_ONLY)
        archived = true
        assertLocked(SecretRequestLock.REPLAYED)
        archived = false
        listFailure = null
        vm.refresh()
        compose.waitUntil(10_000) { compose.onAllNodesWithTag("secret-request-save-sr_1").fetchSemanticsNodes().isNotEmpty() }
        assertEquals("", shownText(keyField()))
        assertNoAnswerError()
    }

    @Test
    fun aReadonlyPhoneOnlySeesTheReason() {
        show(MobileScope.MOBILE_READONLY)
        awaitText(SecretRequestLock.READ_ONLY.reason)
        compose.onAllNodesWithTag("secret-request-save-sr_1").assertCountEquals(0)
        assertFalse(isSecure())
    }

    @Test
    fun settledRequestsOlderThanAPartlyLoadedConversationAreLeftOut() {
        val messages = listOf(100L, 200L).map { ProjectSessionMessage("m$it", BotChatRole.USER, "말", createdAtEpochMs = it) }
        val settled = listOf(50L, 150L).map {
            SecretRequest("sr$it", "s1", SecretRequestStatus.SAVED, createdAtEpochMs = it)
        }
        fun keys(hasEarlierTurns: Boolean) =
            sessionTranscriptRows(messages, emptyList(), emptyList(), settled, hasEarlierTurns).map { it.key }
        assertEquals(listOf("m100", "secret-request-sr150", "m200"), keys(hasEarlierTurns = true))
        assertEquals(listOf("secret-request-sr50", "m100", "secret-request-sr150", "m200"), keys(hasEarlierTurns = false))
    }

    @Test
    fun theSecureFlagIsCountedAndAnEarlierFlagIsKept() {
        val window = compose.activity.window
        fun secure() = window.attributes.flags and WindowManager.LayoutParams.FLAG_SECURE != 0
        compose.runOnUiThread {
            repeat(2) { SecureWindows.acquire(window) }
            SecureWindows.release(window)
            assertTrue(secure())
            SecureWindows.release(window)
            assertFalse(secure())
            window.addFlags(WindowManager.LayoutParams.FLAG_SECURE)
            SecureWindows.acquire(window)
            SecureWindows.release(window)
            assertTrue(secure())
        }
    }

    private fun TextLayoutResult.isCut(): Boolean =
        multiParagraph.didExceedMaxLines || multiParagraph.height > size.height + 1 ||
            (0 until lineCount).any { getLineRight(it) - getLineLeft(it) > size.width + 1 }

    @Test
    fun everyStateFitsNarrowAndWidePhonesInBothThemes() {
        val fields = (1..8).map {
            SecretRequestField("m$it", "오류 보고와 결제 확인에 쓰는 아주 긴 이름의 값 $it", "발급받은 키", it % 3 != 0, it > 6)
        }.toImmutableList()
        val pending = SecretRequest(
            requestId = "big",
            sessionId = "s1",
            status = SecretRequestStatus.PENDING,
            label = "스토어 배포와 오류 보고, 결제 확인에 함께 쓸 비밀 값 여덟 개를 넣어 주세요",
            reason = "배포를 끝까지 실행하는 데 필요한 값이에요. 한 번에 저장해요.",
            url = "https://a.example/keys",
            fields = fields,
        )
        var width by mutableStateOf(320)
        var dark by mutableStateOf(false)
        var shown by mutableStateOf(pending)
        var lock by mutableStateOf<SecretRequestLock?>(null)
        compose.setContent {
            AgentFlowTheme(darkTheme = dark) {
                Box(Modifier.fillMaxSize().background(AgentFlowTokens.colors.bg).verticalScroll(rememberScrollState())) {
                    Box(Modifier.requiredWidth(width.dp).background(AgentFlowTokens.colors.bg).testTag("frame").padding(16.dp)) {
                        SecretRequestCard(shown, SecretDrafts(), {}, lock = lock, error = SecretRequestCopy.NOT_SAVED)
                    }
                }
            }
        }
        val states = SecretRequestStatus.entries.map { pending.copy(status = it) to null } +
            SecretRequestLock.entries.map { pending to it }
        for (nextWidth in listOf(320, 430)) for (nextDark in listOf(false, true)) for ((request, nextLock) in states) {
            width = nextWidth
            dark = nextDark
            shown = request
            lock = nextLock
            compose.waitForIdle()
            val label = "$nextWidth-${if (nextDark) "dark" else "light"}-${nextLock?.name ?: request.status.name}"
            val frame = compose.onNodeWithTag("frame").getUnclippedBoundsInRoot()
            val texts = compose.onAllNodes(hasText("", substring = true), useUnmergedTree = true)
            repeat(texts.fetchSemanticsNodes().size) { index ->
                val bounds = texts[index].getUnclippedBoundsInRoot()
                assertTrue(label, bounds.left >= frame.left + 16.dp && bounds.right <= frame.right - 16.dp)
                val layouts = mutableListOf<TextLayoutResult>()
                texts[index].fetchSemanticsNode().config[SemanticsActions.GetTextLayoutResult].action?.invoke(layouts)
                val cut = layouts.filter { it.isCut() }.map { "${it.layoutInput.text} ${it.size}" }
                assertEquals(label, emptyList<String>(), cut)
            }
            if (request.isPending && nextLock == null) {
                val order = listOf("link") + fields.map { "field-big-${it.name}" } + listOf("error-big", "save-big", "decline-big")
                val boxes = order.map { tag(it).getUnclippedBoundsInRoot() }
                boxes.zipWithNext().forEach { (upper, lower) -> assertTrue(label, lower.top >= upper.bottom + 8.dp) }
                boxes.takeLast(2).forEach { assertTrue(label, it.bottom - it.top >= 44.dp && it.right - it.left == (nextWidth - 64).dp) }
            }
            val image = compose.runOnIdle {
                val view = compose.activity.window.decorView
                Bitmap.createBitmap(view.width, view.height, Bitmap.Config.ARGB_8888).also { view.draw(Canvas(it)) }
            }
            val file = File("build/reports/screenshots/secret-request/$label.png").apply { parentFile?.mkdirs() }
            file.outputStream().use { image.compress(Bitmap.CompressFormat.PNG, 100, it) }
        }
    }
}
