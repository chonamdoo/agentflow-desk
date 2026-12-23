package com.agentflow.mobile.e2e

import android.content.Intent
import android.net.Uri
import android.util.Log
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.hasAnyAncestor
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.hasScrollToIndexAction
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.isEnabled
import androidx.compose.ui.test.junit4.createEmptyComposeRule
import androidx.compose.ui.test.onFirst
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performScrollToNode
import androidx.test.platform.app.InstrumentationRegistry
import androidx.test.runner.lifecycle.ActivityLifecycleCallback
import androidx.test.runner.lifecycle.ActivityLifecycleMonitorRegistry
import androidx.test.runner.lifecycle.Stage
import com.agentflow.mobile.MainActivity
import org.junit.Rule
import org.junit.Test

class UpdateSettingsRealServerE2eTest {
    @get:Rule
    val compose = createEmptyComposeRule()

    @Test
    fun pairedServerVersionAndInstallBlockSurviveRefresh() {
        val args = InstrumentationRegistry.getArguments()
        val uri = requireNotNull(args.getString("afdesk_pair_uri")?.takeIf { it.isNotBlank() })
        val version = requireNotNull(args.getString("afdesk_server_version")?.takeIf { it.isNotBlank() })
        val instrumentation = InstrumentationRegistry.getInstrumentation()
        val intent = Intent(Intent.ACTION_VIEW, Uri.parse(uri), instrumentation.targetContext, MainActivity::class.java)
            .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_CLEAR_TASK)
        val monitor = ActivityLifecycleMonitorRegistry.getInstance()
        val activities = mutableSetOf<MainActivity>()
        val observer = ActivityLifecycleCallback { activity, stage ->
            if (activity is MainActivity) {
                activities.add(activity)
                Log.i(
                    "UpdateSettingsJourney",
                    "activity=${System.identityHashCode(activity)} stage=$stage finishing=${activity.isFinishing} destroyed=${activity.isDestroyed}",
                )
            }
        }
        val teardown = AutoCloseable {
            try {
                compose.waitUntil("MainActivity DESTROYED", 15_000L) {
                    compose.runOnUiThread {
                        activities.forEach { if (!it.isFinishing && !it.isDestroyed) it.finish() }
                        activities.all { it.isDestroyed && monitor.getLifecycleStageOf(it) == Stage.DESTROYED }
                    }
                }
            } finally {
                monitor.removeLifecycleCallback(observer)
            }
        }
        monitor.addLifecycleCallback(observer)
        teardown.use {
            val launched = instrumentation.startActivitySync(intent) as MainActivity
            compose.waitUntil("MainActivity RESUMED", 15_000L) {
                compose.runOnUiThread {
                    launched in activities && monitor.getLifecycleStageOf(launched) == Stage.RESUMED &&
                        !launched.isFinishing && !launched.isDestroyed
                }
            }
            val menu = hasContentDescription("빠른 메뉴 열기")
            val steps = listOf("코드가 같습니다", "호스트 확인하고 연결", "이 권한으로 연결", "생체 인증 없이 완료", "완료", "대화로 가기")
            compose.waitUntil(45_000L) {
                if (exists(menu)) return@waitUntil true
                steps.firstOrNull { exists(hasText(it)) }?.let { label ->
                    compose.onAllNodes(hasText(label)).onFirst().performClick()
                    compose.waitForIdle()
                }
                false
            }
            compose.onNode(menu).performClick()
            compose.waitUntil(10_000L) { exists(hasText("설정")) }
            compose.onNode(hasText("설정")).performClick()
            compose.waitUntil(10_000L) { exists(hasText("일반")) }
            val list = hasScrollToIndexAction()
            val devices = hasText("기기 · 업데이트")
            compose.onNode(list).performScrollToNode(devices)
            compose.onNode(devices).performClick()
            val app = hasTestTag("update-android-app-card")
            compose.onNode(list).performScrollToNode(app)
            compose.onNode(hasAnyAncestor(app) and hasText("스토어 관리")).performScrollTo().assertIsDisplayed()
            verifyServer(version)
            compose.onNodeWithTag("update-refresh-check-btn").performScrollTo().assertIsEnabled().performClick()
            verifyServer(version)
        }
    }

    private fun exists(matcher: SemanticsMatcher) = compose.onAllNodes(matcher).fetchSemanticsNodes().isNotEmpty()

    private fun verifyServer(version: String) {
        val server = hasAnyAncestor(hasTestTag("update-server-card"))
        compose.waitUntil(20_000L) {
            exists(server and hasText("설치 출처")) && exists(hasTestTag("update-refresh-check-btn") and isEnabled())
        }
        compose.onNodeWithTag("update-server-load-error").assertDoesNotExist()
        compose.onNode(server and hasText(version)).performScrollTo().assertIsDisplayed()
        compose.onNodeWithTag("update-server-remote-blocked").performScrollTo().assertIsDisplayed()
    }
}
