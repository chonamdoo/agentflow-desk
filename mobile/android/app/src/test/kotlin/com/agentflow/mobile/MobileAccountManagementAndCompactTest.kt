package com.agentflow.mobile

import android.content.Intent
import android.graphics.Bitmap
import android.graphics.Canvas
import android.view.View
import androidx.activity.ComponentActivity
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.assertTextContains
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performTextInput
import com.agentflow.mobile.core.designsystem.components.nara.NaraCompactionPhase
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.AccountFailoverProjection
import com.agentflow.mobile.core.model.AccountFailoverSnapshot
import com.agentflow.mobile.core.model.AccountFailoverUiState
import com.agentflow.mobile.core.model.AccountImpact
import com.agentflow.mobile.core.model.AccountManagementAccess
import com.agentflow.mobile.core.model.BotChatRole
import com.agentflow.mobile.core.model.ChatModelOption
import com.agentflow.mobile.core.model.CompactCommand
import com.agentflow.mobile.core.model.ConfirmHomeProjectRequestInput
import com.agentflow.mobile.core.model.HomeProjectRequestInput
import com.agentflow.mobile.core.model.HomeProjectRequestResult
import com.agentflow.mobile.core.model.HostMode
import com.agentflow.mobile.core.model.HostPreview
import com.agentflow.mobile.core.model.HostProbeResult
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.LoginAttemptState
import com.agentflow.mobile.core.model.LoginInteraction
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.ProjectSessionDetail
import com.agentflow.mobile.core.model.ProjectSessionMessage
import com.agentflow.mobile.core.model.ProjectSessionSummary
import com.agentflow.mobile.core.model.ProviderAccountCapabilities
import com.agentflow.mobile.core.model.ProviderAccountItem
import com.agentflow.mobile.core.model.ProviderDirectory
import com.agentflow.mobile.core.model.ProviderEntry
import com.agentflow.mobile.core.model.ProviderId
import com.agentflow.mobile.core.model.ProviderLoginAttempt
import com.agentflow.mobile.core.model.QueuedSessionMessage
import com.agentflow.mobile.core.model.SessionCompactReceipt
import com.agentflow.mobile.core.model.SessionMessageTurnState
import com.agentflow.mobile.core.model.SessionToolApproval
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.core.model.VpnTransportState
import com.agentflow.mobile.domain.mvi.BriefingUiState
import com.agentflow.mobile.domain.mvi.HomeUiState
import com.agentflow.mobile.domain.repository.AccountManagementRepository
import com.agentflow.mobile.domain.repository.HomeInstructionReceipt
import com.agentflow.mobile.domain.repository.HostConnectionRepository
import com.agentflow.mobile.domain.repository.LoginCallbackRelayRepository
import com.agentflow.mobile.domain.repository.ParityFailureException
import com.agentflow.mobile.domain.repository.QuickInstructionRepository
import com.agentflow.mobile.domain.repository.SessionParityRepository
import com.agentflow.mobile.ui.screens.AccountManagementBinding
import com.agentflow.mobile.ui.screens.BriefingScreen
import com.agentflow.mobile.ui.screens.LoginCallbackRelayField
import com.agentflow.mobile.ui.screens.ManagedAccountsSection
import com.agentflow.mobile.ui.screens.NaraPendingQueueBubble
import com.agentflow.mobile.ui.screens.NaraQueuedMessageItem
import com.agentflow.mobile.ui.screens.ProjectSessionScreen
import com.agentflow.mobile.ui.screens.resolveVisibleCompactionPhase
import com.agentflow.mobile.viewmodel.AccountManagementViewModel
import com.agentflow.mobile.viewmodel.BriefingViewModel
import com.agentflow.mobile.viewmodel.ProjectSessionUiState
import com.agentflow.mobile.viewmodel.ProjectSessionViewModel
import com.agentflow.mobile.viewmodel.SessionCompactionPhase
import java.io.File
import java.io.FileOutputStream
import kotlinx.collections.immutable.persistentListOf
import kotlinx.collections.immutable.persistentMapOf
import kotlinx.collections.immutable.toImmutableList
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.advanceTimeBy
import kotlinx.coroutines.test.advanceUntilIdle
import kotlinx.coroutines.test.resetMain
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import kotlinx.coroutines.test.setMain
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode
import org.robolectric.shadows.ShadowDialog

private val futureProvider = ProviderId("next_provider")

private val refusal = ParityFailureException("forbidden", "계정 관리가 꺼졌어요.", 403)

private fun host(scope: MobileScope = MobileScope.MOBILE_STANDARD) = HostProfile(
    id = "host-acc",
    displayName = "Studio Mac",
    baseUrl = "http://127.0.0.1:19390",
    transportKind = TailscaleTransportKind.TAILSCALE_MAGIC_DNS,
    scope = scope.wire,
    isActive = true,
    pairedAtEpochMs = 500L,
)

private fun directory(supportsCompact: Boolean? = true) = ProviderDirectory(
    persistentListOf(
        ProviderEntry(
            id = futureProvider,
            displayName = "Next Provider",
            accountCapabilities = ProviderAccountCapabilities(
                officialLogin = true,
                identityVerification = true,
                isolatedMultiProfile = true,
                individualLogout = true,
            ),
            supportsCompact = supportsCompact,
        ),
    ),
)

private class FakeAccountRepo : AccountManagementRepository, LoginCallbackRelayRepository {
    val calls = mutableListOf<String>()
    var statusState = LoginAttemptState.AWAITING_USER
    var interaction = LoginInteraction.HOST_BROWSER
    var authorizationUrl: String? = "https://login.example.test/authorize"
    var deviceCode: String? = null
    var startGate: CompletableDeferred<Unit>? = null
    var statusFailure: Throwable? = null
    var impactFailure: Throwable? = null
    var startFailure: Throwable? = null
    var cancelFailure: Throwable? = null

    private fun attempt(accountId: String, state: LoginAttemptState) = ProviderLoginAttempt(
        attemptId = "attempt-1",
        accountId = accountId,
        state = state,
        interaction = interaction,
        verified = state == LoginAttemptState.SUCCEEDED,
        deviceUserCode = deviceCode,
        authorizationUrl = authorizationUrl,
    )

