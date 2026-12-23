@testable import AgentFlowData
import AgentFlowDomain
@testable import AgentFlowFeatures
import Foundation
import XCTest

#if os(macOS)
@MainActor
final class QueuedMessageRealServerTests: XCTestCase {
    private func wait(_ message: String, _ condition: () async throws -> Bool) async throws {
        let deadline = Date().addingTimeInterval(15)
        while Date() < deadline {
            if try await condition() { return }
            try await Task.sleep(for: .milliseconds(50))
        }
        XCTFail("기다렸지만 바뀌지 않았습니다: \(message)")
    }

    private func owner(_ server: RealAfDeskServerHandle, _ path: String, _ body: sending [String: Any]) async throws -> [String: Any] {
        let (status, reply) = try await SubagentStopRealServerTests.requestJSON(
            method: "POST", url: server.baseURL.appendingPathComponent(path), token: server.token, body: body
        )
        XCTAssertTrue((200..<300).contains(status), "\(path) \(status) \(reply)")
        return reply
    }

    private func phone(_ server: RealAfDeskServerHandle, _ scope: MobileScope) async throws -> LiveAgentFlowRepository {
        let token = try await SubagentStopRealServerTests.pairMobileToken(
            baseURL: server.baseURL, ownerToken: server.token,
            scope: scope == .standard ? "mobile:standard" : "mobile:readonly", deviceName: "iOS \(scope.rawValue)"
        )
        let api = AgentFlowAPIClient(connectionIdStore: RealtimeConnectionIdStore())
        let profiles = RemoteProfileStore(tokenStore: RealServerTokenStore(), apiClient: api)
        let profile = RemoteHostProfile(
            id: "\(scope.rawValue)-\(server.baseURL.absoluteString)", label: scope.rawValue, baseURL: server.baseURL, scope: scope
        )
        try await profiles.saveProfile(profile, bearerToken: token)
        _ = try await profiles.selectProfile(id: profile.id)
        return LiveAgentFlowRepository(apiClient: api, profileStore: profiles, signer: RealServerStubSigner())
    }

