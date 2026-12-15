package com.agentflow.mobile

import androidx.biometric.BiometricPrompt
import com.agentflow.mobile.biometric.ActivityBiometricCoordinator
import com.agentflow.mobile.biometric.BiometricPromptChannel
import com.agentflow.mobile.biometric.BiometricPromptChannelFactory
import com.agentflow.mobile.core.model.DeviceOverview
import com.agentflow.mobile.core.model.HostPreview
import com.agentflow.mobile.core.model.HostProbeResult
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.NotificationDeepLinkBlockReason
import com.agentflow.mobile.core.model.NotificationDeepLinkGateState
import com.agentflow.mobile.core.model.NotificationDeepLinkRequest
import com.agentflow.mobile.core.model.NotificationDeepLinkTarget
import com.agentflow.mobile.core.model.PairedDevice
import com.agentflow.mobile.core.model.PairingPayload
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.core.model.VpnTransportState
import com.agentflow.mobile.domain.repository.DeviceRepository
import com.agentflow.mobile.domain.repository.HostConnectionRepository
import com.agentflow.mobile.domain.repository.SessionExpiry
import com.agentflow.mobile.notification.ActiveDeviceIdentityStore
import com.agentflow.mobile.viewmodel.NotificationDeepLinkViewModel
import java.security.KeyPairGenerator
import java.security.Signature
import java.util.concurrent.CountDownLatch
import java.util.concurrent.Executors
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicInteger
import java.util.concurrent.atomic.AtomicReference
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.advanceUntilIdle
import kotlinx.coroutines.test.resetMain
import kotlinx.coroutines.test.runTest
import kotlinx.coroutines.test.setMain
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test

@OptIn(ExperimentalCoroutinesApi::class)
class BiometricPromptCoordinatorContractTest {

    private val testDispatcher = StandardTestDispatcher()

    @Before
    fun setUp() {
        Dispatchers.setMain(testDispatcher)
    }

    @After
    fun tearDown() {
        Dispatchers.resetMain()
    }

    private class SimulatedAndroidXBiometricActivityHost(
        var strongAvailable: Boolean = true,
        var deferMainPosts: Boolean = false,
    ) {
        private data class RegisteredCallbacks(
            val onSucceeded: (BiometricPrompt.AuthenticationResult?) -> Unit,
            val onError: (Int, CharSequence) -> Unit,
        )

        private var currentActivityId: Int = 1
        private val tokensByActivity = mutableMapOf<Int, Any>()
        private val channelCreationsByActivity = mutableMapOf<Int, Int>()
        private val cancelCallsByActivity = mutableMapOf<Int, Int>()
        private val callbacksByActivity = mutableMapOf<Int, RegisteredCallbacks>()
        private var registeredOnSucceeded: ((BiometricPrompt.AuthenticationResult?) -> Unit)? = null
        private var registeredOnError: ((Int, CharSequence) -> Unit)? = null
        private val deferredMainActions = ArrayDeque<() -> Unit>()

        var activeOsPromptTitle: String? = null
            private set
        var authenticateCalls: Int = 0
            private set
        var cancelCalls: Int = 0
            private set
        var postToMainCalls: Int = 0
            private set

        fun currentActivityToken(): Any = tokensByActivity.getOrPut(currentActivityId) { Any() }

        fun channelCreationsForActivity(activityId: Int): Int =
            channelCreationsByActivity[activityId] ?: 0

        fun cancelCallsForActivity(activityId: Int): Int =
            cancelCallsByActivity[activityId] ?: 0

        fun rotateToNextActivity(): Any {
            currentActivityId += 1
            registeredOnSucceeded = null
            registeredOnError = null
            return currentActivityToken()
        }

        fun createNewActivityInstanceAfterDestroy(): Any {
            activeOsPromptTitle = null
            currentActivityId += 1
            registeredOnSucceeded = null
            registeredOnError = null
            return currentActivityToken()
        }

        fun drainMainPosts() {
            while (true) {
                val next = synchronized(deferredMainActions) {
                    if (deferredMainActions.isEmpty()) null else deferredMainActions.removeFirst()
                } ?: break
                next()
            }
        }

        fun factoryForCurrentActivity(): BiometricPromptChannelFactory {
            val activityId = currentActivityId
            return object : BiometricPromptChannelFactory {
                override fun isStrongAvailable(): Boolean = strongAvailable

                override fun postToMain(action: () -> Unit) {
                    postToMainCalls += 1
                    if (deferMainPosts) {
                        synchronized(deferredMainActions) {
                            deferredMainActions.addLast(action)
                        }
                    } else {
                        action()
                    }
                }

                override fun createChannel(
                    onSucceeded: (BiometricPrompt.AuthenticationResult?) -> Unit,
                    onError: (Int, CharSequence) -> Unit,
                ): BiometricPromptChannel {
                    channelCreationsByActivity[activityId] =
                        (channelCreationsByActivity[activityId] ?: 0) + 1
                    registeredOnSucceeded = onSucceeded
                    registeredOnError = onError
                    callbacksByActivity[activityId] = RegisteredCallbacks(onSucceeded, onError)
                    return object : BiometricPromptChannel {
                        override fun authenticate(
                            title: String,
                            subtitle: String,
                            cryptoObject: BiometricPrompt.CryptoObject?,
                        ) {
                            authenticateCalls += 1
                            activeOsPromptTitle = title
                        }

                        override fun cancelAuthentication() {
                            cancelCalls += 1
                            cancelCallsByActivity[activityId] =
                                (cancelCallsByActivity[activityId] ?: 0) + 1
                        }
                    }
                }
            }
        }

        fun simulateLateTerminalFromActivity(activityId: Int, succeeded: Boolean) {
            val cbs = checkNotNull(callbacksByActivity[activityId]) {
                "No callbacks recorded for activity#$activityId"
            }
            if (succeeded) {
                cbs.onSucceeded(null)
            } else {
                cbs.onError(BiometricPrompt.ERROR_CANCELED, "late canceled from activity#$activityId")
            }
        }

        fun simulateOsPromptSucceeded(result: BiometricPrompt.AuthenticationResult? = null) {
            check(activeOsPromptTitle != null) { "No active OS biometric prompt" }
            val callback = checkNotNull(registeredOnSucceeded) { "No BiometricPrompt callback registered" }
            activeOsPromptTitle = null
            callback(result)
        }

        fun simulateOsPromptError(
            errorCode: Int = BiometricPrompt.ERROR_CANCELED,
            message: CharSequence = "canceled",
        ) {
            check(activeOsPromptTitle != null) { "No active OS biometric prompt" }
            val callback = checkNotNull(registeredOnError) { "No BiometricPrompt callback registered" }
            activeOsPromptTitle = null
            callback(errorCode, message)
        }
    }

