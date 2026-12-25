package com.agentflow.mobile

import com.agentflow.mobile.core.model.AfExitCode
import com.agentflow.mobile.core.model.ApprovalDecision
import com.agentflow.mobile.core.model.ApprovalFeedState
import com.agentflow.mobile.core.model.ApprovalOutcome
import com.agentflow.mobile.core.model.ApprovalScopeChoice
import com.agentflow.mobile.core.model.BotApprovalItem
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.OutboundSendPhase
import com.agentflow.mobile.core.model.OutboundSendResult
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.core.model.toSessionKey
import com.agentflow.mobile.domain.approval.ApprovalDispatchLedger
import com.agentflow.mobile.domain.approval.ApprovalFeedStateStore
import com.agentflow.mobile.domain.approval.ApproveOutboundSendUseCase
import com.agentflow.mobile.domain.approval.OutboundSendRepository
import com.agentflow.mobile.domain.mvi.InboxUiEffect
import com.agentflow.mobile.domain.mvi.InboxUiIntent
import com.agentflow.mobile.domain.repository.ApprovalRepository
import com.agentflow.mobile.domain.repository.SessionExpiry
import com.agentflow.mobile.domain.usecase.ResolveApprovalUseCase
import com.agentflow.mobile.viewmodel.InboxViewModel
import java.io.IOException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.launch
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.advanceTimeBy
import kotlinx.coroutines.test.resetMain
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import kotlinx.coroutines.test.setMain
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test

@OptIn(ExperimentalCoroutinesApi::class)
class OutboundSendViewModelTest {
    private val mainDispatcher = StandardTestDispatcher()
    private val host = HostProfile(
        id = "desk",
        displayName = "desk",
        baseUrl = "https://desk.tail9f.ts.net",
        transportKind = TailscaleTransportKind.TAILSCALE_MAGIC_DNS,
        isActive = true,
        pairedAtEpochMs = 1L,
    )
    private val hosts = InMemoryHostRepository(listOf(host))
    private val feed = ApprovalFeedStateStore()
    private val calls = mutableListOf<String>()
    private var approval: suspend (ApprovalDecision) -> Result<ApprovalOutcome> = { Result.success(outcome(it, accepted = true)) }
    private var send: suspend () -> OutboundSendResult = { OutboundSendResult.Sent() }
    private var now: Long? = null
    private var approvedUnsent: Boolean? = true

    @Before
    fun setUp() = Dispatchers.setMain(mainDispatcher)

    @After
    fun tearDown() = Dispatchers.resetMain()

    private fun outcome(decision: ApprovalDecision, accepted: Boolean, code: String? = null) = ApprovalOutcome(
        approvalId = decision.approvalId,
        accepted = accepted,
        exitCode = if (accepted) AfExitCode.OK else AfExitCode.REFUSED,
        awaitingSnapshot = accepted,
        detail = code ?: "접수됨",
        errorCode = code,
    )

    private fun TestScope.viewModel(item: BotApprovalItem): InboxViewModel {
        val approvals = object : ApprovalRepository {
            override suspend fun resolveApproval(decision: ApprovalDecision): Result<ApprovalOutcome> {
                calls += "approve"
                return approval(decision)
            }
        }
        val sender = object : OutboundSendRepository {
            override suspend fun send(host: HostProfile, item: BotApprovalItem): OutboundSendResult {
                calls += "send"
                return this@OutboundSendViewModelTest.send()
            }

            override suspend fun isApprovedAndUnsent(host: HostProfile, item: BotApprovalItem): Boolean? {
                calls += "reread"
                return approvedUnsent
            }
        }
        val resolve = ResolveApprovalUseCase(approvals)
        val vm = InboxViewModel(
            resolveApproval = resolve,
            approvalFeedStore = feed,
            dispatchLedger = ApprovalDispatchLedger(),
            hostRepository = hosts,
            sessionExpiry = SessionExpiry(),
            approveOutboundSend = ApproveOutboundSendUseCase(resolve, sender),
            clockMs = { now ?: item.createdAtEpochMs },
        )
        show(vm, item)
        return vm
    }

    private fun TestScope.show(vm: InboxViewModel, vararg items: BotApprovalItem) {
        feed.record(host.toSessionKey(), feed.nextGeneration(), ApprovalFeedState.Loaded(items.toList()))
        vm.setApprovals(items.toList())
        runCurrent()
    }

    private fun InboxViewModel.approve(item: BotApprovalItem) =
        dispatch(InboxUiIntent.RequestDecision(item, ApprovalScopeChoice.ONCE))

