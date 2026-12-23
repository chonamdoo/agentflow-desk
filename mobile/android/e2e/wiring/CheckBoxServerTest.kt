package com.agentflow.mobile.e2e

import android.net.Uri
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.ui.test.assertIsOff
import androidx.compose.ui.test.assertIsOn
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.isToggleable
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performScrollToNode
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.BusyInterval
import com.agentflow.mobile.core.model.DeviceCalendarOption
import com.agentflow.mobile.core.model.DevicePermissionStatus
import com.agentflow.mobile.core.model.HostMode
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.PersonalContactField
import com.agentflow.mobile.core.model.PersonalQueryKind
import com.agentflow.mobile.core.model.ProjectSessionDetail
import com.agentflow.mobile.domain.repository.PersonalAssistResult
import com.agentflow.mobile.personal.CalendarBusyReadResult
import com.agentflow.mobile.personal.DeviceCalendarBusyProvider
import com.agentflow.mobile.personal.DeviceSelectedContactReader
import com.agentflow.mobile.personal.SelectedContactReadResult
import com.agentflow.mobile.ui.screens.BotParitySection
import com.agentflow.mobile.ui.screens.PersonalAssistantScreen
import com.agentflow.mobile.ui.screens.ProjectSessionScreen
import com.agentflow.mobile.viewmodel.BotParityViewModel
import com.agentflow.mobile.viewmodel.PersonalAssistantViewModel
import com.agentflow.mobile.viewmodel.ProjectSessionUiState
import com.agentflow.mobile.viewmodel.SessionParityViewModel
import java.io.File
import java.util.concurrent.CompletableFuture
import kotlinx.coroutines.runBlocking
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h1400dp-xhdpi")
class CheckBoxServerTest : WiringServerCase() {
    @Test
    fun severalRealAnswersAreCheckedAndSentTogether() {
        File(root, "bin/claude").apply { writeText(readText().replace("\"multiSelect\":false", "\"multiSelect\":true")) }
        val sessionId = createSession("배포")
        call("POST", "/api/sessions/$sessionId/messages", """{"text":"배포해 줘"}""")
        val owner = Device(pairedToken(MobileScope.MOBILE_STANDARD), MobileScope.MOBILE_STANDARD.wire)
        fun load(): ProjectSessionDetail = runBlocking { owner.sessions.loadSession(sessionId).getOrThrow() }
        await { load().messages.any { it.userQuestion != null } }
        val detail = load()
        val vm = SessionParityViewModel(owner.parity).apply { bind(owner.host, sessionId) }
        compose.setContent {
            val parity by vm.state.collectAsState()
            AgentFlowTheme {
                ProjectSessionScreen(
                    state = ProjectSessionUiState(sessionId = sessionId, session = detail.session, messages = detail.messages),
                    scope = MobileScope.MOBILE_STANDARD.wire,
                    estopActive = false,
                    hostMode = HostMode.NORMAL,
                    onEditInput = {},
                    onSendMessage = {},
                    onLoadModels = { Result.success(emptyList()) },
                    onSelectModel = {},
                    onRetry = {},
                    onBack = {},
                    parityState = parity,
                    onAnswerQuestion = { requestId, values -> vm.answerQuestion(requestId, values) {} },
                )
            }
        }
        listOf("q0_o0", "q0_o1").forEach { option ->
            compose.onNodeWithTag("session-question-option-req-1-$option").performScrollTo().performClick().assertIsOn()
        }
        compose.onNodeWithTag("session-question-submit-req-1").performScrollTo().performClick()
        waitForFile("replies.log")
        val delivered = File(root, "replies.log").readLines().single()
        assertTrue(delivered, "\"어디에 배포할까요?\":\"개발, 운영\"" in delivered)
    }

