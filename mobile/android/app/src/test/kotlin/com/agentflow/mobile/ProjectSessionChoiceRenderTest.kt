package com.agentflow.mobile

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.width
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.ui.Modifier
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertHeightIsAtLeast
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.assertIsNotSelected
import androidx.compose.ui.test.assertIsSelected
import androidx.compose.ui.test.assertTextEquals
import androidx.compose.ui.test.hasClickAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.hasSetTextAction
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.BotChatRole
import com.agentflow.mobile.core.model.DeskSnapshot
import com.agentflow.mobile.core.model.EstopState
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.HostMode
import com.agentflow.mobile.core.model.GenUiGateResult
import com.agentflow.mobile.core.model.MessageDelivery
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.ProjectSessionDetail
import com.agentflow.mobile.core.model.ProjectSessionMessage
import com.agentflow.mobile.core.model.ProjectSessionSummary
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.core.network.dto.SessionDetailResponseDto
import com.agentflow.mobile.core.network.dto.SessionItemDto
import com.agentflow.mobile.data.mapper.DeskMappers
import com.agentflow.mobile.domain.mvi.BriefingReducer
import com.agentflow.mobile.domain.mvi.BriefingUiState
import com.agentflow.mobile.domain.mvi.HomeUiState
import com.agentflow.mobile.ui.screens.BriefingScreen
import com.agentflow.mobile.ui.screens.ProjectSessionScreen
import com.agentflow.mobile.ui.screens.SessionMessageRow
import com.agentflow.mobile.viewmodel.ProjectSessionRecallUiState
import com.agentflow.mobile.viewmodel.ProjectSessionUiState
import kotlinx.collections.immutable.persistentListOf
import kotlinx.collections.immutable.toImmutableList
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h800dp-xhdpi")
class ProjectSessionChoiceRenderTest {

    @get:Rule
    val composeRule = createComposeRule()

    private val expressChoice = """
        [{"blockId":"item:0","fenceIndex":0,"block":{"catalogId":"agentflow.a2ui.v1","dataModel":{"selected":""},"root":"root","surfaceId":"express-0","version":"1.0","components":[
        {"child":"c1","component":"Card","id":"root"},
        {"children":["c2","c3","c4","c5"],"component":"Column","id":"c1"},
        {"component":"Text","id":"c2","text":"배포 전략 선택","variant":"h2"},
        {"component":"Text","id":"c3","text":"주의: 프로덕션 트래픽에 즉시 반영됩니다."},
        {"component":"ChoicePicker","id":"c4","options":[{"id":"canary","label":"카나리 배포"},{"id":"bluegreen","label":"블루그린 배포"}],"value":{"@path":"/selected"}},
        {"action":{"event":{"context":{"selected":{"@path":"/selected"}},"name":"choice.submit"}},"child":"c6","component":"Button","id":"c5"},
        {"component":"Text","id":"c6","text":"계속"}
        ]}}]
    """

    private val expressForm = """
        [{"blockId":"item:0","fenceIndex":0,"block":{"catalogId":"agentflow.a2ui.v1","dataModel":{"env":""},"root":"root","surfaceId":"express-0","version":"1.0","components":[
        {"child":"c1","component":"Card","id":"root"},
        {"children":["c2","c3","c4"],"component":"Column","id":"c1"},
        {"component":"Text","id":"c2","text":"배포 정보 입력"},
        {"component":"TextField","id":"c3","label":"대상 환경","value":{"@path":"/env"}},
        {"action":{"event":{"name":"form.submit"}},"child":"c5","component":"Button","id":"c4"},
        {"component":"Text","id":"c5","text":"보내기"}
        ]}}]
    """

    @Test
    fun compactPickerShowsWarningAndWaitsForExplicitSubmit() {
        val submitted = mutableListOf<String>()
        composeRule.setContent {
            AgentFlowTheme(darkTheme = false) {
                Box(Modifier.width(360.dp).verticalScroll(rememberScrollState())) {
                    SessionMessageRow(assistantMessage(blocks = expressChoice), onChoiceSubmit = { submitted += it })
                }
            }
        }
        composeRule.onNodeWithText("배포 전략 선택\n주의: 프로덕션 트래픽에 즉시 반영됩니다.").assertIsDisplayed()
        composeRule.onNodeWithText("계속").performScrollTo().assertIsNotEnabled()
        optionNode("카나리 배포").performScrollTo().performClick()
        assertTrue(submitted.isEmpty())
        composeRule.onNodeWithText("계속").performScrollTo().performClick()
        assertEquals(listOf("카나리 배포"), submitted)
    }