    private class FakeHostRepo(initial: HostProfile) : HostConnectionRepository {
        override val profiles = MutableStateFlow(listOf(initial))
        override val activeProfile = MutableStateFlow<HostProfile?>(initial)
        override val vpnState = MutableStateFlow(VpnTransportState())
        override suspend fun saveAndActivateProfile(profile: HostProfile, bearerToken: String?) = Unit
        override suspend fun switchActiveHost(profileId: String) = requireNotNull(activeProfile.value)
        override suspend fun removeProfile(profileId: String) = Unit
        override suspend fun pairFromPayload(payload: PairingPayload, deviceLabel: String) =
            Result.success(requireNotNull(activeProfile.value))
        override suspend fun probeHost(baseUrl: String, bearerToken: String?) = HostProbeResult(reachable = true)
        override suspend fun activeBearerToken() = "tok"
        override suspend fun signOutActiveDevice() = Result.success(Unit)
        override suspend fun previewHost(baseUrl: String) = HostPreview()
    }

    private class FakeDeviceRepo(private val deviceId: String = "dev-A") : DeviceRepository {
        override suspend fun load(): Result<DeviceOverview> = Result.success(
            DeviceOverview(
                devices = listOf(
                    PairedDevice(
                        id = deviceId,
                        label = "Android A",
                        scope = "mobile:standard",
                        lastSeenEpochMs = 1_000L,
                        isCurrent = true,
                        biometricKeyRegistered = true,
                    ),
                ),
                apnsEnabled = false,
                fcmEnabled = false,
            ),
        )

        override suspend fun revokeCurrent(): Result<Unit> = Result.success(Unit)
    }

    private fun testHost() = HostProfile(
        id = "host-A",
        displayName = "Host A",
        baseUrl = "http://127.0.0.1:19387",
        transportKind = TailscaleTransportKind.TAILSCALE_MAGIC_DNS,
        environmentId = "env-A",
        scope = "mobile:standard",
        isActive = true,
        pairedAtEpochMs = 100L,
    )

    private fun approvalRequest(approvalId: String, deliveryId: String) = NotificationDeepLinkRequest(
        target = NotificationDeepLinkTarget.Approval(approvalId = approvalId, cardId = "card_$approvalId"),
        deliveryId = deliveryId,
        expectedHostId = "host-A",
        expectedEnvironmentId = "env-A",
        expectedDeviceId = "dev-A",
        requiresBiometricUnlock = true,
        fromLockScreen = true,
    )

    private fun createViewModel(): NotificationDeepLinkViewModel {
        val store = ActiveDeviceIdentityStore().apply {
            updateDeviceId("host-A", "dev-A")
            updateReachability("host-A", true)
        }
        return NotificationDeepLinkViewModel(
            hostRepository = FakeHostRepo(testHost()),
            sessionExpiry = SessionExpiry(),
            deviceIdentityStore = store,
            deviceRepository = FakeDeviceRepo("dev-A"),
            hydrationTimeoutMs = 1_000L,
        )
    }

    private fun attachCoordinator(
        coordinator: ActivityBiometricCoordinator,
        host: SimulatedAndroidXBiometricActivityHost,
        vm: NotificationDeepLinkViewModel,
    ) {
        coordinator.attachHost(
            hostToken = host.currentActivityToken(),
            channelFactory = host.factoryForCurrentActivity(),
            onDeepLinkResult = { succeeded, available, deliveryId, authGeneration ->
                vm.onBiometricResult(
                    succeeded = succeeded,
                    biometricAvailable = available,
                    expectedDeliveryId = deliveryId,
                    expectedAuthGeneration = authGeneration,
                )
            },
        )
    }

    private fun syncGateToCoordinator(
        coordinator: ActivityBiometricCoordinator,
        vm: NotificationDeepLinkViewModel,
    ) {
        val gate = vm.machineState.value.gate
        if (gate is NotificationDeepLinkGateState.LockedPendingAuth) {
            coordinator.requestDeepLinkAuth(
                deliveryId = gate.request.deliveryId,
                authGeneration = gate.authGeneration,
                title = gate.promptTitle,
                subtitle = gate.promptSubtitle,
            )
        } else {
            coordinator.clearDeepLinkAuth()
        }
    }

    private fun dummyCryptoObject(): BiometricPrompt.CryptoObject {
        val kpg = KeyPairGenerator.getInstance("RSA")
        kpg.initialize(2048)
        val kp = kpg.generateKeyPair()
        val sig = Signature.getInstance("SHA256withRSA").apply { initSign(kp.private) }
        return BiometricPrompt.CryptoObject(sig)
    }

