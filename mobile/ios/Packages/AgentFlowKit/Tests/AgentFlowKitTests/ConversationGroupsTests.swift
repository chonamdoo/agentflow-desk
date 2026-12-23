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
final class ConversationGroupsTests: XCTestCase {
    private func session(_ id: String, _ status: String, at seconds: TimeInterval = 0) -> ProjectSessionSummary {
        ProjectSessionSummary(id: id, projectId: "p", title: "대화 \(id)", status: status, updatedAt: Date(timeIntervalSince1970: seconds))
    }

    private func project(_ sessions: [ProjectSessionSummary]) -> ProjectSummary {
        ProjectSummary(id: "p", name: "독서 모임", path: "/p", activeSessions: 0, needsYouCount: 0, cardState: .idle, sessions: sessions)
    }

    private func request(_ title: String, session: String?, at seconds: TimeInterval, needsYou: Bool = true) -> NotificationItem {
        NotificationItem(
            id: title, title: title, kind: .needsYou, isError: false, createdAt: Date(timeIntervalSince1970: seconds),
            needsYou: needsYou, sessionId: session
        )
    }

    func testOnlyConversationsThatNeedAnAnswerOrAreRunningAreGrouped() {
        let groups = ConversationGroup.groups(
            [project([
                session("idle", "idle"), session("run-old", "running", at: 1), session("run-new", "queued", at: 9),
                session("asked", "running", at: 2), session("waiting", "waiting", at: 3), session("told", "completed", at: 4)
            ])],
            notifications: [
                request("먼저 온 질문", session: "asked", at: 1), request("나중 질문", session: "asked", at: 5),
                request("알림만", session: "told", at: 6, needsYou: false), request("대화 없는 질문", session: nil, at: 7)
            ],
            approvals: []
        )
        XCTAssertEqual(groups.map(\.kind), [.needsYou, .running])
        XCTAssertEqual(groups[0].rows.map { [$0.id, $0.note] }, [["waiting", "확인 필요"], ["asked", "나중 질문"]])
        XCTAssertEqual(groups[1].rows.map { [$0.id, $0.note] }, [["run-new", "실행 중"], ["run-old", "실행 중"]])
        XCTAssertEqual(ConversationGroup.groups([project([session("idle", "idle")])], notifications: [], approvals: []), [])
    }

    func testOnlyOpenRequestsForThePersonNeedAnAnswer() throws {
        let cases: [(kind: String, status: String, priority: String?, notify: String?, expected: Bool)] = [
            ("question", "open", "normal", "needs_you", true), ("question", "resolved", "normal", "needs_you", false),
            ("approval", "open", nil, nil, true), ("spec_approval", "open", "normal", "needs_you", true),
            ("setup_change", "open", "normal", "needs_you", true), ("conflict", "open", "normal", "needs_you", true),
            ("triage", "open", "normal", "automation", true), ("pr_review", "open", "normal", "needs_you", false),
            ("pr_review", "open", nil, nil, false), ("pr_review", "open", "high", "needs_you", true),
            ("run_failed", "open", "normal", "failure", false), ("run_failed", "open", "high", "failure", true),
            ("message", "open", "high", nil, true), ("message", "open", "high", "factory", false),
            ("message", "open", "low", "needs_you", false), ("run_failed", "dismissed", "high", "failure", false)
        ]
        for item in cases {
            var fields = ["id": "n", "title": "요청", "sessionId": "s", "kind": item.kind, "status": item.status]
            fields["priority"] = item.priority
            fields["notify"] = item.notify
            let dto = try JSONDecoder().decode(InboxItemDTO.self, from: JSONEncoder().encode(fields))
            XCTAssertEqual(SurfaceMapper.notification(dto).needsYou, item.expected, "\(item)")
        }
    }

    private func toolApproval(_ sessionId: String, provider: String) -> String {
        #"{"approvalId":"ap-\#(sessionId)","sessionId":"\#(sessionId)","turnId":"t","provider":"\#(provider)","requestId":"r","toolName":"Bash","toolInput":{"command":"pwd"},"projectId":"p","executionCwd":"/work/p","riskLevel":"medium","mobileApprovable":true,"actionHash":"\#(String(repeating: "a", count: 64))","status":"pending","decision":null,"createdAt":"2026-01-01T00:00:00Z","expiresAt":"2099-01-01T00:00:00Z"}"#
    }

    func testAToolApprovalPutsARunningConversationInNeedsYouForEveryProvider() throws {
        let providers = ["claude", "codex", "agy", "처음 보는 프로바이더", "local-llm"]
        let host = try ScreenActionDesk.host("desk")
        let rows = providers.enumerated().map { toolApproval("s\($0.offset)", provider: $0.element) }
        let list = try JSONDecoder().decode(PendingToolApprovals.self, from: Data("{\"approvals\":[\(rows.joined(separator: ","))]}".utf8))
        let approvals = try list.approvals.map { try $0.pending(for: host, inputIntact: true) }
        let sessions = providers.enumerated().flatMap { index, provider in
            [
                ProjectSessionSummary(id: "s\(index)", projectId: "p", title: "승인", status: "running", provider: provider),
                ProjectSessionSummary(id: "free\(index)", projectId: "p", title: "실행", status: "running", provider: provider)
            ]
        }
        let groups = ConversationGroup.groups([project(sessions)], notifications: [], approvals: approvals)
        XCTAssertEqual(groups.map(\.kind), [.needsYou, .running])
        XCTAssertEqual(Set(groups[0].rows.map(\.id)), Set(providers.indices.map { "s\($0)" }))
        XCTAssertEqual(Set(groups[0].rows.map(\.note)), Set(approvals.map(\.title)))
        XCTAssertEqual(Set(groups[1].rows.map(\.id)), Set(providers.indices.map { "free\($0)" }))
    }

