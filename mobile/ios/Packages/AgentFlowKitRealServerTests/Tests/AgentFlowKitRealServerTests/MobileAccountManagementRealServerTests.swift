#if os(macOS)
@testable import AgentFlowData
import AgentFlowDomain
@testable import AgentFlowFeatures
import Foundation
import XCTest

@MainActor
final class MobileAccountManagementRealServerTests: XCTestCase {
    private var scratch = URL(fileURLWithPath: NSTemporaryDirectory())

    override func setUp() async throws {
        scratch = FileManager.default.temporaryDirectory.appendingPathComponent("af-ios-acc-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: scratch, withIntermediateDirectories: true)
    }

    override func tearDown() async throws {
        try FileManager.default.removeItem(at: scratch)
    }

    private var cliLog: URL { scratch.appendingPathComponent("cli.log") }
    private var holding: URL { scratch.appendingPathComponent("holding") }
    private var release: URL { scratch.appendingPathComponent("release") }
    private let claude = ProviderId("claude")

    private func runDesk(_ body: @MainActor (LiveDesk) async throws -> Void) async throws {
        let script = """
        #!/usr/bin/python3
        import http.server, json, os, sys, time
        args = sys.argv[1:]
        cfg = os.environ.get("CLAUDE_CONFIG_DIR", "")
        marker = os.path.join(cfg, ".fake-login") if cfg else ""
        def log(line):
            with open("\(cliLog.path)", "a") as handle:
                handle.write(line + "\\n")
        if args[:1] == ["--version"]:
            print("2.1.0")
        elif args[:2] == ["auth", "status"]:
            logged = not cfg or (os.path.exists(marker) and "canary" not in cfg)
            print(json.dumps({"loggedIn": logged, "authMethod": "claude.ai", "apiProvider": "firstParty",
                              "email": os.path.basename(cfg or "default") + "@example.com", "configDirectory": cfg}))
        elif args[:2] == ["auth", "logout"]:
            if marker and os.path.exists(marker):
                os.remove(marker)
        elif args[:2] == ["auth", "login"]:
            class Callback(http.server.BaseHTTPRequestHandler):
                def do_GET(self):
                    log("callback " + self.path)
                    open(marker, "w").close()
                    self.send_response(200)
                    self.send_header("Content-Length", "2")
                    self.end_headers()
                    self.wfile.write(b"ok")
                def log_message(self, *unused):
                    pass
            server = http.server.HTTPServer(("127.0.0.1", 0), Callback)
            server.timeout = 60
            print("https://claude.ai/oauth/authorize?client_id=test&redirect_uri=http%3A%2F%2Flocalhost%3A"
                  + str(server.server_port) + "%2Fcallback", flush=True)
            server.handle_request()
        else:
            text = " ".join(args)
            for line in sys.stdin:
                text += line
                if '"type":"user"' in line:
                    break
            if "HOLD_TURN_MARKER" in text:
                open("\(holding.path)", "w").close()
                while not os.path.exists("\(release.path)"):
                    time.sleep(0.05)
            print(json.dumps({"type": "result", "subtype": "success", "session_id": "ios-acc-session", "result": "done"}))
        """
        let bin = scratch.appendingPathComponent("bin", isDirectory: true)
        try FileManager.default.createDirectory(at: bin, withIntermediateDirectories: true)
        for (name, content) in [("claude", script), ("codex", "#!/bin/sh\nexit 1\n"), ("agy", "#!/bin/sh\nexit 1\n"), ("security", "#!/bin/sh\nexit 44\n")] {
            let file = bin.appendingPathComponent(name)
            try content.write(to: file, atomically: true, encoding: .utf8)
            try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: file.path)
        }
        try await LiveDesk.run(
            providerScript: script,
            extraEnvironment: ["PATH": "\(bin.path):/usr/bin:/bin:/usr/sbin:/sbin", "AFDESK_MULTI_ACCOUNT_LOGIN_AVAILABLE": "1"],
            body
        )
    }

    private func makeProject(_ desk: LiveDesk) async throws -> (id: String, root: URL) {
        let root = scratch.appendingPathComponent("work", isDirectory: true)
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
        let made = try await desk.call("POST", "/api/projects", ["name": "ios-acc", "source": ["type": "local", "path": root.path]])
        return (try XCTUnwrap((made["project"] as? [String: Any])?["id"] as? String), root)
    }

    private func management(_ phone: PairedPhone) -> LiveAccountManagementRepository {
        LiveAccountManagementRepository(apiClient: phone.api, profileStore: phone.profiles, host: phone.profile)
    }

