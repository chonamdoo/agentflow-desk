package com.agentflow.mobile.e2e

import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.navigation3.runtime.NavKey
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.ChatAttachmentDraft
import com.agentflow.mobile.core.model.ChatModelOption
import com.agentflow.mobile.core.model.HostMode
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.QuoteRef
import com.agentflow.mobile.domain.repository.ProjectSessionRepository
import com.agentflow.mobile.domain.repository.SentMessage
import com.agentflow.mobile.navigation.AppDestination
import com.agentflow.mobile.ui.FollowNewSession
import com.agentflow.mobile.ui.screens.ProjectSessionScreen
import com.agentflow.mobile.viewmodel.ProjectSessionViewModel
import java.io.File
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h800dp-xhdpi")
class FollowNewSessionServerTest : WiringServerCase() {
    private fun answerAtOnce() = File(root, "bin/claude").writeText(
        listOf(
            "#!/bin/sh",
            "IFS= read -r first || first=",
            "printf '%s\\n' '{\"type\":\"result\",\"subtype\":\"success\",\"result\":\"답했어요\",\"session_id\":\"cl-1\"}'",
        ).joinToString("\n", postfix = "\n"),
    )

    @Test
    fun aReplyFromTodaysServerKeepsThePhoneOnTheSameConversation() {
        answerAtOnce()
        val sessionId = createSession("머무는 대화")
        val owner = Device(pairedToken(MobileScope.MOBILE_STANDARD), MobileScope.MOBILE_STANDARD.wire)
        val staleReadonly = Device(pairedToken(MobileScope.MOBILE_READONLY), MobileScope.MOBILE_STANDARD.wire)

        val refused = runBlocking { staleReadonly.sessions.sendMessage(sessionId, "보면 안 되는 말") }
        assertTrue(refused.isFailure)

        val conversation = ProjectSessionViewModel(owner.sessions)
        val stack = mutableStateListOf<NavKey>(AppDestination.Home, AppDestination.ProjectSession(sessionId, "책방"))
        compose.setContent {
            val state by conversation.state.collectAsState()
            AgentFlowTheme {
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
                )
                FollowNewSession(state, sessionId, stack) {}
            }
        }
        compose.runOnIdle { conversation.openSession(sessionId) }
        await { conversation.state.value.session != null }
        compose.runOnIdle { conversation.editInput("지금 서버로 보낸 말") }
        compose.onNodeWithContentDescription("보내기").performClick()

        fun stored() = call("GET", "/api/sessions/$sessionId").toString()
        await { "답했어요" in stored() }
        compose.runOnIdle { conversation.refresh() }
        await { compose.onAllNodesWithText("답했어요", substring = true).fetchSemanticsNodes().isNotEmpty() }
        assertEquals(sessionId, conversation.state.value.sessionId)
        assertEquals("", conversation.state.value.inputText)
        assertEquals(AppDestination.ProjectSession(sessionId, "책방"), stack.last())
        assertTrue(compose.onAllNodesWithText("지금 서버로 보낸 말", substring = true).fetchSemanticsNodes().isNotEmpty())
        assertTrue("지금 서버로 보낸 말" in stored())
        assertTrue("보면 안 되는 말" !in stored())
        compose.runOnIdle { conversation.closeSession(sessionId) }
    }

    @Test
    fun theOldConversationOpensAnArchivedNewOneAsArchived() {
        answerAtOnce()
        val oldId = createSession("이전 대화")
        val newId = createSession("새로 이어진 대화")
        val owner = Device(pairedToken(MobileScope.MOBILE_STANDARD), MobileScope.MOBILE_STANDARD.wire)
        val moving = object : ProjectSessionRepository by owner.sessions {
            override suspend fun deliverMessage(
                sessionId: String,
                text: String,
                selection: ChatModelOption?,
                attachments: List<ChatAttachmentDraft>,
                quoteRefs: List<QuoteRef>,
                excludeMemoryIds: List<String>,
                clientMessageId: String?,
            ): Result<SentMessage> = owner.sessions
                .deliverMessage(sessionId, text, selection, attachments, quoteRefs, excludeMemoryIds, clientMessageId)
                .map { SentMessage(it.status, newId) }
        }
        val conversation = ProjectSessionViewModel(moving)
        val opened = mutableListOf<String>()
        compose.setContent {
            val state by conversation.state.collectAsState()
            AgentFlowTheme {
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
                    onOpenExistingSession = { id, _ -> opened += id },
                )
            }
        }
        compose.runOnIdle { conversation.openSession(oldId) }
        await { conversation.state.value.session != null }
        compose.runOnIdle { conversation.editInput("옮겨질 말") }
        compose.onNodeWithContentDescription("보내기").performClick()
        await { conversation.state.value.continuedSessionId == newId }

        call("POST", "/api/sessions/$newId/archive", "{}")
        compose.onNodeWithTag("continued-conversation").performScrollTo()
        compose.onNodeWithContentDescription("새 대화 열기").performClick()
        assertEquals(listOf(newId), opened)

        compose.runOnIdle { conversation.openSession(newId) }
        await { conversation.state.value.session?.isArchived == true }
        compose.runOnIdle { conversation.openSession(oldId) }
        await { conversation.state.value.continuedSessionId == newId }
        compose.runOnIdle { conversation.closeSession(oldId) }
    }
}
