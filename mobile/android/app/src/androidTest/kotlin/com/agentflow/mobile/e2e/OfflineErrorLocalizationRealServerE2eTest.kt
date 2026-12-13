package com.agentflow.mobile.e2e

import android.content.Context
import android.content.Intent
import android.net.Uri
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.createEmptyComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onFirst
import androidx.compose.ui.test.performClick
import androidx.test.core.app.ActivityScenario
import androidx.test.core.app.ApplicationProvider
import androidx.test.espresso.Espresso
import androidx.test.platform.app.InstrumentationRegistry
import com.agentflow.mobile.MainActivity
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import java.net.HttpURLConnection
import java.net.URL

class OfflineErrorLocalizationRealServerE2eTest {
    @get:Rule
    val composeRule = createEmptyComposeRule()

    @Test
    fun roomAndSessionScreensLocalizeUnreachableErrorAndExposeRetryWithoutRawLeaks() {
        val args = InstrumentationRegistry.getArguments()
        val pairUri = args.getString("afdesk_pair_uri")?.trim().orEmpty()
        require(pairUri.isNotEmpty()) { "Missing instrumentation argument 'afdesk_pair_uri'" }
        val proxyCtrlUrl = args.getString("afdesk_proxy_ctrl_url")?.trim().orEmpty()
        require(proxyCtrlUrl.isNotEmpty()) { "Missing instrumentation argument 'afdesk_proxy_ctrl_url'" }
        val roomName = args.getString("afdesk_room_name")?.trim().orEmpty().ifEmpty { "릴리즈 점검" }
        val projectName = args.getString("afdesk_project_name")?.trim().orEmpty().ifEmpty { "atlas-api" }
        val sessionTitle = args.getString("afdesk_session_title")?.trim().orEmpty().ifEmpty { "회귀 점검 1" }

        val context = ApplicationProvider.getApplicationContext<Context>()
        val launchIntent = Intent(Intent.ACTION_VIEW, Uri.parse(pairUri), context, MainActivity::class.java)
        val pairingLabels = listOf(
            "주소가 같습니다",
            "코드가 같습니다",
            "호스트 확인하고 연결",
            "이 권한으로 연결",
            "생체 인증 없이 완료",
            "완료",
            "홈으로",
        )

        postProxyControl(proxyCtrlUrl, "/__test_proxy/restore")
        try {
            ActivityScenario.launch<MainActivity>(launchIntent).use {
                val deadlineMs = System.currentTimeMillis() + 45_000L
                var paired = false
                while (System.currentTimeMillis() < deadlineMs) {
                    if (
                        hasAnyNodeWithText("봇") &&
                        hasAnyNodeWithText("프로젝트") &&
                        !hasAnyNodeWithText("주소가 같습니다") &&
                        !hasAnyNodeWithText("코드가 같습니다") &&
                        !hasAnyNodeWithText("홈으로")
                    ) {
                        paired = true
                        break
                    }
                    for (label in pairingLabels) {
                        if (hasAnyNodeWithText(label)) {
                            composeRule.onAllNodesWithText(label).onFirst().performClick()
                            composeRule.waitForIdle()
                            break
                        }
                    }
                    Thread.sleep(500)
                }
                assertTrue("Pairing must complete before offline verification", paired)

                composeRule.onAllNodesWithText("봇").onFirst().assertIsDisplayed().performClick()
                composeRule.waitForIdle()
                assertTrue("Seeded room '$roomName' must be listed under 봇 tab", waitForNode(roomName, 15_000L))

                postProxyControl(proxyCtrlUrl, "/__test_proxy/cut")
                composeRule.onAllNodesWithText(roomName).onFirst().assertIsDisplayed().performClick()
                composeRule.waitForIdle()

                val roomErrorVisible = waitForCondition(20_000L) {
                    hasSubstringNode("호스트에 연결할 수 없습니다") && hasAnyNodeWithText("다시 시도")
                }
                assertTrue(
                    "Room screen must display localized '호스트에 연결할 수 없습니다' and '다시 시도' button during outage",
                    roomErrorVisible,
                )
                assertNoRawNetworkErrorLeaks()

                postProxyControl(proxyCtrlUrl, "/__test_proxy/restore")
                composeRule.onAllNodesWithText("다시 시도").onFirst().assertIsDisplayed().performClick()
                composeRule.waitForIdle()

                val roomRecovered = waitForCondition(20_000L) {
                    !hasSubstringNode("호스트에 연결할 수 없습니다") && hasAnyNodeWithText(roomName)
                }
                assertTrue("Room '$roomName' must recover cleanly after tapping 다시 시도", roomRecovered)
                assertNoRawNetworkErrorLeaks()

                Espresso.pressBack()
                composeRule.waitForIdle()
                assertTrue("Must return to bottom tab bar before opening 프로젝트 tab", waitForNode("프로젝트", 10_000L))

                composeRule.onAllNodesWithText("프로젝트").onFirst().assertIsDisplayed().performClick()
                composeRule.waitForIdle()
                assertTrue("Seeded project '$projectName' must be listed under 프로젝트 tab", waitForNode(projectName, 15_000L))
                composeRule.onAllNodesWithText(projectName).onFirst().assertIsDisplayed().performClick()
                composeRule.waitForIdle()
                assertTrue("Seeded session '$sessionTitle' must be listed under '$projectName'", waitForNode(sessionTitle, 15_000L))

                postProxyControl(proxyCtrlUrl, "/__test_proxy/cut")
                composeRule.onAllNodesWithText(sessionTitle).onFirst().assertIsDisplayed().performClick()
                composeRule.waitForIdle()

                val sessionErrorVisible = waitForCondition(20_000L) {
                    hasSubstringNode("대화를 불러오지 못했습니다") &&
                        hasSubstringNode("호스트에 연결할 수 없습니다") &&
                        hasAnyNodeWithText("다시 시도")
                }
                assertTrue(
                    "Session screen must display localized '대화를 불러오지 못했습니다', '호스트에 연결할 수 없습니다', and '다시 시도' during outage",
                    sessionErrorVisible,
                )
                assertNoRawNetworkErrorLeaks()

                postProxyControl(proxyCtrlUrl, "/__test_proxy/restore")
                composeRule.onAllNodesWithText("다시 시도").onFirst().assertIsDisplayed().performClick()
                composeRule.waitForIdle()

                val sessionRecovered = waitForCondition(20_000L) {
                    !hasSubstringNode("대화를 불러오지 못했습니다") &&
                        !hasSubstringNode("호스트에 연결할 수 없습니다") &&
                        hasAnyNodeWithText(sessionTitle)
                }
                assertTrue("Session '$sessionTitle' must recover cleanly after tapping 다시 시도", sessionRecovered)
                assertNoRawNetworkErrorLeaks()
            }
        } finally {
            runCatching { postProxyControl(proxyCtrlUrl, "/__test_proxy/restore") }
        }
    }