    private func claudeAccounts(_ phone: PairedPhone) async throws -> [ProviderAccountItem] {
        let snapshot = try await LiveAccountFailoverRepository(apiClient: phone.api, profileStore: phone.profiles).load()
        return AccountFailoverProjection.buildSlices(snapshot: snapshot).first { $0.provider == claude }?.allAccounts ?? []
    }

    private func logIn(_ desk: LiveDesk, _ model: AccountManagementModel, code: String) async throws {
        XCTAssertNil(model.loginError)
        try await desk.wait("로그인 주소 도착") { model.attempt?.authorizationURL != nil }
        let url = try XCTUnwrap(model.attempt?.authorizationURL)
        XCTAssertEqual(url.host, "claude.ai")
        let redirect = try XCTUnwrap(
            URLComponents(url: url, resolvingAgainstBaseURL: false)?.queryItems?.first { $0.name == "redirect_uri" }?.value
        )
        model.pasted = "\(redirect)?code=\(code)&state=s1"
        await model.sendPasted()
        XCTAssertTrue(model.didSendCallback, model.loginError ?? "")
        try await desk.wait("로그인 성공") { model.attempt?.state == .succeeded }
        XCTAssertEqual(model.attempt?.isVerified, true)
    }

    func testPhoneLogsInAndManagesAccountsOnlyWhenTheComputerAllowsIt() async throws {
        try await runDesk { desk in
            let project = try await self.makeProject(desk)
            let phone = try await desk.pair(.standard, projectIds: [project.id])
            let repository = self.management(phone)
            let settings = LiveAccountFailoverRepository(apiClient: phone.api, profileStore: phone.profiles)

            let closed = try await settings.load()
            XCTAssertFalse(closed.allowAccountManagement)
            await assertRefused("기본값은 꺼짐", codes: ["forbidden"]) {
                _ = try await repository.addAccount(provider: self.claude, alias: "Too early")
            }

            try await desk.call("PATCH", "/api/settings", ["mobile": ["allowAccountManagement": true]])
            let open = try await settings.load()
            XCTAssertTrue(open.allowAccountManagement)

            let model = AccountManagementModel(repository: repository, pollInterval: .milliseconds(100), onChanged: {})
            await model.addAccountAndLogIn(provider: self.claude, alias: "Phone one")
            try await self.logIn(desk, model, code: "first-code")
            let first = try XCTUnwrap(model.attempt?.accountId)
            model.close()
            await model.addAccountAndLogIn(provider: self.claude, alias: "Phone two")
            try await self.logIn(desk, model, code: "second-code")
            let second = try XCTUnwrap(model.attempt?.accountId)
            model.close()
            let cli = try String(contentsOf: self.cliLog, encoding: .utf8)
            XCTAssertTrue(cli.contains("callback /callback?code=first-code&state=s1"), cli)

            let listed = try await self.claudeAccounts(phone)
            XCTAssertEqual(listed.map(\.id), [first, second])
            XCTAssertEqual(listed.map(\.displayLabel), ["Phone one", "Phone two"])
            await model.move(listed, accountId: second, by: -1)
            XCTAssertNil(model.actionError)
            let moved = try await self.claudeAccounts(phone)
            XCTAssertEqual(moved.map(\.id), [second, first])
            await model.probe(accountId: second)
            XCTAssertNil(model.actionError)

            await model.logIn(accountId: second)
            try await desk.wait("다시 로그인 대기") { model.attempt?.state == .awaitingUser }
            let abandoned = try XCTUnwrap(model.attempt?.attemptId)
            model.close()
            try await desk.wait("시트를 닫으면 컴퓨터의 로그인도 취소") {
                try await repository.loginStatus(accountId: second, attemptId: abandoned).state == .cancelled
            }

            await model.loadImpact(accountId: first)
            XCTAssertEqual(model.impact?.isBlocked, false, model.actionError ?? "")
            await model.logOut(accountId: first)
            XCTAssertNil(model.actionError)
            await model.loadImpact(accountId: first)
            XCTAssertEqual(model.impact?.isBlocked, false, model.actionError ?? "")
            let deleted = await model.delete(accountId: first)
            XCTAssertTrue(deleted, model.actionError ?? "")
            let remaining = try await self.claudeAccounts(phone)
            XCTAssertEqual(remaining.map(\.id), [second])

            let readOnly = try await desk.pair(.readonly, projectIds: [project.id])
            let token = try await readOnly.profiles.boundRequestContext(for: readOnly.profile, requireWrite: false).token
            let writes: [(String, String, [String: Any])] = [
                ("POST", "/api/provider-accounts", ["providerKind": "claude", "authMode": "subscription_cli", "profileIsolation": "isolated_dir"]),
                ("POST", "/api/provider-accounts/reorder", ["orderedIds": [second]]),
                ("POST", "/api/provider-accounts/\(second)/login-command", ["action": "start", "requestId": "ro"]),
                ("POST", "/api/provider-accounts/login-sessions/missing/callback", ["code": "ro"]),
                ("POST", "/api/provider-accounts/\(second)/logout", [:]),
                ("DELETE", "/api/provider-accounts/\(second)", [:]),
                ("GET", "/api/provider-accounts/\(second)/impact", [:]),
            ]
            for (method, path, body) in writes {
                await assertRefused("보기 전용 직접 요청 \(method) \(path)", codes: ["403"]) {
                    try await desk.call(method, path, body, token: token)
                }
            }
            await assertRefused("보기 전용은 앱에서도 보내지 않음", codes: ["mobile_readonly"]) {
                try await self.management(readOnly).deleteAccount(accountId: second)
            }

            await model.logIn(accountId: second)
            try await desk.wait("회수 전 로그인 대기") { model.attempt?.state == .awaitingUser }
            try await desk.call("PATCH", "/api/settings", ["mobile": ["allowAccountManagement": false]])
            try await desk.wait("권한을 회수하면 로그인 주소를 지움") { model.attempt == nil }
            XCTAssertNotNil(model.loginError)
            await assertRefused("다시 끄면 거절", codes: ["forbidden"]) {
                try await repository.deleteAccount(accountId: second)
            }
            let kept = try await self.claudeAccounts(phone)
            XCTAssertEqual(kept.map(\.id), [second])

            let providers = try await WorkspaceClient(api: phone.api, profiles: phone.profiles, host: phone.profile).providerDirectory()
            XCTAssertEqual(providers.entry("claude")?.supportsReadOnly, true)
            XCTAssertEqual(providers.entry("agy")?.supportsReadOnly, false)
        }
    }

