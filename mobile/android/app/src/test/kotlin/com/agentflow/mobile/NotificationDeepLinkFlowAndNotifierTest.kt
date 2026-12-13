package com.agentflow.mobile

import android.Manifest
import android.app.NotificationManager
import android.content.Context
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.core.app.NotificationCompat
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.ActionClass
import com.agentflow.mobile.core.model.ActionDescriptor
import com.agentflow.mobile.core.model.BotApprovalItem
import com.agentflow.mobile.core.model.HostPreview
import com.agentflow.mobile.core.model.HostProbeResult
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.NotificationDeepLinkBlockReason
import com.agentflow.mobile.core.model.NotificationDeepLinkGateState
import com.agentflow.mobile.core.model.NotificationDeepLinkParser
import com.agentflow.mobile.core.model.NotificationDeepLinkRequest
import com.agentflow.mobile.core.model.NotificationDeepLinkTarget
import com.agentflow.mobile.core.model.PairingPayload
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.core.model.VpnTransportState
import com.agentflow.mobile.domain.repository.HostConnectionRepository
import com.agentflow.mobile.domain.repository.SessionExpiry
import com.agentflow.mobile.notification.ApprovalNotifier
import com.agentflow.mobile.ui.components.NotificationDeepLinkGateOverlay
import com.agentflow.mobile.viewmodel.NotificationDeepLinkViewModel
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
@Config(sdk = [34], qualifiers = "w360dp-h800dp-xhdpi")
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
    fun approvalNotifierHandlesPermissionRevokeRegrantPrivateVisibilityAndExactDeepLinkIntent() {
        val app = RuntimeEnvironment.getApplication()
        val shadowApp = Shadows.shadowOf(app)
        val nm = app.getSystemService(Context.NOTIFICATION_SERVICE) as NotificationManager
        val shadowNm = Shadows.shadowOf(nm)
        val notifier = ApprovalNotifier(app)
        val item = sampleApproval("apr_55")

        val intent = ApprovalNotifier.buildApprovalIntent(
            context = app,
            item = item,
            hostId = "host-1",
            environmentId = "env-1",
            deviceId = "dev-1",
        )
        val parsed = NotificationDeepLinkParser.parseUri(requireNotNull(intent.dataString))
        assertNotNull(parsed)
        assertEquals("apr_55", (parsed?.target as? NotificationDeepLinkTarget.Approval)?.approvalId)
        assertEquals("host-1", parsed?.expectedHostId)
        assertEquals("env-1", parsed?.expectedEnvironmentId)
        assertEquals("dev-1", parsed?.expectedDeviceId)
        assertTrue(parsed?.requiresBiometricUnlock == true)

        shadowApp.denyPermissions(Manifest.permission.POST_NOTIFICATIONS)
        val postedWhileRevoked = notifier.post(item, hostId = "host-1", environmentId = "env-1", deviceId = "dev-1")
        assertFalse(postedWhileRevoked)
        assertEquals(0, shadowNm.allNotifications.size)
        assertTrue("apr_55" in notifier.deferredIds())

        shadowApp.grantPermissions(Manifest.permission.POST_NOTIFICATIONS)
        val delivered = notifier.reconcileAfterPermissionGrant(
            pendingApprovals = listOf(item),
            hostId = "host-1",
            environmentId = "env-1",
            deviceId = "dev-1",
        )
        assertEquals(listOf("apr_55"), delivered)
        assertTrue(notifier.deferredIds().isEmpty())
        assertEquals(1, shadowNm.allNotifications.size)
        val postedNotification = shadowNm.allNotifications.first()
        assertEquals(NotificationCompat.VISIBILITY_PRIVATE, postedNotification.visibility)
        assertNotNull(postedNotification.publicVersion)
        assertEquals(
            "AgentFlow · 확인 필요",
            postedNotification.publicVersion.extras.getCharSequence(NotificationCompat.EXTRA_TITLE)?.toString(),
        )
    }

    @Test
    fun viewModelEnforcesBiometricCancelZeroApprovalHostSwitchRelockAndDedupAcrossRestart() = runTest {
        val hostA = hostProfile(id = "host-A", envId = "env-A", scope = "mobile:standard", pairedAt = 100L)
        val hostB = hostProfile(id = "host-B", envId = "env-B", scope = "mobile:standard", pairedAt = 200L)
        val hostRepo = FakeHostRepo(hostA)
        val sessionExpiry = SessionExpiry()
        val vm = NotificationDeepLinkViewModel(hostRepo, sessionExpiry)
        vm.updateRuntimeBinding(deviceId = "dev-A", reachable = true)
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

        val restoredVm = NotificationDeepLinkViewModel(hostRepo, sessionExpiry)
        restoredVm.updateRuntimeBinding(deviceId = "dev-A", reachable = true)
        restoredVm.restoreConsumedDeliveries(vm.consumedDeliveryIds())
        restoredVm.receiveRequest(request)
        assertEquals(
            NotificationDeepLinkBlockReason.DUPLICATE_DELIVERY,
            (restoredVm.machineState.value.gate as? NotificationDeepLinkGateState.Blocked)?.reason,
        )

        val req2 = request.copy(deliveryId = "deliv-78")
        restoredVm.receiveRequest(req2)
        assertTrue(restoredVm.machineState.value.gate is NotificationDeepLinkGateState.LockedPendingAuth)
        hostRepo.activeProfile.value = hostB
        advanceUntilIdle()
        assertEquals(
            NotificationDeepLinkBlockReason.CREDENTIAL_MISMATCH,
            (restoredVm.machineState.value.gate as? NotificationDeepLinkGateState.Blocked)?.reason,
        )

        val reqB = req2.copy(
            deliveryId = "deliv-79",
            expectedHostId = "host-B",
            expectedEnvironmentId = "env-B",
            expectedDeviceId = "dev-A",
        )
        restoredVm.receiveRequest(reqB)
        assertTrue(restoredVm.machineState.value.gate is NotificationDeepLinkGateState.LockedPendingAuth)
        sessionExpiry.expire(hostB)
        advanceUntilIdle()
        assertEquals(
            NotificationDeepLinkBlockReason.SESSION_EXPIRED,
            (restoredVm.machineState.value.gate as? NotificationDeepLinkGateState.Blocked)?.reason,
        )
    }

    @Test
    fun gateOverlayHidesTargetContentBeforeAuthAndSeparatesCancelRetryFromCredentialMismatch() {
        var authClicks = 0
        var retryClicks = 0
        var dismissClicks = 0
        val req = NotificationDeepLinkRequest(
            target = NotificationDeepLinkTarget.Approval("apr_1"),
            deliveryId = "d1",
            requiresBiometricUnlock = true,
            fromLockScreen = true,
        )
        val gateState = androidx.compose.runtime.mutableStateOf<NotificationDeepLinkGateState>(
            NotificationDeepLinkGateState.LockedPendingAuth(req, "지문 인증", "알림의 승인 요청 열기"),
        )

        composeRule.setContent {
            AgentFlowTheme(darkTheme = true) {
                NotificationDeepLinkGateOverlay(
                    gate = gateState.value,
                    onAuthenticate = { authClicks += 1 },
                    onRetryAuth = { retryClicks += 1 },
                    onDismiss = { dismissClicks += 1 },
                )
            }
        }

        composeRule.onNodeWithTag("notif-deeplink-lock-overlay").assertIsDisplayed()
        composeRule.onNodeWithText("알림 대상 열기 전 본인 확인").assertIsDisplayed()
        composeRule.onNodeWithTag("notif-deeplink-auth-btn").performClick()
        assertEquals(1, authClicks)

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
}
