@testable import AgentFlowData
import AgentFlowDomain
import CryptoKit
import Foundation
import XCTest

final class RemoteContinuitySecurityTests: XCTestCase {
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

        var tamperedPrevSig = validProof.previousKeySignature
        tamperedPrevSig[0] ^= 0xFF
        let badPrevSigProof = HostKeyRotationProof(
            protocolVersion: 1,
            hostId: hostId,
            prevHostIdentityPublicKeyHex: keyV1Hex,
            newHostIdentityPublicKeyHex: keyV2Hex,
            newHostNoisePublicKeyHex: noiseV2Hex,
            prevEpoch: 1,
            newEpoch: 2,
            issuedAtMs: 0x0102030405060708,
            previousKeySignature: tamperedPrevSig,
            newKeySignature: validProof.newKeySignature
        )
        XCTAssertThrowsError(try store.applyRotation(badPrevSigProof)) { error in
            XCTAssertEqual(error as? HostKeyPinError, .invalidDualSignature(hostId: hostId))
        }

        var tamperedNewSig = validProof.newKeySignature
        tamperedNewSig[0] ^= 0xFF
        let badNewSigProof = HostKeyRotationProof(
            protocolVersion: 1,
            hostId: hostId,
            prevHostIdentityPublicKeyHex: keyV1Hex,
            newHostIdentityPublicKeyHex: keyV2Hex,
            newHostNoisePublicKeyHex: noiseV2Hex,
            prevEpoch: 1,
            newEpoch: 2,
            issuedAtMs: 0x0102030405060708,
            previousKeySignature: validProof.previousKeySignature,
            newKeySignature: tamperedNewSig
        )
        XCTAssertThrowsError(try store.applyRotation(badNewSigProof)) { error in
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

        let disambiguated = RemoteEnvironmentFormatters.disambiguatedName(
            label: "서울 서버",
            hostId: "87fd36abcdef",
            allLabels: ["서울 서버", "서울 서버"]
        )
        XCTAssertEqual(disambiguated, "서울 서버 · 87fd36")

        let lockedCaps = PhaseBServerCapabilities.unavailable
        XCTAssertFalse(lockedCaps.supportsRemoteEncrypted)
        XCTAssertFalse(lockedCaps.supportsWorkflowTrials)

        let readinessStep4 = RemoteReadinessEvaluator.evaluate(
            hasHost: true,
            isOffline: false,
            offlineReason: nil,
            hostMode: .normal,
            requiresRepair: false,
            setupQueryError: nil,
            setupCompleted: false
        )
        XCTAssertEqual(readinessStep4, .setupIncompleteDesktopOnly)
        XCTAssertEqual(readinessStep4.stepNumber, 4)

        let profileA = RemoteHostProfile(
            id: "host-a",
            label: "Host A",
            baseURL: URL(string: "http://127.0.0.1:4101")!,
            scope: .standard
        )
        let ctxA = HostRequestContext(profile: profileA, token: "tok-a", pairedGeneration: 1, instanceId: "inst-1")
        XCTAssertTrue(ctxA.matches(profileA, token: "tok-a", pairedGeneration: 1, instanceId: "inst-1"))
        XCTAssertFalse(ctxA.matches(profileA, token: "tok-a", pairedGeneration: 2, instanceId: "inst-1"))
        XCTAssertFalse(ctxA.matches(profileA, token: "tok-a", pairedGeneration: 1, instanceId: "inst-2"))
    }
}
