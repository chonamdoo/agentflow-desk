package com.agentflow.mobile

import androidx.compose.foundation.layout.Column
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
import com.agentflow.mobile.domain.mvi.FormSubmitState
import com.agentflow.mobile.domain.mvi.InboxUiState
import com.agentflow.mobile.ui.screens.BotThreadScreen
import com.agentflow.mobile.ui.screens.GenUiSubmitAction
import com.agentflow.mobile.ui.screens.botComposerLockReason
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
class BotFormReadOnlyTest {
    @get:Rule
    val compose = createComposeRule()

    private val owner = MobileScope.MOBILE_STANDARD.wire
    private val readOnly = MobileScope.MOBILE_READONLY.wire
    private val readOnlyNotice = "보기만 권한에서는 메시지를 보낼 수 없습니다."
    private val checkingNotice = "대화 상태를 확인하고 있습니다…"
    private val submitted = mutableListOf<String>()
    private var granted by mutableStateOf<String?>(null)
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

    private fun form(fieldCount: Int) = GenUiGateResult.Allowed(
        id = "genui:b1",
        botDisplayName = "작업 봇",
        kind = GenUiAllowedKind.FORM,
        title = "배포 대상 확인",
        payload = GenUiPayload(
            fields = List(fieldCount) {
                GenUiFormField(id = "f$it", label = "항목 $it", value = "값 $it", required = true)
            }.toImmutableList(),
        ),
        blockId = "b1",
        submitLabel = "제출",
    )

    private fun show(fieldCount: Int, grantedScope: String?) {
        granted = grantedScope
        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                BotThreadScreen(
                    bot = bot,
                    live = BotLiveUiState(bot = bot, genUiBlocks = persistentListOf(form(fieldCount))),
                    composerStateFlow = MutableStateFlow(BotChatComposerState()),
                    inbox = InboxUiState(),
                    nowMs = 0L,
                    dispatchInbox = {},
                    formStates = persistentMapOf(),
                    onSubmitForm = { block, _ -> submitted += block.blockId },
                    onEditChatInput = {},
                    onSendChatMessage = {},
                    onLoadModels = { Result.success(emptyList()) },
                    onSelectModel = {},
                    onOpenApproval = {},
                    onBack = {},
                    scope = granted ?: readOnly,
                    grantedScope = granted,
                )
            }
        }
    }

    private fun openSheet() {
        compose.onNodeWithText("4개 항목 · 4개 채움").performScrollTo().performTouchInput { click() }
        compose.onNodeWithText("보내면 승인 카드로 올라갑니다").performScrollTo().assertIsDisplayed()
    }

    @Test
    fun inlineSubmitIsVisibleButLockedOnReadOnlyDevice() {
        show(fieldCount = 1, grantedScope = readOnly)
        compose.onNodeWithText("제출").assertIsDisplayed().assertIsNotEnabled().performTouchInput { click() }
        compose.onNodeWithTag("genui-lock-notice").assertIsDisplayed().assertTextEquals(readOnlyNotice)
        compose.runOnIdle { assertEquals(emptyList<String>(), submitted) }
    }

    @Test
    fun inlineSubmitFollowsTheGrantedScope() {
        show(fieldCount = 1, grantedScope = null)
        compose.onNodeWithText("제출").assertIsNotEnabled().performTouchInput { click() }
        compose.onNodeWithTag("genui-lock-notice").assertIsDisplayed().assertTextEquals(checkingNotice)
        compose.runOnIdle { granted = owner }
        compose.onNodeWithText(checkingNotice).assertDoesNotExist()
        compose.onNodeWithText("제출").assertIsEnabled().performTouchInput { click() }
        compose.runOnIdle { assertEquals(listOf("b1"), submitted) }
    }

    @Test
    fun openSheetLocksWhenScopeBecomesReadOnly() {
        show(fieldCount = 4, grantedScope = owner)
        openSheet()
        compose.onNodeWithText("제출").performScrollTo().assertIsEnabled()
        compose.runOnIdle { granted = readOnly }
        compose.onNodeWithText("제출").performScrollTo().assertIsNotEnabled()
            .performSemanticsAction(SemanticsActions.OnClick)
        compose.onNodeWithTag("genui-lock-notice").performScrollTo().assertIsDisplayed()
            .assertTextEquals(readOnlyNotice)
        compose.runOnIdle { assertEquals(emptyList<String>(), submitted) }
    }

    @Test
    fun sheetSubmitWorksForOwner() {
        show(fieldCount = 4, grantedScope = owner)
        openSheet()
        compose.onNodeWithText("제출").performScrollTo().assertIsEnabled()
            .performSemanticsAction(SemanticsActions.OnClick)
        compose.runOnIdle { assertEquals(listOf("b1"), submitted) }
    }

    private fun showAction(state: FormSubmitState, values: Map<String, String>) {
        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                Column {
                    GenUiSubmitAction(
                        form = form(1),
                        values = values,
                        formState = state,
                        lockReason = botComposerLockReason(granted),
                        onSubmit = { submitted += "b1" },
                    )
                }
            }
        }
    }

    private fun assertProgressSurvivesLock(state: FormSubmitState, progress: String) {
        granted = owner
        showAction(state, mapOf("f0" to ""))
        compose.onNodeWithText(progress).assertIsDisplayed().assertIsNotEnabled()
        compose.runOnIdle { granted = readOnly }
        compose.onNodeWithText(progress).assertIsDisplayed().assertIsNotEnabled()
        compose.onNodeWithText("제출").assertDoesNotExist()
        compose.onNodeWithTag("genui-lock-notice").assertDoesNotExist()
    }

    @Test
    fun submittingProgressSurvivesLockAndEmptiedField() =
        assertProgressSurvivesLock(FormSubmitState.Submitting, "보내는 중")

    @Test
    fun acceptedProgressSurvivesLockAndEmptiedField() =
        assertProgressSurvivesLock(FormSubmitState.Accepted("approval-1"), "다음 스냅샷 대기")

    @Test
    fun missingFieldKeepsTheFormLabel() {
        granted = owner
        showAction(FormSubmitState.Idle, mapOf("f0" to ""))
        compose.onNodeWithText("제출").assertIsDisplayed().assertIsNotEnabled().performTouchInput { click() }
        compose.runOnIdle { assertEquals(emptyList<String>(), submitted) }
    }
}