    @Test
    fun androidxContractControlSecondPromptOverwritesFirstCallback() {
        val host = SimulatedAndroidXBiometricActivityHost()
        val factory = host.factoryForCurrentActivity()
        val delivered = mutableListOf<String>()

        val naivePromptA = factory.createChannel(
            onSucceeded = { delivered += "A" },
            onError = { _, _ -> delivered += "A_ERR" },
        )
        naivePromptA.authenticate(title = "Prompt A", subtitle = "Sub A")

        val naivePromptB = factory.createChannel(
            onSucceeded = { delivered += "B_HIJACKED_FROM_A" },
            onError = { _, _ -> delivered += "B_ERR" },
        )
        assertEquals(2, host.channelCreationsForActivity(1))
        assertEquals("Prompt A", host.activeOsPromptTitle)

        host.simulateOsPromptSucceeded()
        assertEquals(listOf("B_HIJACKED_FROM_A"), delivered)
        naivePromptB.cancelAuthentication()
    }

    @Test
    fun inFlightADoesNotDeliverResultToReplacementBOnRaceOrCancelAndReentryABA() = runTest(testDispatcher) {
        val host = SimulatedAndroidXBiometricActivityHost()
        val vm = createViewModel()
        val coordinator = ActivityBiometricCoordinator()
        attachCoordinator(coordinator, host, vm)
        advanceUntilIdle()

        vm.receiveRequest(approvalRequest("apr_A", "deliv-A"))
        val gateA = vm.machineState.value.gate as NotificationDeepLinkGateState.LockedPendingAuth
        syncGateToCoordinator(coordinator, vm)
        assertEquals(1, host.channelCreationsForActivity(1))
        assertEquals(1, host.authenticateCalls)
        assertEquals("deliv-A" to gateA.authGeneration, coordinator.activeDeepLinkGenerationForTest())

        vm.receiveRequest(approvalRequest("apr_B", "deliv-B"))
        val gateB = vm.machineState.value.gate as NotificationDeepLinkGateState.LockedPendingAuth
        syncGateToCoordinator(coordinator, vm)

        assertEquals(1, host.channelCreationsForActivity(1))
        assertEquals(1, host.authenticateCalls)
        assertEquals(1, host.cancelCalls)
        assertEquals("deliv-A" to gateA.authGeneration, coordinator.activeDeepLinkGenerationForTest())

        host.simulateOsPromptSucceeded()

        val stillLockedB = vm.machineState.value.gate as NotificationDeepLinkGateState.LockedPendingAuth
        assertEquals("deliv-B", stillLockedB.request.deliveryId)
        assertEquals(gateB.authGeneration, stillLockedB.authGeneration)
        assertEquals(2, host.authenticateCalls)
        assertEquals("deliv-B" to gateB.authGeneration, coordinator.activeDeepLinkGenerationForTest())

        vm.receiveRequest(approvalRequest("apr_A", "deliv-A"))
        val gateA2 = vm.machineState.value.gate as NotificationDeepLinkGateState.LockedPendingAuth
        assertTrue(gateA2.authGeneration > gateB.authGeneration)
        syncGateToCoordinator(coordinator, vm)

        assertEquals(1, host.channelCreationsForActivity(1))
        assertEquals(2, host.authenticateCalls)
        assertEquals(2, host.cancelCalls)

        host.simulateOsPromptSucceeded()

        val stillLockedA2 = vm.machineState.value.gate as NotificationDeepLinkGateState.LockedPendingAuth
        assertEquals("deliv-A", stillLockedA2.request.deliveryId)
        assertEquals(gateA2.authGeneration, stillLockedA2.authGeneration)
        assertEquals(3, host.authenticateCalls)
        assertEquals("deliv-A" to gateA2.authGeneration, coordinator.activeDeepLinkGenerationForTest())

        host.simulateOsPromptSucceeded()
        val routedA2 = vm.machineState.value.gate as NotificationDeepLinkGateState.ReadyToRoute
        assertEquals("deliv-A", routedA2.request.deliveryId)
        assertEquals(1, host.channelCreationsForActivity(1))
    }

    @Test
    fun replacementWaitsForPromptDismissalAndUsesOnlyTheLatestGeneration() {
        val host = SimulatedAndroidXBiometricActivityHost(deferMainPosts = true)
        val coordinator = ActivityBiometricCoordinator()
        val results = mutableListOf<Triple<String, Long, Boolean>>()
        coordinator.attachHost(host.currentActivityToken(), host.factoryForCurrentActivity()) { ok, _, id, generation ->
            results += Triple(id, generation, ok)
        }

        coordinator.requestDeepLinkAuth("A", 1L, "A", "")
        assertEquals("A", host.activeOsPromptTitle)
        assertEquals(0, host.postToMainCalls)
        coordinator.requestDeepLinkAuth("B", 2L, "B", "")
        assertEquals(1, host.cancelCalls)
        host.simulateOsPromptError()
        assertEquals(1, host.postToMainCalls)
        assertEquals(1, host.authenticateCalls)
        assertEquals(null, coordinator.activeDeepLinkGenerationForTest())

        coordinator.requestDeepLinkAuth("A", 3L, "A", "")
        assertEquals(1, host.authenticateCalls)
        host.drainMainPosts()
        assertEquals(2, host.authenticateCalls)
        assertEquals("A" to 3L, coordinator.activeDeepLinkGenerationForTest())
        host.simulateOsPromptSucceeded()
        assertEquals(listOf(Triple("A", 1L, false), Triple("A", 3L, true)), results)
    }

