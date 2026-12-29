package com.agentflow.mobile

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performTextClearance
import androidx.compose.ui.test.performTextInput
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.AgentHueSlot
import com.agentflow.mobile.core.model.BotCharacterState
import com.agentflow.mobile.core.model.BotRoutineSummary
import com.agentflow.mobile.core.model.BotSummary
import com.agentflow.mobile.core.model.CardState
import com.agentflow.mobile.core.model.HostMode
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.ParsedScheduleDraft
import com.agentflow.mobile.core.model.RoutineWriteSpec
import com.agentflow.mobile.ui.screens.SchedulePreview
import com.agentflow.mobile.ui.screens.SchedulesScreen
import com.agentflow.mobile.viewmodel.SchedulesUiState
import java.time.Instant
import java.time.ZoneId
import kotlinx.collections.immutable.persistentListOf
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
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
class SchedulePreviewAndScreenTest {
    @get:Rule
    val composeRule = createComposeRule()

    private fun settleSheet() {
        composeRule.waitForIdle()
        composeRule.mainClock.advanceTimeBy(500L)
        composeRule.waitForIdle()
    }

    private val botA = BotSummary(
        botId = "bot-a",
        slug = "bot-a",
        displayName = "요약 봇",
        role = "worker",
        cardState = CardState.IDLE,
        characterState = BotCharacterState.IDLE,
        hueSlot = AgentHueSlot.SLOT_1,
        policyEpoch = 1,
    )

    private val fixedNowMs = Instant.parse("2026-12-29T00:00:00Z").toEpochMilli()

    @Test
    fun schedulePreviewComputesThreeRunsPerTimezoneAndRejectsInvalidInput() {
        assertEquals("30 9 * * *", SchedulePreview.buildCronFromPreset("daily", "09:30", null, null))
        assertEquals("0 9 * * 1-5", SchedulePreview.buildCronFromPreset("weekdays", "09:00", null, null))
        assertEquals("15 22 * * 1,3", SchedulePreview.buildCronFromPreset("weekly", "22:15", listOf(3, 1, 1), null))
        assertEquals("0 8 15 * *", SchedulePreview.buildCronFromPreset("monthly", "08:00", null, 15))
        assertNull(SchedulePreview.buildCronFromPreset("daily", "25:00", null, null))
        assertNull(SchedulePreview.buildCronFromPreset("monthly", "08:00", null, 32))

        val seoulRuns = SchedulePreview.nextOccurrences("0 9 * * *", "Asia/Seoul", 3, fixedNowMs)
        val utcRuns = SchedulePreview.nextOccurrences("0 9 * * *", "UTC", 3, fixedNowMs)
        assertEquals(3, seoulRuns.size)
        assertEquals(3, utcRuns.size)
        assertEquals(
            Instant.parse("2026-12-30T00:00:00Z").toEpochMilli(),
            seoulRuns.first(),
        )
        assertEquals(
            Instant.parse("2026-12-29T09:00:00Z").toEpochMilli(),
            utcRuns.first(),
        )
        val formattedSeoul = SchedulePreview.formatNextRuns(seoulRuns, "Asia/Seoul")
        assertTrue(formattedSeoul.contains("09:00"))
        assertEquals(9, Instant.ofEpochMilli(seoulRuns[0]).atZone(ZoneId.of("Asia/Seoul")).hour)
    }

