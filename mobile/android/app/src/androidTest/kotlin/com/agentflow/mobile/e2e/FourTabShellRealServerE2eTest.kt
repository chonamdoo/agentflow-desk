package com.agentflow.mobile.e2e

import android.content.Context
import android.content.Intent
import android.net.Uri
import android.util.Log
import android.view.KeyEvent
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertHasClickAction
import androidx.compose.ui.test.assertHasNoClickAction
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.hasClickAction
import androidx.compose.ui.test.hasScrollToIndexAction
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.hasText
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
import androidx.compose.ui.test.performScrollToIndex
import androidx.compose.ui.test.performScrollToNode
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

        composeRule.withRealServerMainActivity(launchIntent) {
            val pairingLabels = listOf(
                "코드가 같습니다",
                "주소가 같습니다",
                "호스트 확인하고 연결",
                "이 권한으로 연결",
                "생체 인증 없이 완료",
                "완료",
                "대화로",
                "닫기",
            )
            val deadlineMs = System.currentTimeMillis() + 45_000L
            while (System.currentTimeMillis() < deadlineMs) {
                if (hasAnyText("확인") && hasAnyText("프로젝트") && hasAnyText("홈") && !hasAnyText("코드가 같습니다") && !hasAnyText("대화로")) {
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

            composeRule.waitUntil(timeoutMillis = 20_000L) {
                composeRule.onAllNodes(hasContentDescription("확인")).fetchSemanticsNodes().isNotEmpty()
            }
            composeRule.onAllNodesWithContentDescription("확인").onFirst().performClick()
            composeRule.waitForIdle()
            val confirmTopBar = composeRule.onNodeWithTag("agentflow-top-bar").assertIsDisplayed().getUnclippedBoundsInRoot()
            composeRule.onAllNodesWithContentDescription("설정").assertCountEquals(1)
            composeRule.onAllNodesWithText("모바일 QA").assertCountEquals(0)
            Log.i("FourTabShellE2E", "CONFIRM_TOPBAR h=${(confirmTopBar.bottom - confirmTopBar.top).value}")
            assertTrue("Confirm top bar height >= 62dp", (confirmTopBar.bottom - confirmTopBar.top).value >= 61.5f)

            verifyChannelJourney()
            verifyWorkflowJourney()
            verifySettingsLayer()
            composeRule.onAllNodesWithContentDescription("프로젝트").onFirst().performClick()
            composeRule.waitForIdle()
            val projectsTopBar = composeRule.onNodeWithTag("agentflow-top-bar").assertIsDisplayed().getUnclippedBoundsInRoot()
            val searchBounds = composeRule.onNodeWithContentDescription("프로젝트 검색")
                .assertIsDisplayed()
                .getUnclippedBoundsInRoot()
            Log.i("FourTabShellE2E", "PROJECTS_TOPBAR h=${(projectsTopBar.bottom - projectsTopBar.top).value} searchH=${(searchBounds.bottom - searchBounds.top).value}")
            assertTrue("Projects top bar height >= 48dp", (projectsTopBar.bottom - projectsTopBar.top).value >= 47.5f)
            assertTrue("Projects search pill height >= 44dp", (searchBounds.bottom - searchBounds.top).value >= 43.5f)
            composeRule.onAllNodesWithText("전체 대화 검색").assertCountEquals(0)
            composeRule.onAllNodesWithText("필터 및 작업").assertCountEquals(0)

            waitForText("agentflow-desk", 15_000L)
            composeRule.onAllNodesWithText("agentflow-desk").onFirst().performClick()
            composeRule.waitForIdle()
            composeRule.onNodeWithTag("project-detail-chip-row").assertIsDisplayed()
            val detail = composeRule.onNodeWithTag("project-detail-list")
            composeRule.onNodeWithTag("project-manage-toggle").performScrollTo().performClick()
            fun openProjectTool(label: String) {
                detail.performScrollToNode(hasText(label))
                composeRule.onNodeWithText(label).performScrollTo().performClick()
                composeRule.waitForIdle()
            }
            openProjectTool("생각 정리")
            waitForText("프로젝트 메모", 10_000L)
            composeRule.onNodeWithTag("project-note").performScrollTo().assertIsDisplayed()
            composeRule.onNodeWithTag("project-note-close").assertIsDisplayed().performClick()
            composeRule.waitForIdle()
            composeRule.onNodeWithTag("project-note").assertDoesNotExist()
            openProjectTool("생각 정리")
            composeRule.onNodeWithTag("project-note").performScrollTo().assertIsDisplayed()
            composeRule.onNodeWithTag("project-note-close").performClick()
            composeRule.waitForIdle()
            openProjectTool("Git · 터미널")
            detail.performScrollToNode(hasText("터미널 기록"))
            composeRule.onNodeWithText("터미널 기록").performScrollTo().performClick()
            composeRule.waitUntil(10_000L) {
                hasAnyText("활성 대화가 없습니다") || hasAnyText("명령 원문과 출력은 표시하지 않습니다.")
            }
            composeRule.onNodeWithText("Git 상태").performClick()
            composeRule.waitUntil(10_000L) {
                hasAnyText("활성 대화가 없습니다") || composeRule.onAllNodesWithText("앞섬 ", substring = true).fetchSemanticsNodes().isNotEmpty()
            }
            composeRule.onAllNodesWithText("조회 실패").assertCountEquals(0)

            detail.performScrollToIndex(0)
            composeRule.onNodeWithContentDescription("프로젝트 목록").performClick()
            composeRule.openBotsFromProjectMenu()
            val botsTopBar = composeRule.onNodeWithTag("agentflow-top-bar").assertIsDisplayed().getUnclippedBoundsInRoot()
            waitForText("개인 봇", 15_000L)
            val personalBounds = composeRule.onNodeWithText("개인 봇").assertIsDisplayed().getUnclippedBoundsInRoot()
            composeRule.onAllNodesWithText("봇").assertCountEquals(0)
            Log.i("FourTabShellE2E", "BOTS_TOPBAR h=${(botsTopBar.bottom - botsTopBar.top).value} personalTop=${personalBounds.top.value}")
            assertTrue("Bots top bar height >= 62dp", (botsTopBar.bottom - botsTopBar.top).value >= 61.5f)
            assertTrue("Personal bots section follows the title", personalBounds.top >= botsTopBar.bottom)
            composeRule.closeBotList()
            composeRule.onNodeWithContentDescription("프로젝트 검색").assertIsDisplayed()
            composeRule.onAllNodesWithText("전체 대화 검색").assertCountEquals(0)
            composeRule.onAllNodesWithText("필터 및 작업").assertCountEquals(0)
        }
    }

    private fun openSettingsPage(label: String) {
        composeRule.onNodeWithContentDescription("설정").performClick()
        composeRule.onNode(hasScrollToIndexAction()).performScrollToNode(hasText(label))
        composeRule.onNodeWithText(label).performScrollTo().performClick()
    }

    private fun leaveSettingsIndex() {
        composeRule.onNodeWithContentDescription("설정 검색").assertIsDisplayed()
        InstrumentationRegistry.getInstrumentation().sendKeyDownUpSync(KeyEvent.KEYCODE_BACK)
        composeRule.waitUntil(10_000L) {
            composeRule.onAllNodesWithContentDescription("설정").fetchSemanticsNodes().size == 1
        }
    }

    private fun verifyChannelJourney() {
        composeRule.onNodeWithContentDescription("설정").performClick()
        composeRule.onNode(hasScrollToIndexAction()).performScrollToNode(hasText("연결") and hasClickAction())
        composeRule.onNode(hasText("연결") and hasClickAction()).performScrollTo().performClick()
        composeRule.onNodeWithTag("connections-tab-tools").assertIsDisplayed()
        composeRule.onNodeWithTag("connections-tab-channels").assertIsDisplayed()
        composeRule.onNodeWithTag("connections-tab-external-bots").assertIsDisplayed()
        composeRule.onNodeWithTag("connections-tab-channels").performClick()
        composeRule.onNode(hasScrollToIndexAction()).performScrollToNode(hasText("승인 티켓"))
        composeRule.onNodeWithText("승인 티켓").performClick()
        val preview = "예시 티켓 · 사용 전 · 실제 코드는 발급하지 않았습니다."
        composeRule.onNodeWithText("발급 미리보기").performScrollTo().performClick()
        composeRule.onNodeWithText(preview).performScrollTo().assertIsDisplayed()
        composeRule.onNodeWithText("예시 티켓 폐기").performScrollTo().performClick()
        composeRule.onNodeWithText("발급 미리보기").assertIsDisplayed()
        composeRule.onNodeWithText(preview).assertDoesNotExist()
        composeRule.onNodeWithContentDescription("뒤로").assertIsDisplayed().performClick()
        composeRule.onNode(hasScrollToIndexAction()).performScrollToNode(hasText("외부 수신"))
        composeRule.onNodeWithText("외부 수신").performClick()
        composeRule.onNodeWithText("웹훅 및 테스트").performScrollTo().assertIsDisplayed()
        composeRule.waitUntil(10_000L) {
            hasAnyText("선택한 채널에 웹훅 연결이 없습니다.") ||
                composeRule.onAllNodesWithText("서명 확인은 데스크톱에서 진행하세요.", substring = true).fetchSemanticsNodes().isNotEmpty()
        }
        composeRule.onNodeWithContentDescription("뒤로").assertIsDisplayed().performClick()
        composeRule.onNodeWithTag("connections-tab-external-bots").assertIsDisplayed().performClick()
        composeRule.onNodeWithContentDescription("뒤로").assertIsDisplayed().performClick()
        leaveSettingsIndex()
    }

    private fun verifyWorkflowJourney() {
        openSettingsPage("작업 흐름 · 에이전트")
        composeRule.onNodeWithText("코딩 작업 흐름").performScrollTo().performClick()
        composeRule.onNodeWithContentDescription("작업 계획 위로").performScrollTo().performClick()
        composeRule.onNode(hasScrollToIndexAction()).performScrollToNode(hasText("YAML 보기"))
        composeRule.onNodeWithText("YAML 보기").performScrollTo().performClick()
        val order = "steps:\n  - \"작업 계획\"\n  - \"요청 확인\""
        composeRule.onNodeWithText(order, substring = true).performScrollTo().assertIsDisplayed()
        composeRule.onNode(hasScrollToIndexAction()).performScrollToNode(hasText("실행 기록"))
        composeRule.onNodeWithText("실행 기록").performScrollTo().performClick()
        composeRule.waitUntil(10_000L) {
            hasAnyText("아직 실행 기록이 없습니다") ||
                composeRule.onAllNodesWithText("완료한 단계 ", substring = true).fetchSemanticsNodes().isNotEmpty()
        }
        composeRule.onNodeWithText("설정").assertIsDisplayed().performClick()
        composeRule.onNodeWithText("에이전트 구성").performScrollTo().performClick()
        composeRule.onNodeWithText("프로젝트 작업 지침과 검증 방법").assertIsDisplayed()
        composeRule.onNode(hasText("설정") or hasText("설정으로")).assertIsDisplayed().performClick()
        composeRule.onNodeWithText("설정").assertIsDisplayed().performClick()
        leaveSettingsIndex()
    }

    private fun verifySettingsLayer() {
        fun assertLayer() {
            composeRule.onNodeWithContentDescription("설정 닫기").assertIsDisplayed().assertHasClickAction()
            composeRule.onAllNodesWithText("프로젝트").assertCountEquals(0)
        }
        fun verifyIndex() {
            assertLayer()
            composeRule.onNodeWithText("설정").assertIsDisplayed().assertHasNoClickAction()
            composeRule.onAllNodesWithText("작업으로 돌아가기").assertCountEquals(0)
        }
        fun openDetails() {
            composeRule.onNodeWithText("모델 · 계정").performScrollTo().performClick()
            assertLayer()
            composeRule.onNodeWithText("설정").assertIsDisplayed().assertHasClickAction()
        }
        fun close() {
            composeRule.onNodeWithContentDescription("설정 닫기").performClick()
            composeRule.onNodeWithTag("agentflow-top-bar").assertIsDisplayed()
            composeRule.onNodeWithContentDescription("설정 닫기").assertDoesNotExist()
            composeRule.onNodeWithContentDescription("설정").assertIsDisplayed()
        }
        composeRule.onNodeWithContentDescription("설정").performClick()
        verifyIndex()
        openDetails()
        composeRule.onNodeWithText("설정").performClick()
        verifyIndex()
        close()
        composeRule.onNodeWithContentDescription("설정").performClick()
        openDetails()
        close()
        composeRule.onNodeWithContentDescription("설정").performClick()
        composeRule.onNodeWithText("권한 · 프로젝트").performScrollTo().performClick()
        composeRule.onNodeWithText("권한 범위").performScrollTo().performClick()
        assertLayer()
        close()
    }

    private fun hasAnyText(text: String): Boolean =
        composeRule.onAllNodesWithText(text).fetchSemanticsNodes().isNotEmpty()

    private fun waitForText(text: String, timeoutMs: Long) {
        composeRule.waitUntil(timeoutMillis = timeoutMs) { hasAnyText(text) }
    }
}
