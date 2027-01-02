#if os(macOS)
@testable import AgentFlowData
import AgentFlowDomain
@testable import AgentFlowFeatures
import Foundation
import XCTest

@MainActor
final class OwnerAutoRotateRealServerTests: XCTestCase {
    private var scratch = URL(fileURLWithPath: NSTemporaryDirectory())
    private let claude = ProviderId("claude")

    override func setUp() async throws {
        scratch = FileManager.default.temporaryDirectory.appendingPathComponent("af-ios-rotate-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: scratch, withIntermediateDirectories: true)
    }

    override func tearDown() async throws {
        try FileManager.default.removeItem(at: scratch)
    }

    private func runDesk(_ body: @MainActor (LiveDesk) async throws -> Void) async throws {
        let script = """
        #!/bin/sh
        if [ "${1:-}" = "--version" ]; then printf '2.1.0\\n'; exit 0; fi
        if [ "${1:-}" = "auth" ]; then printf '{"loggedIn":true,"authMethod":"claude.ai","apiProvider":"firstParty"}\\n'; exit 0; fi
        account=$(basename "${CLAUDE_CONFIG_DIR:-default}")
        while IFS= read -r line || [ -n "$line" ]; do
          case "$line" in *'"type":"user"'*) break ;; esac
        done
        printf '%s\\n' "$account" >> "\(scratch.path)/turns.log"
        if [ "$account" = "acc-work" ]; then
          printf '{"type":"result","is_error":true,"result":"You have hit your limit · resets 2099-01-01T00:00:00Z"}\\n'
          exit 0
        fi
        printf '{"type":"result","subtype":"success","session_id":"ios-rotate-session","result":"done"}\\n'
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

    private func addAccounts(_ desk: LiveDesk) async throws {
        for (id, label) in [("acc-work", "업무 계정"), ("acc-spare", "예비 계정")] {
            try FileManager.default.createDirectory(
                at: desk.homeDir.appendingPathComponent("profiles/\(id)"), withIntermediateDirectories: true
            )
            try await desk.call("POST", "/api/provider-accounts", [
                "id": id, "providerKind": "claude", "label": label, "authMode": "subscription_cli",
                "profileIsolation": "isolated_dir", "profileDir": "profiles/\(id)"
            ])
        }
    }

    private func seedProbes(_ desk: LiveDesk, workFailure: String? = nil) throws {
        var probes: [String: [String: Any]] = [:]
        for id in ["acc-work", "acc-spare"] {
            probes[id] = [
                "authState": "ready", "lastCheckedAt": "2026-12-28T00:00:00Z", "verificationState": "verified",
                "isolationStatus": "isolated_verified", "authGeneration": 1, "identitySource": "official_cli",
                "identitySubject": id, "boundSubject": id, "identityOrg": "org-\(id)", "boundOrg": "org-\(id)"
            ]
        }
        probes["acc-work"]?["failureClass"] = workFailure
        let file = desk.homeDir.appendingPathComponent("provider-account-probes.json")
        try JSONSerialization.data(withJSONObject: probes).write(to: file, options: .atomic)
        try FileManager.default.setAttributes([.posixPermissions: 0o600], ofItemAtPath: file.path)
    }

    private func seedWindow(_ desk: LiveDesk, account: String, window: String, status: String, used: Int, resetsAt: Date) throws {
        let formatter = ISO8601DateFormatter()
        let now = formatter.string(from: Date())
        try desk.sql("""
        INSERT OR REPLACE INTO rate_limit_windows (account_id, provider, auth_generation, window_id, status, used_percent, used_percent_at, resets_at, observed_at, session_id, observation_source)
        SELECT id, provider_kind, auth_generation, '\(window)', '\(status)', \(used), '\(now)', '\(formatter.string(from: resetsAt))', '\(now)', NULL, 'official_cli' FROM provider_accounts WHERE id = '\(account)';
        """)
    }

    private func patch(_ provider: String, _ policy: [String: Any]) -> [String: Any] {
        ["providers": ["accountFailover": [provider: policy]]]
    }

    private func status(_ desk: LiveDesk, _ method: String, token: String, body: [String: Any]) async throws -> (Int, String?) {
        var request = URLRequest(url: desk.baseURL.appendingPathComponent("/api/settings"))
        request.httpMethod = method
        request.setValue("Bearer \(token)", forHTTPHeaderField: "Authorization")
        request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        request.httpBody = try JSONSerialization.data(withJSONObject: body)
        let (data, response) = try await URLSession.shared.data(for: request)
        let json = try JSONSerialization.jsonObject(with: data) as? [String: Any]
        return ((response as? HTTPURLResponse)?.statusCode ?? 0, (json?["error"] as? [String: Any])?["code"] as? String)
    }

    func testPhoneReadsTheOwnerPolicyButCannotChangeIt() async throws {
        try await LiveDesk.run { desk in
            let list = try await desk.call("GET", "/api/provider-accounts")
            let served = try XCTUnwrap(list["accountCapabilitiesByProvider"] as? [String: [String: Any]])
            let gates = ["officialLogin", "identityVerification", "isolatedMultiProfile"]
            let capable = served.filter { entry in gates.allSatisfy { entry.value[$0] as? Bool == true } }.keys.sorted()
            let wire = try XCTUnwrap(capable.first)
            let provider = ProviderId(wire)

            for scope in [MobileScope.standard, .readonly] {
                let phone = try await desk.pair(scope)
                let repository = LiveAccountFailoverRepository(apiClient: phone.api, profileStore: phone.profiles)
                func slices() async throws -> [ProviderFailoverSlice] {
                    let snapshot = try await repository.load()
                    XCTAssertEqual(
                        snapshot.accountCapabilitiesByProvider.filter(\.value.supportsMultiAccount).keys.map(\.wire).sorted(),
                        capable
                    )
                    return AccountFailoverProjection.buildSlices(snapshot: snapshot)
                }

                let initial = try await slices()
                XCTAssertEqual(
                    initial.filter { $0.rotationPolicy != nil }.map(\.provider.wire).sorted(),
                    initial.map(\.provider.wire).filter(capable.contains).sorted()
                )
                XCTAssertFalse(initial.contains(where: \.ownerAutoRotate))

                try await desk.call("PATCH", "/api/settings", self.patch(wire, ["ownerAutoRotate": true, "proactiveSwitchRemainingPct": 15]))
                let on = try await slices()
                XCTAssertEqual(on.filter(\.ownerAutoRotate).map(\.provider), [provider])
                XCTAssertEqual(on.first { $0.provider == provider }?.rotationPolicy?.proactiveSwitchRemainingPct, 15)

                let token = try await phone.profiles.activeRequestContext().token
                let refused = try await self.status(
                    desk, "PATCH", token: try XCTUnwrap(token), body: self.patch(wire, ["ownerAutoRotate": false])
                )
                XCTAssertEqual(refused.0, 403)
                XCTAssertEqual(refused.1, scope == .standard ? "owner_required" : "forbidden")
                let unchanged = try await slices()
                XCTAssertEqual(unchanged, on)

                try await desk.call("PATCH", "/api/settings", self.patch(wire, ["ownerAutoRotate": false, "proactiveSwitchRemainingPct": NSNull()]))
                let off = try await slices()
                XCTAssertEqual(off.first { $0.provider == provider }?.rotationPolicy, ProviderFailoverPolicyData())
            }
        }
    }

    func testStoppedPaymentAndLimitedWindowReachThePhone() async throws {
        try await runDesk { desk in
            try await self.addAccounts(desk)
            try self.seedProbes(desk)
            let phone = try await desk.pair(.standard)
            let repository = LiveAccountFailoverRepository(apiClient: phone.api, profileStore: phone.profiles)
            let reducer = AccountFailoverReducer()
            var state = AccountFailoverState()
            @MainActor func reload() async throws -> ProviderFailoverSlice {
                let loading = reducer.reduce(state: state, intent: .load).state
                let loaded = try await repository.load()
                state = reducer.reduce(
                    state: loading, intent: .loaded(loaded, generation: loading.loadGeneration, startEpoch: loading.policyEpoch)
                ).state
                return try XCTUnwrap(state.settingsSlice.slices.first { $0.provider == self.claude })
            }
            func item(_ id: String, in slice: ProviderFailoverSlice) throws -> ProviderAccountItem {
                try XCTUnwrap(slice.allAccounts.first { $0.id == id })
            }

            try await desk.call("PATCH", "/api/settings", ["mobile": ["allowConversationAccountSwitch": true]])
            let healthy = try await reload()
            XCTAssertFalse(try item("acc-work", in: healthy).isBillingInactive)
            state = reducer.reduce(state: state, intent: .selectConversationAccount(provider: self.claude, accountId: "acc-work")).state
            XCTAssertEqual(state.settingsSlice.selectedNewChatAccounts, [self.claude: "acc-work"])

            try self.seedProbes(desk, workFailure: "billing_inactive")
            let stopped = try await reload()
            XCTAssertTrue(state.settingsSlice.selectedNewChatAccounts.isEmpty)
            XCTAssertEqual(stopped.billingInactiveDetail(for: try item("acc-work", in: stopped)), "결제가 멈춰 쓸 수 없어요")

            try await desk.call("PATCH", "/api/settings", self.patch("claude", ["ownerAutoRotate": true]))
            let rotating = try await reload()
            XCTAssertEqual(
                rotating.billingInactiveDetail(for: try item("acc-work", in: rotating)), "자동 전환에서 제외됨 · 남은 계정으로 실행"
            )
            XCTAssertFalse(rotating.hasNoUsableAccount)

            let now = Date()
            let weeklyReset = Date(timeIntervalSince1970: (now.timeIntervalSince1970 + 3 * 86_400).rounded(.down))
            try self.seedWindow(desk, account: "acc-spare", window: "five_hour", status: "ok", used: 20, resetsAt: now.addingTimeInterval(7200))
            try self.seedWindow(desk, account: "acc-spare", window: "seven_day", status: "limited", used: 100, resetsAt: weeklyReset)
            let listed = try await desk.call("GET", "/api/provider-accounts")
            let served = try XCTUnwrap((listed["accounts"] as? [[String: Any]])?.first { $0["id"] as? String == "acc-spare" })
            let quota = try XCTUnwrap((served["status"] as? [String: Any])?["quotaSnapshot"] as? [String: Any])
            XCTAssertEqual((quota["windows"] as? [Any])?.count, 2)
            XCTAssertEqual(HostResourcesFormatter.parseSampledAt(quota["limitingResetsAt"] as? String), weeklyReset)

            let exhausted = try await reload()
            XCTAssertEqual(exhausted.billingInactiveDetail(for: try item("acc-work", in: exhausted)), "자동 전환에서 제외됨")
            XCTAssertTrue(exhausted.hasNoUsableAccount)
            XCTAssertEqual(exhausted.earliestReset(after: now), weeklyReset)
        }
    }

    func testOwnerTurnFailoverReachesTheOpenConversationOnThePhone() async throws {
        try await runDesk { desk in
            try await self.addAccounts(desk)
            try self.seedProbes(desk)
            try await desk.call("PATCH", "/api/settings", self.patch("claude", ["ownerAutoRotate": true]))
            let root = self.scratch.appendingPathComponent("work", isDirectory: true)
            try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
            let project = try await desk.call("POST", "/api/projects", ["name": "ios-rotate", "source": ["type": "local", "path": root.path]])
            let projectId = try XCTUnwrap((project["project"] as? [String: Any])?["id"] as? String)
            let made = try await desk.call("POST", "/api/sessions", [
                "projectId": projectId, "role": "agent", "provider": "claude", "accountId": "acc-work", "purpose": "rotate"
            ])
            let sessionId = try XCTUnwrap(made["sessionId"] as? String)

            let phone = try await desk.pair(.standard, projectIds: [projectId])
            let store = ProjectSessionStore(initialState: ProjectSessionState(), reducer: ProjectSessionReducer()) { _, _ in }
            store.send(.open(sessionId: sessionId, projectName: "ios-rotate", cachedSession: nil))
            var received: [DeskSessionEvent] = []
            let stream = LiveDeskRoomRealtimeClient(profileStore: phone.profiles).streamSessionEvents(sessionId: sessionId)
            let listening = Task { @MainActor in
                for await event in stream {
                    received.append(event)
                    ProjectSessionView.handleRealtimeEvent(event, store: store)
                }
            }
            defer { listening.cancel() }
            try await desk.wait("휴대폰이 대화를 구독함") { received.contains(.resync(sessionId: sessionId)) }

            try await desk.call("POST", "/api/sessions/\(sessionId)/messages", ["text": "rotate cleanly"])
            try await desk.wait("전환 이벤트가 휴대폰에 도착") {
                received.contains { if case .failover = $0 { true } else { false } }
            }
            try await desk.wait("이어서 실행한 턴이 끝남") {
                received.contains { if case .terminal = $0 { true } else { false } }
            }

            let notice = try XCTUnwrap(store.state.failoverNotice)
            XCTAssertEqual(notice.event.reason, "usage_limit_reached")
            XCTAssertEqual(
                FailoverTimelineLine(notice.event, providers: ProviderDirectory()).text,
                "업무 계정 한도 도달 → 예비 계정으로 이어서 실행"
            )
            XCTAssertEqual(try desk.sql("SELECT account_id FROM sessions WHERE id = '\(sessionId)';"), "acc-spare")
            let turns = try String(contentsOf: self.scratch.appendingPathComponent("turns.log"), encoding: .utf8)
            XCTAssertEqual(turns.split(separator: "\n"), ["acc-work", "acc-spare"])
        }
    }
}
#endif
