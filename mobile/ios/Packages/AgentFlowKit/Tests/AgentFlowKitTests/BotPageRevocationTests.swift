#if os(macOS)
@testable import AgentFlowData
@testable import AgentFlowDesignSystem
@testable import AgentFlowDomain
@testable import AgentFlowFeatures
import AppKit
import SwiftUI
import XCTest

private final class PageSocket: DeskWebSocketConnection, @unchecked Sendable {
    private static let hello = #"{"type":"hello","seq":0}"#
    private let lock = NSLock()
    private var frames: [String] = []
    private var isDropped = false
    private var isMuted = false
    private var received = 0
    private var cancelled = 0
    private var opened: [String] = []

    var connections: Int { lock.withLock { received } }
    var cancellations: Int { lock.withLock { cancelled } }
    var hosts: [String] { lock.withLock { opened } }

    func record(host: String) {
        lock.withLock { opened.append(host) }
    }

    func push(action: String, pageId: String, seq: Int, botId: String = "b") {
        let frame = #"{"type":"events","events":[{"seq":\#(seq),"type":"bot.page_updated","payload":{"pageId":"\#(pageId)","botId":"\#(botId)","action":"\#(action)"}}]}"#
        lock.withLock { frames.append(frame) }
    }

    func drop() {
        lock.withLock { isDropped = true }
    }

    func mute() {
        lock.withLock { isMuted = true }
    }

    private func take() throws -> String? {
        try lock.withLock {
            if isDropped {
                isDropped = false
                frames = []
                throw URLError(.networkConnectionLost)
            }
            guard !frames.isEmpty else { return nil }
            let next = frames.removeFirst()
            if next == Self.hello { received += 1 }
            return next
        }
    }

    func resume() {
        lock.withLock { if !isMuted { frames.append(Self.hello) } }
    }

    func receive() async throws -> URLSessionWebSocketTask.Message {
        while true {
            if let next = try take() { return .string(next) }
            try await Task.sleep(for: .milliseconds(10))
        }
    }

    func send(_ message: URLSessionWebSocketTask.Message) async throws {}
    func cancel(with closeCode: URLSessionWebSocketTask.CloseCode, reason: Data?) {
        lock.withLock { cancelled += 1 }
    }
}

@MainActor
@Observable
private final class PhaseBox {
    var phase: ScenePhase = .active
}

private struct PhaseHost<Content: View>: View {
    let box: PhaseBox
    let content: Content

    var body: some View {
        content.environment(\.scenePhase, box.phase)
    }
}

@MainActor
private final class HeldAnswer {
    private var continuation: CheckedContinuation<BotPageBundleResponse, Error>?
    var isWaiting: Bool { continuation != nil }

    func value() async throws -> BotPageBundleResponse {
        try await withCheckedThrowingContinuation { continuation = $0 }
    }

    func answer(_ bundle: BotPageBundleResponse) {
        continuation?.resume(returning: bundle)
        continuation = nil
    }

    func fail(_ error: Error) {
        continuation?.resume(throwing: error)
        continuation = nil
    }
}

@MainActor
final class BotPageRevocationTests: XCTestCase {
    private let route = "GET /api/bots/b/pages/pg/bundle"
    private let content = "bot-page-viewer-revoke-button"
    private let refusal = "bot-page-viewer-refusal"

    private struct Opened {
        let desk: ScreenActionDesk
        let socket: PageSocket
        let viewModel: BotDashboardMemoryViewModel
        let screen: HostedScreen
        let box: PhaseBox
    }

    private struct Loaded {
        let desk: ScreenActionDesk
        let viewModel: BotDashboardMemoryViewModel
        let client: LiveBotDashboardMemoryClient
    }

    private func bundle(_ text: String, expiresAt: Int64? = nil) -> String {
        """
        {"page":{"pageId":"pg","botId":"b","title":"주간 소식","sourceKind":"markdown","currentVersion":1,"expiresAt":\(expiresAt.map(String.init) ?? "null")},
         "bundle":{"pageId":"pg","title":"주간 소식","sourceKind":"markdown","markdown":"\(text)"}}
        """
    }