    @Test
    fun leavingTheActivityDuringPromptDismissalDropsPendingAuthentication() {
        val host = SimulatedAndroidXBiometricActivityHost(deferMainPosts = true)
        val coordinator = ActivityBiometricCoordinator()
        coordinator.attachHost(host.currentActivityToken(), host.factoryForCurrentActivity()) { ok, _, _, _ ->
            assertFalse(ok)
        }
        coordinator.requestDeepLinkAuth("A", 1L, "A", "")
        coordinator.requestDeepLinkAuth("B", 2L, "B", "")
        host.simulateOsPromptSucceeded()
        coordinator.onHostBackgrounded()
        host.drainMainPosts()
        assertEquals(1, host.authenticateCalls)
        assertEquals(null, coordinator.activeDeepLinkGenerationForTest())
        coordinator.requestDeepLinkAuth("C", 3L, "C", "")
        assertEquals(2, host.authenticateCalls)
        assertEquals("C" to 3L, coordinator.activeDeepLinkGenerationForTest())
        host.simulateOsPromptError()
        assertEquals(null, coordinator.activeDeepLinkGenerationForTest())
    }

    @Test
    fun pendingReplacementSurvivesRotationAndRejectsCompetingPrompts() {
        val host = SimulatedAndroidXBiometricActivityHost(deferMainPosts = true)
        val coordinator = ActivityBiometricCoordinator()
        val completed = mutableListOf<String>()
        fun attach() {
            coordinator.attachHost(host.currentActivityToken(), host.factoryForCurrentActivity()) { ok, _, id, _ ->
                if (ok) completed += id
            }
        }
        attach()
        coordinator.requestDeepLinkAuth("A", 1L, "A", "")
        coordinator.requestDeepLinkAuth("B", 2L, "B", "")
        host.simulateOsPromptError()
        var shellResult: Boolean? = null
        coordinator.requestShellAuth("Shell", "") { shellResult = it }
        assertEquals(false, shellResult)
        var signingFailed = false
        val token = coordinator.requestHardwareSign("Sign", "", dummyCryptoObject()) { signingFailed = it.isFailure }
        assertTrue(signingFailed)
        assertEquals(null, token)
        assertEquals(1, host.authenticateCalls)
        coordinator.detachHost(host.currentActivityToken(), changingConfigurations = true)
        host.rotateToNextActivity()
        attach()
        assertEquals("B" to 2L, coordinator.activeDeepLinkGenerationForTest())
        host.drainMainPosts()
        assertEquals(2, host.authenticateCalls)
        assertEquals("B", host.activeOsPromptTitle)
        host.simulateOsPromptSucceeded()
        assertEquals(listOf("B"), completed)
    }

    @Test
    fun rotationPreservesInFlightAAndRebindsSingleCallbackWithoutLeakingToB() = runTest(testDispatcher) {
        val host = SimulatedAndroidXBiometricActivityHost()
        val vm = createViewModel()
        val coordinator = ActivityBiometricCoordinator()
        val activity1 = host.currentActivityToken()
        attachCoordinator(coordinator, host, vm)
        advanceUntilIdle()

        vm.receiveRequest(approvalRequest("apr_rot_A", "deliv-rot-A"))
        val gateA = vm.machineState.value.gate as NotificationDeepLinkGateState.LockedPendingAuth
        syncGateToCoordinator(coordinator, vm)
        assertEquals(1, host.channelCreationsForActivity(1))
        assertEquals(1, host.authenticateCalls)

        coordinator.detachHost(hostToken = activity1, changingConfigurations = true)
        val activity2 = host.rotateToNextActivity()
        attachCoordinator(coordinator, host, vm)
        syncGateToCoordinator(coordinator, vm)

        assertEquals(1, host.channelCreationsForActivity(2))
        assertEquals(1, host.authenticateCalls)
        assertEquals(0, host.cancelCalls)
        assertEquals("deliv-rot-A" to gateA.authGeneration, coordinator.activeDeepLinkGenerationForTest())

        host.simulateOsPromptSucceeded()
        val routedA = vm.machineState.value.gate as NotificationDeepLinkGateState.ReadyToRoute
        assertEquals("deliv-rot-A", routedA.request.deliveryId)
        vm.onRouteConsumed("deliv-rot-A")

        vm.receiveRequest(approvalRequest("apr_rot_A2", "deliv-rot-A2"))
        val gateA2 = vm.machineState.value.gate as NotificationDeepLinkGateState.LockedPendingAuth
        syncGateToCoordinator(coordinator, vm)
        assertEquals(2, host.authenticateCalls)

        coordinator.detachHost(hostToken = activity2, changingConfigurations = true)
        host.rotateToNextActivity()
        attachCoordinator(coordinator, host, vm)
        syncGateToCoordinator(coordinator, vm)
        assertEquals(1, host.channelCreationsForActivity(3))
        assertEquals(2, host.authenticateCalls)

        vm.receiveRequest(approvalRequest("apr_rot_B", "deliv-rot-B"))
        val gateB = vm.machineState.value.gate as NotificationDeepLinkGateState.LockedPendingAuth
        syncGateToCoordinator(coordinator, vm)

        assertEquals(1, host.channelCreationsForActivity(3))
        assertEquals(2, host.authenticateCalls)
        assertEquals(1, host.cancelCalls)
        assertEquals("deliv-rot-A2" to gateA2.authGeneration, coordinator.activeDeepLinkGenerationForTest())

        host.simulateOsPromptSucceeded()

        val stillLockedB = vm.machineState.value.gate as NotificationDeepLinkGateState.LockedPendingAuth
        assertEquals("deliv-rot-B", stillLockedB.request.deliveryId)
        assertEquals(gateB.authGeneration, stillLockedB.authGeneration)
        assertEquals(3, host.authenticateCalls)

        host.simulateOsPromptSucceeded()
        val routedB = vm.machineState.value.gate as NotificationDeepLinkGateState.ReadyToRoute
        assertEquals("deliv-rot-B", routedB.request.deliveryId)
    }

