#if os(macOS)
@testable import AgentFlowData
import AgentFlowDomain
import Foundation
import XCTest

final class EmptyProjectRealServerTests: XCTestCase {
    private struct CreateSessionBody: Encodable, Sendable {
        struct Input: Encodable, Sendable {
            let text: String
        }
        let projectId: String
        let role: String
        let input: Input
        let clientMessageId: String
        let requestId: String
    }

    private struct CreateSessionReceipt: Decodable, Sendable {
        struct Session: Decodable, Sendable {
            let id: String
            let projectId: String
        }
        let session: Session
    }

    func testEmptyProjectCreateOpenDuplicateReadonlyAndFirstMessage() async throws {
        try await LiveDesk.run { desk in
            let phone = try await desk.pair(.standard)
            let roPhone = try await desk.pair(.readonly)
            let spoofingPhone = try await desk.pair(.readonly, shownAs: .standard)
            let repo = phone.repository()
            let workspace = WorkspaceClient(api: phone.api, profiles: phone.profiles, host: phone.profile)
            let roWorkspace = WorkspaceClient(api: roPhone.api, profiles: roPhone.profiles, host: roPhone.profile)
            let spoofingWorkspace = WorkspaceClient(api: spoofingPhone.api, profiles: spoofingPhone.profiles, host: spoofingPhone.profile)
            let rawToken = await phone.profiles.bearerToken(for: phone.profile.id)
            let token = try XCTUnwrap(rawToken)
            try Self.installAfStub(in: desk.homeDir)

            let projectName = "nara-empty-\(UUID().uuidString.prefix(8).lowercased())"
            let created = try await workspace.createEmpty(name: projectName)
            defer { try? FileManager.default.removeItem(atPath: created.path) }
            XCTAssertFalse(created.id.isEmpty)
            XCTAssertTrue(created.path.hasSuffix("/AgentFlow/\(projectName)"))
            XCTAssertTrue(FileManager.default.fileExists(atPath: created.path))
            XCTAssertTrue(FileManager.default.fileExists(atPath: URL(fileURLWithPath: created.path).appendingPathComponent(".git").path))

            let listed = try await repo.fetchProjectsWithCapabilities()
            XCTAssertTrue(listed.projects.contains { $0.id == created.id && $0.path == created.path })

            do {
                _ = try await workspace.createEmpty(name: projectName)
                XCTFail("expected duplicate empty project refusal")
            } catch {
                XCTAssertTrue(WorkspaceClient.isProjectFolderExists(error), "unexpected error: \(error)")
            }

            let roBlockedName = "ro-blocked-\(UUID().uuidString.prefix(8).lowercased())"
            await assertRefused(
                "readonly empty project create",
                codes: ["forbidden", "mobile_readonly", "readonly_forbidden", "project_add_restricted"]
            ) {
                _ = try await roWorkspace.createEmpty(name: roBlockedName)
            }
            let spoofBlockedName = "ro-spoof-\(UUID().uuidString.prefix(8).lowercased())"
            await assertRefused(
                "spoofing readonly empty project create",
                codes: ["forbidden", "mobile_readonly", "readonly_forbidden", "project_add_restricted"]
            ) {
                _ = try await spoofingWorkspace.createEmpty(name: spoofBlockedName)
            }
            let defaultParent = URL(fileURLWithPath: created.path).deletingLastPathComponent()
            XCTAssertFalse(FileManager.default.fileExists(atPath: defaultParent.appendingPathComponent(roBlockedName).path))
            XCTAssertFalse(FileManager.default.fileExists(atPath: defaultParent.appendingPathComponent(spoofBlockedName).path))

            let reqId = "empty-msg-\(UUID().uuidString)"
            let sessionReceipt: CreateSessionReceipt = try await phone.api.post(
                baseURL: desk.baseURL,
                path: "/api/sessions",
                body: CreateSessionBody(
                    projectId: created.id,
                    role: "worker",
                    input: CreateSessionBody.Input(text: "첫 메시지"),
                    clientMessageId: reqId,
                    requestId: reqId
                ),
                bearerToken: token
            )
            XCTAssertFalse(sessionReceipt.session.id.isEmpty)
            XCTAssertEqual(sessionReceipt.session.projectId, created.id)

            let detail = try await repo.fetchSessionDetail(sessionId: sessionReceipt.session.id)
            XCTAssertEqual(detail.session.id, sessionReceipt.session.id)
            XCTAssertEqual(detail.session.projectId, created.id)
            XCTAssertTrue(detail.messages.contains { $0.content.contains("첫 메시지") || $0.rawText.contains("첫 메시지") })
        }
    }

    private static func installAfStub(in homeDir: URL) throws {
        let binDir = homeDir.appendingPathComponent("bin", isDirectory: true)
        let stateDir = homeDir.appendingPathComponent("state", isDirectory: true)
        try FileManager.default.createDirectory(at: binDir, withIntermediateDirectories: true)
        try FileManager.default.createDirectory(at: stateDir, withIntermediateDirectories: true)
        let afURL = binDir.appendingPathComponent("af")
        let rootPath = homeDir.path.replacingOccurrences(of: "'", with: "'\\''")
        let script = """
        #!/bin/sh
        set -eu
        ROOT='\(rootPath)'
        case "${1:-}" in
          host) echo 11111111-1111-4111-8111-111111111111 ;;
          state-root) printf '{"resolved":"%s/state"}\n' "$ROOT" ;;
          status)
            rows=""
            [ ! -f "$ROOT/rows" ] || rows=$(cat "$ROOT/rows")
            printf '{"schema":"af-board/1","state_root":"%s/state","projects":[%s]}\n' "$ROOT" "$rows" ;;
          project)
            [ "${2:-}" = add ] || exit 0
            name=$(basename "$3")
            [ ! -f "$ROOT/rows" ] || printf ',' >> "$ROOT/rows"
            printf '{"id":"%s","path":"%s","board":{"cards":[],"runs":[]}}' "$name" "$3" >> "$ROOT/rows"
            printf '{"project":{"id":"%s","path":"%s"}}\n' "$name" "$3" ;;
          *) echo '{"ok":true}' ;;
        esac
        """
        try Data(script.utf8).write(to: afURL)
        try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: afURL.path)
        let lockObj: [String: Any] = [
            "schema": 1,
            "af": ["path": afURL.path, "version": "0.1.0"],
        ]
        let lockData = try JSONSerialization.data(withJSONObject: lockObj)
        try lockData.write(to: homeDir.appendingPathComponent("tools.lock.json"))
    }
}
#endif
