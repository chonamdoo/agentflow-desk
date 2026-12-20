package com.agentflow.mobile.e2e

import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsSelected
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.data.mapper.DeskMappers
import com.agentflow.mobile.ui.screens.ScheduleCalendar
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.runBlocking
import okhttp3.OkHttpClient
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h880dp-xhdpi")
class ScheduleCalendarServerTest {
    @get:Rule val compose = createComposeRule()

    @Test
    fun realUpcomingRoutinePersistsAcrossCalendarViews() {
        val port = requireNotNull(System.getenv("AF_CALENDAR_PORT")).toInt()
        require(port in 1..65535)
        val key = requireNotNull(System.getenv("AF_CALENDAR_TEST_KEY"))
        val client = OkHttpClient.Builder().followRedirects(false).addInterceptor { chain ->
            chain.proceed(chain.request().newBuilder().header("Authorization", "Bearer $key").build())
        }.build()
        val retrofit = NetworkModule.provideRetrofit(client, NetworkModule.provideJson())
            .newBuilder().baseUrl("http://127.0.0.1:$port/").build()
        val api = NetworkModule.provideApiService(retrofit)
        val response = runBlocking(Dispatchers.IO) { api.getScheduleCalendar(tzOffsetMinutes = 540) }
        assertEquals(200, response.code())
        val schedule = DeskMappers.mapScheduleCalendar(requireNotNull(response.body()))
        val event = schedule.upcoming.first { it.botId == "calendar-test" }
        assertEquals("주간 요약", event.title)
        require(schedule.timezone.isNotBlank())
        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                ScheduleCalendar(event.scheduledAtEpochMs, schedule.timezone, schedule.upcoming)
            }
        }
        val tabs = listOf("일간", "주간", "월간").map { compose.onNodeWithText(it) }
        for (tab in tabs) {
            tab.performClick().assertIsSelected()
            compose.onNodeWithText(event.title).assertIsDisplayed()
            for ((left, right) in tabs.zipWithNext()) {
                assertEquals(8.dp, right.getUnclippedBoundsInRoot().left - left.getUnclippedBoundsInRoot().right)
            }
        }
        compose.onNodeWithText(schedule.timezone, substring = true).assertDoesNotExist()
        compose.onNodeWithContentDescription("시간 기준 보기").performClick()
        compose.onNodeWithText(schedule.timezone, substring = true).assertIsDisplayed()
        compose.onNodeWithContentDescription("시간 기준 닫기").performClick()
        compose.onNodeWithText(schedule.timezone, substring = true).assertDoesNotExist()
    }
}
