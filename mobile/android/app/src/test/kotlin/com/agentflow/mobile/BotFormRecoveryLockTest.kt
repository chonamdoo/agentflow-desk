package com.agentflow.mobile

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.assertTextEquals
import androidx.compose.ui.test.click
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performSemanticsAction
import androidx.compose.ui.test.performTextReplacement
import androidx.compose.ui.test.performTouchInput
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.AgentHueSlot
import com.agentflow.mobile.core.model.BotCharacterState
import com.agentflow.mobile.core.model.BotSummary
import com.agentflow.mobile.core.model.CardState
import com.agentflow.mobile.core.model.GenUiAllowedKind
import com.agentflow.mobile.core.model.GenUiFormField
import com.agentflow.mobile.core.model.GenUiGateResult
import com.agentflow.mobile.core.model.GenUiPayload
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.domain.mvi.BotChatComposerState
import com.agentflow.mobile.domain.mvi.BotLiveUiState
import com.agentflow.mobile.domain.mvi.InboxUiState
import com.agentflow.mobile.domain.usecase.GenUiHold
import com.agentflow.mobile.ui.screens.BotThreadScreen
import kotlinx.collections.immutable.persistentListOf
import kotlinx.collections.immutable.persistentMapOf
import kotlinx.collections.immutable.toImmutableList
import kotlinx.coroutines.flow.MutableStateFlow
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h844dp-xhdpi")
class BotFormRecoveryLockTest {
    @get:Rule
    val compose = createComposeRule()

    private val owner = MobileScope.MOBILE_STANDARD.wire
    private val submitted = mutableListOf<String>()
    private val sent = mutableListOf<Map<String, String>>()
    private var hold by mutableStateOf(GenUiHold())
    private var fields by mutableStateOf(emptyList<GenUiFormField>())
    private val bot = BotSummary(
        botId = "first",
        slug = "first",
        displayName = "작업 봇",
        role = "worker",
        cardState = CardState.IDLE,
        characterState = BotCharacterState.IDLE,
        hueSlot = AgentHueSlot.SLOT_1,
        policyEpoch = 1,
    )

    private fun field(index: Int, value: String = "값 $index") =
        GenUiFormField(id = "f$index", label = "항목 $index", value = value, required = true)

    private fun show(fieldCount: Int, initial: GenUiHold) {
        hold = initial
        fields = List(fieldCount) { field(it) }
        compose.setContent {
            val form = GenUiGateResult.Allowed(
                id = "genui:b1",
                botDisplayName = "작업 봇",
                kind = GenUiAllowedKind.FORM,
                title = "배포 대상 확인",
                payload = GenUiPayload(fields = fields.toImmutableList()),
                blockId = "b1",
                submitLabel = "제출",
            )
            AgentFlowTheme(darkTheme = false) {
                BotThreadScreen(
                    bot = bot,
                    live = BotLiveUiState(bot = bot, genUiBlocks = persistentListOf(form), genUiHold = hold),
                    composerStateFlow = MutableStateFlow(BotChatComposerState()),
                    inbox = InboxUiState(),
                    nowMs = 0L,
                    dispatchInbox = {},
                    formStates = persistentMapOf(),
                    onSubmitForm = { block, values ->
                        submitted += block.blockId
                        sent += values
                    },
                    onEditChatInput = {},
                    onSendChatMessage = {},
                    onLoadModels = { Result.success(emptyList()) },
                    onSelectModel = {},
                    onOpenApproval = {},
                    onBack = {},
                    scope = owner,
                    grantedScope = owner,
                )
            }
        }
    }

    @Test
    fun inlineSubmitFollowsTheHoldOfItsOwnCard() {
        show(fieldCount = 1, initial = GenUiHold(heldBlockIds = setOf("b1")))
        compose.onNodeWithText("제출").assertIsDisplayed().assertIsNotEnabled().performTouchInput { click() }
        compose.onNodeWithTag("genui-lock-notice").assertIsDisplayed().assertTextEquals("대화 상태를 확인하고 있습니다…")
        compose.runOnIdle {
            assertEquals(emptyList<String>(), submitted)
            hold = GenUiHold(heldBlockIds = setOf("b2"))
        }
        compose.onNodeWithTag("genui-lock-notice").assertDoesNotExist()
        compose.onNodeWithText("제출").assertIsEnabled().performTouchInput { click() }
        compose.runOnIdle { assertEquals(listOf("b1"), submitted) }
    }

    @Test
    fun recoveredFieldsReplaceOldDefaultsButKeepWhatTheUserTyped() {
        show(fieldCount = 2, initial = GenUiHold())
        compose.onNodeWithText("값 0").performTextReplacement("직접 입력")
        compose.runOnIdle { fields = listOf(field(0, "새 값 0"), field(1, "새 값 1"), field(2)) }
        compose.onNodeWithText("제출").assertIsEnabled().performTouchInput { click() }
        compose.runOnIdle {
            assertEquals(listOf(mapOf("f0" to "직접 입력", "f1" to "새 값 1", "f2" to "값 2")), sent)
        }
    }

    @Test
    fun aLockedFormKeepsWhatTheUserTyped() {
        show(fieldCount = 1, initial = GenUiHold())
        compose.onNodeWithText("값 0").performTextReplacement("직접 입력")
        compose.runOnIdle { hold = GenUiHold(heldBlockIds = setOf("b1")) }
        compose.onNodeWithText("직접 입력").assertIsDisplayed()
        compose.onNodeWithText("제출").assertIsNotEnabled()
        compose.runOnIdle { hold = GenUiHold() }
        compose.onNodeWithText("제출").assertIsEnabled().performTouchInput { click() }
        compose.runOnIdle { assertEquals(listOf(mapOf("f0" to "직접 입력")), sent) }
    }

    @Test
    fun openSheetLocksDuringAThreadHoldAndReopensWhenRecovered() {
        show(fieldCount = 4, initial = GenUiHold())
        compose.onNodeWithText("4개 항목 · 4개 채움").performScrollTo().performTouchInput { click() }
        compose.onNodeWithText("제출").performScrollTo().assertIsEnabled()
        compose.runOnIdle { hold = GenUiHold(isThreadHeld = true) }
        compose.onNodeWithText("제출").performScrollTo().assertIsNotEnabled()
            .performSemanticsAction(SemanticsActions.OnClick)
        compose.runOnIdle {
            assertEquals(emptyList<String>(), submitted)
            hold = GenUiHold(isThreadHeld = true, recoveredBlockIds = setOf("b1"))
        }
        compose.onNodeWithText("제출").performScrollTo().assertIsEnabled()
            .performSemanticsAction(SemanticsActions.OnClick)
        compose.runOnIdle { assertEquals(listOf("b1"), submitted) }
    }
}