    private fun InboxViewModel.card() = state.value.outboundSends["send-1"]

    @Test
    fun aDoubleTapApprovesOnceAndSendsOnce() = runTest(mainDispatcher) {
        val item = outboundSendItem()
        val vm = viewModel(item)
        vm.approve(item)
        vm.approve(item)
        assertEquals(OutboundSendPhase.Approving, vm.card()?.phase)
        runCurrent()
        vm.approve(item)
        runCurrent()
        assertEquals(listOf("approve", "send"), calls)
        assertEquals(OutboundSendResult.Sent(), vm.card()?.result)
        assertTrue(vm.state.value.pendingApprovalIds.isEmpty())
    }

    @Test
    fun anAnswerThatTakesMoreThanAMinuteKeepsShowingTheSend() = runTest(mainDispatcher) {
        send = {
            delay(95_000)
            OutboundSendResult.Sent("2026-12-23T03:40:12.120Z")
        }
        val item = outboundSendItem()
        val vm = viewModel(item)
        vm.approve(item)
        runCurrent()
        assertEquals(OutboundSendPhase.Sending, vm.card()?.phase)
        advanceTimeBy(90_000)
        show(vm)
        assertEquals(OutboundSendPhase.Sending, vm.card()?.phase)
        assertTrue("send-1" in vm.state.value.pendingApprovalIds)
        advanceTimeBy(5_001)
        assertEquals(OutboundSendResult.Sent("2026-12-23T03:40:12.120Z"), vm.card()?.result)
        assertEquals(listOf("approve", "send"), calls)
    }

    @Test
    fun anUnknownResultIsAskedForOnlyOnce() = runTest(mainDispatcher) {
        send = { OutboundSendResult.Unknown("Request timed out") }
        val item = outboundSendItem()
        val vm = viewModel(item)
        vm.approve(item)
        runCurrent()
        show(vm, item)
        vm.approve(item)
        vm.dispatch(InboxUiIntent.CheckOutboundSend("send-1"))
        vm.dispatch(InboxUiIntent.OpenOutboundSendRetry("send-1"))
        advanceTimeBy(600_000)
        assertEquals(listOf("approve", "send"), calls)
        assertEquals(OutboundSendResult.Unknown("Request timed out"), vm.card()?.result)
    }

    @Test
    fun noAnswerAfterApprovalIsNeverShownAsSentAndCanBeCheckedAgain() = runTest(mainDispatcher) {
        send = { OutboundSendResult.Unanswered }
        val item = outboundSendItem()
        val vm = viewModel(item)
        vm.approve(item)
        runCurrent()
        assertEquals(OutboundSendResult.Unanswered, vm.card()?.result)
        assertEquals(true, vm.card()?.approved)
        send = { OutboundSendResult.Sent() }
        vm.dispatch(InboxUiIntent.CheckOutboundSend("send-1"))
        vm.dispatch(InboxUiIntent.CheckOutboundSend("send-1"))
        assertEquals(OutboundSendPhase.Sending, vm.card()?.phase)
        runCurrent()
        assertEquals(OutboundSendResult.Sent(), vm.card()?.result)
        assertEquals(listOf("approve", "send", "send"), calls)
    }

    @Test
    fun aDroppedApprovalIsNotSentAndTheReturnedApprovedCardOnlySends() = runTest(mainDispatcher) {
        approval = { Result.failure(IOException("offline")) }
        val item = outboundSendItem()
        val vm = viewModel(item)
        vm.approve(item)
        runCurrent()
        assertEquals(listOf("approve"), calls)
        assertTrue(vm.card()?.result is OutboundSendResult.Refused)
        assertEquals(false, vm.card()?.approved)

        val approved = outboundSendItem(awaitingSend = true)
        show(vm, approved)
        assertEquals(listOf("approve"), calls)
        vm.approve(approved)
        runCurrent()
        assertEquals(listOf("approve", "send"), calls)
        assertEquals(OutboundSendResult.Sent(), vm.card()?.result)
    }

    @Test
    fun anApprovalThatWasAlreadyGivenGoesOnToTheSend() = runTest(mainDispatcher) {
        approval = { Result.success(outcome(it, accepted = false, code = "approval_not_pending")) }
        val item = outboundSendItem()
        val vm = viewModel(item)
        vm.approve(item)
        runCurrent()
        assertEquals(listOf("approve", "reread", "send"), calls)
        assertEquals(OutboundSendResult.Sent(), vm.card()?.result)
    }

