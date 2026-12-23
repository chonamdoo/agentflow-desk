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

    private func screen(canResolve: Bool = true, request: BrowserWallRequest? = nil, _ requests: Requests) -> RenderedScreen {
        let wall = BotBrowserWallAlert(
            botId: "bot-1", runId: "run-1", wallKind: .captcha, url: "https://example.com/login",
            origin: "https://example.com", siteEtld1: "example.com", signal: "captcha", message: "Mac에서 확인해 주세요."
        )
        return RenderedScreen(
            BotBrowserCardView(
                botId: "bot-1", activity: BotBrowserActivityState(wallAlert: wall), canResolveWall: canResolve,
                wallRequest: request,
                onResolveWall: { requests.sent.append([$0, $1]) }
            ),
            width: 320
        )
    }

    func testLaterFoldsTheCardWithoutARequestAndTheRowOpensItAgain() {
        let requests = Requests()
        let screen = screen(requests)
        defer { screen.close() }
        screen.press("bot-browser-wall-later")
        XCTAssertNil(screen.element("bot-browser-wall-banner"))
        XCTAssertGreaterThanOrEqual(screen.frame("bot-browser-wall-postponed")?.height ?? 0, 44)
        screen.press("bot-browser-wall-postponed")
        XCTAssertNotNil(screen.element("bot-browser-wall-banner"))
        XCTAssertNil(screen.element("bot-browser-wall-postponed"))
        XCTAssertEqual(requests.sent, [])
    }

    func testEndingAndGivingUpSendDifferentAnswers() {
        let requests = Requests()
        let screen = screen(requests)
        defer { screen.close() }
        screen.press("bot-browser-wall-finish")
        screen.press("bot-browser-wall-abort")
        XCTAssertEqual(requests.sent, [["finish", "run-1"], ["abort", "run-1"]])
    }

    func testAPhoneThatCannotCancelCanStillFoldTheCard() {
        let requests = Requests()
        let screen = screen(canResolve: false, requests)
        defer { screen.close() }
        screen.assertDisabled("bot-browser-wall-finish")
        screen.assertDisabled("bot-browser-wall-abort")
        screen.press("bot-browser-wall-later")
        XCTAssertNotNil(screen.element("bot-browser-wall-postponed"))
        XCTAssertEqual(requests.sent, [])
    }

    func testAnAnswerOnItsWayTurnsBothButtonsOffAndAFailureShowsWhyOnTheCard() {
        let requests = Requests()
        for phase in [BrowserWallRequest.Phase.sending, .accepted] {
            let waiting = screen(request: BrowserWallRequest(action: "abort", runId: "run-1", phase: phase), requests)
            waiting.assertDisabled("bot-browser-wall-finish")
            waiting.assertDisabled("bot-browser-wall-abort")
            XCTAssertNil(waiting.element("bot-browser-wall-failure"))
            waiting.close()
        }
        let failed = screen(
            request: BrowserWallRequest(action: "abort", runId: "run-1", phase: .failed("이미 끝난 실행이에요.")), requests
        )
        defer { failed.close() }
        XCTAssertNotNil(failed.element("bot-browser-wall-failure"))
        failed.press("bot-browser-wall-abort")
        XCTAssertEqual(requests.sent, [["abort", "run-1"]])
    }

    func testAnAnswerForAnotherRunDoesNotLockThisCard() {
        let requests = Requests()
        let screen = screen(request: BrowserWallRequest(action: "abort", runId: "run-0", phase: .sending), requests)
        defer { screen.close() }
        screen.press("bot-browser-wall-finish")
        XCTAssertEqual(requests.sent, [["finish", "run-1"]])
    }

    func testTheSecondPressIsDroppedUntilTheFirstOneFails() {
        let send = BotsIntent.resolveBrowserWall(botId: "bot-1", action: "finish", runId: "run-1")
        let first = BotsReducer().reduce(state: BotsState(), intent: send)
        XCTAssertEqual(first.effects.count, 1)
        XCTAssertEqual(first.state.browserWallRequestByBotId["bot-1"]?.phase, .sending)
        XCTAssertTrue(BotsReducer().reduce(state: first.state, intent: send).effects.isEmpty)

        let accepted = BotsReducer().reduce(state: first.state, intent: .browserWallResolved(botId: "bot-1", runId: "run-1"))
        XCTAssertEqual(accepted.state.browserWallRequestByBotId["bot-1"]?.phase, .accepted)
        XCTAssertTrue(BotsReducer().reduce(state: accepted.state, intent: send).effects.isEmpty)

        let failed = BotsReducer().reduce(state: first.state, intent: .browserWallFailed(botId: "bot-1", runId: "run-1", message: "까닭"))
        XCTAssertEqual(failed.state.browserWallRequestByBotId["bot-1"]?.failureMessage, "까닭")
        XCTAssertNil(failed.state.detailError)
        XCTAssertEqual(BotsReducer().reduce(state: failed.state, intent: send).effects.count, 1)
    }

    func testALateAnswerForAnOldRunDoesNotTouchTheNewOne() {
        let sending = BotsReducer().reduce(state: BotsState(), intent: .resolveBrowserWall(botId: "bot-1", action: "abort", runId: "run-2"))
        let late = BotsReducer().reduce(state: sending.state, intent: .browserWallFailed(botId: "bot-1", runId: "run-1", message: "까닭"))
        XCTAssertEqual(late.state.browserWallRequestByBotId["bot-1"]?.phase, .sending)
    }
}
#endif
