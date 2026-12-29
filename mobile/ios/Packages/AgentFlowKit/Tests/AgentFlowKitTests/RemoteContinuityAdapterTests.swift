import AgentFlowData
import AgentFlowDomain
import CryptoKit
import Foundation
import XCTest

final class RemoteContinuityAdapterTests: XCTestCase {
    private final class MockPathProvider: RemoteNetworkPathProviding, @unchecked Sendable {
        private let lock = NSLock()
        private var handlers: [Int: @Sendable (RemoteNetworkPathSnapshot) -> Void] = [:]
        private var allHandlers: [Int: @Sendable (RemoteNetworkPathSnapshot) -> Void] = [:]
        private var nextToken = 0
        private(set) var startCount = 0
        private(set) var stopCount = 0

        func start(onUpdate: @escaping @Sendable (RemoteNetworkPathSnapshot) -> Void) {
            lock.lock()
            startCount += 1
            nextToken += 1
            let token = nextToken
            handlers[token] = onUpdate
            allHandlers[token] = onUpdate
            lock.unlock()
        }

        func stop() {
            lock.lock()
            stopCount += 1
            handlers.removeValue(forKey: nextToken)
            lock.unlock()
        }

        func emit(_ snapshot: RemoteNetworkPathSnapshot) {
            lock.lock()
            let activeHandlers = Array(handlers.values)
            lock.unlock()
            for handler in activeHandlers {
                handler(snapshot)
            }
        }

        @discardableResult
        func emitFromToken(_ token: Int, snapshot: RemoteNetworkPathSnapshot) -> Bool {
            lock.lock()
            let handler = allHandlers[token]
            lock.unlock()
            guard let handler else { return false }
            handler(snapshot)
            return true
        }
    }

    private final class SnapshotBox: @unchecked Sendable {
        private let lock = NSLock()
        private var items: [RemoteNetworkPathSnapshot] = []

        func append(_ item: RemoteNetworkPathSnapshot) {
            lock.lock()
            items.append(item)
            lock.unlock()
        }

        var values: [RemoteNetworkPathSnapshot] {
            lock.lock()
            defer { lock.unlock() }
            return items
        }
    }

    private final class CounterBox: @unchecked Sendable {
        private let lock = NSLock()
        private var value = 0

        func next() -> Int {
            lock.lock()
            defer { lock.unlock() }
            value += 1
            return value
        }
    }

    private static func hex(_ data: Data) -> String {
        data.map { String(format: "%02x", $0) }.joined()
    }

    private static func sampleNoiseKey(fill: UInt8) -> Data {
        Data(repeating: fill, count: 32)
    }

    private static func makeRotationProof(
        protocolVersion: UInt8 = HostKeyRotationProof.expectedProtocolVersion,
        hostId: String,
        prevKey: P256.Signing.PrivateKey,
        newKey: P256.Signing.PrivateKey,
        newNoiseKey: Data = sampleNoiseKey(fill: 0x44),
        prevEpoch: UInt64,
        newEpoch: UInt64,
        issuedAtMs: UInt64 = 1_700_000_000_000,
        overridePrevKeyHex: String? = nil,
        overrideNewKeyHex: String? = nil,
        overrideNoiseKeyHex: String? = nil
    ) throws -> HostKeyRotationProof {
        let prevData = prevKey.publicKey.x963Representation
        let newData = newKey.publicKey.x963Representation
        let prevPayload = try XCTUnwrap(
            HostKeyRotationProof.signingPayload(
                protocolVersion: protocolVersion,
                hostId: hostId,
                prevHostIdentityPublicKey: prevData,
                newHostIdentityPublicKey: newData,
                newHostNoisePublicKey: newNoiseKey,
                prevEpoch: prevEpoch,
                newEpoch: newEpoch,
                issuedAtMs: issuedAtMs,
                role: .old
            )
        )
        let newPayload = try XCTUnwrap(
            HostKeyRotationProof.signingPayload(
                protocolVersion: protocolVersion,
                hostId: hostId,
                prevHostIdentityPublicKey: prevData,
                newHostIdentityPublicKey: newData,
                newHostNoisePublicKey: newNoiseKey,
                prevEpoch: prevEpoch,
                newEpoch: newEpoch,
                issuedAtMs: issuedAtMs,
                role: .new
            )
        )
        let prevSig = try prevKey.signature(for: prevPayload).rawRepresentation
        let newSig = try newKey.signature(for: newPayload).rawRepresentation
        return HostKeyRotationProof(
            protocolVersion: protocolVersion,
            hostId: hostId,
            prevHostIdentityPublicKeyHex: overridePrevKeyHex ?? hex(prevData),
            newHostIdentityPublicKeyHex: overrideNewKeyHex ?? hex(newData),
            newHostNoisePublicKeyHex: overrideNoiseKeyHex ?? hex(newNoiseKey),
            prevEpoch: prevEpoch,
            newEpoch: newEpoch,
            issuedAtMs: issuedAtMs,
            previousKeySignature: prevSig,
            newKeySignature: newSig
        )
    }

    func testEncryptedRemoteIsDisabledByDefaultAndObserverDropsStaleCallbacks() {
        let mockProvider = MockPathProvider()
        let adapter = RemoteContinuityAdapter(
            hostId: "host-1",
            deviceId: "dev-1",
            pathProvider: mockProvider
        )
        XCTAssertFalse(adapter.isEncryptedRemoteEnabled)
        XCTAssertFalse(adapter.isZeroRttBusinessWriteAllowed)

        let box = SnapshotBox()
        adapter.startPathObserver { box.append($0) }
        XCTAssertEqual(mockProvider.startCount, 0)
        XCTAssertFalse(adapter.pathObserver.isMonitoring)

        let enabledProvider = MockPathProvider()
        let enabledObserver = EncryptedRemotePathObserver(
            provider: enabledProvider,
            isEncryptedRemoteEnabled: true
        )
        enabledObserver.start { box.append($0) }
        XCTAssertEqual(enabledProvider.startCount, 1)
        XCTAssertTrue(enabledObserver.isMonitoring)

        let wifi = RemoteNetworkPathSnapshot(
            status: .satisfied,
            transportKind: .wifi,
            isExpensive: false,
            isConstrained: false,
            observedAtMs: 1_000
        )
        let stale = RemoteNetworkPathSnapshot(
            status: .satisfied,
            transportKind: .cellular,
            isExpensive: true,
            isConstrained: true,
            observedAtMs: 2_000
        )
        enabledProvider.emit(wifi)
        XCTAssertEqual(box.values, [wifi])
        XCTAssertEqual(enabledObserver.latestSnapshot, wifi)

        enabledObserver.stop()
        XCTAssertEqual(enabledProvider.stopCount, 1)
        XCTAssertFalse(enabledObserver.isMonitoring)

        enabledObserver.start { box.append($0) }
        XCTAssertEqual(enabledProvider.startCount, 2)
        XCTAssertTrue(enabledProvider.emitFromToken(1, snapshot: stale))
        XCTAssertEqual(box.values, [wifi])
        XCTAssertEqual(enabledObserver.latestSnapshot, wifi)

        let wired = RemoteNetworkPathSnapshot(
            status: .satisfied,
            transportKind: .wired,
            isExpensive: false,
            isConstrained: false,
            observedAtMs: 3_000
        )
        XCTAssertTrue(enabledProvider.emitFromToken(2, snapshot: wired))
        XCTAssertEqual(box.values, [wifi, wired])
        XCTAssertEqual(enabledObserver.latestSnapshot, wired)

        weak var weakObserver: EncryptedRemotePathObserver?
        let deinitProvider = MockPathProvider()
        do {
            let scoped = EncryptedRemotePathObserver(provider: deinitProvider, isEncryptedRemoteEnabled: true)
            weakObserver = scoped
            scoped.start { _ in }
            XCTAssertEqual(deinitProvider.startCount, 1)
        }
        XCTAssertNil(weakObserver)
        XCTAssertEqual(deinitProvider.stopCount, 1)
    }

    func testHostKeyPinningValidationCanonicalizationAndExactTranscriptRotation() throws {
        let store = HostKeyPinStore()
        let hostId = "host-seoul-1"
        let keyV1 = P256.Signing.PrivateKey()
        let keyV2 = P256.Signing.PrivateKey()
        let attackerKey = P256.Signing.PrivateKey()

        let noiseV1 = Self.sampleNoiseKey(fill: 0x11)
        let noiseV2 = Self.sampleNoiseKey(fill: 0x22)
        let zeroNoise = Data(repeating: 0x00, count: 32)

        let keyV1Hex = Self.hex(keyV1.publicKey.x963Representation)
        let keyV2Hex = Self.hex(keyV2.publicKey.x963Representation)
        let attackerHex = Self.hex(attackerKey.publicKey.x963Representation)
        let noiseV1Hex = Self.hex(noiseV1)
        let noiseV2Hex = Self.hex(noiseV2)

        XCTAssertThrowsError(
            try store.pinInitialHostKey(
                hostId: "",
                hostIdentityPublicKeyHex: keyV1Hex,
                hostNoisePublicKeyHex: noiseV1Hex,
                hostKeyEpoch: 1
            )
        ) { error in
            XCTAssertEqual(error as? HostKeyPinError, .invalidHostId)
        }

        XCTAssertThrowsError(
            try store.pinInitialHostKey(
                hostId: hostId,
                hostIdentityPublicKeyHex: keyV1Hex,
                hostNoisePublicKeyHex: noiseV1Hex,
                hostKeyEpoch: 0
            )
        ) { error in
            XCTAssertEqual(error as? HostKeyPinError, .invalidEpoch)
        }

        for invalidHex in ["00", "deadbeef", "zz"] {
            XCTAssertThrowsError(
                try store.pinInitialHostKey(
                    hostId: hostId,
                    hostIdentityPublicKeyHex: invalidHex,
                    hostNoisePublicKeyHex: noiseV1Hex,
                    hostKeyEpoch: 1
                )
            ) { error in
                XCTAssertEqual(error as? HostKeyPinError, .invalidPublicKeyEncoding)
            }
        }

        XCTAssertThrowsError(
            try store.pinInitialHostKey(
                hostId: hostId,
                hostIdentityPublicKeyHex: keyV1Hex,
                hostNoisePublicKeyHex: Self.hex(zeroNoise),
                hostKeyEpoch: 1
            )
        ) { error in
            XCTAssertEqual(error as? HostKeyPinError, .invalidNoisePublicKey)
        }

        XCTAssertThrowsError(
            try store.verifyHostConnection(
                hostId: hostId,
                presentedIdentityPublicKeyHex: keyV1Hex,
                presentedNoisePublicKeyHex: noiseV1Hex,
                presentedEpoch: 1
            )
        ) { error in
            XCTAssertEqual(error as? HostKeyPinError, .hostNotPinned(hostId: hostId))
        }

        try store.pinInitialHostKey(
            hostId: hostId,
            hostIdentityPublicKeyHex: keyV1Hex.uppercased(),
            hostNoisePublicKeyHex: noiseV1Hex.uppercased(),
            hostKeyEpoch: 1
        )
        XCTAssertEqual(
            store.pinnedKey(for: hostId),
            PinnedHostKey(
                hostId: hostId,
                hostIdentityPublicKeyHex: keyV1Hex,
                hostNoisePublicKeyHex: noiseV1Hex,
                hostKeyEpoch: 1
            )
        )

        XCTAssertThrowsError(
            try store.verifyHostConnection(
                hostId: hostId,
                presentedIdentityPublicKeyHex: keyV1Hex,
                presentedNoisePublicKeyHex: noiseV2Hex,
                presentedEpoch: 1
            )
        ) { error in
            XCTAssertEqual(error as? HostKeyPinMismatch, HostKeyPinMismatch(hostId: hostId, pinnedEpoch: 1))
        }

        let aliasedRaw = Self.hex(keyV1.publicKey.rawRepresentation)
        let aliasedCompressed = Self.hex(keyV1.publicKey.compressedRepresentation)
        let aliasedDer = Self.hex(keyV1.publicKey.derRepresentation)
        for aliasedNewKey in [aliasedRaw, aliasedCompressed, aliasedDer] {
            let aliasProof = try Self.makeRotationProof(
                hostId: hostId,
                prevKey: keyV1,
                newKey: keyV1,
                newNoiseKey: noiseV2,
                prevEpoch: 1,
                newEpoch: 2,
                overrideNewKeyHex: aliasedNewKey
            )
            XCTAssertThrowsError(try store.applyRotation(aliasProof)) { error in
                XCTAssertEqual(error as? HostKeyPinError, .unchangedHostKey(hostId: hostId))
            }
        }

        let skippedEpochProof = try Self.makeRotationProof(
            hostId: hostId,
            prevKey: keyV1,
            newKey: keyV2,
            newNoiseKey: noiseV2,
            prevEpoch: 1,
            newEpoch: 3
        )
        XCTAssertThrowsError(try store.applyRotation(skippedEpochProof)) { error in
            XCTAssertEqual(error as? HostKeyPinError, .nonMonotonicEpoch(current: 1, proposed: 3))
        }

        let wrongPrevEpochProof = try Self.makeRotationProof(
            hostId: hostId,
            prevKey: keyV1,
            newKey: keyV2,
            newNoiseKey: noiseV2,
            prevEpoch: 2,
            newEpoch: 3
        )
        XCTAssertThrowsError(try store.applyRotation(wrongPrevEpochProof)) { error in
            XCTAssertEqual(error as? HostKeyPinError, .previousEpochMismatch(current: 1, provided: 2))
        }

        let badVersionProof = try Self.makeRotationProof(
            protocolVersion: 2,
            hostId: hostId,
            prevKey: keyV1,
            newKey: keyV2,
            newNoiseKey: noiseV2,
            prevEpoch: 1,
            newEpoch: 2
        )
        XCTAssertThrowsError(try store.applyRotation(badVersionProof)) { error in
            XCTAssertEqual(error as? HostKeyPinError, .invalidProtocolVersion(2))
        }

        let wrongPrevProof = try Self.makeRotationProof(
            hostId: hostId,
            prevKey: attackerKey,
            newKey: keyV2,
            newNoiseKey: noiseV2,
            prevEpoch: 1,
            newEpoch: 2
        )
        XCTAssertThrowsError(try store.applyRotation(wrongPrevProof)) { error in
            XCTAssertEqual(error as? HostKeyPinError, .previousKeyMismatch(hostId: hostId))
        }

        let expectedOldTranscript = try XCTUnwrap(
            HostKeyRotationProof.signingPayload(
                protocolVersion: 1,
                hostId: hostId,
                prevHostIdentityPublicKey: keyV1.publicKey.x963Representation,
                newHostIdentityPublicKey: keyV2.publicKey.x963Representation,
                newHostNoisePublicKey: noiseV2,
                prevEpoch: 1,
                newEpoch: 2,
                issuedAtMs: 0x0102030405060708,
                role: .old
            )
        )
        var manualRustTranscript = Data("nara-remote-host-rotate-v1\0".utf8)
        manualRustTranscript.append(Data("old\0".utf8))
        manualRustTranscript.append(1)
        let hostIdBytes = Data(hostId.utf8)
        var hostLenBE = UInt16(hostIdBytes.count).bigEndian
        withUnsafeBytes(of: &hostLenBE) { manualRustTranscript.append(contentsOf: $0) }
        manualRustTranscript.append(hostIdBytes)
        var prevEpochBE = UInt64(1).bigEndian
        var newEpochBE = UInt64(2).bigEndian
        var issuedBE = UInt64(0x0102030405060708).bigEndian
        withUnsafeBytes(of: &prevEpochBE) { manualRustTranscript.append(contentsOf: $0) }
        withUnsafeBytes(of: &newEpochBE) { manualRustTranscript.append(contentsOf: $0) }
        manualRustTranscript.append(keyV1.publicKey.x963Representation)
        manualRustTranscript.append(keyV2.publicKey.x963Representation)
        manualRustTranscript.append(noiseV2)
        withUnsafeBytes(of: &issuedBE) { manualRustTranscript.append(contentsOf: $0) }
        XCTAssertEqual(expectedOldTranscript, manualRustTranscript)

        let validProof = try Self.makeRotationProof(
            hostId: hostId,
            prevKey: keyV1,
            newKey: keyV2,
            newNoiseKey: noiseV2,
            prevEpoch: 1,
            newEpoch: 2,
            issuedAtMs: 0x0102030405060708
        )

        let derSigProof = HostKeyRotationProof(
            protocolVersion: 1,
            hostId: hostId,
            prevHostIdentityPublicKeyHex: keyV1Hex,
            newHostIdentityPublicKeyHex: keyV2Hex,
            newHostNoisePublicKeyHex: noiseV2Hex,
            prevEpoch: 1,
            newEpoch: 2,
            issuedAtMs: 0x0102030405060708,
            previousKeySignature: try keyV1.signature(for: expectedOldTranscript).derRepresentation,
            newKeySignature: validProof.newKeySignature
        )
        XCTAssertThrowsError(try store.applyRotation(derSigProof)) { error in
            XCTAssertEqual(error as? HostKeyPinError, .invalidDualSignature(hostId: hostId))
        }

        let upperPinJson = """
        {"hostId":"\(hostId)","hostIdentityPublicKeyHex":"\(keyV2Hex.uppercased())","hostNoisePublicKeyHex":"\(noiseV2Hex.uppercased())","hostKeyEpoch":2}
        """
        let decodedPin = try JSONDecoder().decode(PinnedHostKey.self, from: Data(upperPinJson.utf8))
        XCTAssertEqual(decodedPin.hostIdentityPublicKeyHex, keyV2Hex)
        XCTAssertEqual(decodedPin.hostNoisePublicKeyHex, noiseV2Hex)

        let rotated = try store.applyRotation(validProof)
        XCTAssertEqual(rotated, decodedPin)

        let encoder = JSONEncoder()
        let encodedProof = try encoder.encode(
            HostKeyRotationProof(
                protocolVersion: 1,
                hostId: hostId,
                prevHostIdentityPublicKeyHex: keyV1Hex.uppercased(),
                newHostIdentityPublicKeyHex: keyV2Hex.uppercased(),
                newHostNoisePublicKeyHex: noiseV2Hex.uppercased(),
                prevEpoch: 1,
                newEpoch: 2,
                issuedAtMs: 1_000,
                previousKeySignature: validProof.previousKeySignature,
                newKeySignature: validProof.newKeySignature
            )
        )
        let decodedProof = try JSONDecoder().decode(HostKeyRotationProof.self, from: encodedProof)
        XCTAssertEqual(decodedProof.prevHostIdentityPublicKeyHex, keyV1Hex)
        XCTAssertEqual(decodedProof.newHostIdentityPublicKeyHex, keyV2Hex)
        XCTAssertEqual(decodedProof.newHostNoisePublicKeyHex, noiseV2Hex)

        XCTAssertNoThrow(
            try store.verifyHostConnection(
                hostId: hostId,
                presentedIdentityPublicKeyHex: keyV2Hex,
                presentedNoisePublicKeyHex: noiseV2Hex,
                presentedEpoch: 2
            )
        )
        XCTAssertThrowsError(
            try store.verifyHostConnection(
                hostId: hostId,
                presentedIdentityPublicKeyHex: attackerHex,
                presentedNoisePublicKeyHex: noiseV2Hex,
                presentedEpoch: 2
            )
        ) { error in
            XCTAssertEqual(error as? HostKeyPinMismatch, HostKeyPinMismatch(hostId: hostId, pinnedEpoch: 2))
        }
    }

    func testAdapterWideRevocationEnforcesCursorRouteObserverAndAbortBlocks() throws {
        let provider = MockPathProvider()
        let counter = CounterBox()
        let adapter = RemoteContinuityAdapter(
            hostId: "host-1",
            deviceId: "dev-1",
            hostKeyEpoch: 3,
            deviceEpoch: 5,
            permissionEpoch: 1,
            initialScope: .standard,
            isEncryptedRemoteEnabled: true,
            pathProvider: provider,
            initialRoute: .relay,
            initialGeneration: 1,
            sessionEstablishedAtMs: 10_000,
            ticketIdGenerator: { "ticket-\(counter.next())" }
        )

        adapter.startPathObserver { _ in }
        XCTAssertTrue(adapter.pathObserver.isMonitoring)

        adapter.stateMachine.markUserJobRunning(runId: "run-42")
        try adapter.activateInitialSession(
            sessionId: "sess-9",
            candidateAuthenticated: true,
            verifiedHostKeyMatchesPin: true
        )
        RemoteChannelKind.allCases.forEach { adapter.stateMachine.openChannel($0) }

        XCTAssertTrue(
            adapter.commitCursorAfterViewApply(
                wsFromSeq: 10,
                agUiLastEventId: "r:1,g:20",
                computerLastEventId: "g:30",
                eventPermissionEpoch: 1,
                viewApplied: true
            )
        )
        XCTAssertNoThrow(try adapter.validateWrite(generation: 1))

        let lost = adapter.handleDisconnect(.transportLost, nowMs: 10_000)
        XCTAssertTrue(lost.preservesDeviceTrust)
        XCTAssertFalse(lost.shouldInvokeAfAbort)
        XCTAssertTrue(lost.shouldScheduleBoundedResume)
        XCTAssertEqual(adapter.stateMachine.logicalSession, .suspendedForResume)

        XCTAssertThrowsError(try adapter.validateWrite(generation: 1)) { error in
            XCTAssertEqual(error as? RouteWriteError, .zeroRttNotAllowed)
        }

        let revoked = adapter.handleDisconnect(.deviceRevoked, nowMs: 15_000)
        XCTAssertFalse(revoked.preservesDeviceTrust)
        XCTAssertFalse(revoked.shouldInvokeAfAbort)
        XCTAssertTrue(revoked.shouldInvalidateResumeTicket)
        XCTAssertTrue(revoked.shouldCloseActiveChannels)
        XCTAssertTrue(revoked.shouldRequestBookmarkAndSessionWipe)
        XCTAssertEqual(revoked.deviceEpoch, 6)
        XCTAssertEqual(adapter.resumeTicketStore.activeTicketCount, 0)
        XCTAssertFalse(adapter.pathObserver.isMonitoring)
        XCTAssertEqual(provider.stopCount, 1)
        XCTAssertTrue(adapter.routeController.isRevoked)
        XCTAssertEqual(
            adapter.cursorStore.snapshot,
            RemoteEventCursors(
                wsFromSeq: nil,
                agUiLastEventId: nil,
                computerLastEventId: nil,
                requiresPermissionRecheck: true
            )
        )

        let abortAfterRevoke = adapter.handleDisconnect(.userAbort, nowMs: 16_000)
        XCTAssertFalse(abortAfterRevoke.preservesDeviceTrust)
        XCTAssertFalse(abortAfterRevoke.shouldInvokeAfAbort)
        XCTAssertFalse(abortAfterRevoke.userAbortRequested)
        XCTAssertFalse(adapter.stateMachine.userAbortRequested)

        XCTAssertThrowsError(try adapter.validateWrite(generation: 1)) { error in
            XCTAssertEqual(error as? RouteWriteError, .deviceRevoked)
        }
        XCTAssertEqual(
            adapter.evaluateLanCandidate(
                LanCandidateEvaluation(
                    ssid: "Office",
                    verifiedHostKeyMatchesPin: true,
                    candidateAuthenticated: true,
                    observedAtMs: 20_000
                )
            ),
            .holdingCurrentRoute(reason: .deviceRevoked)
        )
        XCTAssertEqual(
            adapter.cutover(
                to: .cellular,
                candidateAuthenticated: true,
                verifiedHostKeyMatchesPin: true,
                nowMs: 20_000
            ),
            .holdingCurrentRoute(reason: .deviceRevoked)
        )
        XCTAssertFalse(
            adapter.commitCursorAfterViewApply(
                wsFromSeq: 99,
                eventPermissionEpoch: 1,
                viewApplied: true
            )
        )
        adapter.startPathObserver { _ in }
        XCTAssertFalse(adapter.pathObserver.isMonitoring)
        XCTAssertFalse(
            adapter.canAutoRetry(request: RemoteRequestDescriptor(kind: .idempotentRead))
        )
    }

