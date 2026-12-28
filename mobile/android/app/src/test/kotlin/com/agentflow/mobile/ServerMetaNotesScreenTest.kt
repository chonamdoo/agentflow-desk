package com.agentflow.mobile

import android.graphics.Bitmap
import android.graphics.Canvas
import android.view.View
import androidx.compose.material3.Surface
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.isRoot
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.height
import androidx.compose.ui.unit.width
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.hasScrollToIndexAction
import androidx.compose.ui.test.onFirst
import androidx.compose.ui.test.onLast
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.test.swipeDown
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onNodeWithText
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.BotChatRole
import com.agentflow.mobile.core.model.CardState
import com.agentflow.mobile.core.model.DiffLineKind
import com.agentflow.mobile.core.model.DiffRiskBriefing
import com.agentflow.mobile.core.model.EvidenceDetail
import com.agentflow.mobile.core.model.EvidenceTarget
import com.agentflow.mobile.core.model.HostMode
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.ProjectSessionMessage
import com.agentflow.mobile.core.model.ProjectSessionSummary
import com.agentflow.mobile.core.model.ProviderDirectory
import com.agentflow.mobile.core.model.ProviderEntry
import com.agentflow.mobile.core.model.ProviderId
import com.agentflow.mobile.core.model.RunDiffFile
import com.agentflow.mobile.core.model.RunDiffLine
import com.agentflow.mobile.core.model.SessionLimitState
import com.agentflow.mobile.core.model.TurnTiming
import com.agentflow.mobile.core.model.WorktreeConflictNotice
import com.agentflow.mobile.ui.components.LocalProviderDirectory
import com.agentflow.mobile.ui.screens.EvidenceDetailScreen
import com.agentflow.mobile.ui.screens.ProjectSessionScreen
import com.agentflow.mobile.ui.screens.liveTodoNoteKo
import com.agentflow.mobile.viewmodel.EvidenceViewModel
import com.agentflow.mobile.domain.mvi.Loadable
import com.agentflow.mobile.viewmodel.ProjectSessionUiState
import kotlinx.collections.immutable.persistentListOf
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode
import java.io.File

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w320dp-h900dp-xhdpi")
@GraphicsMode(GraphicsMode.Mode.NATIVE)
class ServerMetaNotesScreenTest {
    @get:Rule
    val compose = createComposeRule()

    private var darkTheme by mutableStateOf(false)
    private var captureView: View? = null

    private fun measure(vararg tags: String) {
        val root = compose.onAllNodes(isRoot()).onLast().getUnclippedBoundsInRoot()
        tags.forEach { tag ->
            val bounds = compose.onNodeWithTag(tag, useUnmergedTree = true).getUnclippedBoundsInRoot()
            val start = bounds.left - root.left
            val end = root.right - bounds.right
            println("MEASURE ${root.width} $tag start=$start end=$end width=${bounds.width} height=${bounds.height}")
            assertTrue("$tag start=$start end=$end", start >= 8.dp && end >= 8.dp)
        }
    }

    private fun assertScrollPillClear() {
        val tags = listOf("session-autonomy", "session-stream-unsupported", "session-turn-timing", "session-limit-note", "session-conflict-note")
        val pills = compose.onAllNodesWithTag("scroll-to-end", useUnmergedTree = true).fetchSemanticsNodes()
        tags.flatMap { compose.onAllNodesWithTag(it, useUnmergedTree = true).fetchSemanticsNodes() }.forEach { note ->
            pills.forEach { pill -> assertFalse("scroll-to-end covers a note", pill.boundsInRoot.overlaps(note.boundsInRoot)) }
        }
    }

    private fun capture(name: String) {
        assertScrollPillClear()
        val width = "${RuntimeEnvironment.getApplication().resources.configuration.screenWidthDp}"
        val scale = if (RuntimeEnvironment.getApplication().resources.configuration.fontScale > 1f) "-large" else ""
        val dirPath = System.getenv("AF_SCREENSHOT_DIR")?.takeIf { it.isNotBlank() } ?: return
        val dir = File(dirPath).apply { mkdirs() }
        listOf(false to "light", true to "dark").forEach { (isDark, theme) ->
            compose.runOnIdle { darkTheme = isDark }
            compose.waitForIdle()
            compose.runOnIdle {
                val view = requireNotNull(captureView)
                val bitmap = Bitmap.createBitmap(view.width, view.height, Bitmap.Config.ARGB_8888)
                view.draw(Canvas(bitmap))
                File(dir, "$name-$theme-$width$scale.png").outputStream().use { bitmap.compress(Bitmap.CompressFormat.PNG, 100, it) }
            }
        }
    }

    @Test
    fun sessionShowsAppliedPermissionLimitConflictTimingAndMissingStreams() = checkSession()

    @Test
    @Config(sdk = [34], qualifiers = "w430dp-h932dp-xhdpi")
    fun sessionFitsAWidePhone() = checkSession()

    @Test
    fun sessionFitsLargeText() {
        RuntimeEnvironment.setFontScale(1.5f)
        checkSession()
    }

