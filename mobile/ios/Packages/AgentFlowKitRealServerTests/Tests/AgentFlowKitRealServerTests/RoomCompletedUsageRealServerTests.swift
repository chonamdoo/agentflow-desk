@testable import AgentFlowData
import AgentFlowDomain
@testable import AgentFlowFeatures
import Foundation
import XCTest

#if os(macOS)
final class RoomCompletedUsageRealServerTests: XCTestCase {
    private func repoRoot() -> URL {
        var url = URL(fileURLWithPath: #filePath)
        for _ in 0..<7 { url.deleteLastPathComponent() }
        return url
    }

    private static let provider = """
    #!/bin/sh
    set -eu
    CLI_ARGS="$*"
    cat >/dev/null 2>&1 || true
    case "$CLI_ARGS" in
      *exec*)
        printf '{"type":"thread.started","thread_id":"ios-usage-thread"}\\n'
        printf '{"type":"item.completed","item":{"id":"m1","type":"agent_message","text":"USAGE_DONE"}}\\n'
        printf '{"type":"turn.completed","usage":{"input_tokens":900,"output_tokens":300}}\\n'
        ;;
      *)
        printf '{"type":"result","subtype":"success","session_id":"ios-usage-session","result":"USAGE_DONE","usage":{"input_tokens":900,"output_tokens":300}}\\n'
        ;;
    esac
    """

    private static func post(_ server: RealAfDeskServerHandle, _ path: String, _ body: [String: Any]) async throws {
        var req = URLRequest(url: server.baseURL.appendingPathComponent(path))
        req.httpMethod = "POST"
        req.setValue("Bearer \(server.token)", forHTTPHeaderField: "Authorization")
        req.setValue("application/json", forHTTPHeaderField: "Content-Type")
        req.httpBody = try JSONSerialization.data(withJSONObject: body)
        let (data, response) = try await URLSession.shared.data(for: req)
        let status = (response as? HTTPURLResponse)?.statusCode ?? 0
        XCTAssertLessThan(status, 300, "POST \(path) HTTP \(status): \(String(data: data, encoding: .utf8) ?? "")")
    }

    @MainActor
    func testCompletedRoomTurnRefreshesRemainingBudgetFromServerAndKeepsDraft() async throws {
        guard let bin = ProcessInfo.processInfo.environment["AFDESK_SERVER_BIN"]?
            .trimmingCharacters(in: .whitespacesAndNewlines),
              FileManager.default.isExecutableFile(atPath: bin) else {
            return XCTFail("AFDESK_SERVER_BIN must point to an executable af-desk-server binary")
        }
        let server = try RealAfDeskServerHandle.start(
            serverBinPath: bin,
            migrationsDir: repoRoot().appendingPathComponent("server-rs/crates/af-desk-db/migrations", isDirectory: true),
            providerScriptOverride: Self.provider
        )
        let profileStore = RemoteProfileStore(tokenStore: RealServerTokenStore())
        let profile = RemoteHostProfile(id: server.baseURL.absoluteString, label: "RoomUsage", baseURL: server.baseURL, scope: .standard)
        var listener: Task<Void, Never>?
        var caught: Error?
        do {
            try await profileStore.saveProfile(profile, bearerToken: server.token)
            _ = try await profileStore.selectProfile(id: profile.id)
            try await Self.post(server, "/api/setup/complete", [:])
            for bot in ["writer", "editor"] {
                try await Self.post(server, "/api/bots", ["botId": bot, "displayName": bot, "role": bot, "kind": "assistant", "autonomyLevel": 1])
            }
            let roomId = "room-usage"
            try await Self.post(server, "/api/bots/rooms", [
                "roomId": roomId, "name": roomId, "mode": "coordinator", "coordinatorBotId": "writer",
                "members": ["writer", "editor"], "autoRun": false, "chainTokenBudget": 50_000
            ])
            let repo = LiveAgentFlowRepository(apiClient: AgentFlowAPIClient(), profileStore: profileStore, signer: RealServerStubSigner())
            let reducer = RoomDetailReducer()
            let initial = try await repo.fetchRoomDetail(roomId: roomId)
            XCTAssertEqual(initial.activeChainTokensUsed, 0)
            var state = RoomDetailState(roomId: roomId, room: initial, composerText: "다음 초안")

            let realtime = LiveDeskRoomRealtimeClient(profileStore: profileStore)
            let events = AsyncStream<DeskRoomEvent>.makeStream()
            listener = Task {
                for await event in realtime.streamRoomEvents(roomId: roomId) {
                    events.continuation.yield(event)
                }
            }
            try await Task.sleep(for: .milliseconds(500))

            _ = try await repo.sendRoomMessage(
                roomId: roomId, content: "요약해 줘", turnSeq: nil, targetBotId: nil, attachments: [],
                sendMode: nil, resume: false, deepDrill: nil, replyTarget: .bot(botId: "writer", displayName: "writer")
            )

            let timeout = Task {
                try? await Task.sleep(for: .seconds(20))
                events.continuation.finish()
            }
            defer { timeout.cancel() }
            var usageEffect: RoomDetailEffect?
            var iterator = events.stream.makeAsyncIterator()
            while usageEffect == nil, let event = await iterator.next() {
                let result = reducer.reduce(state: state, intent: .realtimeEvent(event, receivedAt: Date()))
                state = result.state
                usageEffect = result.effects.first { if case .fetchCompletedUsage = $0 { true } else { false } }
            }
            let effectRoomId = try XCTUnwrap(
                usageEffect.flatMap { if case let .fetchCompletedUsage(roomId) = $0 { roomId } else { nil } },
                "room.completed from /ws never produced fetchCompletedUsage; state=\(String(describing: state.room?.state))"
            )
            XCTAssertEqual(effectRoomId, roomId)
            XCTAssertTrue(state.room?.isCompleted == true)

            var dispatched: [RoomDetailIntent] = []
            await AppStores.handleFetchCompletedUsageEffect(
                roomId: effectRoomId,
                roomRepo: repo,
                isCurrent: { true },
                notifyIfUnauthorized: { error in XCTFail("unexpected unauthorized check for \(error)") },
                dispatch: { dispatched.append($0) }
            )
            for intent in dispatched { state = reducer.reduce(state: state, intent: intent).state }

            let saved = try await repo.fetchRoomDetail(roomId: roomId)
            XCTAssertGreaterThan(saved.activeChainTokensUsed, 0)
            XCTAssertEqual(state.room?.activeChainTokensUsed, saved.activeChainTokensUsed)
            XCTAssertEqual(state.room?.activeChainTokenBudget, 50_000)
            let room = try XCTUnwrap(state.room)
            XCTAssertEqual(
                RoomDetailView.tokenBudgetLabel(used: room.activeChainTokensUsed, budget: room.activeChainTokenBudget),
                RoomDetailView.tokenBudgetLabel(used: saved.activeChainTokensUsed, budget: 50_000)
            )
            XCTAssertNotEqual(
                RoomDetailView.tokenBudgetLabel(used: room.activeChainTokensUsed, budget: room.activeChainTokenBudget),
                RoomDetailView.tokenBudgetLabel(used: 0, budget: 50_000)
            )
            XCTAssertEqual(state.composerText, "다음 초안")
        } catch {
            caught = error
        }
        listener?.cancel()
        await server.stop()
        try? await profileStore.deleteProfile(id: profile.id)
        if let caught { throw caught }
    }
}
#endif
