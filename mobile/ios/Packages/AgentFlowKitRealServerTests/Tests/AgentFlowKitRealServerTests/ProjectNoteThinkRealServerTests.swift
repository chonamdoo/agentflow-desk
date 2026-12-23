@testable import AgentFlowData
import AgentFlowDomain
@testable import AgentFlowFeatures
import Foundation
import XCTest

#if os(macOS)
@MainActor
final class ProjectNoteThinkRealServerTests: XCTestCase {
    private func repoRoot() -> URL {
        var url = URL(fileURLWithPath: #filePath)
        for _ in 0..<7 { url.deleteLastPathComponent() }
        return url
    }

    private static func call(
        _ base: URL, _ method: String, _ path: String, _ body: [String: Any]? = nil, token: String?
    ) async throws -> (Int, [String: Any]) {
        var request = URLRequest(url: base.appendingPathComponent(path))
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
        _ base: URL, admin: String, scope: MobileScope, into profiles: RemoteProfileStore
    ) async throws -> RemoteHostProfile {
        let raw = scope.rawValue
        let (_, pairing) = try await Self.call(base, "POST", "/api/network/mobile-pair", ["allowLoopback": true, "scope": raw], token: admin)
        let (status, exchange) = try await Self.call(
            base, "POST", "/api/auth/pair/exchange",
            ["code": try XCTUnwrap(pairing["code"] as? String), "scope": raw, "deviceName": "iOS memo", "platform": "ios"],
            token: nil
        )
        XCTAssertEqual(status, 200)
        let profile = RemoteHostProfile(id: "\(base.absoluteString)#\(raw)", label: raw, baseURL: base, scope: scope)
        try await profiles.saveProfile(profile, bearerToken: try XCTUnwrap(exchange["sessionToken"] as? String))
        return profile
    }

    private func sessionCount(_ base: URL, admin: String) async throws -> Int {
        let (_, snapshot) = try await Self.call(base, "GET", "/api/snapshot", token: admin)
        return (snapshot["sessions"] as? [Any])?.count ?? -1
    }

    private func connected(
        _ profile: RemoteHostProfile, on repository: LiveAgentFlowRepository
    ) -> (ConnectionStore, ProjectNotes, ProjectNotes.Editor) {
        let connection = ConnectionStore(initialState: ConnectionState(), reducer: ConnectionReducer()) { _, _ in }
        connection.send(.pairingSucceeded(profile, attemptId: 0))
        let notes = ProjectNotes()
        let workspace = repository.workspace(for: profile)
        notes.thinking.workspace = { _ in workspace }
        let scope = DirectoryScope(connection.state)
        notes.select(scope)
        return (connection, notes, notes.editor(for: "atlas", in: scope))
    }

    private func until(_ message: String, _ condition: () async throws -> Bool) async throws {
        for _ in 0..<400 {
            if try await condition() { return }
            try await Task.sleep(for: .milliseconds(50))
        }
        XCTFail("기다렸지만 바뀌지 않았습니다: \(message)")
    }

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
        let base = server.baseURL
        let admin = server.token
        let vault = server.rootDir.appendingPathComponent("phone-notes", isDirectory: true)
        let profiles = RemoteProfileStore(
            tokenStore: RealServerTokenStore(), apiClient: AgentFlowAPIClient(),
            roomOutbox: RoomOutbox(directory: server.rootDir.appendingPathComponent("phone-rooms", isDirectory: true)),
            noteVault: ProjectNoteVault(directory: vault)
        )
        let repository = LiveAgentFlowRepository(
            apiClient: AgentFlowAPIClient(), profileStore: profiles, signer: RealServerStubSigner()
        )
        var caught: Error?
        do {
            _ = try await Self.call(base, "POST", "/api/setup/complete", [:], token: admin)
            let readonly = try await pair(base, admin: admin, scope: .readonly, into: profiles)
            let standard = try await pair(base, admin: admin, scope: .standard, into: profiles)

            _ = try await profiles.selectProfile(id: readonly.id)
            let before = try await sessionCount(base, admin: admin)
            let (viewOnly, viewNotes, viewEditor) = connected(readonly, on: repository)
            viewNotes.thinking.start("보기 전용 메모", from: viewEditor, notes: viewNotes, connection: viewOnly) { _ in
                XCTFail("보기 전용에서 대화를 열면 안 됩니다")
            }
            try await until("보기 전용 실패") { viewNotes.thinking.failure(viewEditor) != nil }
            let afterReadonly = try await sessionCount(base, admin: admin)
            XCTAssertEqual(afterReadonly, before)
            XCTAssertEqual(viewNotes.value(for: "atlas", in: viewEditor.scope), "보기 전용 메모")

            _ = try await profiles.selectProfile(id: standard.id)
            let (connection, notes, editor) = connected(standard, on: repository)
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
            let (_, raw) = try await Self.call(base, "GET", "/api/sessions/\(sessionId)", token: admin)
            let session = (raw["session"] as? [String: Any]) ?? raw
            XCTAssertEqual(session["sessionMode"] as? String, "ideation", "\(session)")
            XCTAssertEqual(session["lens"] as? String, "free_brainstorm", "\(session)")
            let after = try await sessionCount(base, admin: admin)
            XCTAssertEqual(after, before + 1)

            _ = try await profiles.selectProfile(id: readonly.id)
            let seen = try await repository.fetchProjectDirectory()
            XCTAssertEqual(seen.thinkSessions.first?.id, sessionId)
            let viewed = try await repository.fetchSessionDetail(sessionId: sessionId)
            XCTAssertTrue(viewed.messages.contains { $0.content.contains("메모에서 시작한 생각") })
            let (archived, _) = try await Self.call(base, "POST", "/api/sessions/\(sessionId)/archive", [:], token: admin)
            XCTAssertEqual(archived, 200)
            let emptied = try await repository.fetchProjectDirectory()
            XCTAssertFalse(emptied.thinkSessions.contains { $0.id == sessionId })

            let kept = try await repository.workspace(for: readonly).projectNote("atlas")
            XCTAssertEqual(kept, "보기 전용 메모")
            try await profiles.deleteProfile(id: readonly.id)
            let left = try FileManager.default.subpathsOfDirectory(atPath: vault.path)
            XCTAssertFalse(left.contains(RoomDeliveryKey.routeDigest(profile: readonly)), "\(left)")
        } catch {
            caught = error
        }
        for scope in [MobileScope.standard, .readonly] {
            try? await profiles.deleteProfile(id: "\(base.absoluteString)#\(scope.rawValue)")
        }
        await server.stop()
        if let caught { throw caught }
    }
}
#endif
