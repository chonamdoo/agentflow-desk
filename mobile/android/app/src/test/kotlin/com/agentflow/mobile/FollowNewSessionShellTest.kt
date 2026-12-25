package com.agentflow.mobile

import androidx.compose.ui.test.junit4.v2.createEmptyComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.lifecycle.ViewModel
import androidx.lifecycle.ViewModelProvider
import androidx.test.core.app.ActivityScenario
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.NotificationDeepLinkParser
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.storage.EncryptedHostProfileStore
import com.agentflow.mobile.core.network.storage.KeystoreTokenCipher
import com.agentflow.mobile.viewmodel.NotificationDeepLinkViewModel
import com.agentflow.mobile.viewmodel.ProjectSessionViewModel
import java.security.Security
import java.util.concurrent.CopyOnWriteArrayList
import kotlinx.coroutines.runBlocking
import okhttp3.Response
import okhttp3.WebSocket
import okhttp3.WebSocketListener
import okhttp3.mockwebserver.Dispatcher
import okhttp3.mockwebserver.MockResponse
import okhttp3.mockwebserver.MockWebServer
import okhttp3.mockwebserver.RecordedRequest
import org.junit.After
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h800dp-xhdpi")
class FollowNewSessionShellTest {
    @get:Rule
    val composeRule = createEmptyComposeRule()

    private val sockets = CopyOnWriteArrayList<WebSocket>()
    private val server = MockWebServer()
    private val store by lazy {
        EncryptedHostProfileStore(RuntimeEnvironment.getApplication(), KeystoreTokenCipher(), NetworkModule.provideJson())
    }
    private lateinit var scenario: ActivityScenario<MainActivity>

    private fun detail(id: String, title: String) = MockResponse().setBody(
        """{"session":{"id":"$id","title":"$title","provider":"local-llm","status":"idle"},"items":[]}""",
    )

    private val desk = object : Dispatcher() {
        override fun dispatch(request: RecordedRequest): MockResponse {
            if (request.getHeader("Upgrade").equals("websocket", ignoreCase = true)) {
                return MockResponse().withWebSocketUpgrade(
                    object : WebSocketListener() {
                        override fun onOpen(webSocket: WebSocket, response: Response) {
                            sockets += webSocket
                        }
                    },
                )
            }
            return when (request.method + " " + request.path.orEmpty().substringBefore('?')) {
                "GET /api/snapshot" -> MockResponse().setBody("""{"seq":1}""")
                "GET /api/sessions/s1" -> detail("s1", "이전 대화")
                "GET /api/sessions/s2" -> detail("s2", "새로 이어진 대화")
                "POST /api/sessions/s1/messages" -> MockResponse().setBody("""{"status":"running","sessionId":"s2"}""")
                else -> MockResponse().setResponseCode(404).setBody("""{"error":{"code":"not_found","message":"missing"}}""")
            }
        }
    }

    @Before
    fun launch() {
        server.dispatcher = desk
        server.start()
        SoftwareAndroidKeyStore.key.set(null)
        Security.addProvider(SoftwareAndroidKeyStore)
        val host = HostProfile(
            id = "desk-a",
            displayName = "desk-a",
            baseUrl = server.url("/").toString().trimEnd('/'),
            transportKind = TailscaleTransportKind.LAN_FALLBACK,
            scope = MobileScope.MOBILE_STANDARD.wire,
            isActive = true,
            pairedAtEpochMs = 1L,
        )
        runBlocking {
            store.saveProfiles(listOf(host))
            store.saveToken("desk-a", "token-a")
        }
        scenario = ActivityScenario.launch(MainActivity::class.java)
        await { sockets.isNotEmpty() }
    }

    @After
    fun close() {
        scenario.close()
        sockets.forEach { it.close(1000, null) }
        runBlocking {
            store.saveProfiles(emptyList())
            store.saveToken("desk-a", null)
        }
        server.shutdown()
        Security.removeProvider(SoftwareAndroidKeyStore.name)
    }

    private inline fun <reified T : ViewModel> shell(): T {
        lateinit var vm: T
        scenario.onActivity { vm = ViewModelProvider(it)[T::class.java] }
        return vm
    }

    private fun await(condition: () -> Boolean) = composeRule.waitUntil(30_000) {
        composeRule.waitForIdle()
        condition()
    }

    private fun shows(text: String) = composeRule.onAllNodesWithText(text, substring = true).fetchSemanticsNodes().isNotEmpty()

    @Test
    fun anAnswerNamingAnotherConversationOpensItInTheApp() {
        val link = requireNotNull(
            NotificationDeepLinkParser.parseUri(
                "agentflow://session?sessionId=s1&projectName=book&requiresBiometric=false",
                System.currentTimeMillis(),
            ),
        )
        val notifications = shell<NotificationDeepLinkViewModel>()
        scenario.onActivity { notifications.receiveRequest(link) }
        val conversation = shell<ProjectSessionViewModel>()
        await { conversation.state.value.run { sessionId == "s1" && session != null } }

        scenario.onActivity {
            conversation.editInput("이어서 해 줘")
            conversation.sendMessage()
        }

        await { conversation.state.value.run { sessionId == "s2" && session != null } }
        await { shows("새로 이어진 대화") }
    }
}
