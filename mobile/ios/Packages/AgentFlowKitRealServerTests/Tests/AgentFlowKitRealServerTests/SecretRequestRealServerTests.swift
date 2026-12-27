#if os(macOS)
@testable import AgentFlowData
import AgentFlowDomain
@testable import AgentFlowFeatures
import Foundation
import XCTest

@MainActor
final class SecretRequestRealServerTests: XCTestCase {
    private var scratch = URL(fileURLWithPath: NSTemporaryDirectory())
    private let plaintext = "ios-real-server-plaintext-9f8e7d6c"
    private var toolLog: URL { scratch.appendingPathComponent("tool.log") }

    override func setUp() async throws {
        scratch = FileManager.default.temporaryDirectory.appendingPathComponent("af-ios-secret-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: scratch, withIntermediateDirectories: true)
    }

    override func tearDown() async throws {
        try FileManager.default.removeItem(at: scratch)
    }

    private func runDesk(_ body: @MainActor (LiveDesk) async throws -> Void) async throws {
        let call = """
        {"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"request_secret","arguments":{"label":"스토어 배포 키를 넣어 주세요","reason":"5% 배포에 필요해요.","url":"https://store.example.com/keys","timeoutMs":60000,"fields":[{"name":"key","label":"API 키","secret":true,"optional":false},{"name":"mail","label":"이메일","secret":false,"optional":true}]}}}
        """
        let script = """
        #!/bin/sh
        if [ "${1:-}" = "--version" ]; then printf '2.1.0\\n'; exit 0; fi
        if [ "${1:-}" = "auth" ]; then printf '{"loggedIn":true,"authMethod":"claude.ai","apiProvider":"firstParty"}\\n'; exit 0; fi
        config=""; previous=""
        for arg in "$@"; do
          if [ "$previous" = "--mcp-config" ] && [ -f "$arg" ] && grep -q afdesk_secret "$arg"; then config="$arg"; fi
          previous="$arg"
        done
        while IFS= read -r line || [ -n "$line" ]; do
          case "$line" in *'"type":"user"'*) break ;; esac
        done
        if [ -n "$config" ]; then
          url=$(tr -d '\\n' < "$config" | sed -E 's/.*"url" *: *"([^"]*)".*/\\1/')
          auth=$(tr -d '\\n' < "$config" | sed -E 's/.*"Authorization" *: *"([^"]*)".*/\\1/')
          /usr/bin/curl -s --max-time 60 -X POST "$url" -H "Authorization: $auth" -H 'Content-Type: application/json' \\
            -H 'Accept: application/json, text/event-stream' --data-binary @"\(scratch.path)/call.json" > "\(scratch.path)/tool.part"
          mv "\(scratch.path)/tool.part" "\(toolLog.path)"
        fi
        printf '{"type":"result","subtype":"success","session_id":"ios-secret-session","result":"done"}\\n'
        """
        try call.write(to: scratch.appendingPathComponent("call.json"), atomically: true, encoding: .utf8)
        let bin = scratch.appendingPathComponent("bin", isDirectory: true)
        try FileManager.default.createDirectory(at: bin, withIntermediateDirectories: true)
        for (name, content) in [("claude", script), ("codex", "#!/bin/sh\nexit 1\n"), ("agy", "#!/bin/sh\nexit 1\n"), ("security", "#!/bin/sh\nexit 44\n")] {
            let file = bin.appendingPathComponent(name)
            try content.write(to: file, atomically: true, encoding: .utf8)
            try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: file.path)
        }
        try await LiveDesk.run(
            providerScript: script, extraEnvironment: ["PATH": "\(bin.path):/usr/bin:/bin:/usr/sbin:/sbin"], body
        )
    }

    private func makeSession(_ desk: LiveDesk, _ name: String) async throws -> (projectId: String, sessionId: String) {
        let root = scratch.appendingPathComponent(name, isDirectory: true)
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
        let project = try await desk.call("POST", "/api/projects", ["name": name, "source": ["type": "local", "path": root.path]])
        let projectId = try XCTUnwrap((project["project"] as? [String: Any])?["id"] as? String)
        let made = try await desk.call("POST", "/api/sessions", [
            "projectId": projectId, "role": "agent", "provider": "claude", "purpose": name
        ])
        return (projectId, try XCTUnwrap(made["sessionId"] as? String))
    }

