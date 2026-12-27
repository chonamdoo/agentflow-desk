#if os(macOS)
@testable import AgentFlowData
import AgentFlowDomain
import Foundation
import XCTest

@MainActor
final class IosCloseoutRealServerTests: XCTestCase {
    func testCompositionsConflictAndReadonlyRefusalsAndSessionDetailAgainstRealServer() async throws {
        try await LiveDesk.run { desk in
            let tempRoot = FileManager.default.temporaryDirectory
                .appendingPathComponent("af-ios-closeout-\(UUID().uuidString)", isDirectory: true)
            try FileManager.default.createDirectory(at: tempRoot, withIntermediateDirectories: true)
            defer { try? FileManager.default.removeItem(at: tempRoot) }

            let createdProject = try await desk.call("POST", "/api/projects", [
                "name": "ios-closeout",
                "path": tempRoot.path
            ])
            let projectId = try XCTUnwrap(
                (createdProject["project"] as? [String: Any])?["id"] as? String
                    ?? createdProject["id"] as? String
            )

            let createdSession = try await desk.call("POST", "/api/sessions", [
                "projectId": projectId,
                "title": "closeout-session"
            ])
            let sessionId = try XCTUnwrap(
                (createdSession["session"] as? [String: Any])?["id"] as? String
                    ?? createdSession["id"] as? String
            )

            let standard = try await desk.pair(.standard)
            let readonly = try await desk.pair(.readonly)

            let standardWorkspace = WorkspaceClient(api: standard.api, profiles: standard.profiles, host: standard.profile)
            let compClient = standardWorkspace.workflowCompositionClient()

            let list = try await compClient.list(projectId: projectId)
            XCTAssertFalse(list.builtins.isEmpty)
            let firstBuiltin = try XCTUnwrap(list.builtins.first)
            XCTAssertFalse(firstBuiltin.effectiveSelector.isEmpty)
            XCTAssertTrue(firstBuiltin.isBuiltin)

            let detail = try await standard.repository().fetchSessionDetail(sessionId: sessionId)
            XCTAssertEqual(detail.session.id, sessionId)

            let archived = try await standardWorkspace.setArchivedOutcome(
                true,
                session: detail.session
            )
            XCTAssertTrue(archived.session.isArchived)

            let roWorkspace = WorkspaceClient(api: readonly.api, profiles: readonly.profiles, host: readonly.profile)
            do {
                _ = try await roWorkspace.commitSessionGit(
                    sessionId: sessionId,
                    request: SessionGitCommitRequest(message: "should fail")
                )
                XCTFail("readonly commit must fail")
            } catch DomainError.actionForbiddenOnMobile {
            } catch DomainError.serverRefused(let code, _) {
                XCTAssertTrue(["403", "forbidden", "mobile_readonly", "readonly_forbidden"].contains(code.lowercased()))
            }

            let roCompClient = roWorkspace.workflowCompositionClient()
            do {
                _ = try await roCompClient.save(
                    projectId: projectId,
                    id: "ro-flow",
                    yaml: "version: 2\n",
                    expectedSha256: nil
                )
                XCTFail("readonly save must fail")
            } catch DomainError.actionForbiddenOnMobile {
            } catch DomainError.serverRefused(let code, _) {
                XCTAssertTrue(["403", "forbidden", "mobile_readonly", "readonly_forbidden"].contains(code.lowercased()))
            }

            let compDir = tempRoot
                .appendingPathComponent(".agent-flow", isDirectory: true)
                .appendingPathComponent("compositions", isDirectory: true)
            try FileManager.default.createDirectory(at: compDir, withIntermediateDirectories: true)
            try Data("version: 2\n".utf8).write(to: compDir.appendingPathComponent("existing-flow.yaml"))

            var conflictStatus = 0
            var conflictCode = ""
            var putReq = URLRequest(url: desk.baseURL.appendingPathComponent("/api/af/compositions/existing-flow"))
            putReq.httpMethod = "PUT"
            putReq.setValue("Bearer \(desk.token)", forHTTPHeaderField: "Authorization")
            putReq.setValue("application/json", forHTTPHeaderField: "Content-Type")
            putReq.httpBody = try JSONSerialization.data(withJSONObject: [
                "project": projectId,
                "yaml": "version: 2\n",
                "expectedSha256": NSNull()
            ])
            let (putData, resp) = try await URLSession.shared.data(for: putReq)
            conflictStatus = (resp as? HTTPURLResponse)?.statusCode ?? 0
            if let obj = try? JSONSerialization.jsonObject(with: putData) as? [String: Any],
               let err = obj["error"] as? [String: Any],
               let code = err["code"] as? String {
                conflictCode = code
            }
            XCTAssertEqual(conflictStatus, 409)
            XCTAssertEqual(conflictCode, "composition_conflict")

            do {
                _ = try await compClient.save(
                    projectId: projectId,
                    id: "existing-flow",
                    yaml: "version: 2\n",
                    expectedSha256: nil
                )
                XCTFail("creating over existing file with expectedSha256: null must fail with 409")
            } catch DomainError.serverRefused(let code, _) {
                XCTAssertEqual(code, "composition_conflict")
            }

            let ghLinks = try await standardWorkspace.fetchSessionGitHubLinks(sessionId: sessionId, projectId: projectId)
            XCTAssertNil(ghLinks.linkedPr)
            let projectPrs = try await standardWorkspace.fetchProjectGitHubPrs(projectId: projectId)
            XCTAssertTrue(projectPrs.isEmpty)
        }
    }
}
#endif
