package com.agentflow.mobile

import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.BotChatRole
import com.agentflow.mobile.core.model.ChatAttachmentDraft
import com.agentflow.mobile.core.model.ChatModelOption
import com.agentflow.mobile.core.model.HostMode
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.ProjectSessionDetail
import com.agentflow.mobile.core.model.ProjectSessionMessage
import com.agentflow.mobile.core.model.ProjectSessionSummary
import com.agentflow.mobile.core.model.QuoteRef
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.domain.repository.SentMessage
import com.agentflow.mobile.ui.screens.ProjectSessionScreen
import com.agentflow.mobile.viewmodel.ProjectSessionViewModel
import java.io.IOException
import kotlinx.collections.immutable.persistentListOf
import kotlinx.coroutines.CompletableDeferred
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h1400dp-xhdpi")
class ContinuedConversationTest {
    @get:Rule
    val compose = createComposeRule()

    private class Desk : TestProjectSessionRepository {
        var answer = CompletableDeferred<SentMessage>()
        val gone = mutableSetOf<String>()
        var failing = false

        override suspend fun loadSession(sessionId: String): Result<ProjectSessionDetail> =
            if (sessionId in gone) {
                Result.failure(IllegalStateException("없는 대화"))
            } else {
                Result.success(
                    ProjectSessionDetail(
                        session = ProjectSessionSummary(sessionId, "one", sessionId, "idle", provider = "local-llm"),
                        messages = persistentListOf(ProjectSessionMessage("m-$sessionId", BotChatRole.USER, "$sessionId 의 말")),
                    ),
                )
            }

        override suspend fun sendMessage(sessionId: String, text: String, selection: ChatModelOption?): Result<String> =
            error("deliverMessage carries the send")

        override suspend fun deliverMessage(
            sessionId: String,
            text: String,
            selection: ChatModelOption?,
            attachments: List<ChatAttachmentDraft>,
            quoteRefs: List<QuoteRef>,
            excludeMemoryIds: List<String>,
            clientMessageId: String?,
        ): Result<SentMessage> =
            if (failing) Result.failure(IOException("끊김")) else Result.success(answer.await())
    }

    private val desk = Desk()
    private val opened = mutableListOf<Pair<String, String>>()

    private fun computer(id: String) = HostProfile(
        id = id,
        displayName = id,
        baseUrl = "http://$id",
        scope = MobileScope.MOBILE_STANDARD.wire,
        transportKind = TailscaleTransportKind.LAN_FALLBACK,
        isActive = id == "first",
    )

    private val hosts = InMemoryHostRepository(listOf(computer("first"), computer("second")))

