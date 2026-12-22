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
final class ArchivedConversationTests: XCTestCase {
    private let openPm = #"{"id":"s-pm","projectId":"p","title":"봄 모집 준비","status":"idle","role":"pm","updatedAt":"2026-12-02T00:00:00.000Z"}"#
    private let archivedPm = #"{"id":"s-pm","projectId":"p","title":"봄 모집 준비","status":"archived","role":"pm","archivedAt":"2026-12-23T00:00:00Z"}"#

    override func setUp() async throws {
        PushTokenCenter.shared.update(deviceToken: Data([0xab, 0xcd]))
    }

    override func tearDown() async throws {
        UserDefaults.standard.removeObject(forKey: LastChatStore.key)
        resetDependencies()
    }

    private func resetDependencies() {
        Container.shared.manager.reset()
        Scope.singleton.reset()
    }

    private func appeared(_ id: String, on screen: HostedScreen) async {
        await waitForScreen(id) {
            screen.settle()
            return screen.element(id) != nil
        }
    }

    private func openApp(scope: MobileScope = .standard) async throws -> (desk: ScreenActionDesk, stores: AppStores, screen: HostedScreen) {
        let desk = try await ScreenActionDesk(scope: scope)
        desk.server.reply("GET /api/sessions/s-pm", #"{"session":\#(openPm),"items":[]}"#)
        desk.server.reply("GET /api/snapshot", #"{"projects":[{"id":"p","name":"독서 모임","path":"/p"}],"sessions":[\#(openPm)]}"#)
        desk.server.reply("GET /api/health", #"{"ok":true}"#)
        desk.server.reply("GET /api/mobile/devices", #"{"devices":[]}"#)
        resetDependencies()
        Container.shared.apiClient.register { desk.api }
        Container.shared.remoteProfileStore.register { desk.profiles }
        Container.shared.biometricSigner.register { ScreenActionSigner() }
        Container.shared.roomRealtimeClient.register { QuietRealtimeClient() }
        let stores = AppStores(receivesSystemNotifications: false)
        return (desk, stores, HostedScreen(RootView(router: AppRouter(), stores: stores), height: 844))
    }

    func testAnArchivedConversationLeavesTheListOnlyAfterTheServerAccepts() async throws {
        let (desk, stores, app) = try await openApp()
        defer { app.close() }
        await waitForScreen("프로젝트") { stores.projects.state.projects.first != nil && stores.connection.state.canEditWorkspace }
        let project = try XCTUnwrap(stores.projects.state.projects.first)
        let route = "POST /api/sessions/s-pm/unarchive"
        desk.server.reply("GET /api/sessions", "[\(archivedPm)]")
        var opened: [String] = []
        let archive = HostedScreen(
            ArchivedSessions(project: project, store: stores.projects, connection: stores.connection) { session, _ in opened.append(session.id) },
            width: 320
        )
        defer { archive.close() }
        await appeared("archived-restore-s-pm", on: archive)
        XCTAssertTrue(archive.press("archived-open-s-pm"))
        XCTAssertEqual(opened, ["s-pm"])

        desk.server.reply(route, status: 409, #"{"error":{"code":"worktree_identity_mismatch","message":"replaced"}}"#)
        XCTAssertTrue(archive.press("archived-restore-s-pm"))
        await waitForScreen("거절") { archive.settle(); return archive.isEnabled("archived-restore-s-pm") && desk.server.requests(route).count == 1 }
        XCTAssertNotNil(archive.element("archived-open-s-pm"))
        XCTAssertNil(archive.element("archived-restored"))

        desk.server.reply(route, #"""
        {"session":{"id":"s-pm","projectId":"p","title":"봄 모집 준비","status":"idle","role":"pm"},"worktree":{"status":"none","message":null},"seq":4}
        """#)
        desk.server.reply("GET /api/sessions", "[]")
        XCTAssertTrue(archive.press("archived-restore-s-pm"))
        await appeared("archived-restored", on: archive)
        await waitForScreen("목록에서 빠짐") { archive.settle(); return archive.element("archived-open-s-pm") == nil }
        XCTAssertEqual(desk.server.requests(route).count, 2)
    }

    func testAReplacedWorkFolderIsExplainedOnlyWhenRestoring() async throws {
        let (desk, stores, app) = try await openApp()
        defer { app.close() }
        await waitForScreen("연결") { stores.connection.state.canEditWorkspace }
        let client = try XCTUnwrap(stores.connection.state.workspace)
        let session = ProjectSessionSummary(id: "s-pm", projectId: "p", title: "봄 모집 준비", status: "archived")
        for (code, explained) in [("worktree_identity_mismatch", true), ("worktree_retiring", false)] {
            desk.server.reply("POST /api/sessions/s-pm/unarchive", status: 409, #"{"error":{"code":"\#(code)","message":"refused"}}"#)
            do {
                _ = try await client.setArchivedOutcome(false, session: session)
                XCTFail("거절을 숨겼습니다")
            } catch let error as DomainError {
                XCTAssertEqual(error.userFacingMessageKo == "작업 폴더가 다른 것으로 바뀌어서 되돌릴 수 없어요.", explained, code)
            }
        }
    }

    func testAnArchivedConversationIsReadWithoutAComposer() async throws {
        let desk = try await ScreenActionDesk()
        desk.server.reply("GET /api/sessions/s-pm", #"{"session":\#(openPm),"items":[]}"#)
        let store = AppStores.makeProjectSessionStore(projectRepo: desk.repository)
        let screen = HostedScreen(
            ProjectSessionView(
                sessionId: "s-pm", projectName: "독서 모임", initialTitle: "대화", store: store,
                realtimeClient: nil, sessionScope: .standard, hostId: "desk"
            ),
            width: 320
        )
        defer { screen.close() }
        await appeared("project-composer-field", on: screen)
        desk.server.reply("GET /api/sessions/s-pm", #"{"session":\#(archivedPm),"items":[]}"#)
        store.send(.forceRefresh)
        await appeared("project-composer-notice", on: screen)
        XCTAssertNil(screen.element("project-composer-field"))
    }

    func testAReadonlyPhoneCanOnlyReadAnArchivedConversation() async throws {
        let (desk, stores, app) = try await openApp(scope: .readonly)
        defer { app.close() }
        await waitForScreen("프로젝트") { stores.projects.state.projects.first != nil }
        let project = try XCTUnwrap(stores.projects.state.projects.first)
        desk.server.reply("GET /api/sessions", "[\(archivedPm)]")
        let archive = HostedScreen(ArchivedSessions(project: project, store: stores.projects, connection: stores.connection) { _, _ in })
        defer { archive.close() }
        await appeared("archived-open-s-pm", on: archive)
        XCTAssertNil(archive.element("archived-restore-s-pm"))
    }
}
#endif
