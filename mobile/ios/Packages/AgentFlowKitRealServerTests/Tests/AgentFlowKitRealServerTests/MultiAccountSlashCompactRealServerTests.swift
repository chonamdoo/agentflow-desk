#if os(macOS)
@testable import AgentFlowData
import AgentFlowDomain
@testable import AgentFlowFeatures
import Foundation
import XCTest

@MainActor
final class MultiAccountSlashCompactRealServerTests: XCTestCase {
    private var scratch = URL(fileURLWithPath: NSTemporaryDirectory())

    override func setUp() async throws {
        scratch = FileManager.default.temporaryDirectory.appendingPathComponent("af-ios-s01-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: scratch, withIntermediateDirectories: true)
    }

    override func tearDown() async throws {
        try FileManager.default.removeItem(at: scratch)
    }

    private var capture: URL { scratch.appendingPathComponent("provider-input.log") }

    private func runDesk(_ body: @MainActor (LiveDesk) async throws -> Void) async throws {
        let script = """
        #!/bin/sh
        if [ "${1:-}" = "auth" ] && [ "${2:-}" = "status" ]; then
          cfg="${CLAUDE_CONFIG_DIR:-default}"
          case "$cfg" in *canary*) printf '{"loggedIn":false}\\n'; exit 0 ;; esac
          printf '{"loggedIn":true,"authMethod":"claude.ai","apiProvider":"firstParty","email":"%s@example.com","configDirectory":"%s"}\\n' "${cfg##*/}" "$cfg"
          exit 0
        fi
        if [ "${1:-}" = "--version" ]; then printf '2.1.0\\n'; exit 0; fi
        printf '%s\\n' "$*" >> "\(capture.path)"
        while IFS= read -r line || [ -n "$line" ]; do
          printf '%s\\n' "$line" >> "\(capture.path)"
          case "$line" in *'"type":"user"'*) break ;; esac
        done
        printf '{"type":"result","subtype":"success","session_id":"ios-s01-session","result":"done"}\\n'
        """
        let bin = scratch.appendingPathComponent("bin", isDirectory: true)
        try FileManager.default.createDirectory(at: bin, withIntermediateDirectories: true)
        for name in ["claude", "codex", "agy"] {
            let file = bin.appendingPathComponent(name)
            try (name == "claude" ? script : "#!/bin/sh\nexit 1\n").write(to: file, atomically: true, encoding: .utf8)
            try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: file.path)
        }
        try await LiveDesk.run(
            providerScript: script,
            extraEnvironment: ["PATH": "\(bin.path):/usr/bin:/bin:/usr/sbin:/sbin", "AFDESK_MULTI_ACCOUNT_LOGIN_AVAILABLE": "1"],
            body
        )
    }

    private func write(_ text: String, to url: URL) throws {
        try FileManager.default.createDirectory(at: url.deletingLastPathComponent(), withIntermediateDirectories: true)
        try text.write(to: url, atomically: true, encoding: .utf8)
    }

    private func makeProject(_ desk: LiveDesk) async throws -> (id: String, root: URL) {
        let root = scratch.appendingPathComponent("work", isDirectory: true)
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
        let made = try await desk.call("POST", "/api/projects", ["name": "ios-s01", "source": ["type": "local", "path": root.path]])
        return (try XCTUnwrap((made["project"] as? [String: Any])?["id"] as? String), root)
    }

    private func workspace(_ phone: PairedPhone) -> WorkspaceClient {
        WorkspaceClient(api: phone.api, profiles: phone.profiles, host: phone.profile)
    }

    private func startSession(_ phone: PairedPhone, projectId: String, prompt: String, accountId: String? = nil) async throws -> String {
        try await workspace(phone).createGeneralSession(
            projectId: projectId, prompt: prompt, attachments: [], requestId: UUID().uuidString,
            quoteRefs: [], excludeMemoryIds: [], provider: "claude", accountId: accountId, issue: nil, workKey: nil
        ).id
    }

    private func waitForIdle(_ desk: LiveDesk, _ sessionId: String) async throws {
        try await desk.wait("첫 답변이 끝남") {
            try desk.sql("SELECT COUNT(*) FROM turns WHERE session_id = '\(sessionId)' AND status = 'running';") == "0"
                && FileManager.default.fileExists(atPath: self.capture.path)
        }
    }

