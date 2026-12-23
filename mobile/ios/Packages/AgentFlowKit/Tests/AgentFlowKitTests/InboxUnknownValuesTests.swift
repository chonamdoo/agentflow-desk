#if os(macOS)
@testable import AgentFlowData
@testable import AgentFlowDomain
@testable import AgentFlowFeatures
import SwiftUI
import XCTest

@MainActor
final class InboxUnknownValuesTests: XCTestCase {
    private let inbox = """
    [
      {"id":"known-approval","kind":"approval","status":"open","title":"도구 승인","notify":"needs_you","createdAt":1000},
      {"id":"new-kind","kind":"future_kind","status":"open","title":"새 종류","notify":"future_notify","sessionId":"asked","priority":"future","createdAt":2000},
      {"id":"new-failure","kind":"future_failure","status":"open","title":"새 실패","notify":"failure","createdAt":3000},
      {"id":"bare-failure","kind":"info","status":"open","title":"안내 실패","notify":"failure","createdAt":4000},
      {"id":"run-failure","kind":"run_failed","status":"open","title":"실행 실패","notify":"failure","createdAt":5000},
      {"id":"known-question","kind":"question","status":"open","title":"어느 쪽인가요","notify":"needs_you","sessionId":"asked","createdAt":6000}
    ]
    """

    private func makeDesk() async throws -> (desk: ScreenActionDesk, surface: LiveSurfaceRepository) {
        let desk = try await ScreenActionDesk()
        desk.server.reply("GET /api/inbox", inbox)
        desk.server.reply("GET /api/bots/approvals", #"{"approvals":[]}"#)
        desk.server.reply("GET /api/tool-approvals", #"{"approvals":[]}"#)
        desk.server.reply("GET /api/snapshot", """
        {"projects":[{"id":"p","name":"독서 모임","path":"/p","defaultProvider":"local_llm_first_seen"}],
         "sessions":[{"id":"asked","projectId":"p","title":"질문한 대화","status":"running","provider":"local_llm_first_seen"},
                     {"id":"working","projectId":"p","title":"일하는 대화","status":"running"}],
         "inbox":\(inbox)}
        """)
        let surface = LiveSurfaceRepository(apiClient: desk.api, profileStore: desk.profiles, approvals: desk.repository)
        return (desk, surface)
    }

    func testUnknownValuesDoNotHideOtherItemsProjectsOrConversations() async throws {
        let (desk, surface) = try await makeDesk()

        let items = try await surface.fetchNotifications()
        XCTAssertEqual(items.map(\.id), ["known-approval", "new-kind", "new-failure", "bare-failure", "run-failure", "known-question"])
        XCTAssertEqual(items.map(\.kind), [.needsYou, .info, .info, .info, .blocked, .needsYou])
        XCTAssertEqual(items.map(\.needsYou), [true, false, false, false, false, true])

        let approvals = try await desk.repository.fetchPendingApprovals()
        XCTAssertEqual(approvals.map(\.id), ["known-approval"])

        let projects = try await desk.repository.fetchProjects()
        XCTAssertEqual(projects.map(\.id), ["p"])
        XCTAssertEqual(projects.first?.sessions.map(\.id).sorted(), ["asked", "working"])

        let groups = ConversationGroup.groups(projects, notifications: items, approvals: approvals)
        let screen = HostedScreen(ScrollView { ConversationGroupsView(groups: groups) { _ in } }, width: 360)
        defer { screen.close() }
        screen.settle()
        XCTAssertNotNil(screen.element("conversation-row-asked"))
        XCTAssertNotNil(screen.element("conversation-row-working"))
        XCTAssertEqual(groups.first?.rows.map(\.note), ["어느 쪽인가요"])
    }

    func testFailureNotifyIsAnErrorWhateverTheKindIs() async throws {
        let (_, surface) = try await makeDesk()

        let items = try await surface.fetchNotifications()
        XCTAssertEqual(items.filter(\.isError).map(\.id), ["new-failure", "bare-failure", "run-failure"])
        let state = NotificationsState(items: items, filter: .error)
        XCTAssertEqual(state.errorCount, 3)
        XCTAssertEqual(state.visibleItems.map(\.id), ["new-failure", "bare-failure", "run-failure"])
    }
}
#endif