    @Test
    fun retryAfterBlockedStartsCleanSecondAttemptOnSameSingleChannel() = runTest(testDispatcher) {
        val host = SimulatedAndroidXBiometricActivityHost()
        val vm = createViewModel()
        val coordinator = ActivityBiometricCoordinator()
        attachCoordinator(coordinator, host, vm)
        advanceUntilIdle()

        vm.receiveRequest(approvalRequest("apr_retry", "deliv-retry"))
        val firstGate = vm.machineState.value.gate as NotificationDeepLinkGateState.LockedPendingAuth
        syncGateToCoordinator(coordinator, vm)
        assertEquals(1, host.authenticateCalls)

        host.simulateOsPromptError(BiometricPrompt.ERROR_USER_CANCELED, "user canceled")
        val blocked = vm.machineState.value.gate as NotificationDeepLinkGateState.Blocked
        assertEquals(NotificationDeepLinkBlockReason.BIOMETRIC_CANCELLED, blocked.reason)
        assertTrue(blocked.canRetryAuth)
        assertEquals(firstGate.authGeneration + 1L, blocked.authGeneration)

        vm.retryAuth()
        val retryGate = vm.machineState.value.gate as NotificationDeepLinkGateState.LockedPendingAuth
        assertEquals(blocked.authGeneration + 1L, retryGate.authGeneration)
        syncGateToCoordinator(coordinator, vm)

        assertEquals(1, host.channelCreationsForActivity(1))
        assertEquals(2, host.authenticateCalls)

        host.simulateOsPromptSucceeded()
        val routed = vm.machineState.value.gate as NotificationDeepLinkGateState.ReadyToRoute
        assertEquals("deliv-retry", routed.request.deliveryId)
    }

    @Test
    fun contentionWithShellActionAndHardwareSignProducesZeroCrossAuthorizations() = runTest(testDispatcher) {
        val host = SimulatedAndroidXBiometricActivityHost()
        val vm = createViewModel()
        val coordinator = ActivityBiometricCoordinator()
        attachCoordinator(coordinator, host, vm)
        advanceUntilIdle()

        var crossAuthorizations = 0

        var shellResult1: Boolean? = null
        coordinator.requestShellAuth(title = "Shell Approval", subtitle = "Approve") { shellResult1 = it }
        assertEquals(1, host.channelCreationsForActivity(1))
        assertEquals(1, host.authenticateCalls)

        vm.receiveRequest(approvalRequest("apr_dl_1", "deliv-dl-1"))
        syncGateToCoordinator(coordinator, vm)
        assertEquals(1, host.channelCreationsForActivity(1))
        assertEquals(1, host.authenticateCalls)
        assertEquals(1, host.cancelCalls)

        host.simulateOsPromptSucceeded()
        if (shellResult1 == true) crossAuthorizations += 1
        if (vm.machineState.value.gate is NotificationDeepLinkGateState.ReadyToRoute) crossAuthorizations += 1
        assertEquals(false, shellResult1)
        assertTrue(vm.machineState.value.gate is NotificationDeepLinkGateState.LockedPendingAuth)
        assertEquals(2, host.authenticateCalls)

        var competingShellResult: Boolean? = null
        coordinator.requestShellAuth(title = "Competing Shell", subtitle = "Diff") { competingShellResult = it }
        assertEquals(false, competingShellResult)
        assertEquals(1, host.channelCreationsForActivity(1))
        assertEquals(2, host.authenticateCalls)
        assertEquals(1, host.cancelCalls)

        host.simulateOsPromptSucceeded()
        val routed1 = vm.machineState.value.gate as NotificationDeepLinkGateState.ReadyToRoute
        assertEquals("deliv-dl-1", routed1.request.deliveryId)
        vm.onRouteConsumed("deliv-dl-1")

        var hardwareSignResult1: Result<BiometricPrompt.AuthenticationResult?>? = null
        val hwToken = coordinator.requestHardwareSign(
            title = "Hardware Sign",
            subtitle = "Sign challenge",
            cryptoObject = dummyCryptoObject(),
        ) { hardwareSignResult1 = it }
        assertTrue(hwToken != null)
        assertEquals(1, host.channelCreationsForActivity(1))
        assertEquals(3, host.authenticateCalls)

        vm.receiveRequest(approvalRequest("apr_dl_2", "deliv-dl-2"))
        syncGateToCoordinator(coordinator, vm)
        assertEquals(1, host.channelCreationsForActivity(1))
        assertEquals(3, host.authenticateCalls)
        assertEquals(2, host.cancelCalls)

        host.simulateOsPromptSucceeded()
        if (hardwareSignResult1?.isSuccess == true) crossAuthorizations += 1
        if (vm.machineState.value.gate is NotificationDeepLinkGateState.ReadyToRoute) crossAuthorizations += 1
        assertTrue(hardwareSignResult1?.isFailure == true)
        assertTrue(vm.machineState.value.gate is NotificationDeepLinkGateState.LockedPendingAuth)
        assertEquals(4, host.authenticateCalls)

        var competingHwResult: Result<BiometricPrompt.AuthenticationResult?>? = null
        val rejectedHwToken = coordinator.requestHardwareSign(
            title = "Competing Sign",
            subtitle = "Competing",
            cryptoObject = dummyCryptoObject(),
        ) { competingHwResult = it }
        assertEquals(null, rejectedHwToken)
        assertTrue(competingHwResult?.isFailure == true)
        assertEquals(1, host.channelCreationsForActivity(1))
        assertEquals(4, host.authenticateCalls)
        assertEquals(2, host.cancelCalls)

        host.simulateOsPromptSucceeded()
        val routed2 = vm.machineState.value.gate as NotificationDeepLinkGateState.ReadyToRoute
        assertEquals("deliv-dl-2", routed2.request.deliveryId)
        assertEquals(0, crossAuthorizations)
    }

