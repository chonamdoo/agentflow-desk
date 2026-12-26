#if os(macOS)
@testable import AgentFlowData
@testable import AgentFlowDomain
@testable import AgentFlowFeatures
import AppKit
import Factory
import SwiftUI
import XCTest

@MainActor
private final class Followed {
    var ids: [String] = []
}

@MainActor
final class SessionFollowTests: XCTestCase {
    private let send = "POST /api/sessions/s/messages"
    private let heldSend = "desk.tail.ts.net POST /api/sessions/s/messages"

    private struct Opened {
        let desk: ScreenActionDesk
        let store: ProjectSessionStore
        let screen: HostedScreen
        let followed: Followed
    }

    private func detail(_ id: String, _ texts: [String] = []) -> String {
        let items = texts.enumerated().map { index, text in
            #"{"turnId":"turn-\#(index)","position":\#(index),"item":{"id":"item-\#(index)","kind":"user_message","input":{"text":"\#(text)"}}}"#
        }
        return #"{"session":{"id":"\#(id)","projectId":"p","title":"회의","status":"idle","role":"pm","provider":"unheard-of"},"items":[\#(items.joined(separator: ","))]}"#
    }

    private func receipt(_ sessionId: String?) -> String {
        let field = sessionId.map { #""sessionId":"\#($0)","# } ?? ""
        return #"{"ok":true,\#(field)"status":"running"}"#
    }

    private let card = "moved-session-open"

    private func shown(_ id: String, _ store: ProjectSessionStore) async -> HostedScreen {
        let screen = HostedScreen(
            ProjectSessionView(sessionId: id, projectName: "", initialTitle: "", store: store),
            width: 360
        )
        await waitForScreen("\(id) 대화") {
            screen.settle()
            return store.state.sessionId == id && store.state.session != nil && !store.state.isFetching
        }
        return screen
    }

    private func moved() async throws -> Opened {
        let opened = try await open(reply: receipt("t"))
        await sendAndHold(opened)
        try await finish(opened)
        return opened
    }

    private func reopenOld(_ opened: Opened) async {
        opened.store.send(.open(sessionId: "s", projectName: "", cachedSession: nil))
        await waitForScreen("이전 대화") {
            opened.screen.settle()
            return opened.store.state.session?.id == "s" && !opened.store.state.isFetching
        }
    }

    private func open(reply: String, status: Int = 200) async throws -> Opened {
        let desk = try await ScreenActionDesk()
        desk.server.reply("GET /api/sessions/s", detail("s"))
        desk.server.reply("GET /api/sessions/t", detail("t", ["옮길 글"]))
        desk.server.reply("GET /api/sessions/z", detail("z"))
        desk.server.reply(send, status: status, reply)
        let store = AppStores.makeProjectSessionStore(projectRepo: desk.repository)
        let followed = Followed()
        let screen = HostedScreen(
            ProjectSessionView(sessionId: "s", projectName: "", initialTitle: "", store: store)
                .followingMovedSession { followed.ids.append($0) },
            width: 360
        )
        await waitForScreen("열린 대화") {
            screen.settle()
            return store.state.sessionId == "s" && store.state.session != nil && !store.state.isFetching
        }
        return Opened(desk: desk, store: store, screen: screen, followed: followed)
    }

    private func sendAndHold(_ opened: Opened) async {
        opened.desk.server.hold(heldSend)
        opened.store.send(.updateComposer("옮길 글"))
        opened.store.send(.sendMessage)
        await waitForScreen("보내는 중") { opened.desk.server.waiting(self.heldSend) == 1 }
        XCTAssertTrue(opened.store.state.isSending)
    }

    private func finish(_ opened: Opened) async throws {
        opened.desk.server.release(heldSend)
        try await Task.sleep(for: .milliseconds(300))
        opened.screen.settle()
    }

    func testAnotherSessionIdOpensThatConversationAndKeepsTheLaterDraftAndAttachmentBehind() async throws {
        let opened = try await open(reply: receipt("t"))
        defer { opened.screen.close() }
        await sendAndHold(opened)
        let later = ChatAttachmentDraft(name: "다음 자료.txt", mimeType: "text/plain", dataBase64: "7J6Q66OM", sizeBytes: 6)
        opened.store.send(.updateComposer("남길 글"))
        opened.store.send(.updateAttachments([later]))
        try await finish(opened)
        XCTAssertEqual(opened.followed.ids, ["t"])
        XCTAssertFalse(opened.store.state.isSending)
        XCTAssertFalse(opened.store.state.isAwaitingReply)

        opened.store.send(.open(sessionId: "t", projectName: "", cachedSession: nil))
        await waitForScreen("새 대화") { opened.store.state.messages.map(\.content) == ["옮길 글"] }
        XCTAssertEqual(opened.store.state.composerText, "")
        XCTAssertTrue(opened.store.state.attachments.isEmpty)
        XCTAssertFalse(opened.store.state.isSending)

        opened.store.send(.open(sessionId: "s", projectName: "", cachedSession: nil))
        XCTAssertEqual(opened.store.state.composerText, "남길 글")
        XCTAssertEqual(opened.store.state.attachments, [later])
        XCTAssertFalse(opened.store.state.isSending)
    }

    func testTheSameMissingOrEmptySessionIdStays() async throws {
        for reported in ["s", nil, ""] as [String?] {
            let opened = try await open(reply: receipt(reported))
            await sendAndHold(opened)
            try await finish(opened)
            XCTAssertEqual(opened.followed.ids, [], "\(reported ?? "없음")")
            XCTAssertEqual(opened.store.state.sessionId, "s")
            XCTAssertNil(opened.store.state.movedSession)
            XCTAssertEqual(opened.store.state.movedToBySessionId, [:])
            XCTAssertNil(opened.screen.element(card), "\(reported ?? "없음")")
            XCTAssertFalse(opened.store.state.isSending)
            XCTAssertEqual(opened.store.state.composerText, "")
            opened.screen.close()
        }
    }

    func testLeavingForAnotherConversationDuringTheWaitDoesNotPullTheScreenBack() async throws {
        let opened = try await open(reply: receipt("t"))
        defer { opened.screen.close() }
        await sendAndHold(opened)
        opened.store.send(.open(sessionId: "z", projectName: "", cachedSession: nil))
        try await finish(opened)
        XCTAssertEqual(opened.followed.ids, [])
        XCTAssertEqual(opened.store.state.sessionId, "z")
        XCTAssertNil(opened.store.state.movedSession)
        XCTAssertEqual(opened.store.state.movedToBySessionId, ["s": "t"])
        await reopenOld(opened)
        XCTAssertNotNil(opened.screen.element(card))
        XCTAssertEqual(opened.followed.ids, [])
    }

    func testSwitchingComputersDuringTheWaitDoesNotFollow() async throws {
        let opened = try await open(reply: receipt("t"))
        defer { opened.screen.close() }
        await sendAndHold(opened)
        opened.store.send(.resetForConnectionChange)
        try await finish(opened)
        XCTAssertEqual(opened.followed.ids, [])
        XCTAssertNil(opened.store.state.movedSession)
        XCTAssertEqual(opened.store.state.movedToBySessionId, [:])
        XCTAssertNil(opened.screen.element(card))
    }

    func testAFailedSendStaysAndKeepsTheText() async throws {
        let opened = try await open(
            reply: #"{"error":{"code":"internal","message":"보내지 못했습니다."}}"#, status: 500
        )
        defer { opened.screen.close() }
        opened.store.send(.updateComposer("옮길 글"))
        opened.store.send(.sendMessage)
        await waitForScreen("실패") { opened.store.state.errorMessage != nil && !opened.store.state.isSending }
        opened.screen.settle()
        XCTAssertEqual(opened.followed.ids, [])
        XCTAssertEqual(opened.store.state.sessionId, "s")
        XCTAssertEqual(opened.store.state.composerText, "옮길 글")
        XCTAssertNil(opened.screen.element(card))
    }

    func testTheOldConversationShowsACardThatOpensTheNewOne() async throws {
        let opened = try await moved()
        defer { opened.screen.close() }
        opened.store.send(.updateComposer("남길 글"))
        opened.screen.settle()
        let label: String? = (opened.screen.element(card) as AnyObject?)?.accessibilityLabel?()
        XCTAssertEqual(label, "새 대화 열기")
        XCTAssertTrue(opened.screen.press(card))
        XCTAssertEqual(opened.followed.ids, ["t", "t"])
        XCTAssertEqual(opened.store.state.sessionId, "s")
        XCTAssertEqual(opened.store.state.composerText, "남길 글")
    }

    func testTheCardSaysWhereTheLastMessageWentInTheDecidedWords() async throws {
        let opened = try await moved()
        defer { opened.screen.close() }
        XCTAssertTrue(opened.screen.shows("새 대화에서 이어졌어요"))
        XCTAssertTrue(opened.screen.shows("마지막에 보낸 말은 새 대화로 이어졌어요. 여기 있던 대화와 쓰던 글은 그대로 남아 있어요."))
    }

    func testMovingOnAgainPointsTheCardAtTheLatestConversation() async throws {
        let opened = try await moved()
        defer { opened.screen.close() }
        opened.desk.server.reply(send, receipt("u"))
        opened.store.send(.updateComposer("한 번 더"))
        opened.store.send(.sendMessage)
        await waitForScreen("또 넘어간 보내기") {
            opened.screen.settle()
            return opened.followed.ids == ["t", "u"]
        }
        XCTAssertEqual(opened.store.state.movedToBySessionId, ["s": "u"])
        XCTAssertTrue(opened.screen.press(card))
        XCTAssertEqual(opened.followed.ids, ["t", "u", "u"])
    }

    func testTheCardIsOnlyOnTheConversationThatMoved() async throws {
        let opened = try await moved()
        defer { opened.screen.close() }
        XCTAssertNotNil(opened.screen.element(card))
        let other = await shown("z", opened.store)
        defer { other.close() }
        XCTAssertNil(other.element(card))
        let new = await shown("t", opened.store)
        defer { new.close() }
        XCTAssertNil(new.element(card))
        let old = await shown("s", opened.store)
        defer { old.close() }
        XCTAssertNotNil(old.element(card))
    }

    func testAnotherComputerDoesNotSeeTheCard() async throws {
        let opened = try await moved()
        defer { opened.screen.close() }
        XCTAssertNotNil(opened.screen.element(card))
        opened.store.send(.resetForConnectionChange)
        await reopenOld(opened)
        XCTAssertEqual(opened.store.state.movedToBySessionId, [:])
        XCTAssertNil(opened.screen.element(card))
    }

    func testALaterMessageThatStaysHereRemovesTheCard() async throws {
        let opened = try await moved()
        defer { opened.screen.close() }
        XCTAssertNotNil(opened.screen.element(card))
        opened.desk.server.reply(send, receipt("s"))
        opened.store.send(.updateComposer("다시 여기로"))
        opened.store.send(.sendMessage)
        await waitForScreen("여기 남은 보내기") {
            opened.screen.settle()
            return !opened.store.state.isSending
        }
        XCTAssertEqual(opened.store.state.movedToBySessionId, [:])
        XCTAssertNil(opened.screen.element(card))
    }

    func testOpeningADeletedNewConversationLeavesTheOldOneAsItWas() async throws {
        let opened = try await moved()
        defer { opened.screen.close() }
        opened.desk.server.reply(
            "GET /api/sessions/t", status: 404, #"{"error":{"code":"not_found","message":"없는 대화입니다."}}"#
        )
        opened.store.send(.updateComposer("남길 글"))
        XCTAssertTrue(opened.screen.press(card))
        XCTAssertEqual(opened.followed.ids, ["t", "t"])
        opened.store.send(.open(sessionId: "t", projectName: "", cachedSession: nil))
        await waitForScreen("없는 대화") { opened.store.state.accessState.isUnavailable && !opened.store.state.isFetching }
        XCTAssertEqual(opened.store.state.messages, [])
        await reopenOld(opened)
        XCTAssertFalse(opened.store.state.accessState.isUnavailable)
        XCTAssertNil(opened.store.state.errorMessage)
        XCTAssertEqual(opened.store.state.composerText, "남길 글")
        XCTAssertNotNil(opened.screen.element(card))
    }

    func testOpeningAnArchivedNewConversationLeavesTheOldOneAsItWas() async throws {
        let opened = try await moved()
        defer { opened.screen.close() }
        opened.desk.server.reply(
            "GET /api/sessions/t",
            detail("t", ["옮길 글"]).replacingOccurrences(of: #""status":"idle""#, with: #""status":"archived""#)
        )
        opened.store.send(.updateComposer("남길 글"))
        XCTAssertTrue(opened.screen.press(card))
        XCTAssertEqual(opened.followed.ids, ["t", "t"])
        opened.store.send(.open(sessionId: "t", projectName: "", cachedSession: nil))
        await waitForScreen("보관된 대화") {
            opened.store.state.session?.isArchived == true && !opened.store.state.isFetching
        }
        XCTAssertNil(opened.store.state.errorMessage)
        await reopenOld(opened)
        XCTAssertEqual(opened.store.state.composerText, "남길 글")
        XCTAssertNotNil(opened.screen.element(card))
    }

    func testTheHomeChatReceiptNamesTheNewConversation() async throws {
        let desk = try await ScreenActionDesk()
        desk.server.reply(
            "GET /api/orchestration/orchestrator",
            #"{"session":{"id":"s","projectId":"p","title":"담당","status":"idle","role":"orchestrator"}}"#
        )
        desk.server.reply(send, receipt("t"))
        let moved = try await desk.repository.sendOrchestratorPrompt(
            "자료를 봐 주세요", model: nil, attachments: [],
            materialRef: MaterialRef(id: "m", projectId: "p", sha256: String(repeating: "a", count: 64), kind: .notes)
        )
        XCTAssertEqual(moved.sessionId, "t")
        desk.server.reply(send, receipt(nil))
        let stayed = try await desk.repository.sendOrchestratorPrompt(
            "자료를 봐 주세요", model: nil, attachments: [],
            materialRef: MaterialRef(id: "m", projectId: "p", sha256: String(repeating: "a", count: 64), kind: .notes)
        )
        XCTAssertEqual(stayed.sessionId, "s")
    }

    private func sentFromS(_ state: ProjectSessionState, _ text: String) -> ProjectSessionState {
        let reducer = ProjectSessionReducer()
        var next = state
        for intent in [
            ProjectSessionIntent.open(sessionId: "z", projectName: "", cachedSession: nil),
            .open(sessionId: "s", projectName: "", cachedSession: nil),
            .updateComposer(text),
            .sendMessage
        ] {
            next = reducer.reduce(state: next, intent: intent).state
        }
        return next
    }

    private func answered(_ state: ProjectSessionState, _ sendToken: Int, _ destination: String?) -> ProjectSessionState {
        ProjectSessionReducer().reduce(
            state: state,
            intent: .delivered(sessionId: "s", sentText: "글", sendToken: sendToken, movedTo: destination)
        ).state
    }

    func testALateOlderAnswerDoesNotReplaceTheNewerOne() throws {
        let older = sentFromS(ProjectSessionState(), "먼저 보낸 글")
        let newer = sentFromS(older, "나중에 보낸 글")
        let first = try XCTUnwrap(older.activeSendToken)
        let second = try XCTUnwrap(newer.activeSendToken)

        let moved = answered(newer, second, "u")
        XCTAssertEqual(moved.movedToBySessionId, ["s": "u"])
        XCTAssertEqual(answered(moved, first, "t").movedToBySessionId, ["s": "u"])
        XCTAssertEqual(answered(moved, first, nil).movedToBySessionId, ["s": "u"])
        XCTAssertEqual(answered(answered(newer, second, nil), first, "t").movedToBySessionId, [:])
        XCTAssertEqual(answered(answered(newer, first, "t"), second, "u").movedToBySessionId, ["s": "u"])
    }

    func testAnAnswerFromThePreviousComputerChangesNothing() throws {
        let old = sentFromS(ProjectSessionState(), "이전 컴퓨터의 글")
        let oldToken = try XCTUnwrap(old.activeSendToken)
        let reset = ProjectSessionReducer().reduce(state: old, intent: .resetForConnectionChange).state
        let new = sentFromS(reset, "새 컴퓨터의 글")
        for destination in ["t", nil] as [String?] {
            let late = answered(new, oldToken, destination)
            XCTAssertEqual(late.movedToBySessionId, [:])
            XCTAssertNil(late.movedSession)
            XCTAssertTrue(late.isSending)
        }
        let moved = answered(new, try XCTUnwrap(new.activeSendToken), "u")
        XCTAssertEqual(moved.movedSession?.to, "u")
        XCTAssertEqual(answered(moved, oldToken, nil).movedToBySessionId, ["s": "u"])
    }

    func testAFirstChatThatMovedShowsTheSentWordsOnceAndStopsWaiting() throws {
        let reducer = OrchestratorReducer()
        func detail(_ id: String, _ texts: [String]) -> ProjectSessionDetail {
            ProjectSessionDetail(
                session: ProjectSessionSummary(id: id, projectId: "p", title: "담당", status: "idle"),
                messages: texts.enumerated().map { ProjectSessionMessage(id: "\(id)-\($0.offset)", role: .user, content: $0.element) }
            )
        }
        var state = OrchestratorState()
        state = reducer.reduce(
            state: state,
            intent: .sessionLoaded(detail("s", ["하나", "둘", "셋"]), generation: state.loadGeneration)
        ).state
        state = reducer.reduce(state: state, intent: .updateComposer("자료를 봐 주세요")).state
        state = reducer.reduce(state: state, intent: .submitPrompt).state
        let token = try XCTUnwrap(state.activeSendToken)
        state = reducer.reduce(
            state: state,
            intent: .promptAccepted(sessionId: "t", status: "running", sentText: "자료를 봐 주세요", sendToken: token)
        ).state
        state = reducer.reduce(
            state: state,
            intent: .sessionLoaded(detail("t", ["자료를 봐 주세요"]), generation: state.loadGeneration)
        ).state
        XCTAssertEqual(state.messages.map(\.text), ["자료를 봐 주세요"])
        XCTAssertFalse(state.isAwaitingReply)
    }

    func testTheNewConversationStacksOnTopSoBackReturnsToTheOldOne() {
        let old = AppRoute.projectSession(projectId: "p", sessionId: "s", projectName: "", initialTitle: "")
        let new = AppRoute.projectSession(projectId: "p", sessionId: "t", projectName: "", initialTitle: "")
        let router = AppRouter()
        router.selectedTab = .projects
        router.push(old)
        router.follow(from: old, to: new)
        XCTAssertEqual(router.projectsPath, [old, new])
        router.pop()
        XCTAssertEqual(router.projectsPath, [old])
        router.push(.settings)
        router.follow(from: old, to: new)
        XCTAssertEqual(router.projectsPath, [old, .settings])
    }

    func testRootViewFollowsMovedSessionSoProjectsPathBecomesST() async throws {
        struct IdleRealtimeClient: RoomRealtimeClient {
            func streamRoomEvents(roomId: String) -> AsyncStream<DeskRoomEvent> { AsyncStream { $0.finish() } }
            func streamAccountFailoverEvents() -> AsyncStream<DeskFailoverRealtimeEvent> { AsyncStream { $0.finish() } }
        }

        QaResumeAnchorStore().clear()
        PushTokenCenter.shared.update(deviceToken: Data([0xab, 0xcd]))
        let desk = try await ScreenActionDesk()
        desk.server.reply("GET /api/sessions/s", detail("s", ["이전 말"]))
        desk.server.reply("GET /api/sessions/t", detail("t", ["새 말"]))
        desk.server.reply(
            "GET /api/snapshot",
            #"{"projects":[{"id":"p","name":"프로젝트","path":"/tmp/p","sessions":[{"id":"s","projectId":"p","title":"회의","status":"idle","role":"pm"},{"id":"t","projectId":"p","title":"새 회의","status":"idle","role":"pm"}]}],"sessions":[{"id":"s","projectId":"p","title":"회의","status":"idle","role":"pm"},{"id":"t","projectId":"p","title":"새 회의","status":"idle","role":"pm"}]}"#
        )
        for route in ["GET /api/health", "GET /api/mobile/devices", "GET /api/bots/status", "GET /api/host/status", "GET /api/bots/rooms", "GET /api/sessions/resumable", "GET /api/inbox"] {
            desk.server.reply(route, #"{"ok":true,"devices":[],"rooms":[],"sessions":[]}"#)
        }
        desk.server.reply("POST /api/mobile/push-token", #"{"ok":true,"registered":true}"#)

        Container.shared.manager.reset()
        Scope.singleton.reset()
        defer {
            Container.shared.manager.reset()
            Scope.singleton.reset()
        }
        Container.shared.apiClient.register { desk.api }
        Container.shared.remoteProfileStore.register { desk.profiles }
        Container.shared.biometricSigner.register { ScreenActionSigner() }
        Container.shared.roomRealtimeClient.register { IdleRealtimeClient() }

        let stores = AppStores(receivesSystemNotifications: false)
        let router = AppRouter()
        stores.connection.send(.pairingSucceeded(desk.profile, attemptId: 0))
        stores.projects.send(.load)
        router.selectedTab = .projects
        let old = AppRoute.projectSession(projectId: "p", sessionId: "s", projectName: "프로젝트", initialTitle: "회의")

        let screen = HostedScreen(RootView(router: router, stores: stores), width: 320)
        defer { screen.close() }
        await waitForScreen("프로젝트 p 로드 완료") {
            stores.projects.state.projects.contains { $0.id == "p" }
        }
        router.push(old)
        await waitForScreen("기존 대화 s 열림") {
            stores.projectSession.state.sessionId == "s" && !stores.projectSession.state.isLoading
        }

        stores.projectSession.send(.updateComposer("새로 보낼 글"))
        stores.projectSession.send(.sendMessage)
        let token = try XCTUnwrap(stores.projectSession.state.activeSendToken)
        stores.projectSession.send(.delivered(sessionId: "s", sentText: "새로 보낼 글", sendToken: token, movedTo: "t"))

        await waitForScreen("RootView [s, t] 스택 이동") {
            router.projectsPath.compactMap { route -> String? in
                if case .projectSession(_, let id, _, _) = route { return id }
                return nil
            } == ["s", "t"]
        }
        let ids = router.projectsPath.compactMap { route -> String? in
            if case .projectSession(_, let id, _, _) = route { return id }
            return nil
        }
        XCTAssertEqual(ids, ["s", "t"])
        router.pop()
        XCTAssertEqual(router.projectsPath, [old])
    }
}
#endif