    @Test
    fun formNeedsExplicitTextAndSubmitAndRejectsLateEdits() {
        val submitted = mutableListOf<String>()
        var enabled by mutableStateOf(true)
        composeRule.setContent {
            AgentFlowTheme(darkTheme = true) {
                Box(Modifier.width(360.dp).verticalScroll(rememberScrollState())) {
                    SessionMessageRow(assistantMessage(blocks = expressForm), if (enabled) { text -> submitted += text } else null)
                }
            }
        }
        composeRule.onNodeWithText("보내기").performScrollTo().assertIsNotEnabled()
        composeRule.onNode(hasSetTextAction()).performScrollTo().performTextInput("staging-e2e")
        assertTrue(submitted.isEmpty())
        composeRule.onNodeWithText("보내기").performScrollTo().performClick()
        assertEquals(listOf("배포 정보 입력\n대상 환경: staging-e2e"), submitted)
        composeRule.runOnIdle { enabled = false }
        composeRule.onNodeWithText("보내기").assertIsNotEnabled()
        composeRule.onNodeWithText("staging-e2e").assertIsNotEnabled()
        composeRule.onAllNodes(hasSetTextAction()).assertCountEquals(0)
    }

    @Test
    fun replayedFormDoesNotGainASessionControl() {
        val nodes = expressForm.substringAfter(""""components":""").substringBeforeLast("}}]")
        val blocks = """[{"fenceIndex":0,"block":{"messages":[{"createSurface":{"surfaceId":"s","components":$nodes}}]}}]"""
        val item = assistantMessage(blocks = blocks).genuiBlocks.single() as GenUiGateResult.Allowed
        assertTrue(!item.payload.sessionInput)
    }

    @Test
    fun unrecognizedOrAmbiguousControlsCannotSupplyASessionAction() {
        val cases = listOf(
            expressChoice.replace("bluegreen", "canary"),
            expressChoice.replace("계속", "승인"),
            expressForm.replace("form.submit", "other"),
            expressForm.replace("대상 환경", "비밀번호"),
        )
        for (input in cases) {
            val item = assistantMessage(blocks = input).genuiBlocks.single()
            assertTrue((item as? GenUiGateResult.Allowed)?.payload?.sessionInput != true)
        }
    }

    private val blocksJson = """[{"fenceIndex":0,"block":{"kind":"choice_list","title":"적용 방식","content":{
        "options":[{"id":"a","title":"안 A"},{"id":"b","label":"안 B"},{"id":"c"}],
        "unverified":[{"text":"없는 파일 근거","optionId":"a","field":"pros","origin":"host","code":"file_not_found"}],
        "groundingSkipped":2
    }}}]"""

    private fun assistantMessage(
        id: String = "i1",
        blocks: String = blocksJson,
        text: String = "고르세요\n```a2ui\n{}\n```",
    ): ProjectSessionMessage {
        val item = JsonObject(
            mapOf(
                "id" to JsonPrimitive(id),
                "kind" to JsonPrimitive("assistant_message"),
                "text" to JsonPrimitive(text),
                "genuiBlocks" to Json.parseToJsonElement(blocks),
            ),
        )
        val dto = SessionDetailResponseDto(items = listOf(SessionItemDto(sessionId = "s1", turnId = "t1", position = 1, item = item)))
        return DeskMappers.mapSessionDetail(dto, "s1").messages.single()
    }

    private fun optionNode(name: String) = composeRule.onNode(hasText(name) and hasClickAction())

    @Test
    fun storedExpressReplyDoesNotRepeatSourceOrSubmitOnDisplay() {
        val message = assistantMessage(text = "앞<a2ui>root = Card(Text(\"요약\"))</a2ui>뒤")
        composeRule.setContent {
            AgentFlowTheme(darkTheme = false) {
                Box(Modifier.width(360.dp).verticalScroll(rememberScrollState())) {
                    SessionMessageRow(message, onChoiceSubmit = { error("unexpected submit") })
                }
            }
        }
        composeRule.onNodeWithText("앞뒤").performScrollTo().assertIsDisplayed()
        composeRule.onAllNodesWithText("<a2ui>", substring = true).assertCountEquals(0)
        composeRule.onNodeWithText("선택").performScrollTo().assertIsNotEnabled()
    }