    @Test
    fun nonConfigBackgroundCancelsInFlightAndPreventsStaleUnlock() = runTest(testDispatcher) {
        val host = SimulatedAndroidXBiometricActivityHost()
        val vm = createViewModel()
        val coordinator = ActivityBiometricCoordinator()
        val act1 = host.currentActivityToken()
        attachCoordinator(coordinator, host, vm)
        advanceUntilIdle()

        vm.receiveRequest(approvalRequest("apr_bg", "deliv-bg"))
        val gen1 = (vm.machineState.value.gate as NotificationDeepLinkGateState.LockedPendingAuth).authGeneration
        syncGateToCoordinator(coordinator, vm)
        assertEquals(1, host.authenticateCalls)
        assertEquals(0, host.cancelCalls)

        coordinator.onHostBackgrounded()
        vm.onBackgroundOrScreenOff()
        val gen2 = (vm.machineState.value.gate as NotificationDeepLinkGateState.LockedPendingAuth).authGeneration
        assertEquals(gen1 + 1L, gen2)
        assertEquals(1, host.cancelCalls)

        host.simulateOsPromptSucceeded()
        val stillLocked = vm.machineState.value.gate as NotificationDeepLinkGateState.LockedPendingAuth
        assertEquals(gen2, stillLocked.authGeneration)
        assertEquals(1, host.authenticateCalls)

        vm.onBiometricResult(
            succeeded = true,
            biometricAvailable = true,
            expectedDeliveryId = "deliv-bg",
            expectedAuthGeneration = gen1,
        )
        assertEquals(gen2, (vm.machineState.value.gate as NotificationDeepLinkGateState.LockedPendingAuth).authGeneration)

        syncGateToCoordinator(coordinator, vm)
        assertEquals(2, host.authenticateCalls)

        coordinator.detachHost(hostToken = act1, changingConfigurations = true)
        host.rotateToNextActivity()
        attachCoordinator(coordinator, host, vm)
        syncGateToCoordinator(coordinator, vm)
        assertEquals(2, host.authenticateCalls)
        assertEquals(1, host.channelCreationsForActivity(2))

        host.simulateOsPromptSucceeded()
        val routed = vm.machineState.value.gate as NotificationDeepLinkGateState.ReadyToRoute
        assertEquals("deliv-bg", routed.request.deliveryId)
        assertFalse(host.channelCreationsForActivity(1) > 1)
    }

    @Test
    fun disposedHostALateTerminalNeverConsumesNewHostBRequestWhileRotationRebinds() = runTest(testDispatcher) {
        val host = SimulatedAndroidXBiometricActivityHost()
        val vm = createViewModel()
        val coordinator = ActivityBiometricCoordinator()
        val hostA = host.currentActivityToken()
        attachCoordinator(coordinator, host, vm)
        advanceUntilIdle()

        vm.receiveRequest(approvalRequest("apr_host_a", "deliv-host-a"))
        syncGateToCoordinator(coordinator, vm)
        assertEquals(1, host.authenticateCalls)

        coordinator.detachHost(hostToken = hostA, changingConfigurations = false)
        assertEquals(1, host.cancelCalls)

        val hostB = host.createNewActivityInstanceAfterDestroy()
        attachCoordinator(coordinator, host, vm)
        vm.receiveRequest(approvalRequest("apr_host_b", "deliv-host-b"))
        val gateB = vm.machineState.value.gate as NotificationDeepLinkGateState.LockedPendingAuth
        syncGateToCoordinator(coordinator, vm)
        assertEquals(2, host.authenticateCalls)
        assertEquals("deliv-host-b" to gateB.authGeneration, coordinator.activeDeepLinkGenerationForTest())

        host.simulateLateTerminalFromActivity(activityId = 1, succeeded = false)
        host.simulateLateTerminalFromActivity(activityId = 1, succeeded = true)

        val stillLockedB = vm.machineState.value.gate as NotificationDeepLinkGateState.LockedPendingAuth
        assertEquals("deliv-host-b", stillLockedB.request.deliveryId)
        assertEquals(gateB.authGeneration, stillLockedB.authGeneration)
        assertEquals("deliv-host-b" to gateB.authGeneration, coordinator.activeDeepLinkGenerationForTest())

        coordinator.detachHost(hostToken = hostB, changingConfigurations = true)
        host.rotateToNextActivity()
        attachCoordinator(coordinator, host, vm)
        syncGateToCoordinator(coordinator, vm)
        assertEquals(2, host.authenticateCalls)

        host.simulateLateTerminalFromActivity(activityId = 2, succeeded = true)
        assertTrue(vm.machineState.value.gate is NotificationDeepLinkGateState.LockedPendingAuth)

        host.simulateOsPromptSucceeded()
        val routedB = vm.machineState.value.gate as NotificationDeepLinkGateState.ReadyToRoute
        assertEquals("deliv-host-b", routedB.request.deliveryId)
    }

