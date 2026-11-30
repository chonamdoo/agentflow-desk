package com.agentflow.mobile.domain

import com.agentflow.mobile.core.model.PairingPayload
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.domain.mvi.ConnectionReducer
import com.agentflow.mobile.domain.mvi.ConnectionUiEffect
import com.agentflow.mobile.domain.mvi.ConnectionUiIntent
import com.agentflow.mobile.domain.mvi.ConnectionUiState
import com.agentflow.mobile.domain.mvi.PairingExpiryLabel
import com.agentflow.mobile.domain.mvi.PairingFailure
import com.agentflow.mobile.domain.mvi.PairingFailureCopy
import com.agentflow.mobile.domain.mvi.PairingStep
import com.agentflow.mobile.domain.mvi.PendingPairingConfirmation
import com.agentflow.mobile.domain.repository.PairingFailedException
import com.agentflow.mobile.domain.repository.PairingFailureReason
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertSame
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
    fun failureBeforeTheExchangeKeepsTheSameQrForRetry() {
        val dnsFailure = PairingFailedException(PairingFailureReason.HOST_NOT_FOUND, "Unable to resolve host", exchangeRequestSent = false)
        val failure = PairingFailure.from(dnsFailure, payload)
        assertEquals(PairingFailureReason.HOST_NOT_FOUND, failure.reason)
        assertSame(payload, failure.retryPayload)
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
    fun retryResendsTheSamePayloadWithoutRescanningWhileTheQrIsValid() {
        val failed = ConnectionUiState(
            pairingStep = PairingStep.FAILED,
            pairingFailure = PairingFailure(PairingFailureReason.HOST_NOT_FOUND, "dns", retryPayload = payload),
        )
        val retried = ConnectionReducer.reduce(failed, ConnectionUiIntent.RetryPairing(nowMs = 59_000L))
        assertEquals(PairingStep.REGISTERING, retried.state.pairingStep)
        assertTrue(retried.state.isBusy)
        assertNull(retried.state.pairingFailure)
        assertSame(payload, retried.state.inFlightPayload)
        assertEquals(listOf(ConnectionUiEffect.ExecutePairing(payload)), retried.effects)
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

    @Test
    fun manualPairingCodeStartsTheSameRegistrationFlowAsAQr() {
        val manual = payload.copy(environmentId = null, expiresAtEpochMs = null)
        val started = ConnectionReducer.reduce(ConnectionUiState(), ConnectionUiIntent.StartPairing(manual))
        assertEquals(PairingStep.REGISTERING, started.state.pairingStep)
        assertEquals(listOf(ConnectionUiEffect.ExecutePairing(manual)), started.effects)
    }

    @Test
    fun dnsFailureCopyNamesTheTailscaleAddressAndNeverMentionsTheServer() {
        val copy = PairingFailureCopy.of(PairingFailure(PairingFailureReason.HOST_NOT_FOUND, "Unable to resolve host"))
        assertEquals("Mac의 Tailscale 주소를 찾을 수 없어요", copy.title)
        assertTrue(copy.body.contains("MagicDNS"))
        assertFalse(copy.body.contains("Unable to resolve host"))
        assertFalse(copy.title.contains("서버"))
    }

    @Test
    fun everyReasonHasItsOwnSingleCard() {
        val titles = PairingFailureReason.entries.map { PairingFailureCopy.of(PairingFailure(it, "")).title }
        assertEquals(titles.size, titles.toSet().size)
        assertTrue(titles.none { it.contains("30초") })
        val serverCopy = PairingFailureCopy.of(PairingFailure(PairingFailureReason.SERVER_REJECTED, "HTTP 409 · tailscale_not_enabled"))
        assertEquals("HTTP 409 · tailscale_not_enabled", serverCopy.body)
    }

    @Test
    fun expiryLabelCountsDownFromServerExpiresAtAndOmitsSecondsWithoutIt() {
        assertEquals("1회용 QR", PairingExpiryLabel.of(null, 0L))
        assertEquals("QR 유효 시간 42초 남음", PairingExpiryLabel.of(60_000L, 18_000L))
        assertEquals("QR 유효 시간 1초 남음", PairingExpiryLabel.of(60_000L, 59_500L))
        assertEquals("QR 유효 시간이 지났어요", PairingExpiryLabel.of(60_000L, 60_000L))
    }
}