    @Test
    fun latestAssistantCardShowsGroundingNoticesAndNeedsConfirmButtonBeforeSending() {
        val submitted = mutableListOf<String>()
        composeRule.setContent {
            AgentFlowTheme(darkTheme = false) {
                Box(Modifier.width(360.dp).verticalScroll(rememberScrollState())) {
                    SessionMessageRow(assistantMessage(), onChoiceSubmit = { submitted += it })
                }
            }
        }

        composeRule.onNodeWithText("[미확인]").performScrollTo().assertIsDisplayed()
        composeRule.onNodeWithText("검사 생략 2건").performScrollTo().assertIsDisplayed()
        composeRule.onNodeWithText("없는 파일 근거 (파일 없음)", substring = true).performScrollTo().assertIsDisplayed()
        composeRule.onNodeWithText("선택").performScrollTo().assertIsNotEnabled()

        optionNode("안 B").performScrollTo().performClick()

        assertTrue(submitted.isEmpty())
        composeRule.onNodeWithText("선택").performScrollTo().assertIsEnabled().performClick()
        assertEquals(listOf("안 B"), submitted)
    }

    @Test
    fun evidenceLessChoiceMarksTheChosenOptionAsSelected() {
        val submitted = mutableListOf<String>()
        composeRule.setContent {
            AgentFlowTheme(darkTheme = false) {
                Box(Modifier.width(360.dp).verticalScroll(rememberScrollState())) {
                    SessionMessageRow(assistantMessage(blocks = """[{"fenceIndex":0,"block":{"kind":"choice_list","title":"방식","content":{"options":[{"id":"a","title":"안 A"},{"id":"b","title":"안 B"}]}}}]"""), onChoiceSubmit = { submitted += it })
                }
            }
        }

        optionNode("안 A").performScrollTo().assertIsNotSelected()
        optionNode("안 B").performScrollTo().performClick()

        optionNode("안 B").assertIsSelected()
        optionNode("안 A").assertIsNotSelected()
        composeRule.onNodeWithText("선택").performScrollTo().performClick()
        assertEquals(listOf("안 B"), submitted)
    }

    @Test
    fun idOnlyOptionIsShownAndSentByItsId() {
        val submitted = mutableListOf<String>()
        composeRule.setContent {
            AgentFlowTheme(darkTheme = true) {
                Box(Modifier.width(360.dp).verticalScroll(rememberScrollState())) {
                    SessionMessageRow(assistantMessage(), onChoiceSubmit = { submitted += it })
                }
            }
        }

        optionNode("c").performScrollTo().performClick()
        composeRule.onNodeWithText("선택").performScrollTo().performClick()

        assertEquals(listOf("c"), submitted)
    }

    @Test
    fun cardWithoutSubmitCallbackKeepsConfirmDisabledAndOptionsInert() {
        composeRule.setContent {
            AgentFlowTheme(darkTheme = false) {
                Box(Modifier.width(360.dp).verticalScroll(rememberScrollState())) {
                    SessionMessageRow(assistantMessage(), onChoiceSubmit = null)
                }
            }
        }

        composeRule.onAllNodesWithText("안 A").assertCountEquals(1)
        composeRule.onNodeWithText("안 A").performScrollTo().performClick()
        composeRule.onNodeWithText("선택").performScrollTo().assertIsNotEnabled()
    }

    @Test
    fun replayedHistoryNeverEnablesTheConfirmButton() {
        val nodes = """[{"id":"root","component":"Card","child":"col"},{"id":"col","component":"Column","children":["title","list"]},
            {"id":"title","component":"Text","text":"고르기"},{"id":"list","component":"List","children":["a"]},
            {"id":"a","component":"Row","children":["label","pick"]},{"id":"label","component":"Text","text":"안 A"},
            {"id":"pick","component":"ChoicePicker","optionId":"a"}]"""
        val blocks = """[{"fenceIndex":0,"block":{"messages":[{"createSurface":{"surfaceId":"s","components":$nodes}}]}}]"""
        val submitted = mutableListOf<String>()
        composeRule.setContent {
            AgentFlowTheme(darkTheme = false) {
                Box(Modifier.width(360.dp).verticalScroll(rememberScrollState())) {
                    SessionMessageRow(assistantMessage(blocks = blocks), onChoiceSubmit = { submitted += it })
                }
            }
        }

        composeRule.onNodeWithText("안 A").performScrollTo().performClick()
        composeRule.onNodeWithText("선택").performScrollTo().assertIsNotEnabled()
        assertTrue(submitted.isEmpty())
    }

