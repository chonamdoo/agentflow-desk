package com.agentflow.mobile

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.width
import androidx.compose.runtime.mutableStateOf
import androidx.compose.ui.Modifier
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.unit.dp
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.ScheduleUpcomingItem
import com.agentflow.mobile.ui.screens.CalendarRange
import com.agentflow.mobile.ui.screens.ScheduleCalendar
import java.time.LocalDate
import java.time.ZoneId
import kotlin.random.Random
import kotlinx.collections.immutable.persistentListOf
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h740dp-xhdpi")
class ScheduleCalendarTest {
    @get:Rule val compose = createComposeRule()

    @Test
    fun rangesCoverEachDateExactlyOnceAndStayAdjacent() {
        val random = Random(2159)
        repeat(10_000) {
            val day = LocalDate.of(1800, 1, 1).plusDays(random.nextLong(146097))
            for (range in CalendarRange.entries) {
                val dates = range.dates(day)
                assertEquals(1, dates.count { it == day })
                assertTrue(dates.zipWithNext().all { (a, b) -> a.plusDays(1) == b })
                assertEquals(dates.last().plusDays(1), range.dates(range.move(day, 1)).first())
                assertEquals(dates.first().minusDays(1), range.dates(range.move(day, -1)).last())
                when (range) {
                    CalendarRange.Week -> {
                        assertEquals(1, dates.first().dayOfWeek.value)
                        assertEquals(7, dates.size)
                    }
                    CalendarRange.Month -> assertEquals(day.lengthOfMonth(), dates.size)
                    CalendarRange.Day -> assertEquals(listOf(day), dates)
                }
            }
        }
    }

    @Test
    fun navigateAndRevealTimeOnlyWhenRequested() {
        val now = LocalDate.of(2026, 12, 12).atTime(16, 30).atZone(ZoneId.systemDefault())
        val epoch = now.toInstant().toEpochMilli()
        val entry = ScheduleUpcomingItem("r", "b", "딥 드릴", "주간 요약", epoch, "queued", "")
        val width = mutableStateOf(360)
        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                Box(Modifier.width(width.value.dp)) {
                    ScheduleCalendar(epoch, "UTC+09:00", persistentListOf(entry))
                }
            }
        }
        val controls = CalendarRange.entries.map { compose.onNodeWithText(it.label).getUnclippedBoundsInRoot() }
        for ((a, b) in controls.zipWithNext()) {
            assertEquals(8.dp, b.left - a.right)
            assertTrue(a.bottom - a.top >= 48.dp && b.bottom - b.top >= 48.dp)
            assertTrue(kotlin.math.abs(((a.right - a.left) - (b.right - b.left)).value) <= 1)
        }
        fun tap(label: String) = compose.onNodeWithContentDescription(label).assertIsDisplayed().performClick()
        fun view(mode: String) = compose.onNodeWithText(mode).performClick()
        compose.onNodeWithText("UTC+09:00", substring = true).assertDoesNotExist()
        compose.onNodeWithText("16:30").assertIsDisplayed()
        tap("시간 기준 보기")
        compose.onNodeWithText("UTC+09:00", substring = true).assertIsDisplayed()
        tap("시간 기준 닫기")
        tap("다음 기간")
        compose.onNodeWithText("주간 요약").assertDoesNotExist()
        view("주간")
        tap("2026년 12월 12일 (토) 예정 1건")
        compose.onNodeWithText("주간 요약").assertIsDisplayed()
        view("월간")
        for (size in listOf(304, 320, 328, 335, 336, 344, 360)) {
            compose.runOnIdle { width.value = size }
            for (label in listOf("7일 (월)", "13일 (일)")) {
                val cell = compose.onNodeWithContentDescription("2026년 12월 $label 예정 0건")
                    .assertIsDisplayed().getUnclippedBoundsInRoot()
                assertTrue(cell.left >= 0.dp && cell.right <= size.dp)
                assertTrue(cell.right - cell.left >= 48.dp && cell.bottom - cell.top >= 48.dp)
            }
        }
        tap("2026년 12월 13일 (일) 예정 0건")
        tap("2026년 12월 12일 (토) 예정 1건")
        tap("다음 기간")
        compose.onNodeWithText("2027년 1월 12일 (화)").assertIsDisplayed()
        view("오늘")
        compose.onNodeWithText("16:30").assertIsDisplayed()
    }
}
