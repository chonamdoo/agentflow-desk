@testable import AgentFlowData
import AgentFlowDomain
@testable import AgentFlowFeatures
import Foundation
import XCTest

#if os(macOS)
final class ProjectNoteThinkRealServerTests: XCTestCase {
    private func repoRoot() -> URL {
        var url = URL(fileURLWithPath: #filePath)
        for _ in 0..<7 { url.deleteLastPathComponent() }
        return url
    }

    private static func call(
        _ server: RealAfDeskServerHandle, _ method: String, _ path: String, _ body: [String: Any]? = nil, token: String?
    ) async throws -> (Int, [String: Any]) {
        var request = URLRequest(url: server.baseURL.appendingPathComponent(path))
        request.httpMethod = method
        if let token { request.setValue("Bearer \(token)", forHTTPHeaderField: "Authorization") }
        if let body {
            request.setValue("application/json", forHTTPHeaderField: "Content-Type")
            request.httpBody = try JSONSerialization.data(withJSONObject: body)
        }
        let (data, response) = try await URLSession.shared.data(for: request)
        let status = (response as? HTTPURLResponse)?.statusCode ?? 0
        return (status, (try? JSONSerialization.jsonObject(with: data) as? [String: Any]) ?? [:])
    }

    private func pair(
        _ server: RealAfDeskServerHandle, scope: MobileScope, into profiles: RemoteProfileStore
    ) async throws -> RemoteHostProfile {
        let raw = scope.rawValue
        let (_, pairing) = try await Self.call(server, "POST", "/api/network/mobile-pair", ["allowLoopback": true, "scope": raw], token: server.token)
        let (status, exchange) = try await Self.call(
            server, "POST", "/api/auth/pair/exchange",
            ["code": try XCTUnwrap(pairing["code"] as? String), "scope": raw, "deviceName": "iOS memo", "platform": "ios"],
            token: nil
        )
        XCTAssertEqual(status, 200)
        let profile = RemoteHostProfile(id: "\(server.baseURL.absoluteString)#\(raw)", label: raw, baseURL: server.baseURL, scope: scope)
        try await profiles.saveProfile(profile, bearerToken: try XCTUnwrap(exchange["sessionToken"] as? String))
        return profile
    }

    private func sessionCount(_ server: RealAfDeskServerHandle) async throws -> Int {
        let (_, snapshot) = try await Self.call(server, "GET", "/api/snapshot", token: server.token)
        return (snapshot["sessions"] as? [Any])?.count ?? -1
    }

    @MainActor
    private func connected(
        _ profile: RemoteHostProfile, on repository: LiveAgentFlowRepository, vault: URL
    ) -> (ConnectionStore, ProjectNotes, ProjectNotes.Editor) {
        let connection = ConnectionStore(initialState: ConnectionState(), reducer: ConnectionReducer()) { _, _ in }
        connection.send(.pairingSucceeded(profile, attemptId: 0))
        let notes = ProjectNotes(vault: vault)
        let workspace = repository.workspace(for: profile)
        notes.thinking.workspace = { _ in workspace }
        let scope = DirectoryScope(connection.state)
        notes.select(scope)
        return (connection, notes, notes.editor(for: "atlas", in: scope))
    }

    @MainActor
    private func until(_ message: String, _ condition: () async throws -> Bool) async throws {
        for _ in 0..<400 {
            if try await condition() { return }
            try await Task.sleep(for: .milliseconds(50))
        }
        XCTFail("기다렸지만 바뀌지 않았습니다: \(message)")
    }

    @MainActor
    func testAMemoStartsAThinkingConversationThatAnswers() async throws {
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
        let vault = server.rootDir.appendingPathComponent("phone-notes", isDirectory: true)
        var caught: Error?
        do {
            _ = try await Self.call(server, "POST", "/api/setup/complete", [:], token: server.token)
            let readonly = try await pair(server, scope: .readonly, into: profiles)
            let standard = try await pair(server, scope: .standard, into: profiles)

            _ = try await profiles.selectProfile(id: readonly.id)
            let before = try await sessionCount(server)
            let (viewOnly, viewNotes, viewEditor) = connected(readonly, on: repository, vault: vault)
            viewNotes.thinking.start("보기 전용 메모", from: viewEditor, notes: viewNotes, connection: viewOnly) { _ in
                XCTFail("보기 전용에서 대화를 열면 안 됩니다")
            }
            try await until("보기 전용 실패") { viewNotes.thinking.failure(viewEditor) != nil }
            let afterReadonly = try await sessionCount(server)
            XCTAssertEqual(afterReadonly, before)
            XCTAssertEqual(viewNotes.value(for: "atlas", in: viewEditor.scope), "보기 전용 메모")

            _ = try await profiles.selectProfile(id: standard.id)
            let (connection, notes, editor) = connected(standard, on: repository, vault: vault)
            var opened: [String] = []
            notes.thinking.start("메모에서 시작한 생각", from: editor, notes: notes, connection: connection) { opened.append($0) }
            try await until("대화가 열림") { !opened.isEmpty || notes.thinking.failure(editor) != nil }
            XCTAssertNil(notes.thinking.failure(editor))
            let sessionId = try XCTUnwrap(opened.first)
            XCTAssertEqual(notes.value(for: "atlas", in: editor.scope), "")

            try await until("모델이 답함") {
                let detail = try await repository.fetchSessionDetail(sessionId: sessionId)
                return detail.messages.contains { $0.content.contains("SEED_COMPLETED") }
            }
            let detail = try await repository.fetchSessionDetail(sessionId: sessionId)
            XCTAssertTrue(detail.messages.contains { $0.content.contains("메모에서 시작한 생각") })
            let (_, raw) = try await Self.call(server, "GET", "/api/sessions/\(sessionId)", token: server.token)
            let session = (raw["session"] as? [String: Any]) ?? raw
            XCTAssertEqual(session["sessionMode"] as? String, "ideation", "\(session)")
            XCTAssertEqual(session["lens"] as? String, "free_brainstorm", "\(session)")
            let after = try await sessionCount(server)
            XCTAssertEqual(after, before + 1)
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
