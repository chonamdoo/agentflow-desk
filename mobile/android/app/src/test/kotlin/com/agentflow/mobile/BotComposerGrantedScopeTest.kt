package com.agentflow.mobile

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.click
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performSemanticsAction
import androidx.compose.ui.test.performTouchInput
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.AgentHueSlot
import com.agentflow.mobile.core.model.BotCharacterState
import com.agentflow.mobile.core.model.BotSummary
import com.agentflow.mobile.core.model.CardState
import com.agentflow.mobile.core.model.ChatAttachmentDraft
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.domain.mvi.BotChatComposerState
import com.agentflow.mobile.domain.mvi.BotLiveUiState
import com.agentflow.mobile.domain.mvi.InboxUiState
import com.agentflow.mobile.ui.screens.BotThreadScreen
import kotlinx.collections.immutable.persistentListOf
import kotlinx.collections.immutable.persistentMapOf
import kotlinx.coroutines.flow.MutableStateFlow
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h740dp-xhdpi")
class BotComposerGrantedScopeTest {
    @get:Rule
    val compose = createComposeRule()

    private val readOnlyNotice = "보기만 권한에서는 메시지를 보낼 수 없습니다."
    private val calls = mutableListOf<String>()
    private val composer = MutableStateFlow(BotChatComposerState())
    private var bot by mutableStateOf(
        BotSummary(
            botId = "first",
            slug = "first",
            displayName = "작업 봇",
            role = "worker",
            cardState = CardState.IDLE,
            characterState = BotCharacterState.IDLE,
            hueSlot = AgentHueSlot.SLOT_1,
            policyEpoch = 1,
        ),
    )

    private val owner = MobileScope.MOBILE_STANDARD.wire
    private val readOnly = MobileScope.MOBILE_READONLY.wire
    private val checkingNotice = "대화 상태를 확인하고 있습니다…"
    private var scope by mutableStateOf(readOnly)
    private var granted by mutableStateOf<String?>(null)

    private fun show() {
        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                BotThreadScreen(
                    bot = bot,
                    live = BotLiveUiState(bot = bot),
                    composerStateFlow = composer,
                    inbox = InboxUiState(),
                    nowMs = 0L,
                    dispatchInbox = {},
                    formStates = persistentMapOf(),
                    onSubmitForm = { _, _ -> },
                    onEditChatInput = { calls += "edit" },
                    onAddChatAttachment = { calls += "attach" },
                    onRemoveChatAttachment = { calls += "remove" },
                    onSendChatMessage = { calls += "send" },
                    onToggleDeepDrill = { calls += "drill" },
                    onToggleBotPaused = { calls += "pause" },
                    onLoadModels = {
                        calls += "models"
                        Result.success(emptyList())
                    },
                    onSelectModel = { calls += "model" },
                    onOpenApproval = {},
                    onBack = {},
                    scope = scope,
                    grantedScope = granted,
                )
            }
        }
    }

    private fun press(description: String) {
        compose.onNodeWithContentDescription(description).assertIsNotEnabled().performTouchInput { click() }
    }

    @Test
    fun ownerNeverSeesReadOnlyNoticeWhileScopeLoads() {
        composer.value = BotChatComposerState(input = "초안")
        show()
        compose.onNodeWithText(readOnlyNotice).assertDoesNotExist()
        compose.onNodeWithText(checkingNotice).assertIsDisplayed()
        press("보내기")
        compose.runOnIdle {
            assertEquals(emptyList<String>(), calls)
            granted = owner
        }
        compose.onNodeWithText(readOnlyNotice).assertDoesNotExist()
        compose.onNodeWithText(checkingNotice).assertDoesNotExist()
        compose.onNodeWithTag("composer-input").assertIsEnabled()
        compose.runOnIdle { scope = owner }
        compose.onNodeWithText(readOnlyNotice).assertDoesNotExist()
        compose.onNodeWithContentDescription("보내기").assertIsEnabled()
    }

    @Test
    fun unrecognizedScopeStaysLocked() {
        composer.value = BotChatComposerState(input = "초안")
        granted = "mobile:future"
        show()
        compose.onNodeWithText(readOnlyNotice).assertIsDisplayed()
        press("보내기")
        compose.runOnIdle { assertEquals(emptyList<String>(), calls) }
    }

    @Test
    fun draftAndAttachmentSurviveWhenScopeBecomesReadOnly() {
        val attachment = ChatAttachmentDraft("a1", "note.txt", "text/plain", "bm90ZQ==", 4)
        val draft = BotChatComposerState(input = "쓰던 초안", attachments = persistentListOf(attachment))
        composer.value = draft
        scope = owner
        granted = owner
        show()
        compose.onNodeWithTag("composer-input").assertIsEnabled()
        compose.runOnIdle {
            scope = readOnly
            granted = readOnly
        }
        compose.onNodeWithText("쓰던 초안").assertIsDisplayed()
        compose.onNodeWithText("note.txt").assertIsDisplayed()
        compose.onNodeWithTag("composer-input").assertIsNotEnabled()
        compose.onNodeWithText(readOnlyNotice).assertIsDisplayed()
        press("보내기")
        press("첨부 삭제")
        compose.onNodeWithContentDescription("첨부 삭제").performSemanticsAction(SemanticsActions.OnClick)
        compose.runOnIdle {
            assertEquals(emptyList<String>(), calls)
            assertEquals(draft, composer.value)
            scope = owner
            granted = owner
        }
        compose.onNodeWithContentDescription("첨부 삭제").assertIsEnabled().performTouchInput { click() }
        compose.runOnIdle { assertEquals(listOf("remove"), calls) }
    }

    @Test
    fun readOnlyGrantStaysLockedEvenWhenActionScopeIsOwner() {
        composer.value = BotChatComposerState(input = "초안")
        scope = owner
        granted = readOnly
        show()
        compose.onNodeWithText(readOnlyNotice).assertIsDisplayed()
        compose.onNodeWithTag("composer-input").assertIsNotEnabled()
        press("보내기")
        compose.runOnIdle { assertEquals(emptyList<String>(), calls) }
    }

    @Test
    fun openInputToolsLockWhenScopeBecomesReadOnly() {
        scope = owner
        granted = owner
        show()
        compose.onNodeWithContentDescription("입력 도구").performTouchInput { click() }
        compose.onNodeWithText("파일 추가").assertIsEnabled()
        compose.onNodeWithTag("composer-voice-mic").assertIsEnabled()
        compose.runOnIdle {
            scope = readOnly
            granted = readOnly
        }
        compose.onNodeWithText("파일 추가").assertIsNotEnabled()
        compose.onNodeWithText("음성으로 입력").assertIsDisplayed()
        compose.onNodeWithTag("composer-voice-mic").assertIsNotEnabled()
    }
}
