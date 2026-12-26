#if os(macOS)
@testable import AgentFlowData
import AgentFlowDomain
import Foundation
import XCTest

final class EmptyProjectRealServerTests: XCTestCase {
    private struct EmptyProjectBody: Encodable, Sendable {
        let name: String
        let parentDir: String?
    }

    private struct EmptyProjectReceipt: Decodable, Sendable {
        struct Registration: Decodable, Sendable {
            struct Project: Decodable, Sendable {
                let id: String
                let path: String
            }
            let project: Project
        }
        struct ErrorDetail: Decodable, Sendable {
            let code: String?
            let message: String?
        }
        let code: Int?
        let error: ErrorDetail?
        let registration: Registration?
    }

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
            let rawToken = await phone.profiles.bearerToken(for: phone.profile.id)
            let token = try XCTUnwrap(rawToken)
            let rawSpoofingToken = await spoofingPhone.profiles.bearerToken(for: spoofingPhone.profile.id)
            let spoofingToken = try XCTUnwrap(rawSpoofingToken)
            let parentDir = desk.homeDir.appendingPathComponent("empty-projects", isDirectory: true)
            try FileManager.default.createDirectory(at: parentDir, withIntermediateDirectories: true)
            try Self.installAfStub(in: desk.homeDir)

            let projectName = "nara-empty-proj"
            let created: EmptyProjectReceipt = try await phone.api.post(
                baseURL: desk.baseURL,
                path: "/api/projects/empty",
                body: EmptyProjectBody(name: projectName, parentDir: parentDir.path),
                bearerToken: token
            )
            XCTAssertEqual(created.code, 0)
            let project = try XCTUnwrap(created.registration?.project)
            XCTAssertFalse(project.id.isEmpty)
            XCTAssertTrue(FileManager.default.fileExists(atPath: project.path))
            XCTAssertTrue(FileManager.default.fileExists(atPath: URL(fileURLWithPath: project.path).appendingPathComponent(".git").path))

            let listed = try await repo.fetchProjectsWithCapabilities()
            XCTAssertTrue(listed.projects.contains { $0.id == project.id && $0.path == project.path })

            do {
                let duplicate: EmptyProjectReceipt = try await phone.api.post(
                    baseURL: desk.baseURL,
                    path: "/api/projects/empty",
                    body: EmptyProjectBody(name: projectName, parentDir: parentDir.path),
                    bearerToken: token
                )
                XCTAssertNotEqual(duplicate.code, 0)
                XCTAssertEqual(duplicate.error?.code, "project_folder_exists")
            } catch DomainError.serverRefused(let code, _) {
                XCTAssertEqual(code, "project_folder_exists")
            }

            let rawRoToken = await roPhone.profiles.bearerToken(for: roPhone.profile.id)
            let roToken = try XCTUnwrap(rawRoToken)
            await assertRefused(
                "readonly empty project create",
                codes: ["forbidden", "mobile_readonly", "readonly_forbidden", "project_add_restricted"]
            ) {
                let _: EmptyProjectReceipt = try await roPhone.api.post(
                    baseURL: desk.baseURL,
                    path: "/api/projects/empty",
                    body: EmptyProjectBody(name: "ro-blocked", parentDir: parentDir.path),
                    bearerToken: roToken
                )
            }
            await assertRefused(
                "spoofing readonly empty project create",
                codes: ["forbidden", "mobile_readonly", "readonly_forbidden", "project_add_restricted"]
            ) {
                let _: EmptyProjectReceipt = try await spoofingPhone.api.post(
                    baseURL: desk.baseURL,
                    path: "/api/projects/empty",
                    body: EmptyProjectBody(name: "ro-spoof-blocked", parentDir: parentDir.path),
                    bearerToken: spoofingToken
                )
            }
            XCTAssertFalse(FileManager.default.fileExists(atPath: parentDir.appendingPathComponent("ro-blocked").path))
            XCTAssertFalse(FileManager.default.fileExists(atPath: parentDir.appendingPathComponent("ro-spoof-blocked").path))

            let reqId = "empty-msg-\(UUID().uuidString)"
            let sessionReceipt: CreateSessionReceipt = try await phone.api.post(
                baseURL: desk.baseURL,
                path: "/api/sessions",
                body: CreateSessionBody(
                    projectId: project.id,
                    role: "worker",
                    input: CreateSessionBody.Input(text: "첫 메시지"),
                    clientMessageId: reqId,
                    requestId: reqId
                ),
                bearerToken: token
            )
            XCTAssertFalse(sessionReceipt.session.id.isEmpty)
            XCTAssertEqual(sessionReceipt.session.projectId, project.id)

            let detail = try await repo.fetchSessionDetail(sessionId: sessionReceipt.session.id)
            XCTAssertEqual(detail.session.id, sessionReceipt.session.id)
            XCTAssertEqual(detail.session.projectId, project.id)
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
