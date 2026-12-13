package com.agentflow.mobile

import android.content.Intent
import android.net.Uri
import android.os.Bundle
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.lifecycle.SavedStateHandle
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.HostPreview
import com.agentflow.mobile.core.model.HostProbeResult
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.PairingPayload
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.core.model.VpnTransportState
import com.agentflow.mobile.domain.mvi.ConnectionReducer
import com.agentflow.mobile.domain.mvi.ConnectionUiIntent
import com.agentflow.mobile.domain.mvi.ConnectionUiState
import com.agentflow.mobile.domain.mvi.PairingStep
import com.agentflow.mobile.domain.repository.HostConnectionRepository
import com.agentflow.mobile.domain.usecase.ConnectRemoteHostUseCase
import com.agentflow.mobile.navigation.AppDestination
import com.agentflow.mobile.viewmodel.ConnectionViewModel
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.shadows.ShadowLooper

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h740dp-xhdpi")
class Ux4bDeepLinkRecreationTest {

    @get:Rule
    val composeRule = createComposeRule()

    private fun pairingIntent(
        uri: String,
        flags: Int = 0,
    ): Intent = Intent(Intent.ACTION_VIEW, Uri.parse(uri)).apply {
        addFlags(flags)
    }

    @Test
    fun newPairingDeepLinkIsReceivedOnInitialLaunchAndOnNewIntent() {
        val initialUri = "agentflow://pair?host=http%3A%2F%2F127.0.0.1%3A19253&code=afp_init_0123456789abcdef&env=env-1&version=0.1.0&scope=mobile%3Astandard"
        val newUri = "agentflow://pair?host=http%3A%2F%2F127.0.0.1%3A19254&code=afp_next_0123456789abcdef&env=env-2&version=0.1.0&scope=mobile%3Astandard"
        val legacySchemeUri = "afdesk-pair://v1?host=http%3A%2F%2F127.0.0.1%3A19255&code=afp_v1_0123456789abcdef0&env=env-3&version=0.1.0&scope=mobile%3Astandard"
        val gate = IncomingDeepLinkGate()

        val initialParsed = gate.onLaunchIntent(pairingIntent(initialUri), restoredFromSavedState = false)
        assertEquals(IncomingDeepLink.Pairing(initialUri), initialParsed)
        assertEquals(initialUri, gate.state.pendingPairingUri)

        gate.markPairingConsumed()
        assertNull(gate.state.pendingPairingUri)

        val newParsed = gate.onNewIntent(pairingIntent(newUri))
        assertEquals(IncomingDeepLink.Pairing(newUri), newParsed)
        assertEquals(newUri, gate.state.pendingPairingUri)

        gate.markPairingConsumed()
        val repeatNewParsed = gate.onNewIntent(pairingIntent(newUri))
        assertEquals(IncomingDeepLink.Pairing(newUri), repeatNewParsed)
        assertEquals(newUri, gate.state.pendingPairingUri)

        gate.markPairingConsumed()
        val legacyParsed = gate.onNewIntent(pairingIntent(legacySchemeUri))
        assertEquals(IncomingDeepLink.Pairing(legacySchemeUri), legacyParsed)
        assertEquals(legacySchemeUri, gate.state.pendingPairingUri)
    }

    @Test
    fun consumedPairingIntentTriggersZeroReExecutionsOnRecreationAndHistoryLaunch() {
        val initialUri = "agentflow://pair?host=http%3A%2F%2F127.0.0.1%3A19253&code=afp_recreate_0123456789ab&env=env-1&version=0.1.0&scope=mobile%3Astandard"
        val staleLaunchIntent = pairingIntent(initialUri)
        val firstGate = IncomingDeepLinkGate()

        assertNotNull(firstGate.onLaunchIntent(staleLaunchIntent, restoredFromSavedState = false))
        firstGate.markPairingConsumed()
        val stripped = IncomingDeepLinkParser.stripConsumedDeepLink(staleLaunchIntent)
        assertNotNull(stripped)
        assertNull(stripped?.data)

        val savedState = Bundle()
        firstGate.saveState(savedState)

        val recreatedGate = IncomingDeepLinkGate()
        recreatedGate.restoreState(savedState)
        assertNull(recreatedGate.onLaunchIntent(staleLaunchIntent, restoredFromSavedState = true))
        assertNull(recreatedGate.state.pendingPairingUri)

        val secondSavedState = Bundle()
        recreatedGate.saveState(secondSavedState)
        val rotatedAgainGate = IncomingDeepLinkGate()
        rotatedAgainGate.restoreState(secondSavedState)
        assertNull(rotatedAgainGate.onLaunchIntent(staleLaunchIntent, restoredFromSavedState = true))
        assertNull(rotatedAgainGate.state.pendingPairingUri)

        val historyIntent = pairingIntent(initialUri, flags = Intent.FLAG_ACTIVITY_LAUNCHED_FROM_HISTORY)
        val freshFromHistoryGate = IncomingDeepLinkGate()
        assertNull(freshFromHistoryGate.onLaunchIntent(historyIntent, restoredFromSavedState = false))
        assertNull(freshFromHistoryGate.state.pendingPairingUri)
        assertNull(freshFromHistoryGate.onNewIntent(historyIntent))
    }

