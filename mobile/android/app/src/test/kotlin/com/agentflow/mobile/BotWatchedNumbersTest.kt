package com.agentflow.mobile

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.test.assertHeightIsAtLeast
import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.BotDashboardDecisionItem
import com.agentflow.mobile.core.model.BotDashboardFreshness
import com.agentflow.mobile.core.model.BotDashboardMetric
import com.agentflow.mobile.core.model.BotDashboardSnapshot
import com.agentflow.mobile.core.model.BotDashboardStateKind
import com.agentflow.mobile.ui.screens.BotParitySection
import com.agentflow.mobile.viewmodel.BotParityUiState
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h1400dp-xhdpi")
class BotWatchedNumbersTest {
    @get:Rule
    val compose = createComposeRule()

    private var ui by mutableStateOf(BotParityUiState())
    private var halted by mutableStateOf(false)
    private var saved = 0

    private fun show(writable: Boolean = true, metrics: List<BotDashboardMetric> = emptyList()) {
        ui = BotParityUiState(
            hostId = "h1",
            botId = "b1",
            writable = writable,
            dashboard = BotDashboardSnapshot.Active(
                botId = "b1",
                starterQuestions = emptyList(),
                confirmedVersion = 0L,
                codingComplete = false,
                state = BotDashboardStateKind.EMPTY,
                goal = "",
                milestones = emptyList(),
                preview = null,
                confirmed = null,
                confirmedAt = null,
                confirmedBy = null,
                metrics = metrics,
                decisionItems = listOf(BotDashboardDecisionItem("d1", "신청 인원", "", "open", emptyList(), 1L)),
                pendingApprovalsCount = 0L,
                staleAfterSec = 60L,
                lastDataUpdatedAt = null,
                freshness = BotDashboardFreshness.UNKNOWN,
                stale = false,
                completionTruth = "bot_milestone",
            ),
        )
        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                BotParitySection(
                    state = ui,
                    onRefresh = {},
                    onOpenPage = {},
                    onClosePage = {},
                    onRevokePage = {},
                    onConfirmDashboard = {},
                    onEditMemoryDraft = {},
                    onSaveMemoryDraft = {},
                    onApproveMemory = {},
                    onForgetMemory = {},
                    onToggleChecklistItem = { _, _, _ -> },
                    estopActive = halted,
                    onEditNumberDraft = { ui = ui.copy(numberDraft = it) },
                    onAddWatchedNumber = { saved++ },
                )
            }
        }
    }

    private val waiting = BotDashboardMetric(
        "n1", "이번 달 신청자 수", null, "unknown", false, "", null, 60L, null, BotDashboardFreshness.UNKNOWN, false,
    )

    @Test
    fun aNumberWithoutAValueIsNotMadeUp() {
        show(metrics = listOf(waiting))
        compose.onNodeWithText("지켜보는 숫자 1").assertExists()
        compose.onNodeWithText("이번 달 신청자 수").assertExists()
        compose.onNodeWithText("정해지지 않음").assertExists()
    }

    @Test
    fun aNumberIsTypedInASheetAndSaved() {
        show()
        compose.onNodeWithTag("bot-watched-number-add").assertHeightIsAtLeast(48.dp).performClick()
        compose.onNodeWithText("예: 이번 달 신청자 수").assertExists()
        compose.onNodeWithTag("bot-watched-number-input").performTextInput("답장 안 한 문의")
        compose.onNodeWithTag("bot-watched-number-save").assertHeightIsAtLeast(48.dp).performClick()
        assertEquals("답장 안 한 문의", ui.numberDraft)
        assertEquals(1, saved)
    }

    @Test
    fun readOnlyKeepsTheAddButtonAndSaysWhy() {
        show(writable = false)
        compose.onNodeWithTag("bot-watched-number-add").assertIsNotEnabled()
        compose.onNodeWithText("보기 전용 연결이라 바꿀 수 없어요.").assertExists()
    }

    @Test
    fun aGlobalHaltStopsEveryChangeAndSaysWhy() {
        show()
        compose.onNodeWithTag("bot-watched-number-add").assertIsEnabled().performClick()
        compose.runOnIdle { halted = true }
        compose.onNodeWithTag("bot-watched-number-save").assertIsNotEnabled()
        compose.onNodeWithTag("bot-watched-number-add").assertIsNotEnabled()
        compose.onNodeWithTag("bot-decision-confirm-d1").assertIsNotEnabled()
    }
}
