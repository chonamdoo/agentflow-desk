package com.agentflow.mobile.e2e

import android.content.Context
import android.content.Intent
import android.net.Uri
import android.util.Log
import android.view.accessibility.AccessibilityManager
import androidx.compose.ui.test.SemanticsNodeInteraction
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsFocused
import androidx.compose.ui.test.assertIsSelected
import androidx.compose.ui.test.assertTextEquals
import androidx.compose.ui.test.hasScrollAction
import androidx.compose.ui.test.hasSetTextAction
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.isSelectable
import androidx.compose.ui.test.junit4.createEmptyComposeRule
import androidx.compose.ui.test.onAllNodesWithContentDescription
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onFirst
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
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
import com.agentflow.mobile.MainActivity
import java.net.HttpURLConnection
import java.net.URL
import org.junit.After
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test

class ShellAndApprovalsRealServerE2eTest {

    @get:Rule
    val composeRule = createEmptyComposeRule()

    private var restoreCtrlUrl: String? = null

    @Test
    fun verifiesFourTabShellDarkLightAndRealApprovalEmptyErrorRejectApproveFlows() {
        val args = InstrumentationRegistry.getArguments()
        val pairUri = args.getString("afdesk_pair_uri")?.trim().orEmpty()
        require(pairUri.isNotEmpty()) { "Missing instrumentation argument 'afdesk_pair_uri'" }
        val ctrlUrl = args.getString("afdesk_proxy_ctrl_url")?.trim().orEmpty()
        require(ctrlUrl.isNotEmpty()) { "Missing instrumentation argument 'afdesk_proxy_ctrl_url'" }

        val context = ApplicationProvider.getApplicationContext<Context>()
        val launchIntent = Intent(Intent.ACTION_VIEW, Uri.parse(pairUri), context, MainActivity::class.java)

        restoreCtrlUrl = ctrlUrl
        postControl(ctrlUrl, "/__test_ctrl/restore")
        postControl(ctrlUrl, "/__test_ctrl/theme?mode=dark")
        composeRule.withRealServerMainActivity(launchIntent) {
            logSafeScreen("after_launch")
            completeInitialPairing()
            logSafeScreen("after_pairing_home")

            assertTrue(
                "All 3 bottom tabs must appear after pairing",
                waitForCondition(20_000L) {
                    composeRule.onAllNodes(hasContentDescription("대화")).fetchSemanticsNodes().isNotEmpty() &&
                        composeRule.onAllNodes(hasContentDescription("확인")).fetchSemanticsNodes().isNotEmpty() &&
                        composeRule.onAllNodes(hasContentDescription("프로젝트")).fetchSemanticsNodes().isNotEmpty()
                },
            )
            assertHomeReady(
                stage = "dark-home",
                ctrlUrl = ctrlUrl,
                message = "Home screen must show live connected status, canonical title, auth-expired lock/reason, 3 starter rows, and integrated composer controls",
                checks = homeBaseChecks() + listOf(
                    "hasRecentTitle" to { hasAnyNodeWithText("로그인 화면에서 세션이 풀리는 원인을 확인해 줘.") },
                    "hasStatusPill" to { hasTag("home-status-pill") },
                    "hasTargetPicker" to { hasTag("home-project-target-picker") },
                    "noDefaultPolicyBadge" to { !hasTag("home-composer-permission-mode") },
                ),
            )
            composeRule.onNode(hasContentDescription("대화").and(isSelectable())).assertIsSelected()
            composeRule.onNodeWithText("서버 정책").assertDoesNotExist()

            composeRule.onNodeWithTag("home-project-target-picker").assertIsDisplayed().performClick()
            composeRule.waitForIdle()
            assertTrue("Project target sheet must show real project agentflow-desk", waitForNode("agentflow-desk", 10_000L))
            composeRule.onAllNodesWithText("agentflow-desk").onFirst().performClick()
            composeRule.waitForIdle()
            assertTrue(
                "Selecting agentflow-desk must close the sheet and keep only the project picker",
                waitForCondition(10_000L) {
                    hasTag("home-project-target-picker") && !hasTag("home-project-target-clear") &&
                        !hasTag("home-composer-permission-mode")
                },
            )
            Thread.sleep(600L)
            postControl(ctrlUrl, "/__test_ctrl/capture?name=360-dark-home")

            composeRule.onNodeWithTag("home-status-pill").assertIsDisplayed().performClick()
            assertTrue("Host sheet must name the execution host", waitForCondition(10_000L) { hasTag("host-execution-host") })
            Espresso.pressBack()
            assertTrue("Host sheet must dismiss back to the chat", waitForCondition(10_000L) { !hasTag("host-execution-host") })

            composeRule.onNodeWithTag("home-project-target-picker").performClick()
            assertTrue("The picker must show the project permission", waitForCondition(10_000L) { hasTag("project-target-permission") })
            assertTrue("The picker must offer Home", waitForNode("전체 대화", 10_000L))
            composeRule.onNodeWithTag("home-project-target-clear").assertIsDisplayed().performClick()
            composeRule.waitForIdle()
            assertTrue("Clearing the target must restore project selection without a policy badge", waitForCondition(10_000L) {
                composeRule.onAllNodesWithContentDescription("프로젝트 선택").fetchSemanticsNodes().isNotEmpty() &&
                    !hasTag("home-composer-permission-mode") && !hasAnyNodeWithText("서버 정책")
            })

            val composer = composeRule.onNodeWithTag("composer-input")
            postControl(ctrlUrl, "/__test_ctrl/mark_before_starter")
            composeRule.onNodeWithText("글 다듬기").performScrollTo().performClick()
            val polish = "아래 메모를 읽는 사람이 이해하기 쉽게 자연스럽게 다듬어 주세요."
            composer.assertTextEquals(polish).assertIsFocused()
            Espresso.closeSoftKeyboard()
            composeRule.onNodeWithText("할 일 정리하기").performScrollTo().performClick()
            composeRule.onNodeWithTag("starter-conflict-cancel").performScrollTo().performClick()
            composer.assertTextEquals(polish)
            composeRule.onNodeWithText("프로젝트 이어가기").performScrollTo().performClick()
            composeRule.onNodeWithText("닫기").performClick()
            composer.assertTextEquals(polish)
            composer.performTextClearance()
            Espresso.closeSoftKeyboard()
            composeRule.onNodeWithText("할 일 정리하기").performScrollTo().performClick()
            composer.assertTextEquals("해야 할 일을 우선순위와 순서대로 정리해 주세요.").assertIsFocused()
            postControl(ctrlUrl, "/__test_ctrl/verify_zero_autosend")
            composer.performTextClearance()
            Espresso.closeSoftKeyboard()

            composeRule.onAllNodesWithText("로그인 화면에서 세션이 풀리는 원인을 확인해 줘.").onFirst().performClick()
            composeRule.waitForIdle()
            assertTrue(
                "Tapping prior auth-expired session must open ProjectSessionScreen showing genuine auth error",
                waitForCondition(15_000L) {
                    hasAnyNodeWithText("로그인 화면에서 세션이 풀리는 원인을 확인해 줘.") &&
                        !hasAnyNodeWithText("무엇을 도와드릴까요?")
                },
            )
            Espresso.pressBack()
            composeRule.waitForIdle()
            assertTrue(
                "Must return to Home after prior session re-entry",
                waitForCondition(15_000L) {
                    composeRule.onAllNodes(hasContentDescription("대화")).fetchSemanticsNodes().isNotEmpty()
                },
            )

            clickTab("확인")
            assertTrue(
                "Authoritative empty approvals must render '확인' and '확인할 항목이 없습니다'",
                waitForCondition(20_000L) {
                    hasAnyNodeWithText("확인") && hasAnyNodeWithText("확인할 항목이 없습니다")
                },
            )
            composeRule.onAllNodesWithText("정지").assertCountEquals(0)
            assertTrue(
                "Unified top bar must exist on 확인 tab",
                composeRule.onAllNodesWithTag("board-header").fetchSemanticsNodes().isNotEmpty(),
            )
            Thread.sleep(500L)
            postControl(ctrlUrl, "/__test_ctrl/capture?name=360-dark-confirm-empty")

            clickTab("프로젝트")
            assertTrue("프로젝트 tab must load top bar", waitForCondition(15_000L) { hasAnyNodeWithText("프로젝트") })
            Thread.sleep(500L)
            postControl(ctrlUrl, "/__test_ctrl/capture?name=360-dark-projects")

            composeRule.openBotsFromProjectMenu()
            assertTrue(
                "Bot list must prioritize 개인 봇 (3 bots) and 그룹 대화 (2 rooms)",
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

            composeRule.closeBotList()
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
                    hasAnyNodeWithText("확인") && hasAnyNodeWithText("확인할 항목이 없습니다")
                },
            )

            postControl(ctrlUrl, "/__test_ctrl/cut")
            clickTab("대화")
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
                    hasAnyNodeWithText("확인") && hasAnyNodeWithText("확인할 항목이 없습니다")
                },
            )

            postControl(ctrlUrl, "/__test_ctrl/create_approvals")
            clickTab("대화")
            clickTab("확인")
            assertTrue(
                "Real pending approvals must appear",
                waitForCondition(25_000L) {
                    hasAnyNodeWithText("확인") && hasSubstringNode("docs.reject")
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
            Log.i("ShellApprovalsE2E", "reject_toast_seen=$rejectToastSeen")
            assertTrue("Rejecting approval must show '접수했습니다' feedback snackbar", rejectToastSeen)
            val rejectShownAt = composeRule.mainClock.currentTime
            val rejectSettled = waitForCondition(25_000L) {
                hasAnyNodeWithText("이 확인 요청은 더 이상 대기 중이 아닙니다") &&
                    !hasAnyNodeWithText("거절") &&
                    !hasAnyNodeWithText("거절 보내기") &&
                    !hasAnyNodeWithText("확인 요청")
            }
            val rejectHasSettledNotice = hasAnyNodeWithText("이 확인 요청은 더 이상 대기 중이 아닙니다")
            val rejectHasRejectButton = hasAnyNodeWithText("거절")
            val rejectHasSubmitButton = hasAnyNodeWithText("거절 보내기")
            val rejectHasPendingTitle = hasAnyNodeWithText("확인 요청")
            Log.i(
                "ShellApprovalsE2E",
                "stage=reject_settled ready=$rejectSettled hasSettledNotice=$rejectHasSettledNotice hasRejectBtn=$rejectHasRejectButton hasSubmitBtn=$rejectHasSubmitButton hasPendingTitle=$rejectHasPendingTitle",
            )
            assertTrue(
                "Rejected approval must settle from authoritative snapshot and remove the pending detail: hasSettledNotice=$rejectHasSettledNotice hasRejectBtn=$rejectHasRejectButton hasSubmitBtn=$rejectHasSubmitButton hasPendingTitle=$rejectHasPendingTitle",
                rejectSettled,
            )
            Espresso.pressBack()
            composeRule.waitForIdle()
            assertTrue(
                "After rejecting 1 of 2 approvals, count must drop to 확인 1 with local file.edit remaining",
                waitForCondition(25_000L) {
                    hasAnyNodeWithText("확인 1") && hasSubstringNode("file.edit")
                },
            )
            assertTrue("Feedback must still be showing immediately before switching tabs", hasSubstringNode("접수했습니다"))
            clickTab("대화")
            assertTrue("Tab switch must beat the 4s natural dismissal", composeRule.mainClock.currentTime - rejectShownAt < 4_000L)
            composeRule.onAllNodesWithText("접수했습니다", substring = true).assertCountEquals(0)
            clickTab("확인")
            assertTrue(
                "Returning to Confirm tab must still show file.edit",
                waitForCondition(15_000L) { hasAnyNodeWithText("확인 1") && hasSubstringNode("file.edit") },
            )

            scrollToAndClickSubstring("file.edit")
            val darkFileEditReady = waitForCondition(15_000L) {
                hasAnyNodeWithText("로컬 쓰기 승인 대기") &&
                    hasSubstringNode("README.md 한 파일을 수정합니다") &&
                    hasAnyNodeWithText("승인")
            }
            val darkHasTitle = hasAnyNodeWithText("로컬 쓰기 승인 대기")
            val darkHasTarget = hasSubstringNode("README.md")
            val darkHasExplanation = hasSubstringNode("README.md 한 파일을 수정합니다")
            val darkHasApprove = hasAnyNodeWithText("승인")
            Log.i(
                "ShellApprovalsE2E",
                "stage=dark_file_edit_detail ready=$darkFileEditReady hasTitle=$darkHasTitle hasTargetReadme=$darkHasTarget hasExplanation=$darkHasExplanation hasApproveBtn=$darkHasApprove",
            )
            if (!darkFileEditReady) {
                runCatching { postControl(ctrlUrl, "/__test_ctrl/capture?name=fail-dark-file-edit-detail") }
            }
            assertTrue(
                "Dark local file-change approval detail missing predicates: hasTitle=$darkHasTitle hasTargetReadme=$darkHasTarget hasExplanation=$darkHasExplanation hasApproveBtn=$darkHasApprove",
                darkFileEditReady,
            )
            Thread.sleep(500L)
            postControl(ctrlUrl, "/__test_ctrl/capture?name=360-dark-approval-detail")
            Espresso.pressBack()
            composeRule.waitForIdle()

            postControl(ctrlUrl, "/__test_ctrl/theme?mode=light")
            assertTrue(
                "Bottom tabs must remain ready after light theme switch",
                waitForCondition(20_000L) {
                    composeRule.onAllNodes(hasContentDescription("대화")).fetchSemanticsNodes().isNotEmpty()
                },
            )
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
                hasAnyNodeWithText("로컬 쓰기 승인 대기") &&
                    hasSubstringNode("README.md 한 파일을 수정합니다") &&
                    hasAnyNodeWithText("승인")
            }
            val lightHasTitle = hasAnyNodeWithText("로컬 쓰기 승인 대기")
            val lightHasTarget = hasSubstringNode("README.md")
            val lightHasExplanation = hasSubstringNode("README.md 한 파일을 수정합니다")
            val lightHasApprove = hasAnyNodeWithText("승인")
            Log.i(
                "ShellApprovalsE2E",
                "stage=light_file_edit_detail ready=$lightFileEditReady hasTitle=$lightHasTitle hasTargetReadme=$lightHasTarget hasExplanation=$lightHasExplanation hasApproveBtn=$lightHasApprove",
            )
            if (!lightFileEditReady) {
                runCatching { postControl(ctrlUrl, "/__test_ctrl/capture?name=fail-light-file-edit-detail") }
            }
            assertTrue(
                "Light local file-change approval detail missing predicates: hasTitle=$lightHasTitle hasTargetReadme=$lightHasTarget hasExplanation=$lightHasExplanation hasApproveBtn=$lightHasApprove",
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
                "approve_toast_seen=$approveToastSeen shownComposeClockMs=$shownComposeClockMs recommendedShortMs=$recommendedShortMs",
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
                "After resolving both approvals, empty state must appear",
                waitForCondition(25_000L) {
                    hasAnyNodeWithText("확인") && hasAnyNodeWithText("확인할 항목이 없습니다")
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
                "same_confirm_compose_clock shownMs=$shownComposeClockMs beforeAdvanceMs=$confirmBeforeAdvanceClockMs afterAdvanceMs=$confirmAfterAdvanceClockMs deltaMs=${confirmAfterAdvanceClockMs - confirmBeforeAdvanceClockMs} recommendedShortMs=$recommendedShortMs presentBefore=$presentBeforeAdvance presentAfter=$presentAfterAdvance",
            )
            assertTrue(
                "Compose clock must advance by at least recommendedShortMs ($recommendedShortMs ms)",
                confirmAfterAdvanceClockMs - confirmBeforeAdvanceClockMs >= recommendedShortMs.toLong(),
            )
            assertFalse(
                "Approval snackbar must naturally auto-dismiss on the SAME Confirm tab via Compose clock without switching tabs",
                presentAfterAdvance,
            )
            composeRule.onAllNodesWithText("접수했습니다", substring = true).assertCountEquals(0)
            composeRule.onAllNodesWithText("정지").assertCountEquals(0)
            Thread.sleep(500L)
            postControl(ctrlUrl, "/__test_ctrl/capture?name=360-light-confirm-empty")

            clickTab("대화")
            assertHomeReady(
                stage = "light-home",
                ctrlUrl = ctrlUrl,
                message = "Light Home screen must show live connected status, auth-expired lock/reason, 3 starter rows, and zero transient snackbar",
                checks = homeBaseChecks() + listOf(
                    "noFeedbackToast" to { !hasSubstringNode("접수했습니다") },
                ),
            )
            composeRule.onNodeWithTag("home-project-target-picker").assertIsDisplayed().performClick()
            composeRule.waitForIdle()
            assertTrue("Light project target sheet must show agentflow-desk", waitForNode("agentflow-desk", 10_000L))
            composeRule.onAllNodesWithText("agentflow-desk").onFirst().performClick()
            composeRule.waitForIdle()
            assertTrue("Light Home composer must announce read-only access", waitForCondition(10_000L) {
                composeRule.onAllNodesWithContentDescription("읽기 전용").fetchSemanticsNodes().isNotEmpty()
            })
            Thread.sleep(600L)
            postControl(ctrlUrl, "/__test_ctrl/capture?name=360-light-home")

            clickTab("프로젝트")
            assertTrue(
                "Light Projects tab must show 24 projects",
                waitForCondition(15_000L) { hasAnyNodeWithText("프로젝트") && hasSubstringNode("24") },
            )
            Thread.sleep(500L)
            postControl(ctrlUrl, "/__test_ctrl/capture?name=360-light-projects")

            composeRule.openBotsFromProjectMenu()
            Thread.sleep(500L)
            postControl(ctrlUrl, "/__test_ctrl/capture?name=360-light-bots")
        }
    }

    @After
    fun restoreProxyControl() {
        val ctrlUrl = restoreCtrlUrl ?: return
        runCatching { postControl(ctrlUrl, "/__test_ctrl/restore") }
    }

    private fun homeBaseChecks(): List<Pair<String, () -> Boolean>> = listOf(
        "connected" to { hasAnyNodeWithText("연결됨") },
        "noReconnectNeeded" to { !hasAnyNodeWithText("재연결 필요") },
        "noRepairNeeded" to { !hasAnyNodeWithText("기기 다시 연결") },
        "hasCanonicalTitle" to { hasAnyNodeWithText("무엇을 도와드릴까요?") },
        "hasAuthExpiredReason" to { hasAnyNodeWithText("로그인 만료로 중단 · 이전 대화 열기") },
        "hasStarterPolish" to { hasAnyNodeWithText("글 다듬기") },
        "hasStarterTodo" to { hasAnyNodeWithText("할 일 정리하기") },
        "hasStarterProject" to { hasAnyNodeWithText("프로젝트 이어가기") },
    )

    private fun assertHomeReady(
        stage: String,
        ctrlUrl: String,
        message: String,
        checks: List<Pair<String, () -> Boolean>>,
    ) {
        val ready = waitForCondition(25_000L) { checks.all { it.second() } }
        val diagnostics = checks + listOf(
            "hasRecentSessionRow" to { hasTag("home-recent-session-row") },
            "hasAuthRequiredReason" to { hasAnyNodeWithText("로그인 필요 · 이전 대화 열기") },
            "hasWelcomeHeader" to { hasTag("home-welcome-header") },
        )
        val summary = diagnostics.joinToString(" ") { (name, check) -> "$name=${check()}" }
        Log.i("ShellApprovalsE2E", "stage=$stage ready=$ready $summary")
        if (!ready) {
            runCatching { postControl(ctrlUrl, "/__test_ctrl/capture?name=fail-$stage") }
        }
        assertTrue("$message: $summary", ready)
    }

    private fun hasTag(tag: String): Boolean =
        runCatching { composeRule.onAllNodesWithTag(tag).fetchSemanticsNodes().isNotEmpty() }.getOrDefault(false)

    private fun clickTab(label: String) {
        composeRule.onNode(hasContentDescription(label).and(isSelectable())).assertIsDisplayed().performClick()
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
            throw AssertionError("Pairing failed against real server")
        }
        if (hasAnyNodeWithText("권한 등록")) {
            val doneBtn = waitForAnyScrollableText(listOf("완료", "생체 인증 없이 완료"), timeoutMs = 15_000L)
            scrollToAndClick(doneBtn)
        }

        waitForText("연결됨", timeoutMs = 15_000L)
        waitForScrollableText("대화로", timeoutMs = 15_000L)
        scrollToAndClick("대화로")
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
            throw AssertionError("Timed out waiting for text='$text'", err)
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
        throw AssertionError("Timed out waiting for any of $candidates")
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
        for (token in forbidden) {
            val inText = composeRule.onAllNodesWithText(token, substring = true, ignoreCase = true).fetchSemanticsNodes().isNotEmpty()
            val inDescription = composeRule.onAllNodesWithContentDescription(token, substring = true, ignoreCase = true).fetchSemanticsNodes().isNotEmpty()
            assertFalse("Raw network diagnostic or credential marker visible in UI", inText || inDescription)
        }
    }

    private fun logSafeScreen(stage: String) {
        Log.i("ShellApprovalsE2E", "stage=$stage")
    }

}
