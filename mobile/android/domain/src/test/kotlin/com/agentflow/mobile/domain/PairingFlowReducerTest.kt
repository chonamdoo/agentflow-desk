package com.agentflow.mobile.domain

import com.agentflow.mobile.core.model.PairingPayload
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.domain.mvi.ConnectionReducer
import com.agentflow.mobile.domain.mvi.ConnectionUiIntent
import com.agentflow.mobile.domain.mvi.ConnectionUiState
import com.agentflow.mobile.domain.mvi.PairingFailure
import com.agentflow.mobile.domain.mvi.PairingStep
import com.agentflow.mobile.domain.mvi.PendingPairingConfirmation
import com.agentflow.mobile.domain.repository.PairingFailedException
import com.agentflow.mobile.domain.repository.PairingFailureReason
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class PairingFlowReducerTest {
    private val payload = PairingPayload(
        primaryBaseUrl = "https://macbookpro.tail64535c.ts.net",
        tailscaleHost = "https://macbookpro.tail64535c.ts.net",
        lanHost = null,
        pairingCodeOrToken = "afp_test_0123456789abcdef",
        environmentId = "env-test-1",
        scope = "mobile:standard",
        serverVersion = "0.1.0",
        agUiTemplate = "/api/ag-ui/bots/{botId}/stream",
        transportKind = TailscaleTransportKind.TAILSCALE_MAGIC_DNS,
        isExchangeCode = true,
        expiresAtEpochMs = 60_000L,
    )

    @Test
    fun goldenComparisonCodeIsShownForTheGoldenQr() {
        val pending = PendingPairingConfirmation(rawPayload = "agentflow://pair", payload = payload)
        assertEquals("9ED \u2014 CA4", pending.comparisonCode)
        assertNull(PendingPairingConfirmation(rawPayload = "agentflow://pair", payload = payload.copy(environmentId = null)).comparisonCode)
        assertNull(PendingPairingConfirmation(rawPayload = "agentflow://pair", payload = payload.copy(environmentId = "  ")).comparisonCode)
    }

    @Test
    fun endToEndQrParseWithTrailingDotProducesExactDesktopSas() {
        val reduction = ConnectionReducer.reduce(
            ConnectionUiState(),
            ConnectionUiIntent.IncomingPairingDeepLink(
                "agentflow://pair?host=https%3A%2F%2Fmacbookpro.tail64535c.ts.net.&code=afp_test_0123456789abcdef&env=env-test-1&scope=mobile:standard",
            ),
        )
        assertEquals("6CE \u2014 283", reduction.state.pendingPairingConfirmation?.comparisonCode)
    }

    @Test
    fun failureAfterTheExchangeWasSentNeverOffersTheSameQrAgain() {
        val lost = PairingFailedException(PairingFailureReason.RESPONSE_LOST, "timeout", exchangeRequestSent = true)
        assertNull(PairingFailure.from(lost, payload).retryPayload)
        val rejected = PairingFailedException(PairingFailureReason.CODE_REJECTED, "HTTP 401 · invalid_pair_code", exchangeRequestSent = true)
        assertNull(PairingFailure.from(rejected, payload).retryPayload)
        val envMismatch = PairingFailedException(PairingFailureReason.ENVIRONMENT_MISMATCH, "mismatch", exchangeRequestSent = false)
        assertNull(PairingFailure.from(envMismatch, payload).retryPayload)
        val expired = PairingFailedException(PairingFailureReason.TICKET_EXPIRED, "expired")
        assertNull(PairingFailure.from(expired, payload).retryPayload)
        assertNull(PairingFailure.from(IllegalArgumentException("bad template"), payload).retryPayload)
    }

    @Test
    fun retryAfterExpiryTurnsIntoTicketExpiredWithoutCallingTheHost() {
        val failed = ConnectionUiState(
            pairingStep = PairingStep.FAILED,
            pairingFailure = PairingFailure(PairingFailureReason.NOT_ON_TAILNET, "refused", retryPayload = payload),
        )
        val retried = ConnectionReducer.reduce(failed, ConnectionUiIntent.RetryPairing(nowMs = 60_000L))
        assertEquals(PairingStep.FAILED, retried.state.pairingStep)
        assertEquals(PairingFailureReason.TICKET_EXPIRED, retried.state.pairingFailure?.reason)
        assertNull(retried.state.pairingFailure?.retryPayload)
        assertTrue(retried.effects.isEmpty())
    }

    @Test
    fun retryWithoutASafePayloadDoesNothing() {
        val failed = ConnectionUiState(
            pairingStep = PairingStep.FAILED,
            pairingFailure = PairingFailure(PairingFailureReason.RESPONSE_LOST, "lost"),
        )
        val retried = ConnectionReducer.reduce(failed, ConnectionUiIntent.RetryPairing(nowMs = 0L))
        assertEquals(failed, retried.state)
        assertTrue(retried.effects.isEmpty())
    }
}
