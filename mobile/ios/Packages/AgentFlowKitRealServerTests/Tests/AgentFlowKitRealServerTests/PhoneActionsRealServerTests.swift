@testable import AgentFlowData
import AgentFlowDomain
@testable import AgentFlowFeatures
import AppKit
import Factory
import Foundation
import SwiftUI
import XCTest

#if os(macOS)
@MainActor
final class PhoneActionsRealServerTests: XCTestCase {
    override func setUp() async throws { Self.clearSavedComputers() }
    override func tearDown() async throws { Self.clearSavedComputers() }

    private static func clearSavedComputers() {
        for key in ["agentflow.remote.profiles.v1", "agentflow.remote.activeProfileId.v1"] {
            UserDefaults.standard.removeObject(forKey: key)
        }
    }

    private static func storeWithoutComputers(api: AgentFlowAPIClient) async throws -> RemoteProfileStore {
        let store = RemoteProfileStore(tokenStore: RealServerTokenStore(), apiClient: api)
        for leftover in await store.loadProfiles() { try await store.deleteProfile(id: leftover.id) }
        return store
    }

    private struct Desk: Sendable {
        let baseURL: URL
        let token: String
        let holdingFile: URL
        let releaseFile: URL

        init(_ server: RealAfDeskServerHandle) {
            baseURL = server.baseURL
            token = server.token
            holdingFile = server.holdingFile
            releaseFile = server.releaseFile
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

    private func startServer(
        providerScript: String? = nil,
        prepare: (@Sendable (URL, URL) throws -> Void)? = nil
    ) throws -> sending RealAfDeskServerHandle {
        let binary = try XCTUnwrap(
            ProcessInfo.processInfo.environment["AFDESK_SERVER_BIN"],
            "AFDESK_SERVER_BIN must point to an executable af-desk-server binary"
        )
        var root = URL(fileURLWithPath: #filePath)
        for _ in 0..<7 { root.deleteLastPathComponent() }
        return try RealAfDeskServerHandle.start(
            serverBinPath: binary,
            migrationsDir: root.appendingPathComponent("server-rs/crates/af-desk-db/migrations", isDirectory: true),
            providerScriptOverride: providerScript,
            prepare: prepare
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

    private func pair(_ server: Desk, scope: MobileScope, on phone: Phone? = nil) async throws -> Phone {
        let token = try await SubagentStopRealServerTests.pairMobileToken(
            baseURL: server.baseURL,
            ownerToken: server.token,
            scope: scope == .standard ? "mobile:standard" : "mobile:readonly",
            deviceName: "iOS \(scope.rawValue)"
        )
        let api = phone?.api ?? AgentFlowAPIClient(connectionIdStore: RealtimeConnectionIdStore())
        let profiles: RemoteProfileStore
        if let phone {
            profiles = phone.profiles
        } else {
            profiles = try await Self.storeWithoutComputers(api: api)
        }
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
        let saved = await first.updateMemoryNote(edit, client: client)
        XCTAssertTrue(saved, first.memoryError ?? "")
        let stored = try await client.listMemoryNotes(botId: botId, includeInactive: true)
        let updated = try XCTUnwrap(stored.first { $0.noteId == "n-edit" })
        XCTAssertEqual(updated.body, "휴대폰에서 고친 내용")
        XCTAssertEqual(updated.expiresAt, expiry)
        XCTAssertGreaterThan(updated.rev, note.rev)

        var stale = BotMemoryNoteEdit(note: note)
        stale.body = "늦게 저장한 내용"
        let overwritten = await second.updateMemoryNote(stale, client: client)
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

    private func withServer(
        providerScript: String? = nil,
        prepare: (@Sendable (URL, URL) throws -> Void)? = nil,
        _ body: (Desk) async throws -> Void
    ) async throws {
        let server = try startServer(providerScript: providerScript, prepare: prepare)
        do {
            try await body(Desk(server))
        } catch {
            await server.stop()
            throw error
        }
        await server.stop()
    }

    private func workFolder() throws -> URL {
        let folder = FileManager.default.temporaryDirectory
            .appendingPathComponent("af-ios-phone-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        return folder
    }

    private func refusalCode(_ action: () async throws -> Void) async throws -> String? {
        do {
            try await action()
            return nil
        } catch DomainError.serverRefused(let code, _) {
            return code
        }
    }

    private func status(_ server: Desk, _ method: String, _ path: String, token: String, _ body: sending [String: Any]? = nil) async throws -> Int {
        try await SubagentStopRealServerTests.requestJSON(
            method: method, url: server.baseURL.appendingPathComponent(path), token: token, body: body
        ).0
    }

    private func createBots(_ ids: [String], on server: Desk, projectId: String? = nil) async throws {
        for id in ids {
            var body: [String: Any] = ["botId": id, "slug": id, "displayName": id, "role": "검토", "kind": "assistant", "autonomyLevel": 1]
            body["projectId"] = projectId
            _ = try await owner(server, "POST", "/api/bots", body)
        }
    }

    func testStoppingOneBotInARoomEndsOnlyItsTurn() async throws {
        try await withServer { server in
            _ = try await owner(server, "POST", "/api/setup/complete", [:])
            try await createBots(["writer", "editor"], on: server)
            _ = try await owner(server, "POST", "/api/bots/rooms", [
                "roomId": "r-stop", "name": "회의", "mode": "coordinator", "coordinatorBotId": "writer",
                "members": ["writer", "editor"], "autoRun": false
            ])
            let phone = try await pair(server, scope: .standard)
            let viewer = try await pair(server, scope: .readonly)
            let repository = phone.repository
            let room = try await repository.fetchRoomDetail(roomId: "r-stop")
            _ = try await repository.sendRoomMessage(
                roomId: "r-stop", content: "HOLD_TURN_MARKER", turnSeq: room.turnSeq, targetBotId: nil, attachments: [],
                sendMode: nil, resume: false, deepDrill: nil, replyTarget: .bot(botId: "writer", displayName: "writer"), materialRef: nil
            )
            try await wait("작성 중인 봇") { FileManager.default.fileExists(atPath: server.holdingFile.path) }
            let running = try await repository.fetchRoomDetail(roomId: "r-stop")
            XCTAssertEqual(running.turnOwner, "writer")

            let viewerStop = try await status(server, "POST", "/api/bots/rooms/r-stop/halt", token: viewer.token, ["botId": "writer"])
            XCTAssertEqual(viewerStop, 403)
            let otherBot = try await refusalCode { _ = try await repository.stopRoom(roomId: "r-stop", botId: "editor") }
            XCTAssertEqual(otherBot, "bot_not_turn_owner")
            let untouched = try await repository.fetchRoomDetail(roomId: "r-stop")
            XCTAssertEqual(untouched.turnOwner, "writer")
            XCTAssertEqual(untouched.state, running.state)

            let stopped = try await repository.stopRoom(roomId: "r-stop", botId: "writer")
            XCTAssertNotEqual(stopped.state, running.state)
            try Data().write(to: server.releaseFile)
            _ = try await repository.sendBotChatMessage(botId: "editor", prompt: "이어서 답해줘", materialRef: nil)
            try await wait("다른 봇의 답") {
                try await repository.fetchBotMessages(botId: "editor", conversationId: nil).messages.contains { $0.content.contains("SEED_COMPLETED") }
            }
            let reread = try await repository.fetchRoomDetail(roomId: "r-stop")
            XCTAssertEqual(reread.state, stopped.state)
            XCTAssertFalse(reread.messages.contains { $0.content.contains("HOLD_COMPLETED") })
            let again = try await refusalCode { _ = try await repository.stopRoom(roomId: "r-stop", botId: "writer") }
            XCTAssertEqual(again, "bot_not_turn_owner")
        }
    }

    private static func loggingCLI(log: String) -> String {
        """
        #!/usr/bin/env python3
        import json, sys

        args = sys.argv[1:]
        if "--version" in args:
            print("2.1.353 (Claude Code)")
            sys.exit(0)
        if args[:2] == ["auth", "status"]:
            print(json.dumps({"loggedIn": True, "authMethod": "oauth"}))
            sys.exit(0)
        prompt = sys.stdin.readline() if "--input-format" in args else sys.stdin.read()
        with open(\(String(reflecting: log)), "a", encoding="utf-8") as f:
            f.write(json.dumps({"args": args, "prompt": prompt}, ensure_ascii=False) + "\\n")
        if "exec" in args:
            print(json.dumps({"type": "thread.started", "thread_id": "ios-material"}))
            print(json.dumps({"type": "item.completed", "item": {"id": "m1", "type": "agent_message", "text": "MATERIAL_OK"}}))
            print(json.dumps({"type": "turn.completed", "usage": {"input_tokens": 1, "output_tokens": 1}}))
        else:
            print(json.dumps({"type": "assistant", "message": {"content": [{"type": "text", "text": "MATERIAL_OK"}]}}))
            print(json.dumps({"type": "result", "subtype": "success", "is_error": False, "session_id": "ios-material", "result": "MATERIAL_OK"}))
        """
    }

    func testProjectMaterialIsSentFromSessionBotAndRoomAndRefusedWhenItChanged() async throws {
        let folder = try workFolder()
        defer { try? FileManager.default.removeItem(at: folder) }
        let log = folder.appendingPathComponent("cli.log")
        let project = folder.appendingPathComponent("project", isDirectory: true)
        try FileManager.default.createDirectory(at: project.appendingPathComponent("docs"), withIntermediateDirectories: true)
        let document = project.appendingPathComponent("docs/plan.md")
        try "# 기획서\n처음 내용".write(to: document, atomically: true, encoding: .utf8)
        try await withServer(providerScript: Self.loggingCLI(log: log.path)) { server in
            _ = try await owner(server, "POST", "/api/setup/complete", [:])
            let created = try await owner(server, "POST", "/api/projects", ["name": "자료 시험", "path": project.path])
            let projectId = try XCTUnwrap((created["project"] as? [String: Any])?["id"] as? String ?? created["id"] as? String)
            let session = try await owner(server, "POST", "/api/sessions", [
                "projectId": projectId, "cwd": project.path, "title": "자료 대화", "provider": "claude", "role": "agent", "autonomy": "supervised"
            ])
            let sessionId = try XCTUnwrap((session["session"] as? [String: Any])?["id"] as? String ?? session["id"] as? String)
            try await createBots(["reader"], on: server, projectId: projectId)
            _ = try await owner(server, "POST", "/api/bots/rooms", [
                "roomId": "r-material", "name": "자료 방", "mode": "coordinator", "coordinatorBotId": "reader",
                "members": ["reader"], "autoRun": false
            ])
            let phone = try await pair(server, scope: .standard)
            let repository = phone.repository
            let list = try await repository.fetchProjectMaterials(projectId: projectId, limit: 20, query: nil)
            let item = try XCTUnwrap(list.items.first { $0.relPath == "docs/plan.md" })

            func send(_ ref: MaterialRef, _ text: String) -> [(String, () async throws -> Void)] {
                [
                    ("대화", { _ = try await repository.sendSessionMessage(sessionId: sessionId, text: "\(text) 대화", model: nil, attachments: [], materialRef: ref) }),
                    ("봇", { _ = try await repository.sendBotChatMessage(botId: "reader", prompt: "\(text) 봇", materialRef: ref) }),
                    ("방", {
                        let room = try await repository.fetchRoomDetail(roomId: "r-material")
                        _ = try await repository.sendRoomMessage(
                            roomId: "r-material", content: "\(text) 방", turnSeq: room.turnSeq, targetBotId: nil, attachments: [],
                            sendMode: nil, resume: false, deepDrill: nil, replyTarget: nil, materialRef: ref
                        )
                    })
                ]
            }
            func received(_ text: String) -> Int {
                ((try? String(contentsOf: log, encoding: .utf8)) ?? "").components(separatedBy: "\n").filter { $0.contains(text) }.count
            }
            for (name, action) in send(item.materialRef, "자료를 요약해줘") {
                try await action()
                try await wait("CLI가 받은 \(name) 요청") { received("자료를 요약해줘 \(name)") >= 1 }
            }

            try "# 기획서\n바뀐 내용".write(to: document, atomically: true, encoding: .utf8)
            for (name, action) in send(item.materialRef, "바뀐 자료를 보내줘") {
                let code = try await refusalCode(action)
                XCTAssertEqual(code, "material_version_mismatch", name)
            }
            let viewer = try await pair(server, scope: .readonly)
            let viewerSend = try await status(server, "POST", "/api/bots/reader/messages", token: viewer.token, ["content": "바뀐 자료를 보내줘"])
            XCTAssertEqual(viewerSend, 403)
            XCTAssertEqual(received("바뀐 자료를 보내줘"), 0)
        }
    }

    func testSwitchAndDeleteMoveThisPhoneBetweenTwoComputers() async throws {
        try await withServer { desk in
            try await withServer { studio in
                try await switchAndDelete(desk: desk, studio: studio)
            }
        }
    }

    private func switchAndDelete(desk: Desk, studio: Desk) async throws {
        for (server, bot) in [(desk, "desk-bot"), (studio, "studio-bot")] {
            _ = try await owner(server, "POST", "/api/setup/complete", [:])
            try await createBots([bot], on: server)
        }
        let first = try await pair(desk, scope: .standard)
        let second = try await pair(studio, scope: .standard, on: first)
        _ = try await first.profiles.selectProfile(id: first.profile.id)
        let (stores, _, window) = openApp(first)
        defer { closeApp(window) }
        let store = stores.connection
        let halt = stores.halt
        func listsBot(_ id: String, not other: String) -> Bool {
            let ids = stores.bots.state.bots.map(\.id)
            return ids.contains(id) && !ids.contains(other)
        }
        try await wait("첫 컴퓨터") { store.state.health != nil && store.state.hasCheckedDevices && listsBot("desk-bot", not: "studio-bot") }
        XCTAssertEqual(store.state.activeProfile?.id, first.profile.id)
        let deskDevice = try XCTUnwrap(store.state.devices.first(where: \.isCurrent)?.id)
        halt.send(.engage(reason: "첫 컴퓨터만 정지"))
        try await wait("첫 컴퓨터 정지") { halt.state.estop.active }

        store.send(.selectProfile(second.profile.id))
        try await wait("둘째 컴퓨터") {
            store.state.activeProfile?.id == second.profile.id && store.state.health != nil && store.state.hasCheckedDevices
                && halt.state.statusKnown && listsBot("studio-bot", not: "desk-bot")
        }
        XCTAssertNotEqual(store.state.devices.first(where: \.isCurrent)?.id, deskDevice)
        XCTAssertFalse(halt.state.estop.active)
        var bots = try await first.repository.fetchBots().map(\.id)
        XCTAssertTrue(bots.contains("studio-bot"))
        XCTAssertFalse(bots.contains("desk-bot"))

        store.send(.deleteProfile(second.profile.id))
        try await wait("첫 컴퓨터로 돌아옴") {
            store.state.activeProfile?.id == first.profile.id && store.state.health != nil
                && halt.state.estop.active && listsBot("desk-bot", not: "studio-bot")
        }
        bots = try await first.repository.fetchBots().map(\.id)
        XCTAssertTrue(bots.contains("desk-bot"))
        XCTAssertFalse(bots.contains("studio-bot"))
        let deletedToken = await first.profiles.bearerToken(for: second.profile.id)
        XCTAssertNil(deletedToken)
        let stillPaired = try await status(studio, "GET", "/api/mobile/devices", token: second.token)
        XCTAssertEqual(stillPaired, 200)

        store.send(.deleteProfile(first.profile.id))
        try await wait("컴퓨터 없음") { store.state.profiles.isEmpty && !halt.state.statusKnown && stores.bots.state.bots.isEmpty }
        do {
            _ = try await first.repository.fetchBots()
            XCTFail("삭제한 컴퓨터로 요청을 보냈습니다")
        } catch DomainError.noActiveProfile {}
        let remaining = await first.profiles.loadProfiles()
        XCTAssertEqual(remaining, [])
    }

    private func openApp(_ phone: Phone) -> (AppStores, AppRouter, NSWindow) {
        PushTokenCenter.shared.update(deviceToken: Data([0xab, 0xcd]))
        resetDependencies()
        Container.shared.apiClient.register { phone.api }
        Container.shared.remoteProfileStore.register { phone.profiles }
        Container.shared.biometricSigner.register { RealServerStubSigner() }
        let stores = AppStores(receivesSystemNotifications: false)
        let router = AppRouter()
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 390, height: 844), styleMask: [.titled], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentView = NSHostingView(rootView: RootView(router: router, stores: stores))
        window.contentView?.layoutSubtreeIfNeeded()
        return (stores, router, window)
    }

    private func closeApp(_ window: NSWindow) {
        window.contentView = nil
        window.close()
        resetDependencies()
    }

    private func resetDependencies() {
        Container.shared.manager.reset()
        Scope.singleton.reset()
    }

    func testBotRoomAndSessionLinksOpenTheirScreensAndLoadThem() async throws {
        let folder = try workFolder()
        defer { try? FileManager.default.removeItem(at: folder) }
        try await withServer { server in
            _ = try await owner(server, "POST", "/api/setup/complete", [:])
            let project = try await owner(server, "POST", "/api/projects", ["name": "링크 시험", "path": folder.path])
            let projectId = try XCTUnwrap((project["project"] as? [String: Any])?["id"] as? String ?? project["id"] as? String)
            let session = try await owner(server, "POST", "/api/sessions", [
                "projectId": projectId, "cwd": folder.path, "title": "링크 대화", "provider": "claude", "role": "agent", "autonomy": "supervised"
            ])
            let sessionId = try XCTUnwrap((session["session"] as? [String: Any])?["id"] as? String ?? session["id"] as? String)
            try await createBots(["linked"], on: server)
            _ = try await owner(server, "POST", "/api/bots/rooms", [
                "roomId": "r-link", "name": "링크 방", "mode": "coordinator", "coordinatorBotId": "linked", "members": ["linked"], "autoRun": false
            ])
            let phone = try await pair(server, scope: .standard)
            let (stores, router, window) = openApp(phone)
            defer { closeApp(window) }
            try await wait("컴퓨터 연결") {
                stores.bots.state.bots.contains { $0.id == "linked" }
                    && stores.connection.state.hasCheckedDevices
                    && stores.projects.state.loadedRevision > 0
            }
            let device = try XCTUnwrap(stores.connection.state.devices.first(where: \.isCurrent)?.id)

            let pathBeforeRefusedLink = router.homePath
            router.handleDeepLink(try XCTUnwrap(URL(string: "agentflow://room?roomId=r-link&deviceId=another-phone")))
            try await wait("다른 휴대폰 링크 안내") { router.linkNotice != nil }
            XCTAssertEqual(router.homePath, pathBeforeRefusedLink)
            router.linkNotice = nil

            router.handleDeepLink(try XCTUnwrap(URL(string: "agentflow://room?roomId=r-link&deviceId=\(device)")))
            try await wait("방 화면") { stores.roomDetail.state.room?.id == "r-link" }
            XCTAssertEqual(router.homePath.last, .roomDetail(roomId: "r-link", roomName: "그룹 대화"))
            router.handleDeepLink(try XCTUnwrap(URL(string: "agentflow://session?sessionId=\(sessionId)")))
            try await wait("대화 화면") { stores.projectSession.state.session?.id == sessionId }
            router.handleDeepLink(try XCTUnwrap(URL(string: "agentflow://bot?botId=linked")))
            try await wait("봇 화면") {
                guard case .botThread("linked", _, _)? = router.homePath.last else { return false }
                return true
            }
            XCTAssertNil(router.linkNotice)

            let botName = try XCTUnwrap(stores.bots.state.bots.first { $0.id == "linked" }?.displayName)
            let (coldStores, coldRouter, coldWindow) = openApp(phone)
            defer { closeApp(coldWindow) }
            coldRouter.homePath = [.botThread(botId: "linked", botName: "봇 대화", runId: nil)]
            try await wait("봇 목록보다 먼저 연 봇 화면의 이름") {
                coldStores.bots.state.bots.contains { $0.id == "linked" }
                    && self.labels(in: coldWindow).contains("\(botName)에게 말하기")
            }
            XCTAssertFalse(labels(in: coldWindow).contains("봇 대화에게 말하기"))
        }
    }

    private func labels(in window: NSWindow) -> [String] {
        NSApplication.shared.perform(
            NSSelectorFromString("accessibilitySetValue:forAttribute:"),
            with: NSNumber(value: true), with: "AXEnhancedUserInterface" as NSString
        )
        window.contentView?.layoutSubtreeIfNeeded()
        var found: [String] = []
        var queue: [Any] = [window]
        while !queue.isEmpty {
            let next = queue.removeFirst() as AnyObject
            if let label = next.accessibilityLabel?() { found.append(label) }
            queue += next.accessibilityChildren?() ?? []
        }
        return found
    }

    private func shownTexts(in window: NSWindow) -> [String] {
        _ = labels(in: window)
        var found: [String] = []
        var queue: [Any] = [window]
        while !queue.isEmpty {
            let next = queue.removeFirst() as AnyObject
            let value: (() -> Any?)? = next.accessibilityValue
            if let text = value?() as? String { found.append(text) }
            queue += next.accessibilityChildren?() ?? []
        }
        return found
    }

    private func press(_ identifier: String, in window: NSWindow) -> Bool {
        _ = labels(in: window)
        var queue: [Any] = [window]
        while !queue.isEmpty {
            let next = queue.removeFirst() as AnyObject
            if next.accessibilityIdentifier?() == identifier, next.isAccessibilityEnabled?() == true {
                return next.accessibilityPerformPress?() ?? false
            }
            queue += next.accessibilityChildren?() ?? []
        }
        return false
    }

    func testQueueSheetCancelsOnServerAndLostComputerShowsOneLine() async throws {
        let folder = try workFolder()
        defer { try? FileManager.default.removeItem(at: folder) }
        let handle = try startServer()
        let server = Desk(handle)
        var stopped = false
        do {
            _ = try await owner(server, "POST", "/api/setup/complete", [:])
            let project = try await owner(server, "POST", "/api/projects", ["name": "대기열 시트", "path": folder.path])
            let projectId = try XCTUnwrap((project["project"] as? [String: Any])?["id"] as? String ?? project["id"] as? String)
            let session = try await owner(server, "POST", "/api/sessions", [
                "projectId": projectId, "cwd": folder.path, "title": "대기열 시트", "provider": "codex", "role": "worker", "autonomy": "supervised"
            ])
            let sessionId = try XCTUnwrap(session["sessionId"] as? String)
            _ = try await owner(server, "POST", "/api/sessions/\(sessionId)/messages", ["input": ["text": "HOLD_TURN_MARKER"]])
            try await wait("턴 실행") { FileManager.default.fileExists(atPath: server.holdingFile.path) }
            for text in ["먼저 할 말", "바로 보낼 말", "나중 할 말"] {
                _ = try await owner(server, "POST", "/api/sessions/\(sessionId)/queue", ["input": ["text": text]])
            }
            let phone = try await pair(server, scope: .standard)
            let viewer = try await pair(server, scope: .readonly)
            let (stores, router, window) = openApp(phone)
            defer { closeApp(window) }
            try await wait("컴퓨터 연결") { stores.projects.state.loadedRevision > 0 && stores.connection.state.hasCheckedDevices }
            router.handleDeepLink(try XCTUnwrap(URL(string: "agentflow://session?sessionId=\(sessionId)")))
            try await wait("대기열 줄") { self.labels(in: window).contains("기다리는 말 2") }
            let state = stores.projectSession.state
            XCTAssertNotNil(state.session?.isActiveTurn == true ? state.turnStartedAt : nil)

            let first = try XCTUnwrap(state.queuedMessages.first { $0.text == "먼저 할 말" }?.id)
            let second = try XCTUnwrap(state.queuedMessages.first { $0.text == "바로 보낼 말" }?.id)
            XCTAssertTrue(press("session-queue-earlier-toggle", in: window))
            try await wait("대기열 시트에서 첫 말 취소") {
                NSApp.windows.contains { $0 !== window && self.press("session-queue-sheet-cancel-\(first)", in: $0) }
            }
            try await wait("서버에서 첫 말만 취소") {
                try await phone.repository.fetchSessionDetail(sessionId: sessionId).queuedMessages.map(\.text) == ["바로 보낼 말", "나중 할 말"]
            }
            let readonlySendNow = try await refusalCode {
                _ = try await viewer.repository.sendQueuedMessageNow(sessionId: sessionId, messageId: second)
            }
            XCTAssertEqual(readonlySendNow, "mobile_readonly")
            let cancelHttpStatus = try await status(
                server, "DELETE", "/api/sessions/\(sessionId)/queue/\(second)", token: viewer.token
            )
            XCTAssertEqual(cancelHttpStatus, 403)
            let sendNowHttpStatus = try await status(
                server, "POST", "/api/sessions/\(sessionId)/queue/\(second)/send-now", token: viewer.token, [:]
            )
            XCTAssertEqual(sendNowHttpStatus, 403)
            let afterReadonlyHttp = try await phone.repository.fetchSessionDetail(sessionId: sessionId).queuedMessages.map(\.text)
            XCTAssertEqual(afterReadonlyHttp, ["바로 보낼 말", "나중 할 말"])
            try await wait("대기열 시트에서 둘째 말 지금 보내기") {
                NSApp.windows.contains { $0 !== window && self.press("session-queue-sheet-send-now-\(second)", in: $0) }
            }
            try await wait("나머지 대기 말 순서 유지") {
                try await phone.repository.fetchSessionDetail(sessionId: sessionId).queuedMessages.map(\.text) == ["나중 할 말"]
            }
            router.sheetCoordinator.dismissSheet()

            try await wait("컴퓨터 이름") { stores.hostResources.state.hostResources?.hostName?.isEmpty == false }
            let hostName = try XCTUnwrap(stores.hostResources.state.hostResources?.hostName)

            await handle.stop()
            stopped = true
            let line = "\(hostName)에 다시 연결하는 중"
            try await wait("끊김 한 줄") { self.shownTexts(in: window).filter { $0 == line }.count == 1 }
            XCTAssertFalse(shownTexts(in: window).contains { $0.hasPrefix("연결이 끊겼어요") })
        } catch {
            if !stopped { await handle.stop() }
            throw error
        }
    }

    private static func editingCLI(replyLog: String) -> String {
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
        emit({"type": "control_request", "request_id": "req-ios-edit", "request": {
            "subtype": "can_use_tool", "tool_name": "Edit",
            "input": {"file_path": "README.md", "old_string": "Draft", "new_string": "Updated"}}})
        reply = json.loads(sys.stdin.readline())
        with open(\(String(reflecting: replyLog)), "w", encoding="utf-8") as f:
            json.dump(reply.get("response", {}).get("response", {}), f, ensure_ascii=False)
        emit({"type": "result", "subtype": "success", "is_error": False, "result": "끝", "session_id": "claude-ios-edit"})
        """
    }

    func testApprovalOpensFromNotificationAndLinkAndIsDecidedOnce() async throws {
        let folder = try workFolder()
        defer { try? FileManager.default.removeItem(at: folder) }
        try "Draft".write(to: folder.appendingPathComponent("README.md"), atomically: true, encoding: .utf8)
        let replyLog = folder.appendingPathComponent("reply.json")
        try await withServer(providerScript: Self.editingCLI(replyLog: replyLog.path)) { server in
            _ = try await owner(server, "POST", "/api/setup/complete", [:])
            let project = try await owner(server, "POST", "/api/projects", ["name": "승인 시험", "path": folder.path])
            let projectId = try XCTUnwrap((project["project"] as? [String: Any])?["id"] as? String ?? project["id"] as? String)
            let session = try await owner(server, "POST", "/api/sessions", [
                "projectId": projectId, "cwd": folder.path, "title": "승인 대화", "provider": "claude", "role": "agent", "autonomy": "supervised"
            ])
            let sessionId = try XCTUnwrap((session["session"] as? [String: Any])?["id"] as? String ?? session["id"] as? String)
            let phone = try await pair(server, scope: .standard)
            let viewer = try await pair(server, scope: .readonly)
            _ = try await phone.repository.sendSessionMessage(sessionId: sessionId, text: "README를 고쳐줘", model: nil)
            var pending: [ApprovalRequest] = []
            try await wait("승인 요청") {
                pending = try await phone.repository.fetchPendingApprovals()
                return !pending.isEmpty
            }
            let approval = try XCTUnwrap(pending.first)
            let connection = ConnectionState(profiles: [phone.profile], activeProfileId: phone.profile.id)
            let link = AppRouter()
            link.handleDeepLink(try XCTUnwrap(URL(string: "agentflow://approval?approvalId=\(approval.id)")))
            link.openPendingAppLink(connection: connection, bots: [], projects: [])
            let notification = AppRouter()
            notification.handleNotificationTap(try XCTUnwrap(
                NotificationTap.parse(identifier: "server-push", userInfo: ["cardId": "apr:\(approval.id)"])
            ))
            notification.openPendingAppLink(connection: connection, bots: [], projects: [])
            for router in [link, notification] {
                XCTAssertEqual(router.homePath, [.approval(approvalId: approval.id)])
            }

            let serverId = try XCTUnwrap(approval.sessionTool?.approvalId)
            XCTAssertNotEqual(serverId, approval.id)
            let serverLink = AppRouter()
            serverLink.handleDeepLink(try XCTUnwrap(URL(string: "agentflow://approval?approvalId=\(serverId)")))
            serverLink.openPendingAppLink(connection: connection, bots: [], projects: [])
            guard case .approval(let linkedId) = serverLink.homePath.last else {
                return XCTFail("승인 링크가 열리지 않았습니다: \(serverLink.homePath)")
            }
            XCTAssertEqual(InboxState(approvals: pending).canonicalApprovalId(linkedId), approval.id)

            func decide(_ decision: ApprovalResolution, on repository: LiveAgentFlowRepository) async throws -> ApprovalOutcome {
                try await repository.submitApprovalDecision(
                    approval: approval, decision: decision, biometricAttested: true, denialReason: decision == .deny ? "휴대폰에서 거절" : nil
                )
            }
            let riskyApproval = try await refusalCode { _ = try await decide(.approve, on: phone.repository) }
            XCTAssertEqual(riskyApproval, "mobile_tool_risk_blocked")
            let viewerDenial = try await status(
                server, "POST", "/api/sessions/\(sessionId)/tool-approvals/\(approval.id)/decision", token: viewer.token, ["decision": "deny"]
            )
            XCTAssertEqual(viewerDenial, 403)
            XCTAssertFalse(FileManager.default.fileExists(atPath: replyLog.path))
            let outcome = try await decide(.deny, on: phone.repository)
            XCTAssertTrue(outcome.acceptedByServer, outcome.message)
            try await wait("CLI가 받은 거절") { FileManager.default.fileExists(atPath: replyLog.path) }
            let received = try XCTUnwrap(JSONSerialization.jsonObject(with: Data(contentsOf: replyLog)) as? [String: Any])
            XCTAssertEqual(received["behavior"] as? String, "deny")
            let left = try await phone.repository.fetchPendingApprovals()
            XCTAssertFalse(left.contains { $0.id == approval.id })
            let second = try await refusalCode { _ = try await decide(.deny, on: phone.repository) }
            XCTAssertEqual(second, "approval_changed")
        }
    }

    func testInboxApprovalRowOpensTheApprovalWithTheSameId() async throws {
        let prepare: @Sendable (URL, URL) throws -> Void = { root, home in
            try SessionDecisionCardRealServerTests.prepareToolProjects(root: root, home: home, firstBoard: [
                "schema": "af-board/1", "requests": [] as [String], "prs": [] as [String], "roles": [] as [String],
                "runs": [[
                    "run": "run-wait", "origin": "card:wait-1", "card_state": "NEEDS_YOU", "desired": "live",
                    "waiting": ["kind": "human", "since": "2026-12-21T00:00:00Z"]
                ]],
                "cards": [[
                    "key": "wait-1", "origin": "card:wait-1", "title": "배포 확인", "provider": "claude", "host": "host-1",
                    "request_id": "req-wait", "run": "run-wait", "card_state": "NEEDS_YOU"
                ]]
            ])
        }
        try await withServer(prepare: prepare) { server in
            _ = try await owner(server, "POST", "/api/setup/complete", [:])
            let phone = try await pair(server, scope: .standard)
            let surfaces = LiveSurfaceRepository(apiClient: phone.api, profileStore: phone.profiles, approvals: phone.repository)
            var row: NotificationItem?
            try await wait("승인 알림") {
                row = try await surfaces.fetchNotifications().first(where: \.isApproval)
                return row != nil
            }
            let notice = try XCTUnwrap(row)
            XCTAssertEqual(notice.rawKind, "approval")
            XCTAssertTrue(notice.isProtectedForSift)
            let router = AppRouter()
            router.openNotification(notice, bots: [], projects: [])
            XCTAssertEqual(router.homePath, [.approval(approvalId: notice.id)])
            let approvals = try await phone.repository.fetchPendingApprovals()
            XCTAssertEqual(approvals.filter { $0.id == notice.id }.map(\.title), [notice.title])
        }
    }

    func testFollowupsItemRoundTripsFromServerDetailAndClearsAfterUserMessage() async throws {
        let workDir = FileManager.default.temporaryDirectory
            .appendingPathComponent("af-ios-followups-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: workDir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: workDir) }
        try await LiveDesk.run { desk in
            let project = try await desk.call("POST", "/api/projects", ["name": "추천 문구 시험", "path": workDir.path])
            let projectId = try XCTUnwrap((project["project"] as? [String: Any])?["id"] as? String ?? project["id"] as? String)
            let created = try await desk.call("POST", "/api/sessions", [
                "projectId": projectId, "cwd": workDir.path, "title": "추천 문구 대화",
                "provider": "claude", "role": "agent", "autonomy": "supervised"
            ])
            let sessionId = try XCTUnwrap((created["session"] as? [String: Any])?["id"] as? String ?? created["id"] as? String)
            let phone = try await desk.pair(.standard)
            let repository = phone.repository()
            let threadId = try desk.sql("SELECT id FROM threads WHERE session_id = '\(sessionId)' LIMIT 1;")
            XCTAssertFalse(threadId.isEmpty)
            let followupsJson = #"{"id":"fu-srv-1","kind":"followups","status":"completed","source":"utility","suggestions":[{"prompt":"   "},{"prompt":"첫 추천","label":"1번"},{"prompt":"둘째 추천"},{"prompt":"셋째 추천"},{"prompt":"넷째 추천"},{"prompt":"다섯째 제외"}]}"#
            try desk.sql("""
            INSERT OR IGNORE INTO turns (session_id, id, thread_id, status, started_at, completed_at)
            VALUES ('\(sessionId)', 'turn-fu-1', '\(threadId)', 'completed', '2026-12-26T00:00:00Z', '2026-12-26T00:00:01Z');
            INSERT INTO items (session_id, id, thread_id, turn_id, position, kind, status, data, created_at, updated_at)
            VALUES ('\(sessionId)', 'fu-srv-1', '\(threadId)', 'turn-fu-1', 10, 'followups', 'completed', '\(followupsJson)', '2026-12-26T00:00:01Z', '2026-12-26T00:00:01Z');
            """)
            let firstDetail = try await repository.fetchSessionDetail(sessionId: sessionId)
            XCTAssertEqual(firstDetail.followups?.itemId, "fu-srv-1")
            XCTAssertEqual(firstDetail.followups?.suggestions.map(\.prompt), ["첫 추천", "둘째 추천", "셋째 추천", "넷째 추천"])
            XCTAssertEqual(firstDetail.followups?.suggestions.first?.label, "1번")

            let workspace = WorkspaceClient(api: phone.api, profiles: phone.profiles, host: phone.profile)
            let defaultSettings = try await workspace.fetchFollowupsSettings()
            XCTAssertEqual(defaultSettings, FollowupsSettings(enabled: true, sendOnClick: false))

            _ = try await desk.call("PATCH", "/api/settings", ["followups": ["enabled": false, "sendOnClick": true]])
            let updatedSettings = try await workspace.fetchFollowupsSettings()
            XCTAssertEqual(updatedSettings, FollowupsSettings(enabled: false, sendOnClick: true))
            var sessionState = ProjectSessionState(sessionId: sessionId)
            sessionState.session = firstDetail.session
            sessionState.followups = firstDetail.followups
            XCTAssertNil(sessionState.visibleFollowupSuggestion(settings: updatedSettings, canCompose: true))

            let visible = try XCTUnwrap(sessionState.visibleFollowupSuggestion(settings: defaultSettings, canCompose: true))
            XCTAssertEqual(visible.suggestion.prompt, "첫 추천")
            _ = try await desk.call("PATCH", "/api/settings", ["followups": ["enabled": true, "sendOnClick": false]])
            _ = try await repository.sendSessionMessage(sessionId: sessionId, text: visible.suggestion.prompt, model: nil)
            let secondDetail = try await repository.fetchSessionDetail(sessionId: sessionId)
            XCTAssertNil(secondDetail.followups)
        }
    }

    func testQueuedMessagesDeleteSendNowAndMissingSessionReturnsStructuredUnavailable() async throws {
        let folder = try workFolder()
        defer { try? FileManager.default.removeItem(at: folder) }
        let stubCLI = """
        #!/usr/bin/env python3
        import json, sys
        if "--version" in sys.argv[1:]:
            print("2.1.353 (Claude Code)")
            sys.exit(0)
        if sys.argv[1:3] == ["auth", "status"]:
            print(json.dumps({"loggedIn": True, "authMethod": "oauth"}))
            sys.exit(0)
        sys.stdin.readline()
        sys.stdout.write(json.dumps({"type": "result", "subtype": "success", "is_error": False, "result": "ok", "session_id": "claude-queue-stub"}) + "\\n")
        sys.stdout.flush()
        """
        try await withServer(providerScript: stubCLI) { server in
            _ = try await owner(server, "POST", "/api/setup/complete", [:])
            let project = try await owner(server, "POST", "/api/projects", [
                "name": "큐 테스트",
                "path": folder.path
            ])
            let projectId = try XCTUnwrap((project["project"] as? [String: Any])?["id"] as? String ?? project["id"] as? String)
            let created = try await owner(server, "POST", "/api/sessions", [
                "projectId": projectId,
                "cwd": folder.path,
                "title": "대기열 대화",
                "provider": "claude",
                "role": "agent",
                "autonomy": "supervised"
            ])
            let sessionId = try XCTUnwrap((created["session"] as? [String: Any])?["id"] as? String ?? created["id"] as? String)

            let enqueued1 = try await owner(server, "POST", "/api/sessions/\(sessionId)/queue", [
                "input": ["text": "첫 대기 말"]
            ])
            let msg1 = try XCTUnwrap((enqueued1["message"] as? [String: Any])?["id"] as? String)
            let enqueued2 = try await owner(server, "POST", "/api/sessions/\(sessionId)/queue", [
                "input": ["text": "둘째 대기 말"]
            ])
            let msg2 = try XCTUnwrap((enqueued2["message"] as? [String: Any])?["id"] as? String)

            let phone = try await pair(server, scope: .standard)
            let detail = try await phone.repository.fetchSessionDetail(sessionId: sessionId)
            XCTAssertEqual(detail.queuedMessages.map(\.id), [msg1, msg2])
            XCTAssertEqual(detail.queuedMessages.map(\.text), ["첫 대기 말", "둘째 대기 말"])

            let remainingAfterDelete = try await phone.repository.deleteQueuedMessage(sessionId: sessionId, messageId: msg1)
            XCTAssertEqual(remainingAfterDelete?.map(\.id), [msg2])

            let viewer = try await pair(server, scope: .readonly)
            let cancelHttpStatus = try await status(
                server, "DELETE", "/api/sessions/\(sessionId)/queue/\(msg2)", token: viewer.token
            )
            XCTAssertEqual(cancelHttpStatus, 403)
            let sendNowHttpStatus = try await status(
                server, "POST", "/api/sessions/\(sessionId)/queue/\(msg2)/send-now", token: viewer.token, [:]
            )
            XCTAssertEqual(sendNowHttpStatus, 403)
            let unchanged = try await phone.repository.fetchSessionDetail(sessionId: sessionId).queuedMessages.map(\.id)
            XCTAssertEqual(unchanged, [msg2])
            let readonlyCode = try await refusalCode {
                _ = try await viewer.repository.deleteQueuedMessage(sessionId: sessionId, messageId: msg2)
            }
            XCTAssertEqual(readonlyCode, "mobile_readonly")

            let sendNowError = try await refusalCode {
                let remaining = try await phone.repository.sendQueuedMessageNow(sessionId: sessionId, messageId: msg2)
                XCTAssertEqual(remaining?.isEmpty ?? true, true)
            }
            XCTAssertNil(sendNowError)

            do {
                _ = try await phone.repository.fetchSessionDetail(sessionId: "does-not-exist-\(UUID().uuidString)")
                XCTFail("Expected SessionAccessDeniedError for 404 session")
            } catch let denied as SessionAccessDeniedError {
                XCTAssertEqual(denied.statusCode, 404)
                XCTAssertEqual(denied.code, "session_not_found")
                XCTAssertEqual(
                    SessionAccessDeniedError.classify(statusCode: denied.statusCode, code: denied.code),
                    .unavailable(statusCode: 404, code: "session_not_found")
                )
            }
        }
    }

    func testInboxDismissRemovesStandardItemSkipsAfIdAndBlocksReadonly() async throws {
        let serverHandle = try startServer()
        let desk = Desk(serverHandle)
        do {
            _ = try await owner(desk, "POST", "/api/setup/complete", [:])
            let ordinaryId = "inb-dismiss-ordinary-1"
            let afId = "af:p1:card-1:attach_stalled"
            let liveDesk = LiveDesk(baseURL: serverHandle.baseURL, token: serverHandle.token, homeDir: serverHandle.homeDir)
            _ = try liveDesk.sql(
                "INSERT INTO inbox_items (id, kind, status, priority, notify, title, project_id, attempts, created_at, updated_at) "
                    + "VALUES ('\(ordinaryId)', 'info', 'open', 'normal', 'badge', '치울 안내', NULL, 0, '2026-12-26T00:00:00Z', '2026-12-26T00:00:00Z')"
            )

            let phone = try await pair(desk, scope: .standard)
            let viewer = try await pair(desk, scope: .readonly)
            let surfaces = LiveSurfaceRepository(apiClient: phone.api, profileStore: phone.profiles, approvals: phone.repository)
            let viewerSurfaces = LiveSurfaceRepository(apiClient: viewer.api, profileStore: viewer.profiles, approvals: viewer.repository)

            let before = try await surfaces.fetchNotifications()
            XCTAssertTrue(before.contains { $0.id == ordinaryId })

            let afResult = try await surfaces.dismissNotifications(ids: [afId])
            XCTAssertEqual(afResult.updated, 0)
            XCTAssertEqual(afResult.skippedAfIds, [afId])

            let dismissed = try await surfaces.dismissNotifications(ids: [ordinaryId])
            XCTAssertEqual(dismissed.updated, 1)
            XCTAssertTrue(dismissed.skippedAfIds.isEmpty)

            let after = try await surfaces.fetchNotifications()
            XCTAssertFalse(after.contains { $0.id == ordinaryId })

            let readonlyError = try await refusalCode {
                _ = try await viewerSurfaces.dismissNotifications(ids: [ordinaryId])
            }
            XCTAssertEqual(readonlyError, "mobile_readonly")

            let rawReadonlyStatus = try await status(
                desk, "POST", "/api/inbox/dismiss", token: viewer.token, ["ids": [ordinaryId]]
            )
            XCTAssertEqual(rawReadonlyStatus, 403)
        } catch {
            await serverHandle.stop()
            throw error
        }
        await serverHandle.stop()
    }

    func testSessionDetailIsolatesInitialTodoPlanAndWorkItemsTransitionUsesExpectedRevision() async throws {
        let folder = try workFolder()
        defer { try? FileManager.default.removeItem(at: folder) }
        try await withServer { server in
            _ = try await owner(server, "POST", "/api/setup/complete", [:])
            let project = try await owner(server, "POST", "/api/projects", [
                "name": "할일 실서버 시험",
                "path": folder.path
            ])
            let projectId = try XCTUnwrap((project["project"] as? [String: Any])?["id"] as? String ?? project["id"] as? String)
            let createdSession = try await owner(server, "POST", "/api/sessions", [
                "projectId": projectId,
                "cwd": folder.path,
                "title": "할일 대화",
                "provider": "claude",
                "role": "agent",
                "autonomy": "supervised"
            ])
            let sessionId = try XCTUnwrap((createdSession["session"] as? [String: Any])?["id"] as? String ?? createdSession["id"] as? String)

            let phone = try await pair(server, scope: .standard)
            let viewer = try await pair(server, scope: .readonly)

            let initialDetail = try await phone.repository.fetchSessionDetail(sessionId: sessionId)
            XCTAssertNil(initialDetail.activeTodoPlan)

            let workItemsRepo = LiveSessionWorkItemsRepository(api: phone.api, profileStore: phone.profiles)
            let viewerWorkItemsRepo = LiveSessionWorkItemsRepository(api: viewer.api, profileStore: viewer.profiles)

            let initialItems = try await workItemsRepo.fetchWorkItems(sessionId: sessionId)
            XCTAssertTrue(initialItems.workItems.isEmpty)
            XCTAssertFalse(initialItems.isRunDoneTruth)

            let created = try await workItemsRepo.createWorkItem(
                sessionId: sessionId,
                input: SessionWorkItemCreateInput(
                    title: "실서버 체크리스트",
                    assignee: "ios",
                    verbatimConstraint: "run.done 분리"
                )
            )
            XCTAssertEqual(created.workItem.status, .open)
            XCTAssertEqual(created.workItem.revision, 1)
            XCTAssertFalse(created.isRunDoneTruth)

            let transitioned = try await workItemsRepo.transitionWorkItem(
                sessionId: sessionId,
                workItemId: created.workItem.id,
                input: SessionWorkItemTransitionInput(
                    status: .inProgress,
                    expectedRevision: created.workItem.revision
                )
            )
            XCTAssertEqual(transitioned.workItem.status, .inProgress)
            XCTAssertEqual(transitioned.workItem.revision, 2)
            XCTAssertFalse(transitioned.isRunDoneTruth)

            var caughtConflict = false
            do {
                _ = try await workItemsRepo.transitionWorkItem(
                    sessionId: sessionId,
                    workItemId: created.workItem.id,
                    input: SessionWorkItemTransitionInput(
                        status: .blocked,
                        expectedRevision: 1
                    )
                )
            } catch {
                caughtConflict = SessionWorkItemsPolicy.isStaleRevisionConflict(error)
            }
            XCTAssertTrue(caughtConflict)

            let viewerRefusal = try await refusalCode {
                _ = try await viewerWorkItemsRepo.createWorkItem(
                    sessionId: sessionId,
                    input: SessionWorkItemCreateInput(title: "보기 전용 차단")
                )
            }
            XCTAssertEqual(viewerRefusal, "mobile_readonly")

            let afterDetail = try await phone.repository.fetchSessionDetail(sessionId: sessionId)
            XCTAssertNil(afterDetail.activeTodoPlan)
        }
    }

    func testProjectSessionStoreRetriesWithSameClientMessageIdAfterDropAndCreatesOneMessage() async throws {
        let folder = try workFolder()
        defer { try? FileManager.default.removeItem(at: folder) }
        try await withServer { server in
            _ = try await owner(server, "POST", "/api/setup/complete", [:])
            let project = try await owner(server, "POST", "/api/projects", [
                "name": "중복 전송 방지 시험",
                "path": folder.path
            ])
            let projectId = try XCTUnwrap((project["project"] as? [String: Any])?["id"] as? String ?? project["id"] as? String)
            let createdSession = try await owner(server, "POST", "/api/sessions", [
                "projectId": projectId,
                "cwd": folder.path,
                "title": "초안 재전송 대화",
                "provider": "claude",
                "role": "agent",
                "autonomy": "supervised"
            ])
            let sessionId = try XCTUnwrap((createdSession["session"] as? [String: Any])?["id"] as? String ?? createdSession["id"] as? String)

            let token = try await SubagentStopRealServerTests.pairMobileToken(
                baseURL: server.baseURL,
                ownerToken: server.token,
                scope: "mobile:standard",
                deviceName: "iOS retry"
            )
            ClientMessageDropURLProtocol.reset(targetPathSuffix: "/api/sessions/\(sessionId)/messages", dropAfterServerAcceptCount: 1)
            defer { ClientMessageDropURLProtocol.reset(targetPathSuffix: "", dropAfterServerAcceptCount: 0) }
            let config = URLSessionConfiguration.ephemeral
            config.protocolClasses = [ClientMessageDropURLProtocol.self]
            let interceptedSession = URLSession(configuration: config)
            let api = AgentFlowAPIClient(session: interceptedSession, connectionIdStore: RealtimeConnectionIdStore())
            let profiles = try await Self.storeWithoutComputers(api: api)
            let profile = RemoteHostProfile(
                id: "retry-\(server.baseURL.absoluteString)",
                label: "retry",
                baseURL: server.baseURL,
                scope: .standard
            )
            try await profiles.saveProfile(profile, bearerToken: token)
            _ = try await profiles.selectProfile(id: profile.id)
            let repo = LiveAgentFlowRepository(apiClient: api, profileStore: profiles, signer: RealServerStubSigner())
            let store = AppStores.makeProjectSessionStore(
                projectRepo: repo,
                currentHost: { profile.id }
            )

            store.send(.open(sessionId: sessionId, projectName: "중복 전송 방지 시험", cachedSession: nil))
            try await wait("initial session load") {
                store.state.session?.id == sessionId && !store.state.isLoading
            }

            let draftText = "같은 문장 두 번 보내도 한 번만 저장"
            store.send(.updateComposer(draftText))
            store.send(.sendMessage)
            try await wait("first attempt drops after server accepts") {
                !store.state.isSending && store.state.errorMessage != nil
            }

            let firstIds = ClientMessageDropURLProtocol.capturedClientMessageIds()
            XCTAssertEqual(firstIds.count, 1)
            let firstClientMessageId = try XCTUnwrap(firstIds.first)
            XCTAssertEqual(store.state.composerText, draftText)
            XCTAssertEqual(store.state.pendingClientMessageIdsBySessionId[sessionId]?.clientMessageId, firstClientMessageId)

            if let outputDir = ProcessInfo.processInfo.environment["AF_CAPTURE_CLIENT_MSG_DIR"],
               !outputDir.isEmpty {
                let dirURL = URL(fileURLWithPath: outputDir, isDirectory: true)
                try FileManager.default.createDirectory(at: dirURL, withIntermediateDirectories: true)
                for width: CGFloat in [320, 375] {
                    for (name, scheme) in [("light", ColorScheme.light), ("dark", ColorScheme.dark)] {
                        let view = NavigationStack {
                            ProjectSessionView(
                                sessionId: sessionId,
                                projectName: "중복 전송 방지 시험",
                                initialTitle: "초안 재전송 대화",
                                store: store,
                                sessionScope: .standard,
                                hostId: profile.id,
                                projectId: projectId
                            )
                        }
                        .frame(width: width, height: 680)
                        .environment(\.colorScheme, scheme)

                        let hosting = NSHostingView(rootView: view)
                        hosting.appearance = NSAppearance(named: scheme == .dark ? .darkAqua : .aqua)
                        hosting.frame = NSRect(x: 0, y: 0, width: width, height: 680)
                        let window = NSWindow(
                            contentRect: hosting.frame,
                            styleMask: [.borderless],
                            backing: .buffered,
                            defer: false
                        )
                        window.appearance = hosting.appearance
                        window.contentView = hosting
                        hosting.layoutSubtreeIfNeeded()
                        let rep = try XCTUnwrap(hosting.bitmapImageRepForCachingDisplay(in: hosting.bounds))
                        hosting.cacheDisplay(in: hosting.bounds, to: rep)
                        let png = try XCTUnwrap(rep.representation(using: .png, properties: [:]))
                        try png.write(to: dirURL.appendingPathComponent("client-msg-retry-\(Int(width))-\(name).png"))
                    }
                }
            }

            store.send(.sendMessage)
            try await wait("second retry succeeds with preserved clientMessageId") {
                !store.state.isSending && store.state.composerText.isEmpty
            }

            let allIds = ClientMessageDropURLProtocol.capturedClientMessageIds()
            XCTAssertEqual(allIds.count, 2)
            XCTAssertEqual(allIds[0], allIds[1])
            XCTAssertNil(store.state.pendingClientMessageIdsBySessionId[sessionId])

            let finalDetail = try await repo.fetchSessionDetail(sessionId: sessionId)
            let matchingMessages = finalDetail.messages.filter { $0.role == .user && $0.content.contains(draftText) }
            XCTAssertEqual(matchingMessages.count, 1)
        }
    }

    func testSideChatPmForwardInboxResolveRetryAndRoomTurnSeqAgainstRealServer() async throws {
        let serverHandle = try startServer()
        let desk = Desk(serverHandle)
        let liveDesk = LiveDesk(baseURL: serverHandle.baseURL, token: serverHandle.token, homeDir: serverHandle.homeDir)
        do {
            _ = try await owner(desk, "POST", "/api/setup/complete", [:])
            let projectDir = serverHandle.homeDir.appendingPathComponent("proj-i3371-real", isDirectory: true)
            try FileManager.default.createDirectory(at: projectDir, withIntermediateDirectories: true)
            let project = try await owner(desk, "POST", "/api/projects", [
                "name": "실서버 신규 경로 검증",
                "path": projectDir.path
            ])
            let projectId = try XCTUnwrap(
                (project["project"] as? [String: Any])?["id"] as? String ?? project["id"] as? String
            )
            let createdSession = try await owner(desk, "POST", "/api/sessions", [
                "projectId": projectId,
                "cwd": projectDir.path,
                "title": "원본 세션",
                "provider": "claude",
                "role": "agent",
                "autonomy": "supervised"
            ])
            let sessionId = try XCTUnwrap(
                (createdSession["session"] as? [String: Any])?["id"] as? String ?? createdSession["id"] as? String
            )

            let phone = try await pair(desk, scope: .standard)
            let viewer = try await pair(desk, scope: .readonly)
            let repo = phone.repository
            let viewerRepo = viewer.repository
            let surfaces = LiveSurfaceRepository(apiClient: phone.api, profileStore: phone.profiles, approvals: repo)
            let viewerSurfaces = LiveSurfaceRepository(apiClient: viewer.api, profileStore: viewer.profiles, approvals: viewerRepo)

            let capabilities = try await repo.fetchServerCapabilities()
            XCTAssertTrue(capabilities.supportsSideChat)

            let sideChat = try await repo.createSideChat(
                sessionId: sessionId,
                turnId: nil,
                question: "이 부분만 따로 확인해 주세요"
            )
            XCTAssertTrue(sideChat.isSideChat)
            XCTAssertNotEqual(sideChat.id, sessionId)

            let nestedCode = try await refusalCode {
                _ = try await repo.createSideChat(
                    sessionId: sideChat.id,
                    turnId: nil,
                    question: "중첩 곁가지 질문"
                )
            }
            XCTAssertNotNil(nestedCode)

            let readonlySideChatClientCode = try await refusalCode {
                _ = try await viewerRepo.createSideChat(
                    sessionId: sessionId,
                    turnId: nil,
                    question: "읽기 전용 질문"
                )
            }
            XCTAssertEqual(readonlySideChatClientCode, "mobile_readonly")
            let readonlySideChatStatus = try await status(
                desk,
                "POST",
                "/api/sessions/\(sessionId)/side-chat",
                token: viewer.token,
                ["question": "읽기 전용 질문"]
            )
            XCTAssertEqual(readonlySideChatStatus, 403)

            let pmStatus = try await repo.sendProjectPmMessage(
                projectId: projectId,
                text: "대화에서 전달한 요약입니다."
            )
            XCTAssertFalse(pmStatus.isEmpty)

            let readonlyPmClientCode = try await refusalCode {
                _ = try await viewerRepo.sendProjectPmMessage(
                    projectId: projectId,
                    text: "읽기 전용 전달"
                )
            }
            XCTAssertEqual(readonlyPmClientCode, "mobile_readonly")
            let readonlyPmStatus = try await status(
                desk,
                "POST",
                "/api/orchestration/projects/\(projectId)/pm/messages",
                token: viewer.token,
                ["input": ["text": "읽기 전용 전달", "attachments": []], "whenBusy": "queue"]
            )
            XCTAssertEqual(readonlyPmStatus, 403)

            let ordinaryId = "inb-i3371-action-1"
            let wreqId = "wreq-i3371-protected-1"
            let afId = "af:p1:card-1:attach_stalled"
            _ = try liveDesk.sql(
                "INSERT INTO inbox_items (id, kind, status, priority, notify, title, project_id, attempts, created_at, updated_at) "
                    + "VALUES "
                    + "('\(ordinaryId)', 'error', 'open', 'normal', 'badge', '재시도 가능한 알림', '\(projectId)', 0, '2026-12-26T00:00:00Z', '2026-12-26T00:00:00Z'), "
                    + "('\(wreqId)', 'info', 'open', 'normal', 'badge', '보호된 작업 요청 알림', '\(projectId)', 0, '2026-12-26T00:00:01Z', '2026-12-26T00:00:01Z')"
            )

            try await surfaces.retryNotification(id: ordinaryId)
            let retriedRow = try liveDesk.sql(
                "SELECT status || ':' || attempts FROM inbox_items WHERE id = '\(ordinaryId)'"
            )
            XCTAssertEqual(retriedRow, "open:1")

            try await surfaces.resolveNotification(id: ordinaryId)
            let resolvedStatus = try liveDesk.sql(
                "SELECT status FROM inbox_items WHERE id = '\(ordinaryId)'"
            )
            XCTAssertEqual(resolvedStatus, "resolved")
            let openNotifications = try await surfaces.fetchNotifications()
            XCTAssertFalse(openNotifications.contains { $0.id == ordinaryId })

            let afResolveCode = try await refusalCode {
                try await surfaces.resolveNotification(id: afId)
            }
            XCTAssertEqual(afResolveCode, "af_inbox_read_only")

            let wreqResolveCode = try await refusalCode {
                try await surfaces.resolveNotification(id: wreqId)
            }
            XCTAssertNotNil(wreqResolveCode)

            let wreqRetryCode = try await refusalCode {
                try await surfaces.retryNotification(id: wreqId)
            }
            XCTAssertNotNil(wreqRetryCode)

            let readonlyResolveClientCode = try await refusalCode {
                try await viewerSurfaces.resolveNotification(id: ordinaryId)
            }
            XCTAssertEqual(readonlyResolveClientCode, "mobile_readonly")
            let readonlyRetryClientCode = try await refusalCode {
                try await viewerSurfaces.retryNotification(id: ordinaryId)
            }
            XCTAssertEqual(readonlyRetryClientCode, "mobile_readonly")
            let readonlyResolveStatus = try await status(
                desk, "POST", "/api/inbox/\(ordinaryId)/resolve", token: viewer.token, ["status": "resolved"]
            )
            XCTAssertEqual(readonlyResolveStatus, 403)
            let readonlyRetryStatus = try await status(
                desk, "POST", "/api/inbox/\(ordinaryId)/retry", token: viewer.token, [:]
            )
            XCTAssertEqual(readonlyRetryStatus, 403)

            let botA = try await liveDesk.makeBot("i3371-alpha")
            let botB = try await liveDesk.makeBot("i3371-beta")
            let botC = try await liveDesk.makeBot("i3371-gamma")
            let createdRoom = try await repo.createRoom(
                name: "동시 편집 방",
                mode: "coordinator",
                botIds: [botA, botB],
                maxHops: 4,
                coordinatorBotId: botA,
                starterPrompt: nil
            )
            let snapshotTurnSeq = createdRoom.turnSeq

            let updatedRoom = try await repo.updateRoom(
                roomId: createdRoom.id,
                name: "동시 편집 방 v2",
                botIds: [botA, botB, botC],
                mode: "pipeline",
                maxHops: 4,
                coordinatorBotId: botA,
                turnSeq: snapshotTurnSeq
            )
            XCTAssertEqual(updatedRoom.name, "동시 편집 방 v2")
            XCTAssertEqual(Set(updatedRoom.members), Set([botA, botB, botC]))
            XCTAssertEqual(updatedRoom.turnSeq, snapshotTurnSeq + 1)

            let staleTurnSeqCode = try await refusalCode {
                _ = try await repo.updateRoom(
                    roomId: createdRoom.id,
                    name: "옛 초안 덮어쓰기",
                    botIds: [botA, botB],
                    mode: "coordinator",
                    maxHops: 4,
                    coordinatorBotId: botA,
                    turnSeq: snapshotTurnSeq
                )
            }
            XCTAssertEqual(staleTurnSeqCode, "turn_seq_conflict")

            let readonlyRoomClientCode = try await refusalCode {
                _ = try await viewerRepo.updateRoom(
                    roomId: createdRoom.id,
                    name: "읽기 전용 수정",
                    botIds: [botA, botB],
                    mode: "coordinator",
                    maxHops: 4,
                    coordinatorBotId: botA,
                    turnSeq: updatedRoom.turnSeq
                )
            }
            XCTAssertEqual(readonlyRoomClientCode, "mobile_readonly")
            let readonlyRoomStatus = try await status(
                desk,
                "PATCH",
                "/api/bots/rooms/\(createdRoom.id)",
                token: viewer.token,
                ["name": "읽기 전용 수정", "members": [botA, botB], "mode": "coordinator", "turnSeq": updatedRoom.turnSeq]
            )
            XCTAssertEqual(readonlyRoomStatus, 403)
        } catch {
            await serverHandle.stop()
            throw error
        }
        await serverHandle.stop()
    }
}

private final class ClientMessageDropURLProtocol: URLProtocol, @unchecked Sendable {
    private static let lock = NSLock()
    nonisolated(unsafe) private static var targetPathSuffix = ""
    nonisolated(unsafe) private static var remainingDrops = 0
    nonisolated(unsafe) private static var seenClientMessageIds: [String] = []
    private let forwardSession = URLSession(configuration: .ephemeral)
    private var activeTask: URLSessionDataTask?

    static func reset(targetPathSuffix: String, dropAfterServerAcceptCount: Int) {
        lock.lock()
        self.targetPathSuffix = targetPathSuffix
        self.remainingDrops = dropAfterServerAcceptCount
        self.seenClientMessageIds = []
        lock.unlock()
    }

    static func capturedClientMessageIds() -> [String] {
        lock.lock()
        defer { lock.unlock() }
        return seenClientMessageIds
    }

    override class func canInit(with request: URLRequest) -> Bool { true }
    override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }

    private static func readBody(from request: URLRequest) -> Data? {
        if let body = request.httpBody { return body }
        guard let stream = request.httpBodyStream else { return nil }
        stream.open()
        defer { stream.close() }
        var data = Data()
        var buffer = [UInt8](repeating: 0, count: 4096)
        while stream.hasBytesAvailable {
            let count = stream.read(&buffer, maxLength: buffer.count)
            if count <= 0 { break }
            data.append(buffer, count: count)
        }
        return data
    }

    override func startLoading() {
        var forwarded = request
        let bodyData = Self.readBody(from: request)
        if let bodyData {
            forwarded.httpBody = bodyData
        }
        let isTargetPost: Bool
        Self.lock.lock()
        let matches = !Self.targetPathSuffix.isEmpty
            && request.httpMethod == "POST"
            && (request.url?.path.hasSuffix(Self.targetPathSuffix) == true)
        var shouldDrop = false
        if matches {
            if let bodyData,
               let object = try? JSONSerialization.jsonObject(with: bodyData) as? [String: Any],
               let clientMessageId = object["clientMessageId"] as? String {
                Self.seenClientMessageIds.append(clientMessageId)
            }
            if Self.remainingDrops > 0 {
                Self.remainingDrops -= 1
                shouldDrop = true
            }
        }
        isTargetPost = matches
        let dropAfterForward = isTargetPost && shouldDrop
        Self.lock.unlock()

        let task = forwardSession.dataTask(with: forwarded) { [weak self] data, response, error in
            guard let self else { return }
            if dropAfterForward {
                self.client?.urlProtocol(self, didFailWithError: URLError(.networkConnectionLost))
                return
            }
            if let error {
                self.client?.urlProtocol(self, didFailWithError: error)
                return
            }
            if let response {
                self.client?.urlProtocol(self, didReceive: response, cacheStoragePolicy: .notAllowed)
            }
            if let data {
                self.client?.urlProtocol(self, didLoad: data)
            }
            self.client?.urlProtocolDidFinishLoading(self)
        }
        activeTask = task
        task.resume()
    }

    override func stopLoading() {
        activeTask?.cancel()
        activeTask = nil
    }
}
#endif
