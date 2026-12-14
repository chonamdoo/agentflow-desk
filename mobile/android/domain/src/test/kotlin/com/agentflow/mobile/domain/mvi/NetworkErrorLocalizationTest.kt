package com.agentflow.mobile.domain.mvi

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class NetworkErrorLocalizationTest {
    @Test
    fun localizesRawStreamAndLoopbackHostErrors() {
        val rawErrors = listOf(
            "unexpected end of stream on http://127.0.0.1:19253/...",
            "Failed to connect to /127.0.0.1:19253",
            "end of stream",
            "http://localhost:8080/api/rooms",
            "https://127.0.0.1:443",
            "",
        )
        for (raw in rawErrors) {
            val formatted = formatUserFacingNetworkError(raw)
            assertTrue(formatted.contains("호스트에 연결할 수 없습니다"))
            assertFalse(formatted.contains("127.0.0.1"))
            assertFalse(formatted.contains("localhost"))
            assertFalse(formatted.contains("end of stream"))
        }
        assertEquals("권한이 부족합니다", formatUserFacingNetworkError("권한이 부족합니다"))
    }

    @Test
    fun unreachableBodyAvoidsDuplicateDesktopGuidance() {
        val networkBody = formatUserFacingUnreachableBody("unexpected end of stream on http://127.0.0.1:19253")
        assertEquals(
            "호스트에 연결할 수 없습니다. 데스크톱 상태를 확인한 뒤 다시 시도해 주세요.",
            networkBody,
        )
        val customBody = formatUserFacingUnreachableBody("권한 만료")
        assertTrue(customBody.contains("권한 만료"))
        assertTrue(customBody.contains("데스크톱이 켜져 있는지 확인"))
    }
}