    @Test
    fun createSheetFillsDraftOnlyPreviewsThreeRunsAndSubmitsPausedTrueWithSelectedTimezone() {
        val created = mutableListOf<Pair<String, RoutineWriteSpec>>()
        composeRule.setContent {
            var uiState by remember { mutableStateOf(SchedulesUiState(timezone = "Asia/Seoul")) }
            AgentFlowTheme(darkTheme = true) {
                SchedulesScreen(
                    state = uiState,
                    bots = persistentListOf(botA),
                    scope = MobileScope.MOBILE_STANDARD.wire,
                    estopActive = false,
                    hostMode = HostMode.NORMAL,
                    nowMs = fixedNowMs,
                    onRefresh = {},
                    onQuickInputChange = { text ->
                        uiState = uiState.copy(quickInput = text, parseErrorMessage = null)
                    },
                    onSelectQuickBot = { botId -> uiState = uiState.copy(quickSelectedBotId = botId) },
                    onSetQuickDeepDrill = {},
                    onParseQuickInput = {
                        uiState = uiState.copy(
                            parsedDraft = ParsedScheduleDraft(
                                title = "아침 요약 초안",
                                promptMd = "지난밤 변경을 요약합니다.",
                                scheduleMode = "daily",
                                timeOfDay = "09:30",
                                cron = "30 9 * * *",
                                timezone = "Asia/Seoul",
                                deepDrill = false,
                            ),
                            parsedDraftVersion = uiState.parsedDraftVersion + 1,
                        )
                    },
                    onSubmitQuickCreate = {},
                    onCreateRoutine = { botId, spec, done ->
                        created += botId to spec
                        done()
                    },
                    onUpdateRoutine = { _, _, _, _ -> },
                    onToggleRoutinePaused = { _, _, _ -> },
                    onDeleteRoutine = { _, _ -> },
                    onRunRoutineNow = { _, _ -> },
                    onOpenBot = {},
                    onBack = {},
                )
            }
        }

        composeRule.onNodeWithTag("schedules-add-button").performClick()
        settleSheet()
        composeRule.onNodeWithTag("routine-say-input").performScrollTo().performTextInput("매일 9시 반 요약")
        composeRule.waitForIdle()
        composeRule.onNodeWithTag("routine-say-fill").performScrollTo().performClick()
        settleSheet()

        assertTrue(created.isEmpty())
        composeRule.onNodeWithTag("routine-say-filled-notice").performScrollTo().assertIsDisplayed()
        composeRule.onNodeWithTag("routine-next-runs-preview").performScrollTo().assertIsDisplayed()
        composeRule.onNodeWithText("(Asia/Seoul)", substring = true).assertIsDisplayed()
        composeRule.onNodeWithTag("routine-tz-UTC").performScrollTo().performClick()
        settleSheet()
        composeRule.onNodeWithTag("routine-next-runs-preview").performScrollTo().assertIsDisplayed()
        composeRule.onNodeWithText("(UTC)", substring = true).assertIsDisplayed()

        composeRule.onNodeWithTag("routine-editor-save").performScrollTo().performClick()
        settleSheet()

        assertEquals(1, created.size)
        val (botId, spec) = created.first()
        assertEquals("bot-a", botId)
        assertEquals("아침 요약 초안", spec.title)
        assertEquals("지난밤 변경을 요약합니다.", spec.promptMd)
        assertEquals("UTC", spec.timezone)
        assertEquals(true, spec.paused)
    }

    @Test
    fun editPreservesPausedStateAndPermissionLockKeepsDraftVisible() {
        val activeRoutine = BotRoutineSummary(
            routineId = "rt-active",
            botId = "bot-a",
            botName = "요약 봇",
            title = "운영 점검",
            promptMd = "상태 점검",
            scheduleMode = "daily",
            timeOfDay = "10:00",
            cron = "0 10 * * *",
            timezone = "Asia/Seoul",
            paused = false,
            state = "enabled",
        )
        val updated = mutableListOf<RoutineWriteSpec>()
        val toggled = mutableListOf<Triple<String, String, Boolean>>()
        var estop by mutableStateOf(false)
        composeRule.setContent {
            AgentFlowTheme(darkTheme = true) {
                SchedulesScreen(
                    state = SchedulesUiState(
                        timezone = "Asia/Seoul",
                        routines = persistentListOf(activeRoutine),
                    ),
                    bots = persistentListOf(botA),
                    scope = MobileScope.MOBILE_STANDARD.wire,
                    estopActive = estop,
                    hostMode = HostMode.NORMAL,
                    nowMs = fixedNowMs,
                    onRefresh = {},
                    onQuickInputChange = {},
                    onSelectQuickBot = {},
                    onSetQuickDeepDrill = {},
                    onParseQuickInput = {},
                    onSubmitQuickCreate = {},
                    onCreateRoutine = { _, _, _ -> },
                    onUpdateRoutine = { _, _, spec, done ->
                        updated += spec
                        done()
                    },
                    onToggleRoutinePaused = { botId, routineId, paused ->
                        toggled += Triple(botId, routineId, paused)
                    },
                    onDeleteRoutine = { _, _ -> },
                    onRunRoutineNow = { _, _ -> },
                    onOpenBot = {},
                    onBack = {},
                )
            }
        }

        composeRule.onNodeWithText("운영 점검").performClick()
        settleSheet()
        composeRule.onNodeWithTag("routine-detail-toggle").performScrollTo().performClick()
        settleSheet()
        assertTrue(toggled.isEmpty())
        composeRule.onNodeWithText("다른 봇·일정의 상태는 바뀌지 않습니다.", substring = true).assertIsDisplayed()
        composeRule.onNodeWithText("취소").performClick()
        settleSheet()

        composeRule.onNodeWithTag("routine-detail-edit").performScrollTo().performClick()
        settleSheet()
        composeRule.onNodeWithTag("routine-title-input").performScrollTo().performTextClearance()
        composeRule.onNodeWithTag("routine-title-input").performTextInput("운영 점검 수정")
        composeRule.runOnIdle { estop = true }
        composeRule.waitForIdle()

        composeRule.onNodeWithTag("routine-editor-save").performScrollTo().assertIsNotEnabled()
        composeRule.onNodeWithText("운영 점검 수정").assertIsDisplayed()

        composeRule.runOnIdle { estop = false }
        composeRule.waitForIdle()
        composeRule.onNodeWithTag("routine-editor-save").performScrollTo().performClick()
        settleSheet()

        assertEquals(1, updated.size)
        assertEquals("운영 점검 수정", updated.first().title)
        assertEquals(false, updated.first().paused)
    }
}
