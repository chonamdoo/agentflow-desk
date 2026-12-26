package com.agentflow.mobile

import android.Manifest
import android.app.NotificationManager
import android.content.Context
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.unit.dp
import androidx.core.app.NotificationCompat
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.ActionClass
import com.agentflow.mobile.core.model.ActionDescriptor
import com.agentflow.mobile.core.model.BotApprovalItem
import com.agentflow.mobile.core.model.DeskSnapshot
import com.agentflow.mobile.core.model.DeviceOverview
import com.agentflow.mobile.core.model.EstopState
import com.agentflow.mobile.core.model.HostPreview
import com.agentflow.mobile.core.model.HostProbeResult
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.NotificationDeepLinkBlockReason
import com.agentflow.mobile.core.model.NotificationDeepLinkGateState
import com.agentflow.mobile.core.model.NotificationDeepLinkParser
import com.agentflow.mobile.core.model.NotificationDeepLinkRequest
import com.agentflow.mobile.core.model.NotificationDeepLinkTarget
import com.agentflow.mobile.core.model.PairedDevice
import com.agentflow.mobile.core.model.PairingPayload
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.core.model.VpnTransportState
import com.agentflow.mobile.domain.repository.DeskSnapshotRepository
import com.agentflow.mobile.domain.repository.DeviceRepository
import com.agentflow.mobile.domain.repository.HostConnectionRepository
import com.agentflow.mobile.domain.repository.PushQuietHours
import com.agentflow.mobile.domain.repository.PushRegistrationRepository
import com.agentflow.mobile.domain.repository.SessionExpiry
import com.agentflow.mobile.domain.usecase.LoadHomeDashboardUseCase
import com.agentflow.mobile.domain.usecase.OrderApprovalsNarrowFirstUseCase
import com.agentflow.mobile.notification.ActiveDeviceIdentityStore
import com.agentflow.mobile.notification.ApprovalNotifier
import com.agentflow.mobile.prefs.DevicePrefs
import com.agentflow.mobile.push.PushRegistrar
import com.agentflow.mobile.push.PushTokenSource
import com.agentflow.mobile.ui.components.NotificationDeepLinkGateOverlay
import com.agentflow.mobile.viewmodel.HomeViewModel
import com.agentflow.mobile.viewmodel.NotificationDeepLinkViewModel
import java.io.IOException
import java.time.LocalTime
import java.time.ZoneId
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
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.Shadows
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

@OptIn(ExperimentalCoroutinesApi::class)
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [34], qualifiers = "w360dp-h740dp-xhdpi")
class NotificationDeepLinkFlowAndNotifierTest {

    @get:Rule
    val composeRule = createComposeRule()

    private val testDispatcher = StandardTestDispatcher()

    @Before
    fun setUp() {
        Dispatchers.setMain(testDispatcher)
    }

    @After
    fun tearDown() {
        Dispatchers.resetMain()
    }

    private class FakeHostRepo(initial: HostProfile?) : HostConnectionRepository {
        override val profiles = MutableStateFlow(listOfNotNull(initial))
        override val activeProfile = MutableStateFlow(initial)
        override val vpnState = MutableStateFlow(VpnTransportState())
        override suspend fun saveAndActivateProfile(profile: HostProfile, bearerToken: String?) = Unit
        override suspend fun switchActiveHost(profileId: String) = requireNotNull(activeProfile.value)
        override suspend fun removeProfile(profileId: String) = Unit
        override suspend fun pairFromPayload(payload: PairingPayload, deviceLabel: String) = Result.success(requireNotNull(activeProfile.value))
        override suspend fun probeHost(baseUrl: String, bearerToken: String?) = HostProbeResult(reachable = true)
        override suspend fun activeBearerToken() = "tok"
        override suspend fun signOutActiveDevice() = Result.success(Unit)
        override suspend fun previewHost(baseUrl: String) = HostPreview()
    }