    @Test
    fun offMainCancellationRacingWithMainCompletionIsThreadSafeAndNeverCancelsNextAttempt() = runTest(testDispatcher) {
        val deferredHost = SimulatedAndroidXBiometricActivityHost(deferMainPosts = true)
        val vm = createViewModel()
        val coordinator = ActivityBiometricCoordinator()
        attachCoordinator(coordinator, deferredHost, vm)
        advanceUntilIdle()

        val firstDeliveryCount = AtomicInteger(0)
        val firstOutcome = AtomicReference<Result<BiometricPrompt.AuthenticationResult?>?>(null)
        val token1 = checkNotNull(
            coordinator.requestHardwareSign(
                title = "Sign 1",
                subtitle = "Hardware 1",
                cryptoObject = dummyCryptoObject(),
            ) { res ->
                firstDeliveryCount.incrementAndGet()
                firstOutcome.set(res)
            },
        )
        assertEquals(1, deferredHost.authenticateCalls)

        val bgExecutor = Executors.newSingleThreadExecutor()
        try {
            val cancelSubmitted = CountDownLatch(1)
            bgExecutor.execute {
                coordinator.cancelAttemptByToken(token1)
                cancelSubmitted.countDown()
            }
            assertTrue(cancelSubmitted.await(3, TimeUnit.SECONDS))
            assertEquals(1, deferredHost.postToMainCalls)
            assertEquals(0, deferredHost.cancelCalls)

            deferredHost.simulateOsPromptSucceeded()
            assertEquals(1, firstDeliveryCount.get())
            assertTrue(firstOutcome.get()?.isFailure == true)

            val secondOutcome = AtomicReference<Result<BiometricPrompt.AuthenticationResult?>?>(null)
            val token2 = checkNotNull(
                coordinator.requestHardwareSign(
                    title = "Sign 2",
                    subtitle = "Hardware 2",
                    cryptoObject = dummyCryptoObject(),
                ) { res -> secondOutcome.set(res) },
            )
            assertTrue(token2 > token1)
            assertEquals(2, deferredHost.authenticateCalls)

            deferredHost.drainMainPosts()
            assertEquals(0, deferredHost.cancelCalls)

            deferredHost.simulateOsPromptSucceeded()
            assertTrue(secondOutcome.get()?.isSuccess == true)

            val raceHost = SimulatedAndroidXBiometricActivityHost(deferMainPosts = false)
            val raceCoordinator = ActivityBiometricCoordinator()
            attachCoordinator(raceCoordinator, raceHost, vm)
            val crypto = dummyCryptoObject()
            repeat(64) {
                val deliveries = AtomicInteger(0)
                val tok = checkNotNull(
                    raceCoordinator.requestHardwareSign(
                        title = "Race",
                        subtitle = "Race",
                        cryptoObject = crypto,
                    ) { deliveries.incrementAndGet() },
                )
                val startGate = CountDownLatch(1)
                val doneGate = CountDownLatch(1)
                bgExecutor.execute {
                    startGate.await(3, TimeUnit.SECONDS)
                    raceCoordinator.cancelAttemptByToken(tok)
                    doneGate.countDown()
                }
                startGate.countDown()
                raceHost.simulateOsPromptSucceeded()
                assertTrue(doneGate.await(3, TimeUnit.SECONDS))
                assertEquals(1, deliveries.get())
            }
        } finally {
            bgExecutor.shutdownNow()
        }
    }