    private fun done(call: String): Result<Unit> {
        calls += call
        return Result.success(Unit)
    }

    override suspend fun createAccount(host: HostProfile, provider: ProviderId, alias: String?) = done("create")
    override suspend fun renameAccount(host: HostProfile, accountId: String, alias: String) = done("rename")
    override suspend fun setAccountEnabled(host: HostProfile, accountId: String, enabled: Boolean) = done("enabled")
    override suspend fun reorderAccounts(host: HostProfile, orderedIds: List<String>) = done("reorder:$orderedIds")
    override suspend fun deleteAccount(host: HostProfile, accountId: String) = done("delete")
    override suspend fun logoutAccount(host: HostProfile, accountId: String) = done("logout")
    override suspend fun probeAccount(host: HostProfile, accountId: String) = done("probe")

    override suspend fun accountImpact(host: HostProfile, accountId: String): Result<AccountImpact> {
        calls += "impact"
        impactFailure?.let { return Result.failure(it) }
        return Result.success(AccountImpact(runningTurns = 1, disconnectSupported = true))
    }

    override suspend fun startLogin(host: HostProfile, accountId: String, requestId: String): Result<ProviderLoginAttempt> {
        calls += "start"
        startGate?.await()
        startFailure?.let { return Result.failure(it) }
        return Result.success(attempt(accountId, LoginAttemptState.AWAITING_USER))
    }

    override suspend fun loginStatus(host: HostProfile, accountId: String, attemptId: String): Result<ProviderLoginAttempt> {
        calls += "status"
        statusFailure?.let { return Result.failure(it) }
        return Result.success(attempt(accountId, statusState))
    }

    override suspend fun cancelLogin(host: HostProfile, accountId: String, attemptId: String): Result<ProviderLoginAttempt> {
        calls += "cancel"
        cancelFailure?.let { return Result.failure(it) }
        return Result.success(attempt(accountId, LoginAttemptState.CANCELLED))
    }

    override suspend fun relay(host: HostProfile, attemptId: String, pasted: String) = done("relay")
}

private class FixedHostRepo(profile: HostProfile) : HostConnectionRepository {
    override val profiles = MutableStateFlow(listOf(profile))
    override val activeProfile = MutableStateFlow<HostProfile?>(profile)
    override val vpnState = MutableStateFlow(VpnTransportState())
    override suspend fun saveAndActivateProfile(profile: HostProfile, bearerToken: String?) = Unit
    override suspend fun switchActiveHost(profileId: String) = requireNotNull(activeProfile.value)
    override suspend fun removeProfile(profileId: String) = Unit
    override suspend fun pairFromPayload(payload: com.agentflow.mobile.core.model.PairingPayload, deviceLabel: String) =
        Result.success(requireNotNull(activeProfile.value))
    override suspend fun probeHost(baseUrl: String, bearerToken: String?) = HostProbeResult(reachable = true)
    override suspend fun activeBearerToken() = "tok"
    override suspend fun signOutActiveDevice() = Result.success(Unit)
    override suspend fun previewHost(baseUrl: String) = HostPreview()
}

private class CompactSessions(
    private val queued: List<QueuedSessionMessage> = emptyList(),
    private val messagesFor: suspend (String) -> List<ProjectSessionMessage> = { emptyList() },
) : TestProjectSessionRepository {
    val queueCalls = mutableListOf<String>()

    override suspend fun sendQueuedMessageNow(sessionId: String, messageId: String): Result<Unit> {
        queueCalls += "send:$messageId"
        return Result.success(Unit)
    }

    override suspend fun cancelQueuedMessage(sessionId: String, messageId: String): Result<Unit> {
        queueCalls += "cancel:$messageId"
        return Result.success(Unit)
    }

    override suspend fun loadSession(sessionId: String): Result<ProjectSessionDetail> = Result.success(
        ProjectSessionDetail(
            session = ProjectSessionSummary(
                sessionId = sessionId,
                projectId = "p",
                title = "t",
                status = "idle",
                provider = futureProvider.wire,
            ),
            messages = messagesFor(sessionId).toImmutableList(),
            queuedMessages = queued.toImmutableList(),
        ),
    )

    override suspend fun sendMessage(sessionId: String, text: String, selection: ChatModelOption?): Result<String> =
        error("compact must not be sent as a message")
}

private class IdleQuickInstructions : QuickInstructionRepository {
    override suspend fun resolveSession(): Result<ProjectSessionSummary> = error("unused")
    override suspend fun loadSession(sessionId: String) = CompactSessions().loadSession(sessionId)
    override suspend fun send(sessionId: String?, text: String, selection: ChatModelOption?): Result<HomeInstructionReceipt> =
        error("compact must not be sent as a message")
    override suspend fun sendHomeProjectRequest(input: HomeProjectRequestInput): Result<HomeProjectRequestResult> =
        error("unused")
    override suspend fun confirmHomeProjectRequest(
        bindingId: String,
        input: ConfirmHomeProjectRequestInput,
    ): Result<HomeProjectRequestResult> = error("unused")
}

private class CompactRecorder : SessionParityRepository {
    val focuses = mutableListOf<String?>()
    var gate: CompletableDeferred<Unit>? = null
    var failure: ParityFailureException? = null

    override suspend fun compactSession(host: HostProfile, sessionId: String, focus: String?): Result<SessionCompactReceipt> {
        focuses += focus
        gate?.await()
        failure?.let { return Result.failure(it) }
        return Result.success(SessionCompactReceipt(ok = true, seq = 1L, sessionId = sessionId, threadId = "th", turnId = null, itemId = null, status = "idle"))
    }

    override suspend fun listToolApprovals(host: HostProfile, sessionId: String, status: String?) =
        Result.success(emptyList<SessionToolApproval>())

    override suspend fun decideToolApproval(
        host: HostProfile,
        sessionId: String,
        approvalId: String,
        decision: String,
        actionHash: String,
        reason: String?,
        nowEpochMs: Long,
    ): Result<SessionToolApproval> = error("unused")

    override suspend fun respondToQuestion(
        host: HostProfile,
        sessionId: String,
        requestId: String,
        answers: Map<String, List<String>>,
    ): Result<Unit> = error("unused")
}