    func testTwoAccountsSwitchOnlyWhenTheComputerAllowsIt() async throws {
        try await runDesk { desk in
            let project = try await self.makeProject(desk)
            for (id, label, used) in [("acc-ios-1", "Work login", 20), ("acc-ios-2", "Home login", 70)] {
                try FileManager.default.createDirectory(
                    at: desk.homeDir.appendingPathComponent("profiles/\(id)"), withIntermediateDirectories: true
                )
                try await desk.call("POST", "/api/provider-accounts", [
                    "id": id, "providerKind": "claude", "label": label, "authMode": "subscription_cli",
                    "profileIsolation": "isolated_dir", "profileDir": "profiles/\(id)"
                ])
                let probed = try await desk.call("POST", "/api/provider-accounts/\(id)/probe")
                XCTAssertEqual((probed["status"] as? [String: Any])?["verificationState"] as? String, "verified", "\(probed)")
                let now = Date()
                let formatter = ISO8601DateFormatter()
                try desk.sql("""
                INSERT OR REPLACE INTO rate_limit_windows (account_id, provider, auth_generation, window_id, status, used_percent, used_percent_at, resets_at, observed_at, session_id, observation_source)
                SELECT id, provider_kind, auth_generation, 'five_hour', 'ok', \(used), '\(formatter.string(from: now))', '\(formatter.string(from: now.addingTimeInterval(7200)))', '\(formatter.string(from: now))', NULL, 'official_cli' FROM provider_accounts WHERE id = '\(id)';
                """)
            }
            @MainActor func allow(_ value: Bool) async throws {
                try await desk.call("PATCH", "/api/settings", ["mobile": ["allowConversationAccountSwitch": value]])
            }
            let phone = try await desk.pair(.standard, projectIds: [project.id])
            let accounts = LiveAccountFailoverRepository(apiClient: phone.api, profileStore: phone.profiles)

            try await allow(false)
            let closed = try await accounts.load()
            XCTAssertFalse(closed.allowConversationAccountSwitch)
            XCTAssertTrue(closed.multiAccountLoginAvailable)
            let slice = try XCTUnwrap(AccountFailoverProjection.buildSlices(snapshot: closed).first { !$0.availableAccounts.isEmpty })
            XCTAssertEqual(slice.availableAccounts.map(\.id), ["acc-ios-1", "acc-ios-2"])
            XCTAssertEqual(slice.availableAccounts.map(\.remainingPercent), [80, 30])

            try await allow(true)
            let open = try await accounts.load()
            XCTAssertTrue(open.allowConversationAccountSwitch)
            let unscoped = try await desk.pair(.standard)
            await assertRefused("프로젝트를 정하지 않은 폰의 계정 지정", codes: ["mobile_account_switch_forbidden"]) {
                _ = try await self.startSession(unscoped, projectId: project.id, prompt: "unscoped", accountId: "acc-ios-2")
            }
            let first = try await self.startSession(phone, projectId: project.id, prompt: "second login chat", accountId: "acc-ios-2")
            try await self.waitForIdle(desk, first)
            XCTAssertEqual(try desk.sql("SELECT account_id FROM sessions WHERE id = '\(first)';"), "acc-ios-2")

            let token = try await phone.profiles.boundRequestContext(for: phone.profile, requireWrite: true).token
            let moved = try await desk.call("POST", "/api/sessions/\(first)/switch-account", ["accountId": "acc-ios-1"], token: token)
            let second = try XCTUnwrap((moved["session"] as? [String: Any])?["id"] as? String)
            XCTAssertNotEqual(second, first)
            XCTAssertEqual(try desk.sql("SELECT account_id FROM sessions WHERE id = '\(second)';"), "acc-ios-1")
            XCTAssertEqual(try desk.sql("SELECT account_id FROM sessions WHERE id = '\(first)';"), "acc-ios-2")

            try await allow(false)
            await assertRefused("계정 전환을 끈 컴퓨터", codes: ["403"]) {
                do {
                    try await desk.call("POST", "/api/sessions/\(second)/switch-account", ["accountId": "acc-ios-2"], token: token)
                } catch DomainError.serverRefused(let code, let body) {
                    XCTAssertTrue(body.contains("mobile_account_switch_forbidden"), body)
                    throw DomainError.serverRefused(code: code, message: body)
                }
            }
            XCTAssertEqual(try desk.sql("SELECT account_id FROM sessions WHERE id = '\(second)';"), "acc-ios-1")

            try await allow(true)
            let restored = try await desk.call("POST", "/api/sessions/\(second)/switch-account", ["accountId": "acc-ios-2"], token: token)
            let third = try XCTUnwrap((restored["session"] as? [String: Any])?["id"] as? String)
            XCTAssertNotEqual(third, second)
            XCTAssertEqual(try desk.sql("SELECT account_id FROM sessions WHERE id = '\(third)';"), "acc-ios-2")
            XCTAssertEqual(try desk.sql("SELECT account_id FROM sessions WHERE id = '\(second)';"), "acc-ios-1")
            XCTAssertEqual(try desk.sql("SELECT account_id FROM sessions WHERE id = '\(first)';"), "acc-ios-2")

            let readOnly = try await desk.pair(.readonly, projectIds: [project.id])
            let readOnlyToken = try await readOnly.profiles.boundRequestContext(for: readOnly.profile, requireWrite: false).token
            let listed = try await desk.call("GET", "/api/provider-accounts", token: readOnlyToken)
            XCTAssertNotNil(listed["accounts"], "\(listed)")
            let writes: [(String, [String: Any])] = [
                ("/api/sessions", ["projectId": project.id, "title": "readonly chat", "accountId": "acc-ios-2"]),
                ("/api/sessions/\(third)/switch-account", ["accountId": "acc-ios-2"]),
                ("/api/sessions/\(third)/compact", ["focus": "readonly"]),
                ("/api/provider-accounts", ["id": "acc-ios-3", "providerKind": "claude", "label": "Phone", "authMode": "subscription_cli"])
            ]
            for (path, body) in writes {
                await assertRefused("보기 전용 직접 요청 \(path)", codes: ["403"]) {
                    try await desk.call("POST", path, body, token: readOnlyToken)
                }
            }
            await assertRefused("보기 전용 압축", codes: ["mobile_readonly"]) {
                try await readOnly.repository().compactSession(sessionId: third, focus: nil)
            }
            XCTAssertEqual(try desk.sql("SELECT COUNT(*) FROM sessions WHERE title = 'readonly chat';"), "0")
            XCTAssertEqual(try desk.sql("SELECT COUNT(*) FROM provider_accounts WHERE id = 'acc-ios-3';"), "0")
        }
    }