    @Test
    fun activeSessionAndRouteStateSurviveThemeRecreationWithoutRegressingToPairing() {
        val pairUri = "agentflow://pair?host=http%3A%2F%2F127.0.0.1%3A19253&code=afp_session_0123456789abc&env=env-1&version=0.1.0&scope=mobile%3Astandard"
        val staleIntent = pairingIntent(pairUri)
        val gate = IncomingDeepLinkGate()
        var pendingPairingUri by mutableStateOf<String?>(null)
        var darkTheme by mutableStateOf(true)
        var deepLinkExecutions = 0
        var connectionState = ConnectionUiState()
        val backStack = mutableStateListOf<AppDestination>(AppDestination.Home)

        gate.onLaunchIntent(staleIntent, restoredFromSavedState = false)
        pendingPairingUri = gate.state.pendingPairingUri

        composeRule.setContent {
            AgentFlowTheme(darkTheme = darkTheme) {
                LaunchedEffect(pendingPairingUri) {
                    val uri = pendingPairingUri ?: return@LaunchedEffect
                    deepLinkExecutions += 1
                    connectionState = ConnectionReducer.reduce(
                        connectionState,
                        ConnectionUiIntent.IncomingPairingDeepLink(uri),
                    ).state
                    backStack.clear()
                    backStack.add(AppDestination.Home)
                    backStack.add(AppDestination.Pairing)
                    gate.markPairingConsumed()
                    pendingPairingUri = gate.state.pendingPairingUri
                }
            }
        }

        composeRule.waitForIdle()
        assertEquals(1, deepLinkExecutions)
        assertEquals(AppDestination.Pairing, backStack.last())
        assertNotNull(connectionState.pendingPairingConfirmation)

        connectionState = ConnectionReducer.reduce(connectionState, ConnectionUiIntent.DismissPendingPairing).state
        assertNull(connectionState.pendingPairingConfirmation)
        backStack.clear()
        backStack.add(AppDestination.Projects)
        backStack.add(AppDestination.ProjectSession(sessionId = "sess-42", projectName = "agentflow-desk"))

        val savedState = Bundle()
        gate.saveState(savedState)

        val recreatedGate = IncomingDeepLinkGate()
        recreatedGate.restoreState(savedState)
        recreatedGate.onLaunchIntent(staleIntent, restoredFromSavedState = true)
        pendingPairingUri = recreatedGate.state.pendingPairingUri
        darkTheme = false
        composeRule.waitForIdle()

        assertEquals(1, deepLinkExecutions)
        assertNull(connectionState.pendingPairingConfirmation)
        assertEquals(
            AppDestination.ProjectSession(sessionId = "sess-42", projectName = "agentflow-desk"),
            backStack.last(),
        )
        assertFalse(backStack.contains(AppDestination.Pairing))

        val followUpUri = "agentflow://pair?host=http%3A%2F%2F127.0.0.1%3A19259&code=afp_new_0123456789abcdef&env=env-9&version=0.1.0&scope=mobile%3Astandard"
        recreatedGate.onNewIntent(pairingIntent(followUpUri))
        pendingPairingUri = recreatedGate.state.pendingPairingUri
        composeRule.waitForIdle()

        assertEquals(2, deepLinkExecutions)
        assertEquals(AppDestination.Pairing, backStack.last())
        assertNotNull(connectionState.pendingPairingConfirmation)
    }

