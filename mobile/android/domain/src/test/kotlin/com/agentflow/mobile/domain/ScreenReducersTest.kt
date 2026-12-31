package com.agentflow.mobile.domain

import com.agentflow.mobile.core.agui.AgUiActivity
import com.agentflow.mobile.core.model.AfExitCode
import com.agentflow.mobile.core.model.ApprovalOutcome
import com.agentflow.mobile.core.model.BotChatRole
import com.agentflow.mobile.core.model.ChatModelOption
import com.agentflow.mobile.core.model.DeskSnapshot
import com.agentflow.mobile.core.model.EstopState
import com.agentflow.mobile.core.model.GenUiGateResult
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.PairingPayload
import com.agentflow.mobile.core.model.PairingSas
import com.agentflow.mobile.core.model.ProjectSessionDetail
import com.agentflow.mobile.core.model.ProjectSessionMessage
import com.agentflow.mobile.core.model.ProjectSessionSummary
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.domain.mvi.ActionButtonReducer
import com.agentflow.mobile.domain.mvi.ActionButtonState
import com.agentflow.mobile.domain.mvi.BriefingReducer
import com.agentflow.mobile.domain.mvi.BriefingUiState
import com.agentflow.mobile.domain.mvi.HomeChatRole
import kotlinx.collections.immutable.persistentListOf
import com.agentflow.mobile.domain.mvi.ConnectionReducer
import com.agentflow.mobile.domain.mvi.ConnectionUiIntent
import com.agentflow.mobile.domain.mvi.ConnectionUiState
import com.agentflow.mobile.domain.mvi.HomeContentState
import com.agentflow.mobile.domain.mvi.HomeUiState
import com.agentflow.mobile.domain.mvi.PairingFailure
import com.agentflow.mobile.domain.mvi.PairingStep
import com.agentflow.mobile.domain.mvi.PendingPairingConfirmation
import com.agentflow.mobile.domain.repository.PairingFailureReason
import com.agentflow.mobile.domain.usecase.GenUiActivityMapper
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.jsonObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class ScreenReducersTest {
    private val payload = PairingPayload(
        primaryBaseUrl = "https://m5-studio.tail8f2.ts.net",
        tailscaleHost = "m5-studio.tail8f2.ts.net",
        lanHost = null,
        pairingCodeOrToken = "7k2-9qd-xxxx",
        environmentId = "env-1",
        scope = "mobile:readonly",
        serverVersion = "1.0.0",
        agUiTemplate = "/api/ag-ui/bots/{botId}/stream",
        transportKind = TailscaleTransportKind.TAILSCALE_MAGIC_DNS,
        isExchangeCode = true,
    )
    private val pending = PendingPairingConfirmation(rawPayload = "afdesk-pair://v1", payload = payload)

    @Test
    fun comparisonCodeIsTheSasOfTheQrFactsNotACodePrefix() {
        val expected = PairingSas.verificationCode("7k2-9qd-xxxx", "https://m5-studio.tail8f2.ts.net", "env-1", "mobile:readonly")
        assertEquals(expected, pending.comparisonCode)
        assertFalse(pending.comparisonCode.orEmpty().startsWith("7K2"))
        assertNull(pending.copy(payload = payload.copy(isExchangeCode = false)).comparisonCode)
    }

    @Test
    fun pairingWalksHostQrScopeRegisterPermissionsDone() {
        var state = ConnectionUiState(pendingPairingConfirmation = pending, pairingStep = PairingStep.HOST_CONFIRM)
        state = ConnectionReducer.reduce(state, ConnectionUiIntent.CodesMatch).state
        assertEquals(PairingStep.QR_SUMMARY, state.pairingStep)
        state = ConnectionReducer.reduce(state, ConnectionUiIntent.ConfirmQrSummary).state
        assertEquals(PairingStep.SCOPE, state.pairingStep)
        val confirm = ConnectionReducer.reduce(state, ConnectionUiIntent.ConfirmPendingPairing)
        assertEquals(PairingStep.REGISTERING, confirm.state.pairingStep)
        assertEquals(1, confirm.effects.size)
        state = ConnectionReducer.reduce(confirm.state, ConnectionUiIntent.PairingSucceeded).state
        assertEquals(PairingStep.PERMISSIONS, state.pairingStep)
        state = ConnectionReducer.reduce(state, ConnectionUiIntent.FinishPairing).state
        assertEquals(PairingStep.DONE, state.pairingStep)
    }

    @Test
    fun scannedPayloadOpensHostConfirmFirst() {
        val state = ConnectionReducer.reduce(
            ConnectionUiState(),
            ConnectionUiIntent.IncomingPairingDeepLink(
                "afdesk-pair://v1?url=https://m5-studio.tail8f2.ts.net&code=7K29QDXXXX&env=e1&scope=mobile:standard",
            ),
        ).state
        assertEquals(PairingStep.HOST_CONFIRM, state.pairingStep)
        assertEquals("mobile:standard", state.pendingPairingConfirmation?.payload?.scope)
    }

    @Test
    fun failedDecisionReleasesThePendingLock() {
        val base = com.agentflow.mobile.domain.mvi.InboxUiState(pendingApprovalIds = setOf("a1", "a2"))
        val next = com.agentflow.mobile.domain.mvi.InboxReducer.reduce(
            base,
            com.agentflow.mobile.domain.mvi.InboxUiIntent.DecisionFailed("a1", "네트워크 오류"),
        )
        assertEquals(setOf("a2"), next.state.pendingApprovalIds)
        assertEquals(1, next.effects.size)
    }

    @Test
    fun differentCodeStopsWithoutCallingTheServer() {
        val result = ConnectionReducer.reduce(
            ConnectionUiState(pendingPairingConfirmation = pending, pairingStep = PairingStep.HOST_CONFIRM),
            ConnectionUiIntent.CodesDiffer,
        )
        assertEquals(PairingStep.FAILED, result.state.pairingStep)
        assertEquals(PairingFailureReason.CODE_MISMATCH, result.state.pairingFailure?.reason)
        assertTrue(result.effects.isEmpty())
        assertNull(result.state.pendingPairingConfirmation)
    }

    @Test
    fun serverFailureReasonSurvivesAndRestartClearsIt() {
        val failed = ConnectionReducer.reduce(
            ConnectionUiState(pairingStep = PairingStep.REGISTERING, isBusy = true),
            ConnectionUiIntent.PairingFailed(PairingFailure(PairingFailureReason.TICKET_EXPIRED, "pairing_code_burned")),
        ).state
        assertEquals(PairingStep.FAILED, failed.pairingStep)
        assertFalse(failed.isBusy)
        assertEquals(PairingFailureReason.TICKET_EXPIRED, failed.pairingFailure?.reason)
        val restarted = ConnectionReducer.reduce(failed, ConnectionUiIntent.RestartPairing).state
        assertEquals(PairingStep.ENTRY, restarted.pairingStep)
        assertNull(restarted.pairingFailure)
    }

    @Test
    fun actionButtonNeverShowsSuccessBeforeTheServerAnswers() {
        var state: ActionButtonState = ActionButtonReducer.submit(ActionButtonState.Idle)
        assertEquals(ActionButtonState.Submitting, state)
        assertEquals(ActionButtonState.Submitting, ActionButtonReducer.submit(state))

        val accepted = ApprovalOutcome("a", true, AfExitCode.OK, true, "접수됨")
        state = ActionButtonReducer.outcome(accepted)
        assertTrue(state is ActionButtonState.Accepted)
        assertEquals(ActionButtonState.Idle, ActionButtonReducer.onSnapshot(state))

        val busy = ApprovalOutcome("a", false, AfExitCode.BUSY, false, "busy · 잠시 후 다시")
        val refused = ActionButtonReducer.outcome(busy) as ActionButtonState.Refused
        assertEquals(AfExitCode.BUSY, refused.exitCode)
        assertEquals(refused, ActionButtonReducer.onSnapshot(refused))
    }

    @Test
    fun briefingSendsOnlyNonBlankInputAndNeverFabricatesFakeReplies() {
        val typed = BriefingReducer.edit(BriefingUiState(), "주간 리포트 만들어 줘")
        assertTrue(BriefingReducer.canSend(typed, "sess-1"))
        assertFalse(BriefingReducer.canSend(typed, null))
        assertFalse(BriefingReducer.canSend(BriefingReducer.edit(typed, "  "), "sess-1"))
        assertFalse(BriefingReducer.canSend(BriefingReducer.sending(typed), "sess-1"))

        val failed = BriefingReducer.failed(typed, "403")
        assertTrue(failed.resultIsError)
        assertFalse(failed.isAwaitingReply)
        assertEquals("주간 리포트 만들어 줘", failed.input)
        assertNull(failed.pendingPrompt)

        val model = ChatModelOption("acc-1", "codex", "gpt-5", "Codex · gpt-5")
        val withModel = BriefingReducer.selectModel(typed, model)
        assertEquals(model, withModel.selectedModel)

        val sending = BriefingReducer.sending(withModel)
        assertEquals("주간 리포트 만들어 줘", sending.pendingPrompt)
        val afterSent = BriefingReducer.sent(sending, "running", resolvedSessionId = "sess-1")
        assertEquals("", afterSent.input)
        assertFalse(afterSent.isSending)
        assertTrue(afterSent.isAwaitingReply)
        assertEquals("주간 리포트 만들어 줘", afterSent.pendingPrompt)
        assertEquals(0, afterSent.messages.size)
        assertNull(afterSent.resultMessage)
        assertEquals(model, afterSent.selectedModel)

        val activeDetail = ProjectSessionDetail(
            session = ProjectSessionSummary(
                sessionId = "sess-1",
                projectId = "",
                title = "홈",
                status = "running",
                model = "claude-sonnet",
            ),
            messages = persistentListOf(
                ProjectSessionMessage("m1", BotChatRole.USER, "주간 리포트 만들어 줘"),
            ),
        )
        val loadedWhileRunning = BriefingReducer.messagesLoaded(afterSent, activeDetail)
        assertNull(loadedWhileRunning.pendingPrompt)
        assertTrue(loadedWhileRunning.isAwaitingReply)
        assertEquals("claude-sonnet", loadedWhileRunning.currentModel)
        assertEquals(1, loadedWhileRunning.messages.size)
        assertEquals(HomeChatRole.USER, loadedWhileRunning.messages.single().role)

        val completedDetail = ProjectSessionDetail(
            session = ProjectSessionSummary(
                sessionId = "sess-1",
                projectId = "",
                title = "홈",
                status = "idle",
                model = "gpt-5",
            ),
            messages = persistentListOf(
                ProjectSessionMessage("m1", BotChatRole.USER, "주간 리포트 만들어 줘"),
                ProjectSessionMessage("m2", BotChatRole.ASSISTANT, "이번 주 PR 4건을 정리했습니다."),
            ),
        )
        val loadedAfterReply = BriefingReducer.messagesLoaded(loadedWhileRunning, completedDetail)
        assertNull(loadedAfterReply.pendingPrompt)
        assertFalse(loadedAfterReply.isAwaitingReply)
        assertEquals("gpt-5", loadedAfterReply.currentModel)
        assertEquals(2, loadedAfterReply.messages.size)
        assertEquals(HomeChatRole.ASSISTANT, loadedAfterReply.messages[1].role)
        assertEquals("이번 주 PR 4건을 정리했습니다.", loadedAfterReply.messages[1].text)
        assertFalse(loadedAfterReply.messages.any { it.text == "지시를 보냈습니다." })

        val resolvedDifferentBlankSession = BriefingReducer.sessionResolved(
            loadedAfterReply.copy(currentProvider = "codex", currentAccountId = "acc-1"),
            ProjectSessionSummary(
                sessionId = "sess-2",
                projectId = "",
                title = "홈 2",
                status = "idle",
            ),
        )
        assertEquals("sess-2", resolvedDifferentBlankSession.sessionId)
        assertNull(resolvedDifferentBlankSession.currentModel)
        assertNull(resolvedDifferentBlankSession.currentProvider)
        assertNull(resolvedDifferentBlankSession.currentAccountId)
    }

    @Test
    fun genUiActivitiesGoThroughThePolicyGate() {
        val allowed = AgUiActivity(
            messageId = "m1",
            activityType = "GENUI",
            content = Json.parseToJsonElement(
                """{"componentType":"form","title":"가게 정보","payload":{"fields":[{"id":"n","label":"이름"}]}}""",
            ).jsonObject,
            updatedAt = 1,
        )
        val forbidden = AgUiActivity(
            messageId = "m2",
            activityType = "GENUI",
            content = Json.parseToJsonElement("""{"componentType":"authority_chrome","title":"x"}""").jsonObject,
            updatedAt = 2,
        )
        val other = AgUiActivity("m3", "PROGRESS", Json.parseToJsonElement("{}").jsonObject, 3)
        val results = GenUiActivityMapper.evaluate("마케팅", listOf(allowed, forbidden, other))
        assertEquals(2, results.size)
        assertTrue(results[0] is GenUiGateResult.Allowed)
        assertTrue(results[1] is GenUiGateResult.DegradedToProse)
    }

    @Test
    fun genUiActivityTypeMatchesAnyLetterCaseAndKeepsTheServerBlock() {
        val serverContent = """
            {"blockId":"gen_0123456789abcdef0123","status":"open","kind":"form","componentType":"form",
             "title":"가게 정보","submitLabel":"보내기","fields":[],
             "payload":{"fields":[{"id":"name","label":"가게 이름","value":"","placeholder":"","required":true}],
                        "fallbackText":"가게 정보"}}
        """.trimIndent()
        val lower = AgUiActivity("genui:gen_0123456789abcdef0123", "genui", Json.parseToJsonElement(serverContent).jsonObject, 5)
        val mixed = AgUiActivity("genui:gen_other", "GenUI", Json.parseToJsonElement(serverContent).jsonObject, 6)
        val results = GenUiActivityMapper.evaluate("마케팅", listOf(lower, mixed))
        assertEquals(2, results.size)
        val first = results[0] as GenUiGateResult.Allowed
        assertEquals("gen_0123456789abcdef0123", first.blockId)
        assertEquals("genui:gen_0123456789abcdef0123", first.id)
        assertEquals("보내기", first.submitLabel)
        assertEquals("name", first.payload.fields.single().id)
        assertTrue(first.payload.fields.single().required)
        assertFalse(first.isSubmitted)
    }

    @Test
    fun genUiBlockWithoutBlockIdFallsBackToTheMessageIdAndSubmittedStatusIsKept() {
        val content = """{"status":"submitted","componentType":"form","title":"t","payload":{"fields":[{"id":"a","label":"A"}]}}"""
        val activity = AgUiActivity("genui:gen_x1", "genui", Json.parseToJsonElement(content).jsonObject, 1)
        val allowed = GenUiActivityMapper.evaluate("봇", listOf(activity)).single() as GenUiGateResult.Allowed
        assertEquals("gen_x1", allowed.blockId)
        assertTrue(allowed.isSubmitted)
    }

    @Test
    fun homeContentStateDistinguishesUnpairedUnreachableLoadingAndLoaded() {
        val host = HostProfile(
            id = "h1",
            displayName = "m5-studio",
            baseUrl = "https://m5-studio.tail8f2.ts.net",
            transportKind = TailscaleTransportKind.TAILSCALE_MAGIC_DNS,
            isActive = true,
        )
        val snapshot = DeskSnapshot(
            serverVersion = "0.7.10",
            generatedAt = "2026-11-27T00:00:00Z",
            estop = EstopState(active = false),
            bots = emptyList(),
            approvals = emptyList(),
            rooms = emptyList(),
            boardCards = emptyList(),
            notifications = emptyList(),
            evidence = emptyList(),
            orchestratorSessionId = "sess-1",
        )

        assertEquals(HomeContentState.Unpaired, HomeContentState.from(HomeUiState()))
        assertEquals(
            HomeContentState.Unreachable("연결 실패"),
            HomeContentState.from(HomeUiState(activeHost = host, errorMessage = "연결 실패")),
        )
        assertEquals(
            HomeContentState.Loading,
            HomeContentState.from(HomeUiState(activeHost = host, isLoading = true)),
        )
        assertEquals(
            HomeContentState.Loaded(snapshot),
            HomeContentState.from(HomeUiState(activeHost = host, snapshot = snapshot, errorMessage = "stale")),
        )
        assertEquals(
            HomeContentState.AuthExpired("기기 인증이 만료됐습니다"),
            HomeContentState.from(
                HomeUiState(
                    activeHost = host,
                    snapshot = snapshot,
                    errorMessage = "기기 인증이 만료됐습니다",
                    authExpired = true,
                ),
            ),
        )
    }
}
