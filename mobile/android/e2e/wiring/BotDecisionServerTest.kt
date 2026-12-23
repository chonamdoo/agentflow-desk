package com.agentflow.mobile.e2e

import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.performClick
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.BotDashboardDecisionDraft
import com.agentflow.mobile.core.model.BotDashboardEvidence
import com.agentflow.mobile.core.model.BotDashboardMilestoneDraft
import com.agentflow.mobile.core.model.BotDashboardSnapshot
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.ui.screens.BotParitySection
import com.agentflow.mobile.viewmodel.BotParityViewModel
import kotlinx.coroutines.runBlocking
import kotlinx.serialization.json.jsonObject
import org.junit.Assert.assertEquals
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
            owner.bots.updateDecisions(owner.host, botId, drafts.toList()).getOrThrow().items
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

        save(
            BotDashboardDecisionDraft(title = "가격", reason = "회의", status = "open"),
            BotDashboardDecisionDraft(title = "날짜", reason = "회의", status = "open"),
        )
        val storedNumbers = "SELECT json_extract(decision_items_json, '\$[0].itemId') || ',' || " +
            "json_extract(decision_items_json, '\$[1].itemId') FROM bot_dashboards WHERE bot_id = '$botId';"
        sqlite(
            "UPDATE bot_dashboards SET decision_items_json = " +
                "json_set(decision_items_json, '\$[0].itemId', 'dec-1', '\$[1].itemId', 'dec-1') WHERE bot_id = '$botId';",
        )
        assertEquals("dec-1,dec-1", sqlite(storedNumbers))
        ownerVm.refreshAll()
        await {
            val shown = (ownerVm.state.value.dashboard as? BotDashboardSnapshot.Active)?.decisionItems.orEmpty()
            !ownerVm.state.value.loading && shown.map { it.itemId } == listOf("dec-1", "dec-2")
        }
        compose.onNodeWithTag("bot-decision-confirm-dec-2").performClick()
        await { stored().any { it.status == "resolved" } && !ownerVm.state.value.mutatingDashboard }
        assertEquals(listOf("가격" to "open", "날짜" to "resolved"), stored().map { it.title to it.status })
    }
}
