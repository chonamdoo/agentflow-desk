#if os(macOS)
@testable import AgentFlowData
@testable import AgentFlowDomain
@testable import AgentFlowFeatures
import SwiftUI
import XCTest

private final class PageSocket: DeskWebSocketConnection, @unchecked Sendable {
    private static let hello = #"{"type":"hello","seq":0}"#
    private let lock = NSLock()
    private var frames = [PageSocket.hello]
    private var isDropped = false
    private var received = 0

    var connections: Int { lock.withLock { received } }

    func push(action: String, pageId: String, seq: Int) {
        let frame = #"{"type":"events","events":[{"seq":\#(seq),"type":"bot.page_updated","payload":{"pageId":"\#(pageId)","botId":"b","action":"\#(action)"}}]}"#
        lock.withLock { frames.append(frame) }
    }

    func drop() {
        lock.withLock { isDropped = true }
    }

    private func take() throws -> String? {
        try lock.withLock {
            if isDropped {
                isDropped = false
                frames = [Self.hello]
                throw URLError(.networkConnectionLost)
            }
            guard !frames.isEmpty else { return nil }
            let next = frames.removeFirst()
            if next == Self.hello { received += 1 }
            return next
        }
    }

    func resume() {}

    func receive() async throws -> URLSessionWebSocketTask.Message {
        while true {
            if let next = try take() { return .string(next) }
            try await Task.sleep(for: .milliseconds(10))
        }
    }

    func send(_ message: URLSessionWebSocketTask.Message) async throws {}
    func cancel(with closeCode: URLSessionWebSocketTask.CloseCode, reason: Data?) {}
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
    }

    private func bundle(_ text: String, expiresAt: Int64? = nil) -> String {
        """
        {"page":{"pageId":"pg","botId":"b","title":"주간 소식","sourceKind":"markdown","currentVersion":1,"expiresAt":\(expiresAt.map(String.init) ?? "null")},
         "bundle":{"pageId":"pg","title":"주간 소식","sourceKind":"markdown","markdown":"\(text)"}}
        """
    }

    private func open(_ reply: String) async throws -> Opened {
        let desk = try await ScreenActionDesk()
        desk.server.reply(route, reply)
        let socket = PageSocket()
        let client = LiveBotDashboardMemoryClient(
            api: desk.api, profileStore: desk.profiles, boundHost: desk.profile,
            realtime: LiveDeskRoomRealtimeClient(profileStore: desk.profiles, webSocketFactory: { _ in socket })
        )
        let viewModel = BotDashboardMemoryViewModel()
        await viewModel.loadAll(
            botId: "b", hostId: desk.profile.id, canMutate: true, mutationDisabledReason: nil, client: client
        )
        let isOpen = await viewModel.openPageBundle(pageId: "pg", client: client)
        XCTAssertTrue(isOpen)
        let screen = HostedScreen(
            BotPageBundleViewerSheet(
                botName: "소식 봇", pageSummary: BotPageSummary(pageId: "pg", botId: "b", title: "주간 소식"),
                canMutate: true, mutationDisabledReason: nil, viewModel: viewModel, client: client
            ),
            width: 360
        )
        await waitForScreen("열린 문서") {
            screen.settle()
            return screen.element(self.content) != nil && desk.server.requests(self.route).count >= 2
        }
        return Opened(desk: desk, socket: socket, viewModel: viewModel, screen: screen)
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

    func testExpiryFollowsTheServerClockAndCountsSleepAndClockChanges() throws {
        let serverDate = try XCTUnwrap(BotPageDeadline.serverDate(fromHeader: "Wed, 23 Dec 2026 05:00:00 GMT"))
        let expiresAt = Int64(serverDate.timeIntervalSince1970 * 1000) + 60_000
        let phone = serverDate.addingTimeInterval(7_200)
        let start = ContinuousClock.now
        let deadline = try XCTUnwrap(BotPageDeadline(
            expiresAt: expiresAt, serverDate: serverDate, requestedAt: phone, requestedInstant: start
        ))
        XCTAssertEqual(deadline.remaining(at: phone.addingTimeInterval(10), instant: start + .seconds(10)), .milliseconds(49_001))
        XCTAssertLessThanOrEqual(deadline.remaining(at: phone.addingTimeInterval(120), instant: start + .seconds(1)), .zero)
        XCTAssertLessThanOrEqual(deadline.remaining(at: phone.addingTimeInterval(-3_600), instant: start + .seconds(120)), .zero)
        XCTAssertNil(BotPageDeadline(expiresAt: nil, serverDate: serverDate, requestedAt: phone, requestedInstant: start))
        XCTAssertEqual(BotPageDeadline.recheckInterval, .seconds(15))
    }
}
#endif