    private class FakeDeviceRepo(var currentDeviceId: String = "dev-A") : DeviceRepository {
        var loadCalls = 0
        override suspend fun load(): Result<DeviceOverview> {
            loadCalls += 1
            return Result.success(
                DeviceOverview(
                    devices = listOf(
                        PairedDevice(
                            id = currentDeviceId,
                            label = "Android",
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
        }

        override suspend fun revokeCurrent(): Result<Unit> = Result.success(Unit)
    }

    private fun hostProfile(
        id: String = "host-1",
        envId: String? = "env-1",
        scope: String = "mobile:standard",
        pairedAt: Long = 100L,
    ) = HostProfile(
        id = id,
        displayName = "desk.tail9f.ts.net",
        baseUrl = "https://desk.tail9f.ts.net",
        transportKind = TailscaleTransportKind.TAILSCALE_MAGIC_DNS,
        environmentId = envId,
        scope = scope,
        isActive = true,
        pairedAtEpochMs = pairedAt,
    )

    private fun sampleApproval(id: String = "apr_101") = BotApprovalItem(
        approvalId = id,
        cardId = "apr:$id",
        botId = "bot-ops",
        botDisplayName = "OpsBot",
        runId = "run-101",
        actionId = "act-101",
        descriptor = ActionDescriptor(
            actionClass = ActionClass.FINANCIAL,
            toolName = "pay_invoice",
            target = "vendor@example.test",
            reversible = false,
            tainted = false,
            payloadSha256 = "a".repeat(64),
            policyEpoch = 2,
        ),
        botProseNote = "",
        createdAtEpochMs = 1_000L,
        expiresAtEpochMs = 2_000_000_000_000L,
    )

    @Test
    fun homeAlertNewApprovalsDoesNotRecordDeniedPostAndDeliversBoundNotificationOnPermissionRegrant() {
        val app = RuntimeEnvironment.getApplication()
        val shadowApp = Shadows.shadowOf(app)
        val nm = app.getSystemService(Context.NOTIFICATION_SERVICE) as NotificationManager
        val shadowNm = Shadows.shadowOf(nm)
        val notifier = ApprovalNotifier(app)
        val prefs = DevicePrefs(app)
        prefs.setNotifiedApprovalIds(emptySet())
        val item = sampleApproval("apr_55")

        shadowApp.denyPermissions(Manifest.permission.POST_NOTIFICATIONS)
        HomeViewModel.alertNewApprovals(
            approvals = listOf(item),
            allowAlerts = true,
            devicePrefs = prefs,
            approvalNotifier = notifier,
            hostId = "host-1",
            environmentId = "env-1",
            deviceId = "dev-1",
        )
        assertEquals(0, shadowNm.allNotifications.size)
        assertTrue(prefs.notifiedApprovalIds().isEmpty())
        assertTrue("apr_55" in notifier.deferredIds())

        shadowApp.grantPermissions(Manifest.permission.POST_NOTIFICATIONS)
        HomeViewModel.alertNewApprovals(
            approvals = listOf(item),
            allowAlerts = true,
            devicePrefs = prefs,
            approvalNotifier = notifier,
            hostId = "host-1",
            environmentId = "env-1",
            deviceId = "dev-1",
        )
        assertTrue("apr_55" in prefs.notifiedApprovalIds())
        assertTrue(notifier.deferredIds().isEmpty())
        assertEquals(1, shadowNm.allNotifications.size)

        val posted = shadowNm.allNotifications.first()
        assertEquals(NotificationCompat.VISIBILITY_PRIVATE, posted.visibility)
        assertNotNull(posted.publicVersion)
        assertEquals(
            "Nara · 확인 필요",
            posted.publicVersion.extras.getCharSequence(NotificationCompat.EXTRA_TITLE)?.toString(),
        )
        val pendingIntent = Shadows.shadowOf(posted.contentIntent).savedIntent
        val parsed = NotificationDeepLinkParser.parseUri(requireNotNull(pendingIntent.dataString))
        assertEquals("apr_55", (parsed?.target as? NotificationDeepLinkTarget.Approval)?.approvalId)
        assertEquals("host-1", parsed?.expectedHostId)
        assertEquals("env-1", parsed?.expectedEnvironmentId)
        assertEquals("dev-1", parsed?.expectedDeviceId)
    }

    @Test
    fun coldStartAsyncHostHydrationTransitionsFromAwaitingToLockedAndResolvesDeviceId() = runTest {
        val hostA = hostProfile(id = "host-A", envId = "env-A", scope = "mobile:standard", pairedAt = 100L)
        val hostRepo = FakeHostRepo(initial = null)
        val sessionExpiry = SessionExpiry()
        val identityStore = ActiveDeviceIdentityStore()
        val deviceRepo = FakeDeviceRepo(currentDeviceId = "dev-A")
        val vm = NotificationDeepLinkViewModel(
            hostRepository = hostRepo,
            sessionExpiry = sessionExpiry,
            deviceIdentityStore = identityStore,
            deviceRepository = deviceRepo,
            hydrationTimeoutMs = 1_500L,
        )

        val request = NotificationDeepLinkRequest(
            target = NotificationDeepLinkTarget.Approval(approvalId = "apr_cold"),
            deliveryId = "deliv-cold",
            expectedHostId = "host-A",
            expectedEnvironmentId = "env-A",
            expectedDeviceId = "dev-A",
            requiresBiometricUnlock = true,
            fromLockScreen = true,
        )
        vm.receiveRequest(request)
        assertTrue(vm.machineState.value.gate is NotificationDeepLinkGateState.AwaitingHostHydration)

        hostRepo.activeProfile.value = hostA
        advanceUntilIdle()

        assertTrue(deviceRepo.loadCalls >= 1)
        assertTrue(vm.machineState.value.gate is NotificationDeepLinkGateState.LockedPendingAuth)

        val unpairedRepo = FakeHostRepo(initial = null)
        val unpairedVm = NotificationDeepLinkViewModel(
            hostRepository = unpairedRepo,
            sessionExpiry = SessionExpiry(),
            deviceIdentityStore = ActiveDeviceIdentityStore(),
            deviceRepository = null,
            hydrationTimeoutMs = 500L,
        )
        unpairedVm.receiveRequest(request)
        assertTrue(unpairedVm.machineState.value.gate is NotificationDeepLinkGateState.AwaitingHostHydration)
        advanceTimeBy(600L)
        advanceUntilIdle()
        assertEquals(
            NotificationDeepLinkBlockReason.HOST_NOT_CONNECTED,
            (unpairedVm.machineState.value.gate as? NotificationDeepLinkGateState.Blocked)?.reason,
        )
    }

    @Test
    fun viewModelEnforcesBiometricCancelHostSwitchRelockAndDedupAcrossRestart() = runTest {
        val hostA = hostProfile(id = "host-A", envId = "env-A", scope = "mobile:standard", pairedAt = 100L)
        val hostB = hostProfile(id = "host-B", envId = "env-B", scope = "mobile:standard", pairedAt = 200L)
        val hostRepo = FakeHostRepo(hostA)
        val sessionExpiry = SessionExpiry()
        val identityStore = ActiveDeviceIdentityStore()
        val deviceRepo = FakeDeviceRepo(currentDeviceId = "dev-A")
        val vm = NotificationDeepLinkViewModel(hostRepo, sessionExpiry, identityStore, deviceRepo)
        advanceUntilIdle()

        val request = NotificationDeepLinkRequest(
            target = NotificationDeepLinkTarget.Approval(approvalId = "apr_77"),
            deliveryId = "deliv-77",
            expectedHostId = "host-A",
            expectedEnvironmentId = "env-A",
            expectedDeviceId = "dev-A",
            requiresBiometricUnlock = true,
            fromLockScreen = true,
        )
        vm.receiveRequest(request)
        assertTrue(vm.machineState.value.gate is NotificationDeepLinkGateState.LockedPendingAuth)

        vm.onBiometricResult(succeeded = false, biometricAvailable = true)
        val cancelledGate = vm.machineState.value.gate as? NotificationDeepLinkGateState.Blocked
        assertEquals(NotificationDeepLinkBlockReason.BIOMETRIC_CANCELLED, cancelledGate?.reason)
        assertNotNull(vm.pendingRequestForSave())

        vm.retryAuth()
        assertTrue(vm.machineState.value.gate is NotificationDeepLinkGateState.LockedPendingAuth)
        vm.onBiometricResult(succeeded = true, biometricAvailable = true)
        assertTrue(vm.machineState.value.gate is NotificationDeepLinkGateState.ReadyToRoute)

        vm.onBackgroundOrScreenOff()
        assertTrue(vm.machineState.value.gate is NotificationDeepLinkGateState.LockedPendingAuth)

        vm.onBiometricResult(succeeded = true, biometricAvailable = true)
        assertTrue(vm.machineState.value.gate is NotificationDeepLinkGateState.ReadyToRoute)
        vm.onRouteConsumed("deliv-77")
        assertEquals(NotificationDeepLinkGateState.Idle, vm.machineState.value.gate)

        val restoredVm = NotificationDeepLinkViewModel(hostRepo, sessionExpiry, identityStore, deviceRepo)
        restoredVm.restoreConsumedDeliveries(vm.consumedDeliveryIds())
        restoredVm.receiveRequest(request)
        assertEquals(
            NotificationDeepLinkBlockReason.DUPLICATE_DELIVERY,
            (restoredVm.machineState.value.gate as? NotificationDeepLinkGateState.Blocked)?.reason,
        )

        val unboundReq = NotificationDeepLinkRequest(
            target = NotificationDeepLinkTarget.Approval(approvalId = "apr_78"),
            deliveryId = "deliv-78",
            expectedHostId = null,
            requiresBiometricUnlock = true,
            fromLockScreen = true,
        )
        restoredVm.receiveRequest(unboundReq)
        assertTrue(restoredVm.machineState.value.gate is NotificationDeepLinkGateState.LockedPendingAuth)
        hostRepo.activeProfile.value = hostB
        advanceUntilIdle()
        assertEquals(
            NotificationDeepLinkBlockReason.CREDENTIAL_MISMATCH,
            (restoredVm.machineState.value.gate as? NotificationDeepLinkGateState.Blocked)?.reason,
        )

        val reqB = NotificationDeepLinkRequest(
            target = NotificationDeepLinkTarget.Approval(approvalId = "apr_79"),
            deliveryId = "deliv-79",
            expectedHostId = "host-B",
            expectedEnvironmentId = "env-B",
            expectedDeviceId = "dev-A",
            requiresBiometricUnlock = true,
            fromLockScreen = true,
        )
        restoredVm.receiveRequest(reqB)
        advanceUntilIdle()
        assertTrue(restoredVm.machineState.value.gate is NotificationDeepLinkGateState.LockedPendingAuth)
        sessionExpiry.expire(hostB)
        advanceUntilIdle()
        assertEquals(
            NotificationDeepLinkBlockReason.SESSION_EXPIRED,
            (restoredVm.machineState.value.gate as? NotificationDeepLinkGateState.Blocked)?.reason,
        )
    }

    @Test
    fun gateOverlayMeets360x740LightAndDarkLayoutBoundsAndMinimumTapTargets() {
        var authClicks = 0
        var retryClicks = 0
        var dismissClicks = 0
        val req = NotificationDeepLinkRequest(
            target = NotificationDeepLinkTarget.Approval("apr_1"),
            deliveryId = "d1",
            requiresBiometricUnlock = true,
            fromLockScreen = true,
        )
        val darkThemeState = androidx.compose.runtime.mutableStateOf(true)
        val gateState = androidx.compose.runtime.mutableStateOf<NotificationDeepLinkGateState>(
            NotificationDeepLinkGateState.LockedPendingAuth(req, "지문 인증", "알림의 승인 요청 열기"),
        )

        composeRule.setContent {
            AgentFlowTheme(darkTheme = darkThemeState.value) {
                NotificationDeepLinkGateOverlay(
                    gate = gateState.value,
                    onAuthenticate = { authClicks += 1 },
                    onRetryAuth = { retryClicks += 1 },
                    onDismiss = { dismissClicks += 1 },
                )
            }
        }

        listOf(true, false).forEach { isDark ->
            darkThemeState.value = isDark
            gateState.value = NotificationDeepLinkGateState.LockedPendingAuth(req, "지문 인증", "알림의 승인 요청 열기")
            composeRule.waitForIdle()
            val overlayBounds = composeRule.onNodeWithTag("notif-deeplink-lock-overlay").getUnclippedBoundsInRoot()
            val cardBounds = composeRule.onNodeWithTag("notif-deeplink-locked-card").getUnclippedBoundsInRoot()
            val authBounds = composeRule.onNodeWithTag("notif-deeplink-auth-btn").getUnclippedBoundsInRoot()
            val dismissBounds = composeRule.onNodeWithTag("notif-deeplink-dismiss-btn").getUnclippedBoundsInRoot()
            assertTrue(cardBounds.left >= 0.dp && cardBounds.right <= overlayBounds.right)
            assertTrue(cardBounds.bottom <= overlayBounds.bottom)
            assertTrue((authBounds.bottom - authBounds.top) >= 48.dp)
            assertTrue((dismissBounds.bottom - dismissBounds.top) >= 48.dp)
        }

        composeRule.onNodeWithTag("notif-deeplink-auth-btn").performClick()
        assertEquals(1, authClicks)

        gateState.value = NotificationDeepLinkGateState.AwaitingHostHydration(req)
        composeRule.waitForIdle()
        composeRule.onNodeWithTag("notif-deeplink-hydrating-card").assertIsDisplayed()

        gateState.value = NotificationDeepLinkGateState.Blocked(
            request = req,
            reason = NotificationDeepLinkBlockReason.BIOMETRIC_CANCELLED,
            canRetryAuth = true,
        )
        composeRule.waitForIdle()
        composeRule.onNodeWithText("생체 인증이 취소되었습니다").assertIsDisplayed()
        composeRule.onNodeWithTag("notif-deeplink-retry-auth-btn").performClick()
        assertEquals(1, retryClicks)

        gateState.value = NotificationDeepLinkGateState.Blocked(
            request = req,
            reason = NotificationDeepLinkBlockReason.CREDENTIAL_MISMATCH,
            canRetryAuth = false,
        )
        composeRule.waitForIdle()
        composeRule.onNodeWithText("다른 호스트·기기의 알림입니다").assertIsDisplayed()
        assertEquals(0, composeRule.onAllNodesWithTag("notif-deeplink-retry-auth-btn").fetchSemanticsNodes().size)
        composeRule.onNodeWithTag("notif-deeplink-dismiss-btn").performClick()
        assertEquals(1, dismissClicks)
    }

    @Test
    fun overlayTouchJitterDeliversButtonClickAndBackdropBlocksUnderlyingClick() {
        var authClicks = 0
        var dismissClicks = 0
        var underlyingClicks = 0
        val req = NotificationDeepLinkRequest(
            target = NotificationDeepLinkTarget.Approval("apr_touch"),
            deliveryId = "d-touch",
            requiresBiometricUnlock = true,
            fromLockScreen = true,
        )
        val gateState = androidx.compose.runtime.mutableStateOf<NotificationDeepLinkGateState>(
            NotificationDeepLinkGateState.LockedPendingAuth(req, "지문 인증", "알림의 승인 요청 열기"),
        )

        composeRule.setContent {
            AgentFlowTheme(darkTheme = true) {
                Box(modifier = Modifier.fillMaxSize()) {
                    Box(
                        modifier = Modifier
                            .fillMaxSize()
                            .clickable { underlyingClicks += 1 }
                            .testTag("underlying-approval-btn"),
                    )
                    NotificationDeepLinkGateOverlay(
                        gate = gateState.value,
                        onAuthenticate = { authClicks += 1 },
                        onRetryAuth = {},
                        onDismiss = { dismissClicks += 1 },
                    )
                }
            }
        }

        composeRule.onNodeWithTag("notif-deeplink-backdrop").performTouchInput {
            down(Offset(8f, 8f))
            moveBy(Offset(1f, 0f))
            up()
        }
        composeRule.waitForIdle()
        assertEquals(0, underlyingClicks)

        composeRule.onNodeWithTag("notif-deeplink-auth-btn").performTouchInput {
            down(center)
            moveBy(Offset(1f, 0f))
            up()
        }
        composeRule.waitForIdle()
        assertEquals(1, authClicks)
        assertEquals(0, underlyingClicks)

        composeRule.onNodeWithTag("notif-deeplink-dismiss-btn").performTouchInput {
            down(center)
            moveBy(Offset(1f, 0f))
            up()
        }
        composeRule.waitForIdle()
        assertEquals(1, dismissClicks)
        assertEquals(0, underlyingClicks)

        gateState.value = NotificationDeepLinkGateState.Blocked(
            request = req,
            reason = NotificationDeepLinkBlockReason.CREDENTIAL_MISMATCH,
            canRetryAuth = false,
        )
        composeRule.waitForIdle()
        composeRule.onNodeWithTag("notif-deeplink-dismiss-btn").performTouchInput {
            down(center)
            moveBy(Offset(1f, 0f))
            up()
        }
        composeRule.waitForIdle()
        assertEquals(2, dismissClicks)
        assertEquals(0, underlyingClicks)
    }

    @Test
    fun delayedDeviceLookupReusesActiveJobAndPreventsStaleFinallyOverwriteOnHostSwitch() = runTest {
        val hostA = hostProfile(id = "host-A", envId = "env-A", scope = "mobile:standard", pairedAt = 100L)
        val hostB = hostProfile(id = "host-B", envId = "env-B", scope = "mobile:standard", pairedAt = 200L)
        val hostRepo = FakeHostRepo(initial = hostA)
        val sessionExpiry = SessionExpiry()
        val identityStore = ActiveDeviceIdentityStore()
        val firstLookup = CompletableDeferred<Result<DeviceOverview>>()
        val secondLookup = CompletableDeferred<Result<DeviceOverview>>()
        var loadCalls = 0
        val delayedDeviceRepo = object : DeviceRepository {
            override suspend fun load(): Result<DeviceOverview> {
                loadCalls += 1
                return if (loadCalls == 1) firstLookup.await() else secondLookup.await()
            }

            override suspend fun revokeCurrent(): Result<Unit> = Result.success(Unit)
        }
        val vm = NotificationDeepLinkViewModel(
            hostRepository = hostRepo,
            sessionExpiry = sessionExpiry,
            deviceIdentityStore = identityStore,
            deviceRepository = delayedDeviceRepo,
            hydrationTimeoutMs = 1_500L,
        )
        advanceUntilIdle()
        assertEquals(1, loadCalls)

        val reqA = NotificationDeepLinkRequest(
            target = NotificationDeepLinkTarget.Approval("apr_delayed_a"),
            deliveryId = "deliv-delayed-a",
            expectedHostId = "host-A",
            expectedEnvironmentId = "env-A",
            expectedDeviceId = "dev-A",
            requiresBiometricUnlock = true,
            fromLockScreen = true,
        )
        vm.receiveRequest(reqA)
        advanceUntilIdle()
        assertEquals(1, loadCalls)
        assertTrue(vm.machineState.value.gate is NotificationDeepLinkGateState.AwaitingHostHydration)

        firstLookup.complete(
            Result.success(
                DeviceOverview(
                    devices = listOf(
                        PairedDevice(
                            id = "dev-A",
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
            ),
        )
        advanceUntilIdle()
        assertTrue(vm.machineState.value.gate is NotificationDeepLinkGateState.LockedPendingAuth)

        vm.dismiss()
        val thirdLookup = CompletableDeferred<Result<DeviceOverview>>()
        val switchHostRepo = FakeHostRepo(initial = hostA)
        val switchStore = ActiveDeviceIdentityStore()
        var switchCalls = 0
        val switchDeviceRepo = object : DeviceRepository {
            override suspend fun load(): Result<DeviceOverview> {
                switchCalls += 1
                return if (switchCalls == 1) secondLookup.await() else thirdLookup.await()
            }

            override suspend fun revokeCurrent(): Result<Unit> = Result.success(Unit)
        }
        val switchVm = NotificationDeepLinkViewModel(
            hostRepository = switchHostRepo,
            sessionExpiry = SessionExpiry(),
            deviceIdentityStore = switchStore,
            deviceRepository = switchDeviceRepo,
            hydrationTimeoutMs = 1_500L,
        )
        advanceUntilIdle()
        assertEquals(1, switchCalls)

        switchHostRepo.activeProfile.value = hostB
        val reqB = NotificationDeepLinkRequest(
            target = NotificationDeepLinkTarget.Approval("apr_delayed_b"),
            deliveryId = "deliv-delayed-b",
            expectedHostId = "host-B",
            expectedEnvironmentId = "env-B",
            expectedDeviceId = "dev-B",
            requiresBiometricUnlock = true,
            fromLockScreen = true,
        )
        switchVm.receiveRequest(reqB)
        advanceUntilIdle()
        assertEquals(2, switchCalls)
        assertTrue(switchVm.machineState.value.gate is NotificationDeepLinkGateState.AwaitingHostHydration)

        thirdLookup.complete(
            Result.success(
                DeviceOverview(
                    devices = listOf(
                        PairedDevice(
                            id = "dev-B",
                            label = "Android B",
                            scope = "mobile:standard",
                            lastSeenEpochMs = 2_000L,
                            isCurrent = true,
                            biometricKeyRegistered = true,
                        ),
                    ),
                    apnsEnabled = false,
                    fcmEnabled = false,
                ),
            ),
        )
        advanceUntilIdle()
        assertEquals("dev-B", switchStore.deviceIdFor("host-B"))
        assertTrue(switchVm.machineState.value.gate is NotificationDeepLinkGateState.LockedPendingAuth)
    }

    private fun snapshotWithApprovals(approvals: List<BotApprovalItem>): DeskSnapshot = DeskSnapshot(
        serverVersion = "0.7.14",
        generatedAt = "2026-12-14T00:00:00Z",
        estop = EstopState(active = false),
        bots = emptyList(),
        approvals = approvals,
        rooms = emptyList(),
        boardCards = emptyList(),
        notifications = emptyList(),
        evidence = emptyList(),
        orchestratorSessionId = null,
    )

    @Test
    fun foregroundResumeDoesNotReconcileStaleCacheBeforeFreshAuthoritativeRefresh() = runTest(testDispatcher) {
        val app = RuntimeEnvironment.getApplication()
        val shadowApp = Shadows.shadowOf(app)
        val nm = app.getSystemService(Context.NOTIFICATION_SERVICE) as NotificationManager
        val shadowNm = Shadows.shadowOf(nm)
        nm.cancelAll()
        val notifier = ApprovalNotifier(app)
        val prefs = DevicePrefs(app)
        prefs.setNotifiedApprovalIds(emptySet())
        val host = hostProfile(id = "host-fg", envId = "env-fg", scope = "mobile:standard", pairedAt = 100L)
        val hostRepo = FakeHostRepo(initial = host)
        val approvalA = sampleApproval("apr_bg_resolved")
        val approvalB = sampleApproval("apr_still_pending")
        var nextResult: Result<DeskSnapshot> = Result.success(snapshotWithApprovals(listOf(approvalA, approvalB)))
        val snapshotRepo = object : DeskSnapshotRepository {
            override suspend fun fetchSnapshot(): Result<DeskSnapshot> = nextResult
        }

        shadowApp.denyPermissions(Manifest.permission.POST_NOTIFICATIONS)
        val vm = HomeViewModel(
            loadHomeDashboard = LoadHomeDashboardUseCase(snapshotRepo, OrderApprovalsNarrowFirstUseCase()),
            hostRepository = hostRepo,
            sessionExpiry = SessionExpiry(),
            onSnapshotAlerts = { snap ->
                val active = hostRepo.activeProfile.value
                if (active != null && snap.isApprovalFeedAuthoritative) {
                    HomeViewModel.alertNewApprovals(
                        approvals = snap.approvals,
                        allowAlerts = true,
                        devicePrefs = prefs,
                        approvalNotifier = notifier,
                        hostId = active.id,
                        environmentId = active.environmentId,
                        deviceId = "dev-fg",
                    )
                }
            },
            onClearAlerts = { notifier.clearDeferred() },
            onSyncPush = {},
            pollIntervalMs = 60_000L,
        )
        runCurrent()
        assertEquals(0, shadowNm.allNotifications.size)
        assertTrue("apr_bg_resolved" in notifier.deferredIds())
        assertTrue("apr_still_pending" in notifier.deferredIds())

        vm.setForeground(false)
        runCurrent()
        shadowApp.grantPermissions(Manifest.permission.POST_NOTIFICATIONS)

        nextResult = Result.failure(IllegalStateException("offline"))
        vm.setForeground(true)
        runCurrent()
        assertEquals(0, shadowNm.allNotifications.size)

        vm.setForeground(false)
        runCurrent()
        nextResult = Result.success(snapshotWithApprovals(listOf(approvalB)))
        vm.setForeground(true)
        runCurrent()

        assertEquals(1, shadowNm.allNotifications.size)
        assertTrue("apr_still_pending" in prefs.notifiedApprovalIds())
        assertFalse("apr_bg_resolved" in prefs.notifiedApprovalIds())
        assertTrue(notifier.deferredIds().isEmpty())

        vm.setForeground(false)
        runCurrent()
        vm.setForeground(true)
        runCurrent()
        assertEquals(1, shadowNm.allNotifications.size)

        nm.cancelAll()
        prefs.setNotifiedApprovalIds(emptySet())
        shadowApp.denyPermissions(Manifest.permission.POST_NOTIFICATIONS)
        val oldHostApproval = sampleApproval("apr_old_host_only")
        nextResult = Result.success(snapshotWithApprovals(listOf(oldHostApproval)))
        vm.setForeground(false)
        runCurrent()
        vm.setForeground(true)
        runCurrent()
        assertTrue("apr_old_host_only" in notifier.deferredIds())
        assertEquals(0, shadowNm.allNotifications.size)

        val hostB = hostProfile(id = "host-fg-B", envId = "env-fg-B", scope = "mobile:standard", pairedAt = 200L)
        vm.setForeground(false)
        runCurrent()
        shadowApp.grantPermissions(Manifest.permission.POST_NOTIFICATIONS)
        nextResult = Result.success(snapshotWithApprovals(emptyList()))
        hostRepo.activeProfile.value = hostB
        vm.setForeground(true)
        runCurrent()
        assertEquals(0, shadowNm.allNotifications.size)
        assertFalse("apr_old_host_only" in prefs.notifiedApprovalIds())
        assertTrue(notifier.deferredIds().isEmpty())
        vm.setForeground(false)
        runCurrent()
    }

    @Test
    fun clearAllCancelsPostedAndDeferredApprovalNotifications() {
        val app = RuntimeEnvironment.getApplication()
        val shadowApp = Shadows.shadowOf(app)
        val nm = app.getSystemService(Context.NOTIFICATION_SERVICE) as NotificationManager
        val shadowNm = Shadows.shadowOf(nm)
        nm.cancelAll()
        val notifier = ApprovalNotifier(app)
        shadowApp.grantPermissions(Manifest.permission.POST_NOTIFICATIONS)
        val posted = sampleApproval("apr_clear_posted")
        assertTrue(notifier.post(posted))
        assertEquals(1, shadowNm.allNotifications.size)
        shadowApp.denyPermissions(Manifest.permission.POST_NOTIFICATIONS)
        val deferred = sampleApproval("apr_clear_deferred")
        assertFalse(notifier.post(deferred))
        assertTrue("apr_clear_deferred" in notifier.deferredIds())

        notifier.clearAll(setOf(posted.approvalId))
        assertTrue(notifier.deferredIds().isEmpty())
        assertEquals(0, shadowNm.allNotifications.size)
    }

    @Test
    fun approvalNotifierCreatesSilentApprovalChannelWithoutSoundOrVibration() {
        val app = RuntimeEnvironment.getApplication()
        val nm = app.getSystemService(Context.NOTIFICATION_SERVICE) as NotificationManager

        ApprovalNotifier(app).ensureChannels()

        val loud = requireNotNull(nm.getNotificationChannel(ApprovalNotifier.CHANNEL_ID))
        assertEquals(NotificationManager.IMPORTANCE_HIGH, loud.importance)

        val silent = requireNotNull(nm.getNotificationChannel(ApprovalNotifier.SILENT_CHANNEL_ID))
        assertEquals("agentflow_approvals_silent", silent.id)
        assertEquals(NotificationManager.IMPORTANCE_DEFAULT, silent.importance)
        assertEquals(null, silent.sound)
        assertFalse(silent.shouldVibrate())
        assertEquals(NotificationCompat.VISIBILITY_PRIVATE, silent.lockscreenVisibility)
        assertTrue(silent.name.toString().isNotBlank())
        assertTrue(silent.description.orEmpty().isNotBlank())
    }

    @Test
    fun pushRegistrarSyncsQuietHoursDeduplicatesRetriesAfterFailureAndTracksTimezone() = runTest {
        val app = RuntimeEnvironment.getApplication()
        app.getSharedPreferences("agentflow_device_prefs", Context.MODE_PRIVATE).edit().clear().commit()
        val prefs = DevicePrefs(app)
        val host = hostProfile(id = "host-push-1", envId = "env-1", scope = "mobile:standard", pairedAt = 100L)
        val hostRepo = FakeHostRepo(host)
        val sent = mutableListOf<Pair<String, PushQuietHours?>>()
        var nextResult: Result<Boolean> = Result.success(true)
        val currentToken = "fcm-token-1"
        var zone = ZoneId.of("Asia/Seoul")
        var pushEnabled = false

        val repo = object : PushRegistrationRepository {
            override suspend fun registerFcmToken(
                token: String,
                quietHours: PushQuietHours?,
            ): Result<Boolean> {
                sent += token to quietHours
                return nextResult
            }

            override suspend fun remove(): Result<Unit> = Result.success(Unit)
        }
        val registrar = PushRegistrar(
            repository = repo,
            tokenSource = object : PushTokenSource {
                override suspend fun currentToken(): String = currentToken
            },
            devicePrefs = prefs,
            hostRepository = hostRepo,
            isEnabled = { pushEnabled },
            currentZoneId = { zone },
        )

        assertEquals(null, registrar.sync())
        assertEquals(0, sent.size)

        pushEnabled = true
        assertEquals(Result.success(true), registrar.sync())
        assertEquals(
            listOf("fcm-token-1" to PushQuietHours(false, "22:00", "07:00", "Asia/Seoul")),
            sent,
        )

        assertEquals(null, registrar.sync())
        assertEquals(1, sent.size)

        prefs.setQuietHours(true)
        prefs.setQuietRange(LocalTime.of(23, 30), LocalTime.of(6, 5))
        nextResult = Result.failure(IOException("offline"))
        assertTrue(registrar.sync()?.isFailure == true)
        assertTrue(prefs.state.value.quietHours)
        assertEquals(LocalTime.of(23, 30), prefs.state.value.quietStart)
        assertEquals(LocalTime.of(6, 5), prefs.state.value.quietEnd)
        assertEquals(2, sent.size)

        nextResult = Result.success(true)
        assertEquals(Result.success(true), registrar.sync())
        assertEquals(
            "fcm-token-1" to PushQuietHours(true, "23:30", "06:05", "Asia/Seoul"),
            sent.last(),
        )
        assertEquals(3, sent.size)

        zone = ZoneId.of("America/New_York")
        assertEquals(Result.success(true), registrar.sync())
        assertEquals(
            "fcm-token-1" to PushQuietHours(true, "23:30", "06:05", "America/New_York"),
            sent.last(),
        )
        assertEquals(4, sent.size)

        assertEquals(null, registrar.sync())
        assertEquals(4, sent.size)

        val restartedRegistrar = PushRegistrar(
            repository = repo,
            tokenSource = object : PushTokenSource {
                override suspend fun currentToken(): String = currentToken
            },
            devicePrefs = prefs,
            hostRepository = hostRepo,
            isEnabled = { pushEnabled },
            currentZoneId = { zone },
        )
        assertEquals(Result.success(true), restartedRegistrar.sync())
        assertEquals(
            "fcm-token-1" to PushQuietHours(true, "23:30", "06:05", "America/New_York"),
            sent.last(),
        )
        assertEquals(5, sent.size)
        assertEquals(null, restartedRegistrar.sync())
        assertEquals(5, sent.size)

        val otherHost = hostProfile(id = "host-push-2", envId = "env-2", scope = "mobile:standard", pairedAt = 200L)
        hostRepo.activeProfile.value = otherHost
        nextResult = Result.failure(IOException("offline"))
        assertTrue(restartedRegistrar.sync()?.isFailure == true)
        assertEquals(6, sent.size)

        hostRepo.activeProfile.value = host
        nextResult = Result.success(true)
        assertEquals(Result.success(true), restartedRegistrar.sync())
        assertEquals(7, sent.size)

        assertEquals(Result.success(Unit), restartedRegistrar.unregister())
        assertEquals(Result.success(true), restartedRegistrar.sync())
        assertEquals(8, sent.size)
    }
}