    func testLanDwellCutoverParityResetAfterTransportLostFutureGenerationAndClockRollback() {
        let adapter = RemoteContinuityAdapter(
            hostId: "host-1",
            deviceId: "dev-1",
            isEncryptedRemoteEnabled: true,
            initialRoute: .relay,
            initialGeneration: 1,
            sessionEstablishedAtMs: 100_000
        )
        adapter.stateMachine.markLogicalSessionActive(sessionId: "sess-1")

        XCTAssertEqual(
            adapter.evaluateLanCandidate(
                LanCandidateEvaluation(
                    ssid: "Home-WiFi",
                    verifiedHostKeyMatchesPin: true,
                    candidateAuthenticated: false,
                    observedAtMs: 100_500
                )
            ),
            .holdingCurrentRoute(reason: .candidateNotAuthenticated)
        )

        XCTAssertEqual(
            adapter.evaluateLanCandidate(
                LanCandidateEvaluation(
                    ssid: "Home-WiFi",
                    verifiedHostKeyMatchesPin: false,
                    candidateAuthenticated: true,
                    observedAtMs: 100_500
                )
            ),
            .holdingCurrentRoute(reason: .hostKeyUnverified)
        )

        XCTAssertEqual(
            adapter.cutover(
                to: .lanDirect,
                candidateAuthenticated: true,
                verifiedHostKeyMatchesPin: true,
                nowMs: 101_000,
                ssid: "Home-WiFi"
            ),
            .holdingCurrentRoute(reason: .insufficientLanDwell(elapsedMs: 0, requiredMs: 2_000))
        )

        XCTAssertEqual(
            adapter.evaluateLanCandidate(
                LanCandidateEvaluation(
                    ssid: "Home-WiFi",
                    verifiedHostKeyMatchesPin: true,
                    candidateAuthenticated: true,
                    observedAtMs: 102_500
                )
            ),
            .holdingCurrentRoute(reason: .insufficientLanDwell(elapsedMs: 1_500, requiredMs: 2_000))
        )

        _ = adapter.handleDisconnect(.transportLost, nowMs: 103_000)

        XCTAssertEqual(
            adapter.evaluateLanCandidate(
                LanCandidateEvaluation(
                    ssid: "Home-WiFi",
                    verifiedHostKeyMatchesPin: true,
                    candidateAuthenticated: true,
                    observedAtMs: 200_000
                )
            ),
            .holdingCurrentRoute(reason: .insufficientLanDwell(elapsedMs: 0, requiredMs: 2_000))
        )
        XCTAssertEqual(
            adapter.cutover(
                to: .lanDirect,
                candidateAuthenticated: true,
                verifiedHostKeyMatchesPin: true,
                nowMs: 202_000,
                ssid: "Home-WiFi"
            ),
            .promotedToLan(generation: 2, dwellMs: 2_000)
        )
        XCTAssertEqual(adapter.routeController.activeRoute, .lanDirect)
        XCTAssertEqual(adapter.routeController.activeGeneration, 2)

        XCTAssertThrowsError(try adapter.routeController.validateWrite(generation: 1)) { error in
            XCTAssertEqual(error as? RouteWriteError, .staleConnectionGeneration(provided: 1, active: 2))
        }
        XCTAssertThrowsError(try adapter.routeController.validateWrite(generation: 3)) { error in
            XCTAssertEqual(error as? RouteWriteError, .futureConnectionGeneration(provided: 3, active: 2))
        }
        XCTAssertNoThrow(try adapter.routeController.validateWrite(generation: 2))

        XCTAssertEqual(
            adapter.cutover(
                to: .cellular,
                candidateAuthenticated: true,
                verifiedHostKeyMatchesPin: true,
                nowMs: 203_000
            ),
            .cutoverToCellular(generation: 3)
        )
        XCTAssertEqual(
            adapter.cutover(
                to: .relay,
                candidateAuthenticated: true,
                verifiedHostKeyMatchesPin: true,
                nowMs: 204_000
            ),
            .cutoverToRelay(generation: 4)
        )

        adapter.routeController.recordTraffic(inboundBytes: 1_073_741_824)
        XCTAssertEqual(adapter.routeController.rekeyStatus(nowMs: 205_000).reasons, [.inboundBytesExceeded])

        let rollbackStatus = adapter.routeController.rekeyStatus(nowMs: 199_999)
        XCTAssertTrue(rollbackStatus.isRekeyRequired)
        XCTAssertTrue(rollbackStatus.reasons.contains(.clockRollbackDetected))
    }

    func testResumeTicketPermissionEpochHandshakeSupersedeAndBoundedHistory() throws {
        let store = ResumeTicketStore(maxConsumedHistory: 2)
        XCTAssertFalse(store.isZeroRttBusinessWriteAllowed)

        XCTAssertThrowsError(
            try store.issue(
                ticketId: "   ",
                hostId: "host-1",
                deviceId: "dev-1",
                hostKeyEpoch: 1,
                deviceEpoch: 1,
                permissionEpoch: 1,
                issuedAtMs: 1_000
            )
        ) { error in
            XCTAssertEqual(error as? ResumeTicketError, .invalidTicketId)
        }

        _ = try store.issue(
            ticketId: "t-1",
            hostId: "host-1",
            deviceId: "dev-1",
            hostKeyEpoch: 2,
            deviceEpoch: 4,
            permissionEpoch: 3,
            issuedAtMs: 1_000,
            ttlMs: 60_000
        )

        XCTAssertThrowsError(
            try store.issue(
                ticketId: "t-1",
                hostId: "host-1",
                deviceId: "dev-1",
                hostKeyEpoch: 2,
                deviceEpoch: 4,
                permissionEpoch: 3,
                issuedAtMs: 1_100,
                ttlMs: 60_000
            )
        ) { error in
            XCTAssertEqual(error as? ResumeTicketError, .duplicateActiveTicket)
        }

        _ = try store.issue(
            ticketId: "t-2",
            hostId: "host-1",
            deviceId: "dev-1",
            hostKeyEpoch: 2,
            deviceEpoch: 4,
            permissionEpoch: 3,
            issuedAtMs: 2_000,
            ttlMs: 60_000
        )
        XCTAssertEqual(store.activeTicketCount, 1)

        XCTAssertThrowsError(
            try store.consume(
                ticketId: "t-1",
                hostId: "host-1",
                deviceId: "dev-1",
                hostKeyEpoch: 2,
                deviceEpoch: 4,
                permissionEpoch: 3,
                newNoiseHandshakeCompleted: true,
                nowMs: 2_500
            )
        ) { error in
            XCTAssertEqual(error as? ResumeTicketError, .ticketRevoked)
        }

        XCTAssertThrowsError(
            try store.consume(
                ticketId: "t-2",
                hostId: "host-1",
                deviceId: "dev-1",
                hostKeyEpoch: 2,
                deviceEpoch: 4,
                permissionEpoch: 3,
                newNoiseHandshakeCompleted: false,
                nowMs: 2_600
            )
        ) { error in
            XCTAssertEqual(error as? ResumeTicketError, .handshakeRequired)
        }

        XCTAssertThrowsError(
            try store.consume(
                ticketId: "t-2",
                hostId: "host-1",
                deviceId: "dev-1",
                hostKeyEpoch: 2,
                deviceEpoch: 4,
                permissionEpoch: 99,
                newNoiseHandshakeCompleted: true,
                nowMs: 2_700
            )
        ) { error in
            XCTAssertEqual(error as? ResumeTicketError, .bindingMismatch)
        }

        XCTAssertThrowsError(
            try store.consume(
                ticketId: "t-2",
                hostId: "host-1",
                deviceId: "dev-1",
                hostKeyEpoch: 2,
                deviceEpoch: 4,
                permissionEpoch: 3,
                newNoiseHandshakeCompleted: true,
                nowMs: 2_699
            )
        ) { error in
            XCTAssertEqual(error as? ResumeTicketError, .clockRollbackDetected)
        }

        let consumed = try store.consume(
            ticketId: "t-2",
            hostId: "host-1",
            deviceId: "dev-1",
            hostKeyEpoch: 2,
            deviceEpoch: 4,
            permissionEpoch: 3,
            newNoiseHandshakeCompleted: true,
            nowMs: 3_000
        )
        XCTAssertEqual(consumed.ticketId, "t-2")
        XCTAssertEqual(store.consumedHistoryCount, 1)

        XCTAssertThrowsError(
            try store.consume(
                ticketId: "t-2",
                hostId: "host-1",
                deviceId: "dev-1",
                hostKeyEpoch: 2,
                deviceEpoch: 4,
                permissionEpoch: 3,
                newNoiseHandshakeCompleted: true,
                nowMs: 3_001
            )
        ) { error in
            XCTAssertEqual(error as? ResumeTicketError, .alreadyConsumed)
        }

        for idx in 4...6 {
            let now = Int64(idx * 1_000)
            _ = try store.issue(
                ticketId: "t-\(idx)",
                hostId: "host-1",
                deviceId: "dev-1",
                hostKeyEpoch: 2,
                deviceEpoch: 4,
                permissionEpoch: 3,
                issuedAtMs: now,
                ttlMs: 60_000
            )
            _ = try store.consume(
                ticketId: "t-\(idx)",
                hostId: "host-1",
                deviceId: "dev-1",
                hostKeyEpoch: 2,
                deviceEpoch: 4,
                permissionEpoch: 3,
                newNoiseHandshakeCompleted: true,
                nowMs: now + 100
            )
        }
        XCTAssertLessThanOrEqual(store.consumedHistoryCount, 2)

        _ = try store.issue(
            ticketId: "t-exp",
            hostId: "host-1",
            deviceId: "dev-1",
            hostKeyEpoch: 2,
            deviceEpoch: 4,
            permissionEpoch: 3,
            issuedAtMs: 10_000,
            ttlMs: 60_000
        )
        XCTAssertThrowsError(
            try store.consume(
                ticketId: "t-exp",
                hostId: "host-1",
                deviceId: "dev-1",
                hostKeyEpoch: 2,
                deviceEpoch: 4,
                permissionEpoch: 3,
                newNoiseHandshakeCompleted: true,
                nowMs: 70_000
            )
        ) { error in
            XCTAssertEqual(error as? ResumeTicketError, .expired)
        }
    }

    func testCursorStrictAsciiParserEpochGateProjectChangeAndRetryPolicy() {
        let cursors = RemoteCursorStore(
            initialScope: .readonly,
            initialPermissionEpoch: 1,
            initialAllowedProjectIds: ["proj-a"]
        )

        for badAgUi in [
            "r:run1,g:20",
            "r:1,g:20\n",
            "r:1,g:20\0",
            "r:+1,g:20",
            "r:1,g:+20",
            "r:1,g:20,g:30",
            "r:9223372036854775808,g:20"
        ] {
            XCTAssertFalse(
                cursors.commitCursorAfterViewApply(
                    agUiLastEventId: badAgUi,
                    eventPermissionEpoch: 1,
                    viewApplied: true
                ),
                "expected rejection for \(badAgUi.debugDescription)"
            )
        }

        for badComputer in ["g:+1", "g:1\n", "g:1\0", "g:abc", "g:9223372036854775808"] {
            XCTAssertFalse(
                cursors.commitCursorAfterViewApply(
                    computerLastEventId: badComputer,
                    eventPermissionEpoch: 1,
                    viewApplied: true
                ),
                "expected rejection for \(badComputer.debugDescription)"
            )
        }

        XCTAssertTrue(
            cursors.commitCursorAfterViewApply(
                wsFromSeq: 10,
                agUiLastEventId: "r:2,g:20",
                computerLastEventId: "g:30",
                eventPermissionEpoch: 1,
                viewApplied: true
            )
        )
        XCTAssertTrue(
            cursors.commitCursorAfterViewApply(
                wsFromSeq: 5,
                agUiLastEventId: "r:1,g:25",
                computerLastEventId: "g:29",
                eventPermissionEpoch: 1,
                viewApplied: true
            )
        )
        XCTAssertEqual(
            cursors.snapshot,
            RemoteEventCursors(
                wsFromSeq: 10,
                agUiLastEventId: "r:2,g:20",
                computerLastEventId: "g:30",
                requiresPermissionRecheck: false
            )
        )

        cursors.handlePermissionChanged(
            scope: .readonly,
            permissionEpoch: 2,
            allowedProjectIds: ["proj-a", "proj-b"]
        )
        XCTAssertEqual(
            cursors.snapshot,
            RemoteEventCursors(
                wsFromSeq: nil,
                agUiLastEventId: nil,
                computerLastEventId: nil,
                requiresPermissionRecheck: true
            )
        )
        XCTAssertFalse(
            cursors.commitCursorAfterViewApply(
                wsFromSeq: 99,
                eventPermissionEpoch: 2,
                viewApplied: true
            )
        )

        XCTAssertTrue(cursors.confirmPermissionRecheck(forEpoch: 2))
        XCTAssertFalse(
            cursors.commitCursorAfterViewApply(
                wsFromSeq: 99,
                eventPermissionEpoch: 1,
                viewApplied: true
            )
        )
        XCTAssertTrue(
            cursors.commitCursorAfterViewApply(
                wsFromSeq: 12,
                eventPermissionEpoch: 2,
                viewApplied: true
            )
        )
        XCTAssertEqual(cursors.snapshot.wsFromSeq, 12)

        let nonIdempotentMutations: [RemoteRequestKind] = [
            .abort,
            .approve,
            .gitCommit,
            .gitPush,
            .agentRun,
            .deviceEnroll,
            .deviceRevoke,
            .settingsWrite
        ]
        for kind in nonIdempotentMutations {
            XCTAssertFalse(
                RemoteRetryPolicy.canAutoRetry(
                    request: RemoteRequestDescriptor(kind: kind, clientMessageId: "msg-should-never-retry")
                )
            )
        }
        XCTAssertTrue(RemoteRetryPolicy.canAutoRetry(request: RemoteRequestDescriptor(kind: .idempotentRead)))
        XCTAssertTrue(
            RemoteRetryPolicy.canAutoRetry(
                request: RemoteRequestDescriptor(kind: .messageSend, clientMessageId: "msg-123")
            )
        )
    }

    func testResumeWithTicketRevokesOnHostKeyRotationAndChecksCurrentStateMachineEpochs() throws {
        let counter = CounterBox()
        let keyV1 = P256.Signing.PrivateKey()
        let keyV2 = P256.Signing.PrivateKey()
        let noiseV1 = Self.sampleNoiseKey(fill: 0x31)
        let noiseV2 = Self.sampleNoiseKey(fill: 0x32)
        let adapter = RemoteContinuityAdapter(
            hostId: "host-1",
            deviceId: "dev-1",
            hostKeyEpoch: 3,
            deviceEpoch: 5,
            permissionEpoch: 1,
            isEncryptedRemoteEnabled: true,
            ticketIdGenerator: { "ticket-\(counter.next())" }
        )
        try adapter.pinStore.pinInitialHostKey(
            hostId: "host-1",
            hostIdentityPublicKeyHex: Self.hex(keyV1.publicKey.x963Representation),
            hostNoisePublicKeyHex: Self.hex(noiseV1),
            hostKeyEpoch: 3
        )
        adapter.stateMachine.markLogicalSessionActive(sessionId: "sess-1")

        let lost = adapter.handleDisconnect(.transportLost, nowMs: 10_000)
        let firstTicket = try XCTUnwrap(lost.resumeTicket)
        XCTAssertEqual(adapter.resumeTicketStore.activeTicketCount, 1)

        let rotationProof = try Self.makeRotationProof(
            hostId: "host-1",
            prevKey: keyV1,
            newKey: keyV2,
            newNoiseKey: noiseV2,
            prevEpoch: 3,
            newEpoch: 4
        )
        try adapter.rotateHostKey(rotationProof)
        XCTAssertEqual(adapter.resumeTicketStore.activeTicketCount, 0)

        let staleHostKeyTicket = try adapter.resumeTicketStore.issue(
            ticketId: "t-stale-host",
            hostId: firstTicket.hostId,
            deviceId: firstTicket.deviceId,
            hostKeyEpoch: 3,
            deviceEpoch: 5,
            permissionEpoch: 1,
            issuedAtMs: 11_000
        )
        XCTAssertThrowsError(
            try adapter.resumeWithTicket(
                ticketId: staleHostKeyTicket.ticketId,
                hostId: staleHostKeyTicket.hostId,
                deviceId: staleHostKeyTicket.deviceId,
                hostKeyEpoch: staleHostKeyTicket.hostKeyEpoch,
                deviceEpoch: staleHostKeyTicket.deviceEpoch,
                permissionEpoch: staleHostKeyTicket.permissionEpoch,
                newNoiseHandshakeCompleted: true,
                connectionGeneration: 2,
                route: .relay,
                nowMs: 11_500,
                sessionId: "sess-stale-host"
            )
        ) { error in
            XCTAssertEqual(error as? ResumeTicketError, .bindingMismatch)
        }
        XCTAssertEqual(adapter.stateMachine.logicalSession, .suspendedForResume)

        let currentBeforePerm = try adapter.resumeTicketStore.issue(
            ticketId: "t-stale-perm",
            hostId: "host-1",
            deviceId: "dev-1",
            hostKeyEpoch: 4,
            deviceEpoch: 5,
            permissionEpoch: 1,
            issuedAtMs: 12_000
        )
        adapter.handlePermissionChanged(scope: .standard, permissionEpoch: 2, allowedProjectIds: [])
        XCTAssertThrowsError(
            try adapter.resumeWithTicket(
                ticketId: currentBeforePerm.ticketId,
                hostId: currentBeforePerm.hostId,
                deviceId: currentBeforePerm.deviceId,
                hostKeyEpoch: currentBeforePerm.hostKeyEpoch,
                deviceEpoch: currentBeforePerm.deviceEpoch,
                permissionEpoch: currentBeforePerm.permissionEpoch,
                newNoiseHandshakeCompleted: true,
                connectionGeneration: 2,
                route: .relay,
                nowMs: 12_500,
                sessionId: "sess-stale-perm"
            )
        ) { error in
            XCTAssertEqual(error as? ResumeTicketError, .bindingMismatch)
        }
        XCTAssertEqual(adapter.stateMachine.logicalSession, .suspendedForResume)

        for (wrongHost, wrongDevice, wrongDeviceEpoch) in [
            ("host-other", "dev-1", UInt64(5)),
            ("host-1", "dev-other", UInt64(5)),
            ("host-1", "dev-1", UInt64(99))
        ] {
            let mismatchTicket = try adapter.resumeTicketStore.issue(
                ticketId: "t-mismatch-\(counter.next())",
                hostId: wrongHost,
                deviceId: wrongDevice,
                hostKeyEpoch: 4,
                deviceEpoch: wrongDeviceEpoch,
                permissionEpoch: 2,
                issuedAtMs: 13_000 + Int64(counter.next())
            )
            XCTAssertThrowsError(
                try adapter.resumeWithTicket(
                    ticketId: mismatchTicket.ticketId,
                    hostId: wrongHost,
                    deviceId: wrongDevice,
                    hostKeyEpoch: 4,
                    deviceEpoch: wrongDeviceEpoch,
                    permissionEpoch: 2,
                    newNoiseHandshakeCompleted: true,
                    connectionGeneration: 2,
                    route: .relay,
                    nowMs: 14_000 + Int64(counter.next()),
                    sessionId: "sess-mismatch"
                )
            ) { error in
                XCTAssertEqual(error as? ResumeTicketError, .bindingMismatch)
            }
        }
        XCTAssertEqual(adapter.stateMachine.logicalSession, .suspendedForResume)

        let validTicket = try adapter.issueResumeTicket(ticketId: "t-valid", issuedAtMs: 15_000)
        let consumed = try adapter.resumeWithTicket(
            ticketId: validTicket.ticketId,
            hostId: validTicket.hostId,
            deviceId: validTicket.deviceId,
            hostKeyEpoch: validTicket.hostKeyEpoch,
            deviceEpoch: validTicket.deviceEpoch,
            permissionEpoch: validTicket.permissionEpoch,
            newNoiseHandshakeCompleted: true,
            connectionGeneration: 2,
            route: .relay,
            nowMs: 15_500,
            sessionId: "sess-resumed",
            candidateAuthenticated: true,
            verifiedHostKeyMatchesPin: true
        )
        XCTAssertEqual(consumed.ticketId, "t-valid")
        XCTAssertEqual(adapter.stateMachine.logicalSession, .active(sessionId: "sess-resumed"))
        XCTAssertThrowsError(try adapter.validateWrite(generation: 1)) { error in
            XCTAssertEqual(error as? RouteWriteError, .staleConnectionGeneration(provided: 1, active: 2))
        }
        XCTAssertNoThrow(try adapter.validateWrite(generation: 2))
    }

    func testLanPromotionPreservesRekeyWindowWhenFalseAndResetsDwellOnNilToSsid() {
        let controller = RemoteRouteController(
            initialRoute: .relay,
            initialGeneration: 1,
            sessionEstablishedAtMs: 0
        )
        controller.recordTraffic(inboundBytes: RemoteRouteController.rekeyMaxDirectionalBytes)

        let agedStart = RemoteRouteController.rekeyMaxSessionAgeMs + 5_000
        XCTAssertEqual(
            controller.evaluateLanCandidate(
                LanCandidateEvaluation(
                    ssid: nil,
                    verifiedHostKeyMatchesPin: true,
                    candidateAuthenticated: true,
                    observedAtMs: agedStart
                )
            ),
            .holdingCurrentRoute(reason: .insufficientLanDwell(elapsedMs: 0, requiredMs: 2_000))
        )
        XCTAssertEqual(
            controller.evaluateLanCandidate(
                LanCandidateEvaluation(
                    ssid: "Office-WiFi",
                    verifiedHostKeyMatchesPin: true,
                    candidateAuthenticated: true,
                    observedAtMs: agedStart + 2_000
                )
            ),
            .holdingCurrentRoute(reason: .insufficientLanDwell(elapsedMs: 0, requiredMs: 2_000))
        )
        XCTAssertEqual(
            controller.cutover(
                to: .lanDirect,
                candidateAuthenticated: true,
                verifiedHostKeyMatchesPin: true,
                nowMs: agedStart + 4_000,
                ssid: "Office-WiFi",
                resetsRekeyWindow: false
            ),
            .promotedToLan(generation: 2, dwellMs: 2_000)
        )

        let preservedStatus = controller.rekeyStatus(nowMs: agedStart + 4_000)
        XCTAssertTrue(preservedStatus.isRekeyRequired)
        XCTAssertEqual(preservedStatus.reasons, [.sessionAgeExceeded, .inboundBytesExceeded])

        let resetController = RemoteRouteController(
            initialRoute: .relay,
            initialGeneration: 1,
            sessionEstablishedAtMs: 0
        )
        resetController.recordTraffic(outboundBytes: RemoteRouteController.rekeyMaxDirectionalBytes)
        XCTAssertEqual(
            resetController.cutover(
                to: .lanDirect,
                candidateAuthenticated: true,
                verifiedHostKeyMatchesPin: true,
                nowMs: agedStart,
                ssid: "Home-WiFi",
                resetsRekeyWindow: true
            ),
            .holdingCurrentRoute(reason: .insufficientLanDwell(elapsedMs: 0, requiredMs: 2_000))
        )
        XCTAssertEqual(
            resetController.cutover(
                to: .lanDirect,
                candidateAuthenticated: true,
                verifiedHostKeyMatchesPin: true,
                nowMs: agedStart + 2_000,
                ssid: "Home-WiFi",
                resetsRekeyWindow: true
            ),
            .promotedToLan(generation: 2, dwellMs: 2_000)
        )
        let resetStatus = resetController.rekeyStatus(nowMs: agedStart + 2_000)
        XCTAssertFalse(resetStatus.isRekeyRequired)
        XCTAssertTrue(resetStatus.reasons.isEmpty)
    }

    func testStartPathObserverAndDeviceRevokedDoNotLeaveObserverMonitoring() {
        let queue = DispatchQueue(label: "test.remote-continuity.revoke-race", attributes: .concurrent)
        for iteration in 0..<200 {
            let provider = MockPathProvider()
            let adapter = RemoteContinuityAdapter(
                hostId: "host-1",
                deviceId: "dev-\(iteration)",
                isEncryptedRemoteEnabled: true,
                pathProvider: provider
            )
            let group = DispatchGroup()
            let startGate = DispatchSemaphore(value: 0)

            group.enter()
            queue.async {
                startGate.wait()
                adapter.startPathObserver { _ in }
                group.leave()
            }

            group.enter()
            queue.async {
                startGate.wait()
                _ = adapter.handleDisconnect(.deviceRevoked, nowMs: Int64(1_000 + iteration))
                group.leave()
            }

            startGate.signal()
            startGate.signal()
            group.wait()

            XCTAssertFalse(adapter.stateMachine.isTrusted, "iteration \(iteration)")
            XCTAssertFalse(adapter.pathObserver.isMonitoring, "iteration \(iteration)")
            XCTAssertEqual(provider.startCount, provider.stopCount, "iteration \(iteration)")
        }
    }

    func testResumeTicketConsumeAdvancesHighWaterBeforeHandshakeCheck() throws {
        let store = ResumeTicketStore()
        _ = try store.issue(
            ticketId: "t-highwater",
            hostId: "host-1",
            deviceId: "dev-1",
            hostKeyEpoch: 1,
            deviceEpoch: 1,
            permissionEpoch: 1,
            issuedAtMs: 10_000,
            ttlMs: 60_000
        )

        XCTAssertThrowsError(
            try store.consume(
                ticketId: "t-highwater",
                hostId: "host-1",
                deviceId: "dev-1",
                hostKeyEpoch: 1,
                deviceEpoch: 1,
                permissionEpoch: 1,
                newNoiseHandshakeCompleted: false,
                nowMs: 70_000
            )
        ) { error in
            XCTAssertEqual(error as? ResumeTicketError, .handshakeRequired)
        }

        XCTAssertThrowsError(
            try store.consume(
                ticketId: "t-highwater",
                hostId: "host-1",
                deviceId: "dev-1",
                hostKeyEpoch: 1,
                deviceEpoch: 1,
                permissionEpoch: 1,
                newNoiseHandshakeCompleted: true,
                nowMs: 69_000
            )
        ) { error in
            XCTAssertEqual(error as? ResumeTicketError, .clockRollbackDetected)
        }

        XCTAssertEqual(store.activeTicketCount, 0)
        XCTAssertThrowsError(
            try store.consume(
                ticketId: "t-highwater",
                hostId: "host-1",
                deviceId: "dev-1",
                hostKeyEpoch: 1,
                deviceEpoch: 1,
                permissionEpoch: 1,
                newNoiseHandshakeCompleted: true,
                nowMs: 70_000
            )
        ) { error in
            XCTAssertEqual(error as? ResumeTicketError, .ticketRevoked)
        }
    }

