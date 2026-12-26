package com.agentflow.mobile

import android.graphics.Bitmap
import android.graphics.Canvas
import android.net.Uri
import android.view.View
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.width
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.unit.dp
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.hasAnyAncestor
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onFirst
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollToIndex
import androidx.compose.ui.test.performScrollToNode
import androidx.compose.ui.unit.Density
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.BusyInterval
import com.agentflow.mobile.core.model.DeviceCalendarOption
import com.agentflow.mobile.core.model.DevicePermissionStatus
import com.agentflow.mobile.core.model.DevicePresenceState
import com.agentflow.mobile.core.model.DeviceRespondOutcome
import com.agentflow.mobile.core.model.HostMode
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.PendingDeviceQueryRequest
import com.agentflow.mobile.core.model.PersonalAccessPolicy
import com.agentflow.mobile.core.model.PersonalActionKind
import com.agentflow.mobile.core.model.PersonalActionState
import com.agentflow.mobile.core.model.PersonalActionSummaryModel
import com.agentflow.mobile.core.model.PersonalAssistCapabilities
import com.agentflow.mobile.core.model.PersonalAssistOverview
import com.agentflow.mobile.core.model.PersonalConnectionAccessStatus
import com.agentflow.mobile.core.model.PersonalContactField
import com.agentflow.mobile.core.model.PersonalDeviceScope
import com.agentflow.mobile.core.model.PersonalQueryKind
import com.agentflow.mobile.core.model.PersonalWebHandoffState
import com.agentflow.mobile.core.model.PersonalWebHandoffStatusModel
import com.agentflow.mobile.core.model.SelectedContactShare
import com.agentflow.mobile.domain.repository.PersonalAssistRepository
import com.agentflow.mobile.domain.repository.PersonalAssistResult
import com.agentflow.mobile.personal.CalendarBusyReadResult
import com.agentflow.mobile.personal.DeviceCalendarBusyProvider
import com.agentflow.mobile.personal.DeviceSelectedContactReader
import com.agentflow.mobile.personal.SelectedContactReadResult
import com.agentflow.mobile.ui.screens.PersonalAssistantScreen
import com.agentflow.mobile.viewmodel.DeviceConsentPreview
import com.agentflow.mobile.viewmodel.PersonalAssistantUiState
import com.agentflow.mobile.viewmodel.PersonalAssistantViewModel
import java.io.File
import java.io.FileOutputStream
import java.time.Instant
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.advanceTimeBy
import kotlinx.coroutines.test.advanceUntilIdle
import kotlinx.coroutines.test.resetMain
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import kotlinx.coroutines.test.setMain
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

@OptIn(ExperimentalCoroutinesApi::class)
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h740dp-xhdpi")
class PersonalAssistantViewModelAndUiTest {
    @get:Rule
    val composeRule = createComposeRule()

    private val testDispatcher = StandardTestDispatcher()

    @Before
    fun setUp() {
        Dispatchers.setMain(testDispatcher)
    }

    @After
    fun tearDown() {
        Dispatchers.resetMain()
    }

    private class FakeCalendarProvider : DeviceCalendarBusyProvider {
        var granted: Boolean = true
        var calendars: List<DeviceCalendarOption> = listOf(
            DeviceCalendarOption(1L, "업무 캘린더", "work@example.com"),
        )
        var readResult: CalendarBusyReadResult = CalendarBusyReadResult.Success(
            listOf(BusyInterval("2026-12-20T01:00:00Z", "2026-12-20T02:00:00Z")),
        )

        override fun hasCalendarPermission(): Boolean = granted
        override fun listCalendars(): List<DeviceCalendarOption> = if (granted) calendars else emptyList()
        override fun readBusyIntervals(
            calendarIds: Set<Long>,
            windowStartIso: String,
            windowEndIso: String,
            previouslyGranted: Boolean,
        ): CalendarBusyReadResult = readResult
    }

    private class FakeContactReader : DeviceSelectedContactReader {
        var result: SelectedContactReadResult = SelectedContactReadResult.Success(
            SelectedContactShare(mapOf(PersonalContactField.DISPLAY_NAME to "홍길동")),
        )

        override fun readSelectedContact(
            contactUri: Uri?,
            allowedFields: List<PersonalContactField>,
        ): SelectedContactReadResult = result
    }

    private class FakePersonalAssistRepository : PersonalAssistRepository {
        var scope: String = MobileScope.MOBILE_STANDARD.wire
        var estop = false
        var overviewGate: CompletableDeferred<Unit>? = null
        var offline = false
        var capabilities: PersonalAssistCapabilities = PersonalAssistCapabilities(
            verified = true,
            connectorRead = true,
            webRead = true,
            webHandoff = true,
            deviceQuery = true,
            action = true,
        )
        var pendingQueries: List<PendingDeviceQueryRequest> = emptyList()
        var actions: List<PersonalActionSummaryModel> = emptyList()
        var respondGate: CompletableDeferred<Unit>? = null
        var respondCalls: Int = 0
        var approveCalls: Int = 0
        var pendingFetchCalls: Int = 0
        val presenceOnlineHistory = mutableListOf<Boolean>()
        var approveResult: PersonalAssistResult<PersonalActionSummaryModel>? = null
        val executeCalls = mutableListOf<String>()
        val executeRequests = mutableListOf<String>()
        var executeGate: CompletableDeferred<Unit>? = null
        var executeResult: PersonalAssistResult<PersonalActionSummaryModel>? = null
        val reconcileCalls = mutableListOf<String>()
        val reconcileResults = ArrayDeque<PersonalAssistResult<PersonalActionSummaryModel>>()
        var handoffCalls: Int = 0
        var handoffResult: PersonalAssistResult<PersonalWebHandoffStatusModel> =
            PersonalAssistResult.OwnerHostRequired(PersonalAccessPolicy.OWNER_HOST_HANDOFF_GUIDANCE)
        private val invalidationListeners = mutableListOf<() -> Unit>()

