package com.agentflow.mobile.e2e

import android.content.Intent
import android.net.Uri
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.hasScrollToIndexAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.v2.createEmptyComposeRule
import androidx.compose.ui.test.onFirst
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollToNode
import androidx.test.platform.app.InstrumentationRegistry
import com.agentflow.mobile.MainActivity
import org.junit.Rule
import org.junit.Test

class WorkflowDelegationRealServerE2eTest {
    @get:Rule
    val compose = createEmptyComposeRule()

    @Test
    fun flowBrowserLoadsRealServerWorkflowRunsAndDisplaysExpectedDelegationLabel() {
        val args = InstrumentationRegistry.getArguments()
        val uri = requireNotNull(args.getString("afdesk_pair_uri")?.takeIf { it.isNotBlank() }) {
            "Missing required instrumentation argument: afdesk_pair_uri"
        }
        val expectedLabel = requireNotNull(args.getString("afdesk_expected_label")?.takeIf { it.isNotBlank() }) {
            "Missing required instrumentation argument: afdesk_expected_label"
        }
        val instrumentation = InstrumentationRegistry.getInstrumentation()
        val intent = Intent(Intent.ACTION_VIEW, Uri.parse(uri), instrumentation.targetContext, MainActivity::class.java)

        compose.withRealServerMainActivity(intent) {
            val menu = hasContentDescription("빠른 메뉴 열기")
            val onboardingSteps = listOf("코드가 같습니다", "호스트 확인하고 연결", "이 권한으로 연결", "생체 인증 없이 완료", "완료", "대화로 가기")
            compose.waitUntil(45_000L) {
                if (exists(menu)) return@waitUntil true
                onboardingSteps.firstOrNull { exists(hasText(it)) }?.let { label ->
                    compose.onAllNodes(hasText(label)).onFirst().performClick()
                    compose.waitForIdle()
                }
                false
            }
            compose.onNode(menu).performClick()
            compose.waitUntil(10_000L) { exists(hasText("설정")) }
            compose.onNode(hasText("설정")).performClick()
            compose.waitUntil(10_000L) { exists(hasScrollToIndexAction()) }
            val list = hasScrollToIndexAction()
            compose.onNode(list).performScrollToNode(hasText("작업 흐름"))
            compose.onNode(hasText("작업 흐름")).performClick()
            compose.waitUntil(10_000L) { exists(hasText("실행 기록")) }
            compose.onNodeWithText("실행 기록").performClick()
            compose.waitUntil(20_000L) {
                !exists(hasText("불러오는 중"))
            }
            compose.onNode(hasText("서버 응답을 확인할 수 없습니다", substring = true)).assertDoesNotExist()
            compose.onNodeWithText("목록 조회 실패").assertDoesNotExist()
            compose.onNodeWithText("아직 실행 기록이 없습니다").assertDoesNotExist()
            compose.onNode(hasText(expectedLabel, substring = true)).assertExists()
        }
    }

    private fun exists(matcher: SemanticsMatcher): Boolean =
        compose.onAllNodes(matcher).fetchSemanticsNodes().isNotEmpty()
}
