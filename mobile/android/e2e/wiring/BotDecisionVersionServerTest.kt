package com.agentflow.mobile.e2e

import com.agentflow.mobile.core.model.BotDashboardDecisionDraft
import com.agentflow.mobile.core.model.BotDashboardMilestoneDraft
import com.agentflow.mobile.core.model.BotDashboardSnapshot
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.domain.repository.BotParityRepository
import com.agentflow.mobile.viewmodel.BotParityViewModel
import kotlinx.coroutines.runBlocking
import kotlinx.serialization.json.jsonObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class BotDecisionVersionServerTest : WiringServerCase() {
    private class SavedElsewhereAfterRead(private val real: BotParityRepository) : BotParityRepository by real {
        var saveElsewhere: (suspend () -> Unit)? = null

        override suspend fun loadDashboard(host: HostProfile, botId: String): Result<BotDashboardSnapshot> {
            val read = real.loadDashboard(host, botId)
            saveElsewhere?.let {
                saveElsewhere = null
                it()
            }
            return read
        }
    }

    @Test
    fun anItemAddedBetweenReadingAndSavingIsKeptAndTheNextPressSucceeds() {
        val owner = Device(pairedToken(MobileScope.MOBILE_STANDARD), MobileScope.MOBILE_STANDARD.wire)
        val botId = call(
            "POST",
            "/api/bots",
            """{"slug":"decision-version-bot","displayName":"결정 봇","kind":"specialist","role":"ops"}""",
        ).getValue("bot").jsonObject.text("botId")
        fun stored() = runBlocking {
            owner.bots.loadDashboard(owner.host, botId).getOrThrow() as BotDashboardSnapshot.Active
        }
        val price = runBlocking {
            val previewed = owner.bots.previewDashboard(
                owner.host, botId, "봄 모집", listOf(BotDashboardMilestoneDraft("m1", "문구", "in_progress")), null, null,
            ).getOrThrow() as BotDashboardSnapshot.Active
            owner.bots.confirmDashboard(
                owner.host, botId, requireNotNull(previewed.preview).previewSha256, "confirm-1", null,
            ).getOrThrow()
            owner.bots.updateDecisions(owner.host, botId, listOf(BotDashboardDecisionDraft(title = "가격"))).getOrThrow().items.single()
        }
        assertNotNull(stored().decisionsVersion)
        val phone = SavedElsewhereAfterRead(owner.bots)
        val vm = BotParityViewModel(phone).apply { bind(owner.host, botId) }
        await { vm.state.value.dashboard is BotDashboardSnapshot.Active }
        phone.saveElsewhere = {
            owner.bots.updateDecisions(
                owner.host,
                botId,
                listOf(BotDashboardDecisionDraft(price.itemId, "가격"), BotDashboardDecisionDraft(title = "장소")),
            ).getOrThrow()
        }

        vm.confirmDecision(price.itemId)
        await { vm.state.value.dashboardError != null && !vm.state.value.mutatingDashboard }

        assertEquals("그 사이 다른 곳에서 목록이 바뀌어 저장하지 않았어요. 새 목록을 보고 다시 눌러 주세요.", vm.state.value.dashboardError)
        assertEquals(listOf("가격" to "open", "장소" to "open"), stored().decisionItems.map { it.title to it.status })
        assertEquals(2, (vm.state.value.dashboard as BotDashboardSnapshot.Active).decisionItems.size)

        vm.confirmDecision(price.itemId)
        await { stored().decisionItems.first().status == "resolved" && !vm.state.value.mutatingDashboard }
        assertEquals(listOf("가격" to "resolved", "장소" to "open"), stored().decisionItems.map { it.title to it.status })
    }
}
