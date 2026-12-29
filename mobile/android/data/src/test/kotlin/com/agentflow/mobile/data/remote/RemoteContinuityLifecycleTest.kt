package com.agentflow.mobile.data.remote

import com.agentflow.mobile.core.network.remote.RemoteContinuityAvailabilityGate
import com.agentflow.mobile.core.network.remote.RemoteNetworkLifecycleKind
import com.agentflow.mobile.core.network.remote.RemoteResponseDisposition
import com.agentflow.mobile.core.network.remote.RemoteResponseRejectionReason
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class RemoteContinuityLifecycleTest {

    @Test
    fun keepsEncryptedRemoteHiddenUntilAllGatesPass() {
        assertFalse(
            RemoteContinuityAvailabilityGate.isExposureAllowed(
                optInEnabled = false,
                capabilitiesSchema = 1,
                capabilityState = "available",
                requiredVerificationPassed = true,
            ),
        )
        assertFalse(
            RemoteContinuityAvailabilityGate.isExposureAllowed(
                optInEnabled = true,
                capabilitiesSchema = 1,
                capabilityState = "unavailable",
                requiredVerificationPassed = true,
            ),
        )
        assertFalse(
            RemoteContinuityAvailabilityGate.isExposureAllowed(
                optInEnabled = true,
                capabilitiesSchema = 2,
                capabilityState = "available",
                requiredVerificationPassed = true,
            ),
        )
        assertFalse(
            RemoteContinuityAvailabilityGate.isExposureAllowed(
                optInEnabled = true,
                capabilitiesSchema = 1,
                capabilityState = "available",
                requiredVerificationPassed = false,
            ),
        )
        assertTrue(
            RemoteContinuityAvailabilityGate.isExposureAllowed(
                optInEnabled = true,
                capabilitiesSchema = 1,
                capabilityState = "available",
                requiredVerificationPassed = true,
            ),
        )

        val lifecycle = RemoteContinuityLifecycle(initialHostId = "host-a")
        assertFalse(lifecycle.isEncryptedRemoteExposed)
        assertFalse(lifecycle.adapter.isEncryptedRemoteEnabled)
    }

    @Test
    fun separatesNetworkChangeFromRelayDisconnectAndBlocksAutoResend() {
        val lifecycle = RemoteContinuityLifecycle(initialHostId = "host-a")
        lifecycle.onRelayConnected("host-a")
        assertTrue(lifecycle.recordReadCursor(wsSeq = 42L, agUiLastEventId = "r:1,g:10", uiApplied = true))
        lifecycle.onRelayConnected("host-a")
        assertEquals(42L, lifecycle.snapshot().lastWsSeq)
        val token = lifecycle.captureRequestToken()

        val net = lifecycle.notifyNetworkChanged(RemoteNetworkLifecycleKind.CELLULAR)
        assertFalse(net.treatedAsRevocation)
        assertFalse(net.treatedAsUserAbort)
        assertEquals(0, net.autoResendMutations)
        assertEquals(RemoteResponseDisposition.Accept, lifecycle.shouldAcceptResponse(token))

        lifecycle.onRelayDisconnected("host-other")
        assertEquals(RemoteResponseDisposition.Accept, lifecycle.shouldAcceptResponse(token))
        lifecycle.onPermissionRevoked("host-other")
        assertFalse(lifecycle.snapshot().revoked)

        val drop = lifecycle.disconnectRelay(nowMs = 1_000L)
        assertTrue(drop.readRecoveryPending)
        assertFalse(drop.calledAbort)
        assertFalse(drop.calledHoldDisconnect)
        assertEquals(0, drop.autoResendMutations)
        assertEquals(
            RemoteResponseDisposition.Discard(RemoteResponseRejectionReason.STALE_EPOCH),
            lifecycle.shouldAcceptResponse(token),
        )

        val bg = lifecycle.handleBackgroundReturn()
        assertTrue(bg.shouldRecoverReads)
        assertEquals(0, bg.autoResendMutations)
        assertEquals(42L, bg.readPlan?.wsFromSeq)
        assertEquals("r:1,g:10", bg.readPlan?.agUiLastEventId)

        lifecycle.onResyncCursorReset("host-a", 3L)
        assertEquals(3L, lifecycle.snapshot().lastWsSeq)
    }

    @Test
    fun discardsLateResponsesAfterHostSwitchAndDeduplicatesMutations() {
        val lifecycle = RemoteContinuityLifecycle(
            initialHostId = "host-a",
            initialOptInEnabled = true,
            initialRequiredVerificationPassed = true,
        )
        lifecycle.updateAvailability(
            capabilitiesSchema = 1,
            capabilityState = "available",
            updateCapability = true,
        )
        assertTrue(lifecycle.isEncryptedRemoteExposed)
        assertTrue(lifecycle.recordReadCursor(wsSeq = 12L, uiApplied = true))
        val tokenA = lifecycle.captureRequestToken()

        val first = lifecycle.registerMutation(RemoteOperationKind.MESSAGE_SEND, "cmsg-1", tokenA)
        assertTrue(first.accepted)
        assertFalse(first.autoRetryAllowed)
        assertTrue(first.idempotencyContractExists)

        val dup = lifecycle.registerMutation(RemoteOperationKind.MESSAGE_SEND, "cmsg-1", tokenA)
        assertFalse(dup.accepted)
        assertEquals(RemoteMutationRejectionReason.DUPLICATE_IN_FLIGHT, dup.rejection)

        val approveA = lifecycle.registerMutation(RemoteOperationKind.APPROVE, null, tokenA)
        val approveB = lifecycle.registerMutation(RemoteOperationKind.APPROVE, null, tokenA)
        assertTrue(approveA.accepted)
        assertTrue(approveB.accepted)
        assertTrue(approveA.mutationKey != approveB.mutationKey)

        assertTrue(lifecycle.settleMutation(RemoteOperationKind.MESSAGE_SEND, "cmsg-1", tokenA))
        val dupSettled = lifecycle.registerMutation(RemoteOperationKind.MESSAGE_SEND, "cmsg-1", tokenA)
        assertFalse(dupSettled.accepted)
        assertEquals(RemoteMutationRejectionReason.DUPLICATE_SETTLED, dupSettled.rejection)

        lifecycle.disconnectRelay(nowMs = 1_500L)
        assertEquals(0, lifecycle.snapshot().inFlightMutationCount)
        assertEquals(2, lifecycle.snapshot().unknownOutcomeMutationCount)
        val retryAfterDisconnect = lifecycle.registerMutation(RemoteOperationKind.APPROVE, null, null, "req-1")
        assertTrue(retryAfterDisconnect.accepted)

        val switched = lifecycle.switchHost("host-b", nowMs = 2_000L)
        assertFalse(switched.encryptedRemoteExposed)
        assertFalse(switched.serverCapabilityAvailable)
        assertFalse(switched.requiredVerificationPassed)
        assertEquals(0L, switched.lastWsSeq)
        assertEquals(0, switched.inFlightMutationCount)
        assertEquals(
            RemoteResponseDisposition.Discard(RemoteResponseRejectionReason.STALE_HOST),
            lifecycle.shouldAcceptResponse(tokenA),
        )

        val revoked = lifecycle.revokePermission(nowMs = 3_000L)
        assertTrue(revoked.revoked)
        assertTrue(revoked.clearedReadState)
        assertTrue(revoked.clearedMutations)
        assertFalse(lifecycle.handleBackgroundReturn().shouldRecoverReads)
    }
}