    private fun postProxyControl(baseUrl: String, path: String) {
        val conn = (URL("${baseUrl.trimEnd('/')}$path").openConnection() as HttpURLConnection).apply {
            requestMethod = "POST"
            connectTimeout = 5_000
            readTimeout = 5_000
            doOutput = false
        }
        try {
            val status = conn.responseCode
            assertEquals("Proxy control $path must return HTTP 200", 200, status)
        } finally {
            conn.disconnect()
        }
    }

    private fun assertNoRawNetworkErrorLeaks() {
        assertFalse(hasSubstringNode("unexpected end of stream"))
        assertFalse(hasSubstringNode("end of stream"))
        assertFalse(hasSubstringNode("http://127.0.0.1"))
        assertFalse(hasSubstringNode("127.0.0.1:"))
        assertFalse(hasSubstringNode("http://localhost"))
        assertFalse(hasSubstringNode("Failed to connect"))
    }

    private fun waitForCondition(timeoutMs: Long, predicate: () -> Boolean): Boolean {
        val deadline = System.currentTimeMillis() + timeoutMs
        while (System.currentTimeMillis() < deadline) {
            if (predicate()) return true
            Thread.sleep(350)
        }
        return false
    }

    private fun waitForNode(text: String, timeoutMs: Long): Boolean =
        waitForCondition(timeoutMs) { hasAnyNodeWithText(text) }

    private fun hasAnyNodeWithText(text: String): Boolean =
        runCatching {
            composeRule.onAllNodesWithText(text, useUnmergedTree = true).fetchSemanticsNodes().isNotEmpty()
        }.getOrDefault(false)

    private fun hasSubstringNode(text: String): Boolean =
        runCatching {
            composeRule.onAllNodesWithText(text, substring = true, ignoreCase = true, useUnmergedTree = true)
                .fetchSemanticsNodes()
                .isNotEmpty()
        }.getOrDefault(false)
}