        fun triggerInvalidation() {
            invalidationListeners.toList().forEach { it() }
        }

        override fun onHostInvalidated(listener: () -> Unit): () -> Unit {
            invalidationListeners += listener
            return { invalidationListeners -= listener }
        }

        override suspend fun fetchOverview(): PersonalAssistResult<PersonalAssistOverview> {
            overviewGate?.await()
            if (offline) return PersonalAssistResult.Offline("호스트에 연결할 수 없습니다.")
            return PersonalAssistResult.Success(
                PersonalAssistOverview(
                    capabilities = capabilities,
                    connections = listOf(
                        PersonalConnectionAccessStatus(
                            connectionId = "conn-1",
                            kind = "gmail",
                            label = "업무 메일",
                            state = "connected",
                            canRead = true,
                            canApprove = MobileScope.isMobileOwner(scope),
                            blockReason = if (MobileScope.isMobileOwner(scope)) null else "보기 전용 차단",
                        ),
                    ),
                    activeScope = scope,
                    estopActive = estop,
                    hostMode = HostMode.NORMAL,
                    webHandoffStatus = PersonalAccessPolicy.defaultMobileHandoffStatus(capabilities),
                ),
            )
        }

        override suspend fun updateDevicePresence(
            online: Boolean,
            supportedKinds: List<PersonalQueryKind>,
            ttlSecs: Long,
        ): PersonalAssistResult<DevicePresenceState> {
            presenceOnlineHistory += online
            return PersonalAssistResult.Success(
                DevicePresenceState("dev-1", online, supportedKinds),
            )
        }

        override suspend fun fetchPendingDeviceQueries(): PersonalAssistResult<List<PendingDeviceQueryRequest>> {
            pendingFetchCalls += 1
            return PersonalAssistResult.Success(pendingQueries)
        }

        override suspend fun respondToDeviceQuery(
            request: PendingDeviceQueryRequest,
            accepted: Boolean,
            busyIntervals: List<BusyInterval>?,
            selectedContact: SelectedContactShare?,
        ): PersonalAssistResult<DeviceRespondOutcome> {
            respondCalls += 1
            respondGate?.await()
            return PersonalAssistResult.Success(
                DeviceRespondOutcome(
                    recorded = true,
                    requestId = request.requestId,
                    status = if (accepted) "accepted" else "denied",
                ),
            )
        }

        override suspend fun listPersonalActions(): PersonalAssistResult<List<PersonalActionSummaryModel>> =
            PersonalAssistResult.Success(actions)

        override suspend fun getPersonalAction(actionId: String): PersonalAssistResult<PersonalActionSummaryModel> {
            val found = actions.firstOrNull { it.actionId == actionId }
                ?: return PersonalAssistResult.Failure("not found")
            return PersonalAssistResult.Success(found)
        }

        override suspend fun approvePersonalAction(
            action: PersonalActionSummaryModel,
        ): PersonalAssistResult<PersonalActionSummaryModel> {
            approveCalls += 1
            return approveResult ?: PersonalAssistResult.Success(
                action.copy(
                    effectiveState = PersonalActionState.APPROVED_AWAITING_EXECUTE,
                    approvedAt = 1800000001000L,
                    approvedDevice = "mobile:dev-1",
                ),
            )
        }

        override suspend fun rejectPersonalAction(
            actionId: String,
            reason: String?,
        ): PersonalAssistResult<PersonalActionSummaryModel> {
            val found = actions.first { it.actionId == actionId }
            return PersonalAssistResult.Success(
                found.copy(
                    rawState = "rejected",
                    effectiveState = PersonalActionState.REJECTED,
                ),
            )
        }

        override suspend fun executePersonalAction(
            action: PersonalActionSummaryModel,
        ): PersonalAssistResult<PersonalActionSummaryModel> {
            executeCalls += action.actionId
            executeGate?.await()
            executeRequests += action.actionId
            return executeResult ?: PersonalAssistResult.Success(action)
        }

        override suspend fun reconcilePersonalAction(actionId: String): PersonalAssistResult<PersonalActionSummaryModel> {
            reconcileCalls += actionId
            return reconcileResults.removeFirst()
        }

        override suspend fun fetchWebHandoffSessionStatus(
            sessionId: String,
        ): PersonalAssistResult<PersonalWebHandoffStatusModel> {
            handoffCalls += 1
            return handoffResult
        }
    }

    private fun futureIso(): String = Instant.now().plusSeconds(600).toString()

    private fun sampleCalendarRequest() = PendingDeviceQueryRequest(
        requestId = "req-cal-1",
        deviceId = "dev-1",
        botId = "bot-pa",
        conversationId = "conv-1",
        queryKind = PersonalQueryKind.CALENDAR_BUSY,
        scope = PersonalDeviceScope.CalendarBusy(
            timeZone = "Asia/Seoul",
            startIso = "2026-12-20T09:00:00+09:00",
            endIso = "2026-12-20T18:00:00+09:00",
        ),
        expiresAtIso = futureIso(),
        permissionVersion = 1L,
    )

    private fun sampleAction(
        state: String = "pending_approval",
        approvedAt: Long? = null,
        approvedDevice: String? = null,
    ) = PersonalActionSummaryModel(
        actionId = "act-1",
        approvalId = "apr-1",
        owner = "owner-1",
        deviceScope = "any_owner_device",
        botId = "bot-pa",
        conversationId = "conv-1",
        connectionId = "conn-1",
        connectorId = "ext-1",
        serviceKind = "gmail",
        accountId = "alice@example.com",
        actionKind = PersonalActionKind.MAIL_SEND,
        rawState = state,
        effectiveState = PersonalActionState.resolve(state, approvedAt),
        canonicalPayloadSha256 = "sha-1",
        effectFingerprint = "fp-1",
        effectId = "eff-1",
        permissionVersion = 1L,
        policyEpoch = 1L,
        expiresAtEpochMs = 1900000000000L,
        confirmRepeat = false,
        targetRef = "bob@example.com",
        previewSummary = "받는 사람: bob@example.com",
        approvedAt = approvedAt,
        approvedBy = null,
        approvedDevice = approvedDevice,
        completedAt = null,
        outcomeCode = null,
        externalRef = null,
        createdAt = 1800000000000L,
        updatedAt = 1800000000000L,
    )

