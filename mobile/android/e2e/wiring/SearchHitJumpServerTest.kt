package com.agentflow.mobile.e2e

import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.hasSetTextAction
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performTextInput
import com.agentflow.mobile.InMemoryHostRepository
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.HostMode
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.RegisteredProject
import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.core.network.interceptor.DynamicHostInterceptor
import com.agentflow.mobile.data.repository.ProjectSessionRepositoryImpl
import com.agentflow.mobile.data.repository.WorkspaceRepository
import com.agentflow.mobile.domain.repository.SessionExpiry
import com.agentflow.mobile.prefs.DevicePrefs
import com.agentflow.mobile.ui.screens.ProjectSessionScreen
import com.agentflow.mobile.ui.screens.TranscriptSearchScreen
import com.agentflow.mobile.viewmodel.ProjectSessionViewModel
import com.agentflow.mobile.viewmodel.WorkspaceViewModel
import dagger.Lazy
import java.io.File
import java.util.concurrent.CopyOnWriteArrayList
import kotlinx.collections.immutable.persistentListOf
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h800dp-xhdpi")
class SearchHitJumpServerTest : WiringServerCase() {
    @Test
    fun tappingAnOldSearchResultShowsThatMessage() {
        File(root, "bin/claude").writeText(
            listOf(
                "#!/bin/sh",
                "IFS= read -r first || first=",
                "printf '%s\\n' '{\"type\":\"result\",\"subtype\":\"success\",\"result\":\"답했어요\",\"session_id\":\"cl-1\"}'",
            ).joinToString("\n", postfix = "\n"),
        )
        val sessionId = createSession("긴 대화")
        val token = pairedToken(MobileScope.MOBILE_STANDARD)
        val owner = Device(token, MobileScope.MOBILE_STANDARD.wire)
        val staleReadonly = Device(pairedToken(MobileScope.MOBILE_READONLY), MobileScope.MOBILE_STANDARD.wire)
        assertTrue(runBlocking { staleReadonly.sessions.sendMessage(sessionId, "보면 안 되는 말") }.isFailure)
        runBlocking { owner.sessions.sendMessage(sessionId, "찾을바늘 첫 지시") }.getOrThrow()
        await { "답했어요" in call("GET", "/api/sessions/$sessionId").toString() }
        sqlite(
            """
            INSERT INTO turns (session_id, id, thread_id, status, started_at, completed_at, kind)
            SELECT t.session_id, 'later-turn-' || c.n, t.thread_id, t.status, t.started_at, t.completed_at, t.kind
            FROM turns t, (WITH RECURSIVE r(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM r WHERE n < 40) SELECT n FROM r) c
            WHERE t.session_id = '$sessionId'
            ORDER BY c.n;
            INSERT INTO items (session_id, id, thread_id, turn_id, position, kind, status, data, created_at, updated_at)
            SELECT i.session_id, 'later-' || c.n, i.thread_id, 'later-turn-' || c.n, i.position + 1000 + c.n, i.kind, i.status,
              json_set(i.data, '${'$'}.id', 'later-' || c.n, '${'$'}.input.text', '뒤에 온 말 ' || c.n || ' 끝'),
              i.created_at, i.updated_at
            FROM items i, (WITH RECURSIVE r(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM r WHERE n < 40) SELECT n FROM r) c
            WHERE i.session_id = '$sessionId' AND i.kind = 'user_message';
            """.trimIndent(),
        )
        val loaded = runBlocking { owner.sessions.loadSession(sessionId) }.getOrThrow()
        val projects = listOf(RegisteredProject(projectId = "p1", name = "책방", sessions = persistentListOf(loaded.session.copy(projectId = "p1"))))

        val registry = ActiveHostRegistry().apply { update(owner.host.baseUrl, token, owner.host.id, owner.host.pairedAtEpochMs) }
        val http = NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry))
        val workspace = WorkspaceViewModel(
            WorkspaceRepository(
                InMemoryHostRepository(listOf(owner.host), token),
                registry,
                NetworkModule.provideWorkspaceApi(NetworkModule.provideRetrofit(http, json)),
                SessionExpiry(),
                Lazy { error("notes are not used by search") },
            ),
            DevicePrefs(RuntimeEnvironment.getApplication()),
        )
        val asked = CopyOnWriteArrayList<String>()
        val watched = http.newBuilder().addInterceptor { chain ->
            asked += "${chain.request().method} ${chain.request().url.encodedPath}"
            chain.proceed(chain.request())
        }.build()
        val conversation = ProjectSessionViewModel(
            ProjectSessionRepositoryImpl(
                InMemoryHostRepository(listOf(owner.host), token),
                NetworkModule.provideApiService(NetworkModule.provideRetrofit(watched, json)),
            ),
        )
        val whole = "GET /api/sessions/$sessionId"
        var tapped by mutableStateOf<Pair<String, String>?>(null)
        compose.setContent {
            AgentFlowTheme {
                val target = tapped
                if (target == null) {
                    TranscriptSearchScreen(owner.host, projects, workspace, {}, { _, _ -> }) { id, _, item -> tapped = id to item }
                } else {
                    val state by conversation.state.collectAsState()
                    LaunchedEffect(target) {
                        conversation.setVisible(target.first, true, target.second)
                        conversation.openSession(target.first, focusItemId = target.second)
                    }
                    ProjectSessionScreen(
                        state = state,
                        scope = MobileScope.MOBILE_STANDARD.wire,
                        estopActive = false,
                        hostMode = HostMode.NORMAL,
                        onEditInput = conversation::editInput,
                        onSendMessage = conversation::sendMessage,
                        onLoadModels = { Result.success(emptyList()) },
                        onSelectModel = {},
                        onRetry = {},
                        onBack = {},
                        focusItemId = target.second,
                    )
                }
            }
        }
        compose.runOnIdle { conversation.openSession(sessionId) }
        await { conversation.state.value.messages.size == 20 && conversation.state.value.hasEarlierTurns }
        compose.runOnIdle {
            conversation.editInput("쓰던 글")
            conversation.closeSession(sessionId)
        }
        assertTrue("$whole/snapshot" in asked)
        assertTrue(asked.toString(), whole !in asked)
        asked.clear()
        compose.onNode(hasSetTextAction()).performTextInput("찾을바늘")
        await { compose.onAllNodesWithText("책방 · 긴 대화").fetchSemanticsNodes().isNotEmpty() }
        compose.onNodeWithText("책방 · 긴 대화").performClick()

        await { conversation.state.value.resumesAtMessageId != null }
        await { compose.onAllNodesWithText("찾을바늘 첫 지시").fetchSemanticsNodes().isNotEmpty() }
        compose.onNodeWithText("찾을바늘 첫 지시").assertIsDisplayed()
        compose.onNodeWithText("중간 대화는 생략했어요").assertIsDisplayed()
        compose.onNodeWithText("뒤에 온 말 40 끝").assertDoesNotExist()
        assertEquals("later-21", conversation.state.value.resumesAtMessageId)
        assertTrue(conversation.state.value.messages.none { it.messageId == "later-20" })
        assertTrue("$whole/snapshot" in asked)
        assertTrue(asked.toString(), whole !in asked)
        assertEquals("쓰던 글", conversation.state.value.inputText)
        assertEquals(sessionId, tapped?.first)
        compose.runOnIdle { conversation.closeSession(sessionId) }
    }
}
