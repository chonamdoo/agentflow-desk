#if os(macOS)
@testable import AgentFlowDomain
@testable import AgentFlowFeatures
import SwiftUI
import XCTest

@MainActor
final class BotBrowserWallCardTests: XCTestCase {
    private final class Requests {
        var sent: [[String?]] = []
    }

    private func screen(canResolve: Bool = true, _ requests: Requests) -> RenderedScreen {
        let wall = BotBrowserWallAlert(
            botId: "bot-1", runId: "run-1", wallKind: .captcha, url: "https://example.com/login",
            origin: "https://example.com", siteEtld1: "example.com", signal: "captcha", message: "Mac에서 확인해 주세요."
        )
        return RenderedScreen(
            BotBrowserCardView(
                botId: "bot-1", activity: BotBrowserActivityState(wallAlert: wall), canResolveWall: canResolve,
                onResolveWall: { requests.sent.append([$0, $1]) }
            ),
            width: 320
        )
    }

    func testLaterFoldsTheCardWithoutARequestAndTheRowOpensItAgain() {
        let requests = Requests()
        let screen = screen(requests)
        defer { screen.close() }
        XCTAssertTrue(screen.press("bot-browser-wall-later"))
        XCTAssertNil(screen.element("bot-browser-wall-banner"))
        XCTAssertGreaterThanOrEqual(screen.frame("bot-browser-wall-postponed")?.height ?? 0, 44)
        XCTAssertTrue(screen.press("bot-browser-wall-postponed"))
        XCTAssertNotNil(screen.element("bot-browser-wall-banner"))
        XCTAssertNil(screen.element("bot-browser-wall-postponed"))
        XCTAssertEqual(requests.sent, [])
    }

    func testEndingAndGivingUpSendDifferentAnswers() {
        let requests = Requests()
        let screen = screen(requests)
        defer { screen.close() }
        XCTAssertTrue(screen.press("bot-browser-wall-finish"))
        XCTAssertTrue(screen.press("bot-browser-wall-abort"))
        XCTAssertEqual(requests.sent, [["finish", "run-1"], ["abort", "run-1"]])
    }

    func testAPhoneThatCannotCancelCanStillFoldTheCard() {
        let requests = Requests()
        let screen = screen(canResolve: false, requests)
        defer { screen.close() }
        XCTAssertFalse(screen.press("bot-browser-wall-finish"))
        XCTAssertFalse(screen.press("bot-browser-wall-abort"))
        XCTAssertTrue(screen.press("bot-browser-wall-later"))
        XCTAssertNotNil(screen.element("bot-browser-wall-postponed"))
        XCTAssertEqual(requests.sent, [])
    }
}
#endif
