package com.agentflow.mobile

import com.agentflow.mobile.ui.screens.HomeBriefingHelpers
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class HomeChromeErrorLocalizationTest {
    @Test
    fun formatsRawStreamAndLocalhostErrorsIntoKoreanBanner() {
        val formatted = HomeBriefingHelpers.formatUserFacingError(
            "unexpected end of stream on http://127.0.0.1:19253/api/sessions",
        )
        assertTrue(formatted.contains("호스트에 연결할 수 없습니다"))
        assertFalse(formatted.contains("127.0.0.1"))
        assertFalse(formatted.contains("end of stream"))
        assertEquals("프로젝트를 선택해 주세요", HomeBriefingHelpers.formatUserFacingError("프로젝트를 선택해 주세요"))
    }
}