@OptIn(ExperimentalCoroutinesApi::class)
class MobileAccountManagementAndCompactViewModelTest {
    private val dispatcher = StandardTestDispatcher()

    @org.junit.Before
    fun setUp() = Dispatchers.setMain(dispatcher)

    @After
    fun tearDown() = Dispatchers.resetMain()

    @Test
    fun accountCallsStayClosedUnlessStandardScopeAndOwnerOptIn() = runTest(dispatcher) {
        val repo = FakeAccountRepo()
        val vm = AccountManagementViewModel(repo, repo, 10L, 20)

        for ((profile, allows) in listOf(host() to false, host(MobileScope.MOBILE_READONLY) to true)) {
            vm.setAccess(profile, allows)
            vm.startLogin("a1")
            vm.deleteAccount("a1")
            vm.createAccount(futureProvider, "x")
            advanceUntilIdle()
            assertTrue(!vm.state.value.enabled)
        }

        assertEquals(emptyList<String>(), repo.calls)
    }

    @Test
    fun revokingAccessStopsLoginPollingAndDropsTheAuthorizationUrl() = runTest(dispatcher) {
        val repo = FakeAccountRepo()
        val vm = AccountManagementViewModel(repo, repo, 10L, 100)
        vm.setAccess(host(), true)
        vm.startLogin("a1")
        advanceTimeBy(25L)
        runCurrent()
        assertEquals(LoginAttemptState.AWAITING_USER, vm.state.value.login?.state)

        val callsBeforeRevoke = repo.calls.size
        vm.setAccess(host(), false)
        advanceUntilIdle()

        assertNull(vm.state.value.login)
        assertEquals(listOf("cancel"), repo.calls.drop(callsBeforeRevoke))
    }

    @Test
    fun closingBeforeTheStartAnswerStillCancelsTheServerAttemptBeforeTheNextStart() = runTest(dispatcher) {
        val repo = FakeAccountRepo()
        val gate = CompletableDeferred<Unit>()
        repo.startGate = gate
        val vm = AccountManagementViewModel(repo, repo, 10L, 0)
        vm.setAccess(host(), true)
        vm.startLogin("a1")
        runCurrent()
        vm.cancelLogin()
        vm.startLogin("a1")
        runCurrent()
        assertEquals(listOf("start"), repo.calls)

        repo.startGate = null
        gate.complete(Unit)
        advanceUntilIdle()

        assertEquals(listOf("start", "cancel", "start"), repo.calls)
    }

    @Test
    fun aForbiddenAnswerDropsManagementAndTheLoginAddressAtOnce() = runTest(dispatcher) {
        val repo = FakeAccountRepo()
        repo.statusFailure = ParityFailureException("forbidden", "계정 관리가 꺼졌어요.", 403)
        val vm = AccountManagementViewModel(repo, repo, 10L, 100)
        vm.setAccess(host(), true)
        vm.startLogin("a1")
        runCurrent()
        assertEquals(LoginAttemptState.AWAITING_USER, vm.state.value.login?.state)

        advanceUntilIdle()

        assertEquals(false, vm.state.value.enabled)
        assertNull(vm.state.value.login)
        assertNull(vm.state.value.loginAccountId)
        assertEquals(1L, vm.state.value.denials)
        vm.deleteAccount("a1")
        advanceUntilIdle()
        assertEquals(listOf("start", "status"), repo.calls)

        vm.setAccess(host(), true)
        assertTrue(vm.state.value.enabled)
        assertEquals("계정 관리가 꺼졌어요.", vm.state.value.error)
    }

    @Test
    fun aRefusedCancelDropsManagementAndBlocksTheNextAccountCall() = runTest(dispatcher) {
        val repo = FakeAccountRepo()
        repo.cancelFailure = refusal
        val vm = AccountManagementViewModel(repo, repo, 10L, 0)
        vm.setAccess(host(), true)
        vm.startLogin("a1")
        advanceUntilIdle()
        vm.cancelLogin()
        advanceUntilIdle()

        assertEquals(false, vm.state.value.enabled)
        assertEquals(1L, vm.state.value.denials)
        vm.deleteAccount("a1")
        advanceUntilIdle()
        assertEquals(listOf("start", "cancel"), repo.calls)
    }

    @Test
    fun aRefusedStartThatAnswersAfterTheSheetClosedStillDropsManagement() = runTest(dispatcher) {
        val repo = FakeAccountRepo()
        val gate = CompletableDeferred<Unit>()
        repo.startGate = gate
        repo.startFailure = refusal
        val vm = AccountManagementViewModel(repo, repo, 10L, 0)
        vm.setAccess(host(), true)
        vm.startLogin("a1")
        runCurrent()
        vm.cancelLogin()
        gate.complete(Unit)
        advanceUntilIdle()

        assertEquals(false, vm.state.value.enabled)
        assertEquals(1L, vm.state.value.denials)
    }

    @Test
    fun lateRefusalsFromThePreviousComputerAreIgnored() = runTest(dispatcher) {
        val other = host().copy(id = "host-other")
        val repo = FakeAccountRepo()
        val gate = CompletableDeferred<Unit>()
        repo.startGate = gate
        repo.startFailure = refusal
        val vm = AccountManagementViewModel(repo, repo, 10L, 0)
        vm.setAccess(host(), true)
        vm.startLogin("a1")
        runCurrent()
        vm.setAccess(other, true)
        gate.complete(Unit)
        advanceUntilIdle()
        assertEquals(true, vm.state.value.enabled)
        assertEquals(0L, vm.state.value.denials)

        repo.startGate = null
        repo.startFailure = null
        repo.cancelFailure = refusal
        vm.startLogin("a1")
        advanceUntilIdle()
        vm.setAccess(host(), true)
        advanceUntilIdle()
        assertEquals("cancel", repo.calls.last())
        assertEquals(true, vm.state.value.enabled)
        assertEquals(0L, vm.state.value.denials)
    }

