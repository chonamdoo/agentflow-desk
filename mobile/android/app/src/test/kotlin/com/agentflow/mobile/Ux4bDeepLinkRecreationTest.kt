package com.agentflow.mobile

import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.Bundle
import android.util.Base64
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.test.core.app.ApplicationProvider
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.HostPreview
import com.agentflow.mobile.core.model.HostProbeResult
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.PairingPayload
import com.agentflow.mobile.core.model.QaPlatform
import com.agentflow.mobile.core.model.QaResumeAnchor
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
import java.nio.charset.StandardCharsets
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Robolectric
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

    private class TestPendingPairingCipher(
        private val failDecrypt: Boolean = false,
    ) : PendingPairingDraftCipher {
        override fun encrypt(plainText: String): String {
            val bytes = plainText.toByteArray(StandardCharsets.UTF_8)
            val masked = ByteArray(bytes.size) { index -> (bytes[index].toInt() xor 0x5A).toByte() }
            return "enc-v1:" + Base64.encodeToString(masked, Base64.NO_WRAP)
        }

        override fun decrypt(encoded: String): String? {
            if (failDecrypt || !encoded.startsWith("enc-v1:")) return null
            val raw = runCatching {
                Base64.decode(encoded.removePrefix("enc-v1:"), Base64.NO_WRAP)
            }.getOrNull() ?: return null
            val unmasked = ByteArray(raw.size) { index -> (raw[index].toInt() xor 0x5A).toByte() }
            return String(unmasked, StandardCharsets.UTF_8)
        }
    }

    private fun testPrefs(name: String) =
        ApplicationProvider.getApplicationContext<Context>()
            .getSharedPreferences(name, Context.MODE_PRIVATE)
            .also { it.edit().clear().commit() }

    private fun fakeHostRepository(
        onPairCalled: () -> Unit = {},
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
            onPairCalled()
            val profile = HostProfile(
                id = "pair-host",
                displayName = "Test Host",
                baseUrl = payload.primaryBaseUrl,
                transportKind = TailscaleTransportKind.LAN_FALLBACK,
                environmentId = payload.environmentId,
                scope = payload.scope,
                isActive = true,
            )
            profilesFlow.value = listOf(profile)
            activeFlow.value = profile
            return Result.success(profile)
        }

        override suspend fun probeHost(baseUrl: String, bearerToken: String?): HostProbeResult =
            HostProbeResult(reachable = true)

        override suspend fun activeBearerToken(): String? = null
        override suspend fun signOutActiveDevice(): Result<Unit> = Result.success(Unit)
        override suspend fun previewHost(baseUrl: String): HostPreview =
            HostPreview(environmentId = "env-preview", serverVersion = "0.7.14")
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
        backStack.add(AppDestination.Projects())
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

    @Test
    fun incomingDeepLinkGateBundleContainsZeroPairingUriOrTokenSecrets() {
        val secretCode = "afp_bundle_secret_9876543210"
        val pairUri = "agentflow://pair?host=http%3A%2F%2F127.0.0.1%3A19253&code=$secretCode&env=env-sec&version=0.1.0&scope=mobile%3Astandard"
        val qaAnchor = QaResumeAnchor(
            afRun = "run-qa-1",
            requestId = "req-qa-2",
            attempt = 1,
            platform = QaPlatform.ANDROID,
        )
        val gate = IncomingDeepLinkGate(
            IncomingDeepLinkState(
                pendingPairingUri = pairUri,
                pendingQaAnchor = qaAnchor,
                launchIntentConsumed = true,
            ),
        )
        val bundle = Bundle()
        gate.saveState(bundle)

        val bundleSummary = bundle.toString()
        assertFalse(bundleSummary.contains(secretCode))
        assertFalse(bundleSummary.contains("agentflow://pair"))
        assertFalse(bundleSummary.contains("code="))
        for (key in bundle.keySet()) {
            val serialized = bundle.getString(key).orEmpty()
            assertFalse(key.contains("pairing", ignoreCase = true))
            assertFalse(serialized.contains(secretCode))
            assertFalse(serialized.contains("agentflow://pair"))
            assertFalse(serialized.contains("code="))
        }

        val restored = IncomingDeepLinkGate()
        restored.restoreState(bundle)
        assertTrue(restored.state.launchIntentConsumed)
        assertNull(restored.state.pendingPairingUri)
        assertEquals(qaAnchor, restored.state.pendingQaAnchor)
    }

    @Test
    fun consumedQaDeepLinkDoesNotPersistOrReplayOnRecreation() {
        val qaAnchor = QaResumeAnchor(
            afRun = "run-qa-9",
            requestId = "req-qa-9",
            attempt = 2,
            platform = QaPlatform.ANDROID,
        )
        val qaUri = "agentflow://qa?afRun=run-qa-9&requestId=req-qa-9&attempt=2&platform=android"
        val qaIntent = Intent(Intent.ACTION_VIEW, Uri.parse(qaUri))
        val gate = IncomingDeepLinkGate()

        assertEquals(IncomingDeepLink.Qa(qaAnchor), gate.onLaunchIntent(qaIntent, restoredFromSavedState = false))
        assertEquals(qaAnchor, gate.state.pendingQaAnchor)

        gate.markQaConsumed()
        assertNull(gate.state.pendingQaAnchor)
        val stripped = IncomingDeepLinkParser.stripConsumedDeepLink(qaIntent)
        assertNull(stripped?.data)

        val savedState = Bundle()
        gate.saveState(savedState)
        assertFalse(savedState.containsKey("agentflow.deeplink.pending_qa_uri"))

        val recreated = IncomingDeepLinkGate()
        recreated.restoreState(savedState)
        assertNull(recreated.state.pendingQaAnchor)
        assertNull(recreated.onLaunchIntent(qaIntent, restoredFromSavedState = true))
        assertNull(recreated.state.pendingQaAnchor)

        val pushQaIntent = Intent(Intent.ACTION_VIEW).apply {
            putExtra("kind", "qa.result")
            putExtra("afRun", "run-qa-9")
            putExtra("requestId", "req-qa-9")
            putExtra("platform", "android")
            putExtra("attempt", "2")
        }
        assertEquals(IncomingDeepLink.Qa(qaAnchor), recreated.onNewIntent(pushQaIntent))
        recreated.markQaConsumed()
        val strippedPush = IncomingDeepLinkParser.stripConsumedDeepLink(pushQaIntent)
        assertNull(strippedPush?.getStringExtra("kind"))

        val secondSavedState = Bundle()
        recreated.saveState(secondSavedState)
        assertFalse(secondSavedState.containsKey("agentflow.deeplink.pending_qa_uri"))

        val recreatedAgain = IncomingDeepLinkGate()
        recreatedAgain.restoreState(secondSavedState)
        assertNull(recreatedAgain.state.pendingQaAnchor)
    }

    @Test
    fun mainActivityClearsPendingQaUriFromSavedInstanceStateOnLaunchAndLegacyRestore() {
        val qaUri = "agentflow://qa?afRun=run-qa-7&requestId=req-qa-7&attempt=1&platform=android"
        val qaIntent = Intent(Intent.ACTION_VIEW, Uri.parse(qaUri))
        val launchController = Robolectric.buildActivity(MainActivity::class.java, qaIntent).create()
        val outState = Bundle()
        launchController.saveInstanceState(outState)
        assertFalse(outState.containsKey("agentflow.deeplink.pending_qa_uri"))
        launchController.destroy()

        val legacyBundle = Bundle().apply {
            putBoolean("agentflow.deeplink.launch_intent_consumed", true)
            putString("agentflow.deeplink.pending_qa_uri", qaUri)
        }
        val legacyController = Robolectric.buildActivity(MainActivity::class.java, qaIntent).create(legacyBundle)
        val resavedState = Bundle()
        legacyController.saveInstanceState(resavedState)
        assertFalse(resavedState.containsKey("agentflow.deeplink.pending_qa_uri"))
        legacyController.destroy()
    }

    @Test
    fun encryptedPendingPairingDraftStoreEncryptsPayloadEnforcesShortTtlAndWipesOnCorruptionOrExpiry() {
        val prefs = testPrefs("test_encrypted_pairing_draft_store")
        val cipher = TestPendingPairingCipher()
        val store = EncryptedPendingPairingDraftStore(
            prefs = prefs,
            cipher = cipher,
            maxTtlMs = 10 * 60_000L,
        )
        val nowMs = 1_700_000_000_000L
        val secretCode = "afp_keystore_code_0123456789"
        val longExpiryMs = nowMs + 2 * 60 * 60_000L
        val pairUri = "agentflow://pair?host=http%3A%2F%2F127.0.0.1%3A19253&code=$secretCode&env=env-enc&version=0.1.0&scope=mobile%3Astandard&expiresAt=$longExpiryMs"

        store.save(pairUri, payloadExpiresAtEpochMs = longExpiryMs, nowMs = nowMs)
        val storedEntries = prefs.all
        assertTrue(storedEntries.isNotEmpty())
        for ((_, value) in storedEntries) {
            val raw = value?.toString().orEmpty()
            assertFalse(raw.contains(secretCode))
            assertFalse(raw.contains("agentflow://pair"))
        }

        assertEquals(pairUri, store.readValid(nowMs = nowMs + 9 * 60_000L))
        assertNull(store.readValid(nowMs = nowMs + 10 * 60_000L))
        assertTrue(prefs.all.isEmpty())

        val shortExpiryMs = nowMs + 2 * 60_000L
        val shortUri = "agentflow://pair?host=http%3A%2F%2F127.0.0.1%3A19253&code=afp_short_ttl_0123456789&env=env-s&version=0.1.0&scope=mobile%3Astandard&expiresAt=$shortExpiryMs"
        store.save(shortUri, payloadExpiresAtEpochMs = shortExpiryMs, nowMs = nowMs)
        assertEquals(shortUri, store.readValid(nowMs = nowMs + 60_000L))
        assertNull(store.readValid(nowMs = shortExpiryMs))
        assertTrue(prefs.all.isEmpty())

        store.save(pairUri, payloadExpiresAtEpochMs = longExpiryMs, nowMs = nowMs)
        val failingStore = EncryptedPendingPairingDraftStore(
            prefs = prefs,
            cipher = TestPendingPairingCipher(failDecrypt = true),
            maxTtlMs = 10 * 60_000L,
        )
        assertNull(failingStore.readValid(nowMs = nowMs + 1_000L))
        assertTrue(prefs.all.isEmpty())

        store.save(pairUri, payloadExpiresAtEpochMs = longExpiryMs, nowMs = nowMs)
        store.save("not-a-valid-pairing-uri", nowMs = nowMs + 1_000L)
        assertNull(store.readValid(nowMs = nowMs + 2_000L))
        assertTrue(prefs.all.isEmpty())
    }

    @Test
    fun unfinishedPairingRestoresOnlyToHostConfirmAcrossProcessDeathWithZeroAutoExchange() {
        val prefs = testPrefs("test_process_death_restore_confirm")
        val cipher = TestPendingPairingCipher()
        val storeBeforeDeath = EncryptedPendingPairingDraftStore(prefs = prefs, cipher = cipher)
        val futureExpiry = System.currentTimeMillis() + 5 * 60_000L
        val pairUri = "agentflow://pair?host=http%3A%2F%2F127.0.0.1%3A19253&code=afp_proc_death_0123456789&env=env-pd&version=0.1.0&scope=mobile%3Astandard&expiresAt=$futureExpiry"
        var exchangeCalls = 0
        val repo = fakeHostRepository(onPairCalled = { exchangeCalls += 1 })
        val gate = IncomingDeepLinkGate()
        val launchIntent = pairingIntent(pairUri)
        val vmBeforeDeath = ConnectionViewModel(repo, ConnectRemoteHostUseCase(repo), storeBeforeDeath)

        val parsed = gate.onLaunchIntent(launchIntent, restoredFromSavedState = false)
        assertEquals(IncomingDeepLink.Pairing(pairUri), parsed)
        vmBeforeDeath.handleIncomingDeepLink(pairUri)
        gate.markPairingConsumed()
        val strippedIntent = IncomingDeepLinkParser.stripConsumedDeepLink(launchIntent)
        assertNull(strippedIntent?.data)
        assertEquals(PairingStep.HOST_CONFIRM, vmBeforeDeath.state.value.pairingStep)

        val activityBundle = Bundle()
        gate.saveState(activityBundle)
        assertFalse(activityBundle.toString().contains("afp_proc_death_0123456789"))
        for (key in activityBundle.keySet()) {
            assertFalse(activityBundle.getString(key).orEmpty().contains("afp_proc_death_0123456789"))
        }

        val restoredGate = IncomingDeepLinkGate()
        restoredGate.restoreState(activityBundle)
        assertNull(restoredGate.onLaunchIntent(strippedIntent, restoredFromSavedState = true))
        assertNull(restoredGate.state.pendingPairingUri)

        val storeAfterDeath = EncryptedPendingPairingDraftStore(prefs = prefs, cipher = cipher)
        val vmAfterDeath = ConnectionViewModel(repo, ConnectRemoteHostUseCase(repo), storeAfterDeath)
        ShadowLooper.idleMainLooper()

        assertEquals(pairUri, vmAfterDeath.state.value.pendingPairingConfirmation?.rawPayload)
        assertEquals(PairingStep.HOST_CONFIRM, vmAfterDeath.state.value.pairingStep)
        assertEquals(0, exchangeCalls)
    }

    @Test
    fun dismissedCompletedRestartedAndReplacedPairingWipeEncryptedStoreWithZeroReentry() {
        val prefs = testPrefs("test_process_death_wipes")
        val cipher = TestPendingPairingCipher()
        val futureExpiry = System.currentTimeMillis() + 5 * 60_000L
        val pairUri1 = "agentflow://pair?host=http%3A%2F%2F127.0.0.1%3A19254&code=afp_wipe_one_0123456789a&env=env-w1&version=0.1.0&scope=mobile%3Astandard&expiresAt=$futureExpiry"
        val pairUri2 = "agentflow://pair?host=http%3A%2F%2F127.0.0.1%3A19255&code=afp_wipe_two_0123456789b&env=env-w2&version=0.1.0&scope=mobile%3Astandard&expiresAt=$futureExpiry"
        var exchangeCalls = 0
        val repo = fakeHostRepository(onPairCalled = { exchangeCalls += 1 })
        val store = EncryptedPendingPairingDraftStore(prefs = prefs, cipher = cipher)

        val vmDismiss = ConnectionViewModel(repo, ConnectRemoteHostUseCase(repo), store)
        vmDismiss.handleIncomingDeepLink(pairUri1)
        assertNotNull(store.readValid())
        vmDismiss.dismissPendingPairing()
        assertNull(store.readValid())
        assertTrue(prefs.all.isEmpty())

        val vmAfterDismiss = ConnectionViewModel(repo, ConnectRemoteHostUseCase(repo), store)
        ShadowLooper.idleMainLooper()
        assertNull(vmAfterDismiss.state.value.pendingPairingConfirmation)
        assertEquals(PairingStep.ENTRY, vmAfterDismiss.state.value.pairingStep)

        vmDismiss.handleIncomingDeepLink(pairUri1)
        vmDismiss.codesDiffer()
        assertNull(store.readValid())
        assertTrue(prefs.all.isEmpty())

        vmDismiss.handleIncomingDeepLink(pairUri1)
        vmDismiss.handleIncomingDeepLink(pairUri2)
        assertEquals(pairUri2, store.readValid())

        vmDismiss.restartPairing()
        assertNull(store.readValid())
        assertTrue(prefs.all.isEmpty())

        val vmComplete = ConnectionViewModel(repo, ConnectRemoteHostUseCase(repo), store)
        vmComplete.handleIncomingDeepLink(pairUri2)
        vmComplete.codesMatch()
        vmComplete.confirmQrSummary()
        vmComplete.confirmPendingPairing("TestDevice")
        assertNull(store.readValid())
        assertTrue(prefs.all.isEmpty())
        ShadowLooper.idleMainLooper()
        assertEquals(1, exchangeCalls)
        vmComplete.finishPairing()
        assertNull(store.readValid())
        assertTrue(prefs.all.isEmpty())

        val vmAfterComplete = ConnectionViewModel(repo, ConnectRemoteHostUseCase(repo), store)
        ShadowLooper.idleMainLooper()
        assertNull(vmAfterComplete.state.value.pendingPairingConfirmation)
        assertEquals(PairingStep.ENTRY, vmAfterComplete.state.value.pairingStep)
        assertEquals(1, exchangeCalls)
    }
}
