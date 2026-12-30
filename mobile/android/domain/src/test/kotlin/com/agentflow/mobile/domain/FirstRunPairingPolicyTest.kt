package com.agentflow.mobile.domain

import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.PairingPayload
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.core.model.VpnTransportState
import com.agentflow.mobile.domain.mvi.ConnectionReducer
import com.agentflow.mobile.domain.mvi.ConnectionUiIntent
import com.agentflow.mobile.domain.mvi.ConnectionUiState
import com.agentflow.mobile.domain.mvi.FirstRunPairingPolicy
import com.agentflow.mobile.domain.mvi.PairingStep
import com.agentflow.mobile.domain.mvi.PendingPairingConfirmation
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class FirstRunPairingPolicyTest {
    @Test
    fun policyTableMatchesFirstRunConditions() {
        data class Case(
            val loaded: Boolean,
            val empty: Boolean,
            val active: Boolean,
            val registered: Boolean,
            val skipped: Boolean,
            val evaluated: Boolean,
            val deepLink: Boolean,
            val open: Boolean,
            val expected: Boolean,
        )
        val cases = listOf(
            Case(true, true, false, false, false, false, false, false, true),
            Case(false, true, false, false, false, false, false, false, false),
            Case(true, false, false, false, false, false, false, false, false),
            Case(true, true, true, false, false, false, false, false, false),
            Case(true, true, false, true, false, false, false, false, false),
            Case(true, true, false, false, true, false, false, false, false),
            Case(true, true, false, false, false, true, false, false, false),
            Case(true, true, false, false, false, false, true, false, false),
            Case(true, true, false, false, false, false, false, true, false),
        )
        cases.forEach { case ->
            assertEquals(
                case.expected,
                FirstRunPairingPolicy.shouldAutoPresent(
                    hasLoadedProfiles = case.loaded,
                    profilesIsEmpty = case.empty,
                    hasActiveProfile = case.active,
                    hasEverRegistered = case.registered,
                    hasSkippedFirstRun = case.skipped,
                    hasEvaluatedThisLaunch = case.evaluated,
                    hasPendingDeepLink = case.deepLink,
                    isPairingOpen = case.open,
                ),
            )
        }
    }

    @Test
    fun invalidDeepLinkFromHostConfirmResetsToEntryAndPreservesManualDraft() {
        val pending = PendingPairingConfirmation(
            rawPayload = "agentflow://pair?host=https://desk.tail.ts.net&code=afp_123",
            payload = PairingPayload(
                primaryBaseUrl = "https://desk.tail.ts.net",
                tailscaleHost = "https://desk.tail.ts.net",
                lanHost = null,
                pairingCodeOrToken = "afp_123",
                environmentId = null,
                scope = "mobile:standard",
                serverVersion = null,
                agUiTemplate = "/api/ag-ui/bots/{botId}/stream",
                transportKind = TailscaleTransportKind.TAILSCALE_MAGIC_DNS,
                isExchangeCode = true,
            ),
        )
        val inHostConfirm = ConnectionUiState(
            pendingPairingConfirmation = pending,
            pairingStep = PairingStep.HOST_CONFIRM,
            isBusy = true,
            manualHostInput = "https://desk.tail.ts.net",
            manualTokenInput = "afp_bad",
        )
        val failed = ConnectionReducer.reduce(inHostConfirm, ConnectionUiIntent.IncomingPairingDeepLink("bad://link")).state
        assertEquals(PairingStep.ENTRY, failed.pairingStep)
        assertNull(failed.pendingPairingConfirmation)
        assertFalse(failed.isBusy)
        assertEquals("지원하지 않는 연결 주소 방식입니다: bad", failed.errorMessage)

        val editedToken = ConnectionReducer.reduce(failed, ConnectionUiIntent.UpdateManualToken("afp_next")).state
        assertNull(editedToken.errorMessage)
        assertEquals("https://desk.tail.ts.net", editedToken.manualHostInput)
        assertEquals("afp_next", editedToken.manualTokenInput)
    }

    @Test
    fun profilesUpdatedCarriesLoadedFlagAtomicallyWithProfiles() {
        val host = HostProfile(
            id = "h1",
            displayName = "Mac",
            baseUrl = "https://desk.tail.ts.net",
            transportKind = TailscaleTransportKind.TAILSCALE_MAGIC_DNS,
            isActive = true,
        )
        val unloaded = ConnectionUiState()
        assertFalse(unloaded.hasLoadedProfiles)
        val loaded = ConnectionReducer.reduce(
            unloaded,
            ConnectionUiIntent.ProfilesUpdated(listOf(host), host, VpnTransportState(), loaded = true),
        ).state
        assertTrue(loaded.hasLoadedProfiles)
        assertEquals(listOf(host), loaded.profiles)
        assertEquals(host, loaded.activeProfile)
    }

    @Test
    fun invalidDeepLinkWhileRegisteringKeepsInFlightStepAndSuccessClearsError() {
        val payload = PairingPayload(
            primaryBaseUrl = "https://desk.tail.ts.net",
            tailscaleHost = "https://desk.tail.ts.net",
            lanHost = null,
            pairingCodeOrToken = "afp_123",
            environmentId = null,
            scope = "mobile:standard",
            serverVersion = null,
            agUiTemplate = "/api/ag-ui/bots/{botId}/stream",
            transportKind = TailscaleTransportKind.TAILSCALE_MAGIC_DNS,
            isExchangeCode = true,
        )
        val registering = ConnectionUiState(
            pairingStep = PairingStep.REGISTERING,
            inFlightPayload = payload,
            isBusy = true,
        )
        val failed = ConnectionReducer.reduce(registering, ConnectionUiIntent.IncomingPairingDeepLink("bad://link"))
        assertEquals(PairingStep.REGISTERING, failed.state.pairingStep)
        assertEquals(payload, failed.state.inFlightPayload)
        assertTrue(failed.state.isBusy)
        assertTrue(failed.effects.size == 1)

        val succeeded = ConnectionReducer.reduce(
            failed.state.copy(errorMessage = "이전 오류"),
            ConnectionUiIntent.PairingSucceeded,
        ).state
        assertEquals(PairingStep.PERMISSIONS, succeeded.pairingStep)
        assertNull(succeeded.errorMessage)
        assertNull(succeeded.inFlightPayload)
    }
}