    @Test
    fun compactFocusIsCleanedLikeTheServerBeforeTheByteLimit() {
        val atLimit = "a".repeat(510)
        assertEquals("$atLimit b", CompactCommand.focusOf("/compact $atLimit  b"))
        assertEquals("focus", CompactCommand.focusOf("/compact\u00A0focus"))
        assertEquals("ab c d", CompactCommand.focusOf("/compact a\u200Bb\u2028c\u3000\u3000d\u202E\u0007"))
        assertEquals("", CompactCommand.focusOf("/compact \u200B\uDB40\uDC01"))
        assertNull(CompactCommand.focusOf("/compact\u200B focus"))
    }

    @Test
    fun heldAndBehindHeldQueueActionsStayOnThePhone() = runTest(dispatcher) {
        val sessions = CompactSessions(
            listOf(
                QueuedSessionMessage("m1", "멈춘 말", held = true),
                QueuedSessionMessage("m2", "뒤의 말"),
            ),
        )
        val vm = ProjectSessionViewModel(
            repository = sessions,
            hostRepository = FixedHostRepo(host()),
            maxActivePolls = 0,
            idlePollIntervalMs = 3_600_000L,
        )
        try {
            vm.openSession("s1")
            runCurrent()
            vm.sendQueuedNow("m1")
            vm.toggleKeepQueuedAfterTurn("m1")
            vm.cancelQueuedMessage("m1")
            vm.sendQueuedNow("m2")
            vm.toggleKeepQueuedAfterTurn("m2")
            runCurrent()
            assertEquals(emptyList<String>(), sessions.queueCalls)
            assertTrue(vm.state.value.heldQueuedMessageIds.isEmpty())

            vm.cancelQueuedMessage("m2")
            runCurrent()
            assertEquals(listOf("cancel:m2"), sessions.queueCalls)
        } finally {
            vm.closeSession()
        }
    }

    @Test
    fun loginPollsUntilVerifiedSuccessAndAsksForAReload() = runTest(dispatcher) {
        val repo = FakeAccountRepo()
        val vm = AccountManagementViewModel(repo, repo, 10L, 100)
        vm.setAccess(host(), true)
        vm.startLogin("a1")
        runCurrent()
        vm.relayCallback("http://localhost:1455/callback?code=c")
        runCurrent()
        repo.statusState = LoginAttemptState.SUCCEEDED
        advanceUntilIdle()

        assertEquals(listOf("start", "relay", "status"), repo.calls)
        assertEquals(1L, vm.state.value.revision)
        assertNull(vm.state.value.error)
    }

    @Test
    fun authorizationUrlMustBeHttpsWithoutCredentials() {
        assertNull(AccountManagementAccess.openableAuthorizationUrl("http://login.example.test/a"))
        assertNull(AccountManagementAccess.openableAuthorizationUrl("intent://login#Intent;end"))
        assertNull(AccountManagementAccess.openableAuthorizationUrl("https://user@login.example.test/a"))
        assertEquals(
            "https://login.example.test/a",
            AccountManagementAccess.openableAuthorizationUrl("https://login.example.test/a"),
        )
    }

    @Test
    fun compactSendsFocusOnlyWhenAllowedAndKeepsRefusedDrafts() = runTest(dispatcher) {
        val refusals = listOf(
            Triple(host(MobileScope.MOBILE_READONLY), directory(), "/compact 결정") to CompactCommand.READ_ONLY_REFUSAL,
            Triple(host(), directory(supportsCompact = false), "/compact") to CompactCommand.UNSUPPORTED_REFUSAL,
            Triple(host(), directory(supportsCompact = false), "/compact 결정") to CompactCommand.UNSUPPORTED_REFUSAL,
            Triple(host(), directory(supportsCompact = null), "/compact 결정") to CompactCommand.UNSUPPORTED_REFUSAL,
            Triple(host(), ProviderDirectory(), "/compact 결정") to CompactCommand.UNSUPPORTED_REFUSAL,
            Triple(host(), directory(), "/compact ${"가".repeat(171)}") to CompactCommand.FOCUS_TOO_LONG_REFUSAL,
        )
        for ((input, notice) in refusals) {
            val (profile, providers, draft) = input
            val recorder = CompactRecorder()
            val vm = compactViewModel(profile, recorder)
            try {
                vm.openSession("s1")
                runCurrent()
                vm.editInput(draft)
                vm.sendMessage(providers)
                runCurrent()
                assertEquals(notice, vm.state.value.composerNotice)
                assertEquals(draft, vm.state.value.inputText)
                assertEquals(SessionCompactionPhase.IDLE, vm.state.value.compaction.phase)
                assertEquals(emptyList<String?>(), recorder.focuses)
            } finally {
                vm.closeSession()
            }
        }

        val recorder = CompactRecorder()
        val vm = compactViewModel(host(), recorder)
        try {
            vm.openSession("s1")
            runCurrent()
            val focus = "a".repeat(512)
            val gate = CompletableDeferred<Unit>()
            recorder.gate = gate
            vm.editInput("/compact $focus")
            vm.sendMessage(directory())
            runCurrent()
            assertEquals(SessionCompactionPhase.BUSY, vm.state.value.compaction.phase)
            val pending = vm.state.value.compaction
            vm.requestManualCompact(directory(supportsCompact = false))
            assertEquals(pending, vm.state.value.compaction)
            assertEquals("/compact $focus", vm.state.value.inputText)
            assertNull(vm.state.value.composerNotice)
            gate.complete(Unit)
            runCurrent()
            assertEquals(SessionCompactionPhase.DONE, vm.state.value.compaction.phase)
            assertEquals(focus, vm.state.value.compaction.focus)
            assertEquals("", vm.state.value.inputText)
            vm.editInput("/COMPACT")
            vm.sendMessage(directory())
            runCurrent()
            assertEquals(listOf(focus, null), recorder.focuses)
            assertEquals("", vm.state.value.inputText)
            assertEquals(SessionCompactionPhase.DONE, vm.state.value.compaction.phase)
            assertNull(vm.state.value.compaction.focus)
            assertNull(vm.state.value.composerNotice)

            recorder.failure = ParityFailureException("forbidden", "압축 권한이 없습니다.", 403)
            val draft = "/compact  결정  유지 "
            vm.editInput(draft)
            vm.sendMessage(directory())
            runCurrent()
            assertEquals(listOf(focus, null, "결정 유지"), recorder.focuses)
            assertEquals(SessionCompactionPhase.FAILED, vm.state.value.compaction.phase)
            assertEquals("압축 권한이 없습니다.", vm.state.value.compaction.error)
            assertEquals(draft, vm.state.value.inputText)
            assertNull(vm.state.value.composerNotice)

            recorder.failure = null
            vm.retryCompaction(directory(supportsCompact = false))
            runCurrent()
            assertEquals(listOf(focus, null, "결정 유지"), recorder.focuses)
            assertEquals(CompactCommand.UNSUPPORTED_REFUSAL, vm.state.value.compaction.error)
            assertEquals(draft, vm.state.value.inputText)
            val retryGate = CompletableDeferred<Unit>()
            recorder.gate = retryGate
            vm.editInput("다른 요청")
            vm.retryCompaction(directory())
            runCurrent()
            assertEquals(listOf(focus, null, "결정 유지", "결정 유지"), recorder.focuses)
            assertEquals(SessionCompactionPhase.BUSY, vm.state.value.compaction.phase)
            assertEquals("다른 요청", vm.state.value.inputText)
            vm.editInput("이어서 쓸 내용")
            retryGate.complete(Unit)
            runCurrent()
            assertEquals(SessionCompactionPhase.DONE, vm.state.value.compaction.phase)
            assertEquals("이어서 쓸 내용", vm.state.value.inputText)

            vm.sendFollowup("/compact", directory(supportsCompact = false))
            runCurrent()
            assertEquals(CompactCommand.UNSUPPORTED_REFUSAL, vm.state.value.composerNotice)
            assertEquals("/compact", vm.state.value.inputText)
            assertEquals(listOf(focus, null, "결정 유지", "결정 유지"), recorder.focuses)
            vm.sendFollowup("/compact", directory())
            runCurrent()
            assertEquals(listOf(focus, null, "결정 유지", "결정 유지", null), recorder.focuses)
            assertEquals(SessionCompactionPhase.DONE, vm.state.value.compaction.phase)
            assertNull(vm.state.value.composerNotice)
            assertEquals("", vm.state.value.inputText)
        } finally {
            vm.closeSession()
        }
    }