    func testCursorStoreDoesNotDowngradePermissionStateOnStaleEpoch() {
        let cursors = RemoteCursorStore(
            initialScope: .standard,
            initialPermissionEpoch: 3,
            initialAllowedProjectIds: ["proj-a"]
        )
        XCTAssertTrue(
            cursors.commitCursorAfterViewApply(
                wsFromSeq: 10,
                eventPermissionEpoch: 3,
                viewApplied: true
            )
        )

        cursors.handlePermissionChanged(
            scope: .readonly,
            permissionEpoch: 2,
            allowedProjectIds: ["proj-stale"]
        )
        XCTAssertEqual(cursors.permissionEpoch, 3)
        XCTAssertEqual(cursors.scope, .standard)
        XCTAssertEqual(cursors.allowedProjectIds, ["proj-a"])
        XCTAssertEqual(
            cursors.snapshot,
            RemoteEventCursors(
                wsFromSeq: nil,
                agUiLastEventId: nil,
                computerLastEventId: nil,
                requiresPermissionRecheck: true
            )
        )

        XCTAssertTrue(cursors.confirmPermissionRecheck(forEpoch: 3))
        XCTAssertFalse(
            cursors.commitCursorAfterViewApply(
                wsFromSeq: 11,
                eventPermissionEpoch: 2,
                viewApplied: true
            )
        )
        XCTAssertTrue(
            cursors.commitCursorAfterViewApply(
                wsFromSeq: 12,
                eventPermissionEpoch: 3,
                viewApplied: true
            )
        )
        XCTAssertEqual(cursors.snapshot.wsFromSeq, 12)
        XCTAssertEqual(cursors.scope, .standard)
        XCTAssertEqual(cursors.allowedProjectIds, ["proj-a"])
    }

    func testStartPathObserverSynchronousCallbackDisconnectDoesNotDeadlock() {
        final class SyncCallbackPathProvider: RemoteNetworkPathProviding, @unchecked Sendable {
            private let snapshot: RemoteNetworkPathSnapshot
            private let lock = NSLock()
            private(set) var startCount = 0
            private(set) var stopCount = 0

            init(snapshot: RemoteNetworkPathSnapshot) {
                self.snapshot = snapshot
            }

            func start(onUpdate: @escaping @Sendable (RemoteNetworkPathSnapshot) -> Void) {
                lock.lock()
                startCount += 1
                lock.unlock()
                onUpdate(snapshot)
            }

            func stop() {
                lock.lock()
                stopCount += 1
                lock.unlock()
            }
        }

        let snapshot = RemoteNetworkPathSnapshot(
            status: .unsatisfied,
            transportKind: .none,
            isExpensive: false,
            isConstrained: false,
            observedAtMs: 5_000
        )
        let provider = SyncCallbackPathProvider(snapshot: snapshot)
        let adapter = RemoteContinuityAdapter(
            hostId: "host-1",
            deviceId: "dev-sync",
            isEncryptedRemoteEnabled: true,
            pathProvider: provider
        )
        let callbackInvoked = expectation(description: "synchronous callback invoked")
        let startFinished = expectation(description: "startPathObserver returned")
        let callbackSnapshots = SnapshotBox()

        DispatchQueue.global(qos: .userInitiated).async { [weak adapter] in
            guard let adapter else {
                XCTFail("adapter deallocated before startPathObserver")
                startFinished.fulfill()
                callbackInvoked.fulfill()
                return
            }
            adapter.startPathObserver { [weak adapter] received in
                callbackSnapshots.append(received)
                guard let adapter else {
                    XCTFail("adapter deallocated during path observer callback")
                    callbackInvoked.fulfill()
                    return
                }
                let outcome = adapter.handleDisconnect(.transportLost, nowMs: 5_100)
                XCTAssertEqual(outcome.reason, .transportLost)
                XCTAssertTrue(outcome.preservesDeviceTrust)
                callbackInvoked.fulfill()
            }
            startFinished.fulfill()
        }

        wait(for: [callbackInvoked, startFinished], timeout: 5.0)
        XCTAssertEqual(callbackSnapshots.values, [snapshot])
        XCTAssertEqual(provider.startCount, 1)
        XCTAssertEqual(provider.stopCount, 0)
        XCTAssertTrue(adapter.stateMachine.isTrusted)
        XCTAssertEqual(adapter.stateMachine.physicalSocket, .lost)
        XCTAssertTrue(adapter.pathObserver.isMonitoring)
        adapter.pathObserver.stop()
        XCTAssertEqual(provider.stopCount, 1)
        XCTAssertFalse(adapter.pathObserver.isMonitoring)
    }

    func testResumeWithTicketSerializesWithPermissionAndHostKeyEpochUpdates() throws {
        final class ResumeResultBox: @unchecked Sendable {
            private let lock = NSLock()
            private var value: Result<ResumeTicket, Error>?

            func set(_ result: Result<ResumeTicket, Error>) {
                lock.lock()
                value = result
                lock.unlock()
            }

            func get() -> Result<ResumeTicket, Error>? {
                lock.lock()
                defer { lock.unlock() }
                return value
            }
        }

        let queue = DispatchQueue(label: "test.remote-continuity.epoch-serialization", attributes: .concurrent)

        for iteration in 0..<100 {
            let adapter = RemoteContinuityAdapter(
                hostId: "host-1",
                deviceId: "dev-perm-\(iteration)",
                hostKeyEpoch: 1,
                deviceEpoch: 1,
                permissionEpoch: 1,
                initialScope: .standard,
                initialAllowedProjectIds: ["proj-a"],
                isEncryptedRemoteEnabled: true
            )
            let lost = adapter.handleDisconnect(.transportLost, nowMs: 1_000)
            let ticket = try XCTUnwrap(lost.resumeTicket)

            let group = DispatchGroup()
            let gate = DispatchSemaphore(value: 0)
            let resultBox = ResumeResultBox()

            group.enter()
            queue.async {
                gate.wait()
                do {
                    let consumed = try adapter.resumeWithTicket(
                        ticketId: ticket.ticketId,
                        hostId: "host-1",
                        deviceId: "dev-perm-\(iteration)",
                        hostKeyEpoch: 1,
                        deviceEpoch: 1,
                        permissionEpoch: 1,
                        newNoiseHandshakeCompleted: true,
                        connectionGeneration: 2,
                        route: .relay,
                        nowMs: 1_500,
                        sessionId: "sess-\(iteration)",
                        candidateAuthenticated: true,
                        verifiedHostKeyMatchesPin: true
                    )
                    resultBox.set(.success(consumed))
                } catch {
                    resultBox.set(.failure(error))
                }
                group.leave()
            }

            group.enter()
            queue.async {
                gate.wait()
                adapter.handlePermissionChanged(
                    scope: .readonly,
                    permissionEpoch: 2,
                    allowedProjectIds: []
                )
                group.leave()
            }

            gate.signal()
            gate.signal()
            group.wait()

            XCTAssertEqual(adapter.stateMachine.permissionEpoch, 2, "iteration \(iteration)")
            XCTAssertEqual(adapter.cursorStore.permissionEpoch, 2, "iteration \(iteration)")
            XCTAssertEqual(adapter.cursorStore.scope, .readonly, "iteration \(iteration)")
            XCTAssertEqual(adapter.cursorStore.allowedProjectIds, [], "iteration \(iteration)")
            XCTAssertEqual(adapter.resumeTicketStore.activeTicketCount, 0, "iteration \(iteration)")
            XCTAssertTrue(adapter.cursorStore.snapshot.requiresPermissionRecheck, "iteration \(iteration)")

            switch try XCTUnwrap(resultBox.get()) {
            case .success(let consumed):
                XCTAssertEqual(consumed.permissionEpoch, 1, "iteration \(iteration)")
                XCTAssertEqual(adapter.stateMachine.logicalSession, .active(sessionId: "sess-\(iteration)"), "iteration \(iteration)")
            case .failure(let error):
                let ticketError = error as? ResumeTicketError
                XCTAssertTrue(
                    ticketError == .bindingMismatch || ticketError == .ticketRevoked,
                    "unexpected error at iteration \(iteration): \(error)"
                )
                XCTAssertEqual(adapter.stateMachine.logicalSession, .suspendedForResume, "iteration \(iteration)")
            }
        }

        let keyV1 = P256.Signing.PrivateKey()
        let keyV2 = P256.Signing.PrivateKey()
        let noiseV1 = Self.sampleNoiseKey(fill: 0x51)
        let noiseV2 = Self.sampleNoiseKey(fill: 0x52)
        let rotationProof = try Self.makeRotationProof(
            hostId: "host-1",
            prevKey: keyV1,
            newKey: keyV2,
            newNoiseKey: noiseV2,
            prevEpoch: 1,
            newEpoch: 2
        )

        for iteration in 0..<100 {
            let adapter = RemoteContinuityAdapter(
                hostId: "host-1",
                deviceId: "dev-hostkey-\(iteration)",
                hostKeyEpoch: 1,
                deviceEpoch: 1,
                permissionEpoch: 1,
                isEncryptedRemoteEnabled: true
            )
            try adapter.pinStore.pinInitialHostKey(
                hostId: "host-1",
                hostIdentityPublicKeyHex: Self.hex(keyV1.publicKey.x963Representation),
                hostNoisePublicKeyHex: Self.hex(noiseV1),
                hostKeyEpoch: 1
            )
            let lost = adapter.handleDisconnect(.transportLost, nowMs: 2_000)
            let ticket = try XCTUnwrap(lost.resumeTicket)

            let group = DispatchGroup()
            let gate = DispatchSemaphore(value: 0)
            let resultBox = ResumeResultBox()

            group.enter()
            queue.async {
                gate.wait()
                do {
                    let consumed = try adapter.resumeWithTicket(
                        ticketId: ticket.ticketId,
                        hostId: "host-1",
                        deviceId: "dev-hostkey-\(iteration)",
                        hostKeyEpoch: 1,
                        deviceEpoch: 1,
                        permissionEpoch: 1,
                        newNoiseHandshakeCompleted: true,
                        connectionGeneration: 2,
                        route: .relay,
                        nowMs: 2_500,
                        sessionId: "sess-hk-\(iteration)",
                        candidateAuthenticated: true,
                        verifiedHostKeyMatchesPin: true
                    )
                    resultBox.set(.success(consumed))
                } catch {
                    resultBox.set(.failure(error))
                }
                group.leave()
            }

            group.enter()
            queue.async {
                gate.wait()
                _ = try? adapter.rotateHostKey(rotationProof)
                group.leave()
            }

            gate.signal()
            gate.signal()
            group.wait()

            XCTAssertEqual(adapter.stateMachine.currentTrustBinding()?.hostKeyEpoch, 2, "iteration \(iteration)")
            XCTAssertEqual(adapter.resumeTicketStore.activeTicketCount, 0, "iteration \(iteration)")
            XCTAssertEqual(adapter.stateMachine.logicalSession, .suspendedForResume, "iteration \(iteration)")
            XCTAssertEqual(adapter.stateMachine.physicalSocket, .lost, "iteration \(iteration)")

            switch try XCTUnwrap(resultBox.get()) {
            case .success(let consumed):
                XCTAssertEqual(consumed.hostKeyEpoch, 1, "iteration \(iteration)")
            case .failure(let error):
                let ticketError = error as? ResumeTicketError
                XCTAssertTrue(
                    ticketError == .bindingMismatch || ticketError == .ticketRevoked,
                    "unexpected error at iteration \(iteration): \(error)"
                )
            }
        }
    }

    func testResumeWithTicketAdvancesGenerationAndFencesPriorWrites() throws {
        let adapter = RemoteContinuityAdapter(
            hostId: "host-1",
            deviceId: "dev-gen",
            hostKeyEpoch: 1,
            deviceEpoch: 1,
            permissionEpoch: 1,
            isEncryptedRemoteEnabled: true,
            initialRoute: .relay,
            initialGeneration: 1,
            sessionEstablishedAtMs: 1_000
        )
        try adapter.activateInitialSession(
            sessionId: "sess-1",
            candidateAuthenticated: true,
            verifiedHostKeyMatchesPin: true
        )
        XCTAssertNoThrow(try adapter.validateWrite(generation: 1))

        let lost = adapter.handleDisconnect(.transportLost, nowMs: 2_000)
        let ticket = try XCTUnwrap(lost.resumeTicket)

        XCTAssertThrowsError(
            try adapter.resumeWithTicket(
                ticketId: ticket.ticketId,
                hostId: "host-1",
                deviceId: "dev-gen",
                hostKeyEpoch: 1,
                deviceEpoch: 1,
                permissionEpoch: 1,
                newNoiseHandshakeCompleted: true,
                connectionGeneration: 1,
                route: .cellular,
                nowMs: 2_500,
                sessionId: "sess-2",
                candidateAuthenticated: true,
                verifiedHostKeyMatchesPin: true
            )
        ) { error in
            XCTAssertEqual(error as? RouteWriteError, .staleConnectionGeneration(provided: 1, active: 1))
        }
        XCTAssertEqual(adapter.resumeTicketStore.activeTicketCount, 1)

        _ = try adapter.resumeWithTicket(
            ticketId: ticket.ticketId,
            hostId: "host-1",
            deviceId: "dev-gen",
            hostKeyEpoch: 1,
            deviceEpoch: 1,
            permissionEpoch: 1,
            newNoiseHandshakeCompleted: true,
            connectionGeneration: 5,
            route: .cellular,
            nowMs: 2_600,
            sessionId: "sess-2",
            candidateAuthenticated: true,
            verifiedHostKeyMatchesPin: true
        )
        XCTAssertEqual(adapter.routeController.activeGeneration, 5)
        XCTAssertEqual(adapter.routeController.activeRoute, .cellular)
        XCTAssertEqual(adapter.stateMachine.physicalSocket, .connected(generation: 5, route: .cellular))
        XCTAssertThrowsError(try adapter.validateWrite(generation: 1)) { error in
            XCTAssertEqual(error as? RouteWriteError, .staleConnectionGeneration(provided: 1, active: 5))
        }
        XCTAssertNoThrow(try adapter.validateWrite(generation: 5))
    }

    func testRotateHostKeyAtomicallyUpdatesEpochRevokesTicketsAndSuspendsSession() throws {
        let keyV1 = P256.Signing.PrivateKey()
        let keyV2 = P256.Signing.PrivateKey()
        let noiseV1 = Self.sampleNoiseKey(fill: 0x61)
        let noiseV2 = Self.sampleNoiseKey(fill: 0x62)
        let adapter = RemoteContinuityAdapter(
            hostId: "host-rot",
            deviceId: "dev-rot",
            hostKeyEpoch: 1,
            deviceEpoch: 1,
            permissionEpoch: 1,
            isEncryptedRemoteEnabled: true,
            initialRoute: .relay,
            initialGeneration: 1,
            sessionEstablishedAtMs: 1_000
        )
        try adapter.pinStore.pinInitialHostKey(
            hostId: "host-rot",
            hostIdentityPublicKeyHex: Self.hex(keyV1.publicKey.x963Representation),
            hostNoisePublicKeyHex: Self.hex(noiseV1),
            hostKeyEpoch: 1
        )
        try adapter.activateInitialSession(
            sessionId: "sess-1",
            candidateAuthenticated: true,
            verifiedHostKeyMatchesPin: true
        )
        adapter.stateMachine.openChannel(.e2ee)
        _ = adapter.evaluateLanCandidate(
            LanCandidateEvaluation(
                ssid: "Office-WiFi",
                verifiedHostKeyMatchesPin: true,
                candidateAuthenticated: true,
                observedAtMs: 1_000
            )
        )
        _ = try adapter.issueResumeTicket(ticketId: "t-pre-rot", issuedAtMs: 1_500)

        let wrongHostProof = try Self.makeRotationProof(
            hostId: "host-other",
            prevKey: keyV1,
            newKey: keyV2,
            newNoiseKey: noiseV2,
            prevEpoch: 1,
            newEpoch: 2
        )
        XCTAssertThrowsError(try adapter.rotateHostKey(wrongHostProof)) { error in
            XCTAssertEqual(error as? HostKeyPinError, .hostIdMismatch(expected: "host-rot", provided: "host-other"))
        }
        XCTAssertEqual(adapter.stateMachine.currentTrustBinding()?.hostKeyEpoch, 1)
        XCTAssertEqual(adapter.resumeTicketStore.activeTicketCount, 1)

        let validProof = try Self.makeRotationProof(
            hostId: "host-rot",
            prevKey: keyV1,
            newKey: keyV2,
            newNoiseKey: noiseV2,
            prevEpoch: 1,
            newEpoch: 2
        )
        try adapter.rotateHostKey(validProof)

        XCTAssertEqual(adapter.stateMachine.currentTrustBinding()?.hostKeyEpoch, 2)
        XCTAssertEqual(adapter.stateMachine.logicalSession, .suspendedForResume)
        XCTAssertEqual(adapter.stateMachine.physicalSocket, .lost)
        XCTAssertTrue(adapter.stateMachine.activeChannels.isEmpty)
        XCTAssertEqual(adapter.resumeTicketStore.activeTicketCount, 0)
        XCTAssertThrowsError(try adapter.validateWrite(generation: 1)) { error in
            XCTAssertEqual(error as? RouteWriteError, .zeroRttNotAllowed)
        }
        XCTAssertEqual(
            adapter.evaluateLanCandidate(
                LanCandidateEvaluation(
                    ssid: "Office-WiFi",
                    verifiedHostKeyMatchesPin: true,
                    candidateAuthenticated: true,
                    observedAtMs: 3_500
                )
            ),
            .holdingCurrentRoute(reason: .insufficientLanDwell(elapsedMs: 0, requiredMs: 2_000))
        )
    }

    func testStartPathObserverSynchronousCallbackDeviceRevokedDoesNotDeadlock() {
        final class SyncRevokePathProvider: RemoteNetworkPathProviding, @unchecked Sendable {
            private let snapshot: RemoteNetworkPathSnapshot
            private let lock = NSLock()
            private(set) var startCount = 0
            private(set) var stopCount = 0

            init(snapshot: RemoteNetworkPathSnapshot) {
                self.snapshot = snapshot
            }

            func start(onUpdate: @escaping @Sendable (RemoteNetworkPathSnapshot) -> Void) {
                lock.lock()
                startCount += 1
                lock.unlock()
                onUpdate(snapshot)
            }

            func stop() {
                lock.lock()
                stopCount += 1
                lock.unlock()
            }
        }

        let snapshot = RemoteNetworkPathSnapshot(
            status: .unsatisfied,
            transportKind: .none,
            isExpensive: false,
            isConstrained: false,
            observedAtMs: 7_000
        )
        let provider = SyncRevokePathProvider(snapshot: snapshot)
        let adapter = RemoteContinuityAdapter(
            hostId: "host-1",
            deviceId: "dev-sync-revoke",
            isEncryptedRemoteEnabled: true,
            pathProvider: provider
        )
        let done = expectation(description: "sync revoke completed without deadlock")

        DispatchQueue.global(qos: .userInitiated).async {
            adapter.startPathObserver { _ in
                let outcome = adapter.handleDisconnect(.deviceRevoked, nowMs: 7_100)
                XCTAssertEqual(outcome.reason, .deviceRevoked)
                XCTAssertFalse(outcome.preservesDeviceTrust)
            }
            done.fulfill()
        }

        wait(for: [done], timeout: 5.0)
        XCTAssertFalse(adapter.stateMachine.isTrusted)
        XCTAssertFalse(adapter.pathObserver.isMonitoring)
        XCTAssertEqual(provider.startCount, provider.stopCount)
    }

    func testConcurrentStartPathObserverKeepsLatestObserverActive() {
        let queue = DispatchQueue(label: "test.remote-continuity.concurrent-start", attributes: .concurrent)
        for iteration in 0..<100 {
            let provider = MockPathProvider()
            let adapter = RemoteContinuityAdapter(
                hostId: "host-1",
                deviceId: "dev-conc-\(iteration)",
                isEncryptedRemoteEnabled: true,
                pathProvider: provider
            )
            let group = DispatchGroup()
            let gate = DispatchSemaphore(value: 0)
            let received = SnapshotBox()

            group.enter()
            queue.async {
                gate.wait()
                adapter.startPathObserver { received.append($0) }
                group.leave()
            }

            group.enter()
            queue.async {
                gate.wait()
                adapter.startPathObserver { received.append($0) }
                group.leave()
            }

            gate.signal()
            gate.signal()
            group.wait()

            XCTAssertTrue(adapter.pathObserver.isMonitoring, "iteration \(iteration)")
            let snap = RemoteNetworkPathSnapshot(
                status: .satisfied,
                transportKind: .wifi,
                isExpensive: false,
                isConstrained: false,
                observedAtMs: Int64(10_000 + iteration)
            )
            provider.emit(snap)
            XCTAssertEqual(received.values, [snap], "iteration \(iteration)")
        }

        let tokenProvider = MockPathProvider()
        let observer = EncryptedRemotePathObserver(provider: tokenProvider, isEncryptedRemoteEnabled: true)
        let box = SnapshotBox()
        observer.start(token: 1) { box.append($0) }
        observer.start(token: 2) { box.append($0) }
        observer.stop(ifToken: 1)
        XCTAssertTrue(observer.isMonitoring)
        XCTAssertEqual(tokenProvider.startCount, 2)
        XCTAssertEqual(tokenProvider.stopCount, 1)

        observer.start(token: 1) { box.append($0) }
        XCTAssertTrue(observer.isMonitoring)
        XCTAssertEqual(tokenProvider.startCount, 2)
        XCTAssertEqual(tokenProvider.stopCount, 1)

        let postSnap = RemoteNetworkPathSnapshot(
            status: .satisfied,
            transportKind: .wifi,
            isExpensive: false,
            isConstrained: false,
            observedAtMs: 50_000
        )
        tokenProvider.emit(postSnap)
        XCTAssertEqual(box.values, [postSnap])

        observer.stop(ifToken: 2)
        XCTAssertFalse(observer.isMonitoring)
        XCTAssertEqual(tokenProvider.stopCount, 2)

        let revokeProvider = MockPathProvider()
        let revokeAdapter = RemoteContinuityAdapter(
            hostId: "host-1",
            deviceId: "dev-post-revoke-guard",
            isEncryptedRemoteEnabled: true,
            pathProvider: revokeProvider
        )
        let postRevokeBox = SnapshotBox()
        revokeAdapter.startPathObserver { postRevokeBox.append($0) }
        _ = revokeAdapter.handleDisconnect(.deviceRevoked, nowMs: 60_000)
        revokeProvider.emitFromToken(1, snapshot: postSnap)
        XCTAssertTrue(postRevokeBox.values.isEmpty)
    }

    func testDisabledModeRejectsAllGatedOperationsButAllowsDeviceRevoked() throws {
        let provider = MockPathProvider()
        let adapter = RemoteContinuityAdapter(
            hostId: "host-1",
            deviceId: "dev-disabled",
            isEncryptedRemoteEnabled: false,
            pathProvider: provider
        )
        let keyV1 = P256.Signing.PrivateKey()
        let keyV2 = P256.Signing.PrivateKey()
        let noiseV2 = Self.sampleNoiseKey(fill: 0x71)
        let proof = try Self.makeRotationProof(
            hostId: "host-1",
            prevKey: keyV1,
            newKey: keyV2,
            newNoiseKey: noiseV2,
            prevEpoch: 1,
            newEpoch: 2
        )

        adapter.startPathObserver { _ in }
        XCTAssertEqual(provider.startCount, 0)
        XCTAssertFalse(adapter.pathObserver.isMonitoring)

        XCTAssertThrowsError(try adapter.issueResumeTicket(ticketId: "t-dis", issuedAtMs: 1_000)) { error in
            XCTAssertEqual(error as? RemoteContinuityError, .encryptedRemoteDisabled)
        }
        XCTAssertThrowsError(
            try adapter.resumeWithTicket(
                ticketId: "t-dis",
                hostId: "host-1",
                deviceId: "dev-disabled",
                hostKeyEpoch: 1,
                deviceEpoch: 1,
                permissionEpoch: 1,
                newNoiseHandshakeCompleted: true,
                connectionGeneration: 2,
                route: .relay,
                nowMs: 1_500,
                sessionId: "sess-dis"
            )
        ) { error in
            XCTAssertEqual(error as? RemoteContinuityError, .encryptedRemoteDisabled)
        }
        XCTAssertThrowsError(try adapter.rotateHostKey(proof)) { error in
            XCTAssertEqual(error as? RemoteContinuityError, .encryptedRemoteDisabled)
        }
        XCTAssertEqual(
            adapter.evaluateLanCandidate(
                LanCandidateEvaluation(
                    ssid: "Office",
                    verifiedHostKeyMatchesPin: true,
                    candidateAuthenticated: true,
                    observedAtMs: 1_000
                )
            ),
            .holdingCurrentRoute(reason: .encryptedRemoteDisabled)
        )
        XCTAssertEqual(
            adapter.cutover(
                to: .cellular,
                candidateAuthenticated: true,
                verifiedHostKeyMatchesPin: true,
                nowMs: 1_000
            ),
            .holdingCurrentRoute(reason: .encryptedRemoteDisabled)
        )
        XCTAssertThrowsError(try adapter.validateWrite(generation: 1)) { error in
            XCTAssertEqual(error as? RouteWriteError, .encryptedRemoteDisabled)
        }
        XCTAssertThrowsError(try adapter.recordTraffic(inboundBytes: 100)) { error in
            XCTAssertEqual(error as? RemoteContinuityError, .encryptedRemoteDisabled)
        }

        let abortOutcome = adapter.handleDisconnect(.userAbort, nowMs: 2_000)
        XCTAssertFalse(abortOutcome.shouldInvokeAfAbort)
        XCTAssertFalse(abortOutcome.userAbortRequested)
        XCTAssertFalse(adapter.stateMachine.userAbortRequested)

        let lostOutcome = adapter.handleDisconnect(.transportLost, nowMs: 2_500)
        XCTAssertNil(lostOutcome.resumeTicket)
        XCTAssertFalse(lostOutcome.shouldScheduleBoundedResume)

        let revokedOutcome = adapter.handleDisconnect(.deviceRevoked, nowMs: 3_000)
        XCTAssertFalse(revokedOutcome.preservesDeviceTrust)
        XCTAssertFalse(adapter.stateMachine.isTrusted)
        XCTAssertTrue(adapter.routeController.isRevoked)
        XCTAssertEqual(revokedOutcome.deviceEpoch, 2)
    }

