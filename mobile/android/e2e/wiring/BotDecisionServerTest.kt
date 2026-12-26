package com.agentflow.mobile.e2e

import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.test.hasAnyAncestor
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.isDialog
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performSemanticsAction
import androidx.compose.ui.test.performTextClearance
import androidx.compose.ui.test.performTextInput
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.BotDashboardDecisionDraft
import com.agentflow.mobile.core.model.BotDashboardEvidence
import com.agentflow.mobile.core.model.BotDashboardMilestoneDraft
import com.agentflow.mobile.core.model.BotDashboardSnapshot
import com.agentflow.mobile.core.model.BotDashboardStateKind
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.ui.screens.BotParitySection
import com.agentflow.mobile.viewmodel.BotParityViewModel
import kotlinx.coroutines.runBlocking
import kotlinx.serialization.json.jsonObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h1400dp-xhdpi")
class BotDecisionServerTest : WiringServerCase() {
    @Test
    fun aRealBotDecisionIsConfirmedAloneFromTheScreenAndRefusedForReadonly() {
        val owner = Device(pairedToken(MobileScope.MOBILE_STANDARD), MobileScope.MOBILE_STANDARD.wire)
        val staleReadonly = Device(pairedToken(MobileScope.MOBILE_READONLY), MobileScope.MOBILE_STANDARD.wire)
        val botId = call(
            "POST",
            "/api/bots",
            """{"slug":"decision-bot","displayName":"결정 봇","kind":"specialist","role":"ops"}""",
        ).getValue("bot").jsonObject.text("botId")
        fun save(vararg drafts: BotDashboardDecisionDraft) = runBlocking {
            owner.bots.updateDecisions(owner.host, botId, drafts.toList()).getOrThrow()
        }
        fun stored() = (runBlocking { owner.bots.loadDashboard(owner.host, botId).getOrThrow() } as BotDashboardSnapshot.Active)
            .decisionItems.sortedBy { it.title }
        runBlocking {
            val previewed = owner.bots.previewDashboard(
                owner.host,
                botId,
                "봄 모집",
                listOf(BotDashboardMilestoneDraft("m1", "문구", "in_progress")),
                null,
                null,
            ).getOrThrow() as BotDashboardSnapshot.Active
            val sha = requireNotNull(previewed.preview).previewSha256
            owner.bots.confirmDashboard(owner.host, botId, sha, "confirm-1", null).getOrThrow()
        }
        val runId = call("POST", "/api/bots/$botId/runs", """{"prompt":"날짜 확인"}""").text("runId")
        val link = BotDashboardEvidence("bot_run", runId, "날짜 확인", verified = true)
        val first = save(
            BotDashboardDecisionDraft(title = "가격", reason = "회의", status = "open"),
            BotDashboardDecisionDraft(title = "날짜", reason = "회의", status = "open", evidenceLinks = listOf(link)),
        )
        val price = first.single { it.title == "가격" }

        val refusedVm = BotParityViewModel(staleReadonly.bots).apply { bind(staleReadonly.host, botId) }
        val ownerVm = BotParityViewModel(owner.bots).apply { bind(owner.host, botId) }
        var vm by mutableStateOf(refusedVm)
        compose.setContent {
            val state by vm.state.collectAsState()
            AgentFlowTheme {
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
        val confirm = "bot-decision-confirm-${price.itemId}"
        await { listOf(refusedVm, ownerVm).all { it.state.value.dashboard is BotDashboardSnapshot.Active } }
        compose.onNodeWithTag(confirm).performClick()
        await { refusedVm.state.value.dashboardError != null && !refusedVm.state.value.mutatingDashboard }
        assertEquals(listOf("open", "open"), stored().map { it.status })

        save(
            *first.map { BotDashboardDecisionDraft(it.itemId, it.title, it.reason, it.status, it.evidenceLinks) }.toTypedArray(),
            BotDashboardDecisionDraft(title = "장소", reason = "나중에 더함", status = "open"),
        )
        compose.runOnIdle { vm = ownerVm }
        compose.onNodeWithTag(confirm).performClick()
        await { stored().first().status == "resolved" && !ownerVm.state.value.mutatingDashboard }
        val after = stored()
        assertEquals(listOf("가격" to "resolved", "날짜" to "open", "장소" to "open"), after.map { it.title to it.status })
        assertEquals(listOf(link), after[1].evidenceLinks)
        compose.onNodeWithTag(confirm).assertDoesNotExist()

        val duplicateFailure = runCatching {
            save(
                BotDashboardDecisionDraft("dec-1", "가격", "회의", "open"),
                BotDashboardDecisionDraft("dec-1", "날짜", "회의", "open"),
            )
        }.exceptionOrNull() as? com.agentflow.mobile.domain.repository.ParityFailureException
        assertEquals("invalid_decisions_payload", duplicateFailure?.code)
        assertEquals(listOf("가격" to "resolved", "날짜" to "open", "장소" to "open"), stored().map { it.title to it.status })
    }

    @Test
    fun dashboardPreviewMetricsDeleteAndRestoreWorkOnRealServerAndRefuseReadonly() {
        val owner = Device(pairedToken(MobileScope.MOBILE_STANDARD), MobileScope.MOBILE_STANDARD.wire)
        val staleReadonly = Device(pairedToken(MobileScope.MOBILE_READONLY), MobileScope.MOBILE_STANDARD.wire)
        val botId = call(
            "POST",
            "/api/bots",
            """{"slug":"dashboard-crud-bot","displayName":"대시보드 봇","kind":"specialist","role":"ops"}""",
        ).getValue("bot").jsonObject.text("botId")
        val ownerVm = BotParityViewModel(owner.bots).apply { bind(owner.host, botId) }
        val refusedVm = BotParityViewModel(staleReadonly.bots).apply { bind(staleReadonly.host, botId) }
        var vm by mutableStateOf(ownerVm)
        compose.setContent {
            val state by vm.state.collectAsState()
            AgentFlowTheme {
                BotParitySection(
                    state = state,
                    onRefresh = vm::refreshAll,
                    onOpenPage = {},
                    onClosePage = {},
                    onRevokePage = {},
                    onConfirmDashboard = { sha -> vm.confirmDashboard(sha) },
                    onPreviewDashboard = vm::previewDashboardGoalAndFirstMilestone,
                    onRecordMetric = vm::recordMetric,
                    onDeleteDashboard = vm::deleteDashboard,
                    onRestoreDashboard = vm::restoreDashboard,
                    onConfirmDecision = vm::confirmDecision,
                    onEditMemoryDraft = {},
                    onSaveMemoryDraft = {},
                    onApproveMemory = {},
                    onForgetMemory = {},
                    onToggleChecklistItem = { _, _, _ -> },
                )
            }
        }
        await { ownerVm.state.value.dashboard is BotDashboardSnapshot.Active && !ownerVm.state.value.loading }

        compose.onNodeWithTag("bot-dashboard-open-preview").performClick()
        compose.onNodeWithTag("bot-dashboard-goal-input").performTextInput("여름 캠페인")
        compose.onNodeWithTag("bot-dashboard-milestone-input").performTextInput("기획안")
        compose.onNodeWithText("미리보기 저장").performSemanticsAction(SemanticsActions.OnClick)
        await {
            val dash = ownerVm.state.value.dashboard as? BotDashboardSnapshot.Active
            dash?.state == BotDashboardStateKind.PREVIEW && !ownerVm.state.value.mutatingDashboard
        }

        compose.onNodeWithTag("bot-dashboard-confirm").performClick()
        await {
            val dash = ownerVm.state.value.dashboard as? BotDashboardSnapshot.Active
            dash?.state == BotDashboardStateKind.CONFIRMED && !ownerVm.state.value.mutatingDashboard
        }

        compose.onNodeWithTag("bot-dashboard-open-preview").performClick()
        compose.onNodeWithTag("bot-dashboard-goal-input").performTextClearance()
        compose.onNodeWithTag("bot-dashboard-goal-input").performTextInput("가을 캠페인")
        compose.onNodeWithText("미리보기 저장").performSemanticsAction(SemanticsActions.OnClick)
        await {
            val dash = ownerVm.state.value.dashboard as? BotDashboardSnapshot.Active
            dash?.preview?.layout?.goal == "가을 캠페인" && !ownerVm.state.value.mutatingDashboard
        }
        compose.onNodeWithTag("bot-dashboard-confirm").assertExists().performClick()
        await {
            val dash = ownerVm.state.value.dashboard as? BotDashboardSnapshot.Active
            dash?.state == BotDashboardStateKind.CONFIRMED && dash.goal == "가을 캠페인" && !ownerVm.state.value.mutatingDashboard
        }

        compose.onNodeWithTag("bot-dashboard-open-metric").performClick()
        compose.onNodeWithTag("bot-dashboard-metric-id-input").performTextInput("leads")
        compose.onNodeWithTag("bot-dashboard-metric-value-input").performTextInput("5")
        compose.onNodeWithTag("bot-dashboard-metric-unit-input").performTextInput("건")
        compose.onNodeWithText("지표 저장").performSemanticsAction(SemanticsActions.OnClick)
        await {
            val dash = ownerVm.state.value.dashboard as? BotDashboardSnapshot.Active
            dash?.metrics?.singleOrNull { it.metricId == "leads" }?.value == 5.0 && !ownerVm.state.value.mutatingDashboard
        }
        val knownMetric = (ownerVm.state.value.dashboard as BotDashboardSnapshot.Active).metrics.single { it.metricId == "leads" }
        assertEquals(5.0, knownMetric.value)
        assertEquals("known", knownMetric.valueState)
        compose.onNodeWithText("5 건").assertExists()

        compose.onNodeWithTag("bot-dashboard-open-metric").performClick()
        compose.onNodeWithTag("bot-dashboard-metric-id-input").performTextInput("leads")
        compose.onNodeWithTag("bot-dashboard-metric-unit-input").performTextInput("건")
        compose.onNodeWithText("지표 저장").performSemanticsAction(SemanticsActions.OnClick)
        await {
            val dash = ownerVm.state.value.dashboard as? BotDashboardSnapshot.Active
            dash?.metrics?.singleOrNull { it.metricId == "leads" }?.value == null && !ownerVm.state.value.mutatingDashboard
        }
        val metric = (ownerVm.state.value.dashboard as BotDashboardSnapshot.Active).metrics.single { it.metricId == "leads" }
        assertNull(metric.value)
        assertEquals("unknown", metric.valueState)
        compose.onNodeWithText("미확인").assertExists()

        refusedVm.refreshAll()
        await {
            val dash = refusedVm.state.value.dashboard as? BotDashboardSnapshot.Active
            dash?.state == BotDashboardStateKind.CONFIRMED && !refusedVm.state.value.loading
        }
        compose.runOnIdle { vm = refusedVm }
        compose.onNodeWithTag("bot-dashboard-open-delete").performClick()
        compose.onNode(hasText("삭제") and hasAnyAncestor(isDialog())).performClick()
        await { refusedVm.state.value.dashboardError != null && !refusedVm.state.value.mutatingDashboard }
        val stillActive = runBlocking { owner.bots.loadDashboard(owner.host, botId).getOrThrow() }
        assertTrue(stillActive is BotDashboardSnapshot.Active)

        compose.runOnIdle { vm = ownerVm }
        compose.onNodeWithTag("bot-dashboard-open-delete").performClick()
        compose.onNode(hasText("삭제") and hasAnyAncestor(isDialog())).performClick()
        await { ownerVm.state.value.dashboard is BotDashboardSnapshot.Deleted && !ownerVm.state.value.mutatingDashboard }

        compose.onNodeWithTag("bot-dashboard-restore").performClick()
        await {
            val dash = ownerVm.state.value.dashboard as? BotDashboardSnapshot.Active
            dash?.state == BotDashboardStateKind.CONFIRMED && !ownerVm.state.value.mutatingDashboard
        }
        val restored = ownerVm.state.value.dashboard as BotDashboardSnapshot.Active
        assertEquals(listOf("leads"), restored.metrics.map { it.metricId })
        assertNull(restored.metrics.single().value)
    }
}
