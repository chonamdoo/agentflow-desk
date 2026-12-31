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
import com.agentflow.mobile.core.model.SchedulePreviewRequest
import com.agentflow.mobile.core.model.SchedulePreviewState
import com.agentflow.mobile.domain.mvi.BotLiveUiState
import com.agentflow.mobile.domain.mvi.InboxUiState
import com.agentflow.mobile.ui.screens.BotThreadScreen
import com.agentflow.mobile.ui.screens.SchedulePreview
import com.agentflow.mobile.ui.screens.SchedulesScreen
import com.agentflow.mobile.viewmodel.SchedulesUiState
import kotlinx.collections.immutable.persistentMapOf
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

        val rangeDow = SchedulePreview.nextOccurrences("0 9 * * 5-7", "UTC", 3, fixedNowMs)
        assertEquals(3, rangeDow.size)
        val stepped = SchedulePreview.nextOccurrences("5/15 * * * *", "UTC", 3, fixedNowMs)
        assertEquals(listOf(5, 20, 35), stepped.map { Instant.ofEpochMilli(it).atZone(ZoneId.of("UTC")).minute })
        val monthAlias = SchedulePreview.nextOccurrences("0 9 1 JAN *", "UTC", 3, fixedNowMs)
        assertEquals(3, monthAlias.size)
        val leapDay = SchedulePreview.nextOccurrences("0 9 29 FEB *", "UTC", 3, fixedNowMs)
        assertEquals(3, leapDay.size)

        assertEquals(java.time.ZoneOffset.ofHours(9), SchedulePreview.resolveZoneId("KST"))
        assertEquals(java.time.ZoneOffset.ofHours(-8), SchedulePreview.resolveZoneId("PST"))
        assertEquals(java.time.ZoneOffset.ofHours(1), SchedulePreview.resolveZoneId("CET"))
        assertEquals(java.time.ZoneOffset.ofHoursMinutes(5, 30), SchedulePreview.resolveZoneId("UTC+05:30"))
        assertEquals(java.time.ZoneOffset.ofHours(-12), SchedulePreview.resolveZoneId("UTC-12:00"))
        assertEquals(java.time.ZoneOffset.ofHours(14), SchedulePreview.resolveZoneId("UTC+14:00"))
        assertNull(SchedulePreview.resolveZoneId("UTC+0530"))
        assertNull(SchedulePreview.resolveZoneId("UTC-14:00"))
        assertNull(SchedulePreview.resolveZoneId("UTC+14:30"))
        assertNull(SchedulePreview.resolveZoneId("Mars/Olympus"))
        assertNull(SchedulePreview.resolveZoneId("Missing/Zone"))
        assertNull(SchedulePreview.resolveZoneId(""))

        assertEquals("Asia/Kolkata", SchedulePreview.normalizeTimezone("Asia/Calcutta"))
        assertEquals(ZoneId.of("Asia/Kolkata"), SchedulePreview.resolveZoneId("Asia/Kolkata"))
        assertEquals(ZoneId.of("Asia/Kolkata"), SchedulePreview.resolveZoneId("Asia/Calcutta"))
        assertEquals(false, SchedulePreview.isValidIanaTimezone("CET"))
        assertEquals(false, SchedulePreview.isValidIanaTimezone("UTC+05:30"))
        assertEquals(false, SchedulePreview.isValidIanaTimezone("+01:00"))
        assertEquals(true, SchedulePreview.isValidIanaTimezone("UTC"))
        assertEquals(true, SchedulePreview.isValidIanaTimezone("Asia/Seoul"))
        assertEquals(true, SchedulePreview.isValidIanaTimezone("Asia/Kolkata"))
        val fixedInstant = Instant.ofEpochMilli(fixedNowMs)
        assertEquals(false, SchedulePreview.observesDst("Asia/Seoul", fixedInstant))
        assertEquals(false, SchedulePreview.observesDst("UTC", fixedInstant))
        assertEquals(false, SchedulePreview.observesDst("Asia/Kolkata", fixedInstant))
        assertEquals(false, SchedulePreview.observesDst("CET", fixedInstant))
        assertEquals(true, SchedulePreview.observesDst("America/New_York", fixedInstant))
        assertEquals(true, SchedulePreview.observesDst("Europe/London", fixedInstant))
        assertNull(SchedulePreview.dstNoteFor("Asia/Seoul", fixedInstant))
        assertNull(SchedulePreview.dstNoteFor("Asia/Kolkata", fixedInstant))
        assertTrue(SchedulePreview.dstNoteFor("America/New_York", fixedInstant)?.contains("2026-03-08 02:30 → 03:00") == true)
        assertEquals("Asia/Seoul", SchedulePreview.deviceDefaultTimezone(ZoneId.of("Asia/Seoul"), fixedInstant))
        assertEquals("Asia/Kolkata", SchedulePreview.deviceDefaultTimezone(ZoneId.of("Asia/Kolkata"), fixedInstant))
        assertEquals("Asia/Bangkok", SchedulePreview.deviceDefaultTimezone(ZoneId.of("Asia/Bangkok"), fixedInstant))
        assertEquals("Asia/Taipei", SchedulePreview.deviceDefaultTimezone(ZoneId.of("Asia/Taipei"), fixedInstant))
        val kolkataChoices = SchedulePreview.availableTimezones(
            initialTimezone = "Asia/Calcutta",
            defaultTimezone = "America/New_York",
            systemZone = ZoneId.of("Asia/Bangkok"),
            now = fixedInstant,
        )
        assertEquals("Asia/Seoul", kolkataChoices.first())
        assertTrue("Asia/Kolkata" in kolkataChoices)
        assertTrue("Asia/Bangkok" in kolkataChoices)
        assertTrue("Asia/Calcutta" !in kolkataChoices)

        assertNull(
            SchedulePreview.buildPreviewRequest("legacy", "Asia/Seoul", "daily", "09:00", null, null, null, null, null),
        )
        assertNull(
            SchedulePreview.buildPreviewRequest("local", "Asia/Seoul", "off", null, null, null, null, null, null),
        )
        assertNull(
            SchedulePreview.buildPreviewRequest("local", "Asia/Seoul", "first_chat", null, null, null, null, null, null),
        )
        assertNull(
            SchedulePreview.buildPreviewRequest("local", "CET", "daily", "09:00", null, null, null, null, null),
        )
        assertNull(
            SchedulePreview.buildPreviewRequest("local", "UTC+05:30", "daily", "09:00", null, null, null, null, null),
        )
        assertNull(
            SchedulePreview.buildPreviewRequest("local", "+01:00", "daily", "09:00", null, null, null, null, null),
        )
        val weeklyReq = SchedulePreview.buildPreviewRequest(
            "local",
            "Asia/Calcutta",
            "weekly",
            "09:00",
            listOf(3, 1, 7),
            null,
            null,
            null,
            null,
        )
        assertEquals("Asia/Kolkata", weeklyReq?.timezone)
        assertEquals(listOf("0", "1", "3"), weeklyReq?.daysOfWeek)

        val kolkataRun = Instant.parse("2026-07-15T03:30:00Z").toEpochMilli()
        val kolkataText = SchedulePreview.formatServerNextRuns(listOf(kolkataRun), "Asia/Kolkata")
        assertTrue(kolkataText.contains("09:00") && kolkataText.contains("03:30 UTC"))
        assertTrue(!kolkataText.contains("IST"))
        val seoulRun = Instant.parse("2026-07-15T00:00:00Z").toEpochMilli()
        val seoulText = SchedulePreview.formatServerNextRuns(listOf(seoulRun), "Asia/Seoul")
        assertTrue(seoulText.contains("09:00") && seoulText.contains("00:00 UTC"))
        assertTrue(!seoulText.contains("KST"))

        assertEquals(
            "0 14 * * *",
            SchedulePreview.resolveEffectiveCron("daily", "14:00", null, null, "0 9 * * *"),
        )
        assertEquals(
            "30 8 * * *",
            SchedulePreview.resolveEffectiveCron("daily", null, null, null, "30 8 * * *"),
        )
        assertEquals(
            "30 8 15 * *",
            SchedulePreview.resolveEffectiveCron("monthly", null, null, null, "30 8 15 * *"),
        )
        assertEquals(
            "15 10 * * 2,4",
            SchedulePreview.resolveEffectiveCron("weekly", null, emptyList(), null, "15 10 * * 2,4"),
        )
        assertNull(SchedulePreview.resolveEffectiveCron("interval", "09:00", null, null, "0 9 * * *"))
        assertNull(SchedulePreview.resolveEffectiveCron("off", "09:00", null, null, "0 9 * * *"))
        assertNull(SchedulePreview.resolveEffectiveCron("first_chat", "09:00", null, null, "0 9 * * *"))
        assertEquals(
            "0 9 * * *",
            SchedulePreview.resolveEffectiveCron("custom", null, null, null, "0 9 * * *"),
        )
    }

    @Test
    fun monthlyFromCronTitleOnlyEditPreservesScheduleTimezoneDeepDrillPausedAndBot() {
        val monthly = BotRoutineSummary(
            routineId = "rt-m15",
            botId = "bot-a",
            botName = "요약 봇",
            title = "월간 리포트",
            promptMd = "월간 정리",
            scheduleMode = "monthly",
            timeOfDay = null,
            dayOfMonth = null,
            cron = "30 8 15 * *",
            timezone = "KST",
            deepDrill = true,
            paused = true,
            state = "paused",
        )
        val updated = mutableListOf<Pair<String, RoutineWriteSpec>>()
        val previewRequests = mutableListOf<SchedulePreviewRequest>()
        composeRule.setContent {
            AgentFlowTheme(darkTheme = true) {
                SchedulesScreen(
                    state = SchedulesUiState(timezone = "UTC", routines = persistentListOf(monthly)),
                    bots = persistentListOf(botA),
                    scope = MobileScope.MOBILE_STANDARD.wire,
                    estopActive = false,
                    hostMode = HostMode.NORMAL,
                    nowMs = fixedNowMs,
                    onRefresh = {},
                    onQuickInputChange = {},
                    onSelectQuickBot = {},
                    onSetQuickDeepDrill = {},
                    onParseQuickInput = {},
                    onSubmitQuickCreate = {},
                    onCreateRoutine = { _, _, _ -> },
                    onUpdateRoutine = { botId, _, spec, done ->
                        updated += botId to spec
                        done()
                    },
                    onToggleRoutinePaused = { _, _, _ -> },
                    onDeleteRoutine = { _, _ -> },
                    onRunRoutineNow = { _, _ -> },
                    onOpenBot = {},
                    onBack = {},
                    onRequestPreview = { req, _ -> if (req != null) previewRequests += req },
                )
            }
        }

        composeRule.onNodeWithText("월간 리포트").performClick()
        settleSheet()
        composeRule.onNodeWithTag("routine-detail-timezone-rule").performScrollTo().assertIsDisplayed()
        composeRule.onNodeWithText("기존 규칙").assertIsDisplayed()
        composeRule.onNodeWithTag("routine-dst-note").assertDoesNotExist()
        assertTrue(previewRequests.isEmpty())

        composeRule.onNodeWithTag("routine-detail-edit").performScrollTo().performClick()
        settleSheet()
        composeRule.onNodeWithTag("routine-day-of-month-input").performScrollTo().assertIsDisplayed()
        composeRule.onNodeWithText("15").assertIsDisplayed()
        composeRule.onNodeWithText("08:30").assertIsDisplayed()
        composeRule.onNodeWithTag("routine-title-input").performScrollTo().performTextClearance()
        composeRule.onNodeWithTag("routine-title-input").performTextInput("월간 리포트 제목 수정")
        composeRule.onNodeWithTag("routine-editor-save").performScrollTo().performClick()
        settleSheet()

        assertEquals(1, updated.size)
        val (savedBotId, spec) = updated.first()
        assertEquals("bot-a", savedBotId)
        assertEquals("월간 리포트 제목 수정", spec.title)
        assertEquals(false, spec.includeSchedule)
        assertEquals(false, spec.includeTimezone)
        assertEquals(false, spec.includeTimezoneRule)
        assertEquals(false, spec.includeDeepDrill)
        assertEquals(false, spec.includePaused)
        assertEquals("KST", spec.timezone)
    }

    @Test
    fun detailUsesPresetPriorityAndIgnoresStaleCronAndUnknownModePreservesFields() {
        val staleInterval = BotRoutineSummary(
            routineId = "rt-stale-int",
            botId = "bot-a",
            botName = "요약 봇",
            title = "45분 간격",
            scheduleMode = "interval",
            cron = "0 9 * * *",
            timezone = "UTC",
            paused = false,
            state = "enabled",
        )
        val staleDaily = BotRoutineSummary(
            routineId = "rt-stale-daily",
            botId = "bot-a",
            botName = "요약 봇",
            title = "웹 수정 매일",
            scheduleMode = "daily",
            timeOfDay = "14:00",
            cron = "0 9 * * *",
            timezone = "UTC",
            timezoneRule = "local",
            paused = false,
            state = "enabled",
        )
        val unknownMode = BotRoutineSummary(
            routineId = "rt-unknown",
            botId = "bot-a",
            botName = "요약 봇",
            title = "모드 없는 간격",
            scheduleMode = null,
            cron = null,
            timezone = null,
            paused = false,
            state = "enabled",
        )
        val updated = mutableListOf<RoutineWriteSpec>()
        val requestedPreviews = mutableListOf<SchedulePreviewRequest>()
        composeRule.setContent {
            var uiState by remember {
                mutableStateOf(
                    SchedulesUiState(
                        timezone = "UTC",
                        routines = persistentListOf(staleInterval, staleDaily, unknownMode),
                    ),
                )
            }
            AgentFlowTheme(darkTheme = true) {
                SchedulesScreen(
                    state = uiState,
                    bots = persistentListOf(botA),
                    scope = MobileScope.MOBILE_STANDARD.wire,
                    estopActive = false,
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
                    onToggleRoutinePaused = { _, _, _ -> },
                    onDeleteRoutine = { _, _ -> },
                    onRunRoutineNow = { _, _ -> },
                    onOpenBot = {},
                    onBack = {},
                    onRequestPreview = { req, _ ->
                        if (req != null) {
                            requestedPreviews += req
                            uiState = uiState.copy(
                                previewState = SchedulePreviewState(
                                    requestKey = req.cacheKey(),
                                    timezone = req.timezone,
                                    nextRunsMs = persistentListOf(
                                        Instant.parse("2026-12-29T14:00:00Z").toEpochMilli(),
                                    ),
                                ),
                            )
                        }
                    },
                )
            }
        }

        composeRule.onNodeWithText("45분 간격").performClick()
        settleSheet()
        composeRule.onNodeWithTag("routine-detail-timezone-rule").performScrollTo().assertIsDisplayed()
        composeRule.onNodeWithText("기존 규칙").assertIsDisplayed()
        composeRule.onNodeWithText("09:00", substring = true).assertDoesNotExist()
        composeRule.onNodeWithText("닫기").performClick()
        settleSheet()

        composeRule.onNodeWithText("웹 수정 매일").performClick()
        settleSheet()
        assertEquals("14:00", requestedPreviews.last().timeOfDay)
        assertNull(requestedPreviews.last().cron)
        composeRule.onNodeWithText("14:00", substring = true).assertIsDisplayed()
        composeRule.onNodeWithText("Cron: 0 9 * * *", substring = true).assertDoesNotExist()
        composeRule.onNodeWithText("닫기").performClick()
        settleSheet()

        composeRule.onNodeWithText("모드 없는 간격").performClick()
        settleSheet()
        composeRule.onNodeWithTag("routine-detail-edit").performScrollTo().performClick()
        settleSheet()
        composeRule.onNodeWithTag("routine-preserve-schedule-notice").performScrollTo().assertIsDisplayed()
        composeRule.onNodeWithTag("routine-title-input").performScrollTo().performTextClearance()
        composeRule.onNodeWithTag("routine-title-input").performTextInput("모드 없는 간격 수정")
        composeRule.onNodeWithTag("routine-editor-save").performScrollTo().performClick()
        settleSheet()

        assertEquals(1, updated.size)
        val spec = updated.first()
        assertEquals(false, spec.includeSchedule)
        assertEquals(false, spec.includeTimezone)
        assertEquals(false, spec.includeDeepDrill)
        assertEquals(false, spec.includePaused)
    }

    @Test
    fun unsupportedExistingTimezoneHidesPreviewAllowsTitleEditAndRequiresChoiceOnlyOnScheduleChange() {
        val unknownTzRoutine = BotRoutineSummary(
            routineId = "rt-unknown-tz",
            botId = "bot-a",
            botName = "요약 봇",
            title = "알 수 없는 시간대 점검",
            promptMd = "원래 지침",
            scheduleMode = "daily",
            timeOfDay = "09:00",
            cron = "0 9 * * *",
            timezone = "Mars/Olympus",
            timezoneRule = "local",
            paused = true,
            state = "paused",
        )
        val updated = mutableListOf<RoutineWriteSpec>()
        composeRule.setContent {
            AgentFlowTheme(darkTheme = true) {
                SchedulesScreen(
                    state = SchedulesUiState(
                        timezone = "Asia/Seoul",
                        routines = persistentListOf(unknownTzRoutine),
                    ),
                    bots = persistentListOf(botA),
                    scope = MobileScope.MOBILE_STANDARD.wire,
                    estopActive = false,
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
                    onToggleRoutinePaused = { _, _, _ -> },
                    onDeleteRoutine = { _, _ -> },
                    onRunRoutineNow = { _, _ -> },
                    onOpenBot = {},
                    onBack = {},
                )
            }
        }

        composeRule.onNodeWithText("알 수 없는 시간대 점검").performClick()
        settleSheet()
        composeRule.onNodeWithText("알 수 없는 시간대입니다. 목록에서 지역을 선택해 주세요.", substring = true).assertIsDisplayed()
        composeRule.onNodeWithText("12월 29일 09:00", substring = true).assertDoesNotExist()

        composeRule.onNodeWithTag("routine-detail-edit").performScrollTo().performClick()
        settleSheet()
        composeRule.onNodeWithText("기존 시간대(Mars/Olympus)는 서버 지원 목록 밖입니다.", substring = true).performScrollTo().assertIsDisplayed()
        composeRule.onNodeWithTag("routine-title-input").performScrollTo().performTextClearance()
        composeRule.onNodeWithTag("routine-title-input").performTextInput("시간대 점검 제목 수정")
        composeRule.onNodeWithTag("routine-editor-save").performScrollTo().performClick()
        settleSheet()

        assertEquals(1, updated.size)
        assertEquals("시간대 점검 제목 수정", updated.first().title)
        assertEquals(false, updated.first().includeSchedule)
        assertEquals(false, updated.first().includeTimezone)
        assertEquals("Mars/Olympus", updated.first().timezone)

        composeRule.onNodeWithTag("routine-detail-edit").performScrollTo().performClick()
        settleSheet()
        composeRule.onNodeWithTag("routine-time-input").performScrollTo().performTextClearance()
        composeRule.onNodeWithTag("routine-time-input").performTextInput("10:00")
        composeRule.waitForIdle()
        composeRule.onNodeWithText("알 수 없는 시간대입니다. 목록에서 지역을 선택해 주세요.").performScrollTo().assertIsDisplayed()
        composeRule.onNodeWithTag("routine-editor-save").performScrollTo().assertIsNotEnabled()

        composeRule.onNodeWithTag("routine-tz-UTC").performScrollTo().performClick()
        settleSheet()
        composeRule.onNodeWithTag("routine-editor-save").performScrollTo().performClick()
        settleSheet()

        assertEquals(2, updated.size)
        assertEquals(true, updated.last().includeSchedule)
        assertEquals(true, updated.last().includeTimezone)
        assertEquals("UTC", updated.last().timezone)
        assertEquals("10:00", updated.last().timeOfDay)
    }

    @Test
    fun editKeepsDraftAcrossRefreshPreservesIntervalModeAndShowsDeleteFailureInDetail() {
        val initialInterval = BotRoutineSummary(
            routineId = "rt-int",
            botId = "bot-a",
            botName = "요약 봇",
            title = "90분 간격 점검",
            promptMd = "원래 지침",
            scheduleMode = "interval",
            timeOfDay = null,
            cron = null,
            timezone = "Asia/Seoul",
            paused = true,
            state = "paused",
        )
        val updatedSpecs = mutableListOf<RoutineWriteSpec>()
        var triggerRefresh by mutableStateOf(false)
        composeRule.setContent {
            var uiState by remember {
                mutableStateOf(
                    SchedulesUiState(
                        timezone = "Asia/Seoul",
                        routines = persistentListOf(initialInterval),
                    ),
                )
            }
            androidx.compose.runtime.LaunchedEffect(triggerRefresh) {
                if (triggerRefresh) {
                    uiState = uiState.copy(
                        timezone = "UTC",
                        routines = persistentListOf(
                            initialInterval.copy(
                                title = "서버에서 갱신된 제목",
                                lastTickResult = "ok",
                                nextRunAtEpochMs = fixedNowMs + 60_000L,
                            ),
                        ),
                    )
                }
            }
            AgentFlowTheme(darkTheme = true) {
                SchedulesScreen(
                    state = uiState,
                    bots = persistentListOf(botA),
                    scope = MobileScope.MOBILE_STANDARD.wire,
                    estopActive = false,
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
                        updatedSpecs += spec
                        done()
                    },
                    onToggleRoutinePaused = { _, _, _ -> },
                    onDeleteRoutine = { _, _ -> },
                    onDeleteRoutineWithDone = { _, routineId, _ ->
                        uiState = uiState.copy(
                            detailErrorRoutineId = routineId,
                            detailErrorMessage = "삭제 거부 (403)",
                        )
                    },
                    onRunRoutineNow = { _, _ -> },
                    onOpenBot = {},
                    onBack = {},
                )
            }
        }

        composeRule.onNodeWithText("90분 간격 점검").performClick()
        settleSheet()
        composeRule.onNodeWithTag("routine-detail-timezone-rule").performScrollTo().assertIsDisplayed()
        composeRule.onNodeWithText("기존 규칙").assertIsDisplayed()

        composeRule.onNodeWithTag("routine-detail-delete").performScrollTo().performClick()
        settleSheet()
        composeRule.onNodeWithText("삭제").performClick()
        settleSheet()
        composeRule.onNodeWithTag("routine-detail-sheet").assertIsDisplayed()
        composeRule.onNodeWithText("삭제 거부 (403)").performScrollTo().assertIsDisplayed()

        composeRule.onNodeWithTag("routine-detail-edit").performScrollTo().performClick()
        settleSheet()
        composeRule.onNodeWithTag("routine-preserve-schedule-notice").performScrollTo().assertIsDisplayed()
        composeRule.onNodeWithTag("routine-title-input").performScrollTo().performTextClearance()
        composeRule.onNodeWithTag("routine-title-input").performTextInput("수정된 제목 유지")
        composeRule.runOnIdle { triggerRefresh = true }
        settleSheet()

        composeRule.onNodeWithTag("routine-editor-save").performScrollTo().performClick()
        settleSheet()

        assertEquals(1, updatedSpecs.size)
        val spec = updatedSpecs.first()
        assertEquals("수정된 제목 유지", spec.title)
        assertEquals(false, spec.includePaused)
        assertEquals(false, spec.includeSchedule)
        assertEquals("interval", spec.scheduleMode)
    }

    @Test
    fun botThreadUsesStatusOnlyRoutineRowsAndOpensDetailSheet() {
        val routine = BotRoutineSummary(
            routineId = "rt-bot-1",
            botId = "bot-a",
            botName = "요약 봇",
            title = "수동 브리핑",
            scheduleMode = "off",
            paused = true,
            state = "paused",
        )
        val created = mutableListOf<RoutineWriteSpec>()
        var errorSeq by mutableStateOf(0)
        var errorMsg by mutableStateOf<String?>(null)
        composeRule.setContent {
            AgentFlowTheme(darkTheme = true) {
                BotThreadScreen(
                    bot = botA,
                    live = BotLiveUiState(
                        bot = botA,
                        routines = persistentListOf(routine),
                        routineErrorMessage = errorMsg,
                        routineErrorSeq = errorSeq,
                    ),
                    inbox = InboxUiState(),
                    nowMs = fixedNowMs,
                    dispatchInbox = {},
                    formStates = persistentMapOf(),
                    onSubmitForm = { _, _ -> },
                    onLoadModels = { Result.success(emptyList()) },
                    onSelectModel = {},
                    onOpenApproval = {},
                    onBack = {},
                    onCreateRoutine = { spec, done ->
                        created += spec
                        if (created.size == 1) {
                            errorMsg = "서버 저장 실패"
                            errorSeq += 1
                        } else {
                            done()
                        }
                    },
                )
            }
        }

        composeRule.onNodeWithText("수동 브리핑").performScrollTo().assertIsDisplayed()
        composeRule.onNodeWithText("다시 켜기").assertDoesNotExist()
        composeRule.onNodeWithText("일시정지").assertDoesNotExist()
        composeRule.onNodeWithText("수동 브리핑").performClick()
        settleSheet()
        composeRule.onNodeWithTag("routine-detail-sheet").assertIsDisplayed()
        composeRule.onNodeWithText("수동 실행 전용 일정입니다.").assertIsDisplayed()
        composeRule.onNodeWithText("닫기").performClick()
        settleSheet()

        composeRule.onNodeWithTag("bot-add-routine-button").performScrollTo().performClick()
        settleSheet()
        composeRule.onNodeWithTag("routine-title-input").performScrollTo().performTextInput("봇 새 일정")
        composeRule.onNodeWithTag("routine-editor-save").performScrollTo().performClick()
        settleSheet()
        composeRule.onNodeWithText("서버 저장 실패").performScrollTo().assertIsDisplayed()
        composeRule.onNodeWithTag("routine-editor-save").performScrollTo().performClick()
        settleSheet()
        assertEquals(2, created.size)
        assertEquals(true, created.last().paused)
        assertEquals("local", created.last().timezoneRule)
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
                    onRequestPreview = { req, _ ->
                        if (req != null) {
                            val ts = when (req.timezone) {
                                "Asia/Seoul" -> Instant.parse("2026-12-30T00:30:00Z").toEpochMilli()
                                "UTC" -> Instant.parse("2026-12-29T09:30:00Z").toEpochMilli()
                                else -> Instant.parse("2026-12-29T14:30:00Z").toEpochMilli()
                            }
                            uiState = uiState.copy(
                                previewState = SchedulePreviewState(
                                    requestKey = req.cacheKey(),
                                    timezone = req.timezone,
                                    nextRunsMs = persistentListOf(ts),
                                ),
                            )
                        }
                    },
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
        composeRule.onNodeWithTag("routine-dst-note").assertDoesNotExist()
        composeRule.onNodeWithTag("routine-next-runs-preview").performScrollTo().assertIsDisplayed()
        composeRule.onNodeWithText("00:30 UTC", substring = true).assertIsDisplayed()
        composeRule.onNodeWithTag("routine-tz-America/New_York").performScrollTo().performClick()
        settleSheet()
        composeRule.onNodeWithTag("routine-dst-note").performScrollTo().assertIsDisplayed()
        composeRule.onNodeWithTag("routine-tz-UTC").performScrollTo().performClick()
        settleSheet()
        composeRule.onNodeWithTag("routine-dst-note").assertDoesNotExist()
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
        assertEquals("local", spec.timezoneRule)
        assertEquals(true, spec.includeTimezoneRule)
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
        composeRule.onNodeWithTag("routine-title-input").performScrollTo()
        composeRule.onNodeWithText("운영 점검 수정").assertIsDisplayed()

        composeRule.runOnIdle { estop = false }
        composeRule.waitForIdle()
        composeRule.onNodeWithTag("routine-editor-save").performScrollTo().performClick()
        settleSheet()

        assertEquals(1, updated.size)
        assertEquals("운영 점검 수정", updated.first().title)
        assertEquals(false, updated.first().paused)
        assertEquals(false, updated.first().includeTimezoneRule)
    }
}