    func testConfirmPermissionRecheckRejectsStaleEpoch() {
        let cursors = RemoteCursorStore(
            initialScope: .standard,
            initialPermissionEpoch: 1,
            initialAllowedProjectIds: ["proj-a"]
        )
        cursors.handlePermissionChanged(
            scope: .readonly,
            permissionEpoch: 2,
            allowedProjectIds: ["proj-a"]
        )
        cursors.handlePermissionChanged(
            scope: .readonly,
            permissionEpoch: 3,
            allowedProjectIds: ["proj-b"]
        )
        XCTAssertTrue(cursors.snapshot.requiresPermissionRecheck)
        XCTAssertFalse(cursors.confirmPermissionRecheck(forEpoch: 2))
        XCTAssertTrue(cursors.snapshot.requiresPermissionRecheck)
        XCTAssertFalse(
            cursors.commitCursorAfterViewApply(
                wsFromSeq: 1,
                eventPermissionEpoch: 3,
                viewApplied: true
            )
        )
        XCTAssertTrue(cursors.confirmPermissionRecheck(forEpoch: 3))
        XCTAssertFalse(cursors.snapshot.requiresPermissionRecheck)
        XCTAssertTrue(
            cursors.commitCursorAfterViewApply(
                wsFromSeq: 5,
                eventPermissionEpoch: 3,
                viewApplied: true
            )
        )
        XCTAssertEqual(cursors.snapshot.wsFromSeq, 5)
    }

    func testPathObserverWifiDepartureResetsLanDwell() {
        let provider = MockPathProvider()
        let adapter = RemoteContinuityAdapter(
            hostId: "host-1",
            deviceId: "dev-wifi-dwell",
            isEncryptedRemoteEnabled: true,
            pathProvider: provider,
            initialRoute: .relay,
            initialGeneration: 1,
            sessionEstablishedAtMs: 10_000
        )
        adapter.startPathObserver { _ in }

        XCTAssertEqual(
            adapter.evaluateLanCandidate(
                LanCandidateEvaluation(
                    ssid: "Home-WiFi",
                    verifiedHostKeyMatchesPin: true,
                    candidateAuthenticated: true,
                    observedAtMs: 10_000
                )
            ),
            .holdingCurrentRoute(reason: .insufficientLanDwell(elapsedMs: 0, requiredMs: 2_000))
        )

        provider.emit(
            RemoteNetworkPathSnapshot(
                status: .satisfied,
                transportKind: .wifi,
                isExpensive: false,
                isConstrained: false,
                observedAtMs: 11_000
            )
        )
        XCTAssertEqual(
            adapter.evaluateLanCandidate(
                LanCandidateEvaluation(
                    ssid: "Home-WiFi",
                    verifiedHostKeyMatchesPin: true,
                    candidateAuthenticated: true,
                    observedAtMs: 11_500
                )
            ),
            .holdingCurrentRoute(reason: .insufficientLanDwell(elapsedMs: 1_500, requiredMs: 2_000))
        )

        provider.emit(
            RemoteNetworkPathSnapshot(
                status: .satisfied,
                transportKind: .cellular,
                isExpensive: true,
                isConstrained: false,
                observedAtMs: 11_800
            )
        )

        XCTAssertEqual(
            adapter.evaluateLanCandidate(
                LanCandidateEvaluation(
                    ssid: "Home-WiFi",
                    verifiedHostKeyMatchesPin: true,
                    candidateAuthenticated: true,
                    observedAtMs: 12_500
                )
            ),
            .holdingCurrentRoute(reason: .insufficientLanDwell(elapsedMs: 0, requiredMs: 2_000))
        )

        provider.emit(
            RemoteNetworkPathSnapshot(
                status: .unsatisfied,
                transportKind: .none,
                isExpensive: false,
                isConstrained: false,
                observedAtMs: 13_000
            )
        )

        XCTAssertEqual(
            adapter.evaluateLanCandidate(
                LanCandidateEvaluation(
                    ssid: "Home-WiFi",
                    verifiedHostKeyMatchesPin: true,
                    candidateAuthenticated: true,
                    observedAtMs: 14_500
                )
            ),
            .holdingCurrentRoute(reason: .insufficientLanDwell(elapsedMs: 0, requiredMs: 2_000))
        )
        XCTAssertEqual(
            adapter.cutover(
                to: .lanDirect,
                candidateAuthenticated: true,
                verifiedHostKeyMatchesPin: true,
                nowMs: 16_500,
                ssid: "Home-WiFi"
            ),
            .promotedToLan(generation: 2, dwellMs: 2_000)
        )
    }

    func testResumeWithTicketLanDirectEnforcesDwellAndPinCheckWithoutConsumingTicket() throws {
        let provider = MockPathProvider()
        let adapter = RemoteContinuityAdapter(
            hostId: "host-1",
            deviceId: "dev-lan-resume",
            hostKeyEpoch: 1,
            deviceEpoch: 1,
            permissionEpoch: 1,
            isEncryptedRemoteEnabled: true,
            pathProvider: provider,
            initialRoute: .relay,
            initialGeneration: 1,
            sessionEstablishedAtMs: 10_000
        )
        adapter.stateMachine.markLogicalSessionActive(sessionId: "sess-1")
        adapter.startPathObserver { _ in }

        XCTAssertEqual(
            adapter.evaluateLanCandidate(
                LanCandidateEvaluation(
                    ssid: "Home-WiFi",
                    verifiedHostKeyMatchesPin: true,
                    candidateAuthenticated: true,
                    observedAtMs: 10_000
                )
            ),
            .holdingCurrentRoute(reason: .insufficientLanDwell(elapsedMs: 0, requiredMs: 2_000))
        )
        XCTAssertEqual(
            adapter.evaluateLanCandidate(
                LanCandidateEvaluation(
                    ssid: "Home-WiFi",
                    verifiedHostKeyMatchesPin: true,
                    candidateAuthenticated: true,
                    observedAtMs: 11_500
                )
            ),
            .holdingCurrentRoute(reason: .insufficientLanDwell(elapsedMs: 1_500, requiredMs: 2_000))
        )

        let lost = adapter.handleDisconnect(.transportLost, nowMs: 11_800)
        let ticket = try XCTUnwrap(lost.resumeTicket)

        provider.emit(
            RemoteNetworkPathSnapshot(
                status: .satisfied,
                transportKind: .cellular,
                isExpensive: true,
                isConstrained: false,
                observedAtMs: 11_900
            )
        )

        XCTAssertThrowsError(
            try adapter.resumeWithTicket(
                ticketId: ticket.ticketId,
                hostId: "host-1",
                deviceId: "dev-lan-resume",
                hostKeyEpoch: 1,
                deviceEpoch: 1,
                permissionEpoch: 1,
                newNoiseHandshakeCompleted: true,
                connectionGeneration: 2,
                route: .lanDirect,
                nowMs: 12_000,
                sessionId: "sess-lan-too-early",
                ssid: "Home-WiFi",
                candidateAuthenticated: true,
                verifiedHostKeyMatchesPin: true
            )
        ) { error in
            XCTAssertEqual(
                error as? RouteWriteError,
                .lanRouteRejected(reason: .insufficientLanDwell(elapsedMs: 0, requiredMs: 2_000))
            )
        }
        XCTAssertEqual(adapter.resumeTicketStore.activeTicketCount, 1)
        XCTAssertEqual(adapter.routeController.activeRoute, .relay)
        XCTAssertEqual(adapter.routeController.activeGeneration, 1)
        XCTAssertEqual(adapter.stateMachine.logicalSession, .suspendedForResume)

        XCTAssertThrowsError(
            try adapter.resumeWithTicket(
                ticketId: ticket.ticketId,
                hostId: "host-1",
                deviceId: "dev-lan-resume",
                hostKeyEpoch: 1,
                deviceEpoch: 1,
                permissionEpoch: 1,
                newNoiseHandshakeCompleted: true,
                connectionGeneration: 2,
                route: .lanDirect,
                nowMs: 12_500,
                sessionId: "sess-lan-unverified",
                ssid: "Home-WiFi",
                candidateAuthenticated: true,
                verifiedHostKeyMatchesPin: false
            )
        ) { error in
            XCTAssertEqual(
                error as? RouteWriteError,
                .lanRouteRejected(reason: .hostKeyUnverified)
            )
        }
        XCTAssertEqual(adapter.resumeTicketStore.activeTicketCount, 1)

        XCTAssertThrowsError(
            try adapter.resumeWithTicket(
                ticketId: ticket.ticketId,
                hostId: "host-1",
                deviceId: "dev-lan-resume",
                hostKeyEpoch: 1,
                deviceEpoch: 1,
                permissionEpoch: 1,
                newNoiseHandshakeCompleted: true,
                connectionGeneration: 2,
                route: .lanDirect,
                nowMs: 12_600,
                sessionId: "sess-lan-unauth",
                ssid: "Home-WiFi",
                candidateAuthenticated: false,
                verifiedHostKeyMatchesPin: true
            )
        ) { error in
            XCTAssertEqual(
                error as? RouteWriteError,
                .lanRouteRejected(reason: .candidateNotAuthenticated)
            )
        }
        XCTAssertEqual(adapter.resumeTicketStore.activeTicketCount, 1)

        XCTAssertEqual(
            adapter.evaluateLanCandidate(
                LanCandidateEvaluation(
                    ssid: "Home-WiFi",
                    verifiedHostKeyMatchesPin: true,
                    candidateAuthenticated: true,
                    observedAtMs: 13_000
                )
            ),
            .holdingCurrentRoute(reason: .insufficientLanDwell(elapsedMs: 0, requiredMs: 2_000))
        )

        provider.emit(
            RemoteNetworkPathSnapshot(
                status: .unsatisfied,
                transportKind: .none,
                isExpensive: false,
                isConstrained: false,
                observedAtMs: 14_500
            )
        )

        XCTAssertThrowsError(
            try adapter.resumeWithTicket(
                ticketId: ticket.ticketId,
                hostId: "host-1",
                deviceId: "dev-lan-resume",
                hostKeyEpoch: 1,
                deviceEpoch: 1,
                permissionEpoch: 1,
                newNoiseHandshakeCompleted: true,
                connectionGeneration: 2,
                route: .lanDirect,
                nowMs: 15_000,
                sessionId: "sess-lan-post-departure",
                ssid: "Home-WiFi",
                candidateAuthenticated: true,
                verifiedHostKeyMatchesPin: true
            )
        ) { error in
            XCTAssertEqual(
                error as? RouteWriteError,
                .lanRouteRejected(reason: .insufficientLanDwell(elapsedMs: 0, requiredMs: 2_000))
            )
        }
        XCTAssertEqual(adapter.resumeTicketStore.activeTicketCount, 1)

        XCTAssertThrowsError(
            try adapter.resumeWithTicket(
                ticketId: ticket.ticketId,
                hostId: "host-1",
                deviceId: "dev-lan-resume",
                hostKeyEpoch: 1,
                deviceEpoch: 1,
                permissionEpoch: 1,
                newNoiseHandshakeCompleted: true,
                connectionGeneration: 2,
                route: .lanDirect,
                nowMs: 16_999,
                sessionId: "sess-lan-short-dwell",
                ssid: "Home-WiFi",
                candidateAuthenticated: true,
                verifiedHostKeyMatchesPin: true
            )
        ) { error in
            XCTAssertEqual(
                error as? RouteWriteError,
                .lanRouteRejected(reason: .insufficientLanDwell(elapsedMs: 1_999, requiredMs: 2_000))
            )
        }
        XCTAssertEqual(adapter.resumeTicketStore.activeTicketCount, 1)

        let consumed = try adapter.resumeWithTicket(
            ticketId: ticket.ticketId,
            hostId: "host-1",
            deviceId: "dev-lan-resume",
            hostKeyEpoch: 1,
            deviceEpoch: 1,
            permissionEpoch: 1,
            newNoiseHandshakeCompleted: true,
            connectionGeneration: 2,
            route: .lanDirect,
            nowMs: 17_000,
            sessionId: "sess-lan-ok",
            ssid: "Home-WiFi",
            candidateAuthenticated: true,
            verifiedHostKeyMatchesPin: true
        )
        XCTAssertEqual(consumed.ticketId, ticket.ticketId)
        XCTAssertEqual(adapter.resumeTicketStore.activeTicketCount, 0)
        XCTAssertEqual(adapter.routeController.activeRoute, .lanDirect)
        XCTAssertEqual(adapter.routeController.activeGeneration, 2)
        XCTAssertEqual(adapter.stateMachine.logicalSession, .active(sessionId: "sess-lan-ok"))
        XCTAssertEqual(adapter.stateMachine.physicalSocket, .connected(generation: 2, route: .lanDirect))

        let directController = RemoteRouteController(
            initialRoute: .relay,
            initialGeneration: 1,
            sessionEstablishedAtMs: 0
        )
        XCTAssertThrowsError(
            try directController.activateResumedRoute(
                route: .lanDirect,
                connectionGeneration: 2,
                nowMs: 1_000,
                ssid: "Office-WiFi",
                candidateAuthenticated: true,
                verifiedHostKeyMatchesPin: false
            )
        ) { error in
            XCTAssertEqual(error as? RouteWriteError, .lanRouteRejected(reason: .hostKeyUnverified))
        }
        XCTAssertEqual(directController.activeRoute, .relay)
        XCTAssertEqual(directController.activeGeneration, 1)
    }

    func testStartPathObserverCrossThreadSynchronousCallbackDeviceRevokedDoesNotDeadlock() {
        final class CrossThreadSyncRevokePathProvider: RemoteNetworkPathProviding, @unchecked Sendable {
            private let snapshot: RemoteNetworkPathSnapshot
            private let callbackQueue = DispatchQueue(label: "test.remote-continuity.cross-thread-callback")
            private let lock = NSLock()
            private(set) var startCount = 0
            private(set) var stopCount = 0

            init(snapshot: RemoteNetworkPathSnapshot) {
                self.snapshot = snapshot
            }

            func start(onUpdate: @escaping @Sendable (RemoteNetworkPathSnapshot) -> Void) {
                lock.lock()
                startCount += 1
                lock.unlock()
                let done = DispatchSemaphore(value: 0)
                let snap = snapshot
                callbackQueue.async {
                    onUpdate(snap)
                    done.signal()
                }
                done.wait()
            }

            func stop() {
                lock.lock()
                stopCount += 1
                lock.unlock()
            }
        }

        let snapshot = RemoteNetworkPathSnapshot(
            status: .unsatisfied,
            transportKind: .none,
            isExpensive: false,
            isConstrained: false,
            observedAtMs: 9_000
        )
        let provider = CrossThreadSyncRevokePathProvider(snapshot: snapshot)
        let adapter = RemoteContinuityAdapter(
            hostId: "host-1",
            deviceId: "dev-cross-thread-revoke",
            isEncryptedRemoteEnabled: true,
            pathProvider: provider
        )
        let callbackDone = expectation(description: "cross-thread callback completed")
        let startDone = expectation(description: "startPathObserver returned")

        DispatchQueue.global(qos: .userInitiated).async {
            adapter.startPathObserver { _ in
                let outcome = adapter.handleDisconnect(.deviceRevoked, nowMs: 9_100)
                XCTAssertEqual(outcome.reason, .deviceRevoked)
                XCTAssertFalse(outcome.preservesDeviceTrust)
                callbackDone.fulfill()
            }
            startDone.fulfill()
        }

        wait(for: [callbackDone, startDone], timeout: 5.0)
        XCTAssertFalse(adapter.stateMachine.isTrusted)
        XCTAssertFalse(adapter.pathObserver.isMonitoring)
        XCTAssertEqual(provider.startCount, 1)
        XCTAssertEqual(provider.stopCount, 1)
    }

    func testStopAllAdvancesFloorPastBothMinInvalidTokenAndActiveToken() {
        let provider = MockPathProvider()
        let observer = EncryptedRemotePathObserver(provider: provider, isEncryptedRemoteEnabled: true)
        observer.start(token: 5) { _ in }
        XCTAssertTrue(observer.isMonitoring)
        XCTAssertEqual(provider.startCount, 1)

        observer.stopAll(invalidatingThrough: 2)
        XCTAssertFalse(observer.isMonitoring)
        XCTAssertEqual(provider.stopCount, 1)

        observer.start(token: 3) { _ in }
        observer.start(token: 5) { _ in }
        XCTAssertFalse(observer.isMonitoring)
        XCTAssertEqual(provider.startCount, 1)

        observer.start(token: 6) { _ in }
        XCTAssertTrue(observer.isMonitoring)
        XCTAssertEqual(provider.startCount, 2)

        observer.stopAll(invalidatingThrough: 10)
        XCTAssertFalse(observer.isMonitoring)
        XCTAssertEqual(provider.stopCount, 2)

        observer.start(token: 10) { _ in }
        XCTAssertFalse(observer.isMonitoring)
        XCTAssertEqual(provider.startCount, 2)

        observer.start(token: 11) { _ in }
        XCTAssertTrue(observer.isMonitoring)
        XCTAssertEqual(provider.startCount, 3)
    }

    func testResumeWithTicketSerializesWithConcurrentCutover() throws {
        final class ResumeResultBox: @unchecked Sendable {
            private let lock = NSLock()
            private var value: Result<ResumeTicket, Error>?

            func set(_ result: Result<ResumeTicket, Error>) {
                lock.lock()
                value = result
                lock.unlock()
            }

            func get() -> Result<ResumeTicket, Error>? {
                lock.lock()
                defer { lock.unlock() }
                return value
            }
        }

        let queue = DispatchQueue(label: "test.remote-continuity.cutover-resume-race", attributes: .concurrent)
        for iteration in 0..<100 {
            let adapter = RemoteContinuityAdapter(
                hostId: "host-1",
                deviceId: "dev-cutover-race-\(iteration)",
                hostKeyEpoch: 1,
                deviceEpoch: 1,
                permissionEpoch: 1,
                isEncryptedRemoteEnabled: true,
                initialRoute: .relay,
                initialGeneration: 1,
                sessionEstablishedAtMs: 0
            )
            let lost = adapter.handleDisconnect(.transportLost, nowMs: 1_000)
            let ticket = try XCTUnwrap(lost.resumeTicket)

            let group = DispatchGroup()
            let gate = DispatchSemaphore(value: 0)
            let resultBox = ResumeResultBox()

            group.enter()
            queue.async {
                gate.wait()
                do {
                    let consumed = try adapter.resumeWithTicket(
                        ticketId: ticket.ticketId,
                        hostId: "host-1",
                        deviceId: "dev-cutover-race-\(iteration)",
                        hostKeyEpoch: 1,
                        deviceEpoch: 1,
                        permissionEpoch: 1,
                        newNoiseHandshakeCompleted: true,
                        connectionGeneration: 2,
                        route: .relay,
                        nowMs: 1_500,
                        sessionId: "sess-cutover-\(iteration)",
                        candidateAuthenticated: true,
                        verifiedHostKeyMatchesPin: true
                    )
                    resultBox.set(.success(consumed))
                } catch {
                    resultBox.set(.failure(error))
                }
                group.leave()
            }

            group.enter()
            queue.async {
                gate.wait()
                _ = adapter.cutover(
                    to: .cellular,
                    candidateAuthenticated: true,
                    verifiedHostKeyMatchesPin: true,
                    nowMs: 1_500
                )
                group.leave()
            }

            gate.signal()
            gate.signal()
            group.wait()

            XCTAssertEqual(adapter.routeController.activeRoute, .cellular, "iteration \(iteration)")
            switch try XCTUnwrap(resultBox.get()) {
            case .success:
                XCTAssertEqual(adapter.routeController.activeGeneration, 3, "iteration \(iteration)")
                XCTAssertEqual(adapter.stateMachine.physicalSocket, .connected(generation: 3, route: .cellular), "iteration \(iteration)")
                XCTAssertEqual(adapter.resumeTicketStore.activeTicketCount, 0, "iteration \(iteration)")
                XCTAssertEqual(adapter.stateMachine.logicalSession, .active(sessionId: "sess-cutover-\(iteration)"), "iteration \(iteration)")
            case .failure(let error):
                XCTAssertEqual(
                    error as? RouteWriteError,
                    .staleConnectionGeneration(provided: 2, active: 2),
                    "iteration \(iteration)"
                )
                XCTAssertEqual(adapter.routeController.activeGeneration, 2, "iteration \(iteration)")
                XCTAssertEqual(adapter.stateMachine.physicalSocket, .connected(generation: 2, route: .cellular), "iteration \(iteration)")
                XCTAssertEqual(adapter.resumeTicketStore.activeTicketCount, 1, "iteration \(iteration)")
                XCTAssertEqual(adapter.stateMachine.logicalSession, .suspendedForResume, "iteration \(iteration)")
            }
        }
    }

    func testEncryptedRemotePathObserverSerializesOverlappingStartsAndKeepsLatestHandler() {
        final class BarrierSingleHandlerProvider: RemoteNetworkPathProviding, @unchecked Sendable {
            private let lock = NSLock()
            private var activeHandler: (@Sendable (RemoteNetworkPathSnapshot) -> Void)?
            private var activeOps = 0
            private(set) var maxConcurrentOps = 0
            private(set) var startCount = 0
            private(set) var stopCount = 0
            private let firstStartEntered = DispatchSemaphore(value: 0)
            private let allowFirstStartFinish = DispatchSemaphore(value: 0)
            private var blockedFirstStart = false

            func start(onUpdate: @escaping @Sendable (RemoteNetworkPathSnapshot) -> Void) {
                lock.lock()
                activeOps += 1
                maxConcurrentOps = max(maxConcurrentOps, activeOps)
                startCount += 1
                let shouldBlock = !blockedFirstStart
                if shouldBlock {
                    blockedFirstStart = true
                }
                lock.unlock()

                if shouldBlock {
                    firstStartEntered.signal()
                    allowFirstStartFinish.wait()
                }

                lock.lock()
                activeHandler = onUpdate
                activeOps -= 1
                lock.unlock()
            }

            func stop() {
                lock.lock()
                activeOps += 1
                maxConcurrentOps = max(maxConcurrentOps, activeOps)
                stopCount += 1
                activeHandler = nil
                activeOps -= 1
                lock.unlock()
            }

            func waitForFirstStartEntered() {
                XCTAssertEqual(firstStartEntered.wait(timeout: .now() + 5), .success)
            }

            func releaseFirstStart() {
                allowFirstStartFinish.signal()
            }

            func emit(_ snapshot: RemoteNetworkPathSnapshot) {
                lock.lock()
                let handler = activeHandler
                lock.unlock()
                handler?(snapshot)
            }
        }

        let provider = BarrierSingleHandlerProvider()
        let observer = EncryptedRemotePathObserver(provider: provider, isEncryptedRemoteEnabled: true)
        let firstReceived = SnapshotBox()
        let secondReceived = SnapshotBox()
        let firstFinished = expectation(description: "first start drained second start")
        let secondReturned = expectation(description: "second start returned without blocking")

        DispatchQueue.global(qos: .userInitiated).async {
            observer.start(token: 1) { firstReceived.append($0) }
            firstFinished.fulfill()
        }

        provider.waitForFirstStartEntered()

        DispatchQueue.global(qos: .userInitiated).async {
            observer.start(token: 2) { secondReceived.append($0) }
            secondReturned.fulfill()
        }

        wait(for: [secondReturned], timeout: 5.0)
        provider.releaseFirstStart()
        wait(for: [firstFinished], timeout: 5.0)

        let snap = RemoteNetworkPathSnapshot(
            status: .satisfied,
            transportKind: .wifi,
            isExpensive: false,
            isConstrained: false,
            observedAtMs: 70_000
        )
        provider.emit(snap)

        XCTAssertTrue(observer.isMonitoring)
        XCTAssertEqual(provider.maxConcurrentOps, 1)
        XCTAssertEqual(provider.startCount, 2)
        XCTAssertEqual(provider.stopCount, 1)
        XCTAssertTrue(firstReceived.values.isEmpty)
        XCTAssertEqual(secondReceived.values, [snap])
    }

