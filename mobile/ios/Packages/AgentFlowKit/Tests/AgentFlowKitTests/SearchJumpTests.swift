#if os(macOS)
@testable import AgentFlowAGUI
@testable import AgentFlowData
@testable import AgentFlowDesignSystem
@testable import AgentFlowDomain
@testable import AgentFlowFeatures
import AppKit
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

    private func brokenCard(_ id: String, _ position: Int) -> String {
        let block = #"{"kind":"choice_list","title":"고르기","note":1e400,"options":[{"id":"a","title":"A"}]}"#
        let blocks = #"[{"blockId":"\#(id):0","fenceIndex":0,"block":\#(block)}]"#
        return #"{"turnId":"t\#(position)","position":\#(position),"item":{"id":"\#(id)","kind":"assistant_message","text":"카드","genuiBlocks":\#(blocks)}}"#
    }

    private func snapshot(
        _ items: [String], focused: [String] = [], hasMore: Bool, earlierTurns: Int = 0, afRun: String = ""
    ) -> String {
        let block = focused.isEmpty ? "null" : #"{"items":[\#(focused.joined(separator: ","))]}"#
        return """
        {"session":{"id":"s","projectId":"p","title":"회의","status":"idle","role":"pm","provider":"unheard-of","afRun":"\(afRun)"},
         "items":[\(items.joined(separator: ","))],"focused":\(block),"hasMoreTurns":\(hasMore),"earlierTurns":\(earlierTurns)}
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

    private func isOnScreen(_ id: String, _ screen: HostedScreen) -> Bool {
        screen.settle()
        guard let frame = screen.frame(id) else { return false }
        return frame.height > 0 && NSRect(x: 0, y: 0, width: 360, height: 600).intersects(frame)
    }

    func testADeletedMessageStillOpensTheConversationAndSaysWhy() async throws {
        let opened = try await open(hit: "gone", reply: snapshot(latest(), hasMore: false))
        defer { opened.screen.close() }
        await waitForScreen("이유") { self.isOnScreen(self.notice, opened.screen) }
        XCTAssertNil(opened.screen.element(anchor))
        XCTAssertEqual(opened.stores.last?.state.messages.count, 20)
    }

    func testTheReasonStaysOnScreenAfterScrollingToTheTurn() async throws {
        let tool = item("tool-1", 121, kind: "tool_call", turn: 112)
        let opened = try await open(hit: "tool-1", reply: snapshot(latest(extra: [tool]), hasMore: false))
        defer { opened.screen.close() }
        await waitUntilVisible(opened)
        XCTAssertTrue(isOnScreen(notice, opened.screen))
    }

    func testAConversationWithABrokenCardStillOpensFromSearch() async throws {
        let reply = snapshot(
            latest(extra: [brokenCard("card-new", 121)]), focused: [brokenCard("card-old", 3)], hasMore: true,
            earlierTurns: 9
        )
        let opened = try await open(hit: "card-old", reply: reply)
        defer { opened.screen.close() }
        await waitUntilVisible(opened)
        let messages = try XCTUnwrap(opened.stores.last?.state.messages)
        XCTAssertEqual(messages.count, 22)
        for message in messages where message.id.hasPrefix("card-") {
            let blocks = GenUiActivityMapper.blocks(fromCoreGenuiBlocksJson: message.genuiBlocksJson, agentName: "봇")
            XCTAssertEqual(blocks.count, 1, message.id)
        }
    }

    func testTheGapLineShowsOnlyWhenSomethingIsLeftOut() async throws {
        let desk = try await ScreenActionDesk(scope: .readonly)
        let workspace = desk.repository.workspace(for: desk.profile)

        desk.server.reply(window, snapshot(latest(), focused: [item("m-100", 100)], hasMore: true, earlierTurns: 5))
        var result = try await workspace.sessionWindow(sessionId: "s", itemId: "m-100")
        XCTAssertNil(result.resumesAtMessageId)
        XCTAssertTrue(result.hasEarlierTurns)

        desk.server.reply(window, snapshot(latest(), focused: [item("m-3", 3)], hasMore: true, earlierTurns: 1))
        result = try await workspace.sessionWindow(sessionId: "s", itemId: "m-3")
        XCTAssertNil(result.resumesAtMessageId)
        XCTAssertFalse(result.hasEarlierTurns)

        let tool = item("tool-1", 3, kind: "tool_call")
        desk.server.reply(window, snapshot(latest(), focused: [tool], hasMore: true, earlierTurns: 5))
        result = try await workspace.sessionWindow(sessionId: "s", itemId: "tool-1")
        XCTAssertNil(result.resumesAtMessageId)
        XCTAssertEqual(result.anchor, .missing)
    }

    func testAHitInASubagentTurnLeadsToTheTurnThatOwnsIt() async throws {
        let desk = try await ScreenActionDesk(scope: .readonly)
        let workspace = desk.repository.workspace(for: desk.profile)
        let child = item("child-tool", 8, kind: "tool_call", turn: 999)
        desk.server.reply(window, snapshot(latest(), focused: [item("m-7", 7), child], hasMore: true, earlierTurns: 7))
        var result = try await workspace.sessionWindow(sessionId: "s", itemId: "child-tool")
        XCTAssertEqual(result.anchor, .sameTurn("m-7"))

        let earlyChild = item("child-early", 6, kind: "tool_call", turn: 999)
        desk.server.reply(window, snapshot(latest(), focused: [earlyChild, item("m-7", 7)], hasMore: true, earlierTurns: 7))
        result = try await workspace.sessionWindow(sessionId: "s", itemId: "child-early")
        XCTAssertEqual(result.anchor, .sameTurn("m-7"))

        let tool = item("tool-7", 7, kind: "tool_call", turn: 7)
        let errorAfter = item("err-8", 8, kind: "error", turn: 7)
        desk.server.reply(window, snapshot(latest(), focused: [tool, errorAfter], hasMore: true, earlierTurns: 7))
        result = try await workspace.sessionWindow(sessionId: "s", itemId: "tool-7")
        XCTAssertEqual(result.anchor, .sameTurn("err-8"))
    }

    func testACancelledOpeningStopsInsteadOfReturningHalfAnAnswer() async throws {
        let desk = try await ScreenActionDesk(scope: .readonly)
        let cardState = "desk.tail.ts.net GET /api/snapshot"
        desk.server.reply(window, snapshot(latest(), hasMore: false, afRun: "run-1"))
        desk.server.reply("GET /api/snapshot", #"{"af":{}}"#)
        desk.server.hold(cardState)
        let workspace = desk.repository.workspace(for: desk.profile)
        let opening = Task { try await workspace.sessionWindow(sessionId: "s", itemId: "m-112") }
        await waitForScreen("카드 상태 요청") { desk.server.waiting(cardState) == 1 }
        opening.cancel()
        desk.server.release(cardState)
        do {
            _ = try await opening.value
            XCTFail("취소한 읽기가 결과를 돌려줬습니다")
        } catch {}
    }

    func testAReplyIsSeenEvenWhenTheLatestPageDoesNotGrow() async throws {
        let desk = try await ScreenActionDesk()
        desk.server.reply(window, snapshot(latest(), hasMore: true))
        desk.server.reply("POST /api/sessions/s/messages", #"{"status":"sent"}"#)
        let workspace = desk.repository.workspace(for: desk.profile)
        let store = AppStores.makeProjectSessionStore(projectRepo: desk.repository, fetchDetail: {
            try await workspace.sessionWindow(sessionId: $0, itemId: "m-112").detail
        })
        store.send(.open(sessionId: "s", projectName: "소식지", cachedSession: nil))
        await waitForScreen("대화") { store.state.messages.count == 20 }
        let answered = (103...120).map { item("m-\($0)", $0) }
            + [item("m-121", 121), item("m-122", 122, kind: "assistant_message")]
        desk.server.reply(window, snapshot(answered, hasMore: true))
        store.send(.updateComposer("이어서"))
        store.send(.sendMessage)
        await waitForScreen("답") { store.state.messages.last?.id == "m-122" }
        XCTAssertFalse(store.state.isAwaitingReply)
    }

    func testWritingMovesBothWaysBetweenTheUsualScreenAndTheScreenFromSearch() async throws {
        let desk = try await ScreenActionDesk()
        desk.server.reply(window, snapshot(latest(), hasMore: false))
        desk.server.reply(whole, snapshot(latest(), hasMore: false))
        let send = "POST /api/sessions/s/messages"
        let heldSend = "desk.tail.ts.net \(send)"
        let repository = desk.repository
        let workspace = repository.workspace(for: desk.profile)
        let usual = AppStores.makeProjectSessionStore(projectRepo: repository)
        let fromSearch = AppStores.searchHitStores(sharingDraftsWith: usual) {
            AppStores.makeProjectSessionStore(projectRepo: repository, fetchDetail: $0)
        }
        let opened = { fromSearch { try await workspace.sessionWindow(sessionId: $0, itemId: "m-112").detail } }
        let file = ChatAttachmentDraft(name: "a.txt", mimeType: "text/plain", dataBase64: "YQ==", sizeBytes: 1)

        usual.send(.open(sessionId: "s", projectName: "소식지", cachedSession: nil))
        usual.send(.updateComposer("내일까지"))
        usual.send(.updateAttachments([file]))
        let search = opened()
        search.send(.open(sessionId: "s", projectName: "소식지", cachedSession: nil))
        XCTAssertEqual(search.state.composerText, "내일까지")
        XCTAssertEqual(search.state.attachments, [file])

        usual.send(.open(sessionId: "other", projectName: "소식지", cachedSession: nil))
        search.send(.updateComposer("모레까지"))
        XCTAssertEqual(usual.state.composerText, "")
        usual.send(.open(sessionId: "s", projectName: "소식지", cachedSession: nil))
        XCTAssertEqual(usual.state.composerText, "모레까지")
        XCTAssertEqual(usual.state.attachments, [file])

        await waitForScreen("대화 읽기") { !search.state.isFetching && !search.state.messages.isEmpty }
        desk.server.reply(send, status: 500, #"{"error":{"code":"internal","message":"실패"}}"#)
        search.send(.sendMessage)
        await waitForScreen("보내기 실패") { !search.state.isSending }
        XCTAssertNotNil(search.state.errorMessage)
        XCTAssertEqual(usual.state.composerText, "모레까지")
        XCTAssertEqual(usual.state.attachments, [file])

        desk.server.reply(send, #"{"status":"sent"}"#)
        desk.server.hold(heldSend)
        search.send(.sendMessage)
        await waitForScreen("보내는 중") { desk.server.waiting(heldSend) == 1 }
        usual.send(.updateComposer("다음 말"))
        desk.server.release(heldSend)
        await waitForScreen("보냄") { !search.state.isSending }
        XCTAssertEqual(usual.state.composerText, "다음 말")
        XCTAssertEqual(usual.state.attachments, [])
        XCTAssertEqual(search.state.composerText, "다음 말")

        search.send(.sendMessage)
        await waitForScreen("보냄") { usual.state.composerText.isEmpty }
        XCTAssertNil(usual.state.draftsBySessionId["s"])

        usual.send(.updateComposer("남길 말"))
        usual.send(.resetForConnectionChange)
        XCTAssertEqual(search.state.composerText, "")
        XCTAssertTrue(search.state.draftsBySessionId.isEmpty)
    }

    func testTheSameWordsCannotGoTwiceWhileTheOtherScreenIsSending() async throws {
        let desk = try await ScreenActionDesk()
        desk.server.reply(window, snapshot(latest(), hasMore: false))
        desk.server.reply(whole, snapshot(latest(), hasMore: false))
        let send = "POST /api/sessions/s/messages"
        let heldSend = "desk.tail.ts.net \(send)"
        desk.server.reply(send, status: 500, #"{"error":{"code":"internal","message":"실패"}}"#)
        let repository = desk.repository
        let workspace = repository.workspace(for: desk.profile)
        let usual = AppStores.makeProjectSessionStore(projectRepo: repository)
        let fromSearch = AppStores.searchHitStores(sharingDraftsWith: usual) {
            AppStores.makeProjectSessionStore(projectRepo: repository, fetchDetail: $0)
        }
        let search = fromSearch { try await workspace.sessionWindow(sessionId: $0, itemId: "m-112").detail }
        usual.send(.open(sessionId: "s", projectName: "소식지", cachedSession: nil))
        search.send(.open(sessionId: "s", projectName: "소식지", cachedSession: nil))

        for (writer, other) in [(usual, search), (search, usual)] {
            let sent = desk.server.requests(send).count
            desk.server.hold(heldSend)
            writer.send(.updateComposer("한 번만"))
            writer.send(.sendMessage)
            await waitForScreen("보내는 중") { desk.server.waiting(heldSend) == 1 }
            XCTAssertEqual(other.state.composerText, "한 번만")
            for again in [ProjectSessionIntent.sendMessage, .sendMessageWithVerifiedQuotes([]), .submitChoice("A")] {
                other.send(again)
                XCTAssertFalse(other.state.isSending)
            }
            writer.send(.open(sessionId: "other", projectName: "소식지", cachedSession: nil))
            other.send(.sendMessage)
            XCTAssertFalse(other.state.isSending)

            desk.server.release(heldSend)
            await waitForScreen("보내기 끝") { writer.state.pendingSubmissionsBySessionId.isEmpty }
            XCTAssertEqual(desk.server.requests(send).count, sent + 1)
            writer.send(.open(sessionId: "s", projectName: "소식지", cachedSession: nil))
            other.send(.sendMessage)
            XCTAssertTrue(other.state.isSending)
            await waitForScreen("다시 보내기 끝") { !other.state.isSending }
        }
    }

    func testARefusedConversationOpensAndKeepsTheReason() async throws {
        let opened = try await open(
            hit: "m-3", reply: #"{"error":{"code":"forbidden","message":"권한이 없습니다."}}"#, status: 403
        )
        defer { opened.screen.close() }
        await waitForScreen("거절 이유") {
            opened.screen.settle()
            return opened.stores.last?.state.accessState.isUnavailable == true
        }
        XCTAssertEqual(opened.stores.last?.state.accessState, .unavailable(statusCode: 403, code: "forbidden"))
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

    func testWindowPreservesUserQuestionsAndQueuedMessages() async throws {
        let desk = try await ScreenActionDesk(scope: .readonly)
        let question = #"{"turnId":"t120","position":121,"item":{"id":"q-1","kind":"user_question","requestId":"req-1","status":"in_progress","questions":[{"id":"where","header":"위치","question":"어디에 둘까요?","options":[{"id":"a","label":"위"}],"multiSelect":false,"allowFreeText":true}]}}"#
        let body = """
        {"session":{"id":"s","projectId":"p","title":"회의","status":"idle","role":"pm","provider":"unheard-of","afRun":"run-1"},
         "items":[\(latest(extra: [question]).joined(separator: ","))],
         "queuedMessages":[{"id":"qm-1","sessionId":"s","input":{"text":"대기 메시지"},"editable":true}],
         "focused":null,"hasMoreTurns":false,"earlierTurns":0}
        """
        desk.server.reply(window, body)
        desk.server.reply("GET /api/snapshot", #"{"af":{"runs":[]}}"#)
        let result = try await desk.repository.workspace(for: desk.profile).sessionWindow(sessionId: "s", itemId: "m-112")
        XCTAssertEqual(result.detail.userQuestions.map(\.id), ["q-1"])
        XCTAssertEqual(result.detail.queuedMessages.map(\.id), ["qm-1"])
        XCTAssertTrue(result.detail.hasResolvedCardState)
    }

    func testFocusedTurnsPreserveQueuedAndCancelledStatesOutsideLatestWindow() async throws {
        let desk = try await ScreenActionDesk(scope: .readonly)
        let body = """
        {"session":{"id":"s","projectId":"p","title":"회의","status":"running","role":"pm","provider":"unheard-of"},
         "turns":[
           {"id":"t120","status":"queued","kind":"messages"},
           {"id":"t119","status":"completed","kind":"messages"}
         ],
         "items":[\(latest().joined(separator: ","))],
         "focused":{
           "turns":[
             {"id":"t3","status":"cancelled","kind":"messages"},
             {"id":"t4","status":"queued","kind":"messages"},
             {"id":"t119","status":"queued","kind":"messages"}
           ],
           "items":[\(item("m-3", 3)),\(item("m-4", 4))]
         },
         "hasMoreTurns":true,"earlierTurns":12}
        """
        desk.server.reply(window, body)
        let result = try await desk.repository.workspace(for: desk.profile).sessionWindow(sessionId: "s", itemId: "m-3")
        let focusedCancelled = try XCTUnwrap(result.detail.messages.first(where: { $0.id == "m-3" }))
        let focusedQueued = try XCTUnwrap(result.detail.messages.first(where: { $0.id == "m-4" }))
        let latestQueued = try XCTUnwrap(result.detail.messages.first(where: { $0.id == "m-120" }))
        let latestOverridden = try XCTUnwrap(result.detail.messages.first(where: { $0.id == "m-119" }))
        XCTAssertEqual(focusedCancelled.turnState, .cancelled)
        XCTAssertEqual(focusedQueued.turnState, .queued)
        XCTAssertEqual(latestQueued.turnState, .queued)
        XCTAssertEqual(latestOverridden.turnState, .sent)
        XCTAssertEqual(result.anchor, .message("m-3"))
    }

    func testQuoteSearchSheetIgnoresInheritedSearchHitHostAndCallsOpen() async throws {
        let desk = try await ScreenActionDesk()
        desk.server.reply(search, #"{"hits":[{"sessionId":"s","itemId":"m-3","snippet":"찾은 글"}],"nextCursor":null}"#)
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
        let repository = desk.repository
        var hostCalled = false
        let failingHost = SearchHitHost(
            makeStore: { fetch in
                hostCalled = true
                XCTFail("인용 검색 창에서 SearchHitHost.makeStore를 호출하면 안 됩니다")
                return AppStores.makeProjectSessionStore(projectRepo: repository, fetchDetail: fetch)
            },
            conversation: { target, store in
                hostCalled = true
                XCTFail("인용 검색 창에서 SearchHitHost.conversation을 호출하면 안 됩니다")
                return ProjectSessionView(
                    sessionId: target.sessionId, projectName: target.projectName,
                    initialTitle: target.title, store: store
                )
            }
        )
        var openedFromCallback = false
        let view = TranscriptSearch(
            store: projects,
            connection: connection,
            initialProjectId: "p",
            initialOwnerOnly: false,
            onQuoteOnce: { _ in },
            initialQuery: "찾은",
            workspaceOverride: repository.workspace(for: desk.profile),
            open: { openedSession, openedProject in
                XCTAssertEqual(openedSession.id, "s")
                XCTAssertEqual(openedProject.id, "p")
                openedFromCallback = true
            }
        )
        .environment(\.searchHitHost, nil)
        .environment(\.searchHitHost, failingHost)
        let screen = HostedScreen(view, width: 360, height: 600)
        defer { screen.close() }
        let row = "transcript-search-hit-m-3"
        await waitForScreen("인용 검색 결과") {
            screen.settle()
            return screen.element(row) != nil
        }
        XCTAssertTrue(screen.press(row))
        await waitForScreen("콜백 열기") {
            screen.settle()
            return openedFromCallback
        }
        XCTAssertFalse(hostCalled)
    }

    func testSearchJumpComponentsRenderAt320InLightAndDark() async throws {
        let desk = try await ScreenActionDesk(scope: .readonly)
        let tool = item("tool-1", 121, kind: "tool_call", turn: 112)
        desk.server.reply(window, snapshot(latest(extra: [tool]), hasMore: false))
        let focus = TranscriptFocus(itemId: "tool-1")
        _ = try await focus.detailFetch(desk.repository.workspace(for: desk.profile))("s")
        XCTAssertEqual(focus.anchor, .sameTurn("m-112"))

        let outDir = ProcessInfo.processInfo.environment["AF_CAPTURE_SEARCH_JUMP_DIR"]
        if let outDir {
            try FileManager.default.createDirectory(atPath: outDir, withIntermediateDirectories: true)
        }
        for scheme in [ColorScheme.light, ColorScheme.dark] {
            let palette = AgentFlowPalette.resolved(for: scheme)
            let view = VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
                SearchHitNotice(focus: focus)
                SearchHitWindowLine()
                    .padding(.horizontal, AgentFlowSpace.u4)
                SearchHitGapLine()
                    .padding(.horizontal, AgentFlowSpace.u4)
            }
            .padding(.vertical, AgentFlowSpace.u4)
            .frame(width: 320, alignment: .leading)
            .background(palette.bg)
            .environment(\.colorScheme, scheme)

            let renderer = ImageRenderer(content: view)
            renderer.scale = 2.0
            renderer.proposedSize = ProposedViewSize(width: 320, height: nil)
            let image = try XCTUnwrap(renderer.cgImage)
            XCTAssertEqual(image.width, 640)
            XCTAssertGreaterThan(image.height, 80)
            if let outDir {
                let themeName = scheme == .dark ? "dark" : "light"
                let url = URL(fileURLWithPath: outDir).appendingPathComponent("search-jump-\(themeName)-320.png")
                let rep = NSBitmapImageRep(cgImage: image)
                let png = try XCTUnwrap(rep.representation(using: .png, properties: [:]))
                try png.write(to: url)
            }
        }
    }
}
#endif
