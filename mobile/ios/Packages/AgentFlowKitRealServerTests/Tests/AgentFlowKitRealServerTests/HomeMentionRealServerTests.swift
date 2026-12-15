@testable import AgentFlowData
import AgentFlowDomain
@testable import AgentFlowFeatures
import Foundation
import XCTest

#if os(macOS)
final class HomeMentionRealServerTests: XCTestCase {
    private func repoRoot() -> URL {
        var url = URL(fileURLWithPath: #filePath)
        for _ in 0..<7 { url.deleteLastPathComponent() }
        return url
    }

    private static func post(_ server: RealAfDeskServerHandle, _ path: String, _ body: [String: Any]) async throws -> [String: Any] {
        var req = URLRequest(url: server.baseURL.appendingPathComponent(path))
        req.httpMethod = "POST"
        req.setValue("Bearer \(server.token)", forHTTPHeaderField: "Authorization")
        req.setValue("application/json", forHTTPHeaderField: "Content-Type")
        req.httpBody = try JSONSerialization.data(withJSONObject: body)
        let (data, response) = try await URLSession.shared.data(for: req)
        let status = (response as? HTTPURLResponse)?.statusCode ?? 0
        XCTAssertLessThan(status, 300, "POST \(path) HTTP \(status): \(String(data: data, encoding: .utf8) ?? "")")
        return (try JSONSerialization.jsonObject(with: data) as? [String: Any]) ?? [:]
    }

    @MainActor
    func testHomeComposerMentionPickReachesTheChosenBotOnTheRealServer() async throws {
        guard let bin = ProcessInfo.processInfo.environment["AFDESK_SERVER_BIN"]?
            .trimmingCharacters(in: .whitespacesAndNewlines),
              FileManager.default.isExecutableFile(atPath: bin) else {
            return XCTFail("AFDESK_SERVER_BIN must point to an executable af-desk-server binary")
        }
        let server = try RealAfDeskServerHandle.start(
            serverBinPath: bin,
            migrationsDir: repoRoot().appendingPathComponent("server-rs/crates/af-desk-db/migrations", isDirectory: true)
        )
        let profileStore = RemoteProfileStore(tokenStore: RealServerTokenStore())
        let profile = RemoteHostProfile(id: server.baseURL.absoluteString, label: "HomeMention", baseURL: server.baseURL, scope: .standard)
        var caught: Error?
        do {
            try await profileStore.saveProfile(profile, bearerToken: server.token)
            _ = try await profileStore.selectProfile(id: profile.id)
            _ = try await Self.post(server, "/api/setup/complete", [:])
            for (botId, slug, name) in [("bot-qa", "qa", "QA"), ("bot-qa-review", "qa-review", "QA Review")] {
                _ = try await Self.post(server, "/api/bots", [
                    "botId": botId, "slug": slug, "displayName": name, "role": "검토", "kind": "assistant", "autonomyLevel": 1
                ])
            }
            let repo = LiveAgentFlowRepository(apiClient: AgentFlowAPIClient(), profileStore: profileStore, signer: RealServerStubSigner())
            let roster = BotsReducer().reduce(state: BotsState(bots: []), intent: .loaded(try await repo.fetchBots())).state
            XCTAssertEqual(Set(roster.bots.map(\.slug)), ["qa", "qa-review"])

            let reducer = OrchestratorReducer()
            let typed = OrchestratorState(composerText: "상태 점검 @qa-r")
            let candidate = try XCTUnwrap(
                HomeComposerStateHelper.botMentions(typed, roster: roster, canSubmit: true).first { $0.botId == "bot-qa-review" }
            )
            let picked = HomeComposerStateHelper.mentionDraft(candidate, in: typed.composerText)
            var state = reducer.reduce(state: typed, intent: .updateComposer(picked, pickedBot: candidate)).state
            state = reducer.reduce(state: state, intent: .updateComposer(picked + "부탁해")).state
            XCTAssertEqual(state.pickedHomeBot?.botId, "bot-qa-review")
            XCTAssertFalse(HomeComposerStateHelper.pickedBotUnavailable(state, roster: roster, hostMode: nil))

            let stale = RoomMentionParser.MentionCandidate(botId: "bot-gone", slug: "qa", displayName: "QA")
            let stalePick = reducer.reduce(state: state, intent: .updateComposer("상태 점검 @qa ", pickedBot: stale)).state
            XCTAssertTrue(HomeComposerStateHelper.pickedBotUnavailable(stalePick, roster: roster, hostMode: nil))
            let edited = reducer.reduce(state: stalePick, intent: .updateComposer("상태 점검 @qa-review 부탁해")).state
            XCTAssertNil(edited.pickedHomeBot)
            XCTAssertFalse(HomeComposerStateHelper.pickedBotUnavailable(edited, roster: roster, hostMode: nil))

            let submit = reducer.reduce(state: edited, intent: .submitPrompt)
            guard case let .sendPrompt(text, attachments, model, _, _)? = submit.effects.first else {
                return XCTFail("Expected a sendPrompt effect, got \(submit.effects)")
            }
            XCTAssertEqual(text, "상태 점검 @qa-review 부탁해")
            let receipt = try await repo.sendOrchestratorPrompt(text, model: model, attachments: attachments)
            let sessionId = try XCTUnwrap(receipt.sessionId)

            let deadline = Date().addingTimeInterval(20)
            var replies: [String] = []
            while Date() < deadline {
                replies = try await repo.fetchSessionDetail(sessionId: sessionId).messages
                    .filter { $0.role != .user }.map(\.content)
                if !replies.isEmpty { break }
                try await Task.sleep(for: .milliseconds(100))
            }
            XCTAssertTrue(replies.contains { $0.hasPrefix("**[QA Review]**") }, "server replies: \(replies)")
            XCTAssertFalse(replies.contains { $0.hasPrefix("**[QA]**") }, "server replies: \(replies)")
        } catch {
            caught = error
        }
        await server.stop()
        try? await profileStore.deleteProfile(id: profile.id)
        if let caught { throw caught }
    }
}
#endif
