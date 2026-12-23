package com.agentflow.mobile.e2e

import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performTextInput
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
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
class BotWatchedNumberServerTest : WiringServerCase() {
    @Test
    fun aNumberAddedFromTheScreenStaysOnTheRealServerAndReadonlyIsRefused() {
        val owner = Device(pairedToken(MobileScope.MOBILE_STANDARD), MobileScope.MOBILE_STANDARD.wire)
        val staleReadonly = Device(pairedToken(MobileScope.MOBILE_READONLY), MobileScope.MOBILE_STANDARD.wire)
        val botId = call(
            "POST",
            "/api/bots",
            """{"slug":"number-bot","displayName":"숫자 봇","kind":"specialist","role":"ops"}""",
        ).getValue("bot").jsonObject.text("botId")
        sqlite(
            "PRAGMA ignore_check_constraints=ON;" +
                "INSERT INTO provider_bindings(binding_id, harness, model, auth_mode) VALUES('b-new', 'never-seen-llm', 'local', 'none');" +
                "UPDATE bots SET binding_id = 'b-new' WHERE bot_id = '$botId';",
        )
        fun stored() = (runBlocking { owner.bots.loadDashboard(owner.host, botId).getOrThrow() } as BotDashboardSnapshot.Active)
            .metrics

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
                    onEditMemoryDraft = {},
                    onSaveMemoryDraft = {},
                    onApproveMemory = {},
                    onForgetMemory = {},
                    onToggleChecklistItem = { _, _, _ -> },
                    onEditNumberDraft = vm::editNumberDraft,
                    onAddWatchedNumber = vm::addWatchedNumber,
                )
            }
        }
        fun addFromTheScreen() {
            compose.onNodeWithTag("bot-watched-number-add").performClick()
            compose.onNodeWithTag("bot-watched-number-input").performTextInput("이번 달 신청자 수")
            compose.onNodeWithTag("bot-watched-number-save").performClick()
        }
        await { listOf(refusedVm, ownerVm).all { it.state.value.dashboard is BotDashboardSnapshot.Active } }
        addFromTheScreen()
        await { refusedVm.state.value.numberError != null && !refusedVm.state.value.mutatingDashboard }
        assertEquals(emptyList<String>(), stored().map { it.label })

        compose.runOnIdle {
            refusedVm.editNumberDraft(null)
            vm = ownerVm
        }
        addFromTheScreen()
        await { ownerVm.state.value.numberDraft == null && !ownerVm.state.value.mutatingDashboard }
        val number = stored().single()
        assertEquals("이번 달 신청자 수", number.label)
        assertEquals(null, number.value)
        assertEquals("unknown", number.valueState)
        assertEquals(null, number.updatedAt)

        val reopened = BotParityViewModel(owner.bots).apply { bind(owner.host, botId) }
        compose.runOnIdle { vm = reopened }
        await { (reopened.state.value.dashboard as? BotDashboardSnapshot.Active)?.metrics?.size == 1 }
        compose.onNodeWithText("이번 달 신청자 수").assertExists()
        compose.onNodeWithText("정해지지 않음").assertExists()
    }
}