    private func withQueuedMessage(
        _ body: (RealAfDeskServerHandle, String, LiveAgentFlowRepository, ProjectSessionStore) async throws -> Void
    ) async throws {
        let binary = try XCTUnwrap(
            ProcessInfo.processInfo.environment["AFDESK_SERVER_BIN"],
            "AFDESK_SERVER_BIN must point to an executable af-desk-server binary"
        )
        var root = URL(fileURLWithPath: #filePath)
        for _ in 0..<7 { root.deleteLastPathComponent() }
        let folder = FileManager.default.temporaryDirectory.appendingPathComponent("af-ios-queue-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: folder) }
        let server = try RealAfDeskServerHandle.start(
            serverBinPath: binary,
            migrationsDir: root.appendingPathComponent("server-rs/crates/af-desk-db/migrations", isDirectory: true)
        )
        do {
            _ = try await owner(server, "/api/setup/complete", [:])
            let created = try await owner(server, "/api/sessions", [
                "cwd": folder.path, "title": "줄 선 말", "provider": "claude", "role": "agent", "autonomy": "supervised"
            ])
            let sessionId = try XCTUnwrap((created["session"] as? [String: Any])?["id"] as? String ?? created["id"] as? String)
            let repository = try await phone(server, .standard)
            let store = AppStores.makeProjectSessionStore(projectRepo: repository)
            store.send(.open(sessionId: sessionId, projectName: "", cachedSession: nil))
            for text in ["HOLD_TURN_MARKER", "둘째 말"] {
                store.send(.updateComposer(text))
                store.send(.sendMessage)
                try await wait(text) { !store.state.isSending && store.state.messages.contains { $0.rawText == text } }
                try await wait("답하는 중") { FileManager.default.fileExists(atPath: server.holdingFile.path) }
            }
            try await wait("줄 선 표시") { store.state.messages.last?.delivery == .queued }
            XCTAssertEqual(store.state.messages.last?.rawText, "둘째 말")
            try await body(server, sessionId, repository, store)
        } catch {
            await server.stop()
            throw error
        }
        await server.stop()
    }

    func testAQueuedMessageIsMarkedAfterReopeningAndBecomesOrdinaryWhenAnswered() async throws {
        try await withQueuedMessage { server, sessionId, _, _ in
            let viewer = try await phone(server, .readonly)
            let reopened = try await viewer.fetchSessionDetail(sessionId: sessionId)
            XCTAssertEqual(reopened.messages.last?.delivery, .queued)
            XCTAssertEqual(reopened.messages.last?.unsentNotice, "답변이 끝나면 이어서 볼게요")

            try Data().write(to: server.releaseFile)
            try await wait("둘째 답") { try await viewer.fetchSessionDetail(sessionId: sessionId).session.status == "idle" }
            let answered = try await viewer.fetchSessionDetail(sessionId: sessionId).messages
            XCTAssertEqual(answered.filter { $0.role == .user }.map(\.rawText), ["HOLD_TURN_MARKER", "둘째 말"])
            XCTAssertTrue(answered.allSatisfy { $0.delivery == .sent })
        }
    }

    func testAMessageDroppedByStoppingIsNotShownAsSent() async throws {
        try await withQueuedMessage { _, sessionId, repository, store in
            store.send(.interruptSession)
            try await wait("보내지 않은 말") { store.state.messages.contains { $0.delivery == .dropped } }
            let dropped = try XCTUnwrap(store.state.messages.first { $0.delivery == .dropped })
            XCTAssertEqual(dropped.returnableText, "둘째 말")
            XCTAssertEqual(dropped.unsentNotice, "보내지 않은 말이에요.")
            store.send(.updateComposer(ProjectSessionMessage.returnedDraft("쓰던 글", unsent: "둘째 말")))
            let saved = try await repository.fetchSessionDetail(sessionId: sessionId).messages.filter { $0.role == .user }
            XCTAssertEqual(saved.map(\.rawText), ["HOLD_TURN_MARKER", "둘째 말"])
            XCTAssertEqual(saved.map(\.delivery), [.sent, .dropped])
        }
    }

    private func refusalCode(_ operation: () async throws -> Void) async -> String {
        do {
            try await operation()
            return "accepted"
        } catch DomainError.serverRefused(let code, _) {
            return code
        } catch {
            return "\(error)"
        }
    }

    func testThePhoneIsToldWhyTheServerKeepsTheMessageAndSeesTheOwnersDelete() async throws {
        try await withQueuedMessage { server, sessionId, repository, store in
            let queueId = try XCTUnwrap(store.state.messages.last?.queueId)
            let active = await repository.profileStore.activeProfile()
            let client = repository.workspace(for: try XCTUnwrap(active))

            let sendCode = await refusalCode { try await client.sendQueuedMessage(sessionId: sessionId, queueId: queueId) }
            XCTAssertEqual(sendCode, "unsupported")
            let deleteCode = await refusalCode { try await client.deleteQueuedMessage(sessionId: sessionId, queueId: queueId) }
            XCTAssertEqual(deleteCode, "owner_required")

            let readonly = try await SubagentStopRealServerTests.pairMobileToken(
                baseURL: server.baseURL, ownerToken: server.token, scope: "mobile:readonly", deviceName: "iOS 보기 전용"
            )
            let path = "/api/sessions/\(sessionId)/queue/\(queueId)"
            let (readonlyStatus, _) = try await SubagentStopRealServerTests.requestJSON(
                method: "DELETE", url: server.baseURL.appendingPathComponent(path), token: readonly, body: nil
            )
            XCTAssertEqual(readonlyStatus, 403)
            let kept = try await repository.fetchSessionDetail(sessionId: sessionId).messages
            XCTAssertEqual(kept.last?.queueId, queueId)

            let (ownerStatus, _) = try await SubagentStopRealServerTests.requestJSON(
                method: "DELETE", url: server.baseURL.appendingPathComponent(path), token: server.token, body: nil
            )
            XCTAssertEqual(ownerStatus, 200)
            store.send(.forceRefresh)
            try await wait("지운 말") { !store.state.messages.contains { $0.rawText == "둘째 말" } }
        }
    }
}
#endif
