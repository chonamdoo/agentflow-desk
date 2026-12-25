@testable import AgentFlowData
import AgentFlowDomain
@testable import AgentFlowFeatures
import Foundation
import XCTest

#if os(macOS)
final class PmChoiceRealServerTests: XCTestCase {
    private func repoRootFromTestFile() -> URL {
        var url = URL(fileURLWithPath: #filePath)
        for _ in 0..<7 { url.deleteLastPathComponent() }
        return url
    }

    @MainActor
    func testTheAssignedManagerIsTheNewestCreatedPmOnARealServer() async throws {
        guard let rawServerBin = ProcessInfo.processInfo.environment["AFDESK_SERVER_BIN"]?
            .trimmingCharacters(in: .whitespacesAndNewlines),
              !rawServerBin.isEmpty,
              FileManager.default.isExecutableFile(atPath: rawServerBin) else {
            return XCTFail("AFDESK_SERVER_BIN must point to an executable af-desk-server binary")
        }
        let logFile = FileManager.default.temporaryDirectory
            .appendingPathComponent("af-ios-2799-\(UUID().uuidString).log")
        defer { try? FileManager.default.removeItem(at: logFile) }
        let server = try SessionDefaultModelRealServerTests.startIsolatedServer(
            serverBinPath: rawServerBin,
            migrationsDir: repoRootFromTestFile()
                .appendingPathComponent("server-rs/crates/af-desk-db/migrations", isDirectory: true),
            logFile: logFile
        )
        defer {
            if server.process.isRunning {
                server.process.terminate()
                server.process.waitUntilExit()
            }
            try? FileManager.default.removeItem(at: server.rootDir)
        }

        let profileStore = RemoteProfileStore(tokenStore: RealServerTokenStore())
        let profile = RemoteHostProfile(
            id: server.baseURL.absoluteString,
            label: "Real2799PmChoice",
            baseURL: server.baseURL,
            scope: .standard
        )
        try await profileStore.saveProfile(profile, bearerToken: server.token)
        _ = try await profileStore.selectProfile(id: profile.id)
        let repo = LiveAgentFlowRepository(
            apiClient: AgentFlowAPIClient(),
            profileStore: profileStore,
            signer: RealServerStubSigner()
        )

        @MainActor func post(_ path: String) async throws -> [String: Any] {
            try await SessionDefaultModelRealServerTests.postJSON(
                url: server.baseURL.appendingPathComponent(path),
                token: server.token,
                body: [:]
            )
        }
        @MainActor func talk(to sessionId: String) async throws {
            _ = try await SessionDefaultModelRealServerTests.postJSON(
                url: server.baseURL.appendingPathComponent("/api/sessions/\(sessionId)/messages"),
                token: server.token,
                body: ["text": "hello"]
            )
            try await SessionDefaultModelRealServerTests.waitUntil(description: "answer from \(sessionId)") {
                let detail = try await repo.fetchSessionDetail(sessionId: sessionId)
                return !detail.session.isActiveTurn
            }
        }

        var caughtError: Error?
        do {
            let projectDir = server.rootDir.appendingPathComponent("pm-choice", isDirectory: true)
            try FileManager.default.createDirectory(at: projectDir, withIntermediateDirectories: true)
            try "# pm\n".write(to: projectDir.appendingPathComponent("README.md"), atomically: true, encoding: .utf8)
            _ = try await post("/api/setup/complete")
            _ = try await post("/api/providers/claude/refresh-models")
            let created = try await SessionDefaultModelRealServerTests.postJSON(
                url: server.baseURL.appendingPathComponent("/api/projects"),
                token: server.token,
                body: ["source": ["type": "local", "path": projectDir.path]]
            )
            let projectId = try XCTUnwrap((created["project"] as? [String: Any])?["id"] as? String)

            @MainActor func manager() async throws -> ProjectSessionSummary {
                let projects = try await repo.fetchProjects()
                let project = try XCTUnwrap(projects.first { $0.id == projectId })
                return try XCTUnwrap(project.visibleManager(fallback: nil))
            }

            let pmPath = "/api/orchestration/projects/\(projectId)/pm"
            let first = try await post(pmPath)
            let old = try XCTUnwrap((first["session"] as? [String: Any])?["id"] as? String)
            try await talk(to: old)
            let second = try await post(pmPath + "/start-fresh")
            let new = try XCTUnwrap((second["session"] as? [String: Any])?["id"] as? String)
            XCTAssertNotEqual(old, new)
            try await talk(to: new)
            _ = try await post("/api/sessions/\(old)/unarchive")
            try await talk(to: old)

            let shown = try await manager()
            XCTAssertEqual(shown.id, new)
            XCTAssertNotNil(shown.createdAt)

            _ = try await post("/api/sessions/\(new)/archive")
            let afterArchive = try await manager()
            XCTAssertEqual(afterArchive.id, old)
        } catch {
            caughtError = error
        }
        try? await profileStore.deleteProfile(id: profile.id)
        if let caughtError { throw caughtError }
    }
}
#endif