    func testEncryptedRemotePathObserverDelayedStopDoesNotCancelNewerStart() {
        final class BarrierStopSingleHandlerProvider: RemoteNetworkPathProviding, @unchecked Sendable {
            private let lock = NSLock()
            private var activeHandler: (@Sendable (RemoteNetworkPathSnapshot) -> Void)?
            private var activeOps = 0
            private(set) var maxConcurrentOps = 0
            private(set) var startCount = 0
            private(set) var stopCount = 0
            private let firstStopEntered = DispatchSemaphore(value: 0)
            private let allowFirstStopFinish = DispatchSemaphore(value: 0)
            private var blockedFirstStop = false

            func start(onUpdate: @escaping @Sendable (RemoteNetworkPathSnapshot) -> Void) {
                lock.lock()
                activeOps += 1
                maxConcurrentOps = max(maxConcurrentOps, activeOps)
                startCount += 1
                activeHandler = onUpdate
                activeOps -= 1
                lock.unlock()
            }

            func stop() {
                lock.lock()
                activeOps += 1
                maxConcurrentOps = max(maxConcurrentOps, activeOps)
                stopCount += 1
                let shouldBlock = !blockedFirstStop
                if shouldBlock {
                    blockedFirstStop = true
                }
                lock.unlock()

                if shouldBlock {
                    firstStopEntered.signal()
                    allowFirstStopFinish.wait()
                }

                lock.lock()
                activeHandler = nil
                activeOps -= 1
                lock.unlock()
            }

            func waitForFirstStopEntered() {
                XCTAssertEqual(firstStopEntered.wait(timeout: .now() + 5), .success)
            }

            func releaseFirstStop() {
                allowFirstStopFinish.signal()
            }

            func emit(_ snapshot: RemoteNetworkPathSnapshot) {
                lock.lock()
                let handler = activeHandler
                lock.unlock()
                handler?(snapshot)
            }
        }

        let provider = BarrierStopSingleHandlerProvider()
        let observer = EncryptedRemotePathObserver(provider: provider, isEncryptedRemoteEnabled: true)
        let firstReceived = SnapshotBox()
        let secondReceived = SnapshotBox()

        observer.start(token: 1) { firstReceived.append($0) }

        let stopFinished = expectation(description: "stop drained newer start")
        let secondReturned = expectation(description: "second start returned without blocking")

        DispatchQueue.global(qos: .userInitiated).async {
            observer.stop(ifToken: 1)
            stopFinished.fulfill()
        }

        provider.waitForFirstStopEntered()

        DispatchQueue.global(qos: .userInitiated).async {
            observer.start(token: 2) { secondReceived.append($0) }
            secondReturned.fulfill()
        }

        wait(for: [secondReturned], timeout: 5.0)
        provider.releaseFirstStop()
        wait(for: [stopFinished], timeout: 5.0)

        let snap = RemoteNetworkPathSnapshot(
            status: .satisfied,
            transportKind: .wifi,
            isExpensive: false,
            isConstrained: false,
            observedAtMs: 80_000
        )
        provider.emit(snap)

        XCTAssertTrue(observer.isMonitoring)
        XCTAssertEqual(provider.maxConcurrentOps, 1)
        XCTAssertEqual(provider.startCount, 2)
        XCTAssertEqual(provider.stopCount, 1)
        XCTAssertTrue(firstReceived.values.isEmpty)
        XCTAssertEqual(secondReceived.values, [snap])
    }

    func testResumeWithTicketLanDirectPreservesTicketOnRollbackAndSerializesWithRekeyStatus() throws {
        final class ResumeResultBox: @unchecked Sendable {
            private let lock = NSLock()
            private var value: Result<ResumeTicket, Error>?

            func set(_ result: Result<ResumeTicket, Error>) {
                lock.lock()
                value = result
                lock.unlock()
            }

            func get() -> Result<ResumeTicket, Error>? {
                lock.lock()
                defer { lock.unlock() }
                return value
            }
        }

        let rollbackAdapter = RemoteContinuityAdapter(
            hostId: "host-1",
            deviceId: "dev-rekey-rollback",
            hostKeyEpoch: 1,
            deviceEpoch: 1,
            permissionEpoch: 1,
            isEncryptedRemoteEnabled: true,
            initialRoute: .relay,
            initialGeneration: 1,
            sessionEstablishedAtMs: 10_000
        )
        let rollbackLost = rollbackAdapter.handleDisconnect(.transportLost, nowMs: 14_000)
        let rollbackTicket = try XCTUnwrap(rollbackLost.resumeTicket)
        XCTAssertEqual(
            rollbackAdapter.evaluateLanCandidate(
                LanCandidateEvaluation(
                    ssid: "Home-WiFi",
                    verifiedHostKeyMatchesPin: true,
                    candidateAuthenticated: true,
                    observedAtMs: 15_000
                )
            ),
            .holdingCurrentRoute(reason: .insufficientLanDwell(elapsedMs: 0, requiredMs: 2_000))
        )
        XCTAssertFalse(rollbackAdapter.routeController.rekeyStatus(nowMs: 20_000).isRekeyRequired)

        XCTAssertThrowsError(
            try rollbackAdapter.resumeWithTicket(
                ticketId: rollbackTicket.ticketId,
                hostId: "host-1",
                deviceId: "dev-rekey-rollback",
                hostKeyEpoch: 1,
                deviceEpoch: 1,
                permissionEpoch: 1,
                newNoiseHandshakeCompleted: true,
                connectionGeneration: 2,
                route: .lanDirect,
                nowMs: 17_000,
                sessionId: "sess-rollback",
                ssid: "Home-WiFi",
                candidateAuthenticated: true,
                verifiedHostKeyMatchesPin: true
            )
        ) { error in
            XCTAssertEqual(
                error as? RouteWriteError,
                .lanRouteRejected(reason: .insufficientLanDwell(elapsedMs: 0, requiredMs: 2_000))
            )
        }
        XCTAssertEqual(rollbackAdapter.resumeTicketStore.activeTicketCount, 1)
        XCTAssertEqual(rollbackAdapter.routeController.activeRoute, .relay)
        XCTAssertEqual(rollbackAdapter.routeController.activeGeneration, 1)
        XCTAssertEqual(rollbackAdapter.stateMachine.logicalSession, .suspendedForResume)

        let queue = DispatchQueue(label: "test.remote-continuity.rekey-resume-race", attributes: .concurrent)
        for iteration in 0..<100 {
            let adapter = RemoteContinuityAdapter(
                hostId: "host-1",
                deviceId: "dev-rekey-race-\(iteration)",
                hostKeyEpoch: 1,
                deviceEpoch: 1,
                permissionEpoch: 1,
                isEncryptedRemoteEnabled: true,
                initialRoute: .relay,
                initialGeneration: 1,
                sessionEstablishedAtMs: 10_000
            )
            let lost = adapter.handleDisconnect(.transportLost, nowMs: 14_000)
            let ticket = try XCTUnwrap(lost.resumeTicket)
            XCTAssertEqual(
                adapter.evaluateLanCandidate(
                    LanCandidateEvaluation(
                        ssid: "Home-WiFi",
                        verifiedHostKeyMatchesPin: true,
                        candidateAuthenticated: true,
                        observedAtMs: 15_000
                    )
                ),
                .holdingCurrentRoute(reason: .insufficientLanDwell(elapsedMs: 0, requiredMs: 2_000))
            )

            let group = DispatchGroup()
            let gate = DispatchSemaphore(value: 0)
            let resultBox = ResumeResultBox()

            group.enter()
            queue.async {
                gate.wait()
                do {
                    let consumed = try adapter.resumeWithTicket(
                        ticketId: ticket.ticketId,
                        hostId: "host-1",
                        deviceId: "dev-rekey-race-\(iteration)",
                        hostKeyEpoch: 1,
                        deviceEpoch: 1,
                        permissionEpoch: 1,
                        newNoiseHandshakeCompleted: true,
                        connectionGeneration: 2,
                        route: .lanDirect,
                        nowMs: 17_000,
                        sessionId: "sess-rekey-\(iteration)",
                        ssid: "Home-WiFi",
                        candidateAuthenticated: true,
                        verifiedHostKeyMatchesPin: true
                    )
                    resultBox.set(.success(consumed))
                } catch {
                    resultBox.set(.failure(error))
                }
                group.leave()
            }

            group.enter()
            queue.async {
                gate.wait()
                _ = adapter.routeController.rekeyStatus(nowMs: 18_000)
                group.leave()
            }

            gate.signal()
            gate.signal()
            group.wait()

            switch try XCTUnwrap(resultBox.get()) {
            case .success:
                XCTAssertEqual(adapter.routeController.activeRoute, .lanDirect, "iteration \(iteration)")
                XCTAssertEqual(adapter.routeController.activeGeneration, 2, "iteration \(iteration)")
                XCTAssertEqual(adapter.resumeTicketStore.activeTicketCount, 0, "iteration \(iteration)")
                XCTAssertEqual(
                    adapter.stateMachine.logicalSession,
                    .active(sessionId: "sess-rekey-\(iteration)"),
                    "iteration \(iteration)"
                )
                XCTAssertFalse(
                    adapter.routeController.rekeyStatus(nowMs: 18_000).isRekeyRequired,
                    "iteration \(iteration)"
                )
            case .failure(let error):
                XCTAssertEqual(
                    error as? RouteWriteError,
                    .lanRouteRejected(reason: .insufficientLanDwell(elapsedMs: 0, requiredMs: 2_000)),
                    "iteration \(iteration)"
                )
                XCTAssertEqual(adapter.routeController.activeRoute, .relay, "iteration \(iteration)")
                XCTAssertEqual(adapter.routeController.activeGeneration, 1, "iteration \(iteration)")
                XCTAssertEqual(adapter.resumeTicketStore.activeTicketCount, 1, "iteration \(iteration)")
                XCTAssertEqual(adapter.stateMachine.logicalSession, .suspendedForResume, "iteration \(iteration)")
                XCTAssertTrue(
                    adapter.routeController.rekeyStatus(nowMs: 18_000).reasons.contains(.clockRollbackDetected),
                    "iteration \(iteration)"
                )
            }
        }
    }

    func testResumeWithTicketRejectsUnauthenticatedOrUnverifiedRelayAndCellularWithoutConsumingTicket() throws {
        for route in [RemoteRouteKind.relay, RemoteRouteKind.cellular] {
            let adapter = RemoteContinuityAdapter(
                hostId: "host-1",
                deviceId: "dev-auth-\(route.rawValue)",
                hostKeyEpoch: 1,
                deviceEpoch: 1,
                permissionEpoch: 1,
                isEncryptedRemoteEnabled: true,
                initialRoute: .relay,
                initialGeneration: 1,
                sessionEstablishedAtMs: 1_000
            )
            let lost = adapter.handleDisconnect(.transportLost, nowMs: 2_000)
            let ticket = try XCTUnwrap(lost.resumeTicket)

            XCTAssertThrowsError(
                try adapter.resumeWithTicket(
                    ticketId: ticket.ticketId,
                    hostId: "host-1",
                    deviceId: "dev-auth-\(route.rawValue)",
                    hostKeyEpoch: 1,
                    deviceEpoch: 1,
                    permissionEpoch: 1,
                    newNoiseHandshakeCompleted: true,
                    connectionGeneration: 2,
                    route: route,
                    nowMs: 2_500,
                    sessionId: "sess-unverified",
                    candidateAuthenticated: true,
                    verifiedHostKeyMatchesPin: false
                )
            ) { error in
                XCTAssertEqual(error as? RouteWriteError, .routeRejected(reason: .hostKeyUnverified))
            }
            XCTAssertEqual(adapter.resumeTicketStore.activeTicketCount, 1)
            XCTAssertEqual(adapter.routeController.activeRoute, .relay)
            XCTAssertEqual(adapter.routeController.activeGeneration, 1)
            XCTAssertEqual(adapter.stateMachine.logicalSession, .suspendedForResume)
            XCTAssertEqual(adapter.stateMachine.physicalSocket, .lost)

            XCTAssertThrowsError(
                try adapter.resumeWithTicket(
                    ticketId: ticket.ticketId,
                    hostId: "host-1",
                    deviceId: "dev-auth-\(route.rawValue)",
                    hostKeyEpoch: 1,
                    deviceEpoch: 1,
                    permissionEpoch: 1,
                    newNoiseHandshakeCompleted: true,
                    connectionGeneration: 2,
                    route: route,
                    nowMs: 2_600,
                    sessionId: "sess-unauth",
                    candidateAuthenticated: false,
                    verifiedHostKeyMatchesPin: true
                )
            ) { error in
                XCTAssertEqual(error as? RouteWriteError, .routeRejected(reason: .candidateNotAuthenticated))
            }
            XCTAssertEqual(adapter.resumeTicketStore.activeTicketCount, 1)
            XCTAssertEqual(adapter.routeController.activeRoute, .relay)
            XCTAssertEqual(adapter.routeController.activeGeneration, 1)
            XCTAssertEqual(adapter.stateMachine.logicalSession, .suspendedForResume)
            XCTAssertEqual(adapter.stateMachine.physicalSocket, .lost)

            let directController = RemoteRouteController(
                initialRoute: .relay,
                initialGeneration: 1,
                sessionEstablishedAtMs: 1_000
            )
            XCTAssertThrowsError(
                try directController.activateResumedRoute(
                    route: route,
                    connectionGeneration: 2,
                    nowMs: 2_000,
                    candidateAuthenticated: true,
                    verifiedHostKeyMatchesPin: false
                )
            ) { error in
                XCTAssertEqual(error as? RouteWriteError, .routeRejected(reason: .hostKeyUnverified))
            }
            XCTAssertThrowsError(
                try directController.activateResumedRoute(
                    route: route,
                    connectionGeneration: 2,
                    nowMs: 2_100,
                    candidateAuthenticated: false,
                    verifiedHostKeyMatchesPin: true
                )
            ) { error in
                XCTAssertEqual(error as? RouteWriteError, .routeRejected(reason: .candidateNotAuthenticated))
            }
            XCTAssertEqual(directController.activeRoute, .relay)
            XCTAssertEqual(directController.activeGeneration, 1)

            let consumed = try adapter.resumeWithTicket(
                ticketId: ticket.ticketId,
                hostId: "host-1",
                deviceId: "dev-auth-\(route.rawValue)",
                hostKeyEpoch: 1,
                deviceEpoch: 1,
                permissionEpoch: 1,
                newNoiseHandshakeCompleted: true,
                connectionGeneration: 2,
                route: route,
                nowMs: 2_700,
                sessionId: "sess-auth-ok",
                candidateAuthenticated: true,
                verifiedHostKeyMatchesPin: true
            )
            XCTAssertEqual(consumed.ticketId, ticket.ticketId)
            XCTAssertEqual(adapter.resumeTicketStore.activeTicketCount, 0)
            XCTAssertEqual(adapter.routeController.activeRoute, route)
            XCTAssertEqual(adapter.routeController.activeGeneration, 2)
            XCTAssertEqual(adapter.stateMachine.physicalSocket, .connected(generation: 2, route: route))
        }
    }

    func testResumeWithTicketRejectsClockRollbackAcrossSharedClockForRelayAndCellularWithoutConsumingTicket() throws {
        for route in [RemoteRouteKind.relay, RemoteRouteKind.cellular] {
            let adapter = RemoteContinuityAdapter(
                hostId: "host-1",
                deviceId: "dev-clock-\(route.rawValue)",
                hostKeyEpoch: 1,
                deviceEpoch: 1,
                permissionEpoch: 1,
                isEncryptedRemoteEnabled: true,
                initialRoute: .relay,
                initialGeneration: 1,
                sessionEstablishedAtMs: 10_000
            )
            let lost = adapter.handleDisconnect(.transportLost, nowMs: 14_000)
            let ticket = try XCTUnwrap(lost.resumeTicket)
            XCTAssertFalse(adapter.routeController.rekeyStatus(nowMs: 80_000).isRekeyRequired)

            XCTAssertThrowsError(
                try adapter.resumeWithTicket(
                    ticketId: ticket.ticketId,
                    hostId: "host-1",
                    deviceId: "dev-clock-\(route.rawValue)",
                    hostKeyEpoch: 1,
                    deviceEpoch: 1,
                    permissionEpoch: 1,
                    newNoiseHandshakeCompleted: true,
                    connectionGeneration: 2,
                    route: route,
                    nowMs: 20_000,
                    sessionId: "sess-rollback-\(route.rawValue)",
                    candidateAuthenticated: true,
                    verifiedHostKeyMatchesPin: true
                )
            ) { error in
                XCTAssertEqual(error as? ResumeTicketError, .clockRollbackDetected)
            }
            XCTAssertEqual(adapter.resumeTicketStore.activeTicketCount, 1)
            XCTAssertEqual(adapter.routeController.activeRoute, .relay)
            XCTAssertEqual(adapter.routeController.activeGeneration, 1)
            XCTAssertEqual(adapter.stateMachine.logicalSession, .suspendedForResume)
            XCTAssertEqual(adapter.stateMachine.physicalSocket, .lost)
            XCTAssertTrue(adapter.routeController.rekeyStatus(nowMs: 80_000).reasons.contains(.clockRollbackDetected))

            let directController = RemoteRouteController(
                initialRoute: .relay,
                initialGeneration: 1,
                sessionEstablishedAtMs: 10_000
            )
            _ = directController.rekeyStatus(nowMs: 80_000)
            XCTAssertThrowsError(
                try directController.activateResumedRoute(
                    route: route,
                    connectionGeneration: 2,
                    nowMs: 20_000,
                    candidateAuthenticated: true,
                    verifiedHostKeyMatchesPin: true
                )
            ) { error in
                XCTAssertEqual(error as? ResumeTicketError, .clockRollbackDetected)
            }
            XCTAssertEqual(directController.activeRoute, .relay)
            XCTAssertEqual(directController.activeGeneration, 1)
        }

        let cutoverAdapter = RemoteContinuityAdapter(
            hostId: "host-1",
            deviceId: "dev-clock-cutover",
            hostKeyEpoch: 1,
            deviceEpoch: 1,
            permissionEpoch: 1,
            isEncryptedRemoteEnabled: true,
            initialRoute: .relay,
            initialGeneration: 1,
            sessionEstablishedAtMs: 10_000
        )
        let cutoverLost = cutoverAdapter.handleDisconnect(.transportLost, nowMs: 14_000)
        let cutoverTicket = try XCTUnwrap(cutoverLost.resumeTicket)
        XCTAssertEqual(
            cutoverAdapter.cutover(
                to: .cellular,
                candidateAuthenticated: true,
                verifiedHostKeyMatchesPin: true,
                nowMs: 80_000
            ),
            .cutoverToCellular(generation: 2)
        )
        XCTAssertThrowsError(
            try cutoverAdapter.resumeWithTicket(
                ticketId: cutoverTicket.ticketId,
                hostId: "host-1",
                deviceId: "dev-clock-cutover",
                hostKeyEpoch: 1,
                deviceEpoch: 1,
                permissionEpoch: 1,
                newNoiseHandshakeCompleted: true,
                connectionGeneration: 3,
                route: .relay,
                nowMs: 20_000,
                sessionId: "sess-post-cutover-rollback",
                candidateAuthenticated: true,
                verifiedHostKeyMatchesPin: true
            )
        ) { error in
            XCTAssertEqual(error as? ResumeTicketError, .clockRollbackDetected)
        }
        XCTAssertEqual(cutoverAdapter.resumeTicketStore.activeTicketCount, 1)
        XCTAssertEqual(cutoverAdapter.routeController.activeRoute, .cellular)
        XCTAssertEqual(cutoverAdapter.routeController.activeGeneration, 2)
        XCTAssertEqual(cutoverAdapter.stateMachine.physicalSocket, .connected(generation: 2, route: .cellular))
    }

    func testCutoverAfterResumeSynchronizesPhysicalSocketState() throws {
        let adapter = RemoteContinuityAdapter(
            hostId: "host-1",
            deviceId: "dev-cutover-sync",
            hostKeyEpoch: 1,
            deviceEpoch: 1,
            permissionEpoch: 1,
            isEncryptedRemoteEnabled: true,
            initialRoute: .relay,
            initialGeneration: 1,
            sessionEstablishedAtMs: 1_000
        )
        let lost = adapter.handleDisconnect(.transportLost, nowMs: 2_000)
        let ticket = try XCTUnwrap(lost.resumeTicket)
        _ = try adapter.resumeWithTicket(
            ticketId: ticket.ticketId,
            hostId: "host-1",
            deviceId: "dev-cutover-sync",
            hostKeyEpoch: 1,
            deviceEpoch: 1,
            permissionEpoch: 1,
            newNoiseHandshakeCompleted: true,
            connectionGeneration: 2,
            route: .relay,
            nowMs: 2_500,
            sessionId: "sess-sync",
            candidateAuthenticated: true,
            verifiedHostKeyMatchesPin: true
        )
        XCTAssertEqual(adapter.stateMachine.physicalSocket, .connected(generation: 2, route: .relay))

        XCTAssertEqual(
            adapter.cutover(
                to: .cellular,
                candidateAuthenticated: true,
                verifiedHostKeyMatchesPin: false,
                nowMs: 2_600
            ),
            .holdingCurrentRoute(reason: .hostKeyUnverified)
        )
        XCTAssertEqual(adapter.stateMachine.physicalSocket, .connected(generation: 2, route: .relay))

        XCTAssertEqual(
            adapter.cutover(
                to: .cellular,
                candidateAuthenticated: true,
                verifiedHostKeyMatchesPin: true,
                nowMs: 2_700
            ),
            .cutoverToCellular(generation: 3)
        )
        XCTAssertEqual(adapter.routeController.activeRoute, .cellular)
        XCTAssertEqual(adapter.routeController.activeGeneration, 3)
        XCTAssertEqual(adapter.stateMachine.physicalSocket, .connected(generation: 3, route: .cellular))
    }

    func testValidateWriteSerializesWithTransportLostAndCutover() throws {
        final class WriteErrorBox: @unchecked Sendable {
            private let lock = NSLock()
            private var value: RouteWriteError?
            private var didSet = false

            func set(_ error: RouteWriteError?) {
                lock.lock()
                value = error
                didSet = true
                lock.unlock()
            }

            func get() -> (didSet: Bool, error: RouteWriteError?) {
                lock.lock()
                defer { lock.unlock() }
                return (didSet, value)
            }
        }

        let queue = DispatchQueue(label: "test.remote-continuity.validate-write-race", attributes: .concurrent)
        for iteration in 0..<100 {
            let adapter = RemoteContinuityAdapter(
                hostId: "host-1",
                deviceId: "dev-write-race-\(iteration)",
                hostKeyEpoch: 1,
                deviceEpoch: 1,
                permissionEpoch: 1,
                isEncryptedRemoteEnabled: true,
                initialRoute: .relay,
                initialGeneration: 1,
                sessionEstablishedAtMs: 1_000
            )
            try adapter.activateInitialSession(
                sessionId: "sess-write-\(iteration)",
                candidateAuthenticated: true,
                verifiedHostKeyMatchesPin: true
            )

            let group = DispatchGroup()
            let gate = DispatchSemaphore(value: 0)
            let box = WriteErrorBox()

            group.enter()
            queue.async {
                gate.wait()
                do {
                    try adapter.validateWrite(generation: 1)
                    box.set(nil)
                } catch let error as RouteWriteError {
                    box.set(error)
                } catch {
                    XCTFail("unexpected error at iteration \(iteration): \(error)")
                }
                group.leave()
            }

            group.enter()
            queue.async {
                gate.wait()
                _ = adapter.handleDisconnect(.transportLost, nowMs: 2_000)
                _ = adapter.cutover(
                    to: .cellular,
                    candidateAuthenticated: true,
                    verifiedHostKeyMatchesPin: true,
                    nowMs: 2_100
                )
                group.leave()
            }

            gate.signal()
            gate.signal()
            group.wait()

            let recorded = box.get()
            XCTAssertTrue(recorded.didSet, "iteration \(iteration)")
            if let error = recorded.error {
                XCTAssertEqual(error, .zeroRttNotAllowed, "iteration \(iteration)")
            }
            XCTAssertEqual(adapter.stateMachine.logicalSession, .suspendedForResume, "iteration \(iteration)")
            XCTAssertEqual(adapter.routeController.activeGeneration, 2, "iteration \(iteration)")
            XCTAssertEqual(adapter.stateMachine.physicalSocket, .connected(generation: 2, route: .cellular), "iteration \(iteration)")
            XCTAssertThrowsError(try adapter.validateWrite(generation: 1)) { error in
                XCTAssertEqual(error as? RouteWriteError, .zeroRttNotAllowed, "iteration \(iteration)")
            }
            XCTAssertThrowsError(try adapter.validateWrite(generation: 2)) { error in
                XCTAssertEqual(error as? RouteWriteError, .zeroRttNotAllowed, "iteration \(iteration)")
            }
        }
    }