    func testThePendingToolApprovalTheAppHoldsMovesTheRowUpOnTheProjectsScreen() async throws {
        let desk = try await ScreenActionDesk()
        desk.server.reply("GET /api/snapshot", #"""
        {"projects":[{"id":"p","name":"독서 모임","path":"/p"}],"sessions":[
        {"id":"asked","projectId":"p","title":"승인 대기","status":"running","provider":"acme-new","updatedAt":"2026-12-01T00:00:00.000Z"},
        {"id":"plain","projectId":"p","title":"실행","status":"running","provider":"local-llm","updatedAt":"2026-12-02T00:00:00.000Z"}]}
        """#)
        desk.server.reply("GET /api/health", #"{"ok":true}"#)
        desk.server.reply("GET /api/mobile/devices", #"{"devices":[]}"#)
        desk.server.reply("GET /api/inbox", "[]")
        desk.server.reply("GET /api/bots/approvals", #"{"approvals":[]}"#)
        desk.server.reply("GET /api/tool-approvals", "{\"approvals\":[\(toolApproval("asked", provider: "acme-new"))]}")
        for id in ["asked", "plain"] {
            desk.server.reply(
                "GET /api/sessions/\(id)",
                #"{"session":{"id":"\#(id)","projectId":"p","title":"대화","status":"running","role":"agent"},"items":[]}"#
            )
        }
        register(desk)
        defer { resetDependencies() }
        let stores = AppStores(receivesSystemNotifications: false)
        let router = AppRouter()
        let screen = HostedScreen(RootView(router: router, stores: stores), height: 844)
        defer { screen.close() }
        await waitForScreen("대화와 승인 대기") {
            !stores.projects.state.projects.isEmpty && !stores.inbox.state.approvals.isEmpty
        }
        router.selectedTab = .projects
        await waitForScreen("프로젝트 탭의 묶음") {
            screen.settle()
            return screen.element("conversation-row-asked") != nil && screen.element("conversation-row-plain") != nil
        }
        let asked = try XCTUnwrap(screen.frame("conversation-row-asked"))
        let plain = try XCTUnwrap(screen.frame("conversation-row-plain"))
        XCTAssertGreaterThan(asked.minY, plain.minY)
    }

    func testReloadingTheRequestsReadsNotificationsAndApprovalsAgain() async throws {
        let desk = try await ScreenActionDesk()
        desk.server.reply("GET /api/inbox", "[]")
        desk.server.reply("GET /api/bots/approvals", #"{"approvals":[]}"#)
        desk.server.reply("GET /api/tool-approvals", #"{"approvals":[]}"#)
        register(desk)
        defer { resetDependencies() }
        let stores = AppStores(receivesSystemNotifications: false)
        stores.connection.send(.loaded(profiles: [desk.profile], activeId: desk.profile.id, vpn: stores.connection.state.vpnStatus))
        stores.reloadConversationRequests()
        await waitForScreen("처음 읽기") {
            !stores.inbox.state.isLoading && !stores.notifications.state.isLoading && !desk.server.requests("GET /api/tool-approvals").isEmpty
        }
        desk.server.reply("GET /api/inbox", #"[{"id":"n","kind":"question","status":"open","title":"새 질문","sessionId":"s"}]"#)
        desk.server.reply("GET /api/tool-approvals", "{\"approvals\":[\(toolApproval("s", provider: "local-llm"))]}")
        stores.reloadConversationRequests()
        await waitForScreen("다시 읽기") {
            stores.notifications.state.items.map(\.id) == ["n"] && !stores.inbox.state.approvals.isEmpty
        }
        XCTAssertEqual(stores.notifications.state.items.map(\.id), ["n"])
        XCTAssertEqual(stores.inbox.state.approvals.map(\.runId), ["s"])
    }

    private func register(_ desk: ScreenActionDesk) {
        resetDependencies()
        Container.shared.apiClient.register { desk.api }
        Container.shared.remoteProfileStore.register { desk.profiles }
        Container.shared.biometricSigner.register { ScreenActionSigner() }
        Container.shared.roomRealtimeClient.register { SilentRealtimeClient() }
    }

    private func resetDependencies() {
        Container.shared.manager.reset()
        Scope.singleton.reset()
    }

    func testARowOpensItsConversationAndTheRestUnfold() async throws {
        let groups = ConversationGroup.groups(
            [project((0..<7).map { session("s\($0)", "running", at: TimeInterval($0)) })], notifications: [], approvals: []
        )
        var opened: [String] = []
        let screen = HostedScreen(ScrollView { ConversationGroupsView(groups: groups) { opened.append($0.id) } }, width: 320)
        defer { screen.close() }
        screen.settle()
        XCTAssertTrue(screen.press("conversation-row-s6"))
        XCTAssertEqual(opened, ["s6"])
        XCTAssertNil(screen.element("conversation-row-s0"))
        XCTAssertTrue(screen.press("conversation-group-more-running"))
        XCTAssertNotNil(screen.element("conversation-row-s0"))
        XCTAssertGreaterThanOrEqual(screen.frame("conversation-row-s6")?.height ?? 0, 44)
    }
}
#endif
