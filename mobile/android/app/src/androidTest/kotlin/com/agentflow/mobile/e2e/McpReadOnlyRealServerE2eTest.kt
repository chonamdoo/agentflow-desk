package com.agentflow.mobile.e2e

import android.app.UiAutomation
import android.content.Intent
import android.graphics.Bitmap
import android.graphics.Rect
import android.net.Uri
import android.os.Build
import android.os.SystemClock
import android.util.Log
import android.util.Xml
import android.view.accessibility.AccessibilityNodeInfo
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.SemanticsNodeInteraction
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertHasClickAction
import androidx.compose.ui.test.assertHeightIsAtLeast
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.assertIsSelected
import androidx.compose.ui.test.assertWidthIsAtLeast
import androidx.compose.ui.test.click
import androidx.compose.ui.test.hasAnyAncestor
import androidx.compose.ui.test.hasAnyDescendant
import androidx.compose.ui.test.hasClickAction
import androidx.compose.ui.test.hasScrollAction
import androidx.compose.ui.test.hasScrollToNodeAction
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.isDisplayed
import androidx.compose.ui.test.junit4.createEmptyComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performScrollToNode
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.test.swipeDown
import androidx.compose.ui.test.swipeUp
import androidx.compose.ui.unit.dp
import androidx.test.platform.app.InstrumentationRegistry
import androidx.test.runner.lifecycle.ActivityLifecycleCallback
import androidx.test.runner.lifecycle.ActivityLifecycleMonitorRegistry
import androidx.test.runner.lifecycle.Stage
import com.agentflow.mobile.MainActivity
import java.io.File
import java.io.StringWriter
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test

class McpReadOnlyRealServerE2eTest {
    @get:Rule
    val composeRule = createEmptyComposeRule()

    private val instrumentation = InstrumentationRegistry.getInstrumentation()
    private val screenList get() = composeRule.onNode(
        hasScrollToNodeAction() and SemanticsMatcher.keyIsDefined(SemanticsProperties.VerticalScrollAxisRange),
    )
    private var deadlineMs = 0L