    @Test
    fun compactionDoneAnchorSurvivesSessionSwitchAndClearsOnNewReply() = runTest(dispatcher) {
        val s1Messages = listOf(
            ProjectSessionMessage("s1-m1", BotChatRole.USER, "hello"),
            ProjectSessionMessage("s1-m2", BotChatRole.ASSISTANT, "reply"),
        )
        val messagesBySession = mutableMapOf(
            "s1" to s1Messages + ProjectSessionMessage("s1-q1", BotChatRole.USER, "queued", turnState = SessionMessageTurnState.QUEUED),
            "s2" to listOf(ProjectSessionMessage("s2-m1", BotChatRole.ASSISTANT, "other")),
            "s0" to emptyList(),
        )
        val loadingGate = CompletableDeferred<Unit>()
        val recorder = CompactRecorder()
        val vm = ProjectSessionViewModel(
            repository = CompactSessions(
                messagesFor = { sid ->
                    if (sid == "s3") loadingGate.await()
                    messagesBySession[sid].orEmpty()
                },
            ),
            hostRepository = FixedHostRepo(host()),
            compactRepository = recorder,
            maxActivePolls = 0,
            idlePollIntervalMs = 3_600_000L,
        )
        suspend fun reopen(sessionId: String) {
            vm.openSession("s2")
            runCurrent()
            vm.openSession(sessionId)
            runCurrent()
        }
        suspend fun compactWhileViewingS2(
            sessionId: String,
            expectedAnchor: String?,
            expectedCaptured: Boolean,
            cachedSession: ProjectSessionSummary? = null,
        ) {
            val gate = CompletableDeferred<Unit>()
            recorder.gate = gate
            vm.openSession(sessionId = sessionId, cachedSession = cachedSession)
            runCurrent()
            vm.requestManualCompact(directory())
            runCurrent()
            assertEquals(SessionCompactionPhase.BUSY, vm.state.value.compaction.phase)
            assertEquals(expectedAnchor, vm.state.value.compaction.anchorMessageId)
            assertEquals(expectedCaptured, vm.state.value.compaction.anchorCaptured)
            vm.openSession("s2")
            runCurrent()
            assertEquals(SessionCompactionPhase.IDLE, vm.state.value.compaction.phase)
            gate.complete(Unit)
            runCurrent()
            assertEquals(SessionCompactionPhase.IDLE, vm.state.value.compaction.phase)
        }
        try {
            compactWhileViewingS2("s1", "s1-m2", true)
            vm.openSession("s1")
            runCurrent()
            assertEquals(SessionCompactionPhase.DONE, vm.state.value.compaction.phase)
            assertEquals("s1-m2", vm.state.value.compaction.anchorMessageId)
            assertEquals(NaraCompactionPhase.DONE, resolveVisibleCompactionPhase(vm.state.value, effectiveOffline = false))
            assertEquals(
                NaraCompactionPhase.IDLE,
                resolveVisibleCompactionPhase(vm.state.value.copy(messages = persistentListOf(), isLoading = true), effectiveOffline = false),
            )
            assertEquals(
                NaraCompactionPhase.DONE,
                resolveVisibleCompactionPhase(
                    vm.state.value.copy(
                        messages = (s1Messages + ProjectSessionMessage("s1-c1", BotChatRole.USER, "cancelled", turnState = SessionMessageTurnState.CANCELLED)).toImmutableList(),
                    ),
                    effectiveOffline = false,
                ),
            )
            messagesBySession["s1"] = s1Messages + ProjectSessionMessage("s1-m3", BotChatRole.ASSISTANT, "new reply")
            reopen("s1")
            assertEquals(SessionCompactionPhase.IDLE, vm.state.value.compaction.phase)
            assertEquals(NaraCompactionPhase.IDLE, resolveVisibleCompactionPhase(vm.state.value, effectiveOffline = false))

            compactWhileViewingS2("s0", null, true)
            vm.openSession("s0")
            runCurrent()
            assertEquals(SessionCompactionPhase.DONE, vm.state.value.compaction.phase)
            assertEquals(NaraCompactionPhase.DONE, resolveVisibleCompactionPhase(vm.state.value, effectiveOffline = false))
            messagesBySession["s0"] = listOf(ProjectSessionMessage("s0-first", BotChatRole.ASSISTANT, "first"))
            reopen("s0")
            assertEquals(SessionCompactionPhase.IDLE, vm.state.value.compaction.phase)

            compactWhileViewingS2(
                sessionId = "s3",
                expectedAnchor = null,
                expectedCaptured = false,
                cachedSession = ProjectSessionSummary("s3", "p", "s3", "idle", provider = futureProvider.wire),
            )
            loadingGate.complete(Unit)
            vm.openSession("s3")
            runCurrent()
            assertEquals(SessionCompactionPhase.IDLE, vm.state.value.compaction.phase)
            assertEquals(NaraCompactionPhase.IDLE, resolveVisibleCompactionPhase(vm.state.value, effectiveOffline = false))
        } finally {
            loadingGate.complete(Unit)
            vm.closeSession()
        }
    }

