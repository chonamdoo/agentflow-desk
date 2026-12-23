#if os(macOS)
@testable import AgentFlowData
@testable import AgentFlowDomain
@testable import AgentFlowFeatures
import Factory
import SwiftUI
import XCTest

private struct SilentRealtimeClient: RoomRealtimeClient {
    func streamRoomEvents(roomId: String) -> AsyncStream<DeskRoomEvent> { AsyncStream { $0.finish() } }
    func streamAccountFailoverEvents() -> AsyncStream<DeskFailoverRealtimeEvent> { AsyncStream { $0.finish() } }
}

@MainActor
final class PermissionLevelWordsTests: XCTestCase {
    override func setUp() async throws {
        PushTokenCenter.shared.update(deviceToken: Data([0xab, 0xcd]))
        resetDependencies()
    }

    override func tearDown() async throws { resetDependencies() }

    private func resetDependencies() {
        Container.shared.manager.reset()
        Scope.singleton.reset()
    }

    func testEachSavedLevelHasOneName() {
        let names = ["read_only", "supervised", "auto", "full", nil, "", "later_level"].map(UserFacingCopy.permissionLevelLabelKo)
        XCTAssertEqual(names, ["읽기 전용", "승인 후 실행", "자동", "전체 허용", "기본값", "기본값", "later_level"])
    }

    func testTheProjectDefaultsNameTheLevelTheServerSaved() async throws {
        let desk = try await ScreenActionDesk()
        desk.server.reply("GET /api/snapshot", """
        {"projects":[
         {"id":"p1","name":"가","path":"/a","defaultProvider":"claude","autonomy":"supervised"},
         {"id":"p2","name":"나","path":"/b","defaultProvider":"codex","autonomy":"full"},
         {"id":"p3","name":"다","path":"/c","defaultProvider":"agy","autonomy":"read_only"},
         {"id":"p4","name":"라","path":"/d","defaultProvider":"local-llm","autonomy":"auto"}],"sessions":[]}
        """)
        desk.server.reply("GET /api/health", #"{"ok":true}"#)
        Container.shared.apiClient.register { desk.api }
        Container.shared.remoteProfileStore.register { desk.profiles }
        Container.shared.biometricSigner.register { ScreenActionSigner() }
        Container.shared.roomRealtimeClient.register { SilentRealtimeClient() }
        let stores = AppStores(receivesSystemNotifications: false)
        let app = HostedScreen(RootView(router: AppRouter(), stores: stores), height: 844)
        defer { app.close() }
        await waitForScreen("프로젝트") { stores.projects.state.projects.count == 4 }

        for (id, provider, name, saved) in [
            ("p1", "claude", "승인 후 실행", "supervised"), ("p2", "codex", "전체 허용", "full"),
            ("p3", "agy", "읽기 전용", "read_only"), ("p4", "local-llm", "자동", "auto")
        ] {
            let project = try XCTUnwrap(stores.projects.state.projects.first { $0.id == id })
            let screen = HostedScreen(
                ProjectWorkspace(
                    project: project,
                    store: stores.projects,
                    connection: stores.connection,
                    open: nil,
                    onNewSession: nil,
                    page: .constant(.environment)
                ),
                width: 320
            )
            XCTAssertTrue(screen.shows(provider), id)
            XCTAssertTrue(screen.shows(name), id)
            XCTAssertFalse(screen.shows(saved), id)
            screen.close()
        }
    }
}
#endif
