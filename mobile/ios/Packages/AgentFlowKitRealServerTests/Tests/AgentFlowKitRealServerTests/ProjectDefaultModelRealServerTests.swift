@testable import AgentFlowData
@testable import AgentFlowDomain
@testable import AgentFlowFeatures
import Foundation
import XCTest

#if os(macOS)
final class ProjectDefaultModelRealServerTests: XCTestCase {
    private func repoRoot() -> URL {
        var url = URL(fileURLWithPath: #filePath)
        for _ in 0..<7 { url.deleteLastPathComponent() }
        return url
    }

    private static func send(
        _ server: RealAfDeskServerHandle,
        _ method: String,
        _ path: String,
        _ body: [String: Any],
        token: String?
    ) async throws -> (Int, [String: Any]) {
        var req = URLRequest(url: server.baseURL.appendingPathComponent(path))
        req.httpMethod = method
        if let token { req.setValue("Bearer \(token)", forHTTPHeaderField: "Authorization") }
        req.setValue("application/json", forHTTPHeaderField: "Content-Type")
        req.httpBody = try JSONSerialization.data(withJSONObject: body)
        let (data, response) = try await URLSession.shared.data(for: req)
        let status = (response as? HTTPURLResponse)?.statusCode ?? 0
        return (status, (try? JSONSerialization.jsonObject(with: data) as? [String: Any]) ?? [:])
    }

    private static func fakeDiscovery(in directory: URL) throws {
        let script = directory.appendingPathComponent("claude")
        try """
        #!/bin/sh
        if [ "${1:-}" = "auth" ]; then
          echo '{"loggedIn":true,"authMethod":"claude.ai","subscriptionType":"max"}'
          exit 0
        fi
        read -r _line || true
        echo '{"type":"control_response","response":{"subtype":"success","request_id":"req_1","response":{"models":[{"value":"claude-opus-4-6","resolvedModel":"claude-opus-4-6","displayName":"Claude Opus 4.6","supportedEffortLevels":["low","medium","high"]}]}}}'
        """.write(to: script, atomically: true, encoding: .utf8)
        try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: script.path)
    }

    @MainActor
    func testProjectWithoutConversationsListsModelsSavesOneAndKeepsAnUnlistedDefault() async throws {
        guard let bin = ProcessInfo.processInfo.environment["AFDESK_SERVER_BIN"]?
            .trimmingCharacters(in: .whitespacesAndNewlines),
              FileManager.default.isExecutableFile(atPath: bin) else {
            return XCTFail("AFDESK_SERVER_BIN must point to an executable af-desk-server binary")
        }
        let fixtures = FileManager.default.temporaryDirectory.appendingPathComponent("af-ios-2875-\(UUID().uuidString)", isDirectory: true)
        let projectDir = fixtures.appendingPathComponent("project", isDirectory: true)
        let discovery = fixtures.appendingPathComponent("bin", isDirectory: true)
        try FileManager.default.createDirectory(at: projectDir, withIntermediateDirectories: true)
        try FileManager.default.createDirectory(at: discovery, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: fixtures) }
        try Self.fakeDiscovery(in: discovery)