    @Test
    fun distinguishesOsPermissionStatesAndDiscardsOnRevocationOrBackground() = runTest {
        val repo = FakePersonalAssistRepository()
        val cal = FakeCalendarProvider().apply { granted = false }
        val contact = FakeContactReader()
        val vm = PersonalAssistantViewModel(repo, cal, contact).apply {
            ioDispatcher = testDispatcher
        }

        vm.onCalendarPermissionResult(granted = false, restricted = false)
        assertEquals(DevicePermissionStatus.DENIED, vm.state.value.calendarPermissionStatus)

        vm.onCalendarPermissionResult(granted = false, restricted = true)
        assertEquals(DevicePermissionStatus.RESTRICTED_LIMITED, vm.state.value.calendarPermissionStatus)

        cal.granted = true
        vm.onCalendarPermissionResult(granted = true)
        advanceUntilIdle()
        assertEquals(DevicePermissionStatus.GRANTED, vm.state.value.calendarPermissionStatus)

        val req = sampleCalendarRequest()
        repo.pendingQueries = listOf(req)
        vm.refreshAll()
        advanceUntilIdle()

        vm.toggleCalendarSelection(1L)
        assertTrue(vm.state.value.selectedCalendarIds.isEmpty())
        vm.prepareCalendarConsentPreview(req)
        advanceUntilIdle()
        assertNull(vm.state.value.consentPreview)

        vm.toggleCalendarSelection(1L)
        vm.prepareCalendarConsentPreview(req)
        advanceUntilIdle()
        assertNotNull(vm.state.value.consentPreview)
        assertEquals(0, repo.respondCalls)

        cal.granted = false
        vm.onCalendarPermissionResult(granted = false)
        assertEquals(DevicePermissionStatus.GRANTED_THEN_REVOKED, vm.state.value.calendarPermissionStatus)
        assertNull(vm.state.value.consentPreview)

        cal.granted = true
        vm.onCalendarPermissionResult(granted = true)
        advanceUntilIdle()
        vm.prepareCalendarConsentPreview(req)
        advanceUntilIdle()
        assertNotNull(vm.state.value.consentPreview)
        val gate = CompletableDeferred<Unit>()
        repo.respondGate = gate
        vm.confirmShareConsent()
        advanceUntilIdle()

        vm.onAppBackgrounded()
        gate.complete(Unit)
        advanceUntilIdle()
        assertNull(vm.state.value.consentPreview)
        assertTrue(vm.state.value.busyQueryRequestIds.isEmpty())
        assertTrue(repo.presenceOnlineHistory.contains(false))

        repo.triggerInvalidation()
        assertFalse(vm.state.value.connected)
        assertEquals(DevicePermissionStatus.OFFLINE, vm.state.value.calendarPermissionStatus)
    }

    @Test
    fun readOnlyBlocksAllSharesAndApprovalsAndTwoDeviceConverges() = runTest {
        val repo = FakePersonalAssistRepository().apply {
            scope = MobileScope.MOBILE_READONLY.wire
            pendingQueries = listOf(sampleCalendarRequest())
            actions = listOf(sampleAction())
        }
        val vm = PersonalAssistantViewModel(repo, FakeCalendarProvider(), FakeContactReader()).apply {
            ioDispatcher = testDispatcher
        }
        vm.refreshAll()
        advanceUntilIdle()

        assertFalse(vm.state.value.canShareDeviceData)
        vm.prepareCalendarConsentPreview(sampleCalendarRequest())
        assertNull(vm.state.value.consentPreview)
        vm.approveActionAfterBiometric(sampleAction())
        advanceUntilIdle()
        assertEquals(0, repo.respondCalls)
        assertEquals(0, repo.approveCalls)

        repo.scope = MobileScope.MOBILE_STANDARD.wire
        val resolvedOnOther = sampleAction(
            state = "pending_approval",
            approvedAt = 1800000005000L,
            approvedDevice = "mobile:other-device",
        )
        repo.approveResult = PersonalAssistResult.AlreadyDecided(
            message = "다른 기기에서 이미 처리되었습니다 (승인됨).",
            latestAction = resolvedOnOther,
        )
        vm.refreshAll()
        advanceUntilIdle()

        vm.approveActionAfterBiometric(sampleAction())
        advanceUntilIdle()
        assertEquals(1, vm.state.value.actions.size)
        assertEquals(PersonalActionState.APPROVED_AWAITING_EXECUTE, vm.state.value.actions[0].effectiveState)
        assertEquals("mobile:other-device", vm.state.value.actions[0].approvedDevice)
    }

    @Test
    fun webHandoffRefreshNeverMarksAuthVerifiedLocally() = runTest {
        val repo = FakePersonalAssistRepository()
        val vm = PersonalAssistantViewModel(repo, FakeCalendarProvider(), FakeContactReader()).apply {
            ioDispatcher = testDispatcher
        }
        vm.refreshAll()
        advanceUntilIdle()

        vm.updateWebHandoffSessionInput("ws-1")
        vm.refreshWebHandoffStatus()
        advanceUntilIdle()

        val status = vm.state.value.webHandoffStatus
        assertEquals(PersonalWebHandoffState.OWNER_HOST_REQUIRED, status.state)
        assertFalse(status.supportsDirectHandoffOnDevice)
        assertTrue(status.guidance.contains("소유자 컴퓨터 화면"))
    }