    func testSlashListFollowsTheChosenProviderOnTheRealServer() async throws {
        try await runDesk { desk in
            let project = try await self.makeProject(desk)
            func skill(_ name: String) -> String { "---\nname: \(name)\ndescription: \(name)\n---\nbody\n" }
            for (directory, name) in [(".claude/skills", "load-own"), (".agents/skills", "load-open"), (".agent-flow/skills", "load-shared")] {
                try self.write(skill(name), to: project.root.appendingPathComponent("\(directory)/\(name)/SKILL.md"))
            }
            try self.write("check\n", to: project.root.appendingPathComponent(".claude/commands/ops/project-check.md"))
            try self.write("reserved\n", to: project.root.appendingPathComponent(".claude/commands/compact.md"))
            let userHome = desk.homeDir.deletingLastPathComponent().appendingPathComponent("user-home")
            try self.write(skill("load-user"), to: userHome.appendingPathComponent(".claude/skills/load-user/SKILL.md"))

            let phone = try await desk.pair(.standard)
            let workspace = self.workspace(phone)
            let providers = try await workspace.providerDirectory()
            @MainActor func names(_ target: WorkspaceClient.ComposerDestination, _ selected: String?) async throws -> Set<ComposerDirectoryEntry> {
                let provider = UnifiedChatComposer.slashProvider(
                    target: target, selected: selected, explicit: nil, current: nil, providers: providers
                )
                return Set(try await workspace.composerEntries(for: target, slash: true, provider: provider))
            }
            let own = ComposerDirectoryEntry(name: "load-own", kind: .skill)
            let open = ComposerDirectoryEntry(name: "load-open", kind: .skill)
            let shared = ComposerDirectoryEntry(name: "load-shared", kind: .skill)
            let command = ComposerDirectoryEntry(name: "ops:project-check", kind: .command)
            let mine: Set = [own, open, shared, command]
            let before = try await names(.project(project.id), "claude-code")
            XCTAssertEqual(before.intersection(mine), [command])
            let url = desk.baseURL.appendingPathComponent("api/agent-config/skills")
                .appending(queryItems: [URLQueryItem(name: "projectId", value: project.id)])
            var request = URLRequest(url: url)
            request.setValue("Bearer \(desk.token)", forHTTPHeaderField: "Authorization")
            let (data, response) = try await URLSession.shared.data(for: request)
            XCTAssertEqual((response as? HTTPURLResponse)?.statusCode, 200)
            let config = try XCTUnwrap(JSONSerialization.jsonObject(with: data) as? [String: Any])
            let trust = try XCTUnwrap(config["projectTrust"] as? [String: Any])
            let candidates = try XCTUnwrap(trust["candidates"] as? [[String: Any]])
            let approvals = candidates.compactMap { $0["approval"] as? [String: Any] }
                .filter { ["load-own", "load-open", "load-shared"].contains($0["slug"] as? String ?? "") }
            XCTAssertEqual(approvals.count, 3)
            let version = try XCTUnwrap(trust["version"] as? Int)
            _ = try await desk.call("PATCH", "/api/settings", [
                "projects": [project.id: ["approvedSkills": approvals, "approvedSkillsVersion": version] as [String: Any]]
            ])
            for (selected, expected) in [
                ("claude-code", mine),
                ("codex", Set([own, open, shared])),
                ("antigravity", Set([own, open, shared]))
            ] {
                let listed = try await names(.project(project.id), selected)
                XCTAssertEqual(listed.intersection(mine), expected, selected)
                XCTAssertFalse(listed.contains { $0.name == "compact" }, selected)
            }
            let user = ComposerDirectoryEntry(name: "load-user", kind: .skill)
            let homeOwn = try await names(.home, "claude-code")
            let homeOther = try await names(.home, "codex")
            XCTAssertTrue(homeOwn.contains(user), "\(homeOwn)")
            XCTAssertFalse(homeOther.contains(user), "\(homeOther)")

            let session = try await self.startSession(phone, projectId: project.id, prompt: "list")
            let inSession = try await workspace.composerEntries(for: .session(session), slash: true)
            XCTAssertEqual(Set(inSession).intersection(mine), mine)
            let override = UnifiedChatComposer.slashProvider(
                target: .session(session), selected: "codex", explicit: nil, current: "claude", providers: providers
            )
            let overridden = try await workspace.composerEntries(for: .session(session), slash: true, provider: override)
            XCTAssertEqual(Set(overridden).intersection(mine), [own, open, shared])
            await assertRefused("지원하지 않는 프로바이더", codes: ["invalid_request"]) {
                _ = try await workspace.composerEntries(for: .session(session), slash: true, provider: "future-model")
            }
        }
    }