    private fun fakeHostRepository(
        onPair: suspend (PairingPayload) -> Result<HostProfile> = { payload ->
            Result.success(
                HostProfile(
                    id = "pair-host",
                    displayName = "Test Host",
                    baseUrl = payload.primaryBaseUrl,
                    transportKind = TailscaleTransportKind.LAN_FALLBACK,
                    environmentId = payload.environmentId,
                    scope = payload.scope,
                    isActive = true,
                ),
            )
        },
    ): HostConnectionRepository = object : HostConnectionRepository {
        private val profilesFlow = MutableStateFlow<List<HostProfile>>(emptyList())
        private val activeFlow = MutableStateFlow<HostProfile?>(null)
        private val vpnFlow = MutableStateFlow(VpnTransportState())

        override val profiles: StateFlow<List<HostProfile>> = profilesFlow
        override val activeProfile: StateFlow<HostProfile?> = activeFlow
        override val vpnState: StateFlow<VpnTransportState> = vpnFlow

        override suspend fun saveAndActivateProfile(profile: HostProfile, bearerToken: String?) {
            profilesFlow.value = listOf(profile)
            activeFlow.value = profile
        }

        override suspend fun switchActiveHost(profileId: String): HostProfile? = null
        override suspend fun removeProfile(profileId: String) = Unit
        override suspend fun pairFromPayload(payload: PairingPayload, deviceLabel: String): Result<HostProfile> {
            val result = onPair(payload)
            result.onSuccess { profile ->
                profilesFlow.value = listOf(profile)
                activeFlow.value = profile
            }
            return result
        }

        override suspend fun probeHost(baseUrl: String, bearerToken: String?): HostProbeResult =
            HostProbeResult(reachable = true)

        override suspend fun activeBearerToken(): String? = null
        override suspend fun signOutActiveDevice(): Result<Unit> = Result.success(Unit)
        override suspend fun previewHost(baseUrl: String): HostPreview =
            HostPreview(environmentId = "env-preview", serverVersion = "0.7.14")
    }

    private fun snapshotSavedStateHandle(source: SavedStateHandle): SavedStateHandle {
        val values = buildMap<String, Any?> {
            for (key in source.keys()) {
                put(key, source.get<Any?>(key))
            }
        }
        return SavedStateHandle(values)
    }

    @Test
    fun unfinishedPairingPayloadSurvivesProcessDeathViaSavedStateHandleWithoutReReadingLaunchIntent() {
        val pairUri = "agentflow://pair?host=http%3A%2F%2F127.0.0.1%3A19253&code=afp_proc_death_0123456789&env=env-pd&version=0.1.0&scope=mobile%3Astandard"
        val launchIntent = pairingIntent(pairUri)
        val gate = IncomingDeepLinkGate()
        val repo = fakeHostRepository()
        val handle = SavedStateHandle()
        val vmBeforeDeath = ConnectionViewModel(repo, ConnectRemoteHostUseCase(repo), handle)

        val parsed = gate.onLaunchIntent(launchIntent, restoredFromSavedState = false)
        assertEquals(IncomingDeepLink.Pairing(pairUri), parsed)
        vmBeforeDeath.handleIncomingDeepLink(pairUri)
        gate.markPairingConsumed()
        val strippedIntent = IncomingDeepLinkParser.stripConsumedDeepLink(launchIntent)
        assertNull(strippedIntent?.data)
        assertEquals(pairUri, handle.get<String>(ConnectionViewModel.KEY_PENDING_PAIRING_PAYLOAD))
        assertEquals(pairUri, vmBeforeDeath.state.value.pendingPairingConfirmation?.rawPayload)
        assertEquals(PairingStep.HOST_CONFIRM, vmBeforeDeath.state.value.pairingStep)

        val activityBundle = Bundle()
        gate.saveState(activityBundle)
        val restoredGate = IncomingDeepLinkGate()
        restoredGate.restoreState(activityBundle)
        assertNull(restoredGate.onLaunchIntent(strippedIntent, restoredFromSavedState = true))
        assertNull(restoredGate.state.pendingPairingUri)

        val restoredHandle = snapshotSavedStateHandle(handle)
        val vmAfterDeath = ConnectionViewModel(repo, ConnectRemoteHostUseCase(repo), restoredHandle)
        ShadowLooper.idleMainLooper()

        assertEquals(pairUri, vmAfterDeath.state.value.pendingPairingConfirmation?.rawPayload)
        assertEquals(PairingStep.HOST_CONFIRM, vmAfterDeath.state.value.pairingStep)
        assertEquals(pairUri, restoredHandle.get<String>(ConnectionViewModel.KEY_PENDING_PAIRING_PAYLOAD))
    }