    @Test
    fun aRealChecklistItemIsSavedFromTheScreen() {
        val botId = call(
            "POST",
            "/api/bots",
            """{"slug":"list-bot","displayName":"준비 봇","kind":"specialist","role":"ops"}""",
        ).getValue("bot").jsonObject.text("botId")
        listOf("place", "snack").forEach { item ->
            call("PATCH", "/api/bots/$botId/result-checklists/event-1/items/$item", """{"checked":false}""")
        }
        val owner = Device(pairedToken(MobileScope.MOBILE_STANDARD), MobileScope.MOBILE_STANDARD.wire)
        fun stored() = runBlocking { owner.bots.loadChecklist(owner.host, botId, "event-1").getOrThrow() }
            .items.associate { it.itemId to it.checked }
        assertEquals(mapOf("place" to false, "snack" to false), stored())

        val vm = BotParityViewModel(owner.bots).apply { bind(owner.host, botId, "event-1") }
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
                    onToggleChecklistItem = vm::toggleChecklistItem,
                )
            }
        }
        await { vm.state.value.checklist != null }
        compose.onNodeWithText("체크리스트").performClick()
        val snack = isToggleable() and hasText("snack")
        compose.onNode(snack).assertIsOff().performClick()
        await { vm.state.value.busyChecklistItemIds.isEmpty() && stored().getValue("snack") }
        assertEquals(mapOf("place" to false, "snack" to true), stored())
        compose.onNode(snack).assertIsOn().performClick()
        await { vm.state.value.busyChecklistItemIds.isEmpty() && !stored().getValue("snack") }
    }

    @Test
    fun onlyTheCheckedCalendarIsSharedWithTheRealServer() {
        call("POST", "/api/bots", """{"botId":"bot-a","slug":"bot-a","displayName":"비서 봇","role":"ops","agentHarness":"claude"}""")
        sqlite(
            "INSERT INTO bot_conversations(conversation_id, bot_id, title, created_at, updated_at) " +
                "VALUES ('conv-calendar', 'bot-a', '약속 잡기', 1, 1);",
        )
        val paired = exchange(MobileScope.MOBILE_STANDARD)
        val owner = Device(paired.text("sessionToken"), MobileScope.MOBILE_STANDARD.wire)
        val target = """"deviceId":"${paired.text("sessionId")}","botId":"bot-a","conversationId":"conv-calendar","queryKind":"calendar_busy""""
        call("PUT", "/api/personal-connections/device-permission", """{$target,"allow":true}""")
        runBlocking { owner.personal.updateDevicePresence(online = true, supportedKinds = listOf(PersonalQueryKind.CALENDAR_BUSY)) }
        val scope = """{"timeZone":"Asia/Seoul","start":"2026-12-20T09:00:00+09:00","end":"2026-12-20T18:00:00+09:00"}"""
        val answer = CompletableFuture.supplyAsync {
            call(
                "POST",
                "/api/personal-connections/device/query",
                """{"requestId":"calendar-1",$target,"scope":$scope,"timeoutMs":30000}""",
            )
        }
        await {
            check(!answer.isDone) { answer.join() }
            val pending = runBlocking { owner.personal.fetchPendingDeviceQueries() }
            (pending as? PersonalAssistResult.Success)?.value.orEmpty().isNotEmpty()
        }

        val vm = PersonalAssistantViewModel(owner.personal, TwoCalendars, NoContactPicker)
        compose.setContent {
            val state by vm.state.collectAsState()
            AgentFlowTheme {
                PersonalAssistantScreen(
                    state = state,
                    onRefresh = vm::refreshAll,
                    onCalendarPermissionResult = {},
                    onToggleCalendar = vm::toggleCalendarSelection,
                    onPrepareCalendarPreview = vm::prepareCalendarConsentPreview,
                    onPrepareContactPreview = { _, _ -> },
                    onConfirmShareConsent = vm::confirmShareConsent,
                    onCancelConsentPreview = {},
                    onDenyDeviceQuery = {},
                    onRequestBiometricForAction = {},
                    onRejectAction = {},
                    onExecuteAction = {},
                    onReconcileAction = {},
                    onWebHandoffSessionInputChange = {},
                    onRefreshWebHandoffStatus = {},
                    onBack = {},
                )
            }
        }
        val list = compose.onNodeWithTag("personal_assistant_screen")
        compose.runOnIdle { vm.refreshAll() }
        await { vm.state.value.pendingDeviceQueries.isNotEmpty() && vm.state.value.availableCalendars.size == 2 }
        val family = isToggleable() and hasText("가족")
        list.performScrollToNode(family)
        compose.onNode(family).assertIsOn().performClick().assertIsOff()
        fun tap(tag: String) {
            list.performScrollToNode(hasTestTag(tag))
            compose.onNodeWithTag(tag).performClick()
        }
        tap("personal_preview_calendar_calendar-1")
        await { vm.state.value.consentPreview != null }
        tap("personal_confirm_share_button")
        await { answer.isDone }
        val busy = answer.join().getValue("result").jsonObject.getValue("busy").jsonArray.map { it.jsonObject }
        assertEquals(listOf("2026-12-20T01:00:00Z" to "2026-12-20T02:00:00Z"), busy.map { it.text("start") to it.text("end") })
    }
}

private object TwoCalendars : DeviceCalendarBusyProvider {
    private val busy = mapOf(
        1L to BusyInterval("2026-12-20T01:00:00Z", "2026-12-20T02:00:00Z"),
        2L to BusyInterval("2026-12-20T04:00:00Z", "2026-12-20T05:00:00Z"),
    )

    override fun hasCalendarPermission() = true
    override fun listCalendars() = listOf(DeviceCalendarOption(1L, "회사", ""), DeviceCalendarOption(2L, "가족", ""))
    override fun readBusyIntervals(
        calendarIds: Set<Long>,
        windowStartIso: String,
        windowEndIso: String,
        previouslyGranted: Boolean,
    ): CalendarBusyReadResult = CalendarBusyReadResult.Success(calendarIds.map(busy::getValue))
}

private object NoContactPicker : DeviceSelectedContactReader {
    override fun readSelectedContact(contactUri: Uri?, allowedFields: List<PersonalContactField>): SelectedContactReadResult =
        SelectedContactReadResult.Unavailable(DevicePermissionStatus.DENIED)
}
