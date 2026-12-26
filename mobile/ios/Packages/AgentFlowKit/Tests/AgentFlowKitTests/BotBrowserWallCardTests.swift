#if os(macOS)
@testable import AgentFlowDomain
@testable import AgentFlowFeatures
import AppKit
import SwiftUI
import XCTest

@MainActor
final class BotBrowserWallCardTests: XCTestCase {
    private final class Requests {
        var sent: [[String?]] = []
        var wallTimes: [String] = []
    }

    private func screen(
        canResolve: Bool = true, request: BrowserWallRequest? = nil, runId: String? = "run-1", at: String = "",
        _ requests: Requests
    ) -> RenderedScreen {
        let wall = BotBrowserWallAlert(
            botId: "bot-1", runId: runId, wallKind: .captcha, url: "https://example.com/login",
            origin: "https://example.com", siteEtld1: "example.com", signal: "captcha", message: "Mac에서 확인해 주세요.",
            at: at
        )
        return RenderedScreen(
            BotBrowserCardView(
                botId: "bot-1", activity: BotBrowserActivityState(wallAlert: wall), canResolveWall: canResolve,
                wallRequest: request,
                onResolveWall: {
                    requests.sent.append([$0, $1])
                    requests.wallTimes.append($2)
                }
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
        let refusal = DomainError.serverRefused(
            code: "run_state_not_waiting_human_wall",
            message: "Bot run run-1 is in state CANCELLED, not WAITING_HUMAN_WALL"
        )
        let failed = screen(
            request: BrowserWallRequest(action: "abort", runId: "run-1", phase: .failed(refusal.userFacingMessageKo)),
            requests
        )
        defer { failed.close() }
        XCTAssertNotNil(failed.element("bot-browser-wall-failure"))
        XCTAssertTrue(failed.shows("이미 끝났거나 기다리는 작업이 없어서 처리하지 못했어요."))
        XCTAssertFalse(failed.shows("WAITING_HUMAN_WALL"))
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

    func testARefusalForABotWithNothingWaitingIsAlsoInKorean() {
        let refusal = DomainError.serverRefused(
            code: "run_state_not_waiting_human_wall", message: "No run is waiting on a human wall for bot bot-1"
        )
        XCTAssertEqual(refusal.userFacingMessageKo, "이미 끝났거나 기다리는 작업이 없어서 처리하지 못했어요.")
    }

    func testAFinishedWallWithoutARunIdDoesNotLockTheNextOne() {
        let first = BotsReducer().reduce(
            state: BotsState(),
            intent: .resolveBrowserWall(botId: "bot-1", action: "finish", runId: nil, wallAt: "first")
        )
        let accepted = BotsReducer().reduce(
            state: first.state, intent: .browserWallResolved(botId: "bot-1", runId: nil, wallAt: "first")
        )

        let requests = Requests()
        let screen = screen(
            request: accepted.state.browserWallRequestByBotId["bot-1"], runId: nil, at: "second", requests
        )
        defer { screen.close() }
        screen.assertDisabled("bot-browser-wall-abort")
        screen.press("bot-browser-wall-finish")
        XCTAssertEqual(requests.sent, [["finish", nil]])
        XCTAssertEqual(requests.wallTimes, ["second"])

        let second = BotsReducer().reduce(
            state: accepted.state,
            intent: .resolveBrowserWall(botId: "bot-1", action: "finish", runId: nil, wallAt: "second")
        )
        XCTAssertEqual(second.effects.count, 1)
        let late = BotsReducer().reduce(
            state: second.state,
            intent: .browserWallFailed(botId: "bot-1", runId: nil, wallAt: "first", message: "까닭")
        )
        XCTAssertEqual(late.state.browserWallRequestByBotId["bot-1"]?.phase, .sending)
    }

    func testTheSecondPressIsDroppedUntilTheFirstOneFails() {
        let send = BotsIntent.resolveBrowserWall(botId: "bot-1", action: "finish", runId: "run-1", wallAt: "")
        let first = BotsReducer().reduce(state: BotsState(), intent: send)
        XCTAssertEqual(first.effects.count, 1)
        XCTAssertEqual(first.state.browserWallRequestByBotId["bot-1"]?.phase, .sending)
        XCTAssertTrue(BotsReducer().reduce(state: first.state, intent: send).effects.isEmpty)

        let accepted = BotsReducer().reduce(state: first.state, intent: .browserWallResolved(botId: "bot-1", runId: "run-1", wallAt: ""))
        XCTAssertEqual(accepted.state.browserWallRequestByBotId["bot-1"]?.phase, .accepted)
        XCTAssertTrue(BotsReducer().reduce(state: accepted.state, intent: send).effects.isEmpty)

        let failed = BotsReducer().reduce(
            state: first.state, intent: .browserWallFailed(botId: "bot-1", runId: "run-1", wallAt: "", message: "까닭")
        )
        XCTAssertEqual(failed.state.browserWallRequestByBotId["bot-1"]?.failureMessage, "까닭")
        XCTAssertNil(failed.state.detailError)
        XCTAssertEqual(BotsReducer().reduce(state: failed.state, intent: send).effects.count, 1)
    }

    func testALateAnswerForAnOldRunDoesNotTouchTheNewOne() {
        let sending = BotsReducer().reduce(
            state: BotsState(), intent: .resolveBrowserWall(botId: "bot-1", action: "abort", runId: "run-2", wallAt: "")
        )
        let late = BotsReducer().reduce(
            state: sending.state, intent: .browserWallFailed(botId: "bot-1", runId: "run-1", wallAt: "", message: "까닭")
        )
        XCTAssertEqual(late.state.browserWallRequestByBotId["bot-1"]?.phase, .sending)
    }

    func testCaptureBrowserWallBannerIfRequested() throws {
        guard let outputDir = ProcessInfo.processInfo.environment["AF_CAPTURE_BROWSER_WALL_DIR"],
              !outputDir.isEmpty else {
            return
        }
        let dirURL = URL(fileURLWithPath: outputDir, isDirectory: true)
        try FileManager.default.createDirectory(at: dirURL, withIntermediateDirectories: true)
        let wall = BotBrowserWallAlert(
            botId: "bot-1",
            runId: "run-1",
            wallKind: .captcha,
            url: "https://example.com/login",
            origin: "https://example.com",
            siteEtld1: "example.com",
            signal: "captcha",
            message: "Mac에서 확인한 뒤 계속 진행해 주세요.",
            at: "2026-12-27T01:50:00Z"
        )
        for (schemeName, scheme) in [("light", ColorScheme.light), ("dark", ColorScheme.dark)] {
            let view = BotBrowserCardView(
                botId: "bot-1",
                activity: BotBrowserActivityState(wallAlert: wall),
                canResolveWall: true,
                wallRequest: nil,
                onResolveWall: { _, _, _ in }
            )
            .padding(12)
            .frame(width: 320, alignment: .topLeading)
            .background(scheme == .dark ? Color.black : Color.white)
            .environment(\.colorScheme, scheme)
            let hosting = NSHostingView(rootView: view)
            hosting.appearance = NSAppearance(named: scheme == .dark ? .darkAqua : .aqua)
            let fitting = hosting.fittingSize
            hosting.frame = NSRect(x: 0, y: 0, width: 320, height: max(260, ceil(fitting.height)))
            let window = NSWindow(
                contentRect: hosting.frame,
                styleMask: [.borderless],
                backing: .buffered,
                defer: false
            )
            window.appearance = hosting.appearance
            window.contentView = hosting
            hosting.layoutSubtreeIfNeeded()
            let rep = try XCTUnwrap(hosting.bitmapImageRepForCachingDisplay(in: hosting.bounds))
            hosting.cacheDisplay(in: hosting.bounds, to: rep)
            let png = try XCTUnwrap(rep.representation(using: .png, properties: [:]))
            try png.write(to: dirURL.appendingPathComponent("browser-wall-\(schemeName)-320.png"))
        }
    }
}
#endif
