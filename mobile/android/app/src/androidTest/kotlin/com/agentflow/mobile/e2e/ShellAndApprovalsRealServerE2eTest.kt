package com.agentflow.mobile.e2e

import android.content.Context
import android.content.Intent
import android.net.Uri
import android.util.Log
import android.view.accessibility.AccessibilityManager
import androidx.compose.ui.semantics.SemanticsNode
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.SemanticsNodeInteraction
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsFocused
import androidx.compose.ui.test.assertIsSelected
import androidx.compose.ui.test.assertTextEquals
import androidx.compose.ui.test.hasScrollAction
import androidx.compose.ui.test.hasSetTextAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.isSelectable
import androidx.compose.ui.test.junit4.createEmptyComposeRule
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onFirst
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.onRoot
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performScrollToNode
import androidx.compose.ui.test.performTextClearance
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.test.swipeUp
import androidx.test.core.app.ApplicationProvider
import androidx.test.espresso.Espresso
import androidx.test.platform.app.InstrumentationRegistry
import androidx.test.runner.lifecycle.ActivityLifecycleMonitorRegistry
import androidx.test.runner.lifecycle.Stage
import com.agentflow.mobile.MainActivity
import java.net.HttpURLConnection
import java.net.URL
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test

class ShellAndApprovalsRealServerE2eTest {

    @get:Rule
    val composeRule = createEmptyComposeRule()

    @Test
    fun verifiesFourTabShellDarkLightAndRealApprovalEmptyErrorRejectApproveFlows() {
        val args = InstrumentationRegistry.getArguments()
        val pairUri = args.getString("afdesk_pair_uri")?.trim().orEmpty()
        require(pairUri.isNotEmpty()) { "Missing instrumentation argument 'afdesk_pair_uri'" }
        val ctrlUrl = args.getString("afdesk_proxy_ctrl_url")?.trim().orEmpty()
        require(ctrlUrl.isNotEmpty()) { "Missing instrumentation argument 'afdesk_proxy_ctrl_url'" }

        val context = ApplicationProvider.getApplicationContext<Context>()
        val launchIntent = Intent(Intent.ACTION_VIEW, Uri.parse(pairUri), context, MainActivity::class.java).apply {
            addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_CLEAR_TASK)
        }

