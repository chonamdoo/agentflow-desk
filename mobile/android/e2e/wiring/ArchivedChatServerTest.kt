package com.agentflow.mobile.e2e

import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.isSelectable
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import com.agentflow.mobile.InMemoryHostRepository
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.core.network.interceptor.DynamicHostInterceptor
import com.agentflow.mobile.data.repository.WorkspaceRepository
import com.agentflow.mobile.domain.repository.SessionExpiry
import com.agentflow.mobile.domain.repository.WorkspaceEdit
import com.agentflow.mobile.prefs.LastChat
import kotlinx.coroutines.runBlocking
import kotlinx.serialization.json.jsonObject
import org.junit.Assert.assertEquals
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h1400dp-xhdpi")
class ArchivedChatServerTest : PhoneServerCase() {

    private fun readonlyRestore(sessionId: String): Result<String> {
        val token = pairedToken(MobileScope.MOBILE_READONLY)
        val host = Device(token, MobileScope.MOBILE_STANDARD.wire).host
        val registry = ActiveHostRegistry().apply { update(host.baseUrl, token, host.id, host.pairedAtEpochMs) }
        val http = NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry))
        val repository = WorkspaceRepository(
            InMemoryHostRepository(listOf(host), token),
            registry,
            NetworkModule.provideWorkspaceApi(NetworkModule.provideRetrofit(http, json)),
            SessionExpiry(),
        ) { error("Unexpected note") }
        return runBlocking { repository.edit(host, WorkspaceEdit.Archive(sessionId, restore = true)) }
    }

    @Test
    fun aRealArchivedConversationIsReadThenRestoredFromTheScreenAndRefusedForReadonly() {
        val project = newProject("reading-club")
        val kept = newConversation(project, "모임 준비", role = "pm")
        val stored = newConversation(project, "지난 모집", role = "pm")
        fun status() = call("GET", "/api/sessions/$stored").getValue("session").jsonObject.text("status")
        call("POST", "/api/sessions/$stored/archive", "{}")
        assertEquals("archived", status())

        assertEquals("이 기기의 권한으로는 할 수 없습니다. 컴퓨터에서 권한을 확인해 주세요.", readonlyRestore(stored).exceptionOrNull()?.message)
        assertEquals("archived", status())

        fun shown(tag: String) = compose.onAllNodesWithTag(tag).fetchSemanticsNodes().isNotEmpty()
        onPhoneApp(LastChat(project, kept)) { app, _ ->
            awaitText("모임 준비")
            compose.onNode(isSelectable() and hasText("프로젝트")).performClick()
            await { shown("project-$project") }
            compose.onNodeWithTag("project-$project").performClick()
            compose.onNodeWithTag("project-manage-toggle").performScrollTo().performClick()
            compose.onNodeWithText("보관함").performScrollTo().performClick()
            await { shown("archived-open-$stored") }
            compose.onNodeWithTag("archived-open-$stored").performScrollTo().performClick()
            awaitText("보관한 대화라 읽기만 할 수 있어요. 이어서 쓰려면 보관을 해제하세요.")
            compose.onAllNodesWithTag("composer-input").assertCountEquals(0)
            app.onActivity { it.onBackPressedDispatcher.onBackPressed() }
            await { shown("archived-restore-$stored") }
            compose.onNodeWithTag("archived-restore-$stored").performScrollTo().performClick()
            awaitText("지난 모집 대화를 되돌렸어요. 대화 목록에서 열 수 있어요.")
            await { !shown("archived-open-$stored") }
        }
        assertEquals("idle", status())
    }
}