    private fun setScreen(
        state: () -> ProjectSessionUiState,
        submitted: MutableList<String>,
        scope: String = MobileScope.MOBILE_STANDARD.wire,
        onQuoteAnswer: ((String) -> Unit)? = null,
        onReturnToDraft: ((String) -> Unit)? = null,
        estopActive: Boolean = false,
        keepsReturnButton: Boolean = MobileScope.isMobileOwner(scope),
        isOffline: Boolean = false,
    ) {
        composeRule.setContent {
            AgentFlowTheme(darkTheme = false) {
                Box(Modifier.width(360.dp).height(760.dp)) {
                    ProjectSessionScreen(
                        state = state(),
                        scope = scope,
                        onQuoteAnswer = onQuoteAnswer,
                        onReturnToDraft = onReturnToDraft,
                        estopActive = estopActive,
                        keepsReturnButton = keepsReturnButton,
                        isOffline = isOffline,
                        hostMode = HostMode.NORMAL,
                        onEditInput = {},
                        onSendMessage = {},
                        onChoiceSelected = { submitted += it },
                        onLoadModels = { Result.success(emptyList()) },
                        onSelectModel = {},
                        onRetry = {},
                        onBack = {},
                    )
                }
            }
        }
    }

    private fun screenState(status: String, messages: List<ProjectSessionMessage>, isSending: Boolean = false, draft: String = "") =
        ProjectSessionUiState(
            sessionId = "s1",
            session = ProjectSessionSummary(sessionId = "s1", projectId = "p", title = "세션", status = status),
            messages = messages.toImmutableList(),
            isSending = isSending,
            inputText = draft,
        )

    @Test
    fun onlyAnswersOfferTheQuoteButton() {
        val quoted = mutableListOf<String>()
        val messages = listOf(
            ProjectSessionMessage("u1", BotChatRole.USER, "질문"),
            ProjectSessionMessage("a1", BotChatRole.ASSISTANT, "답"),
            ProjectSessionMessage("e1", BotChatRole.ASSISTANT, "오류", isError = true),
        )
        var state by mutableStateOf(screenState("running", messages))
        setScreen({ state }, mutableListOf(), onQuoteAnswer = { quoted += it })

        composeRule.onNodeWithTag("answer-more-e1").assertDoesNotExist()
        composeRule.onNodeWithTag("answer-more-a1").performScrollTo().assertHeightIsAtLeast(44.dp).performClick()
        composeRule.onNodeWithText("하던 일은 두고 잠깐 물어보기").assertDoesNotExist()
        composeRule.onNodeWithText("이 답변으로 이어 묻기").performClick()
        assertEquals(listOf("a1"), quoted)
        composeRule.onNodeWithText("이 답변으로 이어 묻기").assertDoesNotExist()
        state = screenState("archived", messages)
        composeRule.waitForIdle()
        composeRule.onNodeWithTag("answer-more-a1").assertDoesNotExist()
    }

    private val unsentMessages = listOf(
        ProjectSessionMessage("u1", BotChatRole.USER, "보낸 말", typedText = "보낸 말"),
        ProjectSessionMessage("u2", BotChatRole.USER, "못 보낸 말", delivery = MessageDelivery.DROPPED, typedText = "못 보낸 말"),
        ProjectSessionMessage("u3", BotChatRole.USER, "첨부 파일: a.png", delivery = MessageDelivery.DROPPED, hasAttachments = true),
        ProjectSessionMessage("u4", BotChatRole.USER, "보관할 때 남은 말", delivery = MessageDelivery.HELD, typedText = "보관할 때 남은 말"),
        ProjectSessionMessage("u5", BotChatRole.USER, "줄 선 말", delivery = MessageDelivery.QUEUED, typedText = "줄 선 말"),
    )

