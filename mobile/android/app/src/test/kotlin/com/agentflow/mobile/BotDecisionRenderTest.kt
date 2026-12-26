package com.agentflow.mobile

import android.graphics.Bitmap
import android.graphics.Canvas
import android.view.View
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.Surface
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertHeightIsAtLeast
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.hasAnyAncestor
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.isDialog
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performSemanticsAction
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.BotDashboardDecisionItem
import com.agentflow.mobile.core.model.BotDashboardFreshness
import com.agentflow.mobile.core.model.BotDashboardMetric
import com.agentflow.mobile.core.model.BotDashboardSnapshot
import com.agentflow.mobile.core.model.BotDashboardStateKind
import com.agentflow.mobile.ui.screens.BotParitySection
import com.agentflow.mobile.viewmodel.BotParityUiState
import java.io.File
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h740dp-xhdpi")
class BotDecisionRenderTest {
    @get:Rule
    val compose = createComposeRule()

    private val confirmed = mutableListOf<BotDashboardDecisionItem>()

    private fun item(id: String, status: String) =
        BotDashboardDecisionItem(id, "일정 $id", "이유 $id", status, emptyList(), 1L)

    private fun metric(id: String, value: Double?, state: String = "known") = BotDashboardMetric(
        metricId = id,
        label = "숫자 $id",
        value = value,
        valueState = state,
        isZero = value == 0.0,
        unit = "명",
        updatedAt = 1L,
        staleAfterSec = 60L,
        diagnostic = null,
        freshness = BotDashboardFreshness.FRESH,
        stale = false,
    )

    private val everyStatus = listOf(item("a", "open"), item("b", "resolved"), item("c", "dismissed"), item("d", "never-seen-status"))

