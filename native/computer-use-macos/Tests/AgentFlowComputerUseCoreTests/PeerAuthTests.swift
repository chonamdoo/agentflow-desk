import Foundation
import Security
import XCTest
@testable import AgentFlowComputerUseCore

final class PeerAuthTests: XCTestCase {
    func testConstantTimeEqualsAcceptsMatchingAndRejectsMismatch() {
        let token = UUID().uuidString
        let differentLast = token.last == "0" ? "1" : "0"
        XCTAssertTrue(PeerAuth.constantTimeEquals(token, token))
        XCTAssertFalse(PeerAuth.constantTimeEquals(token, token + "x"))
        XCTAssertFalse(PeerAuth.constantTimeEquals(token, String(token.dropLast()) + differentLast))
        XCTAssertFalse(PeerAuth.constantTimeEquals("", ""))
        XCTAssertFalse(PeerAuth.constantTimeEquals("abc", ""))
    }

    func testLoadTokenTrimsWhitespaceAndRejectsEmpty() throws {
        let tempDir = FileManager.default.temporaryDirectory
            .appendingPathComponent("af-token-test-\(UUID().uuidString)")
        try FileManager.default.createDirectory(
            at: tempDir,
            withIntermediateDirectories: true,
            attributes: [.posixPermissions: 0o700]
        )
        defer { try? FileManager.default.removeItem(at: tempDir) }

        let tokenURL = tempDir.appendingPathComponent("provider.token")
        let expected = UUID().uuidString
        try "  \(expected)\n".write(to: tokenURL, atomically: true, encoding: .utf8)

        let loaded = try PeerAuth.loadToken(fromPath: tokenURL.path)
        XCTAssertEqual(loaded, expected)

        let emptyURL = tempDir.appendingPathComponent("empty.token")
        try "   \n\t ".write(to: emptyURL, atomically: true, encoding: .utf8)
        XCTAssertThrowsError(try PeerAuth.loadToken(fromPath: emptyURL.path)) { error in
            XCTAssertEqual((error as? HelperError)?.code, .invalidParams)
        }
    }

    func testSocketParentDirectoryPermissionEnforcement() throws {
        let shortId = String(UUID().uuidString.prefix(8))
        let baseDir = URL(fileURLWithPath: "/tmp/af-sd-\(shortId)")
        let secureDir = baseDir.appendingPathComponent("ok")
        let insecureDir = baseDir.appendingPathComponent("bad")

        try FileManager.default.createDirectory(
            at: secureDir,
            withIntermediateDirectories: true,
            attributes: [.posixPermissions: 0o700]
        )
        try FileManager.default.createDirectory(
            at: insecureDir,
            withIntermediateDirectories: true,
            attributes: [.posixPermissions: 0o755]
        )
        defer { try? FileManager.default.removeItem(at: baseDir) }

        let secureSocket = secureDir.appendingPathComponent("p.sock").path
        XCTAssertNoThrow(
            try UnixSocketServer.validateSocketParentDirectory(for: secureSocket)
        )

        let insecureSocket = insecureDir.appendingPathComponent("p.sock").path
        XCTAssertThrowsError(
            try UnixSocketServer.validateSocketParentDirectory(for: insecureSocket)
        ) { error in
            XCTAssertEqual((error as? HelperError)?.code, .permissionDenied)
        }

        let tooLongSocket = "/tmp/" + String(repeating: "a", count: 120) + ".sock"
        XCTAssertThrowsError(
            try UnixSocketServer.validateSocketParentDirectory(for: tooLongSocket)
        ) { error in
            XCTAssertEqual((error as? HelperError)?.code, .invalidParams)
        }
    }

    func testTeamRequirementStringValidationAndSecurityCompilation() throws {
        let validTeam = "AB12CD34EF"
        let requirementText = try XCTUnwrap(PeerAuth.teamRequirementString(for: validTeam))
        XCTAssertEqual(
            requirementText,
            #"anchor apple generic and certificate leaf[subject.OU] = "AB12CD34EF""#
        )

        var compiledRequirement: SecRequirement?
        let status = SecRequirementCreateWithString(
            requirementText as CFString,
            [],
            &compiledRequirement
        )
        XCTAssertEqual(status, errSecSuccess)
        XCTAssertNotNil(compiledRequirement)

        XCTAssertNil(PeerAuth.teamRequirementString(for: ""))
        XCTAssertNil(PeerAuth.teamRequirementString(for: #"ABC" or true"#))
        XCTAssertNil(PeerAuth.teamRequirementString(for: "TEAM-123"))
        XCTAssertNil(PeerAuth.teamRequirementString(for: "TEAM 123"))
    }
}