    @Test
    fun backgroundThenForegroundResumesPollingAndRepublishesOnlinePresence() = runTest {
        val repo = FakePersonalAssistRepository().apply {
            pendingQueries = listOf(sampleCalendarRequest())
        }
        val vm = PersonalAssistantViewModel(repo, FakeCalendarProvider(), FakeContactReader()).apply {
            ioDispatcher = testDispatcher
        }

        vm.onScreenVisible()
        runCurrent()
        assertEquals(listOf(true), repo.presenceOnlineHistory)
        val fetchesBeforeBackground = repo.pendingFetchCalls

        vm.onAppBackgrounded()
        runCurrent()
        assertEquals(listOf(true, false), repo.presenceOnlineHistory)

        vm.onAppForegrounded()
        runCurrent()
        assertEquals(listOf(true, false, true), repo.presenceOnlineHistory)

        advanceTimeBy(3_500L)
        runCurrent()
        assertTrue(repo.pendingFetchCalls > fetchesBeforeBackground + 1)

        vm.onScreenHidden()
    }

    @Test
    fun composeScreenRendersConsentPreviewReadOnlyLockResolvedActionAndLargeFont() {
        val req = sampleCalendarRequest()
        val resolvedAction = sampleAction(
            state = "pending_approval",
            approvedAt = 1800000005000L,
            approvedDevice = "mobile:other-device",
        )
        val uiState = PersonalAssistantUiState(
            connected = true,
            activeScope = MobileScope.MOBILE_READONLY.wire,
            capabilities = PersonalAssistCapabilities(
                verified = true,
                connectorRead = true,
                webHandoff = true,
                deviceQuery = true,
                action = true,
            ),
            pendingDeviceQueries = listOf(req),
            consentPreview = DeviceConsentPreview.CalendarBusy(
                request = req,
                selectedCalendars = listOf(DeviceCalendarOption(1L, "업무 캘린더", "work@example.com")),
                intervals = listOf(BusyInterval("2026-12-20T01:00:00Z", "2026-12-20T02:00:00Z")),
            ),
            actions = listOf(resolvedAction),
            webHandoffStatus = PersonalWebHandoffStatusModel(
                sessionId = "ws-1",
                botId = "bot-pa",
                siteId = "site-1",
                origin = "https://portal.example.com",
                accountId = "acct-1",
                persistenceMode = "ephemeral",
                state = PersonalWebHandoffState.OWNER_HOST_REQUIRED,
                supportsDirectHandoffOnDevice = false,
                guidance = PersonalAccessPolicy.OWNER_HOST_HANDOFF_GUIDANCE,
            ),
        )

        composeRule.setContent {
            val baseDensity = LocalDensity.current
            CompositionLocalProvider(
                LocalDensity provides Density(density = baseDensity.density, fontScale = 1.6f),
            ) {
                AgentFlowTheme {
                    PersonalAssistantScreen(
                        state = uiState,
                        onRefresh = {},
                        onCalendarPermissionResult = {},
                        onToggleCalendar = {},
                        onPrepareCalendarPreview = {},
                        onPrepareContactPreview = { _, _ -> },
                        onConfirmShareConsent = {},
                        onCancelConsentPreview = {},
                        onDenyDeviceQuery = {},
                        onRequestBiometricForAction = {},
                        onRejectAction = {},
                        onExecuteAction = {},
                        onReconcileAction = {},
                        onWebHandoffSessionInputChange = {},
                        onRefreshWebHandoffStatus = {},
                        onBack = {},
                        botNames = mapOf("bot-pa" to "개인 비서 봇"),
                    )
                }
            }
        }

        val list = composeRule.onNodeWithTag("personal_assistant_screen")
        list.performScrollToNode(hasTestTag("personal_scope_lock_notice"))
        composeRule.onNodeWithTag("personal_scope_lock_notice").assertIsDisplayed()
        list.performScrollToNode(hasTestTag("personal_consent_preview_card"))
        composeRule.onNodeWithTag("personal_consent_preview_card").assertIsDisplayed()
        composeRule.onAllNodesWithText("개인 비서 봇").onFirst().assertIsDisplayed()
        composeRule.onAllNodesWithText("bot-pa", substring = true).assertCountEquals(0)
        composeRule.onNodeWithTag("personal_confirm_share_button").assertIsNotEnabled()
        list.performScrollToNode(hasTestTag("personal_action_card_act-1"))
        composeRule.onNodeWithTag("personal_action_resolved_act-1").assertIsDisplayed()
        composeRule.onAllNodesWithTag("personal_approve_action_act-1").assertCountEquals(0)
        list.performScrollToNode(hasTestTag("personal_web_handoff_card"))
        composeRule.onNodeWithTag("personal_web_handoff_guidance").assertIsDisplayed()
    }

    private fun approvedAction() = sampleAction(state = "pending_approval", approvedAt = 1800000005000L)

    private fun showActions(
        repo: FakePersonalAssistRepository,
        fontScale: Float = 1f,
        darkTheme: () -> Boolean = { true },
    ): PersonalAssistantViewModel {
        val vm = PersonalAssistantViewModel(repo, FakeCalendarProvider(), FakeContactReader()).apply {
            ioDispatcher = testDispatcher
        }
        vm.refreshAll()
        testDispatcher.scheduler.runCurrent()
        composeRule.setContent {
            val state by vm.state.collectAsState()
            val density = LocalDensity.current.density
            CompositionLocalProvider(LocalDensity provides Density(density, fontScale)) {
                AgentFlowTheme(darkTheme = darkTheme()) {
                    PersonalAssistantScreen(
                        state = state,
                        onRefresh = {},
                        onCalendarPermissionResult = {},
                        onToggleCalendar = {},
                        onPrepareCalendarPreview = {},
                        onPrepareContactPreview = { _, _ -> },
                        onConfirmShareConsent = {},
                        onCancelConsentPreview = {},
                        onDenyDeviceQuery = {},
                        onRequestBiometricForAction = {},
                        onRejectAction = { vm.rejectAction(it) },
                        onExecuteAction = vm::executeAction,
                        onReconcileAction = vm::reconcileAction,
                        onWebHandoffSessionInputChange = {},
                        onRefreshWebHandoffStatus = {},
                        onBack = {},
                        botNames = mapOf("bot-pa" to "개인 비서 봇"),
                    )
                }
            }
        }
        return vm
    }