    func testValidateWriteRejectsUnauthenticatedInitialGeneration() throws {
        let adapter = RemoteContinuityAdapter(
            hostId: "host-1",
            deviceId: "dev-unauth-init",
            hostKeyEpoch: 1,
            deviceEpoch: 1,
            permissionEpoch: 1,
            isEncryptedRemoteEnabled: true,
            initialRoute: .relay,
            initialGeneration: 1,
            sessionEstablishedAtMs: 1_000
        )

        adapter.stateMachine.markLogicalSessionActive(sessionId: "sess-unauth")
        adapter.stateMachine.markSocketConnected(generation: 1, route: .relay)
        XCTAssertThrowsError(try adapter.validateWrite(generation: 1)) { error in
            XCTAssertEqual(error as? RouteWriteError, .routeRejected(reason: .candidateNotAuthenticated))
        }

        let authAdapter = RemoteContinuityAdapter(
            hostId: "host-1",
            deviceId: "dev-auth-init",
            hostKeyEpoch: 1,
            deviceEpoch: 1,
            permissionEpoch: 1,
            isEncryptedRemoteEnabled: true,
            initialRoute: .relay,
            initialGeneration: 1,
            sessionEstablishedAtMs: 1_000
        )
        XCTAssertThrowsError(
            try authAdapter.activateInitialSession(
                sessionId: "sess-bad-key",
                candidateAuthenticated: true,
                verifiedHostKeyMatchesPin: false
            )
        ) { error in
            XCTAssertEqual(error as? RouteWriteError, .routeRejected(reason: .hostKeyUnverified))
        }
        XCTAssertThrowsError(
            try authAdapter.activateInitialSession(
                sessionId: "sess-bad-auth",
                candidateAuthenticated: false,
                verifiedHostKeyMatchesPin: true
            )
        ) { error in
            XCTAssertEqual(error as? RouteWriteError, .routeRejected(reason: .candidateNotAuthenticated))
        }
        XCTAssertEqual(authAdapter.stateMachine.logicalSession, .suspendedForResume)
        XCTAssertEqual(authAdapter.stateMachine.physicalSocket, .closed)

        let generation = try authAdapter.activateInitialSession(
            sessionId: "sess-auth",
            candidateAuthenticated: true,
            verifiedHostKeyMatchesPin: true
        )
        XCTAssertEqual(generation, 1)
        XCTAssertNoThrow(try authAdapter.validateWrite(generation: 1))
        XCTAssertThrowsError(
            try authAdapter.activateInitialSession(
                sessionId: "sess-dup",
                candidateAuthenticated: true,
                verifiedHostKeyMatchesPin: true
            )
        ) { error in
            XCTAssertEqual(error as? RouteWriteError, .zeroRttNotAllowed)
        }

        authAdapter.handlePermissionChanged(scope: .readonly, permissionEpoch: 2, allowedProjectIds: [])
        XCTAssertThrowsError(try authAdapter.validateWrite(generation: 1)) { error in
            XCTAssertEqual(error as? RouteWriteError, .routeRejected(reason: .candidateNotAuthenticated))
        }

        _ = authAdapter.handleDisconnect(.transportLost, nowMs: 2_000)
        XCTAssertThrowsError(
            try authAdapter.activateInitialSession(
                sessionId: "sess-post-loss",
                candidateAuthenticated: true,
                verifiedHostKeyMatchesPin: true
            )
        ) { error in
            XCTAssertEqual(error as? RouteWriteError, .zeroRttNotAllowed)
        }

        _ = authAdapter.handleDisconnect(.deviceRevoked, nowMs: 3_000)
        XCTAssertThrowsError(
            try authAdapter.activateInitialSession(
                sessionId: "sess-post-revoke",
                candidateAuthenticated: true,
                verifiedHostKeyMatchesPin: true
            )
        ) { error in
            XCTAssertEqual(error as? RouteWriteError, .deviceRevoked)
        }
    }

    func testEvaluateLanCandidateSynchronizesPhysicalSocketAndAuthenticatedGeneration() throws {
        let adapter = RemoteContinuityAdapter(
            hostId: "host-1",
            deviceId: "dev-lan-sync",
            hostKeyEpoch: 1,
            deviceEpoch: 1,
            permissionEpoch: 1,
            isEncryptedRemoteEnabled: true,
            initialRoute: .relay,
            initialGeneration: 1,
            sessionEstablishedAtMs: 1_000
        )
        try adapter.activateInitialSession(
            sessionId: "sess-lan-sync",
            candidateAuthenticated: true,
            verifiedHostKeyMatchesPin: true
        )
        XCTAssertEqual(adapter.stateMachine.physicalSocket, .connected(generation: 1, route: .relay))

        XCTAssertEqual(
            adapter.evaluateLanCandidate(
                LanCandidateEvaluation(
                    ssid: "Office-WiFi",
                    verifiedHostKeyMatchesPin: true,
                    candidateAuthenticated: true,
                    observedAtMs: 1_000
                )
            ),
            .holdingCurrentRoute(reason: .insufficientLanDwell(elapsedMs: 0, requiredMs: 2_000))
        )
        XCTAssertEqual(adapter.routeController.activeGeneration, 1)
        XCTAssertEqual(adapter.stateMachine.physicalSocket, .connected(generation: 1, route: .relay))

        XCTAssertEqual(
            adapter.evaluateLanCandidate(
                LanCandidateEvaluation(
                    ssid: "Office-WiFi",
                    verifiedHostKeyMatchesPin: true,
                    candidateAuthenticated: true,
                    observedAtMs: 3_000
                )
            ),
            .promotedToLan(generation: 2, dwellMs: 2_000)
        )
        XCTAssertEqual(adapter.routeController.activeRoute, .lanDirect)
        XCTAssertEqual(adapter.routeController.activeGeneration, 2)
        XCTAssertEqual(adapter.stateMachine.physicalSocket, .connected(generation: 2, route: .lanDirect))
        XCTAssertThrowsError(try adapter.validateWrite(generation: 1)) { error in
            XCTAssertEqual(error as? RouteWriteError, .staleConnectionGeneration(provided: 1, active: 2))
        }
        XCTAssertNoThrow(try adapter.validateWrite(generation: 2))
    }

    func testResumeTicketConsumeAndRouteActivationAreAtomicAgainstClockAdvanceAndFailure() throws {
        let rollbackAdapter = RemoteContinuityAdapter(
            hostId: "host-1",
            deviceId: "dev-atomic-rollback",
            hostKeyEpoch: 1,
            deviceEpoch: 1,
            permissionEpoch: 1,
            isEncryptedRemoteEnabled: true,
            initialRoute: .relay,
            initialGeneration: 1,
            sessionEstablishedAtMs: 1_000
        )
        let rollbackLost = rollbackAdapter.handleDisconnect(.transportLost, nowMs: 2_000)
        let rollbackTicket = try XCTUnwrap(rollbackLost.resumeTicket)

        XCTAssertThrowsError(
            try rollbackAdapter.resumeWithTicket(
                ticketId: rollbackTicket.ticketId,
                hostId: "host-1",
                deviceId: "dev-atomic-rollback",
                hostKeyEpoch: 1,
                deviceEpoch: 1,
                permissionEpoch: 1,
                newNoiseHandshakeCompleted: true,
                connectionGeneration: 2,
                route: .lanDirect,
                nowMs: 2_500,
                sessionId: "sess-fail-lan",
                ssid: "Office-WiFi",
                candidateAuthenticated: true,
                verifiedHostKeyMatchesPin: true
            )
        ) { error in
            XCTAssertEqual(
                error as? RouteWriteError,
                .lanRouteRejected(reason: .insufficientLanDwell(elapsedMs: 0, requiredMs: 2_000))
            )
        }
        XCTAssertEqual(rollbackAdapter.resumeTicketStore.activeTicketCount, 1)
        XCTAssertEqual(rollbackAdapter.resumeTicketStore.consumedHistoryCount, 0)

        _ = try rollbackAdapter.resumeWithTicket(
            ticketId: rollbackTicket.ticketId,
            hostId: "host-1",
            deviceId: "dev-atomic-rollback",
            hostKeyEpoch: 1,
            deviceEpoch: 1,
            permissionEpoch: 1,
            newNoiseHandshakeCompleted: true,
            connectionGeneration: 2,
            route: .cellular,
            nowMs: 2_600,
            sessionId: "sess-recovered",
            candidateAuthenticated: true,
            verifiedHostKeyMatchesPin: true
        )
        XCTAssertEqual(rollbackAdapter.resumeTicketStore.activeTicketCount, 0)
        XCTAssertEqual(rollbackAdapter.resumeTicketStore.consumedHistoryCount, 1)
        XCTAssertNoThrow(try rollbackAdapter.validateWrite(generation: 2))

        final class ResumeResultBox: @unchecked Sendable {
            private let lock = NSLock()
            private var value: Result<ResumeTicket, Error>?

            func set(_ result: Result<ResumeTicket, Error>) {
                lock.lock()
                value = result
                lock.unlock()
            }

            func get() -> Result<ResumeTicket, Error>? {
                lock.lock()
                defer { lock.unlock() }
                return value
            }
        }

        let queue = DispatchQueue(label: "test.remote-continuity.resume-clock-race", attributes: .concurrent)
        for iteration in 0..<200 {
            let adapter = RemoteContinuityAdapter(
                hostId: "host-1",
                deviceId: "dev-clock-race-\(iteration)",
                hostKeyEpoch: 1,
                deviceEpoch: 1,
                permissionEpoch: 1,
                isEncryptedRemoteEnabled: true,
                initialRoute: .relay,
                initialGeneration: 1,
                sessionEstablishedAtMs: 1_000
            )
            let lost = adapter.handleDisconnect(.transportLost, nowMs: 2_000)
            let ticket = try XCTUnwrap(lost.resumeTicket)

            let group = DispatchGroup()
            let gate = DispatchSemaphore(value: 0)
            let box = ResumeResultBox()

            group.enter()
            queue.async {
                gate.wait()
                do {
                    let consumed = try adapter.resumeWithTicket(
                        ticketId: ticket.ticketId,
                        hostId: "host-1",
                        deviceId: "dev-clock-race-\(iteration)",
                        hostKeyEpoch: 1,
                        deviceEpoch: 1,
                        permissionEpoch: 1,
                        newNoiseHandshakeCompleted: true,
                        connectionGeneration: 2,
                        route: .cellular,
                        nowMs: 2_500,
                        sessionId: "sess-race-\(iteration)",
                        candidateAuthenticated: true,
                        verifiedHostKeyMatchesPin: true
                    )
                    box.set(.success(consumed))
                } catch {
                    box.set(.failure(error))
                }
                group.leave()
            }

            group.enter()
            queue.async {
                gate.wait()
                if iteration.isMultiple(of: 2) {
                    _ = try? adapter.resumeTicketStore.consume(
                        ticketId: "unrelated-\(iteration)",
                        hostId: "host-1",
                        deviceId: "dev-clock-race-\(iteration)",
                        hostKeyEpoch: 1,
                        deviceEpoch: 1,
                        permissionEpoch: 1,
                        newNoiseHandshakeCompleted: true,
                        nowMs: 9_000
                    )
                } else {
                    _ = try? adapter.resumeTicketStore.issue(
                        ticketId: "advance-\(iteration)",
                        hostId: "host-1",
                        deviceId: "dev-clock-race-\(iteration)",
                        hostKeyEpoch: 1,
                        deviceEpoch: 1,
                        permissionEpoch: 1,
                        issuedAtMs: 9_000
                    )
                }
                group.leave()
            }

            gate.signal()
            gate.signal()
            group.wait()

            switch try XCTUnwrap(box.get()) {
            case .success(let consumed):
                XCTAssertEqual(consumed.ticketId, ticket.ticketId, "iteration \(iteration)")
                XCTAssertEqual(adapter.stateMachine.logicalSession, .active(sessionId: "sess-race-\(iteration)"), "iteration \(iteration)")
                XCTAssertEqual(adapter.routeController.activeGeneration, 2, "iteration \(iteration)")
                XCTAssertEqual(adapter.stateMachine.physicalSocket, .connected(generation: 2, route: .cellular), "iteration \(iteration)")
                XCTAssertNoThrow(try adapter.validateWrite(generation: 2), "iteration \(iteration)")
            case .failure(let error):
                XCTAssertEqual(error as? ResumeTicketError, .clockRollbackDetected, "iteration \(iteration)")
                XCTAssertEqual(adapter.stateMachine.logicalSession, .suspendedForResume, "iteration \(iteration)")
                XCTAssertEqual(adapter.routeController.activeGeneration, 1, "iteration \(iteration)")
                XCTAssertEqual(adapter.resumeTicketStore.consumedHistoryCount, 0, "iteration \(iteration)")
                if iteration.isMultiple(of: 2) {
                    XCTAssertEqual(adapter.resumeTicketStore.activeTicketCount, 1, "iteration \(iteration)")
                }
            }
        }
    }

    func testValidateWriteRejectsDirectStateMachineEpochChanges() throws {
        let adapter = RemoteContinuityAdapter(
            hostId: "host-1",
            deviceId: "dev-epoch-bind",
            hostKeyEpoch: 1,
            deviceEpoch: 1,
            permissionEpoch: 1,
            isEncryptedRemoteEnabled: true,
            initialRoute: .relay,
            initialGeneration: 1,
            sessionEstablishedAtMs: 1_000
        )

        let initialGeneration = try adapter.activateInitialSession(
            sessionId: "sess-initial",
            candidateAuthenticated: true,
            verifiedHostKeyMatchesPin: true
        )
        XCTAssertEqual(initialGeneration, 1)
        XCTAssertNoThrow(try adapter.validateWrite(generation: 1))

        adapter.stateMachine.updatePermissionEpoch(2)
        XCTAssertEqual(adapter.stateMachine.permissionEpoch, 2)
        XCTAssertThrowsError(try adapter.validateWrite(generation: 1)) { error in
            XCTAssertEqual(error as? RouteWriteError, .routeRejected(reason: .candidateNotAuthenticated))
        }

        XCTAssertEqual(
            adapter.evaluateLanCandidate(
                LanCandidateEvaluation(
                    ssid: "Office-WiFi",
                    verifiedHostKeyMatchesPin: true,
                    candidateAuthenticated: true,
                    observedAtMs: 1_000,
                    expectedHostKeyEpoch: 1,
                    expectedDeviceEpoch: 1,
                    expectedPermissionEpoch: 2
                )
            ),
            .holdingCurrentRoute(reason: .insufficientLanDwell(elapsedMs: 0, requiredMs: 2_000))
        )
        XCTAssertEqual(
            adapter.evaluateLanCandidate(
                LanCandidateEvaluation(
                    ssid: "Office-WiFi",
                    verifiedHostKeyMatchesPin: true,
                    candidateAuthenticated: true,
                    observedAtMs: 3_000,
                    expectedHostKeyEpoch: 1,
                    expectedDeviceEpoch: 1,
                    expectedPermissionEpoch: 2
                )
            ),
            .promotedToLan(generation: 2, dwellMs: 2_000)
        )
        XCTAssertNoThrow(try adapter.validateWrite(generation: 2))

        adapter.stateMachine.updatePermissionEpoch(3)
        XCTAssertEqual(adapter.stateMachine.permissionEpoch, 3)
        XCTAssertThrowsError(try adapter.validateWrite(generation: 2)) { error in
            XCTAssertEqual(error as? RouteWriteError, .routeRejected(reason: .candidateNotAuthenticated))
        }

        XCTAssertEqual(
            adapter.cutover(
                to: .cellular,
                candidateAuthenticated: true,
                verifiedHostKeyMatchesPin: true,
                nowMs: 4_000,
                expectedHostKeyEpoch: 1,
                expectedDeviceEpoch: 1,
                expectedPermissionEpoch: 3
            ),
            .cutoverToCellular(generation: 3)
        )
        XCTAssertNoThrow(try adapter.validateWrite(generation: 3))

        adapter.stateMachine.updatePermissionEpoch(4)
        XCTAssertEqual(adapter.stateMachine.permissionEpoch, 4)
        XCTAssertThrowsError(try adapter.validateWrite(generation: 3)) { error in
            XCTAssertEqual(error as? RouteWriteError, .routeRejected(reason: .candidateNotAuthenticated))
        }

        let lost = adapter.handleDisconnect(.transportLost, nowMs: 5_000)
        let ticket = try XCTUnwrap(lost.resumeTicket)
        XCTAssertEqual(ticket.permissionEpoch, 4)
        _ = try adapter.resumeWithTicket(
            ticketId: ticket.ticketId,
            hostId: "host-1",
            deviceId: "dev-epoch-bind",
            hostKeyEpoch: 1,
            deviceEpoch: 1,
            permissionEpoch: 4,
            newNoiseHandshakeCompleted: true,
            connectionGeneration: 4,
            route: .cellular,
            nowMs: 5_500,
            sessionId: "sess-resumed-epoch-4",
            candidateAuthenticated: true,
            verifiedHostKeyMatchesPin: true
        )
        XCTAssertNoThrow(try adapter.validateWrite(generation: 4))

        adapter.stateMachine.updatePermissionEpoch(5)
        XCTAssertEqual(adapter.stateMachine.permissionEpoch, 5)
        XCTAssertThrowsError(try adapter.validateWrite(generation: 4)) { error in
            XCTAssertEqual(error as? RouteWriteError, .routeRejected(reason: .candidateNotAuthenticated))
        }

        let keyV1 = P256.Signing.PrivateKey()
        let keyV2 = P256.Signing.PrivateKey()
        let noiseV1 = Self.sampleNoiseKey(fill: 0x61)
        let noiseV2 = Self.sampleNoiseKey(fill: 0x62)
        let hostKeyAdapter = RemoteContinuityAdapter(
            hostId: "host-1",
            deviceId: "dev-hostkey-bind",
            hostKeyEpoch: 1,
            deviceEpoch: 1,
            permissionEpoch: 1,
            isEncryptedRemoteEnabled: true,
            initialRoute: .relay,
            initialGeneration: 1,
            sessionEstablishedAtMs: 1_000
        )
        try hostKeyAdapter.pinStore.pinInitialHostKey(
            hostId: "host-1",
            hostIdentityPublicKeyHex: Self.hex(keyV1.publicKey.x963Representation),
            hostNoisePublicKeyHex: Self.hex(noiseV1),
            hostKeyEpoch: 1
        )
        try hostKeyAdapter.activateInitialSession(
            sessionId: "sess-hk-bind",
            candidateAuthenticated: true,
            verifiedHostKeyMatchesPin: true
        )
        XCTAssertNoThrow(try hostKeyAdapter.validateWrite(generation: 1))
        let rotationProof = try Self.makeRotationProof(
            hostId: "host-1",
            prevKey: keyV1,
            newKey: keyV2,
            newNoiseKey: noiseV2,
            prevEpoch: 1,
            newEpoch: 2
        )
        _ = try hostKeyAdapter.rotateHostKey(rotationProof)
        XCTAssertEqual(hostKeyAdapter.stateMachine.currentTrustBinding()?.hostKeyEpoch, 2)
        XCTAssertThrowsError(try hostKeyAdapter.validateWrite(generation: 1)) { error in
            XCTAssertEqual(error as? RouteWriteError, .zeroRttNotAllowed)
        }

        let deviceEpochAdapter = RemoteContinuityAdapter(
            hostId: "host-1",
            deviceId: "dev-device-epoch-bind",
            hostKeyEpoch: 1,
            deviceEpoch: 1,
            permissionEpoch: 1,
            isEncryptedRemoteEnabled: true,
            initialRoute: .relay,
            initialGeneration: 1,
            sessionEstablishedAtMs: 1_000
        )
        try deviceEpochAdapter.activateInitialSession(
            sessionId: "sess-device-epoch-bind",
            candidateAuthenticated: true,
            verifiedHostKeyMatchesPin: true
        )
        XCTAssertNoThrow(try deviceEpochAdapter.validateWrite(generation: 1))
        _ = deviceEpochAdapter.stateMachine.handleDisconnect(.deviceRevoked, nowMs: 2_000)
        XCTAssertEqual(deviceEpochAdapter.stateMachine.deviceEpoch, 2)
        XCTAssertThrowsError(try deviceEpochAdapter.validateWrite(generation: 1)) { error in
            XCTAssertEqual(error as? RouteWriteError, .deviceRevoked)
        }
    }

    func testValidateWriteRejectsDirectTransportLostEvenAfterLogicalSessionReactivated() throws {
        let adapter = RemoteContinuityAdapter(
            hostId: "host-1",
            deviceId: "dev-transport-bypass",
            hostKeyEpoch: 1,
            deviceEpoch: 1,
            permissionEpoch: 1,
            isEncryptedRemoteEnabled: true,
            initialRoute: .relay,
            initialGeneration: 1,
            sessionEstablishedAtMs: 1_000
        )
        try adapter.activateInitialSession(
            sessionId: "sess-1",
            candidateAuthenticated: true,
            verifiedHostKeyMatchesPin: true
        )
        XCTAssertEqual(adapter.stateMachine.transportEpoch, 0)
        XCTAssertNoThrow(try adapter.validateWrite(generation: 1))

        _ = adapter.stateMachine.handleDisconnect(.transportLost, nowMs: 2_000)
        XCTAssertEqual(adapter.stateMachine.transportEpoch, 1)
        XCTAssertEqual(adapter.stateMachine.currentTrustBinding()?.transportEpoch, 1)
        XCTAssertEqual(adapter.stateMachine.currentTrustBinding()?.physicalSocket, .lost)

        adapter.stateMachine.markLogicalSessionActive(sessionId: "sess-reactivated")
        XCTAssertThrowsError(try adapter.validateWrite(generation: 1)) { error in
            XCTAssertEqual(error as? RouteWriteError, .routeRejected(reason: .candidateNotAuthenticated))
        }

        let reconnectedAdapter = RemoteContinuityAdapter(
            hostId: "host-1",
            deviceId: "dev-transport-epoch-bypass",
            hostKeyEpoch: 1,
            deviceEpoch: 1,
            permissionEpoch: 1,
            isEncryptedRemoteEnabled: true,
            initialRoute: .relay,
            initialGeneration: 1,
            sessionEstablishedAtMs: 1_000
        )
        try reconnectedAdapter.activateInitialSession(
            sessionId: "sess-1",
            candidateAuthenticated: true,
            verifiedHostKeyMatchesPin: true
        )
        _ = reconnectedAdapter.stateMachine.handleDisconnect(.transportLost, nowMs: 2_000)
        reconnectedAdapter.stateMachine.markLogicalSessionActive(sessionId: "sess-reactivated")
        reconnectedAdapter.stateMachine.markSocketConnected(generation: 1, route: .relay)
        XCTAssertEqual(reconnectedAdapter.stateMachine.currentTrustBinding()?.transportEpoch, 1)
        XCTAssertThrowsError(try reconnectedAdapter.validateWrite(generation: 1)) { error in
            XCTAssertEqual(error as? RouteWriteError, .routeRejected(reason: .candidateNotAuthenticated))
        }
    }

    func testValidateWriteRejectsDirectPinStoreRotation() throws {
        let keyV1 = P256.Signing.PrivateKey()
        let keyV2 = P256.Signing.PrivateKey()
        let noiseV1 = Self.sampleNoiseKey(fill: 0x81)
        let noiseV2 = Self.sampleNoiseKey(fill: 0x82)

        let adapter = RemoteContinuityAdapter(
            hostId: "host-1",
            deviceId: "dev-direct-pin-rotate",
            hostKeyEpoch: 1,
            deviceEpoch: 1,
            permissionEpoch: 1,
            isEncryptedRemoteEnabled: true,
            initialRoute: .relay,
            initialGeneration: 1,
            sessionEstablishedAtMs: 1_000
        )
        try adapter.pinStore.pinInitialHostKey(
            hostId: "host-1",
            hostIdentityPublicKeyHex: Self.hex(keyV1.publicKey.x963Representation),
            hostNoisePublicKeyHex: Self.hex(noiseV1),
            hostKeyEpoch: 1
        )
        try adapter.activateInitialSession(
            sessionId: "sess-pin-1",
            candidateAuthenticated: true,
            verifiedHostKeyMatchesPin: true
        )
        XCTAssertNoThrow(try adapter.validateWrite(generation: 1))

        let proof = try Self.makeRotationProof(
            hostId: "host-1",
            prevKey: keyV1,
            newKey: keyV2,
            newNoiseKey: noiseV2,
            prevEpoch: 1,
            newEpoch: 2
        )
        _ = try adapter.pinStore.applyRotation(proof)
        XCTAssertEqual(adapter.pinStore.pinnedKey(for: "host-1")?.hostKeyEpoch, 2)
        XCTAssertEqual(adapter.stateMachine.currentTrustBinding()?.hostKeyEpoch, 1)

        XCTAssertThrowsError(try adapter.validateWrite(generation: 1)) { error in
            XCTAssertEqual(error as? RouteWriteError, .routeRejected(reason: .candidateNotAuthenticated))
        }
        XCTAssertThrowsError(try adapter.validateWrite(generation: 1)) { error in
            XCTAssertEqual(error as? RouteWriteError, .routeRejected(reason: .candidateNotAuthenticated))
        }
    }

