import Foundation
import Security
import XCTest
@testable import AgentFlowComputerUseCore

final class CodeSigningTests: XCTestCase {
    private let adhocFlag = SecCodeSignatureFlags.adhoc.rawValue
    private let runtimeFlag = SecCodeSignatureFlags.runtime.rawValue
    private let linkerSignedFlag: UInt32 = 0x20000

    private func snapshot(
        flags: UInt32?,
        team: String?,
        developerId: Bool = false
    ) -> CodeSigningSnapshot {
        CodeSigningSnapshot(flags: flags, teamIdentifier: team, matchesDeveloperIdRequirement: developerId)
    }

    func testAdhocFlagClassifiesAsAdhoc() {
        XCTAssertEqual(CodeSigningInspector.classify(snapshot(flags: adhocFlag, team: nil)), .adhoc)
        XCTAssertEqual(
            CodeSigningInspector.classify(snapshot(flags: adhocFlag | linkerSignedFlag, team: nil)),
            .adhoc
        )
    }

    func testAdhocFlagWinsOverTeamIdentifier() {
        XCTAssertEqual(
            CodeSigningInspector.classify(snapshot(flags: adhocFlag, team: "ABCDE12345", developerId: true)),
            .adhoc
        )
    }

    func testDeveloperIdRequiresTeamAndDeveloperIdCertificateChain() {
        XCTAssertEqual(
            CodeSigningInspector.classify(snapshot(flags: runtimeFlag, team: "ABCDE12345", developerId: true)),
            .developerId
        )
        XCTAssertEqual(
            CodeSigningInspector.classify(snapshot(flags: nil, team: "ABCDE12345", developerId: true)),
            .developerId
        )
    }

    func testTeamSignedWithoutDeveloperIdChainClassifiesAsUnknown() {
        XCTAssertEqual(
            CodeSigningInspector.classify(snapshot(flags: runtimeFlag, team: "ABCDE12345", developerId: false)),
            .unknown
        )
    }

    func testMissingEvidenceClassifiesAsUnknown() {
        XCTAssertEqual(CodeSigningInspector.classify(nil), .unknown)
        XCTAssertEqual(CodeSigningInspector.classify(snapshot(flags: 0, team: nil)), .unknown)
        XCTAssertEqual(
            CodeSigningInspector.classify(snapshot(flags: runtimeFlag, team: "", developerId: true)),
            .unknown
        )
        XCTAssertEqual(CodeSigningInspector.classify(snapshot(flags: 0, team: nil, developerId: true)), .unknown)
    }