    func testMessagesLeftByADisconnectedPhoneStayOnTheComputer() async throws {
        try await runDesk { desk in
            let project = try await self.makeProject(desk)
            let gone = try await desk.pair(.standard, projectIds: [project.id])
            let made = try await desk.call("POST", "/api/sessions", [
                "provider": "claude", "role": "worker", "autonomy": "supervised",
                "cwd": project.root.path, "projectId": project.id, "title": "held queue"
            ])
            let sessionId = try XCTUnwrap(made["sessionId"] as? String)
            try await desk.call("POST", "/api/sessions/\(sessionId)/messages", ["input": ["text": "HOLD_TURN_MARKER"]])
            try await desk.wait("첫 턴 실행") { FileManager.default.fileExists(atPath: self.holding.path) }
            _ = try await gone.repository().sendSessionMessage(sessionId: sessionId, text: "left by the phone")
            let devices = try await desk.call("GET", "/api/mobile/devices")
            for device in try XCTUnwrap(devices["devices"] as? [[String: Any]]) {
                try await desk.call("DELETE", "/api/mobile/devices/\(try XCTUnwrap(device["id"] as? String))")
            }

            let next = try await desk.pair(.standard)
            let repository = next.repository()
            _ = try await repository.sendSessionMessage(sessionId: sessionId, text: "queued behind it")
            let queue = try await repository.fetchSessionDetail(sessionId: sessionId).queuedMessages
            let held = try XCTUnwrap(queue.first { $0.text == "left by the phone" })
            let behind = try XCTUnwrap(queue.first { $0.text == "queued behind it" })
            XCTAssertEqual(QueuedMessageBlock.resolve(held.id, in: queue), .parked)
            XCTAssertEqual(QueuedMessageBlock.resolve(behind.id, in: queue), .behindParked)
            await assertRefused("멈춘 말은 휴대폰에서 지울 수 없음", codes: ["owner_required"]) {
                _ = try await repository.deleteQueuedMessage(sessionId: sessionId, messageId: held.id)
            }
            await assertRefused("뒤에 선 말은 먼저 보낼 수 없음", codes: ["owner_required"]) {
                _ = try await repository.sendQueuedMessageNow(sessionId: sessionId, messageId: behind.id)
            }
            let after = try await repository.deleteQueuedMessage(sessionId: sessionId, messageId: behind.id)
            XCTAssertEqual(after?.map(\.id), [held.id])
            try Data().write(to: self.release)
        }
    }
}
#endif