    private fun show(
        writable: Boolean = true,
        mutating: Boolean = false,
        items: List<BotDashboardDecisionItem> = everyStatus,
    ) {
        val dashboard = BotDashboardSnapshot.Active(
            botId = "b1",
            starterQuestions = emptyList(),
            confirmedVersion = 1L,
            codingComplete = false,
            state = BotDashboardStateKind.CONFIRMED,
            goal = "",
            milestones = emptyList(),
            preview = null,
            confirmed = null,
            confirmedAt = null,
            confirmedBy = null,
            metrics = listOf(metric("a", 42.0), metric("b", 0.0), metric("c", 1.5), metric("d", null, "unknown")),
            decisionItems = items,
            pendingApprovalsCount = 0L,
            staleAfterSec = 60L,
            lastDataUpdatedAt = null,
            freshness = BotDashboardFreshness.FRESH,
            stale = false,
            completionTruth = "bot_milestone",
        )
        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                BotParitySection(
                    state = BotParityUiState(
                        hostId = "h1",
                        botId = "b1",
                        writable = writable,
                        dashboard = dashboard,
                        mutatingDashboard = mutating,
                    ),
                    onRefresh = {},
                    onOpenPage = {},
                    onClosePage = {},
                    onRevokePage = {},
                    onConfirmDashboard = {},
                    onConfirmDecision = confirmed::add,
                    onEditMemoryDraft = {},
                    onSaveMemoryDraft = {},
                    onApproveMemory = {},
                    onForgetMemory = {},
                    onToggleChecklistItem = { _, _, _ -> },
                )
            }
        }
    }

    @Test
    fun onlyOpenItemsCanBeConfirmed() {
        show()
        compose.onAllNodesWithText("확정하기").assertCountEquals(1)
        compose.onNodeWithTag("bot-decision-confirm-a").assertHeightIsAtLeast(44.dp).performClick()
        assertEquals(listOf(everyStatus.first()), confirmed)
        compose.onNodeWithText("닫음").assertExists()
        compose.onNodeWithText("상태를 알 수 없음").assertExists()
        compose.onAllNodesWithText("open", substring = true).assertCountEquals(0)
        compose.onAllNodesWithText("confirmed", substring = true).assertCountEquals(0)
    }

    @Test
    fun eachRowWithTheSameNumberConfirmsItsOwnItem() {
        val first = item("a", "open")
        val second = first.copy(title = "둘째 일정")
        show(items = listOf(first, second))
        compose.onNodeWithText("둘째 일정").assertExists()
        compose.onAllNodesWithTag("bot-decision-confirm-a")[1].performClick()
        compose.onAllNodesWithTag("bot-decision-confirm-a")[0].performClick()
        assertEquals(listOf(second, first), confirmed)
    }

    @Test
    fun readOnlyConnectionShowsStatusWithoutAButton() {
        show(writable = false)
        compose.onAllNodesWithText("확정하기").assertCountEquals(0)
        compose.onNodeWithText("정하기 전").assertExists()
    }

    @Test
    fun confirmIsDisabledWhileSaving() {
        show(mutating = true)
        compose.onNodeWithTag("bot-decision-confirm-a").assertIsNotEnabled()
    }

    @Test
    fun metricsReadAsPlainNumbers() {
        show()
        compose.onNodeWithText("42 명").assertExists()
        compose.onNodeWithText("0 명").assertExists()
        compose.onNodeWithText("1.5 명").assertExists()
        compose.onNodeWithText("미확인").assertExists()
    }

    @Test
    fun dashboardPreviewAndMetricSheetsSubmitUserInputWithoutInventingValues() {
        val previews = mutableListOf<Pair<String, String>>()
        val metrics = mutableListOf<List<String>>()
        val dashboard = BotDashboardSnapshot.Active(
            botId = "b1",
            starterQuestions = emptyList(),
            confirmedVersion = 0L,
            codingComplete = false,
            state = BotDashboardStateKind.EMPTY,
            goal = "",
            milestones = emptyList(),
            preview = null,
            confirmed = null,
            confirmedAt = null,
            confirmedBy = null,
            metrics = emptyList(),
            decisionItems = emptyList(),
            pendingApprovalsCount = 0L,
            staleAfterSec = 60L,
            lastDataUpdatedAt = null,
            freshness = BotDashboardFreshness.UNKNOWN,
            stale = false,
            completionTruth = "bot_milestone",
        )
        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                BotParitySection(
                    state = BotParityUiState(hostId = "h1", botId = "b1", writable = true, dashboard = dashboard),
                    onRefresh = {},
                    onOpenPage = {},
                    onClosePage = {},
                    onRevokePage = {},
                    onConfirmDashboard = {},
                    onPreviewDashboard = { goal, milestone -> previews.add(goal to milestone) },
                    onRecordMetric = { id, label, value, unit -> metrics.add(listOf(id, label, value, unit)) },
                    onEditMemoryDraft = {},
                    onSaveMemoryDraft = {},
                    onApproveMemory = {},
                    onForgetMemory = {},
                    onToggleChecklistItem = { _, _, _ -> },
                )
            }
        }
        compose.onNodeWithTag("bot-dashboard-open-preview").performClick()
        compose.onNodeWithTag("bot-dashboard-goal-input").performTextInput("봄 모집")
        compose.onNodeWithTag("bot-dashboard-milestone-input").performTextInput("문구 작성")
        compose.onNodeWithText("미리보기 저장").performSemanticsAction(SemanticsActions.OnClick)
        assertEquals(listOf("봄 모집" to "문구 작성"), previews)

        compose.onNodeWithTag("bot-dashboard-open-metric").performClick()
        compose.onNodeWithTag("bot-dashboard-metric-id-input").performTextInput("leads")
        compose.onNodeWithTag("bot-dashboard-metric-unit-input").performTextInput("건")
        compose.onNodeWithText("지표 저장").performSemanticsAction(SemanticsActions.OnClick)
        assertEquals(listOf(listOf("leads", "", "", "건")), metrics)
    }

    @Test
    fun dashboardDeleteConfirmationAndRestoreActionWork() {
        var deleted = 0
        var restored = 0
        val active = BotDashboardSnapshot.Active(
            botId = "b1",
            starterQuestions = emptyList(),
            confirmedVersion = 1L,
            codingComplete = false,
            state = BotDashboardStateKind.CONFIRMED,
            goal = "목표",
            milestones = emptyList(),
            preview = null,
            confirmed = null,
            confirmedAt = null,
            confirmedBy = null,
            metrics = emptyList(),
            decisionItems = emptyList(),
            pendingApprovalsCount = 0L,
            staleAfterSec = 60L,
            lastDataUpdatedAt = null,
            freshness = BotDashboardFreshness.UNKNOWN,
            stale = false,
            completionTruth = "bot_milestone",
        )
        val deletedSnap = BotDashboardSnapshot.Deleted("b1", emptyList(), 1L, false, 10L, true)
        var currentDashboard: BotDashboardSnapshot by mutableStateOf(active)
        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                BotParitySection(
                    state = BotParityUiState(hostId = "h1", botId = "b1", writable = true, dashboard = currentDashboard),
                    onRefresh = {},
                    onOpenPage = {},
                    onClosePage = {},
                    onRevokePage = {},
                    onConfirmDashboard = {},
                    onDeleteDashboard = {
                        deleted++
                        currentDashboard = deletedSnap
                    },
                    onRestoreDashboard = {
                        restored++
                        currentDashboard = active
                    },
                    onEditMemoryDraft = {},
                    onSaveMemoryDraft = {},
                    onApproveMemory = {},
                    onForgetMemory = {},
                    onToggleChecklistItem = { _, _, _ -> },
                )
            }
        }
        compose.onNodeWithTag("bot-dashboard-open-delete").performClick()
        compose.onNodeWithText("대시보드를 삭제할까요?").assertExists()
        compose.onNode(hasText("삭제") and hasAnyAncestor(isDialog())).performClick()
        assertEquals(1, deleted)
        compose.onNodeWithTag("bot-dashboard-restore").performClick()
        assertEquals(1, restored)
    }

    @Test
    fun dashboardBlockedReasonDisablesAllMutationButtons() {
        val active = BotDashboardSnapshot.Active(
            botId = "b1",
            starterQuestions = emptyList(),
            confirmedVersion = 1L,
            codingComplete = false,
            state = BotDashboardStateKind.CONFIRMED,
            goal = "목표",
            milestones = emptyList(),
            preview = null,
            confirmed = null,
            confirmedAt = null,
            confirmedBy = null,
            metrics = emptyList(),
            decisionItems = emptyList(),
            pendingApprovalsCount = 0L,
            staleAfterSec = 60L,
            lastDataUpdatedAt = null,
            freshness = BotDashboardFreshness.UNKNOWN,
            stale = false,
            completionTruth = "bot_milestone",
        )
        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                BotParitySection(
                    state = BotParityUiState(
                        hostId = "h1",
                        botId = "b1",
                        writable = true,
                        estopActive = true,
                        dashboard = active,
                    ),
                    onRefresh = {},
                    onOpenPage = {},
                    onClosePage = {},
                    onRevokePage = {},
                    onConfirmDashboard = {},
                    onEditMemoryDraft = {},
                    onSaveMemoryDraft = {},
                    onApproveMemory = {},
                    onForgetMemory = {},
                    onToggleChecklistItem = { _, _, _ -> },
                )
            }
        }
        compose.onNodeWithTag("bot-dashboard-blocked-note").assertExists()
        compose.onNodeWithText("긴급 정지가 켜져 있어 대시보드를 바꿀 수 없어요.").assertExists()
        compose.onNodeWithTag("bot-dashboard-open-preview").assertIsNotEnabled()
        compose.onNodeWithTag("bot-dashboard-open-metric").assertIsNotEnabled()
        compose.onNodeWithTag("bot-dashboard-open-delete").assertIsNotEnabled()
    }

    @Test
    @Config(sdk = [34], qualifiers = "w320dp-h1000dp-xhdpi")
    @GraphicsMode(GraphicsMode.Mode.NATIVE)
    fun captureDashboardScreenshotsWhenRequested() {
        var darkTheme by mutableStateOf(false)
        val dashboard = BotDashboardSnapshot.Active(
            botId = "b1",
            starterQuestions = emptyList(),
            confirmedVersion = 1L,
            codingComplete = false,
            state = BotDashboardStateKind.CONFIRMED,
            goal = "봄 모집 캠페인 운영",
            milestones = emptyList(),
            preview = null,
            confirmed = null,
            confirmedAt = null,
            confirmedBy = null,
            metrics = listOf(metric("a", 42.0), metric("b", 0.0), metric("c", 1.5), metric("d", null, "unknown")),
            decisionItems = everyStatus,
            pendingApprovalsCount = 2L,
            staleAfterSec = 60L,
            lastDataUpdatedAt = null,
            freshness = BotDashboardFreshness.FRESH,
            stale = false,
            completionTruth = "bot_milestone",
        )
        var captureView: View? = null
        compose.setContent {
            captureView = LocalView.current.rootView
            AgentFlowTheme(darkTheme = darkTheme) {
                Surface(color = AgentFlowTokens.colors.bg) {
                    BotParitySection(
                        state = BotParityUiState(
                            hostId = "h1",
                            botId = "b1",
                            writable = true,
                            dashboard = dashboard,
                        ),
                        onRefresh = {},
                        onOpenPage = {},
                        onClosePage = {},
                        onRevokePage = {},
                        onConfirmDashboard = {},
                        onConfirmDecision = {},
                        onEditMemoryDraft = {},
                        onSaveMemoryDraft = {},
                        onApproveMemory = {},
                        onForgetMemory = {},
                        onToggleChecklistItem = { _, _, _ -> },
                        modifier = Modifier.padding(AgentFlowSpacing.s3u),
                    )
                }
            }
        }
        compose.waitForIdle()
        compose.onNodeWithText("닫음").assertIsDisplayed()
        compose.onNodeWithText("일정 d").assertIsDisplayed()
        compose.onNodeWithText("미확인").assertIsDisplayed()
        val dirPath = System.getenv("AF_SCREENSHOT_DIR")?.takeIf { it.isNotBlank() } ?: return
        val dir = File(dirPath)
        dir.mkdirs()
        listOf(false to "bot-dashboard-light-320.png", true to "bot-dashboard-dark-320.png").forEach { (isDark, fileName) ->
            compose.runOnIdle { darkTheme = isDark }
            compose.waitForIdle()
            compose.runOnIdle {
                val view = requireNotNull(captureView)
                val bitmap = Bitmap.createBitmap(
                    view.width.coerceAtLeast(1),
                    view.height.coerceAtLeast(1),
                    Bitmap.Config.ARGB_8888,
                )
                view.draw(Canvas(bitmap))
                File(dir, fileName).outputStream().use { out ->
                    bitmap.compress(Bitmap.CompressFormat.PNG, 100, out)
                }
            }
        }
    }
}