        let server = try RealAfDeskServerHandle.start(
            serverBinPath: bin,
            migrationsDir: repoRoot().appendingPathComponent("server-rs/crates/af-desk-db/migrations", isDirectory: true),
            extraEnvironment: ["AFDESK_ISOLATED_BIN_DIR": discovery.path]
        )
        let profileStore = RemoteProfileStore(tokenStore: RealServerTokenStore())
        var caught: Error?
        do {
            _ = try await Self.send(server, "POST", "/api/setup/complete", [:], token: server.token)
            let (created, createdBody) = try await Self.send(
                server, "POST", "/api/projects", ["source": ["type": "local", "path": projectDir.path]], token: server.token
            )
            XCTAssertLessThan(created, 300, "\(createdBody)")
            let projectId = try XCTUnwrap((createdBody["project"] as? [String: Any])?["id"] as? String)

            var phones: [RemoteHostProfile] = []
            var tokens: [String] = []
            for scope in [MobileScope.standard, .readonly] {
                let raw = scope.rawValue
                let (_, pair) = try await Self.send(server, "POST", "/api/network/mobile-pair", ["allowLoopback": true, "scope": raw], token: server.token)
                let (status, exchange) = try await Self.send(
                    server, "POST", "/api/auth/pair/exchange",
                    ["code": try XCTUnwrap(pair["code"] as? String), "scope": raw, "deviceName": "iOS defaults", "platform": "ios"],
                    token: nil
                )
                XCTAssertEqual(status, 200)
                let token = try XCTUnwrap(exchange["sessionToken"] as? String)
                let phone = RemoteHostProfile(id: "\(server.baseURL.absoluteString)#\(raw)", label: raw, baseURL: server.baseURL, scope: scope)
                try await profileStore.saveProfile(phone, bearerToken: token)
                phones.append(phone)
                tokens.append(token)
            }
            let repo = LiveAgentFlowRepository(apiClient: AgentFlowAPIClient(), profileStore: profileStore, signer: RealServerStubSigner())

            let (refreshRefused, _) = try await Self.send(
                server, "POST", "/api/providers/claude/refresh-models", [:], token: tokens[1]
            )
            XCTAssertEqual(refreshRefused, 403)
            _ = try await profileStore.selectProfile(id: phones[0].id)
            let client = repo.workspace(for: phones[0])
            let refreshed = try await client.refreshModels("claude")
            XCTAssertEqual(refreshed.status, "live", "\(refreshed)")
            XCTAssertTrue(refreshed.models.contains { $0.resolvedId == "claude-opus-4-6" || $0.id == "claude-opus-4-6" })
            let catalog = try await client.projectModelCatalog(conversation: nil)
            let chosen = try XCTUnwrap(catalog.choices.first { $0.model == "claude-opus-4-6" }, "catalog: \(catalog)")
            XCTAssertFalse(catalog.gaps.isEmpty)
            XCTAssertFalse(catalog.gaps.contains { $0.id == chosen.provider })

            try await client.update(projectId, change: .defaults(provider: chosen.provider, model: chosen.model, effort: "high"))
            let projects = try await repo.fetchProjectsWithCapabilities().projects
            let saved = try XCTUnwrap(projects.first { $0.id == projectId })
            XCTAssertTrue(saved.sessions.isEmpty)
            XCTAssertEqual(saved.defaultProvider, chosen.provider)
            XCTAssertEqual(saved.defaultModel, chosen.model)
            XCTAssertEqual(saved.defaultEffort, "high")

            let (patched, _) = try await Self.send(
                server, "PATCH", "/api/projects/\(projectId)",
                ["defaultProvider": "local-llm", "defaultModel": "qwen", "defaultEffort": NSNull()], token: server.token
            )
            XCTAssertEqual(patched, 200)
            let unlisted = try await client.projectModelCatalog(conversation: nil)
            XCTAssertFalse(unlisted.choices.contains { $0.provider == "local-llm" })
            let kept = try await repo.fetchProjectsWithCapabilities().projects
            XCTAssertEqual(kept.first { $0.id == projectId }?.defaultModel, "qwen")

            let (refused, _) = try await Self.send(
                server, "PATCH", "/api/projects/\(projectId)", ["defaultModel": "claude-opus-4-6"], token: tokens[1]
            )
            XCTAssertEqual(refused, 403)
            _ = try await profileStore.selectProfile(id: phones[1].id)
            let readonly = repo.workspace(for: phones[1])
            do {
                _ = try await readonly.refreshModels("claude")
                XCTFail("읽기 전용 연결에서 모델 새로 받기가 통과하면 안 됩니다.")
            } catch DomainError.serverRefused(let code, _) {
                XCTAssertEqual(code, "mobile_readonly")
            }
            let readonlyCatalog = try await readonly.projectModelCatalog(conversation: nil)
            XCTAssertEqual(readonlyCatalog.choices, catalog.choices)
            let untouched = try await repo.fetchProjectsWithCapabilities().projects
            XCTAssertEqual(untouched.first { $0.id == projectId }?.defaultModel, "qwen")
        } catch {
            caught = error
        }
        for phone in [MobileScope.standard, .readonly] {
            try? await profileStore.deleteProfile(id: "\(server.baseURL.absoluteString)#\(phone.rawValue)")
        }
        await server.stop()
        if let caught { throw caught }
    }
}
#endif