    @Test
    fun aRequestSomeoneElseRefusedIsNotTreatedAsApproved() = runTest(mainDispatcher) {
        approval = { Result.success(outcome(it, accepted = false, code = "approval_not_pending")) }
        approvedUnsent = false
        val item = outboundSendItem()
        val vm = viewModel(item)
        vm.approve(item)
        runCurrent()
        assertEquals(listOf("approve", "reread"), calls)
        assertNull(vm.card())
        assertEquals("approval_not_pending", vm.state.value.lastOutcome?.errorCode)
        assertEquals(InboxUiEffect.RefreshApprovals, vm.effects.first { it == InboxUiEffect.RefreshApprovals })
    }

    @Test
    fun anApprovalThatCannotBeConfirmedIsNotSent() = runTest(mainDispatcher) {
        approval = { Result.success(outcome(it, accepted = false, code = "approval_not_pending")) }
        approvedUnsent = null
        val item = outboundSendItem()
        val vm = viewModel(item)
        vm.approve(item)
        runCurrent()
        assertEquals(listOf("approve", "reread"), calls)
        assertTrue(vm.card()?.result is OutboundSendResult.Refused)
        assertEquals(false, vm.card()?.approved)
    }

    @Test
    fun aRejectionAfterADroppedApprovalLeavesNoSendCard() = runTest(mainDispatcher) {
        approval = { Result.failure(IOException("offline")) }
        val item = outboundSendItem()
        val vm = viewModel(item)
        vm.approve(item)
        runCurrent()
        show(vm, item)
        approval = { Result.success(outcome(it, accepted = true)) }
        vm.dispatch(InboxUiIntent.RequestDecision(item, ApprovalScopeChoice.REJECT))
        runCurrent()
        assertNull(vm.card())
        show(vm)
        assertNull(vm.card())
    }

    @Test
    fun aTerminalConflictOnRejectAfterADroppedApprovalLeavesNoSendCard() = runTest(mainDispatcher) {
        approval = { Result.failure(IOException("offline")) }
        val item = outboundSendItem()
        val vm = viewModel(item)
        vm.approve(item)
        runCurrent()
        show(vm, item)
        approval = { Result.success(outcome(it, accepted = false, code = "approval_not_pending")) }
        vm.dispatch(InboxUiIntent.RequestDecision(item, ApprovalScopeChoice.REJECT))
        runCurrent()
        assertNull(vm.card())
        assertTrue("send-1" in vm.state.value.terminalApprovalIds)
    }

    @Test
    fun aRequestThatLeftTheListUnapprovedTakesItsCardWithIt() = runTest(mainDispatcher) {
        approval = { Result.failure(IOException("offline")) }
        val item = outboundSendItem()
        val vm = viewModel(item)
        vm.approve(item)
        runCurrent()
        show(vm, item)
        assertTrue(vm.card() != null)
        show(vm)
        assertNull(vm.card())
    }

    @Test
    fun sendingTheNewCardForgetsTheFailedOne() = runTest(mainDispatcher) {
        send = { OutboundSendResult.NotSent("channel_not_found", "send-2") }
        val item = outboundSendItem()
        val vm = viewModel(item)
        vm.approve(item)
        runCurrent()
        val next = outboundSendItem("send-2")
        show(vm, next)
        send = { OutboundSendResult.Sent() }
        vm.approve(next)
        runCurrent()
        assertNull(vm.card())
        assertEquals(OutboundSendResult.Sent(), vm.state.value.outboundSends["send-2"]?.result)
    }

    @Test
    fun aRefusalWhileCheckingNeverSaysItWasNotSent() = runTest(mainDispatcher) {
        send = { OutboundSendResult.Unanswered }
        val item = outboundSendItem()
        val vm = viewModel(item)
        vm.approve(item)
        runCurrent()
        send = { OutboundSendResult.Refused("전체 봇 멈춤이 켜져 있어 보내지 않았습니다.") }
        vm.dispatch(InboxUiIntent.CheckOutboundSend("send-1"))
        runCurrent()
        assertEquals(OutboundSendResult.Unanswered, vm.card()?.result)
        send = { OutboundSendResult.Sent() }
        vm.dispatch(InboxUiIntent.CheckOutboundSend("send-1"))
        runCurrent()
        assertEquals(OutboundSendResult.Sent(), vm.card()?.result)
    }

