#if os(macOS)
@testable import AgentFlowData
@testable import AgentFlowDomain
@testable import AgentFlowFeatures
import Factory
import SwiftUI
import XCTest

private struct QuietRealtimeClient: RoomRealtimeClient {
    func streamRoomEvents(roomId: String) -> AsyncStream<DeskRoomEvent> { AsyncStream { $0.finish() } }
    func streamAccountFailoverEvents() -> AsyncStream<DeskFailoverRealtimeEvent> { AsyncStream { $0.finish() } }
}

@MainActor
final class ChatStartTests: XCTestCase {
    private let request = "POST /api/orchestration/home/project-request"

    override func setUp() async throws {
        UserDefaults.standard.removeObject(forKey: LastChatStore.key)
    }

    override func tearDown() async throws {
        UserDefaults.standard.removeObject(forKey: LastChatStore.key)
        resetDependencies()
    }

    private func resetDependencies() {
        Container.shared.manager.reset()
        Scope.singleton.reset()
    }

    private func session(_ id: String, in project: String, at seconds: TimeInterval, archived: Bool = false) -> ProjectSessionSummary {
        ProjectSessionSummary(
            id: id, projectId: project, title: "대화 \(id)", status: "idle",
            updatedAt: Date(timeIntervalSince1970: seconds), archivedAt: archived ? "2026-12-01T00:00:00Z" : nil
        )
    }

    private func project(_ id: String, _ sessions: [ProjectSessionSummary] = []) -> ProjectSummary {
        ProjectSummary(id: id, name: id, path: "/\(id)", activeSessions: 0, needsYouCount: 0, cardState: .idle, sessions: sessions)
    }

    private func resolved(_ projects: [ProjectSummary], _ projectId: String?, _ sessionId: String? = nil) -> [String?] {
        let start = ChatStart.resolve(projects, last: projectId.map { LastChat(projectId: $0, sessionId: sessionId) })
        return [start?.project.id, start?.session?.id]
    }

    func testTheLastChatWinsThenItsProjectThenTheNewestChat() {
        let projects = [
            project("a", [session("a1", in: "a", at: 10), session("a2", in: "a", at: 20), session("old", in: "a", at: 90, archived: true)]),
            project("b", [session("b1", in: "b", at: 30)]),
            project("empty")
        ]
        XCTAssertEqual(resolved(projects, "a", "a1"), ["a", "a1"])
        XCTAssertEqual(resolved(projects, "a", "gone"), ["a", "a2"])
        XCTAssertEqual(resolved(projects, "a", "old"), ["a", "a2"])
        XCTAssertEqual(resolved(projects, "gone", "x"), ["b", "b1"])
        XCTAssertEqual(resolved(projects, nil), ["b", "b1"])
        XCTAssertEqual(resolved(projects, "empty"), ["empty", nil])
        XCTAssertEqual(resolved([project("empty")], nil), ["empty", nil])
        XCTAssertNil(ChatStart.resolve([], last: LastChat(projectId: "a", sessionId: "a1")))
    }

    func testASavedTaskConversationOpensAgainButIsNotPickedByItself() {
        let task = ProjectSessionSummary(
            id: "t", projectId: "a", title: "작업 대화", status: "idle",
            updatedAt: Date(timeIntervalSince1970: 20), parentSessionId: "a1"
        )
        let pm = session("a1", in: "a", at: 10)
        var apart = project("a", [pm])
        apart.taskSessions = [task]
        for projects in [[apart], [project("a", [pm, task])]] {
            XCTAssertEqual(resolved(projects, "a", "t"), ["a", "t"])
            XCTAssertEqual(resolved(projects, "a"), ["a", "a1"])
            XCTAssertEqual(resolved(projects, nil), ["a", "a1"])
        }
    }

    func testEachComputerKeepsItsOwnLastChat() throws {
        let suite = "chat-start-\(UUID().uuidString)"
        let defaults = try XCTUnwrap(UserDefaults(suiteName: suite))
        defer { defaults.removePersistentDomain(forName: suite) }
        let store = LastChatStore(defaults: defaults)
        store.remember(LastChat(projectId: "a", sessionId: "a1"), on: "desk")
        store.remember(LastChat(projectId: "b", sessionId: nil), on: "studio")
        XCTAssertEqual(LastChatStore(defaults: defaults).chat(on: "desk"), LastChat(projectId: "a", sessionId: "a1"))
        XCTAssertEqual(store.chat(on: "studio"), LastChat(projectId: "b", sessionId: nil))
        XCTAssertNil(store.chat(on: "other"))
    }

