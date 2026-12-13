package com.agentflow.mobile.core.model

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class NotificationDeepLinkTest {

    private fun hostContext(
        hostId: String? = "host-1",
        envId: String? = "env-1",
        deviceId: String? = "dev-1",
        scope: String = MobileScope.MOBILE_STANDARD.wire,
        sessionEpoch: Long = 100L,
        authExpired: Boolean = false,
        reachable: Boolean = true,
    ) = NotificationHostContext(
        activeHostId = hostId,
        activeEnvironmentId = envId,
        activeDeviceId = deviceId,
        activeScope = scope,
        sessionEpoch = sessionEpoch,
        authExpired = authExpired,
        reachable = reachable,
    )

    @Test
    fun parsesApprovalBotSessionRoomQaUrisAndPushExtrasAndRejectsMalformedInput() {
        val approvalUri = NotificationDeepLinkParser.toApprovalUri(
            approvalId = "apr_42",
            botId = "bot-alpha",
            sessionId = "sess-9",
            hostId = "host-1",
            environmentId = "env-1",
            deviceId = "dev-1",
            deliveryId = "deliv-42",
            requiresBiometric = true,
            fromLockScreen = true,
        )
        val parsedApproval = NotificationDeepLinkParser.parseUri(approvalUri)
        assertNotNull(parsedApproval)
        val target = parsedApproval?.target as? NotificationDeepLinkTarget.Approval
        assertEquals("apr_42", target?.approvalId)
        assertEquals("apr:apr_42", target?.cardId)
        assertEquals("bot-alpha", target?.botId)
        assertEquals("sess-9", target?.sessionId)
        assertEquals("host-1", parsedApproval?.expectedHostId)
        assertEquals("env-1", parsedApproval?.expectedEnvironmentId)
        assertEquals("dev-1", parsedApproval?.expectedDeviceId)
        assertEquals("deliv-42", parsedApproval?.deliveryId)
        assertTrue(parsedApproval?.requiresBiometricUnlock == true)
        assertTrue(parsedApproval?.fromLockScreen == true)

        val pushApproval = NotificationDeepLinkParser.parseExtras(
            mapOf("cardId" to "apr:apr_99", "hostId" to "host-1", "fromLockScreen" to "true"),
        )
        assertEquals("apr_99", (pushApproval?.target as? NotificationDeepLinkTarget.Approval)?.approvalId)
        assertTrue(pushApproval?.requiresBiometricUnlock == true)

        val sessionUri = NotificationDeepLinkParser.toSessionUri(
            sessionId = "sess-123",
            projectName = "agentflow-desk",
            hostId = "host-1",
            deliveryId = "deliv-s1",
            requiresBiometric = false,
        )
        val parsedSession = NotificationDeepLinkParser.parseUri(sessionUri)
        assertEquals(
            NotificationDeepLinkTarget.ProjectSession(sessionId = "sess-123", projectName = "agentflow-desk"),
            parsedSession?.target,
        )

        val bundleMap = NotificationDeepLinkParser.toBundleMap(requireNotNull(parsedApproval))
        val restored = NotificationDeepLinkParser.fromBundleMap(bundleMap)
        assertEquals(parsedApproval.target, restored?.target)
        assertEquals(parsedApproval.deliveryId, restored?.deliveryId)
        assertEquals(parsedApproval.expectedHostId, restored?.expectedHostId)
        assertEquals(parsedApproval.expectedEnvironmentId, restored?.expectedEnvironmentId)
        assertEquals(parsedApproval.expectedDeviceId, restored?.expectedDeviceId)

        assertNull(NotificationDeepLinkParser.parseUri("https://evil.example/approval?approvalId=apr_1"))
        assertNull(NotificationDeepLinkParser.parseUri("agentflow://approval?approvalId=../secrets"))
        assertNull(NotificationDeepLinkParser.parseUri("agentflow://session?sessionId=bad/path"))
        assertNull(NotificationDeepLinkParser.parseUri("agentflow://bot?botId="))
        assertNull(NotificationDeepLinkParser.parseExtras(mapOf("cardId" to "apr:")))
    }

    @Test
    fun biometricCancelBlocksWithoutRoutingOrApprovingAndRetrySucceedsOnlyWhenVerified() {
        val request = NotificationDeepLinkRequest(
            target = NotificationDeepLinkTarget.Approval(approvalId = "apr_1"),
            deliveryId = "deliv-1",
            expectedHostId = "host-1",
            expectedEnvironmentId = "env-1",
            expectedDeviceId = "dev-1",
            requiresBiometricUnlock = true,
            fromLockScreen = true,
        )
        val ctx = hostContext()

        val locked = NotificationDeepLinkGateReducer.receive(NotificationDeepLinkMachineState(), request, ctx)
        assertTrue(locked.gate is NotificationDeepLinkGateState.LockedPendingAuth)
        assertNull(locked.activeGrant)

        val cancelled = NotificationDeepLinkGateReducer.onBiometricResult(
            current = locked,
            succeeded = false,
            biometricAvailable = true,
            hostContext = ctx,
        )
        val blocked = cancelled.gate as? NotificationDeepLinkGateState.Blocked
        assertNotNull(blocked)
        assertEquals(NotificationDeepLinkBlockReason.BIOMETRIC_CANCELLED, blocked?.reason)
        assertTrue(blocked?.canRetryAuth == true)
        assertNull(cancelled.activeGrant)

        val retried = NotificationDeepLinkGateReducer.onRetryAuth(cancelled, ctx)
        assertTrue(retried.gate is NotificationDeepLinkGateState.LockedPendingAuth)

        val unlocked = NotificationDeepLinkGateReducer.onBiometricResult(
            current = retried,
            succeeded = true,
            biometricAvailable = true,
            hostContext = ctx,
        )
        val ready = unlocked.gate as? NotificationDeepLinkGateState.ReadyToRoute
        assertNotNull(ready)
        assertEquals("apr_1", (ready?.request?.target as? NotificationDeepLinkTarget.Approval)?.approvalId)
        assertFalse(ready?.readOnlyMode == true)
    }

    @Test
    fun crossHostCrossDeviceAndSessionExpiryNeverReuseCredentials() {
        val request = NotificationDeepLinkRequest(
            target = NotificationDeepLinkTarget.Approval(approvalId = "apr_2"),
            deliveryId = "deliv-2",
            expectedHostId = "host-A",
            expectedEnvironmentId = "env-A",
            expectedDeviceId = "dev-A",
            requiresBiometricUnlock = true,
            fromLockScreen = true,
        )

        val wrongHost = NotificationDeepLinkGateReducer.receive(
            NotificationDeepLinkMachineState(),
            request,
            hostContext(hostId = "host-B", envId = "env-A", deviceId = "dev-A"),
        )
        assertEquals(
            NotificationDeepLinkBlockReason.CREDENTIAL_MISMATCH,
            (wrongHost.gate as? NotificationDeepLinkGateState.Blocked)?.reason,
        )
        assertFalse((wrongHost.gate as NotificationDeepLinkGateState.Blocked).canRetryAuth)

        val wrongDevice = NotificationDeepLinkGateReducer.receive(
            NotificationDeepLinkMachineState(),
            request,
            hostContext(hostId = "host-A", envId = "env-A", deviceId = "dev-B"),
        )
        assertEquals(
            NotificationDeepLinkBlockReason.CREDENTIAL_MISMATCH,
            (wrongDevice.gate as? NotificationDeepLinkGateState.Blocked)?.reason,
        )

        val missingEnv = NotificationDeepLinkGateReducer.receive(
            NotificationDeepLinkMachineState(),
            request,
            hostContext(hostId = "host-A", envId = null, deviceId = "dev-A"),
        )
        assertEquals(
            NotificationDeepLinkBlockReason.CREDENTIAL_MISMATCH,
            (missingEnv.gate as? NotificationDeepLinkGateState.Blocked)?.reason,
        )

        val lockedA = NotificationDeepLinkGateReducer.receive(
            NotificationDeepLinkMachineState(),
            request,
            hostContext(hostId = "host-A", envId = "env-A", deviceId = "dev-A"),
        )
        val switchedMidAuth = NotificationDeepLinkGateReducer.onBiometricResult(
            current = lockedA,
            succeeded = true,
            biometricAvailable = true,
            hostContext = hostContext(hostId = "host-B", envId = "env-B", deviceId = "dev-B"),
        )
        assertEquals(
            NotificationDeepLinkBlockReason.CREDENTIAL_MISMATCH,
            (switchedMidAuth.gate as? NotificationDeepLinkGateState.Blocked)?.reason,
        )

        val expiredMidAuth = NotificationDeepLinkGateReducer.onBiometricResult(
            current = lockedA,
            succeeded = true,
            biometricAvailable = true,
            hostContext = hostContext(hostId = "host-A", envId = "env-A", deviceId = "dev-A", authExpired = true),
        )
        assertEquals(
            NotificationDeepLinkBlockReason.SESSION_EXPIRED,
            (expiredMidAuth.gate as? NotificationDeepLinkGateState.Blocked)?.reason,
        )
    }

    @Test
    fun screenOffRelocksAndDuplicateDeliveryAfterRestartIsBlockedAndReadOnlyOfflineAreFlagged() {
        val request = NotificationDeepLinkRequest(
            target = NotificationDeepLinkTarget.BotThread(botId = "bot-1", sessionId = "s-1"),
            deliveryId = "deliv-3",
            expectedHostId = "host-1",
            requiresBiometricUnlock = true,
            fromLockScreen = true,
        )
        val ctx = hostContext(scope = MobileScope.MOBILE_READONLY.wire, reachable = false)

        val locked = NotificationDeepLinkGateReducer.receive(NotificationDeepLinkMachineState(), request, ctx)
        val unlocked = NotificationDeepLinkGateReducer.onBiometricResult(locked, succeeded = true, biometricAvailable = true, hostContext = ctx)
        val ready = unlocked.gate as? NotificationDeepLinkGateState.ReadyToRoute
        assertNotNull(ready)
        assertTrue(ready?.readOnlyMode == true)
        assertTrue(ready?.requiresOnlineVerification == true)

        val afterScreenOff = NotificationDeepLinkGateReducer.onScreenOffOrBackground(unlocked)
        assertTrue(afterScreenOff.gate is NotificationDeepLinkGateState.LockedPendingAuth)
        assertNull(afterScreenOff.activeGrant)

        val relockedUnlocked = NotificationDeepLinkGateReducer.onBiometricResult(
            afterScreenOff,
            succeeded = true,
            biometricAvailable = true,
            hostContext = ctx,
        )
        val consumed = NotificationDeepLinkGateReducer.onRouteConsumed(relockedUnlocked, "deliv-3")
        assertEquals(NotificationDeepLinkGateState.Idle, consumed.gate)

        val replay = NotificationDeepLinkGateReducer.receive(consumed, request, ctx)
        assertEquals(
            NotificationDeepLinkBlockReason.DUPLICATE_DELIVERY,
            (replay.gate as? NotificationDeepLinkGateState.Blocked)?.reason,
        )
    }

    @Test
    fun resolvesNotificationEntryToExactApprovalEvidenceBotOrProjectSession() {
        val approval = BotApprovalItem(
            approvalId = "apr_7",
            cardId = "apr:apr_7",
            botId = "bot-1",
            botDisplayName = "Ops",
            runId = "run-7",
            actionId = "act-7",
            descriptor = ActionDescriptor(
                actionClass = ActionClass.SEND,
                toolName = "send_email",
                target = "user@example.test",
                reversible = false,
                tainted = false,
                payloadSha256 = "a".repeat(64),
                policyEpoch = 1,
            ),
            botProseNote = "",
            createdAtEpochMs = 1_000L,
            expiresAtEpochMs = 2_000_000_000_000L,
        )
        val evidence = EvidenceTarget(
            runId = "run-ev",
            projectId = "proj-1",
            title = "Diff",
            cardState = CardState.READY_TO_MERGE,
            sessionId = "sess-ev",
            headSha = "deadbeef",
            actions = emptyList(),
        )
        val bot = BotSummary(
            botId = "bot-9",
            slug = "worker",
            displayName = "Worker",
            role = "worker",
            cardState = CardState.WORKING,
            characterState = BotCharacterState.WORKING,
            hueSlot = AgentHueSlot.entries.first(),
            policyEpoch = 1,
            activeRunId = "run-bot-9",
        )
        val snapshot = DeskSnapshot(
            serverVersion = "0.7.14",
            generatedAt = "2026-12-13T00:00:00Z",
            estop = EstopState(active = false),
            bots = listOf(bot),
            approvals = listOf(approval),
            rooms = emptyList(),
            boardCards = emptyList(),
            notifications = emptyList(),
            evidence = listOf(evidence),
            orchestratorSessionId = null,
        )

        assertEquals(
            NotificationEntryRoute.Approval("apr_7"),
            NotificationEntryRouteResolver.resolve(
                NotificationEntry(
                    id = "apr_7",
                    title = "승인 필요",
                    kindTag = "승인",
                    createdAtEpochMs = 10L,
                    isOpen = true,
                    isError = false,
                    cardState = CardState.NEEDS_YOU,
                    sessionId = "run-7",
                ),
                snapshot,
            ),
        )
        assertEquals(
            NotificationEntryRoute.EvidenceDetail("run-ev"),
            NotificationEntryRouteResolver.resolve(
                NotificationEntry(
                    id = "n-ev",
                    title = "증거 준비",
                    kindTag = "리뷰",
                    createdAtEpochMs = 10L,
                    isOpen = true,
                    isError = false,
                    cardState = CardState.READY_TO_MERGE,
                    sessionId = "sess-ev",
                ),
                snapshot,
            ),
        )
        assertEquals(
            NotificationEntryRoute.BotThread("bot-9"),
            NotificationEntryRouteResolver.resolve(
                NotificationEntry(
                    id = "n-bot",
                    title = "봇 응답",
                    kindTag = "봇",
                    createdAtEpochMs = 10L,
                    isOpen = true,
                    isError = false,
                    cardState = CardState.WORKING,
                    sessionId = "run-bot-9",
                ),
                snapshot,
            ),
        )
        assertEquals(
            NotificationEntryRoute.ProjectSession("sess-proj-4", ""),
            NotificationEntryRouteResolver.resolve(
                NotificationEntry(
                    id = "n-proj",
                    title = "대화 완료",
                    kindTag = "대화",
                    createdAtEpochMs = 10L,
                    isOpen = true,
                    isError = false,
                    cardState = CardState.MERGED,
                    sessionId = "sess-proj-4",
                ),
                snapshot,
            ),
        )
    }
}
