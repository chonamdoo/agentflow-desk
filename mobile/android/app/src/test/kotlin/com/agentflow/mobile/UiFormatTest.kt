package com.agentflow.mobile

import com.agentflow.mobile.core.designsystem.components.WorkingElapsedFormatter
import com.agentflow.mobile.ui.UiFormat
import org.junit.Assert.assertEquals
import org.junit.Test

class UiFormatTest {
    private val now = 1_700_000_000_000L

    @Test
    fun expiresLabelNeverClaimsAFutureForExpired() {
        assertEquals("5분 뒤 만료", UiFormat.expiresLabel(now, now + 5 * 60_000L + 5_000))
        assertEquals("만료됨", UiFormat.expiresLabel(now, now - 61_000L))
        assertEquals("만료 시각 없음", UiFormat.expiresLabel(now, 0))
    }

    @Test
    fun resetsLabelCountsDownInMinutesHoursAndDays() {
        assertEquals("2시간 11분 뒤 초기화", UiFormat.resetsLabel(now, now + (2 * 60 + 11) * 60_000L + 1_000))
        assertEquals("초기화 시각 미확인", UiFormat.resetsLabel(now, null))
        assertEquals("2일 11시간 뒤 초기화", UiFormat.resetsLabel(now, now + (2 * 24 + 11) * 60 * 60_000L + 1_000))
        assertEquals("3일 뒤 초기화", UiFormat.resetsLabel(now, now + 3 * 24 * 60 * 60_000L))
        assertEquals("초기화 시각 지남", UiFormat.resetsLabel(now, now - 60_000L))
    }

    @Test
    fun elapsedTimeUsesOneFormatAndDropsSecondsPastAnHour() {
        assertEquals("40초", WorkingElapsedFormatter.format(40_000L))
        assertEquals("12분 40초", WorkingElapsedFormatter.format((12 * 60 + 40) * 1_000L))
        assertEquals("5시간 47분", WorkingElapsedFormatter.format((5 * 3_600 + 47 * 60 + 59) * 1_000L))
        assertEquals("0초", WorkingElapsedFormatter.format(-5_000L))
    }

    @Test
    fun usdUsesGroupingAndTwoDecimals() {
        assertEquals("\$1,041.00", UiFormat.usd(1041.0))
    }
}
