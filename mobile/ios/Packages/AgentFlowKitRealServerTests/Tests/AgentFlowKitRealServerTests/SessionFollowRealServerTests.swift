@testable import AgentFlowData
@testable import AgentFlowDomain
@testable import AgentFlowFeatures
import Foundation
import XCTest

#if os(macOS)
@MainActor
final class SessionFollowRealServerTests: XCTestCase {
    private func repoRootFromTestFile() -> URL {
        URL(fileURLWithPath: #filePath)
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .deletingLastPathComponent()
    }

    private static func requestJSON(
        method: String,
        url: URL,
        token: String?,
        body: [String: Any]?
    ) async throws -> (Int, [String: Any]) {
        var req = URLRequest(url: url)
        req.httpMethod = method
        if let token {
            req.setValue("Bearer \(token)", forHTTPHeaderField: "Authorization")
        }
        if let body {
            req.setValue("application/json", forHTTPHeaderField: "Content-Type")
            req.httpBody = try JSONSerialization.data(withJSONObject: body)
        }
        let (data, response) = try await URLSession.shared.data(for: req)
        let status = (response as? HTTPURLResponse)?.statusCode ?? 0
        let obj = (try? JSONSerialization.jsonObject(with: data) as? [String: Any]) ?? [:]
        return (status, obj)
    }

    private struct Desk: Sendable {
        let baseURL: URL
        let token: String

        init(_ server: RealAfDeskServerHandle) {
            baseURL = server.baseURL
            token = server.token
        }
    }

    private func pairedToken(_ server: Desk, scope: MobileScope) async throws -> String {
        let (pairStatus, pairBody) = try await Self.requestJSON(
            method: "POST",
            url: server.baseURL.appendingPathComponent("/api/network/mobile-pair"),
            token: server.token,
            body: ["allowLoopback": true, "scope": scope.rawValue]
        )
        XCTAssertEqual(pairStatus, 200)
        let code = try XCTUnwrap(pairBody["code"] as? String)
        let (exchangeStatus, exchangeBody) = try await Self.requestJSON(
            method: "POST",
            url: server.baseURL.appendingPathComponent("/api/auth/pair/exchange"),
            token: nil,
            body: ["code": code, "scope": scope.rawValue, "deviceName": "iOS RealServer Follow", "platform": "ios"]
        )
        XCTAssertEqual(exchangeStatus, 200)
        return try XCTUnwrap(exchangeBody["sessionToken"] as? String)
    }

    private func waitForTurns(_ server: Desk, sessionId: String, count: Int) async throws {
        let limit = Date().addingTimeInterval(30)
        while Date() < limit {
            let (_, body) = try await Self.requestJSON(
                method: "GET",
                url: server.baseURL.appendingPathComponent("/api/sessions/\(sessionId)"),
                token: server.token,
                body: nil
            )
            let done = (body["turns"] as? [[String: Any]] ?? []).filter { $0["completedAt"] is String }
            if done.count >= count { return }
            try await Task.sleep(for: .milliseconds(50))
        }
        XCTFail("턴 \(count)개가 끝나지 않았습니다")
    }

    private func wait(_ message: String, _ condition: () -> Bool) async throws {
        let limit = Date().addingTimeInterval(15)
        while Date() < limit {
            if condition() { return }
            try await Task.sleep(for: .milliseconds(50))
        }
        XCTFail("기다렸지만 바뀌지 않았습니다: \(message)")
    }

    func testTodaysServerKeepsThePhoneInTheSameConversation() async throws {
        guard let rawServerBin = ProcessInfo.processInfo.environment["AFDESK_SERVER_BIN"]?
            .trimmingCharacters(in: .whitespacesAndNewlines),
              !rawServerBin.isEmpty,
              FileManager.default.isExecutableFile(atPath: rawServerBin) else {
            return XCTFail("AFDESK_SERVER_BIN must point to an executable af-desk-server binary")
        }
        let server = try RealAfDeskServerHandle.start(
            serverBinPath: rawServerBin,
            migrationsDir: repoRootFromTestFile()
                .appendingPathComponent("server-rs/crates/af-desk-db/migrations", isDirectory: true)
        )
        do {
            let (setupStatus, _) = try await Self.requestJSON(
                method: "POST",
                url: server.baseURL.appendingPathComponent("/api/setup/complete"),
                token: server.token,
                body: [:]
            )
            XCTAssertLessThan(setupStatus, 300)
            let projectDir = server.rootDir.appendingPathComponent("follow-project", isDirectory: true)
            try FileManager.default.createDirectory(at: projectDir, withIntermediateDirectories: true)
            try "# follow\n".write(to: projectDir.appendingPathComponent("README.md"), atomically: true, encoding: .utf8)
            let (_, projectBody) = try await Self.requestJSON(
                method: "POST",
                url: server.baseURL.appendingPathComponent("/api/projects"),
                token: server.token,
                body: ["source": ["type": "local", "path": projectDir.path]]
            )
            let projectId = try XCTUnwrap((projectBody["project"] as? [String: Any])?["id"] as? String)
            let (_, started) = try await Self.requestJSON(
                method: "POST",
                url: server.baseURL.appendingPathComponent("/api/sessions"),
                token: server.token,
                body: [
                    "projectId": projectId,
                    "provider": "codex",
                    "purpose": "Follow new session ios e2e",
                    "input": ["text": "첫 지시"]
                ]
            )
            let sessionId = try XCTUnwrap(started["sessionId"] as? String)
            try await waitForTurns(Desk(server), sessionId: sessionId, count: 1)

            let token = try await pairedToken(Desk(server), scope: .standard)
            let profiles = RemoteProfileStore(tokenStore: RealServerTokenStore())
            let profile = RemoteHostProfile(
                id: server.baseURL.absoluteString,
                label: "RealServerFollow",
                baseURL: server.baseURL,
                scope: .standard
            )
            try await profiles.saveProfile(profile, bearerToken: token)
            _ = try await profiles.selectProfile(id: profile.id)
            let repository = LiveAgentFlowRepository(
                apiClient: AgentFlowAPIClient(), profileStore: profiles, signer: RealServerStubSigner()
            )

            let store = AppStores.makeProjectSessionStore(projectRepo: repository)
            store.send(.open(sessionId: sessionId, projectName: "follow", cachedSession: nil))
            try await wait("열린 대화") { store.state.session != nil && !store.state.isFetching }
            store.send(.updateComposer("둘째 지시"))
            store.send(.sendMessage)
            try await wait("보낸 뒤") { !store.state.isSending }
            XCTAssertNil(store.state.errorMessage)
            XCTAssertNil(store.state.movedSession)
            XCTAssertEqual(store.state.movedToBySessionId, [:])
            XCTAssertEqual(store.state.sessionId, sessionId)
            XCTAssertEqual(store.state.composerText, "")
            try await waitForTurns(Desk(server), sessionId: sessionId, count: 2)

            let (rawStatus, rawReply) = try await Self.requestJSON(
                method: "POST",
                url: server.baseURL.appendingPathComponent("/api/sessions/\(sessionId)/messages"),
                token: token,
                body: ["input": ["text": "셋째 지시"], "whenBusy": "queue"]
            )
            XCTAssertLessThan(rawStatus, 300)
            XCTAssertEqual(rawReply["sessionId"] as? String, sessionId)
            try await waitForTurns(Desk(server), sessionId: sessionId, count: 3)

            let readonly = try await pairedToken(Desk(server), scope: .readonly)
            let (deniedStatus, _) = try await Self.requestJSON(
                method: "POST",
                url: server.baseURL.appendingPathComponent("/api/sessions/\(sessionId)/messages"),
                token: readonly,
                body: ["input": ["text": "읽기 전용"], "whenBusy": "queue"]
            )
            XCTAssertEqual(deniedStatus, 403)

            await server.stop()
        } catch {
            await server.stop()
            throw error
        }
    }
}
#endif