    @Test
    fun homeComposerCompactsTheSessionAndRefusesProjectTargets() = runTest(dispatcher) {
        val recorder = CompactRecorder()
        val vm = BriefingViewModel(quickInstruction = IdleQuickInstructions(), compactRepository = recorder)

        vm.edit("/compact 홈")
        vm.send("s1", emptyList(), host(MobileScope.MOBILE_READONLY), directory())
        assertEquals(CompactCommand.READ_ONLY_REFUSAL, vm.state.value.resultMessage)
        assertEquals("/compact 홈", vm.state.value.input)

        vm.send("s1", emptyList(), host(), directory(), compactLockNotice = "전체 정지 중")
        runCurrent()
        assertEquals("전체 정지 중", vm.state.value.resultMessage)
        assertEquals("/compact 홈", vm.state.value.input)
        assertEquals(emptyList<String?>(), recorder.focuses)

        vm.syncSession(connected = true, snapshotSessionId = "s1")
        runCurrent()
        vm.send("s1", emptyList(), host(), directory(supportsCompact = false))
        runCurrent()
        assertEquals(CompactCommand.UNSUPPORTED_REFUSAL, vm.state.value.resultMessage)
        assertEquals("/compact 홈", vm.state.value.input)
        assertEquals(emptyList<String?>(), recorder.focuses)

        vm.send("s1", emptyList(), host(), directory())
        runCurrent()
        assertEquals(listOf<String?>("홈"), recorder.focuses)
        assertEquals("", vm.state.value.input)
        assertTrue(vm.state.value.draftsByTarget.isEmpty())

        val gate = CompletableDeferred<Unit>()
        recorder.gate = gate
        vm.edit("/compact 늦은 답")
        vm.send("s1", emptyList(), host(), directory())
        runCurrent()
        vm.resetConnection()
        gate.complete(Unit)
        advanceUntilIdle()
        assertNull(vm.state.value.resultMessage)
    }

    private fun compactViewModel(profile: HostProfile, recorder: CompactRecorder) = ProjectSessionViewModel(
        repository = CompactSessions(),
        hostRepository = FixedHostRepo(profile),
        compactRepository = recorder,
        maxActivePolls = 0,
        idlePollIntervalMs = 3_600_000L,
    )
}

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w320dp-h960dp-xhdpi")
@GraphicsMode(GraphicsMode.Mode.NATIVE)
class MobileAccountManagementUiTest {
    @get:Rule
    val compose = createAndroidComposeRule<ComponentActivity>()

    private val outDir = File(
        System.getenv("AF_SCREENSHOT_DIR")?.takeIf { it.isNotBlank() } ?: "build/reports/screenshots/m-acc-02",
    )

    private fun accounts(
        allowManagement: Boolean,
        extra: List<ProviderAccountItem> = emptyList(),
        removed: Set<String> = emptySet(),
    ): AccountFailoverUiState {
        val snapshot = AccountFailoverSnapshot(
            policies = persistentMapOf(),
            accounts = persistentListOf(
                ProviderAccountItem("p1", futureProvider, "p1", "subscription_cli", true, 0, remainingPercent = 82, displayAlias = "업무용으로 쓰는 아주 긴 이름의 계정", defaultDisplayNumber = 1, verificationState = "verified", isolationStatus = "isolated_verified", providerName = "Next Provider"),
                ProviderAccountItem("p2", futureProvider, "계정 2", "subscription_cli", true, 1, defaultDisplayNumber = 2, verificationState = "needs_login", isolationStatus = "isolated_verified", providerName = "Next Provider"),
            ),
            providers = directory(),
        ).let { base -> base.copy(accounts = (base.accounts + extra).filterNot { it.id in removed }.toImmutableList()) }
        return AccountFailoverUiState(
            slices = AccountFailoverProjection.buildSlices(snapshot),
            allowAccountManagement = allowManagement,
        )
    }

    @Test
    fun managementStaysHiddenWithoutOwnerOptInOrOnReadonly() {
        val repo = FakeAccountRepo()
        val vm = AccountManagementViewModel(repo, repo, 10L, 1)
        var allows by mutableStateOf(false)
        var scope by mutableStateOf(MobileScope.MOBILE_STANDARD)
        var dark by mutableStateOf(false)
        var hostView: View? = null
        compose.setContent {
            AgentFlowTheme(darkTheme = dark) {
                hostView = LocalView.current
                vm.setAccess(host(scope), allows)
                val state by vm.state.collectAsState()
                Box(
                    modifier = Modifier
                        .fillMaxSize()
                        .background(AgentFlowTokens.colors.bg)
                        .verticalScroll(rememberScrollState())
                        .padding(AgentFlowSpacing.s3u),
                ) {
                    ManagedAccountsSection(
                        stateProvider = { accounts(allows) },
                        binding = AccountManagementBinding(state, vm),
                        scope = scope.wire,
                        onReload = {},
                        hostName = "Studio Mac",
                        canSwitchConversationAccount = false,
                        onSelectConversationAccount = null,
                    )
                }
            }
        }
        val manage = "connected-account-manage-next_provider-p1"
        compose.onNodeWithTag(manage).assertDoesNotExist()
        compose.onNodeWithTag("mobile-account-management-blocked").assertExists()
        capture("locked-owner-off", { dark = it }) { hostView }

        allows = true
        scope = MobileScope.MOBILE_READONLY
        compose.waitForIdle()
        compose.onNodeWithTag(manage).assertDoesNotExist()
        capture("locked-readonly", { dark = it }) { hostView }

        scope = MobileScope.MOBILE_STANDARD
        compose.waitForIdle()
        compose.onNodeWithTag(manage).assertExists()
    }