    private fun scrollToTag(tag: String) =
        composeRule.onNodeWithTag("personal_assistant_screen").performScrollToNode(hasTestTag(tag))

    private fun settle() {
        testDispatcher.scheduler.runCurrent()
        composeRule.waitForIdle()
    }

    @Test
    fun executeRunsOnceThenUncertainOutcomeOffersOnlyResultCheck() {
        val gate = CompletableDeferred<Unit>()
        val longTarget = "아주 긴 받는 사람 목록 ".repeat(12).trim()
        val approved = approvedAction().copy(previewSummary = longTarget)
        val uncertain = approved.copy(
            rawState = "outcome_uncertain",
            effectiveState = PersonalActionState.OUTCOME_UNCERTAIN,
        )
        val repo = FakePersonalAssistRepository().apply {
            actions = listOf(approved)
            executeGate = gate
            executeResult = PersonalAssistResult.Success(uncertain)
            reconcileResults += PersonalAssistResult.Success(uncertain)
            reconcileResults += PersonalAssistResult.Success(
                uncertain.copy(rawState = "succeeded", effectiveState = PersonalActionState.SUCCEEDED),
            )
        }
        var dark by mutableStateOf(true)
        val vm = showActions(repo, darkTheme = { dark })
        listOf(true, false).forEach { isDark ->
            dark = isDark
            composeRule.waitForIdle()
            scrollToTag("personal_execute_action_act-1")
            composeRule.onNodeWithTag("personal_execute_action_act-1").assertIsDisplayed().assertIsEnabled()
        }

        composeRule.onNodeWithTag("personal_execute_action_act-1").performClick()
        settle()
        composeRule.onNodeWithTag("personal_execute_action_act-1").assertIsNotEnabled()
        vm.executeAction(approved)
        settle()
        gate.complete(Unit)
        settle()
        assertEquals(listOf("act-1"), repo.executeCalls)
        composeRule.onAllNodesWithTag("personal_execute_action_act-1").assertCountEquals(0)

        scrollToTag("personal_reconcile_action_act-1")
        composeRule.onNodeWithTag("personal_reconcile_action_act-1").performClick()
        settle()
        assertEquals("아직 외부 결과를 확정하지 못했습니다. 잠시 후 다시 확인해 주세요.", vm.state.value.error)
        scrollToTag("personal_reconcile_action_act-1")
        composeRule.onNodeWithTag("personal_reconcile_action_act-1").performClick()
        settle()
        assertEquals(listOf("act-1", "act-1"), repo.reconcileCalls)
        assertEquals(PersonalActionState.SUCCEEDED, vm.state.value.actions.single().effectiveState)
        assertNull(vm.state.value.error)
        composeRule.onAllNodesWithTag("personal_reconcile_action_act-1").assertCountEquals(0)
        assertEquals(listOf("act-1"), repo.executeCalls)
    }

    @Test
    fun refusedAndOfflineExecutionReloadTheActionAndShowTheReason() {
        val approved = approvedAction()
        val repo = FakePersonalAssistRepository().apply {
            actions = listOf(approved)
            executeResult = PersonalAssistResult.Forbidden("estop_active", "전체 봇 멈춤이 켜져 있습니다.")
        }
        val vm = showActions(repo)
        vm.executeAction(approved)
        settle()
        assertEquals("전체 봇 멈춤이 켜져 있습니다.", vm.state.value.error)
        scrollToTag("personal_execute_action_act-1")
        composeRule.onNodeWithTag("personal_execute_action_act-1").assertIsEnabled()

        repo.executeResult = PersonalAssistResult.Offline("호스트에 연결할 수 없습니다.")
        repo.actions = listOf(approved.copy(rawState = "claimed", effectiveState = PersonalActionState.CLAIMED))
        vm.executeAction(approved)
        settle()
        assertTrue(vm.state.value.error.orEmpty().contains("처리됐을 수 있으니"))
        assertEquals(PersonalActionState.CLAIMED, vm.state.value.actions.single().effectiveState)
        composeRule.onAllNodesWithTag("personal_execute_action_act-1").assertCountEquals(0)
    }

    @Test
    fun readonlyScopeAndExpiredApprovalCannotExecuteOrReconcile() {
        val approved = approvedAction()
        val repo = FakePersonalAssistRepository().apply {
            scope = MobileScope.MOBILE_READONLY.wire
            actions = listOf(approved)
        }
        val vm = showActions(repo)
        composeRule.onAllNodesWithTag("personal_execute_action_act-1").assertCountEquals(0)
        vm.executeAction(approved)
        vm.reconcileAction(approved.copy(effectiveState = PersonalActionState.OUTCOME_UNCERTAIN))
        settle()

        repo.scope = MobileScope.MOBILE_STANDARD.wire
        vm.refreshAll()
        settle()
        scrollToTag("personal_execute_action_act-1")
        composeRule.onNodeWithTag("personal_execute_action_act-1").assertIsEnabled()
        vm.executeAction(approved.copy(expiresAtEpochMs = 1L))
        vm.reconcileAction(approved)
        settle()
        assertEquals(emptyList<String>(), repo.executeCalls)
        assertEquals(emptyList<String>(), repo.reconcileCalls)
    }