    func testRealAdhocSignatureIsReadFromDisk() throws {
        let dir = FileManager.default.temporaryDirectory
            .appendingPathComponent("af-cu-signing-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: dir) }
        let binary = dir.appendingPathComponent("adhoc-true")
        try FileManager.default.copyItem(atPath: "/usr/bin/true", toPath: binary.path)

        let codesign = Process()
        codesign.executableURL = URL(fileURLWithPath: "/usr/bin/codesign")
        codesign.arguments = ["--force", "--sign", "-", binary.path]
        codesign.standardOutput = FileHandle.nullDevice
        codesign.standardError = FileHandle.nullDevice
        try codesign.run()
        codesign.waitUntilExit()
        XCTAssertEqual(codesign.terminationStatus, 0)

        let onDisk = try XCTUnwrap(CodeSigningInspector.snapshot(atPath: binary.path))
        XCTAssertNotNil(onDisk.flags)
        XCTAssertNil(onDisk.teamIdentifier)
        XCTAssertFalse(onDisk.matchesDeveloperIdRequirement)
        XCTAssertEqual(CodeSigningInspector.classify(onDisk), .adhoc)
    }

    func testRealPlatformSignatureIsNotDeveloperId() throws {
        let platform = try XCTUnwrap(CodeSigningInspector.snapshot(atPath: "/usr/bin/true"))
        XCTAssertEqual(platform.flags.map { $0 & adhocFlag }, 0)
        XCTAssertFalse(platform.matchesDeveloperIdRequirement)
        XCTAssertEqual(CodeSigningInspector.classify(platform), .unknown)
    }

    func testCurrentProcessSnapshotReadsTheRunningExecutable() throws {
        let executablePath = try XCTUnwrap(Bundle.main.executablePath)
        let running = try XCTUnwrap(CodeSigningInspector.currentProcessSnapshot())
        let onDisk = try XCTUnwrap(CodeSigningInspector.snapshot(atPath: executablePath))
        XCTAssertNotNil(running.flags)
        XCTAssertEqual(running, onDisk)
        XCTAssertEqual(CodeSigningInspector.currentProcessSigning(), CodeSigningInspector.classify(onDisk))
    }

    private func staticCode(atPath path: String) throws -> SecStaticCode {
        var staticCode: SecStaticCode?
        XCTAssertEqual(
            SecStaticCodeCreateWithPath(URL(fileURLWithPath: path) as CFURL, [], &staticCode),
            errSecSuccess
        )
        return try XCTUnwrap(staticCode)
    }

    func testSnapshotRequestsSigningInformationAndRequiresTeamAndDeveloperIdChain() throws {
        let code = try staticCode(atPath: "/usr/bin/true")
        let runtimeFlag = self.runtimeFlag
        for (team, requirementPasses, expected) in [
            ("ABCDE12345" as String?, true, HelperSigning.developerId),
            ("ABCDE12345", false, .unknown),
            (nil, true, .unknown),
        ] {
            var requestedFlags: [SecCSFlags] = []
            var checkedRequirements: [String] = []
            let source = SigningInformationSource(
                copySigningInformation: { _, flags in
                    requestedFlags.append(flags)
                    var info: [String: Any] = [kSecCodeInfoFlags as String: NSNumber(value: runtimeFlag)]
                    if let team {
                        info[kSecCodeInfoTeamIdentifier as String] = team
                    }
                    return info
                },
                satisfiesRequirement: { _, requirementText in
                    checkedRequirements.append(requirementText)
                    return requirementPasses
                }
            )
            let snapshot = try XCTUnwrap(CodeSigningInspector.snapshot(of: code, source: source))
            XCTAssertEqual(requestedFlags.count, 1)
            XCTAssertTrue(
                requestedFlags[0].contains(SecCSFlags(rawValue: kSecCSSigningInformation)),
                "\(requestedFlags[0].rawValue)"
            )
            XCTAssertEqual(checkedRequirements, [CodeSigningInspector.developerIdRequirement])
            XCTAssertEqual(snapshot.teamIdentifier, team)
            XCTAssertEqual(snapshot.flags, runtimeFlag)
            XCTAssertEqual(CodeSigningInspector.classify(snapshot), expected, "\(String(describing: team)) \(requirementPasses)")
        }
    }

    func testDeveloperIdRequirementParsesAndSystemRequirementCheckEvaluates() throws {
        var requirement: SecRequirement?
        XCTAssertEqual(
            SecRequirementCreateWithString(CodeSigningInspector.developerIdRequirement as CFString, [], &requirement),
            errSecSuccess
        )
        XCTAssertNotNil(requirement)
        let code = try staticCode(atPath: "/usr/bin/true")
        XCTAssertTrue(SigningInformationSource.system.satisfiesRequirement(code, "anchor apple"))
        XCTAssertFalse(SigningInformationSource.system.satisfiesRequirement(code, CodeSigningInspector.developerIdRequirement))
        XCTAssertFalse(SigningInformationSource.system.satisfiesRequirement(code, "not a requirement ("))
    }

    func testPermissionsStatusCarriesInjectedSigningOnTheWire() throws {
        for (signing, wireValue) in [
            (HelperSigning.adhoc, "adhoc"),
            (HelperSigning.developerId, "developer_id"),
            (HelperSigning.unknown, "unknown"),
        ] {
            let driver = AccessibilityDriver(
                isTrustedProvider: { false },
                isSessionLockedProvider: { false },
                signingProvider: { signing }
            )
            let status = driver.permissionsStatus()
            XCTAssertEqual(status.signing, signing)
            let json = try WireCodec.encodeString(status)
            XCTAssertTrue(json.contains("\"signing\":\"\(wireValue)\""), json)
        }
    }
}
