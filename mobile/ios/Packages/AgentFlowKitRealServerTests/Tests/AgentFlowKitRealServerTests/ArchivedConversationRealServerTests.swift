#if os(macOS)
@testable import AgentFlowData
import AgentFlowDomain
import XCTest

@MainActor
final class ArchivedConversationRealServerTests: XCTestCase {
    func testAnArchivedConversationIsListedReadAndRestoredAndReadonlyIsRefused() async throws {
        try await LiveDesk.run { desk in
            let phone = try await desk.pair(.standard)
            let stale = try await desk.pair(.readonly, shownAs: .standard)
            let folder = desk.homeDir.appendingPathComponent("club", isDirectory: true)
            try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
            let made = try await desk.call("POST", "/api/projects", ["name": "독서 모임", "path": folder.path])
            let projectId = try XCTUnwrap((made["project"] as? [String: Any])?["id"] as? String ?? made["id"] as? String)
            let started = try await desk.call("POST", "/api/sessions", [
                "projectId": projectId, "cwd": folder.path, "title": "봄 모집 준비",
                "provider": "claude", "role": "agent", "autonomy": "supervised"
            ])
            let sessionId = try XCTUnwrap(
                started["sessionId"] as? String ?? (started["session"] as? [String: Any])?["id"] as? String ?? started["id"] as? String
            )
            let client = WorkspaceClient(api: phone.api, profiles: phone.profiles, host: phone.profile)
            let refused = WorkspaceClient(api: stale.api, profiles: stale.profiles, host: stale.profile)

            let live = try await phone.repository().fetchSessionDetail(sessionId: sessionId).session
            XCTAssertFalse(live.isArchived)
            _ = try await client.setArchivedOutcome(true, session: live)
            let listed = try await client.archivedSessions(projectId: projectId)
            XCTAssertEqual(listed.map(\.id), [sessionId])
            let opened = try await phone.repository().fetchSessionDetail(sessionId: sessionId).session
            XCTAssertTrue(opened.isArchived)

            await assertRefused("보기만 하는 휴대폰의 보관 해제") {
                _ = try await refused.setArchivedOutcome(false, session: opened)
            }
            let kept = try await client.archivedSessions(projectId: projectId)
            XCTAssertEqual(kept.map(\.id), [sessionId])

            let restored = try await client.setArchivedOutcome(false, session: opened)
            XCTAssertFalse(restored.session.isArchived)
            let left = try await client.archivedSessions(projectId: projectId)
            XCTAssertEqual(left.map(\.id), [])
        }
    }
}
#endif