    @Test
    fun onlyAnUnsentMessageOffersToReturnToTheComposer() {
        val returned = mutableListOf<String>()
        setScreen({ screenState("running", unsentMessages) }, mutableListOf(), onReturnToDraft = { returned += it })

        composeRule.onNodeWithTag("message-unsent-u1").assertDoesNotExist()
        composeRule.onNodeWithTag("message-unsent-u2").assertTextEquals("보내지 않은 말이에요.")
        composeRule.onNodeWithTag("message-unsent-u3").assertTextEquals("보내지 않은 말이에요. 첨부는 다시 골라 주세요.")
        composeRule.onNodeWithTag("message-unsent-u4").assertTextEquals("아직 보내지 않았어요")
        composeRule.onNodeWithTag("message-unsent-u5").assertTextEquals("답변이 끝나면 이어서 볼게요")
        composeRule.onAllNodesWithText("입력창에 넣기").assertCountEquals(1)
        composeRule.onNodeWithTag("message-return-u2").performScrollTo().assertHeightIsAtLeast(44.dp).performClick()
        assertEquals(listOf("u2"), returned)
    }

    @Test
    fun aReadOnlyPhoneSeesTheUnsentNoticeWithoutTheButton() {
        setScreen({ screenState("idle", unsentMessages) }, mutableListOf(), MobileScope.MOBILE_READONLY.wire, onReturnToDraft = {})
        composeRule.onNodeWithTag("message-unsent-u2").assertExists()
        composeRule.onAllNodesWithText("입력창에 넣기").assertCountEquals(0)
    }

    @Test
    fun aHaltedConversationKeepsTheReturnButtonAndItCannotBePressed() {
        setScreen({ screenState("idle", unsentMessages) }, mutableListOf(), onReturnToDraft = {}, estopActive = true)

        composeRule.onNodeWithTag("message-return-u2").performScrollTo().assertIsNotEnabled()
    }

    @Test
    fun anOwnerPhoneKeepsTheReturnButtonOfflineAndItCannotBePressed() {
        setScreen(
            { screenState("idle", unsentMessages) },
            mutableListOf(),
            MobileScope.MOBILE_READONLY.wire,
            onReturnToDraft = {},
            keepsReturnButton = true,
            isOffline = true,
        )

        composeRule.onNodeWithTag("message-return-u2").performScrollTo().assertIsNotEnabled()
    }

    @Test
    fun theReturnButtonWaitsWhileAQuoteIsBeingChecked() {
        setScreen(
            { screenState("idle", unsentMessages).copy(recall = ProjectSessionRecallUiState(isVerifyingForSend = true)) },
            mutableListOf(),
            onReturnToDraft = {},
        )

        composeRule.onNodeWithTag("message-return-u2").performScrollTo().assertIsNotEnabled()
    }

    @Test
    fun aWaitingMessageDoesNotCloseTheHomeConversationsChoice() {
        val detail = ProjectSessionDetail(
            session = ProjectSessionSummary(sessionId = "s1", projectId = "", title = "홈", status = "idle"),
            messages = persistentListOf(
                assistantMessage(),
                ProjectSessionMessage("u2", BotChatRole.USER, "줄 선 말", delivery = MessageDelivery.HELD),
            ),
        )
        val state = BriefingReducer.messagesLoaded(BriefingUiState(sessionId = "s1"), detail)
        val home = HomeUiState(
            activeHost = HostProfile(
                id = "host-1",
                displayName = "Studio Mac",
                baseUrl = "http://127.0.0.1:19129",
                transportKind = TailscaleTransportKind.LAN_FALLBACK,
                scope = MobileScope.MOBILE_STANDARD.wire,
            ),
            snapshot = DeskSnapshot(
                serverVersion = "0.7.14",
                generatedAt = "2026-12-13T00:00:00Z",
                estop = EstopState(active = false),
                bots = emptyList(),
                approvals = emptyList(),
                rooms = emptyList(),
                boardCards = emptyList(),
                notifications = emptyList(),
                evidence = emptyList(),
                orchestratorSessionId = "s1",
            ),
        )
        val submitted = mutableListOf<String>()
        composeRule.setContent {
            AgentFlowTheme(darkTheme = false) {
                Box(Modifier.width(360.dp).height(760.dp)) {
                    BriefingScreen(
                        home = home, state = state,
                        unreadCount = 0, pendingConfirmCount = 0, estopActive = false, nowMs = 1_733_700_000_000L,
                        onEdit = {}, onSend = {}, onRetry = {}, onOpenSettings = {}, onOpenNotifications = {},
                        onOpenHalt = {}, onOpenPairing = {}, onOpenApprovals = {},
                        activeScope = MobileScope.MOBILE_STANDARD.wire,
                        onChoiceSelected = { submitted += it },
                    )
                }
            }
        }

        composeRule.onNodeWithText("다음에 할 일 정리하기").assertExists()
        optionNode("안 A").performScrollTo().performClick()
        composeRule.onNodeWithText("선택").performScrollTo().assertIsEnabled().performClick()
        assertEquals(listOf("안 A"), submitted)
    }

