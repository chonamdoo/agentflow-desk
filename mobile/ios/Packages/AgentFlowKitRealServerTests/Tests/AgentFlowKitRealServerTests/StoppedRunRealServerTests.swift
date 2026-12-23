import AgentFlowData
import AgentFlowDomain
import Foundation
import XCTest

#if os(macOS)
final class StoppedRunRealServerTests: XCTestCase {
    private func repoRoot() -> URL {
        var url = URL(fileURLWithPath: #filePath)
        for _ in 0..<7 { url.deleteLastPathComponent() }
        return url
    }

    private static func post(
        _ server: RealAfDeskServerHandle, _ path: String, _ body: [String: Any], token: String?
    ) async throws -> (Int, [String: Any]) {
        var request = URLRequest(url: server.baseURL.appendingPathComponent(path))
        request.httpMethod = "POST"
        if let token { request.setValue("Bearer \(token)", forHTTPHeaderField: "Authorization") }
        request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        request.httpBody = try JSONSerialization.data(withJSONObject: body)
        let (data, response) = try await URLSession.shared.data(for: request)
        let status = (response as? HTTPURLResponse)?.statusCode ?? 0
        return (status, (try? JSONSerialization.jsonObject(with: data) as? [String: Any]) ?? [:])
    }

    private static func sql(_ server: RealAfDeskServerHandle, _ statement: String) throws -> String {
        let process = Process()
        process.executableURL = URL(fileURLWithPath: "/usr/bin/sqlite3")
        process.arguments = ["-cmd", ".timeout 5000", server.homeDir.appendingPathComponent("agentflow.db").path, statement]
        let output = Pipe()
        process.standardOutput = output
        try process.run()
        let data = output.fileHandleForReading.readDataToEndOfFile()
        process.waitUntilExit()
        XCTAssertEqual(process.terminationStatus, 0)
        return String(decoding: data, as: UTF8.self).trimmingCharacters(in: .whitespacesAndNewlines)
    }

    private func pair(
        _ server: RealAfDeskServerHandle, scope: MobileScope, into profiles: RemoteProfileStore
    ) async throws -> RemoteHostProfile {
        let raw = scope.rawValue
        let (_, pairing) = try await Self.post(server, "/api/network/mobile-pair", ["allowLoopback": true, "scope": raw], token: server.token)
        let (status, exchange) = try await Self.post(
            server, "/api/auth/pair/exchange",
            ["code": try XCTUnwrap(pairing["code"] as? String), "scope": raw, "deviceName": "iOS stopped run", "platform": "ios"],
            token: nil
        )
        XCTAssertEqual(status, 200)
        let profile = RemoteHostProfile(id: "\(server.baseURL.absoluteString)#\(raw)", label: raw, baseURL: server.baseURL, scope: scope)
        try await profiles.saveProfile(profile, bearerToken: try XCTUnwrap(exchange["sessionToken"] as? String))
        return profile
    }

    private func cancel(_ approval: ApprovalRequest, on repository: LiveAgentFlowRepository) async throws -> ApprovalOutcome {
        try await repository.submitApprovalDecision(
            approval: approval, decision: .deny, biometricAttested: false, denialReason: nil
        )
    }

    func testAStoppedRunIsShownCancelledOnceAndStaysGone() async throws {
        guard let bin = ProcessInfo.processInfo.environment["AFDESK_SERVER_BIN"]?
            .trimmingCharacters(in: .whitespacesAndNewlines),
              FileManager.default.isExecutableFile(atPath: bin) else {
            return XCTFail("AFDESK_SERVER_BIN must point to an executable af-desk-server binary")
        }
        let server = try RealAfDeskServerHandle.start(
            serverBinPath: bin,
            migrationsDir: repoRoot().appendingPathComponent("server-rs/crates/af-desk-db/migrations", isDirectory: true)
        )
        let profiles = RemoteProfileStore(tokenStore: RealServerTokenStore())
        let repository = LiveAgentFlowRepository(
            apiClient: AgentFlowAPIClient(), profileStore: profiles, signer: RealServerStubSigner()
        )
        let surface = LiveSurfaceRepository(apiClient: AgentFlowAPIClient(), profileStore: profiles, approvals: repository)
        var caught: Error?
        do {
            _ = try await Self.post(server, "/api/setup/complete", [:], token: server.token)
            let (created, body) = try await Self.post(
                server, "/api/bots",
                ["displayName": "멈춘 봇", "role": "News", "kind": "assistant", "autonomyLevel": 1],
                token: server.token
            )
            XCTAssertLessThan(created, 300, "\(body)")
            let botId = try XCTUnwrap(((body["bot"] as? [String: Any])?["botId"] as? String) ?? (body["botId"] as? String))
            _ = try Self.sql(server, """
                INSERT INTO bot_runs (run_id, bot_id, domain, chain_id, root_principal, taint, authority_ceiling, \
                policy_epoch, state, token_budget, created_at, updated_at) VALUES ('run-stopped', '\(botId)', 'custom', \
                'chain-stopped', 'owner', 0, 2, 1, 'NEEDS_YOU', 1000, 1, 1)
                """)
            _ = try Self.sql(server, """
                INSERT INTO bot_runs (run_id, bot_id, domain, chain_id, root_principal, taint, authority_ceiling, \
                policy_epoch, state, token_budget, created_at, updated_at) VALUES ('run-recorded', '\(botId)', 'custom', \
                'chain-recorded', 'owner', 0, 2, 1, 'NEEDS_YOU', 1000, 1, 1)
                """)
            _ = try Self.sql(server, """
                INSERT INTO bot_approvals (approval_id, bot_id, run_id, action_id, action_class, payload_sha256, \
                policy_epoch, status, created_at, expires_at) VALUES ('ask-resume', '\(botId)', 'run-recorded', 'act-1', \
                'resume_run', '\(String(repeating: "a", count: 64))', 1, 'pending', 1, 9999999999999)
                """)
            let state = "SELECT state FROM bot_runs WHERE run_id = 'run-stopped'"
            let id = "needs_you:run-stopped"

            let readonly = try await pair(server, scope: .readonly, into: profiles)
            let standard = try await pair(server, scope: .standard, into: profiles)

            _ = try await profiles.selectProfile(id: readonly.id)
            let seen = try await repository.fetchPendingApprovals()
            let shown = try XCTUnwrap(seen.first { $0.id == id }, "\(seen)")
            XCTAssertEqual(shown.source, .stoppedRun)
            XCTAssertEqual(shown.botName, "멈춘 봇")
            let readonlyBoard = try await surface.fetchBoard()
            XCTAssertTrue(readonlyBoard.cards.contains { $0.origin == .approval(approvalId: id) })

            var refused = false
            do {
                refused = try await cancel(shown, on: repository).refusalCode != nil
            } catch {
                refused = true
            }
            XCTAssertTrue(refused)
            XCTAssertEqual(try Self.sql(server, state), "NEEDS_YOU")

            _ = try await profiles.selectProfile(id: standard.id)
            let listed = try await repository.fetchPendingApprovals()
            XCTAssertEqual(listed.filter { $0.runId == "run-recorded" }.map(\.id), ["ask-resume"])
            let recorded = try XCTUnwrap(listed.first { $0.id == "ask-resume" }, "\(listed)")
            XCTAssertEqual(recorded.source, .stoppedRun)
            let recordedOutcome = try await cancel(recorded, on: repository)
            XCTAssertNil(recordedOutcome.refusalCode, recordedOutcome.message)
            XCTAssertEqual(
                try Self.sql(server, "SELECT status FROM bot_approvals WHERE approval_id = 'ask-resume'"), "void"
            )
            let approval = try XCTUnwrap(listed.first { $0.id == id }, "\(listed)")
            let outcome = try await cancel(approval, on: repository)
            XCTAssertNil(outcome.refusalCode, outcome.message)
            XCTAssertTrue(outcome.acceptedByServer)
            XCTAssertEqual(try Self.sql(server, state), "CANCELLED")

            let after = try await repository.fetchPendingApprovals()
            XCTAssertFalse(after.contains { $0.id == id || $0.id == "ask-resume" })
            let afterBoard = try await surface.fetchBoard()
            XCTAssertFalse(afterBoard.cards.contains { $0.origin == .approval(approvalId: id) })

            let again = try await cancel(approval, on: repository)
            XCTAssertEqual(again.refusalCode, "needs_you_run_not_found")
        } catch {
            caught = error
        }
        for scope in [MobileScope.standard, .readonly] {
            try? await profiles.deleteProfile(id: "\(server.baseURL.absoluteString)#\(scope.rawValue)")
        }
        await server.stop()
        if let caught { throw caught }
    }
}
#endif