    @Test
    fun loginOpensTheSystemBrowserAndCapturesAt320dpLightAndDark() {
        var dark by mutableStateOf(false)
        var hostView: View? = null
        val repo = FakeAccountRepo()
        val vm = AccountManagementViewModel(repo, repo, 600_000L, 1)
        vm.setAccess(host(), true)
        compose.setContent {
            AgentFlowTheme(darkTheme = dark) {
                hostView = LocalView.current
                val state by vm.state.collectAsState()
                Box(
                    modifier = Modifier
                        .fillMaxSize()
                        .background(AgentFlowTokens.colors.bg)
                        .verticalScroll(rememberScrollState())
                        .padding(AgentFlowSpacing.s3u),
                ) {
                    ManagedAccountsSection(
                        stateProvider = { accounts(true) },
                        binding = AccountManagementBinding(state, vm),
                        scope = MobileScope.MOBILE_STANDARD.wire,
                        onReload = {},
                        hostName = "Studio Mac",
                        canSwitchConversationAccount = false,
                        onSelectConversationAccount = null,
                    )
                }
            }
        }
        capture("accounts", { dark = it }) { hostView }

        compose.onNodeWithTag("connected-account-add-next_provider").performScrollTo().performClick()
        capture("account-add", { dark = it }) { ShadowDialog.getLatestDialog()?.window?.decorView }
        compose.onNodeWithContentDescription("닫기").performClick()
        compose.waitForIdle()

        compose.onNodeWithTag("connected-account-manage-next_provider-p2").performScrollTo().performClick()
        capture("manage", { dark = it }) { ShadowDialog.getLatestDialog()?.window?.decorView }
        compose.onNodeWithTag("account-manage-more").performClick()
        capture("manage-more", { dark = it }) { ShadowDialog.getLatestDialog()?.window?.decorView }
        compose.onNodeWithTag("account-manage-rename").performClick()
        capture("rename", { dark = it }) { ShadowDialog.getLatestDialog()?.window?.decorView }
        compose.onNodeWithText("뒤로").performScrollTo().performClick()
        compose.onNodeWithTag("account-manage-delete").performScrollTo().performClick()
        compose.onNodeWithTag("account-removal-confirm").assertIsNotEnabled()
        capture("delete-blocked", { dark = it }) { ShadowDialog.getLatestDialog()?.window?.decorView }
        compose.onNodeWithText("뒤로").performScrollTo().performClick()
        compose.onNodeWithText("뒤로").performScrollTo().performClick()

        compose.onNodeWithTag("account-manage-login").performClick()
        compose.waitForIdle()
        capture("login", { dark = it }) { ShadowDialog.getLatestDialog()?.window?.decorView }
        compose.onNodeWithTag("account-login-open").performScrollTo().performClick()

        val opened = shadowOf(compose.activity).nextStartedActivity
        assertEquals(Intent.ACTION_VIEW, opened.action)
        assertEquals("https://login.example.test/authorize", opened.dataString)
        compose.onNodeWithTag("account-login-cancel").performScrollTo().performClick()
        compose.waitForIdle()
        assertTrue("cancel" in repo.calls)

        repo.deviceCode = "ABCD-EFGH"
        repo.interaction = LoginInteraction.DEVICE_CODE
        compose.onNodeWithTag("account-manage-login").performClick()
        compose.waitForIdle()
        compose.onNodeWithTag("account-login-device-code").assertExists()
        compose.onNodeWithTag("account-login-relay").assertDoesNotExist()
        capture("login-device-code", { dark = it }) { ShadowDialog.getLatestDialog()?.window?.decorView }
    }

    @Test
    fun heldQueueItemsCannotBeSentFromThePhone() {
        var dark by mutableStateOf(false)
        var hostView: View? = null
        var items by mutableStateOf(listOf(NaraQueuedMessageItem("m1", "컴퓨터에서 확인해야 하는 말", held = true)))
        compose.setContent {
            AgentFlowTheme(darkTheme = dark) {
                hostView = LocalView.current
                Box(modifier = Modifier.fillMaxSize().background(AgentFlowTokens.colors.bg).padding(AgentFlowSpacing.s3u)) {
                    NaraPendingQueueBubble(items = items, offline = false, onSendNow = {}, onKeepAfterTurn = {}, onCancel = {})
                }
            }
        }
        compose.onNodeWithTag("nara-queue-send-now").assertIsNotEnabled()
        compose.onNodeWithTag("nara-queue-cancel").assertIsNotEnabled()
        capture("queue-held", { dark = it }) { hostView }

        items = items + NaraQueuedMessageItem("m2", "그 뒤에 쌓인 말")
        compose.waitForIdle()
        compose.onNodeWithTag("nara-queue-send-now").assertIsNotEnabled()
        compose.onNodeWithTag("nara-queue-cancel").assertIsEnabled()
        capture("queue-behind-held", { dark = it }) { hostView }

        compose.onNodeWithTag("nara-queue-open").performClick()
        compose.onNodeWithTag("nara-queue-sheet-send-now-m1").assertIsNotEnabled()
        compose.onNodeWithTag("nara-queue-sheet-cancel-m1").assertIsNotEnabled()
        compose.onNodeWithTag("nara-queue-sheet-send-now-m2").assertIsNotEnabled()
        compose.onNodeWithTag("nara-queue-sheet-cancel-m2").assertIsEnabled()
        capture("queue-sheet-held", { dark = it }) { ShadowDialog.getLatestDialog()?.window?.decorView }
    }

