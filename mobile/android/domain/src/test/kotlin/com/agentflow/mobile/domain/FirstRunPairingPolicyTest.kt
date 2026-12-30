package com.agentflow.mobile.domain

import com.agentflow.mobile.domain.mvi.ConnectionReducer
import com.agentflow.mobile.domain.mvi.ConnectionUiIntent
import com.agentflow.mobile.domain.mvi.ConnectionUiState
import com.agentflow.mobile.domain.mvi.FirstRunPairingPolicy
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class FirstRunPairingPolicyTest {
    @Test
    fun autoPresentsOnlyForLoadedNeverRegisteredUnskippedDeviceWithoutDeepLink() {
        assertTrue(
            FirstRunPairingPolicy.shouldAutoPresent(
                hasLoadedProfiles = true,
                profilesIsEmpty = true,
                hasActiveProfile = false,
                hasEverRegistered = false,
                hasSkippedFirstRun = false,
                hasEvaluatedThisLaunch = false,
                hasPendingDeepLink = false,
                isPairingOpen = false,
            ),
        )
        assertFalse(
            FirstRunPairingPolicy.shouldAutoPresent(
                hasLoadedProfiles = false,
                profilesIsEmpty = true,
                hasActiveProfile = false,
                hasEverRegistered = false,
                hasSkippedFirstRun = false,
                hasEvaluatedThisLaunch = false,
                hasPendingDeepLink = false,
                isPairingOpen = false,
            ),
        )
        assertFalse(
            FirstRunPairingPolicy.shouldAutoPresent(
                hasLoadedProfiles = true,
                profilesIsEmpty = false,
                hasActiveProfile = false,
                hasEverRegistered = false,
                hasSkippedFirstRun = false,
                hasEvaluatedThisLaunch = false,
                hasPendingDeepLink = false,
                isPairingOpen = false,
            ),
        )
        assertFalse(
            FirstRunPairingPolicy.shouldAutoPresent(
                hasLoadedProfiles = true,
                profilesIsEmpty = true,
                hasActiveProfile = false,
                hasEverRegistered = true,
                hasSkippedFirstRun = false,
                hasEvaluatedThisLaunch = false,
                hasPendingDeepLink = false,
                isPairingOpen = false,
            ),
        )
        assertFalse(
            FirstRunPairingPolicy.shouldAutoPresent(
                hasLoadedProfiles = true,
                profilesIsEmpty = true,
                hasActiveProfile = false,
                hasEverRegistered = false,
                hasSkippedFirstRun = true,
                hasEvaluatedThisLaunch = false,
                hasPendingDeepLink = false,
                isPairingOpen = false,
            ),
        )
        assertFalse(
            FirstRunPairingPolicy.shouldAutoPresent(
                hasLoadedProfiles = true,
                profilesIsEmpty = true,
                hasActiveProfile = false,
                hasEverRegistered = false,
                hasSkippedFirstRun = false,
                hasEvaluatedThisLaunch = true,
                hasPendingDeepLink = false,
                isPairingOpen = false,
            ),
        )
        assertFalse(
            FirstRunPairingPolicy.shouldAutoPresent(
                hasLoadedProfiles = true,
                profilesIsEmpty = true,
                hasActiveProfile = false,
                hasEverRegistered = false,
                hasSkippedFirstRun = false,
                hasEvaluatedThisLaunch = false,
                hasPendingDeepLink = true,
                isPairingOpen = false,
            ),
        )
        assertFalse(
            FirstRunPairingPolicy.shouldAutoPresent(
                hasLoadedProfiles = true,
                profilesIsEmpty = true,
                hasActiveProfile = false,
                hasEverRegistered = false,
                hasSkippedFirstRun = false,
                hasEvaluatedThisLaunch = false,
                hasPendingDeepLink = false,
                isPairingOpen = true,
            ),
        )
    }

    @Test
    fun editingTokenOrClearingErrorPreservesManualInputs() {
        val errored = ConnectionUiState(
            manualHostInput = "https://desk.tail.ts.net",
            manualTokenInput = "afp_bad",
            pairingInput = "invalid-uri",
            errorMessage = "연결 정보를 확인해 주세요",
        )
        val cleared = ConnectionReducer.reduce(errored, ConnectionUiIntent.ClearPairingError).state
        assertNull(cleared.errorMessage)
        assertEquals("https://desk.tail.ts.net", cleared.manualHostInput)
        assertEquals("afp_bad", cleared.manualTokenInput)
        assertEquals("invalid-uri", cleared.pairingInput)

        val editedToken = ConnectionReducer.reduce(errored, ConnectionUiIntent.UpdateManualToken("afp_next")).state
        assertNull(editedToken.errorMessage)
        assertEquals("https://desk.tail.ts.net", editedToken.manualHostInput)
        assertEquals("afp_next", editedToken.manualTokenInput)
    }
}