    @Test
    fun rotationDetachPendingCancelRedeliversExactlyOnceOnRebind() = runTest(testDispatcher) {
        val host = SimulatedAndroidXBiometricActivityHost(deferMainPosts = true)
        val vm = createViewModel()
        val coordinator = ActivityBiometricCoordinator()
        val act1 = host.currentActivityToken()
        attachCoordinator(coordinator, host, vm)
        advanceUntilIdle()

        val crypto = dummyCryptoObject()
        var oldApprovedCount = 0

        val outcome1 = AtomicReference<Result<BiometricPrompt.AuthenticationResult?>?>(null)
        val token1 = checkNotNull(
            coordinator.requestHardwareSign(
                title = "Sign Order 1",
                subtitle = "Detach then cancel",
                cryptoObject = crypto,
            ) { res ->
                if (res.isSuccess) oldApprovedCount += 1
                outcome1.set(res)
            },
        )
        assertEquals(1, host.authenticateCalls)

        coordinator.detachHost(hostToken = act1, changingConfigurations = true)
        coordinator.cancelAttemptByToken(token1)
        assertEquals(0, host.cancelCallsForActivity(1))

        val act2 = host.rotateToNextActivity()
        attachCoordinator(coordinator, host, vm)
        assertEquals(1, host.cancelCallsForActivity(2))

        coordinator.cancelAttemptByToken(token1)
        host.drainMainPosts()
        assertEquals(1, host.cancelCallsForActivity(2))

        host.simulateOsPromptSucceeded()
        assertTrue(outcome1.get()?.isFailure == true)
        assertEquals(0, oldApprovedCount)

        val outcomeAfterOrder1 = AtomicReference<Result<BiometricPrompt.AuthenticationResult?>?>(null)
        val tokenAfter1 = checkNotNull(
            coordinator.requestHardwareSign(
                title = "Sign After Order 1",
                subtitle = "Healthy next",
                cryptoObject = crypto,
            ) { res -> outcomeAfterOrder1.set(res) },
        )
        assertTrue(tokenAfter1 > token1)
        host.simulateOsPromptSucceeded()
        assertTrue(outcomeAfterOrder1.get()?.isSuccess == true)

        val outcome2 = AtomicReference<Result<BiometricPrompt.AuthenticationResult?>?>(null)
        val token2 = checkNotNull(
            coordinator.requestHardwareSign(
                title = "Sign Order 2",
                subtitle = "Post before detach, drain while detached",
                cryptoObject = crypto,
            ) { res ->
                if (res.isSuccess) oldApprovedCount += 1
                outcome2.set(res)
            },
        )
        coordinator.cancelAttemptByToken(token2)
        assertEquals(1, host.cancelCallsForActivity(2))

        coordinator.detachHost(hostToken = act2, changingConfigurations = true)
        host.drainMainPosts()
        assertEquals(1, host.cancelCallsForActivity(2))

        val act3 = host.rotateToNextActivity()
        attachCoordinator(coordinator, host, vm)
        assertEquals(1, host.cancelCallsForActivity(3))

        coordinator.cancelAttemptByToken(token2)
        host.drainMainPosts()
        assertEquals(1, host.cancelCallsForActivity(3))

        host.simulateOsPromptError(BiometricPrompt.ERROR_CANCELED, "canceled on act3")
        assertTrue(outcome2.get()?.isFailure == true)
        assertEquals(0, oldApprovedCount)

        val outcomeAfterOrder2 = AtomicReference<Result<BiometricPrompt.AuthenticationResult?>?>(null)
        val tokenAfter2 = checkNotNull(
            coordinator.requestHardwareSign(
                title = "Sign After Order 2",
                subtitle = "Healthy after order 2",
                cryptoObject = crypto,
            ) { res -> outcomeAfterOrder2.set(res) },
        )
        assertTrue(tokenAfter2 > token2)
        host.simulateOsPromptSucceeded()
        assertTrue(outcomeAfterOrder2.get()?.isSuccess == true)

        val outcome3 = AtomicReference<Result<BiometricPrompt.AuthenticationResult?>?>(null)
        val token3 = checkNotNull(
            coordinator.requestHardwareSign(
                title = "Sign Order 2b",
                subtitle = "Post before detach, drain after rebind",
                cryptoObject = crypto,
            ) { res ->
                if (res.isSuccess) oldApprovedCount += 1
                outcome3.set(res)
            },
        )
        coordinator.cancelAttemptByToken(token3)
        coordinator.detachHost(hostToken = act3, changingConfigurations = true)
        host.rotateToNextActivity()
        attachCoordinator(coordinator, host, vm)
        assertEquals(1, host.cancelCallsForActivity(4))

        host.drainMainPosts()
        assertEquals(1, host.cancelCallsForActivity(4))

        host.simulateOsPromptSucceeded()
        assertTrue(outcome3.get()?.isFailure == true)
        assertEquals(0, oldApprovedCount)
    }

    @Test
    fun overlappingAttachHostBBeforeDetachHostAFailsClosedHostAAndAllowsHostB() = runTest(testDispatcher) {
        val host = SimulatedAndroidXBiometricActivityHost()
        val vm = createViewModel()
        val coordinator = ActivityBiometricCoordinator()
        val crypto = dummyCryptoObject()

        val hostA = host.currentActivityToken()
        attachCoordinator(coordinator, host, vm)
        advanceUntilIdle()

        val hostAOutcome = AtomicReference<Result<BiometricPrompt.AuthenticationResult?>?>(null)
        val tokenA = checkNotNull(
            coordinator.requestHardwareSign(
                title = "Host A Sign",
                subtitle = "Overlap A",
                cryptoObject = crypto,
            ) { res -> hostAOutcome.set(res) },
        )
        assertTrue(tokenA > 0L)
        assertEquals(1, host.authenticateCalls)

        val hostB = host.createNewActivityInstanceAfterDestroy()
        attachCoordinator(coordinator, host, vm)
        assertTrue(hostAOutcome.get()?.isFailure == true)
        assertEquals(1, host.cancelCallsForActivity(1))

        host.simulateLateTerminalFromActivity(activityId = 1, succeeded = true)
        host.simulateLateTerminalFromActivity(activityId = 1, succeeded = false)
        coordinator.detachHost(hostToken = hostA, changingConfigurations = false)
        assertTrue(coordinator.hasAttachedHost())

        val hostBOutcome = AtomicReference<Result<BiometricPrompt.AuthenticationResult?>?>(null)
        val tokenB = checkNotNull(
            coordinator.requestHardwareSign(
                title = "Host B Sign",
                subtitle = "Overlap B",
                cryptoObject = crypto,
            ) { res -> hostBOutcome.set(res) },
        )
        assertTrue(tokenB > tokenA)
        assertEquals(2, host.authenticateCalls)
        host.simulateOsPromptSucceeded()
        assertTrue(hostBOutcome.get()?.isSuccess == true)

        vm.receiveRequest(approvalRequest("apr_overlap_b", "deliv-overlap-b"))
        syncGateToCoordinator(coordinator, vm)
        assertEquals(3, host.authenticateCalls)

        host.createNewActivityInstanceAfterDestroy()
        attachCoordinator(coordinator, host, vm)
        assertEquals(1, host.cancelCallsForActivity(2))

        host.simulateLateTerminalFromActivity(activityId = 2, succeeded = true)
        coordinator.detachHost(hostToken = hostB, changingConfigurations = false)
        assertTrue(coordinator.hasAttachedHost())
        assertTrue(vm.machineState.value.gate is NotificationDeepLinkGateState.LockedPendingAuth)

        vm.receiveRequest(approvalRequest("apr_overlap_c", "deliv-overlap-c"))
        syncGateToCoordinator(coordinator, vm)
        assertEquals(4, host.authenticateCalls)
        host.simulateOsPromptSucceeded()
        val routedC = vm.machineState.value.gate as NotificationDeepLinkGateState.ReadyToRoute
        assertEquals("deliv-overlap-c", routedC.request.deliveryId)
    }
}