    @Test
    fun aRefusedApprovalKeepsTheExistingRefusal() = runTest(mainDispatcher) {
        approval = { Result.success(outcome(it, accepted = false, code = "approval_expired")) }
        val item = outboundSendItem()
        val vm = viewModel(item)
        vm.approve(item)
        runCurrent()
        assertEquals(listOf("approve"), calls)
        assertNull(vm.card())
        assertEquals("approval_expired", vm.state.value.lastOutcome?.errorCode)
    }

    @Test
    fun sendingAgainOpensTheNewCardWithoutApprovingIt() = runTest(mainDispatcher) {
        send = { OutboundSendResult.NotSent("channel_not_found", "send-2") }
        val item = outboundSendItem()
        val vm = viewModel(item)
        vm.approve(item)
        runCurrent()
        vm.dispatch(InboxUiIntent.OpenOutboundSendRetry("send-1"))
        assertEquals(InboxUiEffect.OpenApproval("send-2"), vm.effects.first { it is InboxUiEffect.OpenApproval })
        assertEquals(listOf("approve", "send"), calls)

        val next = outboundSendItem("send-2")
        show(vm, next)
        assertEquals(listOf("approve", "send"), calls)
        send = { OutboundSendResult.Sent() }
        vm.approve(next)
        runCurrent()
        assertEquals(listOf("approve", "send", "approve", "send"), calls)
    }

    @Test
    fun rejectingASendNeverSends() = runTest(mainDispatcher) {
        val item = outboundSendItem()
        val vm = viewModel(item)
        vm.dispatch(InboxUiIntent.RequestDecision(item, ApprovalScopeChoice.REJECT))
        runCurrent()
        assertEquals(listOf("approve"), calls)
        assertNull(vm.card())
    }

    @Test
    fun aRefusedSendThatLeftTheListIsSentOnceMoreOnlyWhenTapped() = runTest(mainDispatcher) {
        send = { OutboundSendResult.Refused("막혔습니다.") }
        val item = outboundSendItem(awaitingSend = true)
        val vm = viewModel(item)
        vm.approve(item)
        runCurrent()
        now = item.expiresAtEpochMs + 1
        show(vm)
        advanceTimeBy(600_000)
        assertEquals(listOf("send"), calls)

        send = { OutboundSendResult.NotSent("새 요청이 필요해요.") }
        val left = requireNotNull(vm.card()).item
        vm.approve(left)
        vm.approve(left)
        runCurrent()
        assertEquals(listOf("send", "send"), calls)
        assertEquals(OutboundSendResult.NotSent("새 요청이 필요해요."), vm.card()?.result)
    }

    @Test
    fun anOldCopyNeverApprovesOrSendsAChangedRequest() = runTest(mainDispatcher) {
        approval = { Result.failure(IOException("offline")) }
        val item = outboundSendItem()
        val vm = viewModel(item)
        vm.approve(item)
        runCurrent()
        show(vm)
        vm.approve(item)
        runCurrent()
        assertEquals(listOf("approve"), calls)

        show(vm, item.copy(cardId = "card-changed", awaitingSend = true))
        vm.approve(item)
        runCurrent()
        assertEquals(listOf("approve"), calls)
    }

    @Test
    fun anAnswerThatArrivesAfterAConnectionSwitchIsDropped() = runTest(mainDispatcher) {
        send = {
            delay(95_000)
            OutboundSendResult.Sent()
        }
        val item = outboundSendItem()
        val vm = viewModel(item)
        val seen = mutableListOf<InboxUiEffect>()
        backgroundScope.launch { vm.effects.collect { seen += it } }
        vm.approve(item)
        runCurrent()
        hosts.activeProfile.value = host.copy(id = "other", baseUrl = "https://other.tail9f.ts.net", pairedAtEpochMs = 2L)
        runCurrent()
        advanceTimeBy(95_001)
        assertTrue(vm.state.value.outboundSends.isEmpty())
        assertTrue(seen.none { it is InboxUiEffect.ShowMessage })
        assertEquals(listOf("approve", "send"), calls)
    }

    @Test
    fun aViewOnlyPhoneAndAnotherComputerNeverSend() = runTest(mainDispatcher) {
        val item = outboundSendItem()
        val vm = viewModel(item)
        hosts.activeProfile.value = host.copy(scope = "mobile:readonly")
        vm.approve(item)
        runCurrent()
        assertTrue(calls.isEmpty())
        hosts.activeProfile.value = host.copy(id = "other", baseUrl = "https://other.tail9f.ts.net", pairedAtEpochMs = 2L)
        runCurrent()
        assertTrue(vm.state.value.outboundSends.isEmpty())
    }
}
