import Foundation
import Security
import XCTest
@testable import AgentFlowComputerUseCore

final class CodeSigningTests: XCTestCase {
    private let adhocFlag = SecCodeSignatureFlags.adhoc.rawValue
    private let runtimeFlag = SecCodeSignatureFlags.runtime.rawValue
    private let linkerSignedFlag: UInt32 = 0x20000

    func testAdhocFlagClassifiesAsAdhoc() {
        XCTAssertEqual(
            CodeSigningInspector.classify(CodeSigningSnapshot(flags: adhocFlag, teamIdentifier: nil)),
            .adhoc
        )
        XCTAssertEqual(
            CodeSigningInspector.classify(
                CodeSigningSnapshot(flags: adhocFlag | linkerSignedFlag, teamIdentifier: nil)
            ),
            .adhoc
        )
    }

    func testAdhocFlagWinsOverTeamIdentifier() {
        XCTAssertEqual(
            CodeSigningInspector.classify(
                CodeSigningSnapshot(flags: adhocFlag, teamIdentifier: "ABCDE12345")
            ),
            .adhoc
        )
    }

    func testTeamSignedWithoutAdhocFlagClassifiesAsDeveloperId() {
        XCTAssertEqual(
            CodeSigningInspector.classify(
                CodeSigningSnapshot(flags: runtimeFlag, teamIdentifier: "ABCDE12345")
            ),
            .developerId
        )
        XCTAssertEqual(
            CodeSigningInspector.classify(CodeSigningSnapshot(flags: nil, teamIdentifier: "ABCDE12345")),
            .developerId
        )
    }

    func testMissingEvidenceClassifiesAsUnknown() {
        XCTAssertEqual(CodeSigningInspector.classify(nil), .unknown)
        XCTAssertEqual(
            CodeSigningInspector.classify(CodeSigningSnapshot(flags: 0, teamIdentifier: nil)),
            .unknown
        )
        XCTAssertEqual(
            CodeSigningInspector.classify(CodeSigningSnapshot(flags: runtimeFlag, teamIdentifier: "")),
            .unknown
        )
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
