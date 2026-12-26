package com.agentflow.mobile.e2e

import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.performClick
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.BotDashboardDecisionDraft
import com.agentflow.mobile.core.model.BotDashboardDecisionItem
import com.agentflow.mobile.core.model.BotDashboardMilestoneDraft
import com.agentflow.mobile.core.model.BotDashboardSnapshot
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.domain.repository.BotParityRepository
import com.agentflow.mobile.domain.repository.ParityFailureException
import com.agentflow.mobile.ui.screens.BotParitySection
import com.agentflow.mobile.viewmodel.BotParityViewModel
import java.util.concurrent.atomic.AtomicInteger
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withContext
import kotlinx.serialization.json.jsonObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h1400dp-xhdpi")
class BotDecisionVersionServerTest : WiringServerCase() {
    @Test
    fun staleDecisionsVersionGets409ReloadsWithoutResendingAndNextConfirmSucceeds() {
        val owner = Device(pairedToken(MobileScope.MOBILE_STANDARD), MobileScope.MOBILE_STANDARD.wire)
        val botId = call(
            "POST",
            "/api/bots",
            """{"slug":"decision-version-bot","displayName":"결정 버전 봇","kind":"specialist","role":"ops"}""",
        ).getValue("bot").jsonObject.text("botId")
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
            owner.bots.updateDecisions(
                owner.host,
                botId,
                listOf(BotDashboardDecisionDraft(title = "가격", status = "open")),
            ).getOrThrow()
        }
        val read = runBlocking { owner.bots.loadDashboard(owner.host, botId).getOrThrow() } as BotDashboardSnapshot.Active
        val price = read.decisionItems.single()
        val initialVersion = requireNotNull(read.decisionsVersion)
        val writeCalls = AtomicInteger(0)
        val raced = object : BotParityRepository by owner.bots {
            override suspend fun updateDecisions(
                host: HostProfile,
                botId: String,
                items: List<BotDashboardDecisionDraft>,
                expectedDecisionsVersion: String?,
            ): Result<List<BotDashboardDecisionItem>> {
                if (writeCalls.incrementAndGet() == 1) {
                    withContext(Dispatchers.IO) {
                        call(
                            "POST",
                            "/api/bots/$botId/dashboard/decisions",
                            """{"decisionItems":[{"itemId":"${price.itemId}","title":"가격"},{"title":"장소"}]}""",
                        )
                    }
                }
                return owner.bots.updateDecisions(host, botId, items, expectedDecisionsVersion)
            }
        }
        val vm = BotParityViewModel(raced).apply { bind(owner.host, botId) }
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
        await { vm.state.value.dashboard is BotDashboardSnapshot.Active }
        compose.onNodeWithTag(confirm).performClick()
        await { writeCalls.get() == 1 && vm.state.value.dashboardError != null && !vm.state.value.mutatingDashboard }
        assertEquals(1, writeCalls.get())
        assertEquals(
            "그 사이 다른 곳에서 목록이 바뀌어 저장하지 않았어요. 새 목록을 보고 다시 눌러 주세요.",
            vm.state.value.dashboardError,
        )
        val reloaded = vm.state.value.dashboard as BotDashboardSnapshot.Active
        assertEquals(
            listOf("가격" to "open", "장소" to "open"),
            reloaded.decisionItems.sortedBy { it.title }.map { it.title to it.status },
        )
        val afterConflictVersion = requireNotNull(reloaded.decisionsVersion)
        assertNotEquals(initialVersion, afterConflictVersion)

        compose.onNodeWithTag(confirm).performClick()
        await { writeCalls.get() == 2 && !vm.state.value.mutatingDashboard && vm.state.value.dashboardError == null }
        val saved = runBlocking { owner.bots.loadDashboard(owner.host, botId).getOrThrow() } as BotDashboardSnapshot.Active
        assertEquals(
            listOf("가격" to "resolved", "장소" to "open"),
            saved.decisionItems.sortedBy { it.title }.map { it.title to it.status },
        )
        assertNotEquals(afterConflictVersion, requireNotNull(saved.decisionsVersion))

        val conflict = runBlocking {
            owner.bots.updateDecisions(
                owner.host,
                botId,
                listOf(BotDashboardDecisionDraft(price.itemId, price.title, price.reason, "open", price.evidenceLinks)),
                expectedDecisionsVersion = initialVersion,
            )
        }.exceptionOrNull() as? ParityFailureException
        assertEquals("dashboard_decisions_conflict", conflict?.code)
        assertEquals(409, conflict?.httpStatus)
        assertTrue(conflict?.isConflict == true)
    }
}
