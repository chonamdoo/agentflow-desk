package com.agentflow.mobile

import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.BotRoutineSummary
import com.agentflow.mobile.core.model.HostMode
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.ui.screens.SchedulesScreen
import com.agentflow.mobile.viewmodel.SchedulesUiState
import kotlinx.collections.immutable.persistentListOf
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [34], qualifiers = "w360dp-h800dp-xhdpi")
class RoutinePreRunNoticeTest {

    @get:Rule
    val composeRule = createComposeRule()

    @Test
    fun tappingRunNowShowsPreRunNoticeBeforeExecutingAndSupportsCancelAndConfirm() {
        val triggeredRuns = mutableListOf<Pair<String, String>>()
        val routine = BotRoutineSummary(
            routineId = "rt-1",
            botId = "bot-1",
            botName = "감시 봇",
            title = "아침 브리핑",
            promptMd = "지난밤 변경 사항을 요약해 주세요.",
            paused = true,
            deepDrill = true,
            scheduleSummary = "매일 오전 9:00",
        )
        composeRule.setContent {
            AgentFlowTheme(darkTheme = true) {
                SchedulesScreen(
                    state = SchedulesUiState(routines = persistentListOf(routine)),
                    bots = persistentListOf(),
                    scope = MobileScope.MOBILE_STANDARD.wire,
                    estopActive = false,
                    hostMode = HostMode.NORMAL,
                    nowMs = 1_700_000_000_000L,
                    onRefresh = {},
                    onQuickInputChange = {},
                    onSelectQuickBot = {},
                    onSetQuickDeepDrill = {},
                    onParseQuickInput = {},
                    onSubmitQuickCreate = {},
                    onCreateRoutine = { _, _, _ -> },
                    onUpdateRoutine = { _, _, _, _ -> },
                    onToggleRoutinePaused = { _, _, _ -> },
                    onDeleteRoutine = { _, _ -> },
                    onRunRoutineNow = { botId, routineId -> triggeredRuns += botId to routineId },
                    onOpenBot = {},
                    onBack = {},
                )
            }
        }

        composeRule.onNodeWithText("지금 실행").assertDoesNotExist()
        composeRule.onNodeWithText("다시 켜기").assertDoesNotExist()
        composeRule.onNodeWithText("일시정지").assertDoesNotExist()
        composeRule.onNodeWithText("편집").assertDoesNotExist()
        composeRule.onNodeWithText("삭제").assertDoesNotExist()

        composeRule.onNodeWithText("아침 브리핑").performClick()
        composeRule.waitForIdle()
        composeRule.mainClock.advanceTimeBy(500L)
        composeRule.waitForIdle()
        composeRule.onNodeWithTag("routine-detail-sheet").assertIsDisplayed()
        composeRule.onNodeWithTag("routine-detail-run-now").performScrollTo().performClick()
        composeRule.waitForIdle()
        composeRule.mainClock.advanceTimeBy(500L)
        composeRule.waitForIdle()
        assertTrue(triggeredRuns.isEmpty())
        composeRule.onNodeWithTag("routine-prerun-notice-dialog").assertIsDisplayed()
        composeRule.onNodeWithText("예약 스케줄 지금 실행").assertIsDisplayed()
        composeRule.onNodeWithText("실행 전 안내").assertIsDisplayed()
        composeRule.onNodeWithText("딥 드릴이 켜져 있어", substring = true).assertIsDisplayed()
        composeRule.onNodeWithText("현재 일시 멈춤 상태지만", substring = true).assertIsDisplayed()

        composeRule.onNodeWithTag("routine-prerun-cancel").performClick()
        composeRule.waitForIdle()
        assertTrue(triggeredRuns.isEmpty())
        composeRule.onNodeWithTag("routine-prerun-notice-dialog").assertDoesNotExist()

        composeRule.onNodeWithTag("routine-detail-run-now").performScrollTo().performClick()
        composeRule.waitForIdle()
        composeRule.mainClock.advanceTimeBy(500L)
        composeRule.waitForIdle()
        composeRule.onNodeWithTag("routine-prerun-confirm").performClick()
        composeRule.waitForIdle()

        assertEquals(listOf("bot-1" to "rt-1"), triggeredRuns)
    }
}
