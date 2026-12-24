package com.agentflow.mobile.e2e

import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.test.SemanticsNodeInteraction
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.assertIsSelected
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.isSelectable
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performSemanticsAction
import androidx.test.core.app.ActivityScenario
import com.agentflow.mobile.InMemoryHostRepository
import com.agentflow.mobile.MainActivity
import com.agentflow.mobile.SoftwareAndroidKeyStore
import com.agentflow.mobile.core.model.ChatAttachmentDraft
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.core.network.interceptor.DynamicHostInterceptor
import com.agentflow.mobile.core.network.storage.EncryptedHostProfileStore
import com.agentflow.mobile.core.network.storage.KeystoreTokenCipher
import com.agentflow.mobile.data.repository.QuickInstructionRepositoryImpl
import com.agentflow.mobile.prefs.DevicePrefs
import com.agentflow.mobile.prefs.LastChat
import java.io.File
import java.security.Security
import kotlinx.coroutines.runBlocking
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h1400dp-xhdpi")
class ChatStartServerTest : WiringServerCase() {

    private fun newProject(name: String): String {
        val path = File(root, "work/$name").apply { mkdirs() }
        return call("POST", "/api/projects", """{"name":"$name","path":"${path.absolutePath}"}""")
            .let { it["project"]?.jsonObject ?: it }.text("id")
    }

    private fun newConversation(projectId: String, title: String): String = call(
        "POST",
        "/api/sessions",
        """{"provider":"claude","role":"agent","projectId":"$projectId","title":"$title"}""",
    ).text("sessionId")

    private fun quick(scope: MobileScope): QuickInstructionRepositoryImpl {
        val token = pairedToken(scope)
        val host = Device(token, scope.wire).host
        val registry = ActiveHostRegistry().apply { update(host.baseUrl, token, host.id, host.pairedAtEpochMs) }
        val http = NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry))
        val api = NetworkModule.provideApiService(NetworkModule.provideRetrofit(http, json))
        return QuickInstructionRepositoryImpl(InMemoryHostRepository(listOf(host), token), api, registry)
    }

    private fun onPhone(last: LastChat, journey: (HostProfile) -> Unit) {
        Security.addProvider(SoftwareAndroidKeyStore)
        val context = RuntimeEnvironment.getApplication()
        val token = pairedToken(MobileScope.MOBILE_STANDARD)
        val host = Device(token, MobileScope.MOBILE_STANDARD.wire).host
        val store = EncryptedHostProfileStore(context, KeystoreTokenCipher(), json)
        runBlocking {
            store.saveProfiles(listOf(host))
            store.saveToken(host.id, token)
        }
        DevicePrefs(context).setLastChat(host.id, last)
        try {
            ActivityScenario.launch(MainActivity::class.java).use { journey(host) }
        } finally {
            runBlocking {
                store.saveProfiles(emptyList())
                store.saveToken(host.id, null)
            }
        }
    }

    private fun SemanticsNodeInteraction.pressInSheet() {
        assertIsDisplayed().assertIsEnabled().performSemanticsAction(SemanticsActions.OnClick)
    }

    @Test
    fun theAppOpensTheLastRealConversationAndTheTitleSwitchesProjects() {
        val reading = newProject("reading-club")
        val atlas = newProject("atlas-api")
        newProject("empty-room")
        val saved = newConversation(reading, "모임 준비")
        newConversation(reading, "나중에 만든 대화")
        val other = newConversation(atlas, "회귀 점검")
        val prefs = DevicePrefs(RuntimeEnvironment.getApplication())

        fun awaitHeader(project: String, subtitle: String) = await {
            compose.onAllNodes(hasText(project) and hasText(subtitle) and hasTestTag("home-project-target-picker"))
                .fetchSemanticsNodes().isNotEmpty()
        }
        fun switchTo(project: String, detail: String) {
            compose.onNodeWithTag("home-project-target-picker").performClick()
            compose.waitForIdle()
            compose.onNode(hasText(project) and hasText(detail)).pressInSheet()
        }
        onPhone(LastChat(reading, saved)) { host ->
            awaitHeader("reading-club", "모임 준비")
            compose.onNode(isSelectable() and hasText("대화")).assertIsSelected()
            switchTo("atlas-api", "대화 1개")
            awaitHeader("atlas-api", "회귀 점검")
            await { prefs.lastChat(host.id) == LastChat(atlas, other) }
            switchTo("empty-room", "대화 0개")
            awaitHeader("empty-room", "새 대화")
            switchTo("전체 프로젝트", "총괄에게 요청")
            awaitHeader("전체 프로젝트", "총괄에게 요청")
        }
    }

    @Test
    fun theFirstMessageOfARealProjectKeepsItsAttachment() {
        val project = newProject("first-file")
        val file = ChatAttachmentDraft("a", "memo.txt", "text/plain", "bm90ZQ==", 4L)
        val phone = quick(MobileScope.MOBILE_STANDARD)
        var created = 0
        val sessionId = runBlocking { phone.startProjectChat(project, "첨부 봐 줘", listOf(file), null) { created++ }.getOrThrow() }
        assertEquals(1, created)
        val saved = call("GET", "/api/sessions/$sessionId")
        val session = saved.getValue("session").jsonObject
        assertEquals("pm", session.text("role"))
        assertEquals(project, session.text("projectId"))
        val said = saved.getValue("items").jsonArray.map { it.jsonObject.getValue("item").jsonObject }
            .single { it.text("kind") == "user_message" }.toString()
        assertTrue(said, said.contains("첨부 봐 줘") && said.contains("memo.txt"))
        assertEquals(
            sessionId,
            runBlocking { phone.startProjectChat(project, "한 번 더", listOf(file), null) { created++ }.getOrThrow() },
        )
        assertEquals(1, created)
        val viewer = quick(MobileScope.MOBILE_READONLY)
        assertTrue(runBlocking { viewer.startProjectChat(project, "보기만", listOf(file), null) }.isFailure)
    }
}