    @Test
    fun leavingTheAppBeforeTheRequestLeavesCancelsItAndTheActionStillRunsOnceLater() {
        val approved = approvedAction()
        val gate = CompletableDeferred<Unit>()
        val repo = FakePersonalAssistRepository().apply {
            actions = listOf(approved)
            executeGate = gate
        }
        val vm = showActions(repo)
        vm.executeAction(approved)
        settle()
        vm.onAppBackgrounded()
        settle()
        gate.complete(Unit)
        settle()
        assertEquals(listOf("act-1"), repo.executeCalls)
        assertEquals(emptyList<String>(), repo.executeRequests)
        assertEquals(emptySet<String>(), vm.state.value.busyActionIds)

        vm.refreshAll()
        settle()
        vm.executeAction(approved)
        settle()
        assertEquals(listOf("act-1"), repo.executeRequests)
    }

    @Test
    fun losingTheCalendarPermissionDuringAnExecutionReleasesAndReloadsTheAction() {
        val approved = approvedAction()
        val calendar = FakeCalendarProvider()
        val repo = FakePersonalAssistRepository().apply {
            actions = listOf(approved)
            executeGate = CompletableDeferred()
        }
        val vm = PersonalAssistantViewModel(repo, calendar, FakeContactReader()).apply { ioDispatcher = testDispatcher }
        val revocations = listOf(
            { vm.onCalendarPermissionResult(granted = false) },
            {
                calendar.readResult = CalendarBusyReadResult.Unavailable(DevicePermissionStatus.GRANTED_THEN_REVOKED)
                vm.prepareCalendarConsentPreview(sampleCalendarRequest())
            },
        )
        revocations.forEach { revoke ->
            repo.actions = listOf(approved)
            vm.onCalendarPermissionResult(granted = true)
            vm.refreshAll()
            settle()
            vm.executeAction(approved)
            settle()
            assertEquals(setOf("act-1"), vm.state.value.busyActionIds)
            repo.actions = listOf(approved.copy(rawState = "claimed", effectiveState = PersonalActionState.CLAIMED))
            revoke()
            settle()
            assertEquals(emptySet<String>(), vm.state.value.busyActionIds)
            assertEquals(PersonalActionState.CLAIMED, vm.state.value.actions.single().effectiveState)
        }
        assertEquals(emptyList<String>(), repo.executeRequests)
    }

    @Test
    fun aResultThatIsStillRunningPointsToRefreshInsteadOfTheMissingResultCheck() {
        val approved = approvedAction()
        val claimed = approved.copy(rawState = "claimed", effectiveState = PersonalActionState.CLAIMED)
        val repo = FakePersonalAssistRepository().apply {
            actions = listOf(approved)
            executeResult = PersonalAssistResult.Success(claimed)
        }
        val vm = showActions(repo)
        vm.executeAction(approved)
        settle()
        val error = vm.state.value.error.orEmpty()
        assertTrue(error, "새로고침" in error)
        assertFalse(error, "실행 결과 확인" in error)
        composeRule.onAllNodesWithTag("personal_reconcile_action_act-1").assertCountEquals(0)
    }

    @Test
    fun aGlobalStopDisablesExecutionAtOnceAndItsReleaseEnablesItAgain() {
        val approved = approvedAction()
        val repo = FakePersonalAssistRepository().apply { actions = listOf(approved) }
        val vm = showActions(repo)
        vm.onScreenVisible()
        settle()
        scrollToTag("personal_execute_action_act-1")
        composeRule.onNodeWithTag("personal_execute_action_act-1").assertIsEnabled()

        repo.estop = true
        repo.overviewGate = CompletableDeferred()
        vm.onEstopChanged(true)
        composeRule.waitForIdle()
        composeRule.onNodeWithTag("personal_execute_action_act-1").assertIsNotEnabled()
        scrollToTag("personal_action_blocked_act-1")
        composeRule.onNodeWithTag("personal_action_blocked_act-1").assertIsDisplayed()
        vm.executeAction(approved)
        settle()
        assertEquals(emptyList<String>(), repo.executeCalls)

        repo.estop = false
        repo.overviewGate = null
        vm.onEstopChanged(false)
        settle()
        scrollToTag("personal_execute_action_act-1")
        composeRule.onNodeWithTag("personal_execute_action_act-1").assertIsEnabled()
        vm.onScreenHidden()
        settle()
    }

    @Test
    fun eachOutcomeHasItsOwnTitleAndNoInternalValue() {
        val titles = mapOf(
            PersonalActionState.SUCCEEDED to "처리 완료",
            PersonalActionState.APPROVED_AWAITING_EXECUTE to "승인됨 · 실행 전",
            PersonalActionState.CLAIMED to "실행 중",
            PersonalActionState.OUTCOME_UNCERTAIN to "결과 확인 필요",
            PersonalActionState.FAILED_CONFIRMED to "실행 실패",
            PersonalActionState.REVOKED to "철회됨",
            PersonalActionState.REJECTED to "거절됨",
            PersonalActionState.EXPIRED to "시간 만료",
        )
        val outcome = approvedAction().copy(
            approvedDevice = "mobile:7f3c2a10-5b1e-4f0e-9c55-1de0a7a3b111",
            outcomeCode = "response_lost",
            accountId = "",
        )
        val repo = FakePersonalAssistRepository().apply { actions = listOf(outcome) }
        val vm = showActions(repo)
        titles.forEach { (state, title) ->
            repo.actions = listOf(outcome.copy(effectiveState = state))
            vm.refreshAll()
            settle()
            scrollToTag("personal_action_resolved_act-1")
            val notice = hasAnyAncestor(hasTestTag("personal_action_resolved_act-1"))
            composeRule.onNode(hasText(title) and notice).assertExists()
            composeRule.onNode(hasText("승인한 기기: 휴대폰", substring = true) and notice).assertExists()
            composeRule.onNode(hasText("응답을 받지 못했습니다", substring = true) and notice).assertExists()
            val completed = composeRule.onAllNodes(hasText("처리 완료") and notice).fetchSemanticsNodes().size
            assertEquals(state.name, if (state == PersonalActionState.SUCCEEDED) 1 else 0, completed)
        }
        listOf("7f3c2a10", "response_lost", "bot-pa", "conn-1", "PA13", "mobile:").forEach { raw ->
            composeRule.onAllNodesWithText(raw, substring = true).assertCountEquals(0)
        }
        composeRule.onAllNodesWithText("업무 메일").onFirst().assertExists()
        scrollToTag("personal_web_handoff_card")
        composeRule.onAllNodesWithText("PA12", substring = true).assertCountEquals(0)
        composeRule.onNodeWithTag("personal_assistant_screen").performScrollToIndex(0)
        composeRule.onAllNodesWithText(MobileScope.MOBILE_STANDARD.wire, substring = true).assertCountEquals(0)
    }

