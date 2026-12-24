package com.agentflow.mobile

import androidx.compose.runtime.getValue
import androidx.compose.runtime.setValue
import androidx.compose.ui.test.junit4.v2.createComposeRule
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.domain.mvi.BriefingReducer
import com.agentflow.mobile.domain.mvi.BriefingUiState
import com.agentflow.mobile.domain.mvi.HomeContentState
import com.agentflow.mobile.domain.mvi.HomeUiState
import com.agentflow.mobile.domain.mvi.formatUserFacingNetworkError
import com.agentflow.mobile.domain.mvi.formatUserFacingUnreachableBody
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h740dp-xhdpi")
class FourTabShellPolishTest {
    @get:Rule
    val composeRule = createComposeRule()

    @Test
    fun formatsRawEnglishNetworkExceptionsIntoKoreanRecoveryCopyAndPreservesAuthAndServerErrors() {
        val expectedKo = "호스트에 연결할 수 없습니다. 데스크톱 상태를 확인한 뒤 다시 시도해 주세요."
        val rawSamples = listOf(
            "unexpected end of stream on http://127.0.0.1:19133/...",
            "Failed to connect to /127.0.0.1:19133",
            "Socket closed",
            "No route to host",
            "ECONNREFUSED",
            "EHOSTUNREACH",
            "ENETUNREACH",
            "Socket timeout while reading",
        )
        for (raw in rawSamples) {
            val formatted = formatUserFacingNetworkError(raw)
            assertEquals(expectedKo, formatted)
            assertFalse(formatted.contains(raw, ignoreCase = true))
            assertEquals(expectedKo, formatUserFacingUnreachableBody(raw))
        }

        assertEquals("권한이 부족합니다.", formatUserFacingNetworkError("권한이 부족합니다."))
        assertEquals(
            "서버 내부 오류 (500)\n데스크톱이 켜져 있는지 확인하거나 기기를 다시 연결하세요.",
            formatUserFacingUnreachableBody("서버 내부 오류 (500)"),
        )

        val host = HostProfile(
            id = "h1",
            displayName = "Studio Mac",
            baseUrl = "http://127.0.0.1:19133",
            transportKind = TailscaleTransportKind.LAN_FALLBACK,
            scope = "mobile:standard",
        )
        val authExpired = HomeContentState.from(
            HomeUiState(activeHost = host, authExpired = true, errorMessage = "401 Unauthorized — 기기 인증 만료"),
        )
        assertTrue(authExpired is HomeContentState.AuthExpired)
        assertEquals("401 Unauthorized — 기기 인증 만료", (authExpired as HomeContentState.AuthExpired).message)

        val forbidden = HomeContentState.from(
            HomeUiState(activeHost = host, errorMessage = "403 Forbidden — 읽기 전용 권한입니다."),
        )
        assertTrue(forbidden is HomeContentState.Unreachable)
        assertEquals("403 Forbidden — 읽기 전용 권한입니다.", (forbidden as HomeContentState.Unreachable).message)

        val serverError = HomeContentState.from(
            HomeUiState(activeHost = host, errorMessage = "HTTP 500 Internal Server Error"),
        )
        assertTrue(serverError is HomeContentState.Unreachable)
        assertEquals("HTTP 500 Internal Server Error", (serverError as HomeContentState.Unreachable).message)

        val unreachable = HomeContentState.from(
            HomeUiState(activeHost = host, errorMessage = rawSamples.first()),
        )
        assertTrue(unreachable is HomeContentState.Unreachable)
        assertEquals(expectedKo, (unreachable as HomeContentState.Unreachable).message)

        val failedBriefing = BriefingReducer.failed(BriefingUiState(), rawSamples.first(), connectionLost = true)
        assertEquals(expectedKo, failedBriefing.resultMessage)
    }
}
