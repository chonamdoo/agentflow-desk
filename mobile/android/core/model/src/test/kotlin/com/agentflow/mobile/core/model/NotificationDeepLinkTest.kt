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
        hostHydrated: Boolean = true,
    ) = NotificationHostContext(
        activeHostId = hostId,
        activeEnvironmentId = envId,
        activeDeviceId = deviceId,
        activeScope = scope,
        sessionEpoch = sessionEpoch,
        authExpired = authExpired,
        reachable = reachable,
        hostHydrated = hostHydrated,
    )

    @Test
    fun parsesApprovalBotSessionRoomQaUrisAndRoundTripsQaBundleAndFailClosesMalformedIds() {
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

        val externalSession = NotificationDeepLinkParser.parseUri("agentflow://session?sessionId=sess-123&projectName=desk")
        assertNotNull(externalSession)
        assertTrue(externalSession?.requiresBiometricUnlock == true)

        val qaRequest = NotificationDeepLinkRequest(
            target = NotificationDeepLinkTarget.QaDetail(
                QaResumeAnchor(
                    afRun = "run-99",
                    requestId = "req-7",
                    attempt = 2,
                    platform = QaPlatform.ANDROID,
                ),
            ),
            deliveryId = "qa-deliv-99",
            expectedHostId = "host-1",
            expectedEnvironmentId = "env-1",
            expectedDeviceId = "dev-1",
            requiresBiometricUnlock = true,
            fromLockScreen = true,
        )
        val qaBundle = NotificationDeepLinkParser.toBundleMap(qaRequest)
        val restoredQa = NotificationDeepLinkParser.fromBundleMap(qaBundle)
        assertNotNull(restoredQa)
        assertEquals(qaRequest.target, restoredQa?.target)
        assertEquals("qa-deliv-99", restoredQa?.deliveryId)
        assertEquals("host-1", restoredQa?.expectedHostId)

        assertNull(NotificationDeepLinkParser.parseUri("https://evil.example/approval?approvalId=apr_1"))
        assertNull(NotificationDeepLinkParser.parseUri("agentflow://approval?approvalId=../secrets"))
        assertNull(NotificationDeepLinkParser.parseUri("agentflow://approval?approvalId=apr_1&hostId=../bad"))
        assertNull(NotificationDeepLinkParser.parseUri("agentflow://approval?approvalId=apr_1&environmentId="))
        assertNull(NotificationDeepLinkParser.parseUri("agentflow://approval?approvalId=apr_1&deviceId=a/b"))
        assertNull(NotificationDeepLinkParser.parseExtras(mapOf("approvalId" to "apr_1", "hostId" to "../bad")))
        assertNull(NotificationDeepLinkParser.parseUri("agentflow://qa?afRun=../bad&requestId=req-1"))
        assertNull(NotificationDeepLinkParser.parseUri("agentflow://qa?afRun=run-1&requestId=req/bad"))
        assertNull(NotificationDeepLinkParser.parseExtras(mapOf("targetKind" to "qa", "afRun" to "../bad", "requestId" to "req-1")))
        assertNull(NotificationDeepLinkParser.parseUri("agentflow://session?sessionId=bad/path"))
        assertNull(NotificationDeepLinkParser.parseUri("agentflow://bot?botId="))
        assertNull(NotificationDeepLinkParser.parseExtras(mapOf("cardId" to "apr:")))
    }

    @Test
    fun coldStartHydrationDefersUntilHostArrivesAndTransitionsCleanlyWithoutPermanentBlock() {
        val request = NotificationDeepLinkRequest(
            target = NotificationDeepLinkTarget.Approval(approvalId = "apr_cold"),
            deliveryId = "deliv-cold",
            expectedHostId = "host-1",
            expectedEnvironmentId = "env-1",
            expectedDeviceId = "dev-1",
            requiresBiometricUnlock = true,
            fromLockScreen = true,
        )
        val unhydrated = hostContext(hostId = null, envId = null, deviceId = null, hostHydrated = false)
        val awaiting = NotificationDeepLinkGateReducer.receive(NotificationDeepLinkMachineState(), request, unhydrated)
        assertTrue(awaiting.gate is NotificationDeepLinkGateState.AwaitingHostHydration)

        val hydrated = NotificationDeepLinkGateReducer.onHostOrSessionChanged(awaiting, hostContext(hostHydrated = true))
        assertTrue(hydrated.gate is NotificationDeepLinkGateState.LockedPendingAuth)

        val unhydratedNoHost = NotificationDeepLinkGateReducer.onHostOrSessionChanged(
            awaiting,
            hostContext(hostId = null, envId = null, deviceId = null, hostHydrated = true),
        )
        assertEquals(
            NotificationDeepLinkBlockReason.HOST_NOT_CONNECTED,
            (unhydratedNoHost.gate as? NotificationDeepLinkGateState.Blocked)?.reason,
        )
    }

    @Test
    fun biometricCancelBlocksWithoutRoutingOrApprovingAndMidAuthHostSwitchBlocksEvenWithoutExpectedHostId() {
        val unboundRequest = NotificationDeepLinkRequest(
            target = NotificationDeepLinkTarget.Approval(approvalId = "apr_1"),
            deliveryId = "deliv-1",
            expectedHostId = null,
            requiresBiometricUnlock = true,
            fromLockScreen = true,
        )
        val ctxA = hostContext(hostId = "host-A", sessionEpoch = 100L)
        val ctxB = hostContext(hostId = "host-B", sessionEpoch = 200L)

        val locked = NotificationDeepLinkGateReducer.receive(NotificationDeepLinkMachineState(), unboundRequest, ctxA)
        assertTrue(locked.gate is NotificationDeepLinkGateState.LockedPendingAuth)

        val cancelled = NotificationDeepLinkGateReducer.onBiometricResult(
            current = locked,
            succeeded = false,
            biometricAvailable = true,
            hostContext = ctxA,
        )
        val blocked = cancelled.gate as? NotificationDeepLinkGateState.Blocked
        assertEquals(NotificationDeepLinkBlockReason.BIOMETRIC_CANCELLED, blocked?.reason)
        assertTrue(blocked?.canRetryAuth == true)

        val switchedWhileLocked = NotificationDeepLinkGateReducer.onHostOrSessionChanged(locked, ctxB)
        assertEquals(
            NotificationDeepLinkBlockReason.CREDENTIAL_MISMATCH,
            (switchedWhileLocked.gate as? NotificationDeepLinkGateState.Blocked)?.reason,
        )
        assertFalse((switchedWhileLocked.gate as NotificationDeepLinkGateState.Blocked).canRetryAuth)

        val switchedBeforeResult = NotificationDeepLinkGateReducer.onBiometricResult(
            current = locked,
            succeeded = true,
            biometricAvailable = true,
            hostContext = ctxB,
        )
        assertEquals(
            NotificationDeepLinkBlockReason.CREDENTIAL_MISMATCH,
            (switchedBeforeResult.gate as? NotificationDeepLinkGateState.Blocked)?.reason,
        )

        val retried = NotificationDeepLinkGateReducer.onRetryAuth(cancelled, ctxA)
        assertTrue(retried.gate is NotificationDeepLinkGateState.LockedPendingAuth)
        val unlocked = NotificationDeepLinkGateReducer.onBiometricResult(retried, succeeded = true, biometricAvailable = true, hostContext = ctxA)
        assertTrue(unlocked.gate is NotificationDeepLinkGateState.ReadyToRoute)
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
    fun resolvesNotificationEntryByExactApprovalIdWithoutSessionHijackingNonApprovalAlerts() {
        val approval1 = BotApprovalItem(
            approvalId = "apr_7",
            cardId = "apr:apr_7",
            botId = "bot-1",
            botDisplayName = "Ops",
            runId = "shared-run",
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
        val approval2 = approval1.copy(
            approvalId = "apr_8",
            cardId = "apr:apr_8",
            actionId = "act-8",
        )
        val evidence = EvidenceTarget(
            runId = "run-ev",
            projectId = "proj-1",
            title = "Diff",
            cardState = CardState.READY_TO_MERGE,
            sessionId = "shared-run",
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
            approvals = listOf(approval1, approval2),
            rooms = emptyList(),
            boardCards = emptyList(),
            notifications = emptyList(),
            evidence = listOf(evidence),
            orchestratorSessionId = null,
        )

        assertEquals(
            NotificationEntryRoute.Approval("apr_8"),
            NotificationEntryRouteResolver.resolve(
                NotificationEntry(
                    id = "apr_8",
                    title = "승인 필요",
                    kindTag = "승인",
                    createdAtEpochMs = 10L,
                    isOpen = true,
                    isError = false,
                    cardState = CardState.NEEDS_YOU,
                    sessionId = "shared-run",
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
                    sessionId = "shared-run",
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

    @Test
    fun staleBiometricCallbackFromSupersededRequestOrGenerationIsIgnored() {
        val ctx = NotificationHostContext(
            activeHostId = "host-A",
            activeEnvironmentId = "env-A",
            activeDeviceId = "dev-A",
            activeScope = "mobile:standard",
            sessionEpoch = 100L,
            authExpired = false,
            reachable = true,
            hostHydrated = true,
        )
        val req1 = NotificationDeepLinkRequest(
            target = NotificationDeepLinkTarget.Approval("apr-1"),
            deliveryId = "deliv-1",
            expectedHostId = "host-A",
            expectedEnvironmentId = "env-A",
            expectedDeviceId = "dev-A",
            requiresBiometricUnlock = true,
            fromLockScreen = true,
        )
        val req2 = NotificationDeepLinkRequest(
            target = NotificationDeepLinkTarget.Approval("apr-2"),
            deliveryId = "deliv-2",
            expectedHostId = "host-A",
            expectedEnvironmentId = "env-A",
            expectedDeviceId = "dev-A",
            requiresBiometricUnlock = true,
            fromLockScreen = true,
        )

        val locked1 = NotificationDeepLinkGateReducer.receive(NotificationDeepLinkMachineState(), req1, ctx)
        val gate1 = locked1.gate as NotificationDeepLinkGateState.LockedPendingAuth
        assertEquals("deliv-1", gate1.request.deliveryId)
        assertTrue(gate1.authGeneration > 0L)

        val locked2 = NotificationDeepLinkGateReducer.receive(locked1, req2, ctx)
        val gate2 = locked2.gate as NotificationDeepLinkGateState.LockedPendingAuth
        assertEquals("deliv-2", gate2.request.deliveryId)
        assertTrue(gate2.authGeneration > gate1.authGeneration)

        val afterStaleSuccess = NotificationDeepLinkGateReducer.onBiometricResult(
            current = locked2,
            succeeded = true,
            biometricAvailable = true,
            hostContext = ctx,
            expectedDeliveryId = gate1.request.deliveryId,
            expectedAuthGeneration = gate1.authGeneration,
        )
        assertEquals(locked2, afterStaleSuccess)

        val afterStaleCancel = NotificationDeepLinkGateReducer.onBiometricResult(
            current = locked2,
            succeeded = false,
            biometricAvailable = true,
            hostContext = ctx,
            expectedDeliveryId = gate1.request.deliveryId,
            expectedAuthGeneration = gate1.authGeneration,
        )
        assertEquals(locked2, afterStaleCancel)

        val lockedAAgain = NotificationDeepLinkGateReducer.receive(locked2, req1, ctx)
        val gateA3 = lockedAAgain.gate as NotificationDeepLinkGateState.LockedPendingAuth
        assertEquals("deliv-1", gateA3.request.deliveryId)
        assertTrue(gateA3.authGeneration > gate2.authGeneration)

        assertEquals(
            lockedAAgain,
            NotificationDeepLinkGateReducer.onBiometricResult(
                current = lockedAAgain,
                succeeded = true,
                biometricAvailable = true,
                hostContext = ctx,
                expectedDeliveryId = gate1.request.deliveryId,
                expectedAuthGeneration = gate1.authGeneration,
            ),
        )
        assertEquals(
            lockedAAgain,
            NotificationDeepLinkGateReducer.onBiometricResult(
                current = lockedAAgain,
                succeeded = false,
                biometricAvailable = true,
                hostContext = ctx,
                expectedDeliveryId = gate1.request.deliveryId,
                expectedAuthGeneration = gate1.authGeneration,
            ),
        )

        val cancelledA3 = NotificationDeepLinkGateReducer.onBiometricResult(
            current = lockedAAgain,
            succeeded = false,
            biometricAvailable = true,
            hostContext = ctx,
            expectedDeliveryId = gateA3.request.deliveryId,
            expectedAuthGeneration = gateA3.authGeneration,
        )
        val blockedA3 = cancelledA3.gate as NotificationDeepLinkGateState.Blocked
        assertTrue(blockedA3.canRetryAuth)
        assertTrue(blockedA3.authGeneration > gateA3.authGeneration)

        assertEquals(
            cancelledA3,
            NotificationDeepLinkGateReducer.onBiometricResult(
                current = cancelledA3,
                succeeded = true,
                biometricAvailable = true,
                hostContext = ctx,
                expectedDeliveryId = gateA3.request.deliveryId,
                expectedAuthGeneration = gateA3.authGeneration,
            ),
        )

        val retriedA = NotificationDeepLinkGateReducer.onRetryAuth(cancelledA3, ctx)
        val gateA4 = retriedA.gate as NotificationDeepLinkGateState.LockedPendingAuth
        assertTrue(gateA4.authGeneration > blockedA3.authGeneration)

        assertEquals(
            retriedA,
            NotificationDeepLinkGateReducer.onBiometricResult(
                current = retriedA,
                succeeded = true,
                biometricAvailable = true,
                hostContext = ctx,
                expectedDeliveryId = gateA3.request.deliveryId,
                expectedAuthGeneration = gateA3.authGeneration,
            ),
        )
        assertEquals(
            retriedA,
            NotificationDeepLinkGateReducer.onBiometricResult(
                current = retriedA,
                succeeded = false,
                biometricAvailable = true,
                hostContext = ctx,
                expectedDeliveryId = gateA3.request.deliveryId,
                expectedAuthGeneration = gateA3.authGeneration,
            ),
        )

        val authorizedA = NotificationDeepLinkGateReducer.onBiometricResult(
            current = retriedA,
            succeeded = true,
            biometricAvailable = true,
            hostContext = ctx,
            expectedDeliveryId = gateA4.request.deliveryId,
            expectedAuthGeneration = gateA4.authGeneration,
        )
        assertTrue(authorizedA.gate is NotificationDeepLinkGateState.ReadyToRoute)

        val relockedA = NotificationDeepLinkGateReducer.onScreenOffOrBackground(authorizedA)
        val relockedGate = relockedA.gate as NotificationDeepLinkGateState.LockedPendingAuth
        assertTrue(relockedGate.authGeneration > gateA4.authGeneration)

        val afterOldGenSameDelivery = NotificationDeepLinkGateReducer.onBiometricResult(
            current = relockedA,
            succeeded = true,
            biometricAvailable = true,
            hostContext = ctx,
            expectedDeliveryId = gateA4.request.deliveryId,
            expectedAuthGeneration = gateA4.authGeneration,
        )
        assertEquals(relockedA, afterOldGenSameDelivery)

        val relockedAgainWhileLocked = NotificationDeepLinkGateReducer.onScreenOffOrBackground(relockedA)
        val relockedAgainGate = relockedAgainWhileLocked.gate as NotificationDeepLinkGateState.LockedPendingAuth
        assertEquals(relockedGate.authGeneration + 1L, relockedAgainGate.authGeneration)

        val afterPreBackgroundLockedGen = NotificationDeepLinkGateReducer.onBiometricResult(
            current = relockedAgainWhileLocked,
            succeeded = true,
            biometricAvailable = true,
            hostContext = ctx,
            expectedDeliveryId = relockedGate.request.deliveryId,
            expectedAuthGeneration = relockedGate.authGeneration,
        )
        assertEquals(relockedAgainWhileLocked, afterPreBackgroundLockedGen)

        val afterFreshGen = NotificationDeepLinkGateReducer.onBiometricResult(
            current = relockedAgainWhileLocked,
            succeeded = true,
            biometricAvailable = true,
            hostContext = ctx,
            expectedDeliveryId = relockedAgainGate.request.deliveryId,
            expectedAuthGeneration = relockedAgainGate.authGeneration,
        )
        assertTrue(afterFreshGen.gate is NotificationDeepLinkGateState.ReadyToRoute)
    }
}
