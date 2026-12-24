package com.agentflow.mobile

import com.agentflow.mobile.ui.UiFormat
import java.time.ZoneOffset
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
    fun resetsLabelCountsDownWithinADayAndNamesTheWeekdayBeyond() {
        assertEquals("2시간 11분 뒤 초기화", UiFormat.resetsLabel(now, now + (2 * 60 + 11) * 60_000L + 1_000))
        assertEquals("초기화 시각 미확인", UiFormat.resetsLabel(now, null))
        assertEquals("금 22:13 초기화", UiFormat.resetsLabel(now, now + 3 * 24 * 60 * 60_000L, ZoneOffset.UTC))
    }

    @Test
    fun usdUsesGroupingAndTwoDecimals() {
        assertEquals("\$1,041.00", UiFormat.usd(1041.0))
    }
}
