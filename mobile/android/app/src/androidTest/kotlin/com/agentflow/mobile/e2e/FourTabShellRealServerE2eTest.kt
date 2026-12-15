package com.agentflow.mobile.e2e

import android.content.Context
import android.content.Intent
import android.net.Uri
import android.util.Log
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.junit4.createEmptyComposeRule
import androidx.compose.ui.test.onAllNodesWithContentDescription
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onFirst
import androidx.compose.ui.test.onLast
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.test.core.app.ActivityScenario
import androidx.test.core.app.ApplicationProvider
import androidx.test.platform.app.InstrumentationRegistry
import com.agentflow.mobile.MainActivity
import java.net.HttpURLConnection
import java.net.URL
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test

class FourTabShellRealServerE2eTest {

    @get:Rule
    val composeRule = createEmptyComposeRule()

    private fun httpHealth(baseUrl: String, token: String): Int {
        val conn = (URL("${baseUrl.trimEnd('/')}/api/health").openConnection() as HttpURLConnection).apply {
            requestMethod = "GET"
            connectTimeout = 10_000
            readTimeout = 10_000
            if (token.isNotBlank()) {
                setRequestProperty("Authorization", "Bearer $token")
            }
        }
        val code = conn.responseCode
        conn.disconnect()
        return code
    }

    @Test
    fun unifiedFourTabShellTopBarsSearchInputAndBotsOrderingWorkAgainstLiveServer() {
        val args = InstrumentationRegistry.getArguments()
        val serverUrl = args.getString("afdesk_server_url")?.trim().orEmpty().trimEnd('/')
        val pairUri = args.getString("afdesk_pair_uri")?.trim().orEmpty()
        val token = args.getString("afdesk_token")?.trim().orEmpty()
        require(serverUrl.isNotEmpty() && pairUri.isNotEmpty()) {
            "Missing required instrumentation arguments 'afdesk_server_url' and 'afdesk_pair_uri'"
        }
        assertEquals("Live af-desk-server /api/health must return HTTP 200", 200, httpHealth(serverUrl, token))

        val context = ApplicationProvider.getApplicationContext<Context>()
        val launchIntent = Intent(Intent.ACTION_VIEW, Uri.parse(pairUri), context, MainActivity::class.java)

        ActivityScenario.launch<MainActivity>(launchIntent).use {
            val pairingLabels = listOf(
                "코드가 같습니다",
                "주소가 같습니다",
                "호스트 확인하고 연결",
                "이 권한으로 연결",
                "생체 인증 없이 완료",
                "완료",
                "홈으로",
                "닫기",
            )
            val deadlineMs = System.currentTimeMillis() + 45_000L
            while (System.currentTimeMillis() < deadlineMs) {
                if (hasAnyText("확인") && hasAnyText("프로젝트") && hasAnyText("봇") && !hasAnyText("코드가 같습니다") && !hasAnyText("홈으로")) {
                    break
                }
                var clicked = false
                for (label in pairingLabels) {
                    if (hasAnyText(label)) {
                        val node = composeRule.onAllNodesWithText(label).onFirst()
                        runCatching { node.performScrollTo() }
                        node.performClick()
                        composeRule.waitForIdle()
                        clicked = true
                        break
                    }
                }
                if (!clicked) Thread.sleep(300L)
            }

            waitForText("확인", 20_000L)
            composeRule.onAllNodesWithText("확인").onFirst().performClick()
            composeRule.waitForIdle()
            val confirmTopBar = composeRule.onNodeWithTag("agentflow-top-bar").assertIsDisplayed().getUnclippedBoundsInRoot()
            composeRule.onAllNodesWithContentDescription("설정").assertCountEquals(1)
            Log.i("FourTabShellE2E", "CONFIRM_TOPBAR h=${(confirmTopBar.bottom - confirmTopBar.top).value}")
            assertTrue("Confirm top bar height >= 62dp", (confirmTopBar.bottom - confirmTopBar.top).value >= 61.5f)

            composeRule.onAllNodesWithText("프로젝트").onFirst().performClick()
            composeRule.waitForIdle()
            val projectsTopBar = composeRule.onNodeWithTag("agentflow-top-bar").assertIsDisplayed().getUnclippedBoundsInRoot()
            val searchBounds = composeRule.onNodeWithContentDescription("프로젝트 · 대화 이름 검색")
                .assertIsDisplayed()
                .getUnclippedBoundsInRoot()
            Log.i("FourTabShellE2E", "PROJECTS_TOPBAR h=${(projectsTopBar.bottom - projectsTopBar.top).value} searchH=${(searchBounds.bottom - searchBounds.top).value}")
            assertTrue("Projects top bar height >= 62dp", (projectsTopBar.bottom - projectsTopBar.top).value >= 61.5f)
            assertTrue("Projects SearchInput height >= 48dp", (searchBounds.bottom - searchBounds.top).value >= 47.5f)

            waitForText("agentflow-desk", 15_000L)
            composeRule.onAllNodesWithText("agentflow-desk").onFirst().performClick()
            composeRule.waitForIdle()
            composeRule.onNodeWithTag("project-detail-chip-row").assertIsDisplayed()

            composeRule.onAllNodesWithText("봇").onFirst().performClick()
            composeRule.waitForIdle()
            val botsTopBar = composeRule.onNodeWithTag("agentflow-top-bar").assertIsDisplayed().getUnclippedBoundsInRoot()
            waitForText("개인 봇", 15_000L)
            val personalBounds = composeRule.onNodeWithText("개인 봇").assertIsDisplayed().getUnclippedBoundsInRoot()
            val dockBotTab = composeRule.onAllNodesWithText("봇").onLast().getUnclippedBoundsInRoot()
            Log.i("FourTabShellE2E", "BOTS_TOPBAR h=${(botsTopBar.bottom - botsTopBar.top).value} personalTop=${personalBounds.top.value} dockTop=${dockBotTab.top.value}")
            assertTrue("Bots top bar height >= 62dp", (botsTopBar.bottom - botsTopBar.top).value >= 61.5f)
            assertTrue("Personal bots section renders near top above dock", personalBounds.bottom.value < dockBotTab.top.value)
        }
    }

    private fun hasAnyText(text: String): Boolean =
        composeRule.onAllNodesWithText(text).fetchSemanticsNodes().isNotEmpty()

    private fun waitForText(text: String, timeoutMs: Long) {
        composeRule.waitUntil(timeoutMillis = timeoutMs) { hasAnyText(text) }
    }
}