    private fun show(): ProjectSessionViewModel {
        val conversation = ProjectSessionViewModel(desk, hostRepository = hosts)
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
                    onOpenExistingSession = { id, name -> opened += id to name },
                )
            }
        }
        return conversation
    }

    private fun ProjectSessionViewModel.open(sessionId: String) {
        compose.runOnIdle { openSession(sessionId, projectName = "책방") }
        compose.waitForIdle()
    }

    private fun ProjectSessionViewModel.send(returned: String?) {
        desk.answer = CompletableDeferred()
        compose.runOnIdle {
            editInput("이어서 해 줘")
            sendMessage()
        }
        compose.waitForIdle()
        compose.runOnIdle { desk.answer.complete(SentMessage("running", returned)) }
        compose.waitForIdle()
    }

    private fun ProjectSessionViewModel.sendWaiting(): CompletableDeferred<SentMessage> {
        val answer = CompletableDeferred<SentMessage>()
        desk.answer = answer
        compose.runOnIdle {
            editInput("이어서 해 줘")
            sendMessage()
        }
        compose.waitForIdle()
        return answer
    }

    private fun answer(waiting: CompletableDeferred<SentMessage>, returned: String?) {
        compose.runOnIdle { waiting.complete(SentMessage("running", returned)) }
        compose.waitForIdle()
    }

    private fun card() = compose.onNodeWithTag("continued-conversation")

    private fun ProjectSessionViewModel.finish() {
        compose.runOnIdle { closeSession() }
        compose.waitForIdle()
    }

    @Test
    fun theOldConversationOffersTheNewOneAndKeepsWhatWasBeingWritten() {
        val conversation = show()
        conversation.open("s1")
        conversation.send("s2")
        compose.runOnIdle { conversation.editInput("여기에 쓰던 글") }
        conversation.open("s2")
        card().assertDoesNotExist()

        conversation.open("s1")

        card().assertIsDisplayed()
        compose.onNodeWithText("새 대화에서 이어졌어요").assertIsDisplayed()
        compose.onNodeWithText("마지막에 보낸 말은 새 대화로 이어졌어요. 여기 있던 대화와 쓰던 글은 그대로 남아 있어요.")
            .assertIsDisplayed()
        compose.onNodeWithText("s1 의 말").assertIsDisplayed()
        compose.onNodeWithContentDescription("새 대화 열기").performClick()
        assertEquals(listOf("s2" to "책방"), opened)
        assertEquals("여기에 쓰던 글", conversation.state.value.inputText)
        conversation.finish()
    }

    @Test
    fun anOrdinaryConversationHasNoCard() {
        val conversation = show()
        conversation.open("s1")
        card().assertDoesNotExist()
        conversation.send("s1")
        card().assertDoesNotExist()
        conversation.send(null)
        card().assertDoesNotExist()
        conversation.finish()
    }

    @Test
    fun anotherComputerAndAnotherConversationNeverShowIt() {
        val conversation = show()
        conversation.open("s1")
        conversation.send("s2")
        conversation.open("s3")
        card().assertDoesNotExist()

        compose.runOnIdle {
            hosts.activeProfile.value = computer("second")
            conversation.resetConnection()
        }
        conversation.open("s1")
        card().assertDoesNotExist()
        assertNull(conversation.state.value.continuedSessionId)

        compose.runOnIdle {
            hosts.activeProfile.value = computer("first")
            conversation.resetConnection()
        }
        conversation.open("s1")
        card().assertIsDisplayed()
        conversation.finish()
    }

    @Test
    fun aMessageKeptInTheOldConversationTakesTheCardAwayForGood() {
        val conversation = show()
        conversation.open("s1")
        listOf(null, "s1").forEach { kept ->
            conversation.send("s2")
            conversation.open("s2")
            conversation.open("s1")
            card().assertIsDisplayed()

            conversation.send(kept)
            card().assertDoesNotExist()

            conversation.open("s3")
            conversation.open("s1")
            card().assertDoesNotExist()
            assertNull(conversation.state.value.continuedSessionId)
        }
        conversation.finish()
    }

    @Test
    fun movingOnAgainPointsTheCardAtTheLatestConversation() {
        val conversation = show()
        conversation.open("s1")
        conversation.send("s2")
        conversation.open("s2")
        conversation.open("s1")
        conversation.send("s4")
        conversation.open("s4")
        conversation.open("s1")

        card().assertIsDisplayed()
        compose.onNodeWithContentDescription("새 대화 열기").performClick()
        assertEquals(listOf("s4" to "책방"), opened)
        conversation.finish()
    }

    @Test
    fun anOlderAnswerThatArrivesLateLeavesTheNewerResult() {
        val conversation = show()
        listOf("s4" to "s4", "s1" to null).forEach { (returned, shown) ->
            conversation.open("s1")
            val older = conversation.sendWaiting()
            conversation.open("s3")
            conversation.open("s1")
            val newer = conversation.sendWaiting()

            answer(newer, returned)
            answer(older, "s2")

            assertEquals(shown, conversation.state.value.continuedSessionId)
            conversation.open("s3")
            conversation.open("s1")
            assertEquals(shown, conversation.state.value.continuedSessionId)
        }
        conversation.finish()
    }

    @Test
    fun anAnswerFromTheOtherComputerLeavesThisComputersRecordAlone() {
        val conversation = show()
        conversation.open("s1")
        val beforeSwitch = conversation.sendWaiting()
        compose.runOnIdle { hosts.activeProfile.value = computer("second") }
        answer(beforeSwitch, "s2")
        assertNull(conversation.state.value.continuedSessionId)
        assertNull(conversation.state.value.followSessionId)
        card().assertDoesNotExist()

        compose.runOnIdle { conversation.resetConnection() }
        conversation.open("s1")
        val beforeSwitchBack = conversation.sendWaiting()
        compose.runOnIdle {
            hosts.activeProfile.value = computer("first")
            conversation.resetConnection()
        }
        conversation.open("s1")
        conversation.send("s5")
        answer(beforeSwitchBack, "s6")
        assertEquals("s5", conversation.state.value.continuedSessionId)
        conversation.finish()
    }

    @Test
    fun aFailedSendInTheOldConversationKeepsTheCard() {
        val conversation = show()
        conversation.open("s1")
        conversation.send("s2")
        conversation.open("s2")
        conversation.open("s1")
        desk.failing = true
        compose.runOnIdle {
            conversation.editInput("다시 해 줘")
            conversation.sendMessage()
        }
        compose.waitForIdle()

        card().assertIsDisplayed()
        assertEquals("s2", conversation.state.value.continuedSessionId)
        conversation.finish()
    }

    @Test
    fun aPersonWhoLeftBeforeTheAnswerStillFindsTheCard() {
        val conversation = show()
        conversation.open("s1")
        desk.answer = CompletableDeferred()
        compose.runOnIdle {
            conversation.editInput("이어서 해 줘")
            conversation.sendMessage()
        }
        conversation.open("s3")
        compose.runOnIdle { desk.answer.complete(SentMessage("running", "s2")) }
        compose.waitForIdle()
        card().assertDoesNotExist()

        conversation.open("s1")

        card().assertIsDisplayed()
        conversation.finish()
    }

    @Test
    fun aNewConversationThatIsGoneSaysSoAndTheOldOneStays() {
        val conversation = show()
        conversation.open("s1")
        conversation.send("s2")
        desk.gone += "s2"
        conversation.open("s1")
        compose.onNodeWithContentDescription("새 대화 열기").performClick()
        assertEquals(listOf("s2" to "책방"), opened)

        conversation.open("s2")
        compose.onNodeWithText("대화를 불러오지 못했습니다").assertIsDisplayed()
        card().assertDoesNotExist()

        conversation.open("s1")
        card().assertIsDisplayed()
        compose.onNodeWithText("s1 의 말").assertIsDisplayed()
        conversation.finish()
    }
}