    @Test
    fun unsentMessagesReadTheSameForEveryProvider() {
        var provider by mutableStateOf("claude")
        setScreen(
            { screenState("idle", unsentMessages).let { it.copy(session = it.session?.copy(provider = provider)) } },
            mutableListOf(),
            onReturnToDraft = {},
        )

        listOf("claude", "codex", "agy", "local-llm").forEach { name ->
            composeRule.runOnIdle { provider = name }
            composeRule.onNodeWithTag("message-unsent-u2").assertTextEquals("보내지 않은 말이에요.")
            composeRule.onAllNodesWithText("입력창에 넣기").assertCountEquals(1)
        }
    }

    @Test
    fun anUnsentMessageDoesNotCloseTheLastAnswersChoice() {
        val submitted = mutableListOf<String>()
        val messages = listOf(assistantMessage(), ProjectSessionMessage("u2", BotChatRole.USER, "못 보낸 말", delivery = MessageDelivery.DROPPED))
        setScreen({ screenState("idle", messages) }, submitted)
        optionNode("안 A").performScrollTo().performClick()
        composeRule.onNodeWithText("선택").performScrollTo().assertIsEnabled().performClick()
        assertEquals(listOf("안 A"), submitted)
    }

    @Test
    fun aReadOnlyPhoneHasNoQuoteButton() {
        val messages = listOf(ProjectSessionMessage("a1", BotChatRole.ASSISTANT, "답"))
        setScreen({ screenState("idle", messages) }, mutableListOf(), MobileScope.MOBILE_READONLY.wire, onQuoteAnswer = {})
        composeRule.onNodeWithTag("answer-copy-a1").assertExists()
        composeRule.onNodeWithTag("answer-more-a1").assertDoesNotExist()
    }

    @Test
    fun aConversationThatIsGoneShowsNoAnswerInProgress() {
        val messages = listOf(ProjectSessionMessage("u1", BotChatRole.USER, "질문"))
        var state by mutableStateOf(screenState("running", messages))
        setScreen({ state }, mutableListOf())
        composeRule.onNodeWithText("응답을 생성하고 있습니다…").assertExists()
        state = screenState("running", messages).copy(isUnavailable = true)
        composeRule.waitForIdle()
        composeRule.onNodeWithTag("conversation-unavailable").assertExists()
        composeRule.onNodeWithText("응답을 생성하고 있습니다…").assertDoesNotExist()
    }

    @Test
    fun screenSubmitsTheChosenNameFromTheLastAssistantCard() {
        val submitted = mutableListOf<String>()
        setScreen({ screenState("idle", listOf(assistantMessage()), draft = "내 초안") }, submitted)

        optionNode("안 A").performScrollTo().performClick()
        composeRule.onNodeWithText("선택").performScrollTo().assertIsEnabled().performClick()

        assertEquals(listOf("안 A"), submitted)
    }

    @Test
    fun screenDisablesCardOnceAUserMessageFollowsItAndWhilePendingArchivedOrRunning() {
        val answered = listOf(assistantMessage(), ProjectSessionMessage("u2", BotChatRole.USER, "답변 완료"))
        val cases = listOf(
            screenState("idle", answered),
            screenState("idle", listOf(assistantMessage()), isSending = true),
            screenState("archived", listOf(assistantMessage())),
            screenState("running", listOf(assistantMessage())),
        )
        val submitted = mutableListOf<String>()
        var current by mutableStateOf(cases.first())
        setScreen({ current }, submitted)

        cases.forEach { state ->
            current = state
            composeRule.waitForIdle()

            composeRule.onNodeWithText("안 A").performScrollTo().performClick()
            composeRule.onNodeWithText("선택").performScrollTo().assertIsNotEnabled()
        }
        assertTrue(submitted.isEmpty())
    }
}
