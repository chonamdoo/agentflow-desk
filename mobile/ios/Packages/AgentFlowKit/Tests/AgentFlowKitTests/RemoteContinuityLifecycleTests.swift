import AgentFlowDomain
import XCTest
@testable import AgentFlowData

private final class LifecycleMemoryTokenStore: SecureTokenStore, @unchecked Sendable {
    private let lock = NSLock()
    private var tokens: [String: String] = [:]

    func saveToken(_ token: String, forKey key: String) throws {
        lock.withLock { tokens[key] = token }
    }

    func loadToken(forKey key: String) -> String? {
        lock.withLock { tokens[key] }
    }

    func deleteToken(forKey key: String) {
        lock.withLock { _ = tokens.removeValue(forKey: key) }
    }
}

private final class LifecycleStubSocket: DeskWebSocketConnection, @unchecked Sendable {
    private let lock = NSLock()
    private var continuation: CheckedContinuation<URLSessionWebSocketTask.Message, Error>?

    func resume() {}

    func receive() async throws -> URLSessionWebSocketTask.Message {
        try await withCheckedThrowingContinuation { cont in
            lock.withLock { continuation = cont }
        }
    }

    func send(_ message: URLSessionWebSocketTask.Message) async throws {}

    func cancel(with closeCode: URLSessionWebSocketTask.CloseCode, reason: Data?) {
        let cont = lock.withLock { () -> CheckedContinuation<URLSessionWebSocketTask.Message, Error>? in
            let current = continuation
            continuation = nil
            return current
        }
        cont?.resume(throwing: CancellationError())
    }
}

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

    func testHubPreservesInjectedLifecycleOnFirstConnectAndKeepsRevokedOnSameEndpointReentry() async throws {
        let tokenStore = LifecycleMemoryTokenStore()
        let profileStore = RemoteProfileStore(tokenStore: tokenStore, apiClient: AgentFlowAPIClient())
        let profile = RemoteHostProfile(
            id: "host-a",
            label: "Host A",
            baseURL: URL(string: "https://host-a.ts.net")!,
            scope: .standard
        )
        try await profileStore.saveProfile(profile, bearerToken: "tok-a")
        _ = try await profileStore.selectProfile(id: profile.id)
        let injected = RemoteContinuityLifecycle(hostId: "initial")
        let client = LiveDeskRoomRealtimeClient(
            profileStore: profileStore,
            webSocketFactory: { _ in LifecycleStubSocket() },
            continuityLifecycle: injected
        )

        let sub1 = client.hub.subscribe(requiresStrictSubscribeSend: false) { _ in }
        try await Task.sleep(for: .milliseconds(50))
        XCTAssertTrue(client.continuityLifecycle === injected)
        XCTAssertEqual(client.continuityLifecycle.snapshot().hostId, "host-a")

        client.continuityLifecycle.onPermissionRevoked(nowMs: 1_000)
        client.hub.unsubscribe(sub1)

        let sub2 = client.hub.subscribe(requiresStrictSubscribeSend: false) { _ in }
        try await Task.sleep(for: .milliseconds(50))
        XCTAssertTrue(client.continuityLifecycle === injected)
        XCTAssertTrue(client.continuityLifecycle.snapshot().revoked)
        client.hub.unsubscribe(sub2)

        try await profileStore.saveProfile(profile, bearerToken: "tok-a-repaired")
        let sub3 = client.hub.subscribe(requiresStrictSubscribeSend: false) { _ in }
        try await Task.sleep(for: .milliseconds(50))
        XCTAssertFalse(client.continuityLifecycle === injected)
        XCTAssertFalse(client.continuityLifecycle.snapshot().revoked)
        XCTAssertEqual(client.continuityLifecycle.snapshot().hostId, "host-a")
        client.continuityLifecycle.onPermissionRevoked(nowMs: 2_000)
        client.invalidateHub()
        client.hub.unsubscribe(sub3)

        let hostB = RemoteHostProfile(
            id: "host-b",
            label: "Host B",
            baseURL: URL(string: "https://host-b.ts.net")!,
            scope: .standard
        )
        try await profileStore.saveProfile(hostB, bearerToken: "tok-b")
        _ = try await profileStore.selectProfile(id: hostB.id)
        let sub4 = client.hub.subscribe(requiresStrictSubscribeSend: false) { _ in }
        try await Task.sleep(for: .milliseconds(50))
        XCTAssertFalse(client.continuityLifecycle.snapshot().revoked)
        XCTAssertEqual(client.continuityLifecycle.snapshot().hostId, "host-b")
        client.hub.unsubscribe(sub4)
    }
}