    func testCompactFocusReachesTheNextTurn() async throws {
        try await runDesk { desk in
            let project = try await self.makeProject(desk)
            let phone = try await desk.pair(.standard)
            let sessionId = try await self.startSession(phone, projectId: project.id, prompt: "첫 작업")
            try await self.waitForIdle(desk, sessionId)
            let store = AppStores.makeProjectSessionStore(projectRepo: phone.repository())
            store.send(.open(sessionId: sessionId, projectName: "ios-s01", cachedSession: nil))
            try await desk.wait("대화를 읽음") { store.state.session != nil && !store.state.isTurnInFlight }

            store.send(.updateComposer("/compact 결정-ZQ7 유지"))
            store.send(.sendMessage)
            try await desk.wait("압축 요청이 받아들여짐: \(store.state.errorMessage ?? "")") {
                store.state.compactedSessionId == sessionId
            }
            XCTAssertEqual(store.state.composerText, "")
            XCTAssertNil(store.state.errorMessage)
            XCTAssertFalse(try String(contentsOf: self.capture, encoding: .utf8).contains("결정-ZQ7"))
            try await desk.wait("압축 뒤 대화를 다시 읽음") { !store.state.isFetching && !store.state.isTurnInFlight }

            store.send(.updateComposer("다음 작업"))
            store.send(.sendMessage)
            try await desk.wait("남길 내용이 다음 답변 입력에 들어감") {
                try String(contentsOf: self.capture, encoding: .utf8).contains("결정-ZQ7 유지")
            }
        }
    }
}
#endif