    private func load(_ reply: String, socket: PageSocket = PageSocket()) async throws -> Loaded {
        let desk = try await ScreenActionDesk()
        desk.server.reply(route, reply)
        desk.server.reply("GET /api/bots/b/pages", #"{"pages":[{"pageId":"pg","botId":"b","title":"주간 소식","sourceKind":"markdown","currentVersion":1}]}"#)
        desk.server.reply("GET /api/bots/b/dashboard", #"{"dashboard":null}"#)
        desk.server.reply("GET /api/bots/b/memory", #"{"items":[]}"#)
        desk.server.reply("GET /api/bots/b/memory/proposals", #"{"proposals":[]}"#)
        let client = LiveBotDashboardMemoryClient(
            api: desk.api, profileStore: desk.profiles, boundHost: desk.profile,
            realtime: LiveDeskRoomRealtimeClient(profileStore: desk.profiles, webSocketFactory: { request in
                socket.record(host: request.url?.host ?? "")
                return socket
            })
        )
        let viewModel = BotDashboardMemoryViewModel()
        await viewModel.loadAll(
            botId: "b", hostId: desk.profile.id, canMutate: true, mutationDisabledReason: nil, client: client
        )
        let isOpen = await viewModel.openPageBundle(pageId: "pg", client: client)
        XCTAssertTrue(isOpen)
        return Loaded(desk: desk, viewModel: viewModel, client: client)
    }

    private func open(_ reply: String) async throws -> Opened {
        let socket = PageSocket()
        let loaded = try await load(reply, socket: socket)
        let box = PhaseBox()
        let screen = HostedScreen(
            PhaseHost(box: box, content: BotPageBundleViewerSheet(
                botName: "소식 봇", pageSummary: BotPageSummary(pageId: "pg", botId: "b", title: "주간 소식"),
                canMutate: true, mutationDisabledReason: nil, viewModel: loaded.viewModel, client: loaded.client
            )),
            width: 360
        )
        await waitForScreen("열린 문서") {
            screen.settle()
            return screen.element(self.content) != nil && loaded.desk.server.requests(self.route).count >= 2
        }
        return Opened(desk: loaded.desk, socket: socket, viewModel: loaded.viewModel, screen: screen, box: box)
    }

    private func answer(_ text: String) throws -> BotPageBundleResponse {
        try JSONDecoder().decode(BotPageBundleResponse.self, from: Data(bundle(text).utf8))
    }

    private func startCheck(
        _ viewModel: BotDashboardMemoryViewModel,
        _ held: HeldAnswer,
        onUnauthorized: (@MainActor () -> Void)? = nil
    ) async -> Task<Void, Never> {
        let task = Task {
            await viewModel.recheckPageBundle(pageId: "pg", onUnauthorized: onUnauthorized) { _ in
                try await held.value()
            }
        }
        await waitForScreen("보류한 확인") { held.isWaiting }
        return task
    }

    private func shownText(_ viewModel: BotDashboardMemoryViewModel) -> String? {
        viewModel.selectedPageBundle?.bundle.bodyText
    }

    private func waitForRefusal(_ opened: Opened) async {
        await waitForScreen("닫힌 문서") {
            opened.screen.settle()
            return opened.screen.element(self.content) == nil && opened.screen.element(self.refusal) != nil
        }
    }

    func testRevokingTheOpenPageRemovesItsTextAtOnceAndSaysWhy() async throws {
        let opened = try await open(bundle("봄 모집 명단"))
        defer { opened.screen.close() }
        opened.socket.push(action: "revoked", pageId: "pg", seq: 1)
        await waitForRefusal(opened)
        XCTAssertNil(opened.viewModel.selectedPageBundle)
        XCTAssertEqual(opened.viewModel.pageBundleError, "철회된 문서입니다. 재접근이 거절되었습니다.")
    }

    func testOtherPagesAndOrdinaryUpdatesDoNotCloseTheOpenPage() async throws {
        let opened = try await open(bundle("첫 판"))
        defer { opened.screen.close() }
        opened.desk.server.reply(route, bundle("둘째 판"))
        opened.socket.push(action: "revoked", pageId: "other", seq: 1)
        opened.socket.push(action: "updated", pageId: "pg", seq: 2)
        await waitForScreen("새 판") {
            opened.screen.settle()
            return opened.viewModel.selectedPageBundle?.bundle.bodyText == "둘째 판"
        }
        XCTAssertNotNil(opened.screen.element(content))
        XCTAssertNil(opened.screen.element(refusal))
    }

    func testAPageRevokedWhileDisconnectedClosesAfterReconnecting() async throws {
        let opened = try await open(bundle("봄 모집 명단"))
        defer { opened.screen.close() }
        opened.desk.server.reply(route, status: 410, #"{"error":{"code":"page_revoked","message":"Page has been revoked"}}"#)
        opened.socket.drop()
        await waitForRefusal(opened)
        XCTAssertEqual(opened.viewModel.pageBundleError, "철회된 문서입니다. 재접근이 거절되었습니다.")
    }

    func testAnUnreachableServerDoesNotCloseAPageThatHasNotExpired() async throws {
        let opened = try await open(bundle("봄 모집 명단"))
        defer { opened.screen.close() }
        let before = opened.desk.server.requests(route).count
        opened.desk.server.reply(route, status: 0, "")
        opened.socket.drop()
        await waitForScreen("다시 확인") { opened.desk.server.requests(self.route).count > before }
        try await Task.sleep(for: .milliseconds(100))
        opened.screen.settle()
        XCTAssertNotNil(opened.screen.element(content))
        XCTAssertNil(opened.viewModel.pageBundleError)
    }

    func testAPageThatExpiresWhileOpenClosesWithoutAnyServerMessage() async throws {
        let expiresAt = Int64(Date().timeIntervalSince1970 * 1000) + 2_500
        let opened = try await open(bundle("곧 닫힐 글", expiresAt: expiresAt))
        defer { opened.screen.close() }
        try await Task.sleep(for: .seconds(1))
        await waitForRefusal(opened)
        XCTAssertEqual(opened.viewModel.pageBundleError, "만료된 문서입니다. 더 이상 열 수 없습니다.")
    }

    func testALateOlderAnswerDoesNotReplaceTheNewerText() async throws {
        let loaded = try await load(bundle("첫 판"))
        let older = HeldAnswer()
        let newer = HeldAnswer()
        let olderCheck = await startCheck(loaded.viewModel, older)
        let newerCheck = await startCheck(loaded.viewModel, newer)
        newer.answer(try answer("둘째 판"))
        await newerCheck.value
        older.answer(try answer("첫 판 늦은 답"))
        await olderCheck.value
        XCTAssertEqual(shownText(loaded.viewModel), "둘째 판")
    }

    func testAnAnswerForAReopenedPageIsDropped() async throws {
        let loaded = try await load(bundle("첫 판"))
        let success = HeldAnswer()
        let refused = HeldAnswer()
        var unauthorized = 0
        let successCheck = await startCheck(loaded.viewModel, success)
        let refusedCheck = await startCheck(loaded.viewModel, refused) { unauthorized += 1 }
        loaded.desk.server.reply(route, bundle("다시 연 판"))
        let isOpen = await loaded.viewModel.openPageBundle(pageId: "pg", client: loaded.client)
        XCTAssertTrue(isOpen)
        success.answer(try answer("닫기 전 답"))
        await successCheck.value
        refused.fail(DomainError.unauthorized)
        await refusedCheck.value
        XCTAssertEqual(shownText(loaded.viewModel), "다시 연 판")
        XCTAssertNil(loaded.viewModel.pageBundleError)
        XCTAssertEqual(unauthorized, 0)
    }

    func testARevocationStillClosesThePageWhenANewerCheckSucceededFirst() async throws {
        let loaded = try await load(bundle("첫 판"))
        let older = HeldAnswer()
        let newer = HeldAnswer()
        let olderCheck = await startCheck(loaded.viewModel, older)
        let newerCheck = await startCheck(loaded.viewModel, newer)
        newer.answer(try answer("둘째 판"))
        await newerCheck.value
        older.fail(DomainError.serverRefused(code: "page_revoked", message: ""))
        await olderCheck.value
        XCTAssertNil(loaded.viewModel.selectedPageBundle)
        XCTAssertEqual(loaded.viewModel.pageBundleError, "철회된 문서입니다. 재접근이 거절되었습니다.")
    }

    func testACancelledCheckChangesNothing() async throws {
        let loaded = try await load(bundle("첫 판"))
        let held = HeldAnswer()
        let check = await startCheck(loaded.viewModel, held)
        check.cancel()
        held.answer(try answer("취소한 답"))
        await check.value
        XCTAssertEqual(shownText(loaded.viewModel), "첫 판")
    }

    func testLeavingTheScreenReleasesTheConnectionAndReturningConnectsAgain() async throws {
        let opened = try await open(bundle("봄 모집 명단"))
        defer { opened.screen.close() }
        XCTAssertEqual(opened.socket.connections, 1)
        XCTAssertEqual(opened.socket.cancellations, 0)
        opened.box.phase = .background
        await waitForScreen("놓은 연결") {
            opened.screen.settle()
            return opened.socket.cancellations > 0
        }
        opened.box.phase = .active
        await waitForScreen("다시 맺은 연결") {
            opened.screen.settle()
            return opened.socket.connections == 2
        }
        XCTAssertNotNil(opened.screen.element(content))
    }

    func testAPageThatRanOutWhileAwayClosesOnReturnAndNotWhileAway() async throws {
        let expiresAt = Int64(Date().timeIntervalSince1970 * 1000) + 3_000
        let opened = try await open(bundle("곧 닫힐 글", expiresAt: expiresAt))
        defer { opened.screen.close() }
        opened.box.phase = .background
        opened.screen.settle()
        try await Task.sleep(for: .seconds(4))
        opened.screen.settle()
        XCTAssertNotNil(opened.viewModel.selectedPageBundle)
        opened.socket.mute()
        opened.box.phase = .active
        await waitForRefusal(opened)
        XCTAssertEqual(opened.viewModel.pageBundleError, "만료된 문서입니다. 더 이상 열 수 없습니다.")
    }

    func testReturningChecksTheServerEvenWhenTheConnectionDoesNotComeBack() async throws {
        let opened = try await open(bundle("봄 모집 명단"))
        defer { opened.screen.close() }
        opened.box.phase = .background
        opened.screen.settle()
        opened.socket.mute()
        opened.desk.server.reply(route, status: 410, #"{"error":{"code":"page_revoked","message":"Page has been revoked"}}"#)
        opened.box.phase = .active
        await waitForRefusal(opened)
        XCTAssertEqual(opened.viewModel.pageBundleError, "철회된 문서입니다. 재접근이 거절되었습니다.")
    }

    func testTheLiveConnectionStaysWithThisScreensDesk() async throws {
        let opened = try await open(bundle("봄 모집 명단"))
        defer { opened.screen.close() }
        let other = try ScreenActionDesk.host("other")
        try await opened.desk.profiles.saveProfile(other, bearerToken: "other-token")
        _ = try await opened.desk.profiles.selectProfile(id: other.id)
        opened.socket.drop()
        try await Task.sleep(for: .milliseconds(300))
        XCTAssertEqual(opened.socket.hosts, ["desk.tail.ts.net"])
    }

    func testAnotherBotsEventDoesNotCloseTheOpenPage() async throws {
        let opened = try await open(bundle("첫 판"))
        defer { opened.screen.close() }
        opened.desk.server.reply(route, bundle("둘째 판"))
        opened.socket.push(action: "revoked", pageId: "pg", seq: 1, botId: "x")
        opened.socket.push(action: "updated", pageId: "pg", seq: 2)
        await waitForScreen("새 판") {
            opened.screen.settle()
            return opened.viewModel.selectedPageBundle?.bundle.bodyText == "둘째 판"
        }
        XCTAssertNil(opened.screen.element(refusal))
    }

    func testExpiryFollowsTheServerClockAndCountsSleepAndClockChanges() throws {
        let serverDate = try XCTUnwrap(BotPageDeadline.serverDate(fromHeader: "Wed, 23 Dec 2026 05:00:00 GMT"))
        let expiresAt = Int64(serverDate.timeIntervalSince1970 * 1000) + 60_000
        let phone = serverDate.addingTimeInterval(7_200)
        let start = ContinuousClock.now
        let deadline = try XCTUnwrap(BotPageDeadline(
            expiresAt: expiresAt, serverDate: serverDate, requestedAt: phone, requestedInstant: start
        ))
        XCTAssertEqual(deadline.remaining(at: phone.addingTimeInterval(10), instant: start + .seconds(10)), .milliseconds(50_000))
        XCTAssertLessThanOrEqual(deadline.remaining(at: phone.addingTimeInterval(120), instant: start + .seconds(1)), .zero)
        XCTAssertLessThanOrEqual(deadline.remaining(at: phone.addingTimeInterval(-3_600), instant: start + .seconds(120)), .zero)
        XCTAssertNil(BotPageDeadline(expiresAt: nil, serverDate: serverDate, requestedAt: phone, requestedInstant: start))
        XCTAssertEqual(BotPageDeadline.recheckInterval, .seconds(15))
    }

    func testRevokedSignalClosesImmediatelyEvenWhileRecheckIsHeld() async throws {
        let opened = try await open(bundle("봄 모집 명단"))
        defer { opened.screen.close() }
        let held = "desk.tail.ts.net \(route)"
        opened.desk.server.hold(held)
        defer { opened.desk.server.release(held) }
        opened.socket.push(action: "updated", pageId: "pg", seq: 1)
        await waitForScreen("보류된 재확인") { opened.desk.server.waiting(held) == 1 }
        opened.socket.push(action: "revoked", pageId: "pg", seq: 2)
        await waitForRefusal(opened)
        XCTAssertNil(opened.viewModel.selectedPageBundle)
        XCTAssertEqual(opened.viewModel.pageBundleError, "철회된 문서입니다. 재접근이 거절되었습니다.")
        opened.desk.server.release(held)
        try await Task.sleep(for: .milliseconds(100))
        opened.screen.settle()
        XCTAssertNil(opened.viewModel.selectedPageBundle)
        XCTAssertNotNil(opened.screen.element(refusal))
    }

    func testRevokedAndOpenPageRenderAt320InLightAndDark() async throws {
        let outDir = ProcessInfo.processInfo.environment["AF_CAPTURE_PAGE_REVOKED_DIR"]
        if let outDir, !outDir.isEmpty {
            try FileManager.default.createDirectory(atPath: outDir, withIntermediateDirectories: true)
        }
        let loaded = try await load(bundle("봄 모집 명단\\n\\n확인용 본문입니다."))
        XCTAssertNil(loaded.viewModel.pagesError)
        let summary = BotPageSummary(pageId: "pg", botId: "b", title: "주간 소식")

        func capture(name: String, scheme: ColorScheme) throws {
            let palette = AgentFlowPalette.resolved(for: scheme)
            let root = BotPageBundleViewerSheet(
                botName: "소식 봇",
                pageSummary: summary,
                canMutate: true,
                mutationDisabledReason: nil,
                viewModel: loaded.viewModel,
                client: loaded.client
            )
            .environment(\.colorScheme, scheme)
            .background(palette.bg)
            let hosting = NSHostingView(rootView: root)
            let frame = NSRect(x: 0, y: 0, width: 320, height: 600)
            hosting.frame = frame
            let window = NSWindow(
                contentRect: frame,
                styleMask: [.borderless],
                backing: .buffered,
                defer: false
            )
            window.appearance = NSAppearance(named: scheme == .dark ? .darkAqua : .aqua)
            window.contentView = hosting
            window.orderFrontRegardless()
            hosting.layoutSubtreeIfNeeded()
            RunLoop.main.run(until: Date().addingTimeInterval(0.15))
            guard let rep = hosting.bitmapImageRepForCachingDisplay(in: hosting.bounds) else {
                window.orderOut(nil)
                XCTFail("Failed to allocate bitmap rep for \(name)")
                return
            }
            hosting.cacheDisplay(in: hosting.bounds, to: rep)
            window.orderOut(nil)
            let png = try XCTUnwrap(rep.representation(using: .png, properties: [:]))
            XCTAssertGreaterThan(png.count, 1000)
            if let outDir, !outDir.isEmpty {
                let url = URL(fileURLWithPath: outDir).appendingPathComponent(name)
                try png.write(to: url)
            }
        }

        try capture(name: "page-open-light-320.png", scheme: .light)
        try capture(name: "page-open-dark-320.png", scheme: .dark)
        loaded.viewModel.hidePageBundle(pageId: "pg", reason: "철회된 문서입니다. 재접근이 거절되었습니다.")
        try capture(name: "page-revoked-light-320.png", scheme: .light)
        try capture(name: "page-revoked-dark-320.png", scheme: .dark)
    }

    func testResyncFrameAndShortTtlAndStalePageExpiredAreHandledSafely() async throws {
        XCTAssertTrue(DeskRealtimeFrameParser.isResyncRequired(from: Data(#"{"type":"resync"}"#.utf8)))
        XCTAssertTrue(DeskRealtimeFrameParser.isResyncRequired(from: Data(#"{"type":"resync_required"}"#.utf8)))

        let serverNow = Date(timeIntervalSince1970: 1_700_000_000)
        let expiresAt: Int64 = 1_700_000_001_000
        let startInstant = ContinuousClock.now
        let deadline = try XCTUnwrap(
            BotPageDeadline(expiresAt: expiresAt, serverDate: serverNow, requestedAt: serverNow, requestedInstant: startInstant)
        )
        XCTAssertGreaterThanOrEqual(deadline.remaining(at: serverNow, instant: startInstant), .milliseconds(900))

        let loaded = try await load(bundle("초기 본문"))
        let slowExpired = HeldAnswer()
        let firstTask = Task {
            await loaded.viewModel.recheckPageBundle(pageId: "pg", onUnauthorized: nil) { _ in
                try await slowExpired.value()
            }
        }
        while !slowExpired.isWaiting { try await Task.sleep(for: .milliseconds(5)) }

        let renewedJson = """
        {"page":{"pageId":"pg","botId":"b","title":"갱신된 소식","sourceKind":"markdown","currentVersion":2,"compiledSha256":"abcdef1234567890","expiresAt":null},
         "bundle":{"pageId":"pg","title":"갱신된 소식","sourceKind":"markdown","markdown":"새 본문"}}
        """
        let renewed = try JSONDecoder().decode(BotPageBundleResponse.self, from: Data(renewedJson.utf8))
        await loaded.viewModel.recheckPageBundle(pageId: "pg", onUnauthorized: nil) { _ in renewed }
        XCTAssertEqual(loaded.viewModel.selectedPageBundle?.page.currentVersion, 2)

        slowExpired.fail(DomainError.serverRefused(code: "page_expired", message: "만료됨"))
        await firstTask.value
        XCTAssertEqual(loaded.viewModel.selectedPageBundle?.page.currentVersion, 2)
        XCTAssertNil(loaded.viewModel.pageBundleError)
    }

    func testSlowResponseThatExpiresInFlightIsImmediatelyExpired() {
        let requestedAt = Date(timeIntervalSince1970: 1_764_115_200)
        let requestedInstant = ContinuousClock.now
        let serverDate = Date(timeIntervalSince1970: 1_764_115_205)
        let expiresAtMs = Int64(serverDate.addingTimeInterval(8).timeIntervalSince1970 * 1000)
        let deadline = BotPageDeadline(
            expiresAt: expiresAtMs,
            serverDate: serverDate,
            requestedAt: requestedAt,
            requestedInstant: requestedInstant
        )
        XCTAssertNotNil(deadline)
        let arrivedAt = requestedAt.addingTimeInterval(20)
        let arrivedInstant = requestedInstant.advanced(by: .seconds(20))
        XCTAssertLessThanOrEqual(deadline!.remaining(at: arrivedAt, instant: arrivedInstant), .zero)
    }

    func testHtmlPreviewDecodesValidSchemaAndRejectsUnknownSchema() throws {
        let validJson = """
        {
          "page": {
            "pageId": "pg-html",
            "botId": "b1",
            "title": "search.html",
            "sourceKind": "html_subset",
            "currentVersion": 1,
            "visibility": "private"
          },
          "bundle": {
            "pageId": "pg-html",
            "title": "search.html",
            "sourceKind": "html_subset",
            "content": "<section><h2>속도</h2><script>alert(1)</script></section>"
          },
          "htmlPreview": {
            "schema": "afdesk.html-preview/1",
            "supported": true,
            "strippedCount": 1,
            "truncated": true,
            "nodes": [
              { "kind": "heading", "level": 2, "text": "속도" },
              { "kind": "table", "headers": ["항목", "값"], "rows": [["중앙값", "86 ms"]] }
            ]
          }
        }
        """
        let decoded = try JSONDecoder().decode(BotPageBundleResponse.self, from: Data(validJson.utf8))
        XCTAssertEqual(decoded.bundle.rawContent, "<section><h2>속도</h2><script>alert(1)</script></section>")
        XCTAssertEqual(decoded.htmlPreview?.supported, true)
        XCTAssertEqual(decoded.htmlPreview?.strippedCount, 1)
        XCTAssertEqual(decoded.htmlPreview?.truncated, true)
        XCTAssertEqual(decoded.htmlPreview?.nodes.count, 2)

        let wrongSchemaJson = validJson.replacingOccurrences(of: "afdesk.html-preview/1", with: "afdesk.inline-report/1")
        let rejected = try JSONDecoder().decode(BotPageBundleResponse.self, from: Data(wrongSchemaJson.utf8))
        XCTAssertNil(rejected.htmlPreview)
    }
}
#endif