        postControl(ctrlUrl, "/__test_ctrl/restore")
        postControl(ctrlUrl, "/__test_ctrl/theme?mode=dark")
        try {
            context.startActivity(launchIntent)
            logSafeScreen("after_launch")
            completeInitialPairing()
            logSafeScreen("after_pairing_home")

            assertTrue(
                "All 4 bottom tabs must appear after pairing",
                waitForNode("홈", 20_000L) &&
                    waitForNode("확인", 20_000L) &&
                    waitForNode("프로젝트", 20_000L) &&
                    waitForNode("봇", 20_000L),
            )
            assertTrue(
                "Home screen must show live connected status, canonical title, auth-expired lock/reason, 2 starter cards, and integrated composer controls",
                waitForCondition(25_000L) {
                    hasAnyNodeWithText("연결됨") &&
                        !hasAnyNodeWithText("재연결 필요") &&
                        !hasAnyNodeWithText("기기 다시 연결") &&
                        hasAnyNodeWithText("무엇을 맡길까요?") &&
                        hasAnyNodeWithText("이어서 확인할 일") &&
                        hasAnyNodeWithText("로그인 만료로 중단 · 이전 대화 열기") &&
                        hasAnyNodeWithText("주요 폴더와 처음 읽을 파일을 알려 줘") &&
                        hasAnyNodeWithText("최근 변경에서 주의할 부분을 짚어 줘") &&
                        hasAnyNodeWithText("로그인 화면에서 세션이 풀리는 원인을 확인해 줘.") &&
                        composeRule.onAllNodesWithTag("home-device-button").fetchSemanticsNodes().isNotEmpty() &&
                        composeRule.onAllNodesWithTag("home-project-target-picker").fetchSemanticsNodes().isNotEmpty() &&
                        composeRule.onAllNodesWithTag("home-composer-permission-mode").fetchSemanticsNodes().isNotEmpty()
                },
            )
            composeRule.onNode(hasText("홈").and(isSelectable())).assertIsSelected()
            assertTrue("Default Home composer must show 서버 정책 before selecting read-only project", waitForNode("서버 정책", 10_000L))

            composeRule.onNodeWithTag("home-project-target-picker").assertIsDisplayed().performClick()
            composeRule.waitForIdle()
            assertTrue("Project target sheet must show real project agentflow-desk", waitForNode("agentflow-desk", 10_000L))
            composeRule.onAllNodesWithText("agentflow-desk").onFirst().performClick()
            composeRule.waitForIdle()
            assertTrue(
                "Selecting read-only agentflow-desk must show 읽기 전용 and clear button inside composer",
                waitForCondition(10_000L) {
                    hasAnyNodeWithText("읽기 전용") &&
                        composeRule.onAllNodesWithTag("home-project-target-clear").fetchSemanticsNodes().isNotEmpty()
                },
            )
            Thread.sleep(600L)
            postControl(ctrlUrl, "/__test_ctrl/capture?name=360-dark-home")

            composeRule.onNodeWithTag("home-project-target-clear").assertIsDisplayed().performClick()
            composeRule.waitForIdle()
            assertTrue("Clearing project target must return to 홈 전체 and 서버 정책", waitForCondition(10_000L) { hasAnyNodeWithText("홈 전체") && hasAnyNodeWithText("서버 정책") })

            composeRule.onNodeWithTag("home-composer-permission-mode").assertIsDisplayed().performClick()
            composeRule.waitForIdle()
            assertTrue("Permission sheet must render real scope and policy", waitForNode("파일 변경 권한", 10_000L))
            Espresso.pressBack()
            composeRule.waitForIdle()
            assertTrue(
                "Permission sheet must dismiss cleanly back to Home",
                waitForCondition(10_000L) { !hasAnyNodeWithText("파일 변경 권한") },
            )

            val starter1 = "주요 폴더와 처음 읽을 파일을 알려 줘"
            val starter2 = "최근 변경에서 주의할 부분을 짚어 줘"
            postControl(ctrlUrl, "/__test_ctrl/mark_before_starter")
            composeRule.onAllNodesWithText(starter1).onFirst().performClick()
            composeRule.waitForIdle()
            assertTrue(
                "Tapping starter card 1 must populate focused draft and hide starter card 2",
                waitForCondition(10_000L) {
                    runCatching {
                        composeRule.onAllNodes(hasSetTextAction()).onFirst().assertTextEquals(starter1).assertIsFocused()
                        composeRule.onAllNodesWithText(starter2).fetchSemanticsNodes().isEmpty()
                    }.getOrDefault(false)
                },
            )
            postControl(ctrlUrl, "/__test_ctrl/verify_zero_autosend")
            composeRule.onAllNodes(hasSetTextAction()).onFirst().performTextClearance()
            Espresso.closeSoftKeyboard()
            composeRule.waitForIdle()
            assertTrue("Starter cards must reappear after clearing draft", waitForNode(starter2, 10_000L))

            postControl(ctrlUrl, "/__test_ctrl/mark_before_starter")
            composeRule.onAllNodesWithText(starter2).onFirst().performClick()
            composeRule.waitForIdle()
            assertTrue(
                "Tapping starter card 2 must populate focused draft and hide starter card 1",
                waitForCondition(10_000L) {
                    runCatching {
                        composeRule.onAllNodes(hasSetTextAction()).onFirst().assertTextEquals(starter2).assertIsFocused()
                        composeRule.onAllNodesWithText(starter1).fetchSemanticsNodes().isEmpty()
                    }.getOrDefault(false)
                },
            )
            postControl(ctrlUrl, "/__test_ctrl/verify_zero_autosend")
            composeRule.onAllNodes(hasSetTextAction()).onFirst().performTextClearance()
            Espresso.closeSoftKeyboard()
            composeRule.waitForIdle()
            assertTrue("Starter cards must reappear after clearing draft 2", waitForNode(starter1, 10_000L))

            composeRule.onAllNodesWithText("로그인 화면에서 세션이 풀리는 원인을 확인해 줘.").onFirst().performClick()
            composeRule.waitForIdle()
            assertTrue(
                "Tapping prior auth-expired session must open ProjectSessionScreen showing genuine auth error",
                waitForCondition(15_000L) {
                    hasAnyNodeWithText("로그인 화면에서 세션이 풀리는 원인을 확인해 줘.") &&
                        !hasAnyNodeWithText("무엇을 맡길까요?")
                },
            )
            Espresso.pressBack()
            composeRule.waitForIdle()
            assertTrue("Must return to Home after prior session re-entry", waitForNode("홈", 15_000L))

            clickTab("확인")
            assertTrue(
                "Authoritative empty approvals must render '확인 0' and '확인할 항목이 없습니다'",
                waitForCondition(20_000L) {
                    hasAnyNodeWithText("확인 0") && hasAnyNodeWithText("확인할 항목이 없습니다")
                },
            )
            composeRule.onAllNodesWithText("정지").assertCountEquals(0)
            assertTrue(
                "Unified top bar must exist on 확인 tab",
                composeRule.onAllNodesWithTag("agentflow-top-bar").fetchSemanticsNodes().isNotEmpty(),
            )
            Thread.sleep(500L)
            postControl(ctrlUrl, "/__test_ctrl/capture?name=360-dark-confirm-empty")

            clickTab("프로젝트")
            assertTrue("프로젝트 tab must load top bar", waitForCondition(15_000L) { hasAnyNodeWithText("프로젝트") })
            Thread.sleep(500L)
            postControl(ctrlUrl, "/__test_ctrl/capture?name=360-dark-projects")

            clickTab("봇")
            assertTrue(
                "봇 tab must prioritize 개인 봇 (3 bots) and 그룹 대화 (2 rooms)",
                waitForCondition(15_000L) {
                    hasAnyNodeWithText("개인 봇") &&
                        hasAnyNodeWithText("딥 드릴") &&
                        hasAnyNodeWithText("PR 리뷰") &&
                        hasAnyNodeWithText("UI 디자인") &&
                        hasAnyNodeWithText("그룹 대화")
                },
            )
            Thread.sleep(500L)
            postControl(ctrlUrl, "/__test_ctrl/capture?name=360-dark-bots")

            postControl(ctrlUrl, "/__test_ctrl/error500")
            clickTab("확인")
            assertTrue(
                "HTTP 500 on /api/bots/approvals must render error card and NEVER collapse to empty",
                waitForCondition(25_000L) {
                    hasAnyNodeWithText("승인 요청을 불러오지 못했습니다") && hasAnyNodeWithText("다시 시도")
                },
            )
            composeRule.onAllNodesWithText("확인 0").assertCountEquals(0)
            composeRule.onAllNodesWithText("확인할 항목이 없습니다").assertCountEquals(0)
            assertNoRawErrorLeaks()
            Thread.sleep(400L)
            postControl(ctrlUrl, "/__test_ctrl/capture?name=360-dark-confirm-error500")

            postControl(ctrlUrl, "/__test_ctrl/restore")
            scrollToAndClick("다시 시도")
            assertTrue(
                "Retry after 500 must recover to authoritative empty list",
                waitForCondition(25_000L) {
                    hasAnyNodeWithText("확인 0") && hasAnyNodeWithText("확인할 항목이 없습니다")
                },
            )

            postControl(ctrlUrl, "/__test_ctrl/cut")
            clickTab("홈")
            clickTab("확인")
            assertTrue(
                "Network outage must show localized error with retry and NEVER collapse to empty",
                waitForCondition(25_000L) {
                    hasAnyNodeWithText("최신 상태를 받지 못했습니다") &&
                        hasSubstringNode("호스트에 연결할 수 없습니다") &&
                        hasAnyNodeWithText("다시 시도")
                },
            )
            composeRule.onAllNodesWithText("확인 0").assertCountEquals(0)
            composeRule.onAllNodesWithText("확인할 항목이 없습니다").assertCountEquals(0)
            assertNoRawErrorLeaks()
            Thread.sleep(400L)
            postControl(ctrlUrl, "/__test_ctrl/capture?name=360-dark-confirm-offline")

            postControl(ctrlUrl, "/__test_ctrl/restore")
            scrollToAndClick("다시 시도")
            assertTrue(
                "Retry after outage must recover cleanly",
                waitForCondition(25_000L) {
                    hasAnyNodeWithText("확인 0") && hasAnyNodeWithText("확인할 항목이 없습니다")
                },
            )

            postControl(ctrlUrl, "/__test_ctrl/create_approvals")
            clickTab("홈")
            clickTab("확인")
            assertTrue(
                "Real pending approvals must appear with count 2",
                waitForCondition(25_000L) {
                    hasAnyNodeWithText("확인 2") && hasSubstringNode("docs.reject")
                },
            )
            Thread.sleep(500L)
            postControl(ctrlUrl, "/__test_ctrl/capture?name=360-dark-confirm-pending2")

            scrollToAndClickSubstring("docs.reject")
            assertTrue(
                "External-send approval detail must preserve 확인 요청, 외부 전송 verification summary, and reject button",
                waitForCondition(15_000L) {
                    hasAnyNodeWithText("확인 요청") && hasSubstringNode("외부 전송") && hasAnyNodeWithText("거절")
                },
            )
            Thread.sleep(400L)
            postControl(ctrlUrl, "/__test_ctrl/capture?name=360-dark-external-approval-detail")

            scrollToAndClick("거절")
            assertTrue(
                "Reject reason input and submit button must appear",
                waitForCondition(10_000L) { hasAnyNodeWithText("거절 보내기") },
            )
            composeRule.onAllNodes(hasSetTextAction()).onFirst().performTextInput("CI 검증 후 재시도 필요")
            composeRule.waitForIdle()
            scrollToAndClick("거절 보내기")
            val rejectToastSeen = waitForCondition(8_000L) { hasSubstringNode("접수했습니다") }
            Log.i("ShellApprovalsE2E", "reject_toast_seen=$rejectToastSeen labels=${safeVisibleLabels()}")
            assertTrue("Rejecting approval must show '접수했습니다' feedback snackbar", rejectToastSeen)
            assertTrue(
                "Rejected approval must leave pending state",
                waitForCondition(25_000L) {
                    hasAnyNodeWithText("이 확인 요청은 더 이상 대기 중이 아닙니다") || hasSubstringNode("거절")
                },
            )
            Espresso.pressBack()
            composeRule.waitForIdle()
            assertTrue(
                "After rejecting 1 of 2 approvals, count must drop to 확인 1 with local file.edit remaining",
                waitForCondition(25_000L) {
                    hasAnyNodeWithText("확인 1") && hasSubstringNode("file.edit")
                },
            )
            clickTab("홈")
            assertTrue(
                "Switching to Home tab must leave zero stale '접수했습니다' snackbar",
                waitForCondition(8_000L) { !hasSubstringNode("접수했습니다") },
            )
            clickTab("확인")
            assertTrue(
                "Returning to Confirm tab must still show file.edit",
                waitForCondition(15_000L) { hasAnyNodeWithText("확인 1") && hasSubstringNode("file.edit") },
            )

            scrollToAndClickSubstring("file.edit")
            val darkFileEditReady = waitForCondition(15_000L) {
                hasAnyNodeWithText("파일 변경 승인 대기") &&
                    hasSubstringNode("README.md") &&
                    hasAnyNodeWithText("승인")
            }
            val darkHasTitle = hasAnyNodeWithText("파일 변경 승인 대기")
            val darkHasTarget = hasSubstringNode("README.md")
            val darkHasExplanation = hasSubstringNode("README.md 한 파일을 수정합니다")
            val darkHasApprove = hasAnyNodeWithText("승인")
            val darkLabels = safeVisibleLabels()
            Log.i(
                "ShellApprovalsE2E",
                "stage=dark_file_edit_detail ready=$darkFileEditReady hasTitle=$darkHasTitle hasTargetReadme=$darkHasTarget hasExplanation=$darkHasExplanation hasApproveBtn=$darkHasApprove labels=$darkLabels",
            )
            if (!darkFileEditReady) {
                runCatching { postControl(ctrlUrl, "/__test_ctrl/capture?name=fail-dark-file-edit-detail") }
            }
            assertTrue(
                "Dark local file-change approval detail missing predicates: hasTitle=$darkHasTitle hasTargetReadme=$darkHasTarget hasExplanation=$darkHasExplanation hasApproveBtn=$darkHasApprove labels=$darkLabels",
                darkFileEditReady,
            )
            Thread.sleep(500L)
            postControl(ctrlUrl, "/__test_ctrl/capture?name=360-dark-approval-detail")
            Espresso.pressBack()
            composeRule.waitForIdle()

            postControl(ctrlUrl, "/__test_ctrl/theme?mode=light")
            assertTrue("Bottom tabs must remain ready after light theme switch", waitForNode("홈", 20_000L))
            Thread.sleep(600L)
            composeRule.waitForIdle()
            clickTab("확인")
            assertTrue(
                "Light theme 확인 tab must still show remaining file.edit pending approval",
                waitForCondition(20_000L) {
                    hasAnyNodeWithText("확인 1") && hasSubstringNode("file.edit")
                },
            )

            scrollToAndClickSubstring("file.edit")
            val lightFileEditReady = waitForCondition(15_000L) {
                hasAnyNodeWithText("파일 변경 승인 대기") &&
                    hasSubstringNode("README.md") &&
                    hasAnyNodeWithText("승인")
            }
            val lightHasTitle = hasAnyNodeWithText("파일 변경 승인 대기")
            val lightHasTarget = hasSubstringNode("README.md")
            val lightHasExplanation = hasSubstringNode("README.md 한 파일을 수정합니다")
            val lightHasApprove = hasAnyNodeWithText("승인")
            val lightLabels = safeVisibleLabels()
            Log.i(
                "ShellApprovalsE2E",
                "stage=light_file_edit_detail ready=$lightFileEditReady hasTitle=$lightHasTitle hasTargetReadme=$lightHasTarget hasExplanation=$lightHasExplanation hasApproveBtn=$lightHasApprove labels=$lightLabels",
            )
            if (!lightFileEditReady) {
                runCatching { postControl(ctrlUrl, "/__test_ctrl/capture?name=fail-light-file-edit-detail") }
            }
            assertTrue(
                "Light local file-change approval detail missing predicates: hasTitle=$lightHasTitle hasTargetReadme=$lightHasTarget hasExplanation=$lightHasExplanation hasApproveBtn=$lightHasApprove labels=$lightLabels",
                lightFileEditReady,
            )
            Thread.sleep(500L)
            postControl(ctrlUrl, "/__test_ctrl/capture?name=360-light-approval-detail")

            scrollToAndClick("승인")
            val approveToastSeen = waitForCondition(8_000L) { hasSubstringNode("접수했습니다") }
            val shownComposeClockMs = composeRule.mainClock.currentTime
            val a11yManager = context.getSystemService(AccessibilityManager::class.java)
            val recommendedShortMs = a11yManager?.getRecommendedTimeoutMillis(
                4_000,
                AccessibilityManager.FLAG_CONTENT_ICONS or AccessibilityManager.FLAG_CONTENT_TEXT,
            ) ?: 4_000
            Log.i(
                "ShellApprovalsE2E",
                "approve_toast_seen=$approveToastSeen shownComposeClockMs=$shownComposeClockMs recommendedShortMs=$recommendedShortMs labels=${safeVisibleLabels()}",
            )
            assertTrue("Approving must display '접수했습니다' feedback snackbar", approveToastSeen)
            assertTrue(
                "Approved card must settle from authoritative snapshot",
                waitForCondition(25_000L) {
                    hasAnyNodeWithText("이 확인 요청은 더 이상 대기 중이 아닙니다")
                },
            )
            Espresso.pressBack()
            composeRule.waitForIdle()
            assertTrue(
                "After resolving both approvals, count must return to 확인 0 and empty state",
                waitForCondition(25_000L) {
                    hasAnyNodeWithText("확인 0") && hasAnyNodeWithText("확인할 항목이 없습니다")
                },
            )
            val confirmBeforeAdvanceClockMs = composeRule.mainClock.currentTime
            val presentBeforeAdvance = hasSubstringNode("접수했습니다")
            composeRule.mainClock.advanceTimeBy(recommendedShortMs.toLong() + 500L)
            composeRule.waitForIdle()
            val confirmAfterAdvanceClockMs = composeRule.mainClock.currentTime
            val presentAfterAdvance = hasSubstringNode("접수했습니다")
            Log.i(
                "ShellApprovalsE2E",
                "same_confirm_compose_clock shownMs=$shownComposeClockMs beforeAdvanceMs=$confirmBeforeAdvanceClockMs afterAdvanceMs=$confirmAfterAdvanceClockMs deltaMs=${confirmAfterAdvanceClockMs - confirmBeforeAdvanceClockMs} recommendedShortMs=$recommendedShortMs presentBefore=$presentBeforeAdvance presentAfter=$presentAfterAdvance labels=${safeVisibleLabels()}",
            )
            assertTrue(
                "Compose clock must advance by at least recommendedShortMs ($recommendedShortMs ms)",
                confirmAfterAdvanceClockMs - confirmBeforeAdvanceClockMs >= recommendedShortMs.toLong(),
            )
            assertFalse(
                "Approval snackbar must naturally auto-dismiss on the SAME Confirm tab via Compose clock without switching tabs (labels=${safeVisibleLabels()})",
                presentAfterAdvance,
            )
            composeRule.onAllNodesWithText("접수했습니다", substring = true).assertCountEquals(0)
            composeRule.onAllNodesWithText("정지").assertCountEquals(0)
            Thread.sleep(500L)
            postControl(ctrlUrl, "/__test_ctrl/capture?name=360-light-confirm-empty")

            clickTab("홈")
            assertTrue(
                "Light Home screen must show live connected status, auth-expired lock/reason, 2 starter cards, and zero transient snackbar",
                waitForCondition(25_000L) {
                    hasAnyNodeWithText("연결됨") &&
                        !hasAnyNodeWithText("재연결 필요") &&
                        !hasAnyNodeWithText("기기 다시 연결") &&
                        !hasSubstringNode("접수했습니다") &&
                        hasAnyNodeWithText("무엇을 맡길까요?") &&
                        hasAnyNodeWithText("이어서 확인할 일") &&
                        hasAnyNodeWithText("로그인 만료로 중단 · 이전 대화 열기") &&
                        hasAnyNodeWithText("주요 폴더와 처음 읽을 파일을 알려 줘") &&
                        hasAnyNodeWithText("최근 변경에서 주의할 부분을 짚어 줘")
                },
            )
            composeRule.onNodeWithTag("home-project-target-picker").assertIsDisplayed().performClick()
            composeRule.waitForIdle()
            assertTrue("Light project target sheet must show agentflow-desk", waitForNode("agentflow-desk", 10_000L))
            composeRule.onAllNodesWithText("agentflow-desk").onFirst().performClick()
            composeRule.waitForIdle()
            assertTrue("Light Home composer must show 읽기 전용 for agentflow-desk", waitForNode("읽기 전용", 10_000L))
            Thread.sleep(600L)
            postControl(ctrlUrl, "/__test_ctrl/capture?name=360-light-home")

            clickTab("프로젝트")
            assertTrue(
                "Light Projects tab must show 24 projects",
                waitForCondition(15_000L) { hasAnyNodeWithText("프로젝트") && hasSubstringNode("24") },
            )
            Thread.sleep(500L)
            postControl(ctrlUrl, "/__test_ctrl/capture?name=360-light-projects")

            clickTab("봇")
            Thread.sleep(500L)
            postControl(ctrlUrl, "/__test_ctrl/capture?name=360-light-bots")
        } finally {
            runCatching { postControl(ctrlUrl, "/__test_ctrl/restore") }
            runCatching {
                InstrumentationRegistry.getInstrumentation().runOnMainSync {
                    ActivityLifecycleMonitorRegistry.getInstance()
                        .getActivitiesInStage(Stage.RESUMED)
                        .forEach { it.finish() }
                }
            }
        }
    }

    private fun clickTab(label: String) {
        composeRule.onNode(hasText(label).and(isSelectable())).assertIsDisplayed().performClick()
        composeRule.waitForIdle()
    }

    private fun completeInitialPairing() {
        waitForText("호스트 확인", timeoutMs = 20_000L)
        logSafeScreen("step1_host_confirm")
        composeRule.onAllNodesWithText("1 / 4").onFirst().assertIsDisplayed()
        val step1Button = if (waitForAnyScrollableText(listOf("코드가 같습니다", "주소가 같습니다"), timeoutMs = 10_000L) == "코드가 같습니다") {
            "코드가 같습니다"
        } else {
            "주소가 같습니다"
        }
        scrollToAndClick(step1Button)

        waitForText("QR 읽기", timeoutMs = 15_000L)
        waitForScrollableText("호스트 확인하고 연결", timeoutMs = 15_000L)
        scrollToAndClick("호스트 확인하고 연결")

        waitForText("이 기기의 권한", timeoutMs = 15_000L)
        waitForScrollableText("이 권한으로 연결", timeoutMs = 15_000L)
        scrollToAndClick("이 권한으로 연결")

        composeRule.waitUntil(timeoutMillis = 25_000L) {
            hasAnyNodeWithText("권한 등록") || hasAnyNodeWithText("연결하지 못했습니다") || hasAnyNodeWithText("연결됨")
        }
        if (hasAnyNodeWithText("연결하지 못했습니다")) {
            throw AssertionError("Pairing failed against real server (labels=${safeVisibleLabels()})")
        }
        if (hasAnyNodeWithText("권한 등록")) {
            val doneBtn = waitForAnyScrollableText(listOf("완료", "생체 인증 없이 완료"), timeoutMs = 15_000L)
            scrollToAndClick(doneBtn)
        }

        waitForText("연결됨", timeoutMs = 15_000L)
        waitForScrollableText("홈으로", timeoutMs = 15_000L)
        scrollToAndClick("홈으로")
    }

    private fun postControl(baseUrl: String, path: String) {
        val conn = (URL("${baseUrl.trimEnd('/')}$path").openConnection() as HttpURLConnection).apply {
            requestMethod = "POST"
            connectTimeout = 10_000
            readTimeout = 30_000
            doOutput = true
        }
        try {
            conn.outputStream.use { it.write(ByteArray(0)) }
            val code = conn.responseCode
            require(code in 200..299) { "Control call '$path' failed with HTTP $code" }
        } finally {
            conn.disconnect()
        }
    }

    private fun hasAnyNodeWithText(text: String): Boolean =
        runCatching { composeRule.onAllNodesWithText(text).fetchSemanticsNodes().isNotEmpty() }.getOrDefault(false)

    private fun hasSubstringNode(text: String): Boolean =
        runCatching { composeRule.onAllNodesWithText(text, substring = true).fetchSemanticsNodes().isNotEmpty() }.getOrDefault(false)

    private fun isDisplayed(node: SemanticsNodeInteraction): Boolean =
        runCatching { node.assertIsDisplayed() }.isSuccess

    private fun waitForCondition(timeoutMs: Long, predicate: () -> Boolean): Boolean {
        val deadlineMs = System.currentTimeMillis() + timeoutMs
        while (System.currentTimeMillis() < deadlineMs) {
            if (predicate()) return true
            Thread.sleep(250L)
        }
        return predicate()
    }

    private fun waitForNode(text: String, timeoutMs: Long): Boolean =
        waitForCondition(timeoutMs) { hasAnyNodeWithText(text) }

    private fun waitForText(text: String, timeoutMs: Long) {
        try {
            composeRule.waitUntil(timeoutMillis = timeoutMs) { hasAnyNodeWithText(text) }
        } catch (err: Throwable) {
            throw AssertionError("Timed out waiting for text='$text' (labels=${safeVisibleLabels()})", err)
        }
    }

    private fun waitForScrollableText(text: String, timeoutMs: Long) {
        val deadlineMs = System.currentTimeMillis() + timeoutMs
        while (System.currentTimeMillis() < deadlineMs) {
            if (hasAnyNodeWithText(text)) return
            val scrollables = composeRule.onAllNodes(hasScrollAction())
            val count = scrollables.fetchSemanticsNodes().size
            for (index in 0 until count) {
                if (runCatching { scrollables[index].performScrollToNode(hasText(text)) }.isSuccess) {
                    composeRule.waitForIdle()
                    if (hasAnyNodeWithText(text)) return
                }
            }
            if (count > 0) {
                runCatching { scrollables[0].performTouchInput { swipeUp() } }
                composeRule.waitForIdle()
            }
            Thread.sleep(250L)
        }
        waitForText(text, timeoutMs = 1_000L)
    }

    private fun waitForAnyScrollableText(candidates: List<String>, timeoutMs: Long): String {
        val deadlineMs = System.currentTimeMillis() + timeoutMs
        while (System.currentTimeMillis() < deadlineMs) {
            candidates.firstOrNull { hasAnyNodeWithText(it) }?.let { return it }
            val scrollables = composeRule.onAllNodes(hasScrollAction())
            val count = scrollables.fetchSemanticsNodes().size
            for (candidate in candidates) {
                for (index in 0 until count) {
                    if (runCatching { scrollables[index].performScrollToNode(hasText(candidate)) }.isSuccess) {
                        composeRule.waitForIdle()
                        if (hasAnyNodeWithText(candidate)) return candidate
                    }
                }
            }
            if (count > 0) {
                runCatching { scrollables[0].performTouchInput { swipeUp() } }
                composeRule.waitForIdle()
            }
            Thread.sleep(250L)
        }
        throw AssertionError("Timed out waiting for any of $candidates (labels=${safeVisibleLabels()})")
    }

    private fun scrollToAndClick(text: String) {
        waitForScrollableText(text, timeoutMs = 10_000L)
        val node = composeRule.onAllNodesWithText(text).onFirst()
        if (!isDisplayed(node)) {
            runCatching { node.performScrollTo() }
            composeRule.waitForIdle()
        }
        if (!isDisplayed(node)) {
            val scrollables = composeRule.onAllNodes(hasScrollAction())
            val count = scrollables.fetchSemanticsNodes().size
            for (index in 0 until count) {
                runCatching { scrollables[index].performScrollToNode(hasText(text)) }
                composeRule.waitForIdle()
                if (isDisplayed(node)) break
            }
        }
        node.assertIsDisplayed().performClick()
        composeRule.waitForIdle()
    }

    private fun scrollToAndClickSubstring(substring: String) {
        val deadlineMs = System.currentTimeMillis() + 10_000L
        while (System.currentTimeMillis() < deadlineMs) {
            if (hasSubstringNode(substring)) break
            val scrollables = composeRule.onAllNodes(hasScrollAction())
            val count = scrollables.fetchSemanticsNodes().size
            if (count > 0) {
                runCatching { scrollables[0].performTouchInput { swipeUp() } }
                composeRule.waitForIdle()
            }
            Thread.sleep(250L)
        }
        val node = composeRule.onAllNodesWithText(substring, substring = true).onFirst()
        if (!isDisplayed(node)) {
            runCatching { node.performScrollTo() }
            composeRule.waitForIdle()
        }
        node.assertIsDisplayed().performClick()
        composeRule.waitForIdle()
    }

    private fun assertNoRawErrorLeaks() {
        val forbidden = listOf(
            "unexpected end of stream",
            "failed to connect",
            "connection refused",
            "sockettimeout",
            "eofexception",
            "127.0.0.1",
            "localhost:",
            "afdesk-pair://",
            "Bearer ",
        )
        val joined = safeVisibleLabels().joinToString(" | ").lowercase()
        for (token in forbidden) {
            assertFalse("Raw error/secret token '$token' leaked in UI", joined.contains(token.lowercase()))
        }
    }

    private fun logSafeScreen(stage: String) {
        Log.i("ShellApprovalsE2E", "stage=$stage labels=${safeVisibleLabels()}")
    }

    private fun safeVisibleLabels(): List<String> = runCatching {
        val labels = linkedSetOf<String>()
        fun walk(node: SemanticsNode) {
            node.config.getOrNull(SemanticsProperties.Text)?.forEach { item ->
                sanitizeLabel(item.text)?.let(labels::add)
            }
            node.config.getOrNull(SemanticsProperties.ContentDescription)?.forEach { desc ->
                sanitizeLabel(desc)?.let(labels::add)
            }
            node.children.forEach(::walk)
        }
        walk(composeRule.onRoot(useUnmergedTree = true).fetchSemanticsNode())
        labels.take(25)
    }.getOrDefault(emptyList())

    private fun sanitizeLabel(raw: String): String? {
        val trimmed = raw.trim()
        if (trimmed.isEmpty()) return null
        val lower = trimmed.lowercase()
        if ("afdesk-pair://" in lower || "agentflow://" in lower || "bearer " in lower || "127.0.0.1" in lower) {
            return "<redacted>"
        }
        if (Regex("^[0-9a-f]{4}(-[0-9a-f]{4})+$").matches(lower)) {
            return "<redacted-code>"
        }
        return trimmed.take(40)
    }
}