    func testValidateWriteSerializesWithConcurrentDirectPermissionAndPinMutations() throws {
        final class WriteErrorBox: @unchecked Sendable {
            private let lock = NSLock()
            private var value: RouteWriteError?
            private var didSet = false

            func set(_ error: RouteWriteError?) {
                lock.lock()
                value = error
                didSet = true
                lock.unlock()
            }

            func get() -> (didSet: Bool, error: RouteWriteError?) {
                lock.lock()
                defer { lock.unlock() }
                return (didSet, value)
            }
        }

        let queue = DispatchQueue(label: "test.remote-continuity.direct-mutation-race", attributes: .concurrent)

        for iteration in 0..<150 {
            let adapter = RemoteContinuityAdapter(
                hostId: "host-1",
                deviceId: "dev-direct-perm-\(iteration)",
                hostKeyEpoch: 1,
                deviceEpoch: 1,
                permissionEpoch: 1,
                isEncryptedRemoteEnabled: true,
                initialRoute: .relay,
                initialGeneration: 1,
                sessionEstablishedAtMs: 1_000
            )
            try adapter.activateInitialSession(
                sessionId: "sess-direct-perm-\(iteration)",
                candidateAuthenticated: true,
                verifiedHostKeyMatchesPin: true
            )

            let group = DispatchGroup()
            let gate = DispatchSemaphore(value: 0)
            let box = WriteErrorBox()

            group.enter()
            queue.async {
                gate.wait()
                do {
                    try adapter.validateWrite(generation: 1)
                    box.set(nil)
                } catch let error as RouteWriteError {
                    box.set(error)
                } catch {
                    XCTFail("unexpected error at iteration \(iteration): \(error)")
                }
                group.leave()
            }

            group.enter()
            queue.async {
                gate.wait()
                adapter.stateMachine.updatePermissionEpoch(2)
                group.leave()
            }

            gate.signal()
            gate.signal()
            group.wait()

            let recorded = box.get()
            XCTAssertTrue(recorded.didSet, "iteration \(iteration)")
            if let error = recorded.error {
                XCTAssertEqual(
                    error,
                    .routeRejected(reason: .candidateNotAuthenticated),
                    "iteration \(iteration)"
                )
            }
            XCTAssertEqual(adapter.stateMachine.permissionEpoch, 2, "iteration \(iteration)")
            XCTAssertThrowsError(try adapter.validateWrite(generation: 1)) { error in
                XCTAssertEqual(
                    error as? RouteWriteError,
                    .routeRejected(reason: .candidateNotAuthenticated),
                    "iteration \(iteration)"
                )
            }
        }

        let keyV1 = P256.Signing.PrivateKey()
        let keyV2 = P256.Signing.PrivateKey()
        let noiseV1 = Self.sampleNoiseKey(fill: 0x91)
        let noiseV2 = Self.sampleNoiseKey(fill: 0x92)
        let rotationProof = try Self.makeRotationProof(
            hostId: "host-1",
            prevKey: keyV1,
            newKey: keyV2,
            newNoiseKey: noiseV2,
            prevEpoch: 1,
            newEpoch: 2
        )

        for iteration in 0..<150 {
            let adapter = RemoteContinuityAdapter(
                hostId: "host-1",
                deviceId: "dev-direct-pin-\(iteration)",
                hostKeyEpoch: 1,
                deviceEpoch: 1,
                permissionEpoch: 1,
                isEncryptedRemoteEnabled: true,
                initialRoute: .relay,
                initialGeneration: 1,
                sessionEstablishedAtMs: 1_000
            )
            try adapter.pinStore.pinInitialHostKey(
                hostId: "host-1",
                hostIdentityPublicKeyHex: Self.hex(keyV1.publicKey.x963Representation),
                hostNoisePublicKeyHex: Self.hex(noiseV1),
                hostKeyEpoch: 1
            )
            try adapter.activateInitialSession(
                sessionId: "sess-direct-pin-\(iteration)",
                candidateAuthenticated: true,
                verifiedHostKeyMatchesPin: true
            )

            let group = DispatchGroup()
            let gate = DispatchSemaphore(value: 0)
            let box = WriteErrorBox()

            group.enter()
            queue.async {
                gate.wait()
                do {
                    try adapter.validateWrite(generation: 1)
                    box.set(nil)
                } catch let error as RouteWriteError {
                    box.set(error)
                } catch {
                    XCTFail("unexpected error at iteration \(iteration): \(error)")
                }
                group.leave()
            }

            group.enter()
            queue.async {
                gate.wait()
                _ = try? adapter.pinStore.applyRotation(rotationProof)
                group.leave()
            }

            gate.signal()
            gate.signal()
            group.wait()

            let recorded = box.get()
            XCTAssertTrue(recorded.didSet, "iteration \(iteration)")
            if let error = recorded.error {
                XCTAssertEqual(
                    error,
                    .routeRejected(reason: .candidateNotAuthenticated),
                    "iteration \(iteration)"
                )
            }
            XCTAssertEqual(adapter.pinStore.pinnedKey(for: "host-1")?.hostKeyEpoch, 2, "iteration \(iteration)")
            XCTAssertThrowsError(try adapter.validateWrite(generation: 1)) { error in
                XCTAssertEqual(
                    error as? RouteWriteError,
                    .routeRejected(reason: .candidateNotAuthenticated),
                    "iteration \(iteration)"
                )
            }
        }
    }

    func testReentrantTicketIdGeneratorReadsCurrentTrustBindingWithoutDeadlock() {
        final class StateMachineBox: @unchecked Sendable {
            private let lock = NSLock()
            private weak var stateMachine: RemoteContinuityStateMachine?
            private var observedEpoch: UInt64?
            private var observedHostId: String?
            private var recordedOutcome: RemoteDisconnectOutcome?

            func set(_ machine: RemoteContinuityStateMachine) {
                lock.lock()
                stateMachine = machine
                lock.unlock()
            }

            func get() -> RemoteContinuityStateMachine? {
                lock.lock()
                defer { lock.unlock() }
                return stateMachine
            }

            func record(hostId: String?, transportEpoch: UInt64?) {
                lock.lock()
                observedHostId = hostId
                observedEpoch = transportEpoch
                lock.unlock()
            }

            func setOutcome(_ outcome: RemoteDisconnectOutcome) {
                lock.lock()
                recordedOutcome = outcome
                lock.unlock()
            }

            var outcome: RemoteDisconnectOutcome? {
                lock.lock()
                defer { lock.unlock() }
                return recordedOutcome
            }

            var snapshot: (hostId: String?, transportEpoch: UInt64?) {
                lock.lock()
                defer { lock.unlock() }
                return (observedHostId, observedEpoch)
            }
        }

        let box = StateMachineBox()
        let stateMachine = RemoteContinuityStateMachine(
            hostId: "host-reentrant",
            deviceId: "dev-reentrant",
            hostKeyEpoch: 2,
            deviceEpoch: 3,
            permissionEpoch: 4,
            ticketIdGenerator: {
                let binding = box.get()?.currentTrustBinding()
                box.record(hostId: binding?.hostId, transportEpoch: binding?.transportEpoch)
                return "reentrant-ticket-1"
            }
        )
        box.set(stateMachine)
        stateMachine.markLogicalSessionActive(sessionId: "sess-reentrant")
        stateMachine.markSocketConnected(generation: 1, route: .relay)

        let done = expectation(description: "reentrant ticketIdGenerator completed")
        DispatchQueue.global(qos: .userInitiated).async {
            box.setOutcome(stateMachine.handleDisconnect(.transportLost, nowMs: 5_000))
            done.fulfill()
        }

        let waiterResult = XCTWaiter.wait(for: [done], timeout: 5.0)
        guard waiterResult == .completed else {
            XCTFail("reentrant ticketIdGenerator timed out (\(waiterResult))")
            return
        }
        XCTAssertEqual(box.snapshot.hostId, "host-reentrant")
        XCTAssertEqual(box.snapshot.transportEpoch, 0)
        XCTAssertEqual(box.outcome?.resumeTicket?.ticketId, "reentrant-ticket-1")
        XCTAssertEqual(stateMachine.transportEpoch, 1)
        XCTAssertEqual(stateMachine.physicalSocket, .lost)
    }

    func testPromotionRejectsMidPromotionPermissionAndPinDrift() throws {
        let keyV1 = P256.Signing.PrivateKey()
        let keyV2 = P256.Signing.PrivateKey()
        let noiseV1 = Self.sampleNoiseKey(fill: 0xa1)
        let noiseV2 = Self.sampleNoiseKey(fill: 0xa2)
        let rotationProof = try Self.makeRotationProof(
            hostId: "host-drift",
            prevKey: keyV1,
            newKey: keyV2,
            newNoiseKey: noiseV2,
            prevEpoch: 1,
            newEpoch: 2
        )

        let permAdapter = RemoteContinuityAdapter(
            hostId: "host-drift",
            deviceId: "dev-perm-drift",
            hostKeyEpoch: 1,
            deviceEpoch: 1,
            permissionEpoch: 1,
            isEncryptedRemoteEnabled: true,
            initialRoute: .relay,
            initialGeneration: 1,
            sessionEstablishedAtMs: 1_000
        )
        try permAdapter.pinStore.pinInitialHostKey(
            hostId: "host-drift",
            hostIdentityPublicKeyHex: Self.hex(keyV1.publicKey.x963Representation),
            hostNoisePublicKeyHex: Self.hex(noiseV1),
            hostKeyEpoch: 1
        )
        try permAdapter.activateInitialSession(
            sessionId: "sess-perm-drift",
            candidateAuthenticated: true,
            verifiedHostKeyMatchesPin: true
        )
        _ = permAdapter.evaluateLanCandidate(
            LanCandidateEvaluation(
                ssid: "Office",
                verifiedHostKeyMatchesPin: true,
                candidateAuthenticated: true,
                observedAtMs: 1_000
            )
        )
        permAdapter.stateMachine.updatePermissionEpoch(2)
        XCTAssertEqual(
            permAdapter.evaluateLanCandidate(
                LanCandidateEvaluation(
                    ssid: "Office",
                    verifiedHostKeyMatchesPin: true,
                    candidateAuthenticated: true,
                    observedAtMs: 3_500
                )
            ),
            .holdingCurrentRoute(reason: .candidateNotAuthenticated)
        )
        XCTAssertEqual(
            permAdapter.cutover(
                to: .cellular,
                candidateAuthenticated: true,
                verifiedHostKeyMatchesPin: true,
                nowMs: 4_000
            ),
            .holdingCurrentRoute(reason: .candidateNotAuthenticated)
        )
        XCTAssertEqual(permAdapter.routeController.activeRoute, .relay)
        XCTAssertEqual(permAdapter.routeController.activeGeneration, 1)
        XCTAssertThrowsError(try permAdapter.validateWrite(generation: 1)) { error in
            XCTAssertEqual(error as? RouteWriteError, .routeRejected(reason: .candidateNotAuthenticated))
        }

        let pinAdapter = RemoteContinuityAdapter(
            hostId: "host-drift",
            deviceId: "dev-pin-drift",
            hostKeyEpoch: 1,
            deviceEpoch: 1,
            permissionEpoch: 1,
            isEncryptedRemoteEnabled: true,
            initialRoute: .relay,
            initialGeneration: 1,
            sessionEstablishedAtMs: 1_000
        )
        try pinAdapter.pinStore.pinInitialHostKey(
            hostId: "host-drift",
            hostIdentityPublicKeyHex: Self.hex(keyV1.publicKey.x963Representation),
            hostNoisePublicKeyHex: Self.hex(noiseV1),
            hostKeyEpoch: 1
        )
        let pinV1 = try XCTUnwrap(pinAdapter.pinStore.pinnedKey(for: "host-drift"))
        try pinAdapter.activateInitialSession(
            sessionId: "sess-pin-drift",
            candidateAuthenticated: true,
            verifiedHostKeyMatchesPin: true
        )
        _ = pinAdapter.evaluateLanCandidate(
            LanCandidateEvaluation(
                ssid: "Office",
                verifiedHostKeyMatchesPin: true,
                candidateAuthenticated: true,
                observedAtMs: 1_000
            )
        )
        _ = try pinAdapter.pinStore.applyRotation(rotationProof)
        XCTAssertEqual(
            pinAdapter.evaluateLanCandidate(
                LanCandidateEvaluation(
                    ssid: "Office",
                    verifiedHostKeyMatchesPin: true,
                    candidateAuthenticated: true,
                    observedAtMs: 3_500
                )
            ),
            .holdingCurrentRoute(reason: .hostKeyUnverified)
        )
        XCTAssertEqual(
            pinAdapter.cutover(
                to: .cellular,
                candidateAuthenticated: true,
                verifiedHostKeyMatchesPin: true,
                nowMs: 4_000
            ),
            .holdingCurrentRoute(reason: .hostKeyUnverified)
        )
        XCTAssertEqual(pinAdapter.routeController.activeRoute, .relay)
        XCTAssertEqual(pinAdapter.routeController.activeGeneration, 1)
        XCTAssertThrowsError(try pinAdapter.validateWrite(generation: 1)) { error in
            XCTAssertEqual(error as? RouteWriteError, .routeRejected(reason: .candidateNotAuthenticated))
        }

        _ = pinAdapter.handleDisconnect(.transportLost, nowMs: 4_500)
        pinAdapter.stateMachine.updatePermissionEpoch(2)
        XCTAssertEqual(
            pinAdapter.cutover(
                to: .cellular,
                candidateAuthenticated: true,
                verifiedHostKeyMatchesPin: true,
                nowMs: 5_000,
                expectedPermissionEpoch: 1
            ),
            .holdingCurrentRoute(reason: .candidateNotAuthenticated)
        )
        XCTAssertEqual(
            pinAdapter.evaluateLanCandidate(
                LanCandidateEvaluation(
                    ssid: "Office",
                    verifiedHostKeyMatchesPin: true,
                    candidateAuthenticated: true,
                    observedAtMs: 5_500,
                    expectedPinnedHostKey: pinV1
                )
            ),
            .holdingCurrentRoute(reason: .hostKeyUnverified)
        )
        XCTAssertEqual(pinAdapter.routeController.activeRoute, .relay)
        XCTAssertEqual(pinAdapter.routeController.activeGeneration, 1)

        let handlePermAdapter = RemoteContinuityAdapter(
            hostId: "host-drift",
            deviceId: "dev-handle-perm-drift",
            hostKeyEpoch: 1,
            deviceEpoch: 1,
            permissionEpoch: 1,
            isEncryptedRemoteEnabled: true,
            initialRoute: .relay,
            initialGeneration: 1,
            sessionEstablishedAtMs: 1_000
        )
        try handlePermAdapter.pinStore.pinInitialHostKey(
            hostId: "host-drift",
            hostIdentityPublicKeyHex: Self.hex(keyV1.publicKey.x963Representation),
            hostNoisePublicKeyHex: Self.hex(noiseV1),
            hostKeyEpoch: 1
        )
        let handlePermPin = try XCTUnwrap(handlePermAdapter.pinStore.pinnedKey(for: "host-drift"))
        try handlePermAdapter.activateInitialSession(
            sessionId: "sess-handle-perm-drift",
            candidateAuthenticated: true,
            verifiedHostKeyMatchesPin: true
        )
        _ = handlePermAdapter.evaluateLanCandidate(
            LanCandidateEvaluation(
                ssid: "Office",
                verifiedHostKeyMatchesPin: true,
                candidateAuthenticated: true,
                observedAtMs: 1_000
            )
        )
        handlePermAdapter.handlePermissionChanged(
            scope: .readonly,
            permissionEpoch: 2,
            allowedProjectIds: []
        )
        XCTAssertEqual(
            handlePermAdapter.evaluateLanCandidate(
                LanCandidateEvaluation(
                    ssid: "Office",
                    verifiedHostKeyMatchesPin: true,
                    candidateAuthenticated: true,
                    observedAtMs: 3_500,
                    expectedHostKeyEpoch: 1,
                    expectedDeviceEpoch: 1,
                    expectedPermissionEpoch: 2,
                    expectedPinnedHostKey: handlePermPin
                )
            ),
            .holdingCurrentRoute(reason: .insufficientLanDwell(elapsedMs: 0, requiredMs: 2_000))
        )
        XCTAssertEqual(handlePermAdapter.routeController.activeRoute, .relay)
        XCTAssertEqual(handlePermAdapter.routeController.activeGeneration, 1)

        let handlePermRejectAdapter = RemoteContinuityAdapter(
            hostId: "host-drift",
            deviceId: "dev-handle-perm-reject",
            hostKeyEpoch: 1,
            deviceEpoch: 1,
            permissionEpoch: 1,
            isEncryptedRemoteEnabled: true,
            initialRoute: .relay,
            initialGeneration: 1,
            sessionEstablishedAtMs: 1_000
        )
        try handlePermRejectAdapter.pinStore.pinInitialHostKey(
            hostId: "host-drift",
            hostIdentityPublicKeyHex: Self.hex(keyV1.publicKey.x963Representation),
            hostNoisePublicKeyHex: Self.hex(noiseV1),
            hostKeyEpoch: 1
        )
        try handlePermRejectAdapter.activateInitialSession(
            sessionId: "sess-handle-perm-reject",
            candidateAuthenticated: true,
            verifiedHostKeyMatchesPin: true
        )
        _ = handlePermRejectAdapter.evaluateLanCandidate(
            LanCandidateEvaluation(
                ssid: "Office",
                verifiedHostKeyMatchesPin: true,
                candidateAuthenticated: true,
                observedAtMs: 1_000
            )
        )
        handlePermRejectAdapter.handlePermissionChanged(
            scope: .readonly,
            permissionEpoch: 2,
            allowedProjectIds: []
        )
        XCTAssertEqual(
            handlePermRejectAdapter.evaluateLanCandidate(
                LanCandidateEvaluation(
                    ssid: "Office",
                    verifiedHostKeyMatchesPin: true,
                    candidateAuthenticated: true,
                    observedAtMs: 3_500
                )
            ),
            .holdingCurrentRoute(reason: .candidateNotAuthenticated)
        )
        XCTAssertEqual(
            handlePermRejectAdapter.cutover(
                to: .cellular,
                candidateAuthenticated: true,
                verifiedHostKeyMatchesPin: true,
                nowMs: 4_000
            ),
            .holdingCurrentRoute(reason: .candidateNotAuthenticated)
        )
        XCTAssertEqual(handlePermRejectAdapter.routeController.activeRoute, .relay)
        XCTAssertEqual(handlePermRejectAdapter.routeController.activeGeneration, 1)

        let validateWriteAdapter = RemoteContinuityAdapter(
            hostId: "host-drift",
            deviceId: "dev-vw-drift",
            hostKeyEpoch: 1,
            deviceEpoch: 1,
            permissionEpoch: 1,
            isEncryptedRemoteEnabled: true,
            initialRoute: .relay,
            initialGeneration: 1,
            sessionEstablishedAtMs: 1_000
        )
        try validateWriteAdapter.pinStore.pinInitialHostKey(
            hostId: "host-drift",
            hostIdentityPublicKeyHex: Self.hex(keyV1.publicKey.x963Representation),
            hostNoisePublicKeyHex: Self.hex(noiseV1),
            hostKeyEpoch: 1
        )
        let validateWritePin = try XCTUnwrap(validateWriteAdapter.pinStore.pinnedKey(for: "host-drift"))
        try validateWriteAdapter.activateInitialSession(
            sessionId: "sess-vw-drift",
            candidateAuthenticated: true,
            verifiedHostKeyMatchesPin: true
        )
        _ = validateWriteAdapter.evaluateLanCandidate(
            LanCandidateEvaluation(
                ssid: "Office",
                verifiedHostKeyMatchesPin: true,
                candidateAuthenticated: true,
                observedAtMs: 1_000
            )
        )
        validateWriteAdapter.stateMachine.updatePermissionEpoch(2)
        XCTAssertThrowsError(try validateWriteAdapter.validateWrite(generation: 1)) { error in
            XCTAssertEqual(error as? RouteWriteError, .routeRejected(reason: .candidateNotAuthenticated))
        }
        XCTAssertEqual(
            validateWriteAdapter.evaluateLanCandidate(
                LanCandidateEvaluation(
                    ssid: "Office",
                    verifiedHostKeyMatchesPin: true,
                    candidateAuthenticated: true,
                    observedAtMs: 3_500,
                    expectedHostKeyEpoch: 1,
                    expectedDeviceEpoch: 1,
                    expectedPermissionEpoch: 2,
                    expectedPinnedHostKey: validateWritePin
                )
            ),
            .holdingCurrentRoute(reason: .insufficientLanDwell(elapsedMs: 0, requiredMs: 2_000))
        )
        XCTAssertEqual(validateWriteAdapter.routeController.activeRoute, .relay)
        XCTAssertEqual(validateWriteAdapter.routeController.activeGeneration, 1)

        let validateWriteRejectAdapter = RemoteContinuityAdapter(
            hostId: "host-drift",
            deviceId: "dev-vw-reject",
            hostKeyEpoch: 1,
            deviceEpoch: 1,
            permissionEpoch: 1,
            isEncryptedRemoteEnabled: true,
            initialRoute: .relay,
            initialGeneration: 1,
            sessionEstablishedAtMs: 1_000
        )
        try validateWriteRejectAdapter.pinStore.pinInitialHostKey(
            hostId: "host-drift",
            hostIdentityPublicKeyHex: Self.hex(keyV1.publicKey.x963Representation),
            hostNoisePublicKeyHex: Self.hex(noiseV1),
            hostKeyEpoch: 1
        )
        try validateWriteRejectAdapter.activateInitialSession(
            sessionId: "sess-vw-reject",
            candidateAuthenticated: true,
            verifiedHostKeyMatchesPin: true
        )
        _ = validateWriteRejectAdapter.evaluateLanCandidate(
            LanCandidateEvaluation(
                ssid: "Office",
                verifiedHostKeyMatchesPin: true,
                candidateAuthenticated: true,
                observedAtMs: 1_000
            )
        )
        validateWriteRejectAdapter.stateMachine.updatePermissionEpoch(2)
        XCTAssertThrowsError(try validateWriteRejectAdapter.validateWrite(generation: 1)) { error in
            XCTAssertEqual(error as? RouteWriteError, .routeRejected(reason: .candidateNotAuthenticated))
        }
        XCTAssertEqual(
            validateWriteRejectAdapter.evaluateLanCandidate(
                LanCandidateEvaluation(
                    ssid: "Office",
                    verifiedHostKeyMatchesPin: true,
                    candidateAuthenticated: true,
                    observedAtMs: 3_500
                )
            ),
            .holdingCurrentRoute(reason: .candidateNotAuthenticated)
        )
        XCTAssertEqual(
            validateWriteRejectAdapter.cutover(
                to: .cellular,
                candidateAuthenticated: true,
                verifiedHostKeyMatchesPin: true,
                nowMs: 4_000
            ),
            .holdingCurrentRoute(reason: .candidateNotAuthenticated)
        )
        XCTAssertEqual(validateWriteRejectAdapter.routeController.activeRoute, .relay)
        XCTAssertEqual(validateWriteRejectAdapter.routeController.activeGeneration, 1)

        let vwPinDriftAdapter = RemoteContinuityAdapter(
            hostId: "host-drift",
            deviceId: "dev-vw-pin-drift",
            hostKeyEpoch: 1,
            deviceEpoch: 1,
            permissionEpoch: 1,
            isEncryptedRemoteEnabled: true,
            initialRoute: .relay,
            initialGeneration: 1,
            sessionEstablishedAtMs: 1_000
        )
        try vwPinDriftAdapter.pinStore.pinInitialHostKey(
            hostId: "host-drift",
            hostIdentityPublicKeyHex: Self.hex(keyV1.publicKey.x963Representation),
            hostNoisePublicKeyHex: Self.hex(noiseV1),
            hostKeyEpoch: 1
        )
        try vwPinDriftAdapter.activateInitialSession(
            sessionId: "sess-vw-pin-drift",
            candidateAuthenticated: true,
            verifiedHostKeyMatchesPin: true
        )
        _ = vwPinDriftAdapter.evaluateLanCandidate(
            LanCandidateEvaluation(
                ssid: "Office",
                verifiedHostKeyMatchesPin: true,
                candidateAuthenticated: true,
                observedAtMs: 1_000
            )
        )
        _ = try vwPinDriftAdapter.pinStore.applyRotation(rotationProof)
        XCTAssertThrowsError(try vwPinDriftAdapter.validateWrite(generation: 1)) { error in
            XCTAssertEqual(error as? RouteWriteError, .routeRejected(reason: .candidateNotAuthenticated))
        }
        XCTAssertEqual(
            vwPinDriftAdapter.evaluateLanCandidate(
                LanCandidateEvaluation(
                    ssid: "Office",
                    verifiedHostKeyMatchesPin: true,
                    candidateAuthenticated: true,
                    observedAtMs: 3_500
                )
            ),
            .holdingCurrentRoute(reason: .hostKeyUnverified)
        )
        XCTAssertEqual(
            vwPinDriftAdapter.cutover(
                to: .cellular,
                candidateAuthenticated: true,
                verifiedHostKeyMatchesPin: true,
                nowMs: 4_000
            ),
            .holdingCurrentRoute(reason: .hostKeyUnverified)
        )
        XCTAssertEqual(vwPinDriftAdapter.routeController.activeRoute, .relay)
        XCTAssertEqual(vwPinDriftAdapter.routeController.activeGeneration, 1)
    }

