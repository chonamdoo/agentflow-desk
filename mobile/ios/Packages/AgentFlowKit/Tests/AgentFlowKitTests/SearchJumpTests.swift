#if os(macOS)
@testable import AgentFlowData
@testable import AgentFlowDomain
@testable import AgentFlowFeatures
import SwiftUI
import XCTest

@MainActor
private final class MadeStores {
    var last: ProjectSessionStore?
}

@MainActor
final class SearchJumpTests: XCTestCase {
    private let search = "GET /api/search/transcripts"
    private let window = "GET /api/sessions/s/snapshot"
    private let whole = "GET /api/sessions/s"
    private let anchor = "session-search-anchor"
    private let notice = "session-search-notice"

    private struct Opened {
        let desk: ScreenActionDesk
        let screen: HostedScreen
        let stores: MadeStores
    }

    private func item(_ id: String, _ position: Int, kind: String = "user_message", turn: Int? = nil) -> String {
        let text = #"기록 \#(id)\n둘째 줄\n셋째 줄"#
        return #"{"turnId":"t\#(turn ?? position)","position":\#(position),"item":{"id":"\#(id)","kind":"\#(kind)","input":{"text":"\#(text)"},"text":"\#(text)"}}"#
    }

    private func latest(extra: [String] = []) -> [String] {
        (101...120).map { item("m-\($0)", $0) } + extra
    }

    private func snapshot(_ items: [String], focused: [String] = [], hasMore: Bool) -> String {
        let block = focused.isEmpty ? "null" : #"{"items":[\#(focused.joined(separator: ","))]}"#
        return """
        {"session":{"id":"s","projectId":"p","title":"회의","status":"idle","role":"pm","provider":"unheard-of"},
         "items":[\(items.joined(separator: ","))],"focused":\(block),"hasMoreTurns":\(hasMore)}
        """
    }

    private func open(hit: String, reply: String, status: Int = 200) async throws -> Opened {
        let desk = try await ScreenActionDesk()
        desk.server.reply(search, #"{"hits":[{"sessionId":"s","itemId":"\#(hit)","snippet":"찾은 글"}],"nextCursor":null}"#)
        desk.server.reply(window, status: status, reply)
        let session = ProjectSessionSummary(id: "s", projectId: "p", title: "회의", status: "idle", provider: "unheard-of")
        let project = ProjectSummary(
            id: "p", name: "소식지", path: "/tmp/p", activeSessions: 1, needsYouCount: 0,
            cardState: .working, sessions: [session]
        )
        let projects = ProjectsStore(initialState: ProjectsState(projects: [project]), reducer: ProjectsReducer()) { _, _ in }
        let connection = ConnectionStore(
            initialState: ConnectionState(profiles: [desk.profile], activeProfileId: desk.profile.id),
            reducer: ConnectionReducer()
        ) { _, _ in }
        let stores = MadeStores()
        let repository = desk.repository
        let host = SearchHitHost(
            makeStore: { fetch in
                let store = AppStores.makeProjectSessionStore(projectRepo: repository, fetchDetail: fetch)
                stores.last = store
                return store
            },
            conversation: { target, store in
                ProjectSessionView(
                    sessionId: target.sessionId, projectName: target.projectName,
                    initialTitle: target.title, store: store
                )
            }
        )
        let screen = HostedScreen(
            TranscriptSearch(
                store: projects, connection: connection, initialQuery: "찾은",
                workspaceOverride: repository.workspace(for: desk.profile),
                open: { _, _ in XCTFail("검색 창 안에서 열어야 합니다") }
            )
            .environment(\.searchHitHost, host),
            width: 360, height: 600
        )
        let row = "transcript-search-hit-\(hit)"
        await waitForScreen("검색 결과") {
            screen.settle()
            return screen.element(row) != nil
        }
        XCTAssertTrue(screen.press(row))
        return Opened(desk: desk, screen: screen, stores: stores)
    }

    private func waitUntilVisible(_ opened: Opened) async {
        await waitForScreen("찾은 메시지") {
            opened.screen.settle()
            guard let frame = opened.screen.frame(self.anchor) else { return false }
            return frame.height > 0 && NSRect(x: 0, y: 0, width: 360, height: 600).intersects(frame)
        }
    }

    func testAnOldResultIsShownWithoutDownloadingTheWholeConversation() async throws {
        let opened = try await open(hit: "m-3", reply: snapshot(latest(), focused: [item("m-3", 3)], hasMore: true))
        defer { opened.screen.close() }
        await waitUntilVisible(opened)
        XCTAssertNotNil(opened.screen.element("session-search-gap"))
        XCTAssertNil(opened.screen.element(notice))
        XCTAssertFalse(opened.desk.server.requests(window).isEmpty)
        XCTAssertTrue(opened.desk.server.requests(whole).isEmpty)
    }

    func testAResultInsideTheLatestPageIsScrolledIntoView() async throws {
        let opened = try await open(hit: "m-112", reply: snapshot(latest(), hasMore: false))
        defer { opened.screen.close() }
        await waitUntilVisible(opened)
        XCTAssertNil(opened.screen.element("session-search-gap"))
    }

    func testADeletedMessageStillOpensTheConversationAndSaysWhy() async throws {
        let opened = try await open(hit: "gone", reply: snapshot(latest(), hasMore: false))
        defer { opened.screen.close() }
        await waitForScreen("이유") {
            opened.screen.settle()
            return opened.screen.element(self.notice) != nil
        }
        XCTAssertNil(opened.screen.element(anchor))
        XCTAssertEqual(opened.stores.last?.state.messages.count, 20)
    }

    func testARefusedConversationOpensAndKeepsTheReason() async throws {
        let opened = try await open(
            hit: "m-3", reply: #"{"error":{"code":"forbidden","message":"권한이 없습니다."}}"#, status: 403
        )
        defer { opened.screen.close() }
        await waitForScreen("거절 이유") {
            opened.screen.settle()
            return opened.stores.last?.state.errorMessage != nil
        }
        XCTAssertTrue(opened.stores.last?.state.messages.isEmpty == true)
        XCTAssertTrue(opened.desk.server.requests(whole).isEmpty)
    }

    func testAResultThePhoneDoesNotDrawLeadsToTheSameTurn() async throws {
        let desk = try await ScreenActionDesk(scope: .readonly)
        let tool = item("tool-1", 121, kind: "tool_call", turn: 112)
        desk.server.reply(window, snapshot(latest(extra: [tool]), hasMore: false))
        let result = try await desk.repository.workspace(for: desk.profile).sessionWindow(sessionId: "s", itemId: "tool-1")
        XCTAssertEqual(result.anchor, .sameTurn("m-112"))
        XCTAssertNil(result.resumesAtMessageId)
        XCTAssertFalse(result.hasEarlierTurns)
    }
}
#endif
