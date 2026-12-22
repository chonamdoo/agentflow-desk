@testable import AgentFlowData
import AgentFlowDomain
@testable import AgentFlowFeatures
import Foundation
import XCTest

#if os(macOS)
@MainActor
final class PhoneActionsRealServerTests: XCTestCase {
    private struct Desk: Sendable {
        let baseURL: URL
        let token: String

        init(_ server: RealAfDeskServerHandle) {
            baseURL = server.baseURL
            token = server.token
        }
    }

    private struct Phone {
        let api: AgentFlowAPIClient
        let profiles: RemoteProfileStore
        let profile: RemoteHostProfile
        let token: String

        var repository: LiveAgentFlowRepository {
            LiveAgentFlowRepository(apiClient: api, profileStore: profiles, signer: RealServerStubSigner())
        }
    }

    private func startServer(providerScript: String? = nil) throws -> sending RealAfDeskServerHandle {
        let binary = try XCTUnwrap(
            ProcessInfo.processInfo.environment["AFDESK_SERVER_BIN"],
            "AFDESK_SERVER_BIN must point to an executable af-desk-server binary"
        )
        var root = URL(fileURLWithPath: #filePath)
        for _ in 0..<7 { root.deleteLastPathComponent() }
        return try RealAfDeskServerHandle.start(
            serverBinPath: binary,
            migrationsDir: root.appendingPathComponent("server-rs/crates/af-desk-db/migrations", isDirectory: true),
            providerScriptOverride: providerScript
        )
    }

    private func owner(
        _ server: Desk,
        _ method: String,
        _ path: String,
        _ body: sending [String: Any]
    ) async throws -> [String: Any] {
        let (status, reply) = try await SubagentStopRealServerTests.requestJSON(
            method: method, url: server.baseURL.appendingPathComponent(path), token: server.token, body: body
        )
        XCTAssertTrue((200..<300).contains(status), "\(method) \(path) \(status) \(reply)")
        return reply
    }

    private func pair(_ server: Desk, scope: MobileScope) async throws -> Phone {
        let token = try await SubagentStopRealServerTests.pairMobileToken(
            baseURL: server.baseURL,
            ownerToken: server.token,
            scope: scope == .standard ? "mobile:standard" : "mobile:readonly",
            deviceName: "iOS \(scope.rawValue)"
        )
        let api = AgentFlowAPIClient(connectionIdStore: RealtimeConnectionIdStore())
        let profiles = RemoteProfileStore(tokenStore: RealServerTokenStore(), apiClient: api)
        let profile = RemoteHostProfile(
            id: "\(scope.rawValue)-\(server.baseURL.absoluteString)",
            label: scope.rawValue,
            baseURL: server.baseURL,
            scope: scope
        )
        try await profiles.saveProfile(profile, bearerToken: token)
        _ = try await profiles.selectProfile(id: profile.id)
        return Phone(api: api, profiles: profiles, profile: profile, token: token)
    }

    private func wait(_ message: String, _ condition: () async throws -> Bool) async throws {
        let deadline = Date().addingTimeInterval(15)
        while Date() < deadline {
            if try await condition() { return }
            try await Task.sleep(for: .milliseconds(50))
        }
        XCTFail("기다렸지만 바뀌지 않았습니다: \(message)")
    }

    private static func askingCLI(replyLog: String) -> String {
        """
        #!/usr/bin/env python3
        import json, sys

        if "--version" in sys.argv[1:]:
            print("2.1.353 (Claude Code)")
            sys.exit(0)
        if sys.argv[1:3] == ["auth", "status"]:
            print(json.dumps({"loggedIn": True, "authMethod": "oauth"}))
            sys.exit(0)

        def emit(obj):
            sys.stdout.write(json.dumps(obj) + "\\n")
            sys.stdout.flush()

        sys.stdin.readline()
        emit({"type": "control_request", "request_id": "req-ios-question", "request": {
            "subtype": "can_use_tool", "tool_name": "AskUserQuestion", "input": {"questions": [{
                "header": "설정 변경", "question": "기존 설정을 유지할까요?",
                "options": [{"label": "유지", "description": "현재 설정 유지"}, {"label": "변경", "description": "새 설정 적용"}],
                "multiSelect": False, "allowFreeText": False}]}}})
        reply = json.loads(sys.stdin.readline())
        with open(\(String(reflecting: replyLog)), "w", encoding="utf-8") as f:
            json.dump(reply.get("response", {}).get("response", {}), f, ensure_ascii=False)
        emit({"type": "assistant", "message": {"content": [{"type": "text", "text": "끝"}]}})
        emit({"type": "result", "subtype": "success", "is_error": False, "result": "끝", "session_id": "claude-ios-question"})
        """
    }

    func testNotificationOpensTheSessionAndItsQuestionIsAnsweredFromThePhone() async throws {
        let workDir = FileManager.default.temporaryDirectory
            .appendingPathComponent("af-ios-question-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: workDir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: workDir) }
        let replyLog = workDir.appendingPathComponent("reply.json")
        let server = try startServer(providerScript: Self.askingCLI(replyLog: replyLog.path))
        do {
            try await answerQuestion(on: Desk(server), workDir: workDir, replyLog: replyLog)
        } catch {
            await server.stop()
            throw error
        }
        await server.stop()
    }

    private func answerQuestion(on server: Desk, workDir: URL, replyLog: URL) async throws {
        _ = try await owner(server, "POST", "/api/setup/complete", [:])
        let project = try await owner(server, "POST", "/api/projects", ["name": "질문 시험", "path": workDir.path])
        let projectId = try XCTUnwrap((project["project"] as? [String: Any])?["id"] as? String ?? project["id"] as? String)
        let created = try await owner(server, "POST", "/api/sessions", [
            "projectId": projectId, "cwd": workDir.path, "title": "질문 대화",
            "provider": "claude", "role": "agent", "autonomy": "supervised"
        ])
        let sessionId = try XCTUnwrap((created["session"] as? [String: Any])?["id"] as? String ?? created["id"] as? String)
        let phone = try await pair(server, scope: .standard)
        let viewer = try await pair(server, scope: .readonly)
        let repository = phone.repository
        _ = try await repository.sendSessionMessage(sessionId: sessionId, text: "설정 변경을 진행해줘", model: nil)
        try await wait("질문") { try await repository.fetchSessionDetail(sessionId: sessionId).userQuestions.first?.status == .pending }

        let surfaces = LiveSurfaceRepository(apiClient: phone.api, profileStore: phone.profiles, approvals: repository)
        let notifications = try await surfaces.fetchNotifications()
        let notice = try XCTUnwrap(notifications.first { $0.sessionId == sessionId })
        let router = AppRouter()
        router.selectedTab = .home
        router.openNotification(notice, bots: [], projects: [])
        guard case .projectSession(_, let openedId, _, _) = router.homePath.last else {
            return XCTFail("알림이 대화를 열지 않았습니다: \(router.homePath)")
        }
        XCTAssertEqual(openedId, sessionId)

        let store = AppStores.makeProjectSessionStore(projectRepo: repository)
        store.send(.open(sessionId: openedId, projectName: "", cachedSession: nil))
        try await wait("화면의 질문") { store.state.userQuestions.count == 1 }
        let item = try XCTUnwrap(store.state.userQuestions.first)
        let question = try XCTUnwrap(item.questions.first)
        XCTAssertEqual(question.options.map(\.label), ["유지", "변경"])
        XCTAssertFalse(question.allowsFreeText)

        let (refused, _) = try await SubagentStopRealServerTests.requestJSON(
            method: "POST",
            url: server.baseURL.appendingPathComponent("/api/sessions/\(sessionId)/respond"),
            token: viewer.token,
            body: ["requestId": item.requestId, "response": ["kind": "answer", "answers": [question.id: [question.options[1].id]]]]
        )
        XCTAssertEqual(refused, 403)
        XCTAssertFalse(FileManager.default.fileExists(atPath: replyLog.path))

        store.send(.toggleQuestionOption(requestId: item.requestId, questionId: question.id, optionId: question.options[0].id))
        store.send(.answerQuestion(requestId: item.requestId))
        try await wait("답한 상태") { store.state.userQuestions.first?.status == .answered }
        XCTAssertEqual(store.state.userQuestions.first?.answers[question.id]?.map(question.displayAnswer), ["유지"])
        try await wait("CLI가 받은 답") { FileManager.default.fileExists(atPath: replyLog.path) }
        let received = try XCTUnwrap(JSONSerialization.jsonObject(with: Data(contentsOf: replyLog)) as? [String: Any])
        XCTAssertEqual(received["behavior"] as? String, "allow")
        let answers = (received["updatedInput"] as? [String: Any])?["answers"] as? [String: String]
        XCTAssertEqual(answers, ["기존 설정을 유지할까요?": "유지"])

        do {
            try await repository.respondToSessionQuestion(
                sessionId: sessionId, requestId: item.requestId, response: .answer([question.id: [question.options[1].id]])
            )
            XCTFail("끝난 질문에 다른 답을 받았습니다")
        } catch let DomainError.serverRefused(code, message) {
            guard case .closed = SessionQuestionPhase.refusal(code: code, message: message) else {
                return XCTFail("끝난 질문의 거절을 다시 보내기로 안내합니다: \(code)")
            }
        }
    }

    func testMemoryEditKeepsExpiryAndRefusesStaleAndReadonlyPhones() async throws {
        let server = try startServer()
        do {
            try await editMemory(on: Desk(server))
        } catch {
            await server.stop()
            throw error
        }
        await server.stop()
    }

    private func loaded(_ phone: Phone, botId: String, client: LiveBotDashboardMemoryClient) async -> BotDashboardMemoryViewModel {
        let viewModel = BotDashboardMemoryViewModel()
        await viewModel.loadAll(
            botId: botId, hostId: phone.profile.id, authContextKey: phone.profile.id, canMutate: true,
            mutationDisabledReason: nil, client: client, recallClient: nil, onUnauthorized: {}
        )
        return viewModel
    }

    private func editMemory(on server: Desk) async throws {
        _ = try await owner(server, "POST", "/api/setup/complete", [:])
        let created = try await owner(server, "POST", "/api/bots", [
            "botId": "bot-ios-edit", "slug": "ios-edit", "displayName": "기억 봇", "role": "검토", "kind": "assistant", "autonomyLevel": 1
        ])
        let botId = try XCTUnwrap((created["bot"] as? [String: Any])?["botId"] as? String)
        let expiry: Int64 = 4_102_444_800_000
        _ = try await owner(server, "POST", "/api/bots/\(botId)/memory", [
            "noteId": "n-edit", "title": "규칙", "body": "처음 내용", "expiresAt": expiry
        ])
        let phone = try await pair(server, scope: .standard)
        let client = LiveBotDashboardMemoryClient(api: phone.api, profileStore: phone.profiles)
        let first = await loaded(phone, botId: botId, client: client)
        let second = await loaded(phone, botId: botId, client: client)
        let note = try XCTUnwrap(first.memoryNotes.first { $0.noteId == "n-edit" })

        var edit = BotMemoryNoteEdit(note: note)
        edit.body = "휴대폰에서 고친 내용"
        let saved = await first.updateMemoryNote(note, edit: edit, client: client)
        XCTAssertTrue(saved, first.memoryError ?? "")
        let stored = try await client.listMemoryNotes(botId: botId, includeInactive: true)
        let updated = try XCTUnwrap(stored.first { $0.noteId == "n-edit" })
        XCTAssertEqual(updated.body, "휴대폰에서 고친 내용")
        XCTAssertEqual(updated.expiresAt, expiry)
        XCTAssertGreaterThan(updated.rev, note.rev)

        var stale = BotMemoryNoteEdit(note: note)
        stale.body = "늦게 저장한 내용"
        let overwritten = await second.updateMemoryNote(note, edit: stale, client: client)
        XCTAssertFalse(overwritten)
        XCTAssertEqual(second.memoryNotes.first { $0.noteId == "n-edit" }?.body, "휴대폰에서 고친 내용")
        XCTAssertEqual(second.memoryNotes.first { $0.noteId == "n-edit" }?.rev, updated.rev)

        let viewer = try await pair(server, scope: .readonly)
        let (viewerEdit, _) = try await SubagentStopRealServerTests.requestJSON(
            method: "PATCH", url: server.baseURL.appendingPathComponent("/api/bots/\(botId)/memory/n-edit"), token: viewer.token,
            body: ["expectedRev": updated.rev, "title": "규칙", "body": "보기 전용"]
        )
        XCTAssertEqual(viewerEdit, 403)
        let (phoneTone, _) = try await SubagentStopRealServerTests.requestJSON(
            method: "PUT", url: server.baseURL.appendingPathComponent("/api/bots/\(botId)/tone"), token: phone.token,
            body: ["fileName": "tone.md", "content": "짧게"]
        )
        XCTAssertEqual(phoneTone, 403)
        let final = try await client.listMemoryNotes(botId: botId, includeInactive: true)
        XCTAssertEqual(final.first { $0.noteId == "n-edit" }?.rev, updated.rev)
    }
}
#endif