    @Test
    fun aRefusedExecutionThatEndsTheApprovalAsksForANewApprovalNextToTheAction() {
        val approved = approvedAction()
        val repo = FakePersonalAssistRepository().apply {
            actions = listOf(approved)
            executeResult = PersonalAssistResult.Failure("외부 서비스에 연결하지 못했습니다.")
        }
        val vm = showActions(repo)
        repo.actions = listOf(approved.copy(rawState = "failed", effectiveState = PersonalActionState.FAILED_CONFIRMED))
        scrollToTag("personal_execute_action_act-1")
        composeRule.onNodeWithTag("personal_execute_action_act-1").performClick()
        settle()
        scrollToTag("personal_action_feedback_act-1")
        val feedback = hasAnyAncestor(hasTestTag("personal_action_feedback_act-1"))
        composeRule.onNode(hasText("새로 승인해 주세요", substring = true) and feedback).assertIsDisplayed()
        assertFalse(vm.state.value.error.orEmpty().contains("잠시 후"))
        composeRule.onAllNodesWithTag("personal_execute_action_act-1").assertCountEquals(0)
    }

    @Test
    fun rejectingShowsItsResultNextToTheAction() {
        val pending = sampleAction()
        val repo = FakePersonalAssistRepository().apply { actions = listOf(pending) }
        val vm = showActions(repo)
        vm.rejectAction(pending)
        settle()
        scrollToTag("personal_action_feedback_act-1")
        composeRule.onNode(
            hasText("외부 작업을 거절했습니다.") and hasAnyAncestor(hasTestTag("personal_action_feedback_act-1")),
        ).assertIsDisplayed()
        vm.onDeviceDisconnected()
        settle()
        assertEquals(emptyMap<String, Any>(), vm.state.value.actionFeedback)
    }

    @Test
    fun reconnectingShowsCheckingInsteadOfOfflineAndThenTheRealPermission() {
        val repo = FakePersonalAssistRepository().apply { offline = true }
        val vm = showActions(repo)
        scrollToTag("personal_permissions_card")
        composeRule.onAllNodesWithText(DevicePermissionStatus.OFFLINE.labelKo).assertCountEquals(2)

        val gate = CompletableDeferred<Unit>()
        repo.offline = false
        repo.overviewGate = gate
        vm.refreshAll()
        settle()
        composeRule.onAllNodesWithText("연결 확인 중").assertCountEquals(2)
        composeRule.onAllNodesWithText(DevicePermissionStatus.OFFLINE.labelKo).assertCountEquals(0)

        gate.complete(Unit)
        settle()
        assertEquals(DevicePermissionStatus.GRANTED, vm.state.value.calendarPermissionStatus)
        assertEquals(DevicePermissionStatus.EMPTY_NO_TARGET, vm.state.value.contactPermissionStatus)
        composeRule.onAllNodesWithText(DevicePermissionStatus.OFFLINE.labelKo).assertCountEquals(0)
    }

