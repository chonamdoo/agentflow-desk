package com.agentflow.mobile

import com.agentflow.mobile.ui.UiFormat
import java.time.ZoneOffset
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class UiFormatTest {
    private val now = 1_700_000_000_000L

    @Test
    fun relativeAgoUsesMinutesHoursDays() {
        assertEquals("방금", UiFormat.relativeAgo(now, now - 20_000))
        assertEquals("11분 전", UiFormat.relativeAgo(now, now - 11 * 60_000L))
        assertEquals("2시간 전", UiFormat.relativeAgo(now, now - 120 * 60_000L))
        assertEquals("3일 전", UiFormat.relativeAgo(now, now - 3 * 24 * 60 * 60_000L))
    }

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
        // 1_700_000_000_000 = 2023-11-14T22:13:20Z (Tuesday); +3 days at the same wall clock is Friday 22:13 UTC
        assertEquals("금 22:13 초기화", UiFormat.resetsLabel(now, now + 3 * 24 * 60 * 60_000L, ZoneOffset.UTC))
    }

    @Test
    fun tailnetNameOnlyForMagicDns() {
        assertEquals("tail8f2", UiFormat.tailnetName("m5-studio.tail8f2.ts.net:8787"))
        assertNull(UiFormat.tailnetName("192.168.0.4:8787"))
    }

    @Test
    fun usdUsesGroupingAndTwoDecimals() {
        assertEquals("\$1,041.00", UiFormat.usd(1041.0))
    }

    @Test
    fun hostLabelPreservesIpAddressesAndTrimsHostnameSuffixes() {
        assertEquals("로컬 Nara (127.0.0.1:4317)", UiFormat.hostLabel("http://127.0.0.1:4317"))
        assertEquals("로컬 Nara (10.0.2.2:4317)", UiFormat.hostLabel("http://10.0.2.2:4317"))
        assertEquals("로컬 Nara ([::1]:4317)", UiFormat.hostLabel("http://[::1]:4317"))
        assertEquals("로컬 Nara (localhost:4317)", UiFormat.hostLabel("http://localhost:4317"))
        assertEquals("192.168.0.4:4317", UiFormat.hostLabel("http://192.168.0.4:4317"))
        assertEquals("100.64.0.1:4317", UiFormat.hostLabel("https://100.64.0.1:4317"))
        assertEquals("m5-studio", UiFormat.hostLabel("https://m5-studio.tail8f2.ts.net:8787"))
        assertEquals("My Desk", UiFormat.hostLabel("", displayName = "My Desk"))
    }
}