    @Test
    fun dismissedPairingClearsSavedStateHandleSoProcessDeathDoesNotReopenConfirmation() {
        val pairUri = "agentflow://pair?host=http%3A%2F%2F127.0.0.1%3A19254&code=afp_dismiss_0123456789ab&env=env-dm&version=0.1.0&scope=mobile%3Astandard"
        val repo = fakeHostRepository()
        val handle = SavedStateHandle()
        val vm = ConnectionViewModel(repo, ConnectRemoteHostUseCase(repo), handle)

        vm.handleIncomingDeepLink(pairUri)
        assertEquals(pairUri, handle.get<String>(ConnectionViewModel.KEY_PENDING_PAIRING_PAYLOAD))

        vm.dismissPendingPairing()
        assertNull(vm.state.value.pendingPairingConfirmation)
        assertNull(handle.get<String>(ConnectionViewModel.KEY_PENDING_PAIRING_PAYLOAD))

        val restoredAfterDismiss = ConnectionViewModel(
            repo,
            ConnectRemoteHostUseCase(repo),
            snapshotSavedStateHandle(handle),
        )
        ShadowLooper.idleMainLooper()
        assertNull(restoredAfterDismiss.state.value.pendingPairingConfirmation)
        assertEquals(PairingStep.ENTRY, restoredAfterDismiss.state.value.pairingStep)

        vm.handleIncomingDeepLink(pairUri)
        assertEquals(pairUri, handle.get<String>(ConnectionViewModel.KEY_PENDING_PAIRING_PAYLOAD))
        vm.codesDiffer()
        assertNull(vm.state.value.pendingPairingConfirmation)
        assertNull(handle.get<String>(ConnectionViewModel.KEY_PENDING_PAIRING_PAYLOAD))

        val restoredAfterMismatch = ConnectionViewModel(
            repo,
            ConnectRemoteHostUseCase(repo),
            snapshotSavedStateHandle(handle),
        )
        ShadowLooper.idleMainLooper()
        assertNull(restoredAfterMismatch.state.value.pendingPairingConfirmation)
        assertEquals(PairingStep.ENTRY, restoredAfterMismatch.state.value.pairingStep)
    }

    @Test
    fun completedAndRestartedPairingClearsSavedStateHandleAcrossProcessDeath() {
        val pairUri = "agentflow://pair?host=http%3A%2F%2F127.0.0.1%3A19255&code=afp_complete_0123456789a&env=env-ok&version=0.1.0&scope=mobile%3Astandard"
        val repo = fakeHostRepository()
        val completeHandle = SavedStateHandle()
        val vmComplete = ConnectionViewModel(repo, ConnectRemoteHostUseCase(repo), completeHandle)

        vmComplete.handleIncomingDeepLink(pairUri)
        assertEquals(pairUri, completeHandle.get<String>(ConnectionViewModel.KEY_PENDING_PAIRING_PAYLOAD))
        vmComplete.codesMatch()
        vmComplete.confirmQrSummary()
        vmComplete.confirmPendingPairing("TestDevice")
        assertNull(completeHandle.get<String>(ConnectionViewModel.KEY_PENDING_PAIRING_PAYLOAD))
        ShadowLooper.idleMainLooper()
        vmComplete.finishPairing()
        assertNull(completeHandle.get<String>(ConnectionViewModel.KEY_PENDING_PAIRING_PAYLOAD))

        val restoredAfterComplete = ConnectionViewModel(
            repo,
            ConnectRemoteHostUseCase(repo),
            snapshotSavedStateHandle(completeHandle),
        )
        ShadowLooper.idleMainLooper()
        assertNull(restoredAfterComplete.state.value.pendingPairingConfirmation)
        assertEquals(PairingStep.ENTRY, restoredAfterComplete.state.value.pairingStep)

        val restartHandle = SavedStateHandle()
        val vmRestart = ConnectionViewModel(repo, ConnectRemoteHostUseCase(repo), restartHandle)
        vmRestart.handleIncomingDeepLink(pairUri)
        assertEquals(pairUri, restartHandle.get<String>(ConnectionViewModel.KEY_PENDING_PAIRING_PAYLOAD))
        vmRestart.restartPairing()
        assertNull(restartHandle.get<String>(ConnectionViewModel.KEY_PENDING_PAIRING_PAYLOAD))

        val restoredAfterRestart = ConnectionViewModel(
            repo,
            ConnectRemoteHostUseCase(repo),
            snapshotSavedStateHandle(restartHandle),
        )
        ShadowLooper.idleMainLooper()
        assertNull(restoredAfterRestart.state.value.pendingPairingConfirmation)
        assertEquals(PairingStep.ENTRY, restoredAfterRestart.state.value.pairingStep)
    }
}
