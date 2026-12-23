package com.agentflow.mobile

import androidx.compose.ui.test.assertCountEquals
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.ui.test.assertHeightIsAtLeast
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.BotDashboardDecisionItem
import com.agentflow.mobile.core.model.BotDashboardFreshness
import com.agentflow.mobile.core.model.BotDashboardMetric
import com.agentflow.mobile.core.model.BotDashboardSnapshot
import com.agentflow.mobile.core.model.BotDashboardStateKind
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.domain.repository.ParityFailureException
import com.agentflow.mobile.ui.screens.BotParitySection
import com.agentflow.mobile.viewmodel.BotParityUiState
import com.agentflow.mobile.viewmodel.BotParityViewModel
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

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

    private fun pressOpenItemOnTheRealScreen(repo: BotParityViewModelTest.DecisionRepo) {
        val host = HostProfile(
            id = "h1",
            displayName = "Host A",
            baseUrl = "https://host-a.ts.net",
            scope = MobileScope.MOBILE_STANDARD.wire,
            transportKind = TailscaleTransportKind.TAILSCALE_MAGIC_DNS,
            pairedAtEpochMs = 1L,
        )
        val vm = BotParityViewModel(repo).apply { bind(host, "b1") }
        compose.setContent {
            val state by vm.state.collectAsState()
            AgentFlowTheme(darkTheme = false) {
                BotParitySection(
                    state = state,
                    onRefresh = {},
                    onOpenPage = {},
                    onClosePage = {},
                    onRevokePage = {},
                    onConfirmDashboard = {},
                    onConfirmDecision = vm::confirmDecision,
                    onEditMemoryDraft = {},
                    onSaveMemoryDraft = {},
                    onApproveMemory = {},
                    onForgetMemory = {},
                    onToggleChecklistItem = { _, _, _ -> },
                )
            }
        }
        compose.onNodeWithTag("bot-decision-confirm-a").performClick()
        compose.waitForIdle()
    }

    @Test
    fun aListChangedElsewhereIsSaidOnTheScreenWithTheNewList() {
        val repo = BotParityViewModelTest.DecisionRepo(listOf(item("a", "open")))
        repo.savedElsewhere = { repo.stored = listOf(item("a", "open"), item("b", "open")) }

        pressOpenItemOnTheRealScreen(repo)

        compose.onNodeWithText("그 사이 다른 곳에서 목록이 바뀌어 저장하지 않았어요. 새 목록을 보고 다시 눌러 주세요.").assertIsDisplayed()
        compose.onNodeWithText("일정 b").assertExists()
    }

    @Test
    fun aNewListThatCannotBeReadIsSaidOnTheScreenWithTheShownList() {
        val repo = BotParityViewModelTest.DecisionRepo(listOf(item("a", "open")))
        repo.savedElsewhere = {
            repo.loadFailure = ParityFailureException("network_error", "연결이 끊겼습니다. 다시 불러오세요.")
        }

        pressOpenItemOnTheRealScreen(repo)

        compose.onNodeWithText(
            "그 사이 다른 곳에서 목록이 바뀌어 저장하지 않았어요. 새 목록을 불러오지 못했으니 새로 고친 뒤 다시 눌러 주세요.",
        ).assertIsDisplayed()
        compose.onNodeWithText("일정 a").assertExists()
    }

    @Test
    fun metricsReadAsPlainNumbers() {
        show()
        compose.onNodeWithText("42 명").assertExists()
        compose.onNodeWithText("0 명").assertExists()
        compose.onNodeWithText("1.5 명").assertExists()
        compose.onNodeWithText("미확인").assertExists()
    }
}