    private func seed(_ desk: LiveDesk, _ id: String, session: (projectId: String, sessionId: String), status: String = "pending", expiresIn: TimeInterval = 300) throws {
        let now = ISO8601DateFormatter().string(from: Date())
        try desk.sql("""
        INSERT INTO session_secret_requests (request_id, session_id, project_id, turn_id, label, reason, delivery, fields_json, status, card_json, surface_id, template_id, expires_at_ms, created_at, updated_at)
        VALUES ('\(id)', '\(session.sessionId)', '\(session.projectId)', 'turn-\(id)', 'API 키', '배포에 필요해요', 'secretRef', '[{"name":"key","label":"API 키","secret":true,"optional":false}]', '\(status)', '[]', 'surface-\(id)', 'af.secret.request', \(Int((Date().timeIntervalSince1970 + expiresIn) * 1000)), '\(now)', '\(now)');
        """)
    }

    private func client(_ phone: PairedPhone) -> LiveSecretRequestClient {
        LiveSecretRequestClient(api: phone.api, profileStore: phone.profiles, boundHost: phone.profile)
    }

    private func openModel(_ phone: PairedPhone, _ sessionId: String) -> SecretRequestModel {
        let model = SecretRequestModel(screenCapture: { false })
        model.open(
            SecretRequestContext(
                sessionId: sessionId, authContextKey: phone.profile.id, isReadOnly: false,
                isArchived: false, isClosed: false, blockedReason: nil
            ),
            repository: client(phone)
        )
        return model
    }

    private func raw(_ desk: LiveDesk, _ path: String) async throws -> String {
        var request = URLRequest(url: desk.baseURL.appendingPathComponent(path))
        request.setValue("Bearer \(desk.token)", forHTTPHeaderField: "Authorization")
        return String(decoding: try await URLSession.shared.data(for: request).0, as: UTF8.self)
    }

    func testAgentRequestIsSavedFromThePhoneOnlyAfterTheOwnerAllowsIt() async throws {
        try await runDesk { desk in
            let session = try await self.makeSession(desk, "ios-secret")
            let phone = try await desk.pair(.standard, projectIds: [session.projectId])
            let model = self.openModel(phone, session.sessionId)
            var received: [DeskSessionEvent] = []
            let stream = LiveDeskRoomRealtimeClient(profileStore: phone.profiles).streamSessionEvents(sessionId: session.sessionId)
            let listening = Task { @MainActor in
                for await event in stream {
                    received.append(event)
                    model.receive(event)
                }
            }
            defer { listening.cancel() }
            try await desk.wait("휴대폰이 대화를 구독함") { received.contains(.resync(sessionId: session.sessionId)) }

            try await desk.call("POST", "/api/sessions/\(session.sessionId)/messages", ["text": "deploy"])
            try await desk.wait("꺼진 설정이 카드에 보임") { model.state.lock == .settingOff && !model.state.announcedIds.isEmpty }
            XCTAssertTrue(model.state.requests.isEmpty)
            let requestId = try XCTUnwrap(model.state.announcedIds.first)
            await assertRefused("꺼 둔 설정", codes: ["owner_required"]) {
                _ = try await self.client(phone).answerSecretRequest(
                    sessionId: session.sessionId, requestId: requestId, answer: .save(SecretRequestValues(["key": self.plaintext]))
                )
            }

            try await desk.call("PATCH", "/api/settings", ["mobile": ["allowSecretRequests": true]])
            model.refresh()
            try await desk.wait("입력 칸이 열림") { model.state.acceptsInput(requestId) }
            let request = try XCTUnwrap(model.state.requests.first)
            XCTAssertEqual(request.label, "스토어 배포 키를 넣어 주세요")
            XCTAssertEqual(request.url?.absoluteString, "https://store.example.com/keys")
            XCTAssertEqual(request.fields.map(\.isSecret), [true, false])

            model.setValue(self.plaintext, requestId, "key")
            model.save(request)
            XCTAssertFalse(model.holdsPlaintext)
            try await desk.wait("저장됨") { model.state.requests.first?.status == .saved }
            try await desk.wait("저장 이벤트가 휴대폰에 도착") {
                received.contains(.secretRequestUpdated(SecretRequestUpdate(sessionId: session.sessionId, requestId: requestId, status: .saved)))
            }
            try await desk.wait("도구가 결과를 받음") { FileManager.default.fileExists(atPath: self.toolLog.path) }

            let tool = try String(contentsOf: self.toolLog, encoding: .utf8)
            XCTAssertTrue(tool.contains("secret-ref:"), tool)
            let listed = try await self.raw(desk, "/api/sessions/\(session.sessionId)/secret-requests")
            XCTAssertTrue(listed.contains(requestId))
            let detail = try await self.raw(desk, "/api/sessions/\(session.sessionId)")
            let stored = try desk.sql(".dump")
            for text in [tool, listed, detail, stored] { XCTAssertFalse(text.contains(self.plaintext)) }
        }
    }