    @Test
    @Config(sdk = [34], qualifiers = "w360dp-h2000dp-xhdpi")
    fun webHandoffCardAndRequestFollowServerCapabilityFlag() {
        val repo = FakePersonalAssistRepository().apply {
            capabilities = PersonalAssistCapabilities.UNVERIFIED
            handoffResult = PersonalAssistResult.Offline("호스트에 연결할 수 없습니다.")
        }
        val vm = PersonalAssistantViewModel(repo, FakeCalendarProvider(), FakeContactReader()).apply {
            ioDispatcher = testDispatcher
        }
        composeRule.setContent {
            val state by vm.state.collectAsState()
            AgentFlowTheme {
                PersonalAssistantScreen(
                    state = state,
                    onRefresh = vm::refreshAll,
                    onCalendarPermissionResult = {},
                    onToggleCalendar = {},
                    onPrepareCalendarPreview = {},
                    onPrepareContactPreview = { _, _ -> },
                    onConfirmShareConsent = {},
                    onCancelConsentPreview = {},
                    onDenyDeviceQuery = {},
                    onRequestBiometricForAction = {},
                    onRejectAction = {},
                    onExecuteAction = {},
                    onReconcileAction = {},
                    onWebHandoffSessionInputChange = vm::updateWebHandoffSessionInput,
                    onRefreshWebHandoffStatus = { vm.refreshWebHandoffStatus() },
                    onBack = {},
                )
            }
        }
        settle()
        composeRule.onAllNodesWithTag("personal_web_handoff_card").assertCountEquals(0)
        composeRule.onAllNodesWithText("웹 로그인 인계 상태").assertCountEquals(0)
        composeRule.onAllNodesWithText("소유자 컴퓨터 화면에서 계속").assertCountEquals(0)

        vm.refreshAll()
        settle()
        vm.refreshWebHandoffStatus("ws-1")
        settle()
        assertEquals(0, repo.handoffCalls)
        assertEquals(PersonalWebHandoffState.UNAVAILABLE, vm.state.value.webHandoffStatus.state)
        assertNull(vm.state.value.notice)
        composeRule.onAllNodesWithTag("personal_web_handoff_card").assertCountEquals(0)

        repo.capabilities = PersonalAssistCapabilities(
            verified = true,
            connectorRead = true,
            webRead = true,
            webHandoff = false,
            deviceQuery = true,
            action = true,
        )
        vm.refreshAll()
        settle()
        vm.refreshWebHandoffStatus("ws-1")
        settle()
        assertEquals(0, repo.handoffCalls)
        composeRule.onAllNodesWithTag("personal_web_handoff_card").assertCountEquals(0)
        composeRule.onAllNodesWithText("소유자 컴퓨터 화면에서 계속").assertCountEquals(0)

        repo.capabilities = repo.capabilities.copy(webHandoff = true)
        vm.refreshAll()
        settle()
        composeRule.onNodeWithTag("personal_web_handoff_card").assertIsDisplayed()
        composeRule.onNodeWithTag("personal_web_handoff_guidance").assertIsDisplayed()

        vm.updateWebHandoffSessionInput("ws-1")
        vm.refreshWebHandoffStatus()
        settle()
        assertEquals(1, repo.handoffCalls)
        assertEquals("ws-1", vm.state.value.webHandoffSessionInput)
        assertEquals(PersonalWebHandoffState.UNAVAILABLE, vm.state.value.webHandoffStatus.state)
        assertEquals("호스트에 연결할 수 없습니다.", vm.state.value.webHandoffStatus.guidance)
        composeRule.onNode(
            hasText("호스트에 연결할 수 없습니다.") and hasAnyAncestor(hasTestTag("personal_web_handoff_guidance")),
        ).assertIsDisplayed()

        repo.capabilities = repo.capabilities.copy(webHandoff = false)
        vm.refreshAll()
        settle()
        vm.refreshWebHandoffStatus()
        settle()
        assertEquals(1, repo.handoffCalls)
        assertEquals("ws-1", vm.state.value.webHandoffSessionInput)
        assertEquals(PersonalWebHandoffState.UNAVAILABLE, vm.state.value.webHandoffStatus.state)
        composeRule.onAllNodesWithTag("personal_web_handoff_card").assertCountEquals(0)
        composeRule.onAllNodesWithText("소유자 컴퓨터 화면에서 계속").assertCountEquals(0)

        repo.capabilities = repo.capabilities.copy(webHandoff = true)
        vm.refreshAll()
        settle()
        assertEquals(PersonalWebHandoffState.OWNER_HOST_REQUIRED, vm.state.value.webHandoffStatus.state)
        assertEquals(
            PersonalAccessPolicy.OWNER_HOST_HANDOFF_GUIDANCE,
            vm.state.value.webHandoffStatus.guidance,
        )
        composeRule.onNodeWithTag("personal_web_handoff_card").assertIsDisplayed()

        repo.handoffResult = PersonalAssistResult.Offline("연결이 끊겼습니다.")
        vm.refreshWebHandoffStatus()
        settle()
        assertEquals(PersonalWebHandoffState.UNAVAILABLE, vm.state.value.webHandoffStatus.state)
        repo.offline = true
        vm.refreshAll()
        settle()
        assertFalse(vm.state.value.connected)
        repo.offline = false
        vm.refreshAll()
        settle()
        assertTrue(vm.state.value.connected)
        assertEquals(PersonalWebHandoffState.OWNER_HOST_REQUIRED, vm.state.value.webHandoffStatus.state)
        assertEquals(
            PersonalAccessPolicy.OWNER_HOST_HANDOFF_GUIDANCE,
            vm.state.value.webHandoffStatus.guidance,
        )
    }

    @Test
    @GraphicsMode(GraphicsMode.Mode.NATIVE)
    @Config(sdk = [34], qualifiers = "w320dp-h1800dp-xhdpi")
    fun captureWebHandoffCardLightAndDark320() {
        val outDir = File("build/reports/screenshots/pr-3465")
        outDir.mkdirs()
        var dark by mutableStateOf(false)
        var hostView: View? = null
        val state = PersonalAssistantUiState(
            loading = false,
            connected = true,
            capabilities = PersonalAssistCapabilities(
                verified = true,
                connectorRead = true,
                webRead = true,
                webHandoff = true,
                deviceQuery = true,
                action = true,
            ),
            webHandoffStatus = PersonalAccessPolicy.defaultMobileHandoffStatus(
                PersonalAssistCapabilities(
                    verified = true,
                    connectorRead = true,
                    webRead = true,
                    webHandoff = true,
                    deviceQuery = true,
                    action = true,
                ),
            ),
        )
        composeRule.setContent {
            hostView = LocalView.current
            AgentFlowTheme(darkTheme = dark) {
                Box(Modifier.width(320.dp)) {
                    PersonalAssistantScreen(
                        state = state,
                        onRefresh = {},
                        onCalendarPermissionResult = {},
                        onToggleCalendar = {},
                        onPrepareCalendarPreview = {},
                        onPrepareContactPreview = { _, _ -> },
                        onConfirmShareConsent = {},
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
        }
        listOf(false to "light", true to "dark").forEach { (isDark, label) ->
            composeRule.runOnIdle { dark = isDark }
            composeRule.waitForIdle()
            composeRule.onNode(hasTestTag("personal_web_handoff_card")).assertIsDisplayed()
            composeRule.waitForIdle()
            val bitmap = composeRule.runOnIdle {
                val view = requireNotNull(hostView)
                val w = view.width.takeIf { it > 0 } ?: view.measuredWidth
                val h = view.height.takeIf { it > 0 } ?: view.measuredHeight
                Bitmap.createBitmap(w, h, Bitmap.Config.ARGB_8888).also { view.draw(Canvas(it)) }
            }
            FileOutputStream(File(outDir, "personal-web-handoff-$label-320.png")).use {
                assertTrue(bitmap.compress(Bitmap.CompressFormat.PNG, 100, it))
            }
            bitmap.recycle()
        }
    }
}