    @Test
    fun compactNoticesAreVisibleInBothComposers() {
        var dark by mutableStateOf(false)
        var home by mutableStateOf(false)
        var hostView: View? = null
        compose.setContent {
            AgentFlowTheme(darkTheme = dark) {
                hostView = LocalView.current
                if (home) {
                    BriefingScreen(
                        home = HomeUiState(activeHost = host()),
                        state = BriefingUiState(sessionId = "s1", resultMessage = CompactCommand.REQUESTED_NOTICE),
                        unreadCount = 0,
                        pendingConfirmCount = 0,
                        estopActive = false,
                        nowMs = 1_000L,
                        onEdit = {},
                        onSend = {},
                        onRetry = {},
                        onOpenSettings = {},
                        onOpenNotifications = {},
                        onOpenHalt = {},
                        onOpenPairing = {},
                        onOpenApprovals = {},
                        activeScope = MobileScope.MOBILE_STANDARD.wire,
                    )
                } else {
                    ProjectSessionScreen(
                        state = ProjectSessionUiState(
                            sessionId = "s1",
                            projectName = "p",
                            session = ProjectSessionSummary(sessionId = "s1", projectId = "p", title = "t", status = "idle"),
                            inputText = "/compact ${"a".repeat(20)}",
                            composerNotice = CompactCommand.UNSUPPORTED_REFUSAL,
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
        compose.onNodeWithTag("compact_notice").assertIsDisplayed()
        capture("compact-session", { dark = it }) { hostView }
        home = true
        compose.waitForIdle()
        compose.onNodeWithTag("compact_notice").assertIsDisplayed()
        capture("compact-home", { dark = it }) { hostView }
    }

    @Test
    fun reorderSendsOnlySubscriptionAccounts() {
        val repo = FakeAccountRepo()
        val vm = AccountManagementViewModel(repo, repo, 600_000L, 1)
        vm.setAccess(host(), true)
        val keyAccount = ProviderAccountItem("k1", futureProvider, "k1", "api_key", true, 0, providerName = "Next Provider")
        compose.setContent {
            AgentFlowTheme {
                val state by vm.state.collectAsState()
                ManagedAccountsSection(
                    stateProvider = { accounts(true, extra = listOf(keyAccount)) },
                    binding = AccountManagementBinding(state, vm),
                    scope = MobileScope.MOBILE_STANDARD.wire,
                    onReload = {},
                    hostName = "Studio Mac",
                    canSwitchConversationAccount = false,
                    onSelectConversationAccount = null,
                )
            }
        }
        compose.onNodeWithTag("connected-account-manage-next_provider-p1").performClick()
        compose.onNodeWithTag("account-manage-more").performClick()
        compose.onNodeWithTag("account-manage-down").performScrollTo().performClick()
        compose.waitForIdle()

        assertEquals(listOf("reorder:[p2, p1]"), repo.calls)
    }

    @Test
    fun sheetsCloseWhenTheAccountDisappearsOrThePermissionIsRefused() {
        val repo = FakeAccountRepo()
        val vm = AccountManagementViewModel(repo, repo, 600_000L, 1)
        vm.setAccess(host(), true)
        var removed by mutableStateOf(emptySet<String>())
        var denied = 0
        compose.setContent {
            AgentFlowTheme {
                val state by vm.state.collectAsState()
                ManagedAccountsSection(
                    stateProvider = { accounts(true, removed = removed) },
                    binding = AccountManagementBinding(state, vm, onDenied = { denied += 1 }),
                    scope = MobileScope.MOBILE_STANDARD.wire,
                    onReload = {},
                    hostName = "Studio Mac",
                    canSwitchConversationAccount = false,
                    onSelectConversationAccount = null,
                )
            }
        }
        compose.onNodeWithTag("connected-account-manage-next_provider-p2").performClick()
        compose.onNodeWithTag("account-manage-login").performClick()
        compose.waitForIdle()
        removed = setOf("p2")
        compose.waitForIdle()
        compose.onNodeWithTag("account-login-status").assertDoesNotExist()
        assertTrue("cancel" in repo.calls)

        repo.impactFailure = ParityFailureException("forbidden", "계정 관리가 꺼졌어요.", 403)
        compose.onNodeWithTag("connected-account-manage-next_provider-p1").performClick()
        compose.onNodeWithTag("account-manage-more").performClick()
        compose.onNodeWithTag("account-manage-delete").performScrollTo().performClick()
        compose.waitForIdle()

        compose.onNodeWithTag("account-removal-confirm").assertDoesNotExist()
        assertEquals(1, denied)
    }

    @Test
    fun pastedCallbackStaysUntilTheComputerAcceptsIt() {
        var notice by mutableStateOf<String?>(null)
        var error by mutableStateOf<String?>(null)
        val sent = mutableListOf<String>()
        compose.setContent {
            AgentFlowTheme {
                LoginCallbackRelayField("attempt-1", false, notice, error, onRelay = { sent += it })
            }
        }
        val input = compose.onNodeWithTag("account-login-relay-input")
        input.performTextInput("state=abc&code=xyz")
        compose.onNodeWithTag("account-login-relay-send").performClick()
        error = "전달하지 못했어요."
        compose.waitForIdle()
        input.assertTextContains("state=abc&code=xyz")

        notice = "전달했어요."
        compose.waitForIdle()
        compose.onNodeWithTag("account-login-relay-send").assertIsNotEnabled()
        assertEquals(listOf("state=abc&code=xyz"), sent)
    }

    private fun capture(name: String, setDark: (Boolean) -> Unit, view: () -> View?) {
        for (dark in listOf(false, true)) {
            setDark(dark)
            compose.waitForIdle()
            compose.runOnIdle {
                val target = requireNotNull(view())
                val bitmap = Bitmap.createBitmap(target.width, target.height, Bitmap.Config.ARGB_8888)
                target.draw(Canvas(bitmap))
                outDir.mkdirs()
                FileOutputStream(File(outDir, "$name-${if (dark) "dark" else "light"}-320.png")).use {
                    assertTrue(bitmap.compress(Bitmap.CompressFormat.PNG, 100, it))
                }
                bitmap.recycle()
            }
        }
        setDark(false)
        compose.waitForIdle()
    }
}
