import AgentFlowData
import AgentFlowDomain
import XCTest

final class ProjectInspectionTests: XCTestCase {
    func testRoleModelsAndSubscriptionDataRemainSeparate() throws {
        let payload = Data(#"{"settings":{"providers":{"pm":{"provider":"codex","model":"alpha"},"orchestrator":{"provider":"agy"}},"utilityModel":{"provider":"codex","model":"beta"}}}"#.utf8)
        let decoded = try JSONDecoder().decode(WorkspaceClient.ModelSettings.self, from: payload)
        XCTAssertEqual(decoded.roles?.orchestrator?.provider, "agy")
        XCTAssertNil(decoded.roles?.orchestrator?.model)
        XCTAssertEqual(decoded.roles?.pm?.model, "alpha")
        XCTAssertNil(decoded.utilityModel)
    }

    func testCommandCountRejectsMixedSessionsAndProjects() throws {
        let session = ProjectSessionSummary(id: "s", projectId: "p", title: "", status: "idle")
        let payload = #"{"session":{"id":"s","projectId":"p"},"items":[{"sessionId":"s","item":{"type":"command_execution"}},{"item":{"type":"message"}}]}"#
        func count(_ input: String) throws -> Int {
            let detail = try JSONDecoder().decode(SessionDetailResponseDTO.self, from: Data(input.utf8))
            return try WorkspaceClient.commandCount(detail, for: session)
        }
        XCTAssertEqual(try count(payload), 1)
        XCTAssertThrowsError(try count(payload.replacingOccurrences(of: #""p""#, with: #""other""#)))
        XCTAssertThrowsError(try count(payload.replacingOccurrences(of: #""sessionId":"s""#, with: #""sessionId":"other""#)))
    }
}
