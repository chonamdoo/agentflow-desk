import AgentFlowData
import AgentFlowDomain
import AgentFlowFeatures
import Foundation
import XCTest

#if os(macOS)
final class SessionWorkRealServerTests: XCTestCase {
    private static let fileWritingProvider = """
    #!/bin/sh
    case "$*" in *--version*) echo "2.1.353 (Claude Code)"; exit 0 ;; esac
    if [ "$1" = "auth" ]; then echo '{"loggedIn":true,"authMethod":"oauth"}'; exit 0; fi
    case "$*" in *--input-format*) IFS= read -r first || first= ;; esac
    case "$* $first" in *--no-session-persistence*) exit 0 ;; esac
    printf '%s\\n' '{"type":"assistant","message":{"content":[{"type":"tool_use","id":"tu-1","name":"Write","input":{"file_path":"note.txt","content":"hi"}}]}}'
    printf '%s\\n' '{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"tu-1","is_error":false,"content":"ok"}]}}'
    printf '%s\\n' '{"type":"result","subtype":"success","is_error":false,"result":"done","session_id":"cl-work"}'
    """

    private func migrationsDir() -> URL {
        var root = URL(fileURLWithPath: #filePath)
        for _ in 0..<7 {
            root.deleteLastPathComponent()
        }
        return root.appendingPathComponent("server-rs/crates/af-desk-db/migrations", isDirectory: true)
    }

    private static func post(_ url: URL, token: String?, body: [String: Any]) async throws -> (Int, [String: Any]) {
        var request = URLRequest(url: url)
        request.httpMethod = "POST"
        if let token {
            request.setValue("Bearer \(token)", forHTTPHeaderField: "Authorization")
        }
        request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        request.httpBody = try JSONSerialization.data(withJSONObject: body)
        let (data, response) = try await URLSession.shared.data(for: request)
        let object = (try? JSONSerialization.jsonObject(with: data) as? [String: Any]) ?? [:]
        return ((response as? HTTPURLResponse)?.statusCode ?? 0, object)
    }

    private static func pair(baseURL: URL, ownerToken: String, scope: String) async throws -> String {
        let (pairStatus, pairBody) = try await post(
            baseURL.appendingPathComponent("/api/network/mobile-pair"),
            token: ownerToken,
            body: ["allowLoopback": true, "scope": scope]
        )
        XCTAssertEqual(pairStatus, 200)
        let (status, body) = try await post(
            baseURL.appendingPathComponent("/api/auth/pair/exchange"),
            token: nil,
            body: ["code": try XCTUnwrap(pairBody["code"] as? String), "scope": scope, "deviceName": "iOS Work E2E", "platform": "ios"]
        )
        XCTAssertEqual(status, 200)
        return try XCTUnwrap(body["sessionToken"] as? String)
    }

    private static func repository(
        _ baseURL: URL,
        token: String,
        scope: MobileScope,
        label: String
    ) async throws -> (LiveAgentFlowRepository, RemoteProfileStore, String) {
        let store = RemoteProfileStore(tokenStore: RealServerTokenStore())
        let profile = RemoteHostProfile(id: "\(label)-\(baseURL.absoluteString)", label: label, baseURL: baseURL, scope: scope)
        try await store.saveProfile(profile, bearerToken: token)
        _ = try await store.selectProfile(id: profile.id)
        let repository = LiveAgentFlowRepository(apiClient: AgentFlowAPIClient(), profileStore: store, signer: RealServerStubSigner())
        return (repository, store, profile.id)
    }

    @MainActor
    func testARealFileChangeReachesThePhoneAsOneRowAndReadonlySeesItButCannotSend() async throws {
        guard let serverBin = ProcessInfo.processInfo.environment["AFDESK_SERVER_BIN"]?
            .trimmingCharacters(in: .whitespacesAndNewlines),
              !serverBin.isEmpty,
              FileManager.default.isExecutableFile(atPath: serverBin) else {
            return XCTFail("AFDESK_SERVER_BIN must point to an executable af-desk-server binary")
        }
        let server = try RealAfDeskServerHandle.start(
            serverBinPath: serverBin,
            migrationsDir: migrationsDir(),
            providerScriptOverride: Self.fileWritingProvider
        )
        var caughtError: Error?
        do {
            _ = try await Self.post(server.baseURL.appendingPathComponent("/api/setup/complete"), token: server.token, body: [:])
            let work = server.rootDir.appendingPathComponent("work", isDirectory: true)
            try FileManager.default.createDirectory(at: work, withIntermediateDirectories: true)
            let (created, session) = try await Self.post(
                server.baseURL.appendingPathComponent("/api/sessions"),
                token: server.token,
                body: ["provider": "claude", "role": "worker", "autonomy": "supervised", "cwd": work.path, "title": "작업 표시"]
            )
            XCTAssertLessThan(created, 300)
            let sessionId = try XCTUnwrap(
                (session["sessionId"] as? String) ?? ((session["session"] as? [String: Any])?["id"] as? String)
            )
            let standardToken = try await Self.pair(baseURL: server.baseURL, ownerToken: server.token, scope: "mobile:standard")
            let readonlyToken = try await Self.pair(baseURL: server.baseURL, ownerToken: server.token, scope: "mobile:readonly")
            let (standard, standardProfiles, standardId) = try await Self.repository(server.baseURL, token: standardToken, scope: .standard, label: "std")
            let (readonly, readonlyProfiles, readonlyId) = try await Self.repository(server.baseURL, token: readonlyToken, scope: .readonly, label: "ro")

            let store = AppStores.makeProjectSessionStore(projectRepo: standard)
            store.send(.open(sessionId: sessionId, projectName: "work", cachedSession: nil))
            _ = try await standard.sendSessionMessage(sessionId: sessionId, text: "파일을 써 줘", model: nil)
            let deadline = Date().addingTimeInterval(20)
            while Date() < deadline, !store.state.messages.contains(where: { message in
                message.role == .assistant && message.work.contains { $0.summary == "note.txt" && $0.status == "적용됨" }
            }) {
                if !store.state.isFetching {
                    store.send(.refresh)
                }
                try await Task.sleep(for: .milliseconds(100))
            }
            let shown = store.state.messages.filter { !$0.work.isEmpty }
            XCTAssertEqual(shown.count, 1)
            XCTAssertEqual(shown.first?.role, .assistant)
            XCTAssertEqual(shown.first?.work.map(\.summary), [work.appendingPathComponent("note.txt").path, "note.txt"])
            XCTAssertEqual(shown.first?.work.map(\.title), ["파일 수정", "파일 수정"])
            XCTAssertEqual(shown.first?.work.map(\.status), ["완료", "적용됨"])

            let again = try await standard.fetchSessionDetail(sessionId: sessionId).messages.filter { !$0.work.isEmpty }
            XCTAssertEqual(again.map(\.id), shown.map(\.id))
            XCTAssertEqual(again.map(\.work), shown.map(\.work))
            let watched = try await readonly.fetchSessionDetail(sessionId: sessionId).messages.filter { !$0.work.isEmpty }
            XCTAssertEqual(watched.map(\.work), shown.map(\.work))
            let (refused, _) = try await Self.post(
                server.baseURL.appendingPathComponent("/api/sessions/\(sessionId)/messages"),
                token: readonlyToken,
                body: ["text": "안 됨"]
            )
            XCTAssertEqual(refused, 403)
            try? await standardProfiles.deleteProfile(id: standardId)
            try? await readonlyProfiles.deleteProfile(id: readonlyId)
        } catch {
            caughtError = error
        }
        await server.stop()
        if let caughtError { throw caughtError }
    }
}
#endif
