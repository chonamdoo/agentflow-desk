import AgentFlowAGUI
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

    private static func providerScript(reply: String) throws -> String {
        func line(_ object: [String: Any]) throws -> String {
            let data = try JSONSerialization.data(withJSONObject: object, options: [.sortedKeys, .withoutEscapingSlashes])
            return String(decoding: data, as: UTF8.self)
        }
        let thread = try line(["type": "thread.started", "thread_id": "ios-dc3-thread"])
        let message = try line(["type": "item.completed", "item": ["id": "m1", "type": "agent_message", "text": reply]])
        let done = try line(["type": "turn.completed", "usage": ["input_tokens": 1, "output_tokens": 1]])
        let result = try line(["type": "result", "subtype": "success", "session_id": "ios-dc3-session", "result": reply])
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

    private static func postJSON(url: URL, token: String, body: [String: Any]) async throws -> [String: Any] {
        var req = URLRequest(url: url)
        req.httpMethod = "POST"
        req.setValue("Bearer \(token)", forHTTPHeaderField: "Authorization")
        req.setValue("application/json", forHTTPHeaderField: "Content-Type")
        req.httpBody = try JSONSerialization.data(withJSONObject: body)
        let (data, response) = try await URLSession.shared.data(for: req)
        let status = (response as? HTTPURLResponse)?.statusCode ?? 0
        XCTAssertLessThan(status, 300, "POST \(url.path) failed with HTTP \(status): \(String(data: data, encoding: .utf8) ?? "")")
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
}
#endif