    private fun checkSession() {
        val now = System.currentTimeMillis()
        val providers = ProviderDirectory(
            persistentListOf(
                ProviderEntry(
                    id = ProviderId("brand-new"),
                    displayName = "새 AI",
                    liveTodoStream = false,
                    liveSubagentStream = false,
                ),
            ),
        )
        compose.setContent {
            captureView = LocalView.current.rootView
            AgentFlowTheme(darkTheme = darkTheme) {
                CompositionLocalProvider(LocalProviderDirectory provides providers) {
                    Surface(color = AgentFlowTokens.colors.bg) {
                        ProjectSessionScreen(
                            state = ProjectSessionUiState(
                                sessionId = "s1",
                                projectName = "책방",
                                session = ProjectSessionSummary(
                                    sessionId = "s1",
                                    projectId = "p1",
                                    title = "결제 화면 고치기",
                                    status = "running",
                                    provider = "brand-new",
                                    autonomy = "full",
                                    effectiveAutonomy = "supervised",
                                ),
                                messages = persistentListOf(ProjectSessionMessage("m1", BotChatRole.USER, "결제 화면을 고쳐 줘")),
                                turnTiming = TurnTiming("t1", now - 12 * 60_000L, 30 * 60_000L),
                                limitState = SessionLimitState(
                                    scheduled = true,
                                    resumeAtEpochMs = now + 462 * 60_000L,
                                    resetsAtEpochMs = now + 461 * 60_000L + 30_000L,
                                ),
                                limitCheckedAtEpochMs = now,
                                worktreeConflicts = persistentListOf(
                                    WorktreeConflictNotice(
                                        otherSessionId = "s2",
                                        otherTitle = "장바구니 정리",
                                        sameWorktree = false,
                                        paths = persistentListOf("app/src/main/kotlin/com/example/shop/checkout/PaymentSummaryScreen.kt"),
                                        totalPaths = 5,
                                    ),
                                ),
                            ),
                            scope = MobileScope.MOBILE_STANDARD.wire,
                            estopActive = false,
                            hostMode = HostMode.NORMAL,
                            onEditInput = {},
                            onSendMessage = {},
                            onLoadModels = { Result.success(emptyList()) },
                            onSelectModel = {},
                            onRetry = {},
                            onBack = {},
                        )
                    }
                }
            }
        }
        compose.onNodeWithText("초기화까지 7시간 41분 남음", substring = true).assertExists()
        compose.onNodeWithText("이번 답 12분 경과 · 시간 한도까지 17분 남음", substring = true).assertExists()
        compose.onNodeWithTag("session-conflict-note").assertExists()
        assertNull(liveTodoNoteKo(ProviderEntry(id = ProviderId("half"), displayName = "half", liveTodoStream = true, liveSubagentStream = false)))
        assertEquals(
            "이 AI는 할 일 목록을 실시간으로 알려 주지 않아요.",
            liveTodoNoteKo(providers.entries.single()),
        )
        measure("session-turn-timing", "session-limit-note", "session-conflict-note")
        capture("session-bottom")
        repeat(6) {
            compose.onAllNodes(hasScrollToIndexAction()).onFirst().performTouchInput { swipeDown() }
        }
        compose.onNodeWithContentDescription("대화 정보").assertIsDisplayed().performClick()
        compose.onNodeWithText("권한 · 승인 후 수정 · 상한 적용").assertIsDisplayed()
        compose.onNodeWithText("이 AI는 할 일 목록과 하위 작업을 실시간으로 알려 주지 않아요.").assertIsDisplayed()
        measure("session-autonomy", "session-stream-unsupported")
        capture("session-top")
    }

    @Test
    fun diffShowsTheRiskBriefingAboveTheFiles() = checkDiff()

    @Test
    @Config(sdk = [34], qualifiers = "w430dp-h932dp-xhdpi")
    fun diffFitsAWidePhone() = checkDiff()

    private fun checkDiff() {
        val target = EvidenceTarget(
            runId = "run-1",
            projectId = "p1",
            sessionId = "s1",
            title = "결제 화면 고치기",
            cardState = CardState.PR_OPEN,
            headSha = "abc1234def",
            actions = emptyList(),
        )
        compose.setContent {
            captureView = LocalView.current.rootView
            AgentFlowTheme(darkTheme = darkTheme) {
                Surface(color = AgentFlowTokens.colors.bg) {
                    EvidenceDetailScreen(
                        target = target,
                        unlocked = true,
                        state = EvidenceViewModel.State(
                            detail = Loadable.Loaded(
                                EvidenceDetail(
                                    target = target,
                                    files = listOf(
                                        RunDiffFile("db/migrations/0042_payments.sql", 1, 0, listOf(RunDiffLine(1, DiffLineKind.ADD, "alter table"))),
                                    ),
                                    diffUnavailableReason = null,
                                    visual = emptyList(),
                                    runDone = null,
                                    riskBriefing = DiffRiskBriefing(
                                        riskTier = "human_required",
                                        hardestToUndoPaths = persistentListOf("db/migrations/0042_payments.sql", ".github/workflows/release.yml"),
                                        hardestToUndoTotal = 4,
                                        diffIncomplete = true,
                                        verifiedCount = 2,
                                        failedCount = 1,
                                        unverifiedCount = 1,
                                    ),
                                ),
                            ),
                        ),
                        onUnlock = {},
                        onSetMode = {},
                        onAct = { _, _ -> },
                        onLoadImage = {},
                        onRetry = {},
                        onBack = {},
                    )
                }
            }
        }
        compose.onNodeWithText("머지 전에 볼 것 · 사람 확인 필요").assertIsDisplayed()
        compose.onNodeWithText("실패한 검사 1건\n통과한 검사 2건 · 확인 안 된 검사 1건", substring = true).assertIsDisplayed()
        measure("diff-risk-briefing")
        capture("diff-risk")
    }
}