    func testLosingTheProjectOrTheComputerClosesTheOpenChat() {
        let router = AppRouter()
        let chat = ChatRoot.session(projectId: "a", sessionId: "a1", projectName: "a", title: "대화")
        router.showChat(chat)
        router.reconcileProjects(["a", "b"])
        XCTAssertEqual(router.chat, chat)
        router.reconcileProjects(["b"])
        XCTAssertEqual(router.chat, .unopened)
        router.showChat(chat)
        router.leavePreviousComputer()
        XCTAssertEqual(router.chat, .unopened)
    }

    private func openApp(_ snapshot: String) async throws -> (desk: ScreenActionDesk, stores: AppStores, router: AppRouter, screen: HostedScreen) {
        let desk = try await ScreenActionDesk()
        desk.server.reply("GET /api/snapshot", snapshot)
        desk.server.reply("GET /api/health", #"{"ok":true}"#)
        desk.server.reply("GET /api/mobile/devices", #"{"devices":[]}"#)
        for id in ["a1", "a2", "b1", "pm-1"] {
            desk.server.reply(
                "GET /api/sessions/\(id)",
                #"{"session":{"id":"\#(id)","projectId":"\#(id == "b1" ? "b" : "a")","title":"대화 \#(id)","status":"idle","role":"agent"},"items":[]}"#
            )
        }
        resetDependencies()
        Container.shared.apiClient.register { desk.api }
        Container.shared.remoteProfileStore.register { desk.profiles }
        Container.shared.biometricSigner.register { ScreenActionSigner() }
        Container.shared.roomRealtimeClient.register { QuietRealtimeClient() }
        let stores = AppStores(receivesSystemNotifications: false)
        let router = AppRouter()
        return (desk, stores, router, HostedScreen(RootView(router: router, stores: stores), height: 844))
    }

    private let snapshot = #"""
    {"projects":[{"id":"a","name":"독서 모임","path":"/a"},{"id":"b","name":"가계부","path":"/b"}],"sessions":[
    {"id":"a1","projectId":"a","title":"대화 a1","status":"idle","updatedAt":"2026-12-01T00:00:00.000Z"},
    {"id":"a2","projectId":"a","title":"대화 a2","status":"idle","updatedAt":"2026-12-02T00:00:00.000Z"},
    {"id":"b1","projectId":"b","title":"대화 b1","status":"idle","updatedAt":"2026-12-03T00:00:00.000Z"}]}
    """#

    private func root(_ router: AppRouter) -> String? {
        guard case .session(_, let id, _, _) = router.chat else { return nil }
        return id
    }

    func testTheAppOpensTheLastChatAndKeepsTheTabs() async throws {
        LastChatStore().remember(LastChat(projectId: "a", sessionId: "a1"), on: "https://desk.tail.ts.net")
        let (_, stores, router, screen) = try await openApp(snapshot)
        defer { screen.close() }
        await waitForScreen("마지막 대화") { stores.projectSession.state.session?.id == "a1" }
        XCTAssertEqual(root(router), "a1")
        XCTAssertEqual(router.homePath, [])
        screen.settle()
        let ids = screen.identifiers()
        for id in ["home-drawer-button", "home-project-target", "home-status-pill", "main-tab-home", "main-tab-confirmations", "main-tab-projects"] {
            XCTAssertTrue(ids.contains(id), id)
        }
        XCTAssertFalse(ids.contains("main-tab-bots"))
        XCTAssertFalse(ids.contains("home-composer-field"))

        router.selectedTab = .projects
        router.push(.projectSession(projectId: "b", sessionId: "b1", projectName: "가계부", initialTitle: "대화 b1"))
        await waitForScreen("다른 탭에서 연 대화 기억") {
            LastChatStore().chat(on: "https://desk.tail.ts.net") == LastChat(projectId: "b", sessionId: "b1") && root(router) == "b1"
        }
    }

    func testAProjectWithoutChatsStartsANewOneAndOpensTheDeliveredChat() async throws {
        let empty = #"{"projects":[{"id":"a","name":"독서 모임","path":"/a"}],"sessions":[]}"#
        let (desk, stores, router, screen) = try await openApp(empty)
        defer { screen.close() }
        await waitForScreen("새 대화") { router.chat == .newChat && stores.orchestrator.state.selectedProjectId == "a" }
        XCTAssertEqual(LastChatStore().chat(on: desk.profile.id), LastChat(projectId: "a", sessionId: nil))
        desk.server.reply(request, #"{"kind":"delivered","bindingId":"bind-1","homeMessageId":"hm-1","projectId":"a","sessionId":"pm-1"}"#)
        stores.orchestrator.send(.updateComposer("모임 일정을 정리해 줘"))
        stores.orchestrator.send(.submitPrompt)
        await waitForScreen("전달된 대화") { root(router) == "pm-1" }
        XCTAssertEqual(stores.orchestrator.state.projectRequestState, .idle)
        XCTAssertEqual(desk.server.requests(request).count, 1)
        XCTAssertTrue(desk.server.requests(request).first?.body.contains(#""targetProjectId":"a""#) == true)
    }

    func testTheFirstMessageOfANewChatKeepsItsAttachment() async throws {
        let empty = #"{"projects":[{"id":"a","name":"독서 모임","path":"/a"}],"sessions":[]}"#
        let (desk, stores, router, screen) = try await openApp(empty)
        defer { screen.close() }
        await waitForScreen("새 대화") { router.chat == .newChat && stores.orchestrator.state.selectedProjectId == "a" }
        desk.server.reply(
            "POST /api/orchestration/projects/a/pm",
            #"{"session":{"id":"pm-1","projectId":"a","title":"독서 모임 PM","status":"idle","role":"pm"}}"#
        )
        desk.server.reply("POST /api/sessions/pm-1/messages", #"{"sessionId":"pm-1","status":"sent"}"#)
        stores.orchestrator.send(.updateComposer("명단을 정리해 줘"))
        stores.orchestrator.send(.updateAttachments([
            ChatAttachmentDraft(id: "f1", name: "명단.txt", mimeType: "text/plain", dataBase64: "YWJj", sizeBytes: 3)
        ]))
        stores.orchestrator.send(.submitPrompt)
        await waitForScreen("전달된 대화") { root(router) == "pm-1" }
        XCTAssertEqual(desk.server.requests(request).count, 0)
        XCTAssertTrue(desk.server.requests("POST /api/sessions/pm-1/messages").first?.body.contains("명단.txt") == true)
        XCTAssertTrue(stores.orchestrator.state.attachments.isEmpty)
    }

    func testTheOverallChatStaysOpenWithoutAProject() async throws {
        let (_, stores, router, screen) = try await openApp(snapshot)
        defer { screen.close() }
        await waitForScreen("마지막 대화") { root(router) != nil }
        router.showChat(.overall)
        stores.orchestrator.send(.selectProjectTarget(id: nil, name: nil))
        await waitForScreen("전체 대화") {
            screen.settle()
            return screen.identifiers().contains("home-composer-field")
        }
        XCTAssertEqual(router.chat, .overall)
        XCTAssertEqual(HomeStartCopy.projectTitle(stores.orchestrator.state), "전체 프로젝트")
        XCTAssertEqual(HomeStartCopy.subtitle(stores.orchestrator.state), "총괄에게 요청")
    }

    func testThePickedAccountIsUsedOnlyWhenItFitsTheProject() {
        let picked: [AccountFailoverProvider: String] = [.codex: "cx2"]
        XCTAssertEqual(NewChatAccount.resolve(defaultProvider: "codex", selected: picked), NewChatAccount(provider: "codex", accountId: "cx2"))
        XCTAssertEqual(NewChatAccount.resolve(defaultProvider: nil, selected: picked), NewChatAccount(provider: "codex", accountId: "cx2"))
        XCTAssertNil(NewChatAccount.resolve(defaultProvider: "claude", selected: picked))
        XCTAssertNil(NewChatAccount.resolve(defaultProvider: nil, selected: [.codex: "cx2", .claude: "cl2"]))
    }

    func testAComputerWithoutProjectsPointsToTheProjectsTab() async throws {
        let (_, stores, router, screen) = try await openApp(#"{"projects":[],"sessions":[]}"#)
        defer { screen.close() }
        await waitForScreen("프로젝트 없음") {
            screen.settle()
            return !stores.projects.state.isLoading && screen.identifiers().contains("chat-without-projects")
        }
        XCTAssertEqual(router.chat, .unopened)
        XCTAssertFalse(screen.identifiers().contains("home-composer-field"))
    }
}
#endif
