import AgentFlowAGUI
import AgentFlowDesignSystem
@testable import AgentFlowData
import AgentFlowDomain
@testable import AgentFlowFeatures
import Foundation
import XCTest

#if os(macOS)
final class SessionDecisionCardRealServerTests: XCTestCase {
    private static let missingPath = "src/missing-e2e.rs"

    private func repoRootFromTestFile() -> URL {
        var url = URL(fileURLWithPath: #filePath)
        for _ in 0..<7 { url.deleteLastPathComponent() }
        return url
    }

    private static func decisionReply() throws -> String {
        let decision: [String: Any] = [
            "kind": "choice_list",
            "title": "적용 방식",
            "content": [
                "options": [
                    [
                        "id": "a",
                        "title": "안 A",
                        "impact": [
                            [
                                "text": "README 첫 줄",
                                "evidence": [["kind": "file_line", "path": "README.md", "line": 1]]
                            ]
                        ],
                        "pros": [
                            [
                                "text": "없는 파일 근거",
                                "evidence": [["kind": "file_line", "path": missingPath, "line": 1]]
                            ]
                        ]
                    ],
                    ["id": "b", "title": "안 B", "subtitle": "변경 없음"]
                ]
            ]
        ]
        let data = try JSONSerialization.data(withJSONObject: decision, options: [.sortedKeys, .withoutEscapingSlashes])
        let json = String(decoding: data, as: UTF8.self)
        return "두 안 중 하나를 골라 주세요.\n```a2ui\n\(json)\n```"
    }

    private static func conversationRefDecisionReply() throws -> String {
        let decision: [String: Any] = [
            "kind": "choice_list",
            "title": "예산 검토",
            "content": [
                "options": [
                    [
                        "id": "a",
                        "title": "예산 제한 유지",
                        "impact": [
                            [
                                "text": "소유자 예산 제약 반영",
                                "evidence": [["kind": "conversation_ref", "quote": "월 5만원을 넘으면 안 돼요"]]
                            ]
                        ],
                        "pros": [
                            [
                                "text": "존재하지 않는 예산 인용",
                                "evidence": [["kind": "conversation_ref", "quote": "월 50만원까지 써도 돼요"]]
                            ]
                        ]
                    ],
                    ["id": "b", "title": "보류", "subtitle": "추가 확인"]
                ]
            ]
        ]
        let data = try JSONSerialization.data(withJSONObject: decision, options: [.sortedKeys, .withoutEscapingSlashes])
        let json = String(decoding: data, as: UTF8.self)
        return "예산 기준안을 정리했습니다.\n```a2ui\n\(json)\n```"
    }

    private static func roomProposalArguments() throws -> String {
        let proposal: [String: Any] = [
            "reason": "예산 기준 확인",
            "prompt": "적용 방식을 선택하세요.",
            "options": [
                [
                    "optionId": "opt-1",
                    "actionKind": "dismiss",
                    "label": "예산 상한 유지",
                    "pros": [
                        [
                            "text": "소유자 예산 제약 반영",
                            "evidence": [["kind": "conversation_ref", "quote": "월 5만원을 넘으면 안 돼요"]]
                        ]
                    ]
                ],
                [
                    "optionId": "opt-2",
                    "actionKind": "dismiss",
                    "label": "대안 검토",
                    "pros": [
                        [
                            "text": "기준 수치 확인",
                            "evidence": [["kind": "measured_value", "metric": "budget", "value": "50000"]]
                        ]
                    ]
                ]
            ],
            "recommendation": [
                "optionId": "opt-1",
                "reason": "소유자 예산 제약 준수",
                "evidence": [["kind": "conversation_ref", "quote": "월 5만원을 넘으면 안 돼요"]]
            ]
        ]
        let data = try JSONSerialization.data(withJSONObject: proposal, options: [.sortedKeys, .withoutEscapingSlashes])
        return String(decoding: data, as: UTF8.self)
    }

    private static func triangulationVoteReply() throws -> String {
        let vote: [String: Any] = [
            "optionId": "opt-2",
            "reason": "대안 검토 필요",
            "evidenceRefs": ["metric:budget=50000"]
        ]
        let data = try JSONSerialization.data(withJSONObject: vote, options: [.sortedKeys, .withoutEscapingSlashes])
        let json = String(decoding: data, as: UTF8.self)
        return "<triangulation_vote>\(json)</triangulation_vote>"
    }

    private static func codexLine(_ object: [String: Any]) throws -> String {
        let data = try JSONSerialization.data(withJSONObject: object, options: [.sortedKeys, .withoutEscapingSlashes])
        return String(decoding: data, as: UTF8.self)
    }

    private static func providerScript(reply: String) throws -> String {
        let thread = try codexLine(["type": "thread.started", "thread_id": "ios-dc3-thread"])
        let message = try codexLine(["type": "item.completed", "item": ["id": "m1", "type": "agent_message", "text": reply]])
        let done = try codexLine(["type": "turn.completed", "usage": ["input_tokens": 1, "output_tokens": 1]])
        let result = try codexLine(["type": "result", "subtype": "success", "session_id": "ios-dc3-session", "result": reply])
        return """
        #!/bin/sh
        set -eu
        CLI_ARGS="$*"
        cat >/dev/null 2>&1 || true
        case "$CLI_ARGS" in
          *exec*)
        cat <<'AFDC3EOF'
        \(thread)
        \(message)
        \(done)
        AFDC3EOF
            ;;
          *)
        cat <<'AFDC3EOF'
        \(result)
        AFDC3EOF
            ;;
        esac
        """
    }

    private func roomProposalProviderScript() throws -> String {
        let nativeTool = try String(
            contentsOf: repoRootFromTestFile().appendingPathComponent("server-rs/crates/af-desk-server/tests/fixtures/room_native_tool.sh"),
            encoding: .utf8
        )
        let proposal = try Self.roomProposalArguments()
        let vote = try Self.triangulationVoteReply()
        let thread = try Self.codexLine(["type": "thread.started", "thread_id": "ios-dc4-thread"])
        let message = try Self.codexLine(["type": "item.completed", "item": ["id": "m1", "type": "agent_message", "text": "제안합니다."]])
        let triMessage = try Self.codexLine(["type": "item.completed", "item": ["id": "m2", "type": "agent_message", "text": vote]])
        let done = try Self.codexLine(["type": "turn.completed", "usage": ["input_tokens": 1, "output_tokens": 1]])
        return """
        #!/bin/sh
        set -eu
        CLI_ARGS="$*"
        cat >/dev/null 2>&1 || true
        case "$CLI_ARGS" in
          *"skeptical refuter stance"*)
        cat <<'AFDC4TRIEOF'
        \(thread)
        \(triMessage)
        \(done)
        AFDC4TRIEOF
            exit 0
            ;;
        esac
        \(nativeTool)
        [ -n "$route_url" ] || { echo "afdesk MCP url missing" >&2; exit 1; }
        proposal=$(cat <<'AFDC4CALLEOF'
        \(proposal)
        AFDC4CALLEOF
        )
        native_tool propose_next_actions "$proposal" 2>/dev/null || { echo "room proposal failed" >&2; exit 1; }
        cat <<'AFDC4EOF'
        \(thread)
        \(message)
        \(done)
        AFDC4EOF
        """
    }

    private static func postJSON(url: URL, token: String?, body: [String: Any]) async throws -> [String: Any] {
        var req = URLRequest(url: url)
        req.httpMethod = "POST"
        if let token { req.setValue("Bearer \(token)", forHTTPHeaderField: "Authorization") }
        req.setValue("application/json", forHTTPHeaderField: "Content-Type")
        req.httpBody = try JSONSerialization.data(withJSONObject: body)
        let (data, response) = try await URLSession.shared.data(for: req)
        let status = (response as? HTTPURLResponse)?.statusCode ?? 0
        XCTAssertLessThan(status, 300, "POST \(url.path) failed with HTTP \(status)")
        return (try JSONSerialization.jsonObject(with: data) as? [String: Any]) ?? [:]
    }

    @MainActor
    private func waitUntil(
        timeout: TimeInterval = 30.0,
        description: String,
        condition: @escaping @MainActor () async throws -> Bool
    ) async throws {
        let deadline = Date().addingTimeInterval(timeout)
        while Date() < deadline {
            if try await condition() { return }
            try await Task.sleep(for: .milliseconds(100))
        }
        XCTFail("Timed out waiting for: \(description)")
    }

    @MainActor
    func testRealServerDecisionCardRendersUnverifiedAndPickIsSentAsNextUserMessage() async throws {
        guard let rawServerBin = ProcessInfo.processInfo.environment["AFDESK_SERVER_BIN"]?
            .trimmingCharacters(in: .whitespacesAndNewlines),
              !rawServerBin.isEmpty,
              FileManager.default.isExecutableFile(atPath: rawServerBin) else {
            return XCTFail("AFDESK_SERVER_BIN must point to an executable af-desk-server binary")
        }
        let migrationsDir = repoRootFromTestFile()
            .appendingPathComponent("server-rs/crates/af-desk-db/migrations", isDirectory: true)
        XCTAssertTrue(FileManager.default.fileExists(atPath: migrationsDir.path), "Migrations directory missing at \(migrationsDir.path)")

        let server = try RealAfDeskServerHandle.start(
            serverBinPath: rawServerBin,
            migrationsDir: migrationsDir,
            providerScriptOverride: try Self.providerScript(reply: try Self.decisionReply())
        )
        let profileStore = RemoteProfileStore(tokenStore: RealServerTokenStore())
        let profile = RemoteHostProfile(
            id: server.baseURL.absoluteString,
            label: "RealDc3DecisionCard",
            baseURL: server.baseURL
        )

        var caughtError: Error?
        do {
            try await profileStore.saveProfile(profile, bearerToken: server.token)
            _ = try await profileStore.selectProfile(id: profile.id)
            let repo = LiveAgentFlowRepository(
                apiClient: AgentFlowAPIClient(),
                profileStore: profileStore,
                signer: RealServerStubSigner()
            )

            let projectDir = server.rootDir.appendingPathComponent("dc3-project", isDirectory: true)
            try FileManager.default.createDirectory(at: projectDir, withIntermediateDirectories: true)
            try "# dc3 e2e\n".write(to: projectDir.appendingPathComponent("README.md"), atomically: true, encoding: .utf8)

            _ = try await Self.postJSON(
                url: server.baseURL.appendingPathComponent("/api/setup/complete"),
                token: server.token,
                body: [:]
            )
            let createdProject = try await Self.postJSON(
                url: server.baseURL.appendingPathComponent("/api/projects"),
                token: server.token,
                body: ["source": ["type": "local", "path": projectDir.path]]
            )
            let projectId = try XCTUnwrap((createdProject["project"] as? [String: Any])?["id"] as? String)
            let started = try await Self.postJSON(
                url: server.baseURL.appendingPathComponent("/api/sessions"),
                token: server.token,
                body: [
                    "projectId": projectId,
                    "provider": "codex",
                    "purpose": "Decision card ios e2e",
                    "input": ["text": "두 안 중 하나를 골라 주세요."]
                ]
            )
            XCTAssertEqual(started["status"] as? String, "started")
            let sessionId = try XCTUnwrap(started["sessionId"] as? String)

            var cardMessage: ProjectSessionMessage?
            try await waitUntil(description: "assistant item carrying genuiBlocks") {
                let detail = try await repo.fetchSessionDetail(sessionId: sessionId)
                cardMessage = detail.messages.first { $0.role == .assistant && $0.genuiBlocksJson != nil }
                return cardMessage != nil
            }
            let message = try XCTUnwrap(cardMessage)

            let coreBlocks = GenUiActivityMapper.blocks(fromCoreGenuiBlocksJson: message.genuiBlocksJson, agentName: "어시스턴트")
            XCTAssertEqual(coreBlocks.count, 1)
            let block = try XCTUnwrap(coreBlocks.first?.block)
            XCTAssertEqual(block.rawKind, GenUiAllowedKind.choiceList.rawValue)
            XCTAssertEqual(block.options.map(\.title), ["안 A", "안 B"])

            let unverified = block.decisionEvidence.unverified
            XCTAssertEqual(unverified.count, 1)
            let missing = try XCTUnwrap(unverified.first)
            XCTAssertEqual(missing.code, "file_not_found")
            XCTAssertEqual(missing.text, "없는 파일 근거")
            XCTAssertEqual(missing.codeNoteKo, "(파일 없음)")
            XCTAssertEqual(missing.optionId, "a")

            let optionA = try XCTUnwrap(block.options.first { $0.id == "a" })
            let kept = try XCTUnwrap(optionA.claims.impact.first)
            XCTAssertEqual(kept.text, "README 첫 줄")
            XCTAssertEqual(kept.evidence.first?.formattedPrimaryText, "README.md:1")
            XCTAssertTrue(optionA.claims.pros.isEmpty)
            XCTAssertEqual(DecisionCardPresentation(block: block).evidenceNotice, "에이전트 제시 근거 · 호스트는 형식과 원본 존재만 확인")

            let store = AppStores.makeProjectSessionStore(projectRepo: repo)
            store.send(.open(sessionId: sessionId, projectName: "dc3-project", cachedSession: nil))
            try await waitUntil(description: "store loaded the session") {
                !store.state.isFetching && store.state.messages.contains { $0.genuiBlocksJson != nil }
            }
            XCTAssertEqual(store.state.confirmedChoiceCount, 0)

            let pickedOption = try XCTUnwrap(block.options.first { $0.id == "a" })
            store.send(.submitChoice(pickedOption.title))
            XCTAssertTrue(store.state.isSending)
            try await waitUntil(description: "choice send confirmed") { store.state.confirmedChoiceCount == 1 }
            XCTAssertFalse(store.state.isSending)

            var userMessages: [String] = []
            try await waitUntil(description: "server session lists the pick as a user message") {
                let detail = try await repo.fetchSessionDetail(sessionId: sessionId)
                userMessages = detail.messages.filter { $0.role == .user }.map(\.content)
                return userMessages.contains("안 A")
            }
            XCTAssertEqual(userMessages.last, "안 A")
            XCTAssertEqual(userMessages.count, 2)
        } catch {
            caughtError = error
        }

        await server.stop()
        try? await profileStore.deleteProfile(id: profile.id)
        if let caughtError { throw caughtError }
    }

    @MainActor
    private func withRealServer(
        providerScript: String,
        label: String,
        pairMobile: Bool = false,
        prepare: (@Sendable (URL, URL) throws -> Void)? = nil,
        body: @MainActor (RealAfDeskServerHandle, LiveAgentFlowRepository) async throws -> Void
    ) async throws {
        guard let rawServerBin = ProcessInfo.processInfo.environment["AFDESK_SERVER_BIN"]?
            .trimmingCharacters(in: .whitespacesAndNewlines),
              !rawServerBin.isEmpty,
              FileManager.default.isExecutableFile(atPath: rawServerBin) else {
            return XCTFail("AFDESK_SERVER_BIN must point to an executable af-desk-server binary")
        }
        let migrationsDir = repoRootFromTestFile()
            .appendingPathComponent("server-rs/crates/af-desk-db/migrations", isDirectory: true)
        XCTAssertTrue(FileManager.default.fileExists(atPath: migrationsDir.path), "Migrations directory missing at \(migrationsDir.path)")

        let server = try RealAfDeskServerHandle.start(
            serverBinPath: rawServerBin,
            migrationsDir: migrationsDir,
            providerScriptOverride: providerScript,
            prepare: prepare
        )
        let profileStore = RemoteProfileStore(tokenStore: RealServerTokenStore())
        let profile = RemoteHostProfile(
            id: server.baseURL.absoluteString,
            label: label,
            baseURL: server.baseURL
        )

        var caughtError: Error?
        do {
            _ = try await Self.postJSON(
                url: server.baseURL.appendingPathComponent("/api/setup/complete"), token: server.token, body: [:]
            )
            let token: String
            if pairMobile {
                let pair = try await Self.postJSON(
                    url: server.baseURL.appendingPathComponent("/api/network/mobile-pair"), token: server.token,
                    body: ["allowLoopback": true, "scope": "mobile:standard"]
                )
                let exchanged = try await Self.postJSON(
                    url: server.baseURL.appendingPathComponent("/api/auth/pair/exchange"), token: nil,
                    body: ["code": try XCTUnwrap(pair["code"] as? String), "scope": "mobile:standard",
                           "deviceName": "Approval fixture", "platform": "ios"]
                )
                token = try XCTUnwrap(exchanged["sessionToken"] as? String)
            } else {
                token = server.token
            }
            try await profileStore.saveProfile(profile, bearerToken: token)
            _ = try await profileStore.selectProfile(id: profile.id)
            let repo = LiveAgentFlowRepository(
                apiClient: AgentFlowAPIClient(), profileStore: profileStore, signer: RealServerStubSigner()
            )
            try await body(server, repo)
        } catch {
            caughtError = error
        }

        await server.stop()
        try? await profileStore.deleteProfile(id: profile.id)
        if let caughtError { throw caughtError }
    }

    static func prepareToolProjects(root: URL, home: URL, firstBoard: [String: Any] = ["runs": [String]()]) throws {
        let server = URL(fileURLWithPath: try XCTUnwrap(ProcessInfo.processInfo.environment["AFDESK_SERVER_BIN"]))
        let runner = server.deletingLastPathComponent().appendingPathComponent("af-journey-runner")
        guard FileManager.default.isExecutableFile(atPath: runner.path) else {
            throw NSError(domain: "AgentFlowJourney", code: 1, userInfo: [
                NSLocalizedDescriptionKey: "Build af-journey-runner alongside af-desk-server before running this journey."
            ])
        }
        let projects: [[String: Any]] = try ["first", "other"].map { name -> [String: Any] in
            let dir = root.appendingPathComponent(name, isDirectory: true)
            try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
            try "Draft".write(to: dir.appendingPathComponent("README.md"), atomically: true, encoding: .utf8)
            let board: [String: Any] = name == "first" ? firstBoard : ["runs": [String]()]
            return ["id": name, "path": dir.path, "board": board]
        }
        func json(_ object: [String: Any], to url: URL) throws {
            try JSONSerialization.data(withJSONObject: object).write(to: url)
        }
        try json(["sandboxRoot": root.path, "providers": [:] as [String: String], "auditEnv": false],
                 to: root.appendingPathComponent("state.json"))
        try json(["schema": "af-board/1", "projects": projects], to: root.appendingPathComponent("af-all-board.json"))
        func quote(_ value: String) -> String { "'" + value.replacingOccurrences(of: "'", with: "'\\''") + "'" }
        let af = root.appendingPathComponent("af")
        try "#!/bin/sh\nexec \(quote(runner.path)) fake-af --state-dir \(quote(root.path)) -- \"$@\"\n"
            .write(to: af, atomically: true, encoding: .utf8)
        try FileManager.default.setAttributes([.posixPermissions: 0o700], ofItemAtPath: af.path)
        try json(["schema": 1, "af": ["path": af.path]], to: home.appendingPathComponent("tools.lock.json"))
    }

    @MainActor
    func testToolDecisionAffectsOnlyItsBoundSession() async throws {
        let provider = """
        #!/bin/sh
        set -eu
        case "$*" in
          *--version*) echo 'claude 1.2.3'; exit ;;
          *"auth status"*) echo '{"loggedIn":true,"authMethod":"claude.ai"}'; exit ;;
          *--permission-prompt-tool*) ;;
          *) exit 1 ;;
        esac
        read -r prompt
        request_id="edit-$(basename "$PWD")"
        printf '{"type":"control_request","request_id":"%s","request":{"subtype":"can_use_tool","tool_name":"Edit","input":{"file_path":"README.md","old_string":"Draft","new_string":"Updated"}}}\n' "$request_id"
        while read -r response; do
          case "$response" in *'"type":"control_response"'*) ;; *) continue ;; esac
          case "$response" in
            *'"behavior":"allow"'*) printf 'Updated' > README.md; break ;;
            *'"behavior":"deny"'*) printf '%s' "$response" > .decision-receipt; break ;;
          esac
        done
        echo '{"type":"result","subtype":"success","session_id":"local-fixture","result":"done"}'
        """
        try await withRealServer(
            providerScript: provider, label: "Tool decision", pairMobile: true, prepare: { try Self.prepareToolProjects(root: $0, home: $1) }
        ) { server, repo in
            let baseURL = server.baseURL
            let token = server.token
            func get(_ path: String) async throws -> (Data, Int) {
                var request = URLRequest(url: baseURL.appendingPathComponent(path))
                request.setValue("Bearer \(token)", forHTTPHeaderField: "Authorization")
                let (data, response) = try await URLSession.shared.data(for: request)
                return (data, try XCTUnwrap(response as? HTTPURLResponse).statusCode)
            }
            try await waitUntil(description: "projector published both registered projects") {
                let (data, status) = try await get("/api/projects")
                guard status == 200, let rows = try JSONSerialization.jsonObject(with: data) as? [[String: Any]] else { return false }
                return Set(rows.compactMap { $0["id"] as? String }) == Set(["first", "other"])
            }
            var sessions: [String] = []
            for name in ["first", "other"] {
                let dir = server.rootDir.appendingPathComponent(name, isDirectory: true)
                let projectId = name
                let session = try await Self.postJSON(
                    url: server.baseURL.appendingPathComponent("/api/sessions"), token: server.token,
                    body: ["projectId": projectId, "provider": "claude", "autonomy": "supervised", "role": "worker",
                           "workKey": "task:\(name)", "cwd": dir.path, "purpose": name, "input": ["text": name]]
                )
                sessions.append(try XCTUnwrap(session["sessionId"] as? String))
            }
            var pending: [ApprovalRequest] = []
            try await waitUntil(description: "both sessions require a decision") {
                pending = try await repo.fetchPendingApprovals().filter { $0.source == .sessionTool }
                return Set(pending.map(\.runId)) == Set(sessions)
            }
            let original = try XCTUnwrap(pending.first { $0.runId == sessions[0] })
            let other = try XCTUnwrap(pending.first { $0.runId == sessions[1] })
            XCTAssertTrue(original.authorityTarget.contains(server.rootDir.appendingPathComponent("first").path))
            let outcome = try await repo.submitApprovalDecision(approval: original, decision: .approve, biometricAttested: true, denialReason: nil)
            XCTAssertTrue(outcome.acceptedByServer)
            XCTAssertEqual(outcome.approvalId, original.id)
            do {
                _ = try await repo.submitApprovalDecision(approval: original, decision: .deny, biometricAttested: false, denialReason: "Retry")
                XCTFail("접수된 요청을 다시 전송했습니다.")
            } catch DomainError.serverRefused(let code, _) {
                XCTAssertEqual(code, "approval_changed")
            }
            try await waitUntil(description: "only the approved project receives the provider's allow response") {
                try String(contentsOf: server.rootDir.appendingPathComponent("first/README.md"), encoding: .utf8) == "Updated"
            }
            XCTAssertEqual(try String(contentsOf: server.rootDir.appendingPathComponent("other/README.md"), encoding: .utf8), "Draft")
            let remaining = try await repo.fetchPendingApprovals().filter { $0.source == .sessionTool }
            XCTAssertEqual(remaining.map(\.id), [other.id])
            let projection = server.homeDir.appendingPathComponent("projection.db")
            try FileManager.default.moveItem(at: projection, to: server.rootDir.appendingPathComponent("saved-projection.db"))
            try FileManager.default.createDirectory(at: projection, withIntermediateDirectories: false)
            let (_, snapshotStatus) = try await get("/api/snapshot")
            XCTAssertTrue((500..<600).contains(snapshotStatus), "expected a real snapshot outage, got \(snapshotStatus)")
            let denied = try await repo.submitApprovalDecision(approval: other, decision: .deny, biometricAttested: false, denialReason: "Cancel")
            XCTAssertTrue(denied.acceptedByServer)
            let receipt = server.rootDir.appendingPathComponent("other/.decision-receipt")
            var deliveredResponse: [String: Any] = [:]
            try await waitUntil(description: "the intended provider received the deny decision") {
                guard let data = try? Data(contentsOf: receipt),
                      let line = try? JSONSerialization.jsonObject(with: data) as? [String: Any] else { return false }
                deliveredResponse = line
                return true
            }
            let envelope = try XCTUnwrap(deliveredResponse["response"] as? [String: Any])
            XCTAssertEqual(envelope["request_id"] as? String, "edit-other")
            XCTAssertEqual(other.actionId, "edit-other")
            let verdict = try XCTUnwrap(envelope["response"] as? [String: Any])
            XCTAssertEqual(verdict["behavior"] as? String, "deny")
            XCTAssertEqual(verdict["message"] as? String, "Cancel")
            XCTAssertNil(verdict["interrupt"])
            XCTAssertEqual(try String(contentsOf: server.rootDir.appendingPathComponent("other/README.md"), encoding: .utf8), "Draft")
            XCTAssertFalse(FileManager.default.fileExists(atPath: server.rootDir.appendingPathComponent("first/.decision-receipt").path))
        }
    }

    @MainActor
    func testReopeningExpressFormPreservesRejectedPrefixAndDoesNotResubmit() async throws {
        let rejected = #"<a2ui>root = Card(Modal(Text("blocked")))</a2ui>"#
        let accepted = #"<a2ui>root = Card(Column([TextField("안건", "전시")]))</a2ui>"#
        try await withRealServer(
            providerScript: try Self.providerScript(reply: "앞" + rejected + "중간" + accepted + "뒤"),
            label: "ExpressReplay"
        ) { server, repo in
            let projectDir = server.rootDir.appendingPathComponent("express-replay", isDirectory: true)
            try FileManager.default.createDirectory(at: projectDir, withIntermediateDirectories: true)

            let createdProject = try await Self.postJSON(
                url: server.baseURL.appendingPathComponent("/api/projects"),
                token: server.token,
                body: ["source": ["type": "local", "path": projectDir.path]]
            )
            let projectId = try XCTUnwrap((createdProject["project"] as? [String: Any])?["id"] as? String)
            let started = try await Self.postJSON(
                url: server.baseURL.appendingPathComponent("/api/sessions"),
                token: server.token,
                body: [
                    "projectId": projectId,
                    "provider": "codex",
                    "purpose": "Express form replay",
                    "input": ["text": "입력 양식을 보여 주세요."]
                ]
            )
            XCTAssertEqual(started["status"] as? String, "started")
            let sessionId = try XCTUnwrap(started["sessionId"] as? String)

            try await waitUntil(description: "stored Express form") {
                let detail = try await repo.fetchSessionDetail(sessionId: sessionId)
                return detail.messages.contains { $0.role == .assistant && $0.genuiBlocksJson != nil }
            }
            for _ in 0..<2 {
                let detail = try await repo.fetchSessionDetail(sessionId: sessionId)
                XCTAssertEqual(detail.messages.filter { $0.role == .user }.count, 1)
                let message = try XCTUnwrap(detail.messages.last { $0.role == .assistant })
                let blocks = GenUiActivityMapper.blocks(fromCoreGenuiBlocksJson: message.genuiBlocksJson, agentName: "어시스턴트")
                XCTAssertEqual(blocks.map(\.block.rawKind), ["form"])
                XCTAssertEqual(blocks.map(\.fenceIndex), [1])
                XCTAssertEqual(blocks.map(\.isSelectable), [false])
                let segments = MarkdownBlockParser.splitting(message.content, replacingA2UiFences: Set(blocks.map(\.fenceIndex)))
                XCTAssertEqual(segments, [.text("앞" + rejected + "중간"), .fence(1), .text("뒤")])
            }
        }
    }

    @MainActor
    func testRealServerConversationRefGroundsOwnerQuoteAndDowngradesForgedQuote() async throws {
        try await withRealServer(
            providerScript: try Self.providerScript(reply: try Self.conversationRefDecisionReply()),
            label: "RealDc4ConversationRef"
        ) { server, repo in
            let projectDir = server.rootDir.appendingPathComponent("dc4-project", isDirectory: true)
            try FileManager.default.createDirectory(at: projectDir, withIntermediateDirectories: true)

            let createdProject = try await Self.postJSON(
                url: server.baseURL.appendingPathComponent("/api/projects"),
                token: server.token,
                body: ["source": ["type": "local", "path": projectDir.path]]
            )
            let projectId = try XCTUnwrap((createdProject["project"] as? [String: Any])?["id"] as? String)
            let started = try await Self.postJSON(
                url: server.baseURL.appendingPathComponent("/api/sessions"),
                token: server.token,
                body: [
                    "projectId": projectId,
                    "provider": "codex",
                    "purpose": "Conversation ref ios e2e",
                    "input": ["text": "이번 분기 예산은 월 5만원을 넘으면 안 돼요."]
                ]
            )
            XCTAssertEqual(started["status"] as? String, "started")
            let sessionId = try XCTUnwrap(started["sessionId"] as? String)

            var fetchedDetail: ProjectSessionDetail?
            try await waitUntil(description: "assistant item carrying conversation_ref genuiBlocks") {
                let detail = try await repo.fetchSessionDetail(sessionId: sessionId)
                let hasCard = detail.messages.contains { $0.role == .assistant && $0.genuiBlocksJson != nil }
                if hasCard {
                    fetchedDetail = detail
                }
                return hasCard
            }
            let detail = try XCTUnwrap(fetchedDetail)
            let ownerMessageId = try XCTUnwrap(detail.messages.first { $0.role == .user }?.id)
            XCTAssertFalse(ownerMessageId.isEmpty)
            let cardMessage = try XCTUnwrap(detail.messages.first { $0.role == .assistant && $0.genuiBlocksJson != nil })

            let coreBlocks = GenUiActivityMapper.blocks(fromCoreGenuiBlocksJson: cardMessage.genuiBlocksJson, agentName: "어시스턴트")
            XCTAssertEqual(coreBlocks.count, 1)
            let block = try XCTUnwrap(coreBlocks.first?.block)
            XCTAssertEqual(block.rawKind, GenUiAllowedKind.choiceList.rawValue)

            let optionA = try XCTUnwrap(block.options.first { $0.id == "a" })
            let groundedClaim = try XCTUnwrap(optionA.claims.impact.first)
            XCTAssertEqual(groundedClaim.text, "소유자 예산 제약 반영")
            let evidence = try XCTUnwrap(groundedClaim.evidence.first)
            XCTAssertEqual(evidence.kind, DecisionEvidenceKind.conversationRef.rawValue)
            XCTAssertEqual(evidence.messageId, ownerMessageId)
            XCTAssertEqual(evidence.chipLabelKo, "대화")
            XCTAssertEqual(evidence.formattedPrimaryText, "“월 5만원을 넘으면 안 돼요”")
            XCTAssertTrue(optionA.claims.pros.isEmpty)

            let forged = try XCTUnwrap(block.decisionEvidence.unverified.first)
            XCTAssertEqual(forged.text, "존재하지 않는 예산 인용")
            XCTAssertEqual(forged.code, "quote_not_found")
            XCTAssertEqual(forged.codeNoteKo, "(대화에 없음)")
            XCTAssertEqual(forged.optionId, "a")

            let presentation = DecisionCardPresentation(block: block)
            XCTAssertEqual(presentation.evidenceNotice, "에이전트 제시 근거 · 호스트는 형식과 원본 존재만 확인")
            XCTAssertEqual(presentation.unverifiedItems.first?.codeNote, "(대화에 없음)")
        }
    }

    @MainActor
    func testRealServerRoomTriangulationDisplaysConversationRefLabel() async throws {
        try await withRealServer(
            providerScript: try roomProposalProviderScript(),
            label: "RealDc4RoomTriangulation"
        ) { server, repo in
            _ = try await Self.postJSON(
                url: server.baseURL.appendingPathComponent("/api/provider-accounts"),
                token: server.token,
                body: [
                    "providerKind": "codex",
                    "label": "codex-e2e",
                    "authMode": "subscription_cli",
                    "enabled": true
                ]
            )
            _ = try await Self.postJSON(
                url: server.baseURL.appendingPathComponent("/api/bots"),
                token: server.token,
                body: [
                    "botId": "bot-conv",
                    "slug": "bot-conv",
                    "displayName": "ConvBot",
                    "role": "architect",
                    "agentHarness": "codex"
                ]
            )
            let room = try await repo.createRoom(
                name: "ConvRef Room",
                mode: "coordinator",
                botIds: ["bot-conv"],
                maxHops: 4,
                coordinatorBotId: "bot-conv",
                starterPrompt: nil
            )
            _ = try await repo.sendRoomMessage(
                roomId: room.id,
                content: "이번 분기 예산은 월 5만원을 넘으면 안 돼요.",
                turnSeq: nil,
                targetBotId: nil,
                attachments: []
            )

            var initialCard: RoomOwnerCard?
            try await waitUntil(description: "room action_proposal card created") {
                let fetched = try await repo.fetchRoomDetail(roomId: room.id)
                guard fetched.state != "TURN_ACTIVE",
                      let card = fetched.ownerCards.first(where: { $0.kind == .actionProposal }) else {
                    return false
                }
                initialCard = card
                return true
            }
            let card = try XCTUnwrap(initialCard)

            let triResponse = try await Self.postJSON(
                url: server.baseURL.appendingPathComponent("/api/bots/rooms/\(room.id)/cards/\(card.cardId)/triangulate"),
                token: server.token,
                body: [:]
            )
            XCTAssertNotNil(triResponse["triangulation"])

            let updatedRoom = try await repo.fetchRoomDetail(roomId: room.id)
            let updatedCard = try XCTUnwrap(updatedRoom.ownerCards.first { $0.cardId == card.cardId })

            let recEvidence = try XCTUnwrap(updatedCard.decisionEvidence.recommendation?.evidence.first)
            XCTAssertEqual(recEvidence.kind, DecisionEvidenceKind.conversationRef.rawValue)
            XCTAssertFalse((recEvidence.messageId ?? "").isEmpty)
            XCTAssertEqual(recEvidence.chipLabelKo, "대화")
            XCTAssertEqual(recEvidence.formattedPrimaryText, "“월 5만원을 넘으면 안 돼요”")

            let tri = try XCTUnwrap(updatedCard.decisionEvidence.triangulation)
            XCTAssertEqual(tri.outcome, .split)
            let proposerVote = try XCTUnwrap(tri.votes.first { $0.source == "proposer" })
            XCTAssertTrue(proposerVote.evidenceRefs.contains { $0.hasPrefix("conv:verified:") })

            let presentation = DecisionCardPresentation(roomCard: updatedCard)
            XCTAssertEqual(presentation.evidenceNotice, "에이전트 제시 근거 · 호스트는 형식과 원본 존재만 확인")
            let triPresentation = try XCTUnwrap(presentation.triangulation)
            XCTAssertTrue(triPresentation.splitDifferingEvidenceRefs.contains("대화 인용"))
            XCTAssertTrue(triPresentation.splitDifferingEvidenceRefs.contains("metric:budget=50000"))
            XCTAssertFalse(triPresentation.splitDifferingEvidenceRefs.contains { $0.contains("conv:") })
            XCTAssertTrue(presentation.allVisibleTexts.contains("대화 인용"))
            XCTAssertFalse(presentation.allVisibleTexts.contains { $0.contains("conv:") })
        }
    }

    @MainActor
    func testStarterIssueCreatesLinkedSessionAndMissingFileEvidenceReturnsEmptyDiff() async throws {
        guard let rawServerBin = ProcessInfo.processInfo.environment["AFDESK_SERVER_BIN"]?
            .trimmingCharacters(in: .whitespacesAndNewlines),
              !rawServerBin.isEmpty,
              FileManager.default.isExecutableFile(atPath: rawServerBin) else {
            return XCTFail("AFDESK_SERVER_BIN must point to an executable af-desk-server binary")
        }
        let workDir = FileManager.default.temporaryDirectory
            .appendingPathComponent("af-ios-3373-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: workDir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: workDir) }
        let fakeGh = workDir.appendingPathComponent("fake-gh.py")
        let ghScript = """
        #!/usr/bin/env python3
        import json, sys
        args = sys.argv[1:]
        if args[:2] == ["issue", "list"]:
            print(json.dumps([{
                "number": 42,
                "title": "로그인 버그",
                "state": "OPEN",
                "url": "https://github.com/acme/demo/issues/42",
                "labels": [],
                "author": {"login": "tester"},
                "body": "재현",
                "comments": [],
                "createdAt": "2026-12-01T00:00:00Z",
                "updatedAt": "2026-12-01T00:00:00Z",
                "closedAt": None,
                "stateReason": None,
            }]))
        elif args[:2] == ["pr", "list"]:
            print("[]")
        else:
            sys.exit(1)
        """
        try ghScript.write(to: fakeGh, atomically: true, encoding: .utf8)
        try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: fakeGh.path)
        let providerScript = """
        #!/usr/bin/env python3
        import json, sys
        args = sys.argv[1:]
        if "--version" in args:
            print("2.1.353 (Claude Code)")
            sys.exit(0)
        if args[:2] == ["auth", "status"]:
            print(json.dumps({"loggedIn": True, "authMethod": "oauth"}))
            sys.exit(0)
        if "--input-format" in args:
            _ = sys.stdin.readline()
        else:
            _ = sys.stdin.read()
        if "exec" in args:
            print(json.dumps({"type": "thread.started", "thread_id": "ios-3373"}))
            print(json.dumps({"type": "item.completed", "item": {"id": "m1", "type": "agent_message", "text": "DONE"}}))
            print(json.dumps({"type": "turn.completed", "usage": {"input_tokens": 1, "output_tokens": 1}}))
        else:
            print(json.dumps({"type": "assistant", "message": {"content": [{"type": "text", "text": "DONE"}]}}))
            print(json.dumps({"type": "result", "subtype": "success", "is_error": False, "session_id": "ios-3373", "result": "DONE"}))
        """
        let migrationsDir = repoRootFromTestFile()
            .appendingPathComponent("server-rs/crates/af-desk-db/migrations", isDirectory: true)
        let server = try RealAfDeskServerHandle.start(
            serverBinPath: rawServerBin,
            migrationsDir: migrationsDir,
            providerScriptOverride: providerScript,
            extraEnvironment: ["AFDESK_TEST_GH_BIN": fakeGh.path],
            prepare: { try Self.prepareToolProjects(root: $0, home: $1) }
        )
        let api = AgentFlowAPIClient()
        let profileStore = RemoteProfileStore(tokenStore: RealServerTokenStore(), apiClient: api)
        let profile = RemoteHostProfile(
            id: "ios-3373-\(server.baseURL.absoluteString)",
            label: "Real3373",
            baseURL: server.baseURL,
            scope: .standard
        )
        var caught: Error?
        do {
            _ = try await Self.postJSON(url: server.baseURL.appendingPathComponent("/api/setup/complete"), token: server.token, body: [:])
            let token = try await SubagentStopRealServerTests.pairMobileToken(
                baseURL: server.baseURL, ownerToken: server.token, scope: "mobile:standard", deviceName: "iOS 3373"
            )
            try await profileStore.saveProfile(profile, bearerToken: token)
            _ = try await profileStore.selectProfile(id: profile.id)
            let repo = LiveAgentFlowRepository(apiClient: api, profileStore: profileStore, signer: RealServerStubSigner())

            let createdProject = try await Self.postJSON(
                url: server.baseURL.appendingPathComponent("/api/projects"),
                token: server.token,
                body: [
                    "name": "이슈 시험", "path": workDir.path, "kind": "github",
                    "github": ["owner": "acme", "repo": "demo"]
                ]
            )
            let projectId = try XCTUnwrap((createdProject["project"] as? [String: Any])?["id"] as? String)
            let synced = try await Self.postJSON(
                url: server.baseURL.appendingPathComponent("/api/projects/\(projectId)/github/sync"),
                token: server.token,
                body: [:]
            )
            XCTAssertEqual(synced["syncedIssues"] as? Int, 1)

            _ = try await Self.postJSON(
                url: server.baseURL.appendingPathComponent("/api/sessions"),
                token: server.token,
                body: [
                    "projectId": projectId, "cwd": workDir.path, "title": "기존 이슈 대화",
                    "provider": "claude", "role": "agent", "autonomy": "supervised",
                    "issue": [
                        "number": 42, "repo": "acme/demo", "title": "로그인 버그",
                        "url": "https://github.com/acme/demo/issues/42"
                    ]
                ]
            )

            let client = LiveNewProjectSessionClient(workspace: repo.workspace(for: profile))
            let viewModel = NewProjectSessionViewModel()
            viewModel.activateProject(projectId: projectId, hostId: profile.id, isLocked: false, client: client)
            var matchedIssue: StarterIssueItem?
            try await waitUntil(description: "starter issue list loaded") {
                guard case .loaded(let list) = viewModel.cardState.loadState else { return false }
                matchedIssue = list.items.first { $0.number == 42 && $0.repo == "acme/demo" }
                return matchedIssue != nil
            }
            let issue42 = try XCTUnwrap(matchedIssue)
            XCTAssertTrue(viewModel.selectIssueForDraft(issue42, projectId: projectId, hostId: profile.id))
            let sentSession = await viewModel.submitExplicitSend(
                projectId: projectId, hostId: profile.id, canCompose: true, client: client
            )
            let createdSession = try XCTUnwrap(sentSession)
            let (sessStatus, sessDetail) = try await SubagentStopRealServerTests.requestJSON(
                method: "GET",
                url: server.baseURL.appendingPathComponent("/api/sessions/\(createdSession.id)"),
                token: server.token,
                body: nil
            )
            XCTAssertEqual(sessStatus, 200)
            let storedSession = try XCTUnwrap(sessDetail["session"] as? [String: Any])
            XCTAssertEqual(storedSession["workKey"] as? String, "issue:acme/demo#42")
            let storedIssue = try XCTUnwrap(storedSession["issue"] as? [String: Any])
            XCTAssertEqual(storedIssue["number"] as? Int, 42)
            XCTAssertEqual(storedIssue["repo"] as? String, "acme/demo")

            let noFileCreated = try await Self.postJSON(
                url: server.baseURL.appendingPathComponent("/api/sessions"),
                token: server.token,
                body: [
                    "projectId": projectId, "cwd": workDir.path, "title": "파일 기록 없음",
                    "provider": "claude", "role": "agent", "autonomy": "supervised",
                    "startMeta": ["af_run": "run-no-files"]
                ]
            )
            let noFileSessionId = try XCTUnwrap((noFileCreated["session"] as? [String: Any])?["id"] as? String ?? noFileCreated["id"] as? String)
            let (diffStatus, diffBody) = try await SubagentStopRealServerTests.requestJSON(
                method: "POST",
                url: server.baseURL.appendingPathComponent("/api/sessions/\(noFileSessionId)/diff"),
                token: server.token,
                body: ["kind": "session"]
            )
            XCTAssertEqual(diffStatus, 409)
            XCTAssertEqual((diffBody["error"] as? [String: Any])?["code"] as? String, "session_file_evidence_unavailable")

            let surfaces = LiveSurfaceRepository(apiClient: api, profileStore: profileStore, approvals: repo)
            let evidence = try await surfaces.fetchEvidence(
                project: projectId, run: "run-no-files", state: .idle, title: "파일 기록 없음", pullRequests: []
            )
            XCTAssertEqual(evidence.projectId, projectId)
            XCTAssertEqual(evidence.runId, "run-no-files")
            XCTAssertTrue(evidence.diffFiles.isEmpty)
            XCTAssertTrue(evidence.visualItems.isEmpty)

            let card = BoardCard(
                id: "card-no-files", title: "파일 기록 없음", cardState: .idle, waitingKind: .none,
                origin: .afRun(project: projectId, run: "run-no-files"), characterSeed: "run-no-files"
            )
            let reducer = EvidenceReducer()
            let opened = reducer.reduce(state: EvidenceState(), intent: .open(card))
            guard case .fetchEvidence(_, _, _, _, let gen)? = opened.effects.first else {
                return XCTFail("Expected fetchEvidence effect")
            }
            let finished = reducer.reduce(state: opened.state, intent: .loaded(evidence, generation: gen))
            XCTAssertNil(finished.state.errorMessage)
            XCTAssertFalse(finished.state.isLoading)
            XCTAssertEqual(finished.state.evidence?.diffFiles, [])
        } catch {
            caught = error
        }
        await server.stop()
        try? await profileStore.deleteProfile(id: profile.id)
        if let caught { throw caught }
    }
}
#endif
