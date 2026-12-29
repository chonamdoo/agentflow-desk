package com.agentflow.mobile.e2e

import android.content.Context
import android.content.Intent
import android.net.Uri
import android.util.Log
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.hasScrollAction
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.createEmptyComposeRule
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onFirst
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performScrollToNode
import androidx.compose.ui.test.performTouchInput
import androidx.test.core.app.ApplicationProvider
import androidx.test.platform.app.InstrumentationRegistry
import androidx.test.runner.lifecycle.ActivityLifecycleCallback
import androidx.test.runner.lifecycle.ActivityLifecycleMonitorRegistry
import androidx.test.runner.lifecycle.Stage
import com.agentflow.mobile.MainActivity
import org.junit.Rule
import org.junit.Test

class NotificationDeepLinkRealServerE2eTest {
    @get:Rule
    val composeRule = createEmptyComposeRule()

    @Test
    fun notificationDeepLinkEnforcesGateDismissalHostMismatchAndValidBotRoutingAgainstRealServer() {
        val args = InstrumentationRegistry.getArguments()
        val pairUri = args.getString("afdesk_pair_uri")?.trim().orEmpty()
        val approvalUri = args.getString("afdesk_approval_uri")?.trim().orEmpty()
        val mismatchUri = args.getString("afdesk_mismatch_uri")?.trim().orEmpty()
        val botUri = args.getString("afdesk_bot_uri")?.trim().orEmpty()
        val botName = args.getString("afdesk_bot_name")?.trim().orEmpty().ifEmpty { "C41 Real Bot" }

        require(pairUri.isNotEmpty() && approvalUri.isNotEmpty() && mismatchUri.isNotEmpty() && botUri.isNotEmpty()) {
            "Missing real-server instrumentation args (afdesk_pair_uri, afdesk_approval_uri, afdesk_mismatch_uri, afdesk_bot_uri)"
        }

        val instrumentation = InstrumentationRegistry.getInstrumentation()
        val context = ApplicationProvider.getApplicationContext<Context>()
        val launchIntent = Intent(Intent.ACTION_VIEW, Uri.parse(pairUri), context, MainActivity::class.java)
            .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_CLEAR_TASK)
        val monitor = ActivityLifecycleMonitorRegistry.getInstance()
        val activities = mutableSetOf<MainActivity>()
        val observer = ActivityLifecycleCallback { tracked, stage ->
            if (tracked is MainActivity) {
                activities.add(tracked)
                Log.i(
                    "NotificationDeepLinkJourney",
                    "activity=${System.identityHashCode(tracked)} stage=$stage finishing=${tracked.isFinishing} destroyed=${tracked.isDestroyed}",
                )
            }
        }
        val teardown = AutoCloseable {
            try {
                composeRule.waitUntil("MainActivity DESTROYED", 15_000L) {
                    composeRule.runOnUiThread {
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
            val activity = instrumentation.startActivitySync(launchIntent) as MainActivity
            composeRule.waitUntil("MainActivity RESUMED", 15_000L) {
                composeRule.runOnUiThread {
                    activity in activities && monitor.getLifecycleStageOf(activity) == Stage.RESUMED &&
                        !activity.isFinishing && !activity.isDestroyed
                }
            }
            val pairingLabels = listOf(
                "코드가 같습니다",
                "호스트 확인하고 연결",
                "이 권한으로 연결",
                "생체 인증 없이 완료",
                "완료",
                "대화로",
            )
            val deadlineMs = System.currentTimeMillis() + 45_000L
            while (System.currentTimeMillis() < deadlineMs) {
                if (hasAnyText("홈") && !hasAnyText("코드가 같습니다") && !hasAnyText("대화로")) {
                    break
                }
                var clicked = false
                for (label in pairingLabels) {
                    if (hasAnyText(label)) {
                        runCatching { composeRule.onAllNodesWithText(label).onFirst().performScrollTo() }
                        composeRule.onAllNodesWithText(label).onFirst().performClick()
                        composeRule.waitForIdle()
                        clicked = true
                        break
                    }
                }
                if (!clicked && hasAnyText("권한 등록")) {
                    val scrollables = composeRule.onAllNodes(hasScrollAction()).fetchSemanticsNodes()
                    if (scrollables.isNotEmpty()) {
                        runCatching {
                            composeRule.onAllNodes(hasScrollAction()).onFirst().performScrollToNode(hasText("완료"))
                            composeRule.waitForIdle()
                        }
                    }
                }
                if (!clicked) {
                    Thread.sleep(300L)
                }
            }
            composeRule.waitUntil(timeoutMillis = 20_000L) {
                composeRule.onAllNodes(hasContentDescription("대화")).fetchSemanticsNodes().isNotEmpty()
            }

            dispatchDeepLink(activity, context, approvalUri)
            waitForTag("notif-deeplink-lock-overlay", timeoutMs = 15_000L)
            composeRule.onNodeWithTag("notif-deeplink-dismiss-btn").performTouchInput {
                down(center)
                moveBy(Offset(1f, 0f))
                up()
            }
            composeRule.waitUntil(timeoutMillis = 10_000L) {
                composeRule.onAllNodesWithTag("notif-deeplink-lock-overlay").fetchSemanticsNodes().isEmpty()
            }

            dispatchDeepLink(activity, context, mismatchUri)
            waitForText("다른 호스트·기기의 알림입니다", timeoutMs = 15_000L)
            composeRule.onAllNodesWithTag("notif-deeplink-retry-auth-btn").assertCountEquals(0)
            composeRule.onNodeWithTag("notif-deeplink-dismiss-btn").performTouchInput {
                down(center)
                moveBy(Offset(1f, 0f))
                up()
            }
            composeRule.waitUntil(timeoutMillis = 10_000L) {
                composeRule.onAllNodesWithTag("notif-deeplink-lock-overlay").fetchSemanticsNodes().isEmpty()
            }

            dispatchDeepLink(activity, context, botUri)
            waitForText(botName, timeoutMs = 20_000L)
            composeRule.onAllNodesWithTag("notif-deeplink-lock-overlay").assertCountEquals(0)
            composeRule.onNodeWithText(botName).assertIsDisplayed()
        }
    }

    private fun dispatchDeepLink(
        activity: MainActivity,
        context: Context,
        rawUri: String,
    ) {
        val intent = Intent(Intent.ACTION_VIEW, Uri.parse(rawUri), context, MainActivity::class.java)
            .addFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP)
        InstrumentationRegistry.getInstrumentation().runOnMainSync {
            InstrumentationRegistry.getInstrumentation().callActivityOnNewIntent(activity, intent)
        }
        composeRule.waitForIdle()
    }

    private fun hasAnyText(text: String): Boolean =
        composeRule.onAllNodesWithText(text).fetchSemanticsNodes().isNotEmpty()

    private fun waitForText(text: String, timeoutMs: Long) {
        composeRule.waitUntil(timeoutMillis = timeoutMs) { hasAnyText(text) }
    }

    private fun waitForTag(tag: String, timeoutMs: Long) {
        composeRule.waitUntil(timeoutMillis = timeoutMs) {
            composeRule.onAllNodesWithTag(tag).fetchSemanticsNodes().isNotEmpty()
        }
    }
}
