#if os(macOS)
@testable import AgentFlowData
@testable import AgentFlowDomain
@testable import AgentFlowFeatures
import SwiftUI
import XCTest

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
            ]
        )
        XCTAssertEqual(groups.map(\.kind), [.needsYou, .running])
        XCTAssertEqual(groups[0].rows.map { [$0.id, $0.note] }, [["waiting", "확인 필요"], ["asked", "나중 질문"]])
        XCTAssertEqual(groups[1].rows.map { [$0.id, $0.note] }, [["run-new", "실행 중"], ["run-old", "실행 중"]])
        XCTAssertEqual(ConversationGroup.groups([project([session("idle", "idle")])], notifications: []), [])
    }

    func testOnlyOpenRequestsForThePersonNeedAnAnswer() throws {
        for (status, notify, expected) in [("open", "needs_you", true), ("resolved", "needs_you", false), ("open", "info", false)] {
            let json = #"{"id":"n","kind":"question","status":"\#(status)","title":"질문","sessionId":"s","notify":"\#(notify)"}"#
            let dto = try JSONDecoder().decode(InboxItemDTO.self, from: Data(json.utf8))
            XCTAssertEqual(SurfaceMapper.notification(dto).needsYou, expected, "\(status) \(notify)")
        }
        let old = try JSONDecoder().decode(InboxItemDTO.self, from: Data(#"{"id":"n","kind":"question","status":"open","title":"질문"}"#.utf8))
        XCTAssertFalse(SurfaceMapper.notification(old).needsYou)
    }

    func testARowOpensItsConversationAndTheRestUnfold() async throws {
        let groups = ConversationGroup.groups(
            [project((0..<7).map { session("s\($0)", "running", at: TimeInterval($0)) })], notifications: []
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