    @Test
    fun botThreadMcpSectionIsReadOnlyAgainstRealServer() {
        val args = InstrumentationRegistry.getArguments()
        val pairUri = args.getString("afdesk_pair_uri")?.trim().orEmpty()
        require(pairUri.isNotEmpty()) {
            "Missing instrumentation argument 'afdesk_pair_uri'; run via cargo run --locked --manifest-path server-rs/Cargo.toml -p af-desk-tools -- mobile-real-server-ui-e2e --platform android"
        }

        val intent = Intent(Intent.ACTION_VIEW, Uri.parse(pairUri), instrumentation.targetContext, MainActivity::class.java)
            .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_CLEAR_TASK)
        val monitor = ActivityLifecycleMonitorRegistry.getInstance()
        val activities = mutableSetOf<MainActivity>()
        val observer = ActivityLifecycleCallback { activity, stage ->
            if (activity is MainActivity) {
                activities.add(activity)
                Log.i(
                    "McpJourney",
                    "activity=${System.identityHashCode(activity)} stage=$stage finishing=${activity.isFinishing} destroyed=${activity.isDestroyed}",
                )
            }
        }
        deadlineMs = SystemClock.elapsedRealtime() + 20_000L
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
            val launched = instrumentation.startActivitySync(intent) as MainActivity
            composeRule.waitUntil("MainActivity RESUMED", remainingMs()) {
                composeRule.runOnUiThread {
                    launched in activities && monitor.getLifecycleStageOf(launched) == Stage.RESUMED &&
                        !launched.isFinishing && !launched.isDestroyed
                }
            }
            completePairing()
            openBotThread()
            assertReadOnlyMcp()
            verifyJumpToBottom()
        }
        assertTrue("MCP journey including teardown exceeded 20s", SystemClock.elapsedRealtime() <= deadlineMs)
    }

    private fun remainingMs() = (deadlineMs - SystemClock.elapsedRealtime()).coerceAtLeast(1L)

    private fun waitForText(text: String): SemanticsNodeInteraction {
        val target = composeRule.onNodeWithText(text)
        composeRule.waitUntil("Visible: $text", remainingMs()) { target.isDisplayed() }
        return target
    }

    private fun pairingStep(title: String, step: Int) {
        waitForText(title)
        composeRule.onNodeWithText("$step / 4", substring = true).assertIsDisplayed()
    }

    private fun scrollToButton(label: String): SemanticsNodeInteraction {
        screenList.performScrollToNode(hasText(label))
        return composeRule.onNodeWithText(label).performScrollTo()
            .assertIsDisplayed().assertIsEnabled().assertHasClickAction().assertHeightIsAtLeast(48.dp)
    }

    private fun completePairing() {
        pairingStep("호스트 확인", 1)
        composeRule.onNode(hasText("코드가 같습니다") or hasText("주소가 같습니다"))
            .assertIsDisplayed().assertIsEnabled().performClick()

        pairingStep("QR 읽기", 2)
        scrollToButton("호스트 확인하고 연결").performClick()

        pairingStep("이 기기의 권한", 3)
        composeRule.onNodeWithText("표준 접근 · 조회·승인").assertIsDisplayed()
        scrollToButton("이 권한으로 연결").performClick()

        val failure = composeRule.onNodeWithText("연결하지 못했습니다")
        val registration = composeRule.onNodeWithText("권한 등록")
        composeRule.waitUntil("Permission registration", remainingMs()) {
            check(!failure.isDisplayed()) { "Pairing failed against the real server" }
            registration.isDisplayed()
        }
        composeRule.onNodeWithText("4 / 4").assertIsDisplayed()
        waitForText("지문 인증 등록")
        capture("01-step4-before-scroll", "권한 등록", "4 / 4")
        val done = scrollToButton("완료")
        composeRule.onNodeWithText("표준 접근 · 조회·승인").assertIsDisplayed()
        capture("02-step4-after-scroll-done-visible", "완료", "표준 접근 · 조회·승인")
        done.performTouchInput { click() }

        waitForText("연결됨")
        val home = scrollToButton("홈으로")
        capture("03-pairing-done-home-visible", "홈으로")
        home.performTouchInput { click() }
    }

    private fun openBotThread() {
        waitForText("홈").assertIsSelected()
        val tab = SemanticsMatcher.expectValue(SemanticsProperties.Role, Role.Tab)
        val bots = composeRule.onNode(tab and hasText("봇"))
        bots.assertIsDisplayed().assertIsEnabled().performClick()
        val bot = waitForText("MCP Verify Bot").performScrollTo().assertIsDisplayed().assertHasClickAction()
        bots.assertIsSelected()
        capture("04-bot-tab-list", "MCP Verify Bot")
        bot.performClick()
        waitForText("전송 전 MCP 상태")
    }

    private fun assertReadOnlyMcp() {
        val notice = "MCP 연결은 데스크톱에서 바꿀 수 있습니다."
        screenList.performScrollToNode(hasText("연결된 MCP 도구"))
        screenList.performScrollToNode(hasText(notice))
        composeRule.onNodeWithText("연결된 MCP 도구").assertIsDisplayed()
        composeRule.onNodeWithText(notice).assertIsDisplayed()

        val switch = SemanticsMatcher.expectValue(SemanticsProperties.Role, Role.Switch)
        val toggle = SemanticsMatcher.keyIsDefined(SemanticsProperties.ToggleableState) and hasAnyAncestor(hasScrollAction())
        composeRule.onAllNodes(switch).assertCountEquals(0)
        composeRule.onAllNodes(toggle).assertCountEquals(0)
        composeRule.onAllNodes(switch or toggle, useUnmergedTree = true).assertCountEquals(0)

        assertMcpRow("mcp-attached", "Attached MCP", "stdio · 미점검", "연결됨", "연결 안 됨")
        assertMcpRow("mcp-unattached", "Unattached MCP", "stdio · 비활성", "연결 안 됨", "연결됨")
        capture(
            "05-mcp-readonly-section", "연결된 MCP 도구", "Attached MCP", "Unattached MCP",
            "stdio · 미점검", "stdio · 비활성", "연결됨", "연결 안 됨", notice,
        )
    }

    private fun assertMcpRow(id: String, title: String, detail: String, status: String, opposite: String) {
        val row = hasTestTag("mcp-row-$id")
        val child = hasAnyAncestor(row)
        fun bounds(text: String) = composeRule.onNode(hasText(text) and child, useUnmergedTree = true)
            .assertIsDisplayed().fetchSemanticsNode().boundsInWindow

        val badge = bounds(status)
        val name = bounds(title)
        val description = bounds(detail)
        assertTrue("$id: name=$name detail=$description badge=$badge", maxOf(name.right, description.right) <= badge.left)
        composeRule.onAllNodes(hasText(opposite) and child, useUnmergedTree = true).assertCountEquals(0)
        composeRule.onAllNodes(hasClickAction() and (row or child), useUnmergedTree = true).assertCountEquals(0)
    }

    private fun verifyJumpToBottom() {
        val detail = "stdio · 인증 없음"
        val list = screenList
        val jump = composeRule.onNodeWithContentDescription("맨 아래로 이동")
        val integration = hasTestTag("bot-integration-row") and hasAnyDescendant(hasText(detail))
        val status = composeRule.onNode(hasText("연결됨") and hasAnyAncestor(integration), useUnmergedTree = true)
        fun atBottom(): Boolean {
            val scroll = list.fetchSemanticsNode().config[SemanticsProperties.VerticalScrollAxisRange]
            return scroll.value() == scroll.maxValue()
        }
        list.performScrollToNode(hasText("문제 해결 정보"))
        waitForText("연결된 통합 및 MCP")
        list.performTouchInput { swipeUp() }
        composeRule.waitUntil("Thread scrolled to bottom by hand", remainingMs()) { atBottom() }
        jump.assertDoesNotExist()
        val bottomBadge = status.assertIsDisplayed().fetchSemanticsNode().boundsInWindow

        list.performTouchInput {
            swipeDown(startY = centerY, endY = centerY + 44.dp.toPx(), durationMillis = 600L)
        }
        assertTrue("Thread must still scroll forward before jumping", !atBottom())
        composeRule.onNodeWithText(detail).assertIsDisplayed()
        val badgeNode = status.assertIsDisplayed().fetchSemanticsNode()
        val badge = badgeNode.boundsInWindow
        val button = jump.assertIsDisplayed().assertIsEnabled().assertHasClickAction()
            .assertWidthIsAtLeast(48.dp).assertHeightIsAtLeast(48.dp).fetchSemanticsNode().boundsInWindow
        val listNode = list.fetchSemanticsNode()
        val viewport = listNode.boundsInWindow
        assertTrue("Scroll viewport is clipped: $viewport vs ${listNode.size}", viewport.height >= listNode.size.height - 1)
        val tray = composeRule.onNodeWithText("전송 전 MCP 상태").fetchSemanticsNode().boundsInWindow
        val geometry = "list=$viewport badge=$badge button=$button tray=$tray bottomBadge=$bottomBadge"
        Log.i("McpJourney", geometry)
        capture("06-integration-badge-and-jump", detail, "연결됨", "맨 아래로 이동")
        assertTrue(geometry, badge.top > bottomBadge.top && badge.height >= badgeNode.size.height - 1)
        assertTrue(geometry, badge.bottom <= viewport.bottom && viewport.bottom <= button.top && button.bottom <= tray.top)
        val diagnostics = composeRule.onNodeWithText("문제 해결 정보")
        if (diagnostics.isDisplayed()) {
            assertTrue(geometry, diagnostics.fetchSemanticsNode().boundsInWindow.bottom <= viewport.bottom)
        }

        jump.performTouchInput { click() }
        composeRule.waitUntil("Thread scrolled to bottom by button", remainingMs()) { atBottom() }
        jump.assertDoesNotExist()
        composeRule.onNodeWithText("문제 해결 정보").assertIsDisplayed()
        capture("07-thread-bottom", "문제 해결 정보")
        assertTrue("Thread moved off the bottom", atBottom())
        assertTrue("Bottom position changed", status.fetchSemanticsNode().boundsInWindow == bottomBadge)
    }

    private fun capture(name: String, vararg labels: String) {
        composeRule.waitForIdle()
        val automation = instrumentation.uiAutomation
        automation.waitForIdle(100L, remainingMs())
        val missing = labels.toMutableSet()
        val xml = hierarchy(automation, missing)
        check(missing.isEmpty()) { "$name: accessibility tree missing $missing" }
        val image = checkNotNull(automation.takeScreenshot()) { "$name: no screenshot" }
        try {
            check(xml == hierarchy(automation)) { "$name: accessibility tree changed during screenshot" }
            val dir = File(instrumentation.targetContext.cacheDir, "mcp-journey")
            check(dir.isDirectory || dir.mkdirs())
            File(dir, "$name.png").outputStream().use { check(image.compress(Bitmap.CompressFormat.PNG, 100, it)) }
            File(dir, "$name.xml").writeText(xml)
        } finally {
            image.recycle()
        }
    }

    private fun hierarchy(automation: UiAutomation, missing: MutableSet<String>? = null): String {
        if (Build.VERSION.SDK_INT >= 34) automation.clearCache()
        val root = checkNotNull(automation.rootInActiveWindow)
        check(root.packageName == instrumentation.targetContext.packageName)
        val output = StringWriter()
        val xml = Xml.newSerializer()
        xml.setOutput(output)
        val bounds = Rect()
        fun writeNode(node: AccessibilityNodeInfo) {
            node.getBoundsInScreen(bounds)
            val text = node.text?.toString().orEmpty()
            val description = node.contentDescription?.toString().orEmpty()
            missing?.remove(text)
            missing?.remove(description)
            xml.startTag(null, "node")
                .attribute(null, "class", node.className.toString())
                .attribute(null, "text", text)
                .attribute(null, "content-desc", description)
                .attribute(null, "clickable", node.isClickable.toString())
                .attribute(null, "enabled", node.isEnabled.toString())
                .attribute(null, "checkable", node.isCheckable.toString())
                .attribute(null, "selected", node.isSelected.toString())
                .attribute(null, "scrollable", node.isScrollable.toString())
                .attribute(null, "bounds", bounds.toShortString())
            for (index in 0 until node.childCount) node.getChild(index)?.let(::writeNode)
            xml.endTag(null, "node")
        }
        xml.startTag(null, "hierarchy")
        writeNode(root)
        xml.endTag(null, "hierarchy")
        xml.endDocument()
        return output.toString()
    }
}