    func testOtherPhonesAreRefusedAndEveryConflictHasItsOwnState() async throws {
        try await LiveDesk.run { desk in
            try await desk.call("PATCH", "/api/settings", ["mobile": ["allowSecretRequests": true]])
            let session = try await self.makeSession(desk, "ios-secret-a")
            let other = try await self.makeSession(desk, "ios-secret-b")
            for id in ["sr-ro", "sr-owner", "sr-twice"] { try self.seed(desk, id, session: session) }
            try self.seed(desk, "sr-stopped", session: session, status: "cancelled")
            try self.seed(desk, "sr-late", session: session, expiresIn: -1)

            let readonly = try await desk.pair(.readonly, shownAs: .standard)
            let outsider = try await desk.pair(.standard, projectIds: [other.projectId])
            for (name, phone) in [("보기 전용", readonly), ("범위 밖", outsider)] {
                await assertRefused("\(name) 읽기", codes: ["forbidden"]) {
                    _ = try await self.client(phone).fetchSecretRequests(sessionId: session.sessionId)
                }
                await assertRefused("\(name) 답", codes: ["forbidden"]) {
                    _ = try await self.client(phone).answerSecretRequest(sessionId: session.sessionId, requestId: "sr-ro", answer: .decline)
                }
            }
            XCTAssertEqual(try desk.sql("SELECT status FROM session_secret_requests WHERE request_id = 'sr-ro';"), "pending")

            let phone = try await desk.pair(.standard, projectIds: [session.projectId])
            let model = self.openModel(phone, session.sessionId)
            model.refresh()
            try await desk.wait("목록") { model.state.requests.count == 5 }
            var received: [DeskSessionEvent] = []
            let stream = LiveDeskRoomRealtimeClient(profileStore: phone.profiles).streamSessionEvents(sessionId: session.sessionId)
            let listening = Task { @MainActor in
                for await event in stream {
                    received.append(event)
                    model.receive(event)
                }
            }
            defer { listening.cancel() }
            try await desk.wait("구독") { received.contains(.resync(sessionId: session.sessionId)) }

            @MainActor func status(_ id: String) -> SecretRequestStatus? { model.state.requests.first { $0.id == id }?.status }
            model.setValue("typed", "sr-owner", "key")
            try await desk.call(
                "POST", "/api/sessions/\(session.sessionId)/secret-requests/sr-owner/answer", ["answer": ["type": "decline"]]
            )
            try await desk.wait("소유자가 거절한 상태") { status("sr-owner") == .declined }
            XCTAssertFalse(model.holdsPlaintext)

            let expected: [(String, SecretRequestFailure)] = [
                ("sr-owner", .alreadyAnswered), ("sr-stopped", .agentStopped), ("sr-late", .expired), ("sr-none", .notFound)
            ]
            for (id, failure) in expected {
                do {
                    _ = try await self.client(phone).answerSecretRequest(
                        sessionId: session.sessionId, requestId: id, answer: .save(SecretRequestValues(["key": "late"]))
                    )
                    XCTFail("서버가 받아들였습니다: \(id)")
                } catch {
                    XCTAssertEqual(SecretRequestFailure(error), failure, id)
                }
            }
            try await desk.wait("시간 초과가 도착") { status("sr-late") == .timedOut }
            model.setValue("typed", "sr-twice", "key")
            model.decline(try XCTUnwrap(model.state.requests.first { $0.id == "sr-twice" }))
            try await desk.wait("휴대폰이 거절함") { status("sr-twice") == .declined }
        }
    }
}
#endif
