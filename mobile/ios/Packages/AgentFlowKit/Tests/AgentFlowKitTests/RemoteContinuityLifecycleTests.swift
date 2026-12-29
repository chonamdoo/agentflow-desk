import XCTest
@testable import AgentFlowData

final class RemoteContinuityLifecycleTests: XCTestCase {
    func testKeepsEncryptedRemoteHiddenUntilAllGatesPass() {
        XCTAssertFalse(
            RemoteContinuityAvailabilityGate.isExposureAllowed(
                optInEnabled: false,
                capabilitiesSchema: 1,
                capabilityState: "available",
                requiredVerificationPassed: true
            )
        )
        XCTAssertFalse(
            RemoteContinuityAvailabilityGate.isExposureAllowed(
                optInEnabled: true,
                capabilitiesSchema: 1,
                capabilityState: "unavailable",
                requiredVerificationPassed: true
            )
        )
        XCTAssertFalse(
            RemoteContinuityAvailabilityGate.isExposureAllowed(
                optInEnabled: true,
                capabilitiesSchema: 2,
                capabilityState: "available",
                requiredVerificationPassed: true
            )
        )
        XCTAssertFalse(
            RemoteContinuityAvailabilityGate.isExposureAllowed(
                optInEnabled: true,
                capabilitiesSchema: 1,
                capabilityState: "available",
                requiredVerificationPassed: false
            )
        )
        XCTAssertTrue(
            RemoteContinuityAvailabilityGate.isExposureAllowed(
                optInEnabled: true,
                capabilitiesSchema: 1,
                capabilityState: "available",
                requiredVerificationPassed: true
            )
        )

        let lifecycle = RemoteContinuityLifecycle(hostId: "host-a")
        XCTAssertFalse(lifecycle.isEncryptedRemoteExposed)
        XCTAssertFalse(lifecycle.adapter.isEncryptedRemoteEnabled)
    }

    func testSeparatesNetworkChangeFromRelayDisconnectAndBlocksAutoResend() {
        let lifecycle = RemoteContinuityLifecycle(hostId: "host-a")
        lifecycle.onRelayConnected()
        XCTAssertTrue(lifecycle.recordReadCursor(wsSeq: 42, agUiLastEventId: "r:1,g:10", uiApplied: true))
        let token = lifecycle.captureRequestToken()

        let net = lifecycle.onNetworkChanged(.cellular)
        XCTAssertFalse(net.treatedAsRevocation)
        XCTAssertFalse(net.treatedAsUserAbort)
        XCTAssertEqual(net.autoResendMutations, 0)
        XCTAssertEqual(lifecycle.shouldAcceptResponse(token), .accept)

        let drop = lifecycle.onRelayDisconnected(nowMs: 1_000)
        XCTAssertTrue(drop.readRecoveryPending)
        XCTAssertFalse(drop.calledAbort)
        XCTAssertFalse(drop.calledHoldDisconnect)
        XCTAssertEqual(drop.autoResendMutations, 0)
        XCTAssertEqual(lifecycle.shouldAcceptResponse(token), .discard(.staleEpoch))

        let bg = lifecycle.onBackgroundReturn()
        XCTAssertTrue(bg.shouldRecoverReads)
        XCTAssertEqual(bg.autoResendMutations, 0)
        XCTAssertEqual(bg.readPlan?.wsFromSeq, 42)
        XCTAssertEqual(bg.readPlan?.agUiLastEventId, "r:1,g:10")
    }

    func testDiscardsLateResponsesAfterHostSwitchAndDeduplicatesMutations() {
        let lifecycle = RemoteContinuityLifecycle(
            hostId: "host-a",
            optInEnabled: true,
            requiredVerificationPassed: true
        )
        lifecycle.updateAvailability(
            capabilitiesSchema: 1,
            capabilityState: "available",
            updateCapability: true
        )
        XCTAssertTrue(lifecycle.isEncryptedRemoteExposed)
        XCTAssertTrue(lifecycle.recordReadCursor(wsSeq: 500, uiApplied: true))
        XCTAssertTrue(lifecycle.resetReadCursorOnResync(wsSeq: 3))
        XCTAssertEqual(lifecycle.snapshot().lastWsSeq, 3)
        XCTAssertTrue(lifecycle.recordReadCursor(wsSeq: 12, uiApplied: true))
        let tokenA = lifecycle.captureRequestToken()
        let send = RemoteRequestDescriptor(kind: .messageSend, clientMessageId: "cmsg-1")

        let first = lifecycle.registerMutation(request: send, token: tokenA)
        XCTAssertTrue(first.accepted)
        XCTAssertFalse(first.autoRetryAllowed)
        XCTAssertTrue(first.idempotencyContractExists)

        let dup = lifecycle.registerMutation(request: send, token: tokenA)
        XCTAssertFalse(dup.accepted)
        XCTAssertEqual(dup.rejection, .duplicateInFlight)

        let approveA = lifecycle.registerMutation(request: RemoteRequestDescriptor(kind: .approve), token: tokenA)
        let approveB = lifecycle.registerMutation(request: RemoteRequestDescriptor(kind: .approve), token: tokenA)
        XCTAssertTrue(approveA.accepted)
        XCTAssertTrue(approveB.accepted)
        XCTAssertNotEqual(approveA.mutationKey, approveB.mutationKey)

        XCTAssertTrue(lifecycle.settleMutation(request: send, token: tokenA))
        let dupSettled = lifecycle.registerMutation(request: send, token: tokenA)
        XCTAssertFalse(dupSettled.accepted)
        XCTAssertEqual(dupSettled.rejection, .duplicateSettled)

        lifecycle.onRelayDisconnected(nowMs: 1_500)
        XCTAssertEqual(lifecycle.snapshot().inFlightMutationCount, 0)
        XCTAssertEqual(lifecycle.snapshot().unknownOutcomeMutationCount, 2)

        let switched = lifecycle.onHostSwitched(to: "host-b", nowMs: 2_000)
        XCTAssertFalse(switched.encryptedRemoteExposed)
        XCTAssertFalse(switched.serverCapabilityAvailable)
        XCTAssertFalse(switched.requiredVerificationPassed)
        XCTAssertEqual(switched.lastWsSeq, 0)
        XCTAssertEqual(switched.inFlightMutationCount, 0)
        XCTAssertEqual(lifecycle.shouldAcceptResponse(tokenA), .discard(.staleHost))

        let revoked = lifecycle.onPermissionRevoked(nowMs: 3_000)
        XCTAssertTrue(revoked.revoked)
        XCTAssertTrue(revoked.clearedReadState)
        XCTAssertTrue(revoked.clearedMutations)
        XCTAssertFalse(lifecycle.onBackgroundReturn().shouldRecoverReads)
    }
}