    func testReentrantDualSignatureVerifierReadsTrustBindingWithoutDeadlockAndRejectsToctou() throws {
        final class ReentrantVerifier: DualSignatureVerifier, @unchecked Sendable {
            private let lock = NSLock()
            private let inner = CryptoKitP256DualSignatureVerifier()
            private weak var adapter: RemoteContinuityAdapter?
            private var hook: (@Sendable (RemoteContinuityAdapter) -> Void)?
            private var observedHostKeyEpoch: UInt64?
            private var observedPinnedEpoch: UInt64?

            func configure(
                adapter: RemoteContinuityAdapter,
                hook: (@Sendable (RemoteContinuityAdapter) -> Void)? = nil
            ) {
                lock.lock()
                self.adapter = adapter
                self.hook = hook
                lock.unlock()
            }

            func verifyDualSignature(proof: HostKeyRotationProof, currentEpoch: UInt64) -> Bool {
                lock.lock()
                let target = adapter
                let callback = hook
                lock.unlock()
                if let target {
                    let binding = target.stateMachine.currentTrustBinding()
                    let pin = target.pinStore.pinnedKey(for: proof.hostId)
                    lock.lock()
                    observedHostKeyEpoch = binding?.hostKeyEpoch
                    observedPinnedEpoch = pin?.hostKeyEpoch
                    lock.unlock()
                    callback?(target)
                }
                return inner.verifyDualSignature(proof: proof, currentEpoch: currentEpoch)
            }

            var snapshot: (hostKeyEpoch: UInt64?, pinnedEpoch: UInt64?) {
                lock.lock()
                defer { lock.unlock() }
                return (observedHostKeyEpoch, observedPinnedEpoch)
            }
        }

        final class RotationResultBox: @unchecked Sendable {
            private let lock = NSLock()
            private var result: Result<PinnedHostKey, Error>?

            func set(_ value: Result<PinnedHostKey, Error>) {
                lock.lock()
                result = value
                lock.unlock()
            }

            func get() -> Result<PinnedHostKey, Error>? {
                lock.lock()
                defer { lock.unlock() }
                return result
            }
        }

        let keyV1 = P256.Signing.PrivateKey()
        let keyV2 = P256.Signing.PrivateKey()
        let noiseV1 = Self.sampleNoiseKey(fill: 0xb1)
        let noiseV2 = Self.sampleNoiseKey(fill: 0xb2)
        let proof = try Self.makeRotationProof(
            hostId: "host-reent-ver",
            prevKey: keyV1,
            newKey: keyV2,
            newNoiseKey: noiseV2,
            prevEpoch: 1,
            newEpoch: 2
        )

        let verifier = ReentrantVerifier()
        let adapter = RemoteContinuityAdapter(
            hostId: "host-reent-ver",
            deviceId: "dev-reent-ver",
            hostKeyEpoch: 1,
            deviceEpoch: 1,
            permissionEpoch: 1,
            isEncryptedRemoteEnabled: true,
            dualSignatureVerifier: verifier,
            initialRoute: .relay,
            initialGeneration: 1,
            sessionEstablishedAtMs: 1_000
        )
        verifier.configure(adapter: adapter)
        try adapter.pinStore.pinInitialHostKey(
            hostId: "host-reent-ver",
            hostIdentityPublicKeyHex: Self.hex(keyV1.publicKey.x963Representation),
            hostNoisePublicKeyHex: Self.hex(noiseV1),
            hostKeyEpoch: 1
        )
        try adapter.activateInitialSession(
            sessionId: "sess-reent-ver",
            candidateAuthenticated: true,
            verifiedHostKeyMatchesPin: true
        )

        let resultBox = RotationResultBox()
        let done = expectation(description: "reentrant verifier rotation completed")
        DispatchQueue.global(qos: .userInitiated).async {
            do {
                resultBox.set(.success(try adapter.rotateHostKey(proof)))
            } catch {
                resultBox.set(.failure(error))
            }
            done.fulfill()
        }

        let waiterResult = XCTWaiter.wait(for: [done], timeout: 5.0)
        guard waiterResult == .completed else {
            XCTFail("reentrant dual signature verifier timed out (\(waiterResult))")
            return
        }
        XCTAssertEqual(verifier.snapshot.hostKeyEpoch, 1)
        XCTAssertEqual(verifier.snapshot.pinnedEpoch, 1)
        let rotated = try XCTUnwrap(resultBox.get()?.get())
        XCTAssertEqual(rotated.hostKeyEpoch, 2)
        XCTAssertEqual(adapter.stateMachine.currentTrustBinding()?.hostKeyEpoch, 2)
        XCTAssertEqual(adapter.pinStore.pinnedKey(for: "host-reent-ver")?.hostKeyEpoch, 2)
        XCTAssertThrowsError(try adapter.validateWrite(generation: 1)) { error in
            XCTAssertEqual(error as? RouteWriteError, .zeroRttNotAllowed)
        }

        let toctouVerifier = ReentrantVerifier()
        let toctouAdapter = RemoteContinuityAdapter(
            hostId: "host-reent-ver",
            deviceId: "dev-toctou-ver",
            hostKeyEpoch: 1,
            deviceEpoch: 1,
            permissionEpoch: 1,
            isEncryptedRemoteEnabled: true,
            dualSignatureVerifier: toctouVerifier,
            initialRoute: .relay,
            initialGeneration: 1,
            sessionEstablishedAtMs: 1_000
        )
        final class OnceFlag: @unchecked Sendable {
            private let lock = NSLock()
            private var fired = false

            func tryFire() -> Bool {
                lock.lock()
                defer { lock.unlock() }
                if fired { return false }
                fired = true
                return true
            }
        }

        let competitorStore = toctouAdapter.pinStore
        let didMutateBox = RotationResultBox()
        let mutatedFlag = OnceFlag()
        toctouVerifier.configure(adapter: toctouAdapter) { [weak competitorStore] _ in
            if mutatedFlag.tryFire() {
                _ = try? competitorStore?.applyRotation(proof)
            }
        }
        try toctouAdapter.pinStore.pinInitialHostKey(
            hostId: "host-reent-ver",
            hostIdentityPublicKeyHex: Self.hex(keyV1.publicKey.x963Representation),
            hostNoisePublicKeyHex: Self.hex(noiseV1),
            hostKeyEpoch: 1
        )
        let toctouDone = expectation(description: "toctou verifier rotation completed")
        DispatchQueue.global(qos: .userInitiated).async {
            do {
                didMutateBox.set(.success(try toctouAdapter.rotateHostKey(proof)))
            } catch {
                didMutateBox.set(.failure(error))
            }
            toctouDone.fulfill()
        }
        let toctouWait = XCTWaiter.wait(for: [toctouDone], timeout: 5.0)
        guard toctouWait == .completed else {
            XCTFail("toctou verifier test timed out (\(toctouWait))")
            return
        }
        switch try XCTUnwrap(didMutateBox.get()) {
        case .success:
            XCTFail("expected TOCTOU rotation rejection when pin changed during signature verification")
        case .failure(let error):
            XCTAssertEqual(error as? HostKeyPinError, .previousEpochMismatch(current: 2, provided: 1))
        }
        XCTAssertEqual(toctouAdapter.pinStore.pinnedKey(for: "host-reent-ver")?.hostKeyEpoch, 2)
    }

    func testTicketIdGeneratorHostKeyRotationPreventsStaleDisconnectTicket() throws {
        final class AdapterBox: @unchecked Sendable {
            private let lock = NSLock()
            private weak var adapter: RemoteContinuityAdapter?
            private var outcome: RemoteDisconnectOutcome?

            func set(_ adapter: RemoteContinuityAdapter) {
                lock.lock()
                self.adapter = adapter
                lock.unlock()
            }

            func get() -> RemoteContinuityAdapter? {
                lock.lock()
                defer { lock.unlock() }
                return adapter
            }

            func setOutcome(_ outcome: RemoteDisconnectOutcome) {
                lock.lock()
                self.outcome = outcome
                lock.unlock()
            }

            var recordedOutcome: RemoteDisconnectOutcome? {
                lock.lock()
                defer { lock.unlock() }
                return outcome
            }
        }

        let keyV1 = P256.Signing.PrivateKey()
        let keyV2 = P256.Signing.PrivateKey()
        let noiseV1 = Self.sampleNoiseKey(fill: 0xc1)
        let noiseV2 = Self.sampleNoiseKey(fill: 0xc2)
        let proof = try Self.makeRotationProof(
            hostId: "host-rot-ticket",
            prevKey: keyV1,
            newKey: keyV2,
            newNoiseKey: noiseV2,
            prevEpoch: 1,
            newEpoch: 2
        )

        let box = AdapterBox()
        let adapter = RemoteContinuityAdapter(
            hostId: "host-rot-ticket",
            deviceId: "dev-rot-ticket",
            hostKeyEpoch: 1,
            deviceEpoch: 1,
            permissionEpoch: 1,
            isEncryptedRemoteEnabled: true,
            initialRoute: .relay,
            initialGeneration: 1,
            sessionEstablishedAtMs: 1_000,
            ticketIdGenerator: {
                _ = try? box.get()?.rotateHostKey(proof)
                return "stale-ticket-1"
            }
        )
        box.set(adapter)
        try adapter.pinStore.pinInitialHostKey(
            hostId: "host-rot-ticket",
            hostIdentityPublicKeyHex: Self.hex(keyV1.publicKey.x963Representation),
            hostNoisePublicKeyHex: Self.hex(noiseV1),
            hostKeyEpoch: 1
        )
        try adapter.activateInitialSession(
            sessionId: "sess-rot-ticket",
            candidateAuthenticated: true,
            verifiedHostKeyMatchesPin: true
        )

        let done = expectation(description: "handleDisconnect with rotating ticketIdGenerator completed")
        DispatchQueue.global(qos: .userInitiated).async {
            box.setOutcome(adapter.handleDisconnect(.transportLost, nowMs: 2_000))
            done.fulfill()
        }

        let waiterResult = XCTWaiter.wait(for: [done], timeout: 5.0)
        guard waiterResult == .completed else {
            XCTFail("handleDisconnect with rotating ticketIdGenerator timed out (\(waiterResult))")
            return
        }
        let outcome = try XCTUnwrap(box.recordedOutcome)
        XCTAssertTrue(outcome.preservesDeviceTrust)
        XCTAssertFalse(outcome.shouldScheduleBoundedResume)
        XCTAssertNil(outcome.resumeTicket)
        XCTAssertEqual(adapter.resumeTicketStore.activeTicketCount, 0)
        XCTAssertEqual(adapter.stateMachine.currentTrustBinding()?.hostKeyEpoch, 2)
        XCTAssertEqual(adapter.stateMachine.transportEpoch, 1)
    }

    func testDisconnectTicketGeneratorReenteringRotateHostKeyWithCrossThreadVerifierDoesNotDeadlock() throws {
        final class CrossThreadVerifier: DualSignatureVerifier, @unchecked Sendable {
            private let lock = NSLock()
            private let inner = CryptoKitP256DualSignatureVerifier()
            private weak var adapter: RemoteContinuityAdapter?
            private var observedRoute: RemoteRouteKind?
            private var validationSucceeded = false

            func configure(adapter: RemoteContinuityAdapter) {
                lock.lock()
                self.adapter = adapter
                lock.unlock()
            }

            func verifyDualSignature(proof: HostKeyRotationProof, currentEpoch: UInt64) -> Bool {
                lock.lock()
                let target = adapter
                lock.unlock()
                if let target {
                    let semaphore = DispatchSemaphore(value: 0)
                    DispatchQueue.global(qos: .userInitiated).async {
                        let route = target.routeController.activeRoute
                        let valid: Bool
                        do {
                            try target.validateWrite(generation: 1)
                            valid = true
                        } catch {
                            valid = false
                        }
                        self.lock.lock()
                        self.observedRoute = route
                        self.validationSucceeded = valid
                        self.lock.unlock()
                        semaphore.signal()
                    }
                    guard semaphore.wait(timeout: .now() + 2.0) == .success else {
                        return false
                    }
                }
                return inner.verifyDualSignature(proof: proof, currentEpoch: currentEpoch)
            }

            var snapshot: (route: RemoteRouteKind?, validationSucceeded: Bool) {
                lock.lock()
                defer { lock.unlock() }
                return (observedRoute, validationSucceeded)
            }
        }

        final class AdapterBox: @unchecked Sendable {
            private let lock = NSLock()
            private weak var adapter: RemoteContinuityAdapter?
            private var outcome: RemoteDisconnectOutcome?

            func set(_ adapter: RemoteContinuityAdapter) {
                lock.lock()
                self.adapter = adapter
                lock.unlock()
            }

            func get() -> RemoteContinuityAdapter? {
                lock.lock()
                defer { lock.unlock() }
                return adapter
            }

            func setOutcome(_ outcome: RemoteDisconnectOutcome) {
                lock.lock()
                self.outcome = outcome
                lock.unlock()
            }

            var recordedOutcome: RemoteDisconnectOutcome? {
                lock.lock()
                defer { lock.unlock() }
                return outcome
            }
        }

        let keyV1 = P256.Signing.PrivateKey()
        let keyV2 = P256.Signing.PrivateKey()
        let noiseV1 = Self.sampleNoiseKey(fill: 0xe1)
        let noiseV2 = Self.sampleNoiseKey(fill: 0xe2)
        let proof = try Self.makeRotationProof(
            hostId: "host-xthread-deadlock",
            prevKey: keyV1,
            newKey: keyV2,
            newNoiseKey: noiseV2,
            prevEpoch: 1,
            newEpoch: 2
        )

        let verifier = CrossThreadVerifier()
        let box = AdapterBox()
        let adapter = RemoteContinuityAdapter(
            hostId: "host-xthread-deadlock",
            deviceId: "dev-xthread-deadlock",
            hostKeyEpoch: 1,
            deviceEpoch: 1,
            permissionEpoch: 1,
            isEncryptedRemoteEnabled: true,
            dualSignatureVerifier: verifier,
            initialRoute: .relay,
            initialGeneration: 1,
            sessionEstablishedAtMs: 1_000,
            ticketIdGenerator: {
                _ = try? box.get()?.rotateHostKey(proof)
                return "stale-xthread-ticket-1"
            }
        )
        verifier.configure(adapter: adapter)
        box.set(adapter)
        try adapter.pinStore.pinInitialHostKey(
            hostId: "host-xthread-deadlock",
            hostIdentityPublicKeyHex: Self.hex(keyV1.publicKey.x963Representation),
            hostNoisePublicKeyHex: Self.hex(noiseV1),
            hostKeyEpoch: 1
        )
        try adapter.activateInitialSession(
            sessionId: "sess-xthread-deadlock",
            candidateAuthenticated: true,
            verifiedHostKeyMatchesPin: true
        )

        let done = expectation(description: "cross-thread disconnect/rotate/verifier completed")
        DispatchQueue.global(qos: .userInitiated).async {
            box.setOutcome(adapter.handleDisconnect(.transportLost, nowMs: 2_000))
            done.fulfill()
        }

        let waiterResult = XCTWaiter.wait(for: [done], timeout: 5.0)
        guard waiterResult == .completed else {
            XCTFail("cross-thread handleDisconnect->rotateHostKey->verifier deadlocked (\(waiterResult))")
            return
        }
        XCTAssertEqual(verifier.snapshot.route, .relay)
        XCTAssertTrue(verifier.snapshot.validationSucceeded)
        let outcome = try XCTUnwrap(box.recordedOutcome)
        XCTAssertTrue(outcome.preservesDeviceTrust)
        XCTAssertFalse(outcome.shouldScheduleBoundedResume)
        XCTAssertNil(outcome.resumeTicket)
        XCTAssertEqual(adapter.resumeTicketStore.activeTicketCount, 0)
        XCTAssertEqual(adapter.stateMachine.currentTrustBinding()?.hostKeyEpoch, 2)
        XCTAssertEqual(adapter.stateMachine.transportEpoch, 1)
    }

    func testIssueResumeTicketReleasesLocksAroundTicketIdGenerator() throws {
        final class AdapterBox: @unchecked Sendable {
            private let lock = NSLock()
            private weak var adapter: RemoteContinuityAdapter?
            private var result: Result<ResumeTicket, Error>?

            func set(_ adapter: RemoteContinuityAdapter) {
                lock.lock()
                self.adapter = adapter
                lock.unlock()
            }

            func get() -> RemoteContinuityAdapter? {
                lock.lock()
                defer { lock.unlock() }
                return adapter
            }

            func setResult(_ result: Result<ResumeTicket, Error>) {
                lock.lock()
                self.result = result
                lock.unlock()
            }

            func getResult() -> Result<ResumeTicket, Error>? {
                lock.lock()
                defer { lock.unlock() }
                return result
            }
        }

        final class CrossThreadVerifier: DualSignatureVerifier, @unchecked Sendable {
            private let lock = NSLock()
            private let inner = CryptoKitP256DualSignatureVerifier()
            private weak var adapter: RemoteContinuityAdapter?

            func configure(adapter: RemoteContinuityAdapter) {
                lock.lock()
                self.adapter = adapter
                lock.unlock()
            }

            func verifyDualSignature(proof: HostKeyRotationProof, currentEpoch: UInt64) -> Bool {
                lock.lock()
                let target = adapter
                lock.unlock()
                if let target {
                    let semaphore = DispatchSemaphore(value: 0)
                    DispatchQueue.global(qos: .userInitiated).async {
                        _ = target.routeController.activeRoute
                        semaphore.signal()
                    }
                    guard semaphore.wait(timeout: .now() + 2.0) == .success else {
                        return false
                    }
                }
                return inner.verifyDualSignature(proof: proof, currentEpoch: currentEpoch)
            }
        }

        let keyV1 = P256.Signing.PrivateKey()
        let keyV2 = P256.Signing.PrivateKey()
        let noiseV1 = Self.sampleNoiseKey(fill: 0xf1)
        let noiseV2 = Self.sampleNoiseKey(fill: 0xf2)
        let proof = try Self.makeRotationProof(
            hostId: "host-issue-xthread",
            prevKey: keyV1,
            newKey: keyV2,
            newNoiseKey: noiseV2,
            prevEpoch: 1,
            newEpoch: 2
        )

        let verifier = CrossThreadVerifier()
        let box = AdapterBox()
        let adapter = RemoteContinuityAdapter(
            hostId: "host-issue-xthread",
            deviceId: "dev-issue-xthread",
            hostKeyEpoch: 1,
            deviceEpoch: 1,
            permissionEpoch: 1,
            isEncryptedRemoteEnabled: true,
            dualSignatureVerifier: verifier,
            initialRoute: .relay,
            initialGeneration: 1,
            sessionEstablishedAtMs: 1_000,
            ticketIdGenerator: {
                _ = try? box.get()?.rotateHostKey(proof)
                return "stale-issue-ticket-1"
            }
        )
        verifier.configure(adapter: adapter)
        box.set(adapter)
        try adapter.pinStore.pinInitialHostKey(
            hostId: "host-issue-xthread",
            hostIdentityPublicKeyHex: Self.hex(keyV1.publicKey.x963Representation),
            hostNoisePublicKeyHex: Self.hex(noiseV1),
            hostKeyEpoch: 1
        )
        let done = expectation(description: "issueResumeTicket with rotating ticketIdGenerator completed")
        DispatchQueue.global(qos: .userInitiated).async {
            do {
                box.setResult(.success(try adapter.issueResumeTicket(issuedAtMs: 2_000)))
            } catch {
                box.setResult(.failure(error))
            }
            done.fulfill()
        }

        let waiterResult = XCTWaiter.wait(for: [done], timeout: 5.0)
        guard waiterResult == .completed else {
            XCTFail("issueResumeTicket deadlocked (\(waiterResult))")
            return
        }
        switch try XCTUnwrap(box.getResult()) {
        case .success:
            XCTFail("expected bindingMismatch when host key rotated during ticketIdGenerator")
        case .failure(let error):
            XCTAssertEqual(error as? ResumeTicketError, .bindingMismatch)
        }
        XCTAssertEqual(adapter.resumeTicketStore.activeTicketCount, 0)
        XCTAssertEqual(adapter.stateMachine.currentTrustBinding()?.hostKeyEpoch, 2)
    }

    func testResumeWithTicketFailsAtomicallyOnPinEpochMismatch() throws {
        let keyV1 = P256.Signing.PrivateKey()
        let keyV2 = P256.Signing.PrivateKey()
        let noiseV1 = Self.sampleNoiseKey(fill: 0xd1)
        let noiseV2 = Self.sampleNoiseKey(fill: 0xd2)
        let proof = try Self.makeRotationProof(
            hostId: "host-resume-mismatch",
            prevKey: keyV1,
            newKey: keyV2,
            newNoiseKey: noiseV2,
            prevEpoch: 1,
            newEpoch: 2
        )

        let adapter = RemoteContinuityAdapter(
            hostId: "host-resume-mismatch",
            deviceId: "dev-resume-mismatch",
            hostKeyEpoch: 1,
            deviceEpoch: 1,
            permissionEpoch: 1,
            isEncryptedRemoteEnabled: true,
            initialRoute: .relay,
            initialGeneration: 1,
            sessionEstablishedAtMs: 1_000
        )
        try adapter.pinStore.pinInitialHostKey(
            hostId: "host-resume-mismatch",
            hostIdentityPublicKeyHex: Self.hex(keyV1.publicKey.x963Representation),
            hostNoisePublicKeyHex: Self.hex(noiseV1),
            hostKeyEpoch: 1
        )
        try adapter.activateInitialSession(
            sessionId: "sess-resume-mismatch",
            candidateAuthenticated: true,
            verifiedHostKeyMatchesPin: true
        )
        let lost = adapter.handleDisconnect(.transportLost, nowMs: 2_000)
        let ticket = try XCTUnwrap(lost.resumeTicket)

        _ = try adapter.pinStore.applyRotation(proof)

        XCTAssertThrowsError(
            try adapter.resumeWithTicket(
                ticketId: ticket.ticketId,
                hostId: "host-resume-mismatch",
                deviceId: "dev-resume-mismatch",
                hostKeyEpoch: 1,
                deviceEpoch: 1,
                permissionEpoch: 1,
                newNoiseHandshakeCompleted: true,
                connectionGeneration: 2,
                route: .cellular,
                nowMs: 2_500,
                sessionId: "sess-resume-after",
                candidateAuthenticated: true,
                verifiedHostKeyMatchesPin: true
            )
        ) { error in
            XCTAssertEqual(error as? ResumeTicketError, .bindingMismatch)
        }
        XCTAssertEqual(adapter.routeController.activeRoute, .relay)
        XCTAssertEqual(adapter.routeController.activeGeneration, 1)
        XCTAssertEqual(adapter.resumeTicketStore.activeTicketCount, 1)
        XCTAssertEqual(adapter.stateMachine.logicalSession, .suspendedForResume)
        XCTAssertThrowsError(try adapter.validateWrite(generation: 2)) { error in
            XCTAssertEqual(error as? RouteWriteError, .zeroRttNotAllowed)
        }
    }

    func testDisconnectTicketGeneratorCutoverToNewGenerationPreservesConnectedSocketAndIssuesNoTicket() throws {
        final class CutoverBox: @unchecked Sendable {
            private let lock = NSLock()
            private weak var adapter: RemoteContinuityAdapter?
            private var cutoverDecision: RoutePromotionDecision?
            private var outcome: RemoteDisconnectOutcome?

            func set(_ adapter: RemoteContinuityAdapter) {
                lock.lock()
                self.adapter = adapter
                lock.unlock()
            }

            func get() -> RemoteContinuityAdapter? {
                lock.lock()
                defer { lock.unlock() }
                return adapter
            }

            func setCutoverDecision(_ decision: RoutePromotionDecision?) {
                lock.lock()
                self.cutoverDecision = decision
                lock.unlock()
            }

            var recordedCutoverDecision: RoutePromotionDecision? {
                lock.lock()
                defer { lock.unlock() }
                return cutoverDecision
            }

            func setOutcome(_ outcome: RemoteDisconnectOutcome) {
                lock.lock()
                self.outcome = outcome
                lock.unlock()
            }

            var recordedOutcome: RemoteDisconnectOutcome? {
                lock.lock()
                defer { lock.unlock() }
                return outcome
            }
        }

        let keyV1 = P256.Signing.PrivateKey()
        let noiseV1 = Self.sampleNoiseKey(fill: 0xe1)
        let box = CutoverBox()
        let adapter = RemoteContinuityAdapter(
            hostId: "host-cutover-ticket",
            deviceId: "dev-cutover-ticket",
            hostKeyEpoch: 1,
            deviceEpoch: 1,
            permissionEpoch: 1,
            isEncryptedRemoteEnabled: true,
            initialRoute: .relay,
            initialGeneration: 1,
            sessionEstablishedAtMs: 1_000,
            ticketIdGenerator: {
                let decision = box.get()?.cutover(
                    to: .cellular,
                    candidateAuthenticated: true,
                    verifiedHostKeyMatchesPin: true,
                    nowMs: 1_500
                )
                box.setCutoverDecision(decision)
                return "stale-cutover-ticket-1"
            }
        )
        box.set(adapter)
        try adapter.pinStore.pinInitialHostKey(
            hostId: "host-cutover-ticket",
            hostIdentityPublicKeyHex: Self.hex(keyV1.publicKey.x963Representation),
            hostNoisePublicKeyHex: Self.hex(noiseV1),
            hostKeyEpoch: 1
        )
        try adapter.activateInitialSession(
            sessionId: "sess-cutover-ticket",
            candidateAuthenticated: true,
            verifiedHostKeyMatchesPin: true
        )
        let initialTransportEpoch = adapter.stateMachine.transportEpoch

        let done = expectation(description: "handleDisconnect with cutover ticketIdGenerator completed")
        DispatchQueue.global(qos: .userInitiated).async {
            box.setOutcome(adapter.handleDisconnect(.transportLost, nowMs: 2_000))
            done.fulfill()
        }

        let waiterResult = XCTWaiter.wait(for: [done], timeout: 5.0)
        guard waiterResult == .completed else {
            XCTFail("handleDisconnect with cutover ticketIdGenerator timed out (\(waiterResult))")
            return
        }
        XCTAssertEqual(box.recordedCutoverDecision, .cutoverToCellular(generation: 2))
        let outcome = try XCTUnwrap(box.recordedOutcome)
        XCTAssertTrue(outcome.preservesDeviceTrust)
        XCTAssertFalse(outcome.shouldScheduleBoundedResume)
        XCTAssertNil(outcome.resumeTicket)
        XCTAssertEqual(adapter.resumeTicketStore.activeTicketCount, 0)
        XCTAssertEqual(adapter.routeController.activeRoute, .cellular)
        XCTAssertEqual(adapter.routeController.activeGeneration, 2)
        XCTAssertEqual(adapter.stateMachine.physicalSocket, .connected(generation: 2, route: .cellular))
        XCTAssertEqual(adapter.stateMachine.logicalSession, .active(sessionId: "sess-cutover-ticket"))
        XCTAssertEqual(adapter.stateMachine.transportEpoch, initialTransportEpoch)
        XCTAssertNoThrow(try adapter.validateWrite(generation: 2))
    }
}
