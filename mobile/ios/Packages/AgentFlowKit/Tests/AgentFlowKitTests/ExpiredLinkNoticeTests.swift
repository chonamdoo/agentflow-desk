import AgentFlowDesignSystem
import AgentFlowDomain
import SwiftUI
import XCTest
@testable import AgentFlowFeatures
#if os(macOS)
import AppKit
#endif

final class ExpiredLinkNoticeTests: XCTestCase {
    private static let approvedSentence = "연결이 만료됐어요. 다시 연결을 누르면 쓰던 글이 지워져요. 먼저 복사해 두세요."
    private static let reconnectScreenSentence = "연결이 만료됐어요. 다시 연결해 주세요."

    private static func connection(requiresRepair: Bool) throws -> ConnectionState {
        let profile = RemoteHostProfile(
            id: "desk",
            label: "Desk",
            baseURL: try XCTUnwrap(URL(string: "http://100.64.0.1:4318"))
        )
        return ConnectionState(profiles: [profile], activeProfileId: "desk", requiresRepair: requiresRepair)
    }

    func testLongSentenceStaysOnTheNoticeLineAndReconnectScreenReadsTheShortOne() throws {
        let reduced = ConnectionReducer().reduce(
            state: try Self.connection(requiresRepair: false),
            intent: .sessionUnauthorized
        )
        XCTAssertEqual(reduced.state.errorMessage, Self.reconnectScreenSentence)
        XCTAssertEqual(ExpiredLinkCopy.message, Self.approvedSentence)
        XCTAssertEqual(ExpiredLinkCopy.reconnect, "다시 연결")
        XCTAssertEqual(ExpiredLinkCopy.accessibilityLabel, "연결 만료, 다시 연결")
    }

    func testLinkIsExpiredOnlyWhilePhoneNeedsRepair() throws {
        let expired = try Self.connection(requiresRepair: true)
        XCTAssertTrue(expired.isLinkExpired)
        XCTAssertFalse(try Self.connection(requiresRepair: false).isLinkExpired)
        XCTAssertFalse(ConnectionState(requiresRepair: true).isLinkExpired)
        let alive = ConnectionReducer().reduce(
            state: expired,
            intent: .healthChecked(ServerHealth(ok: true, name: "desk", version: "1", uptimeSec: 1))
        )
        XCTAssertFalse(alive.state.isLinkExpired)
    }

    func testOnlyScreensWithoutInputOrOwnListShowTheLineAtTop() {
        XCTAssertTrue(AppRoute.approval(approvalId: "a").showsExpiredLinkAtTop)
        XCTAssertTrue(AppRoute.settings.showsExpiredLinkAtTop)
        XCTAssertTrue(AppRoute.notifications.showsExpiredLinkAtTop)
        XCTAssertFalse(AppRoute.projectSession(projectId: "p", sessionId: "s", projectName: "n", initialTitle: "t").showsExpiredLinkAtTop)
        XCTAssertFalse(AppRoute.newProjectSession(projectId: "p", projectName: "n").showsExpiredLinkAtTop)
        XCTAssertFalse(AppRoute.botThread(botId: "b", botName: "n", runId: nil).showsExpiredLinkAtTop)
        XCTAssertFalse(AppRoute.roomDetail(roomId: "r", roomName: "n").showsExpiredLinkAtTop)
        XCTAssertFalse(AppRoute.projectWork(projectId: "p").showsExpiredLinkAtTop)
    }

    func testExpiredLinkBlocksSendButKeepsDraftSelectable() {
        XCTAssertFalse(UnifiedChatComposer.allowsSend(canSend: true, isLinkExpired: true))
        XCTAssertTrue(UnifiedChatComposer.allowsSend(canSend: true, isLinkExpired: false))
        XCTAssertFalse(UnifiedChatComposer.allowsSend(canSend: false, isLinkExpired: false))
        XCTAssertFalse(UnifiedChatComposer.locksInput(isInputDisabled: true, isLinkExpired: true))
        XCTAssertTrue(UnifiedChatComposer.locksInput(isInputDisabled: true, isLinkExpired: false))
    }

    #if os(macOS)
    @MainActor
    func testExpiredComposerShowsTheLineAboveTheInputForAnyProvider() throws {
        for provider in ["fake-cloud/model-a", "fake-local-without-login/model-b"] {
            let frames = Self.composerFrames(provider: provider, connection: try Self.connection(requiresRepair: true))
            let line = try XCTUnwrap(frames["expired-link-line"], provider)
            let field = try XCTUnwrap(frames["composer-field"], provider)
            XCTAssertLessThanOrEqual(line.maxY, field.minY, provider)
            XCTAssertGreaterThanOrEqual(line.height, 44, provider)
        }
    }

    @MainActor
    func testLineLeavesTheComposerWhenTheLinkIsAlive() throws {
        let frames = Self.composerFrames(provider: "fake-cloud/model-a", connection: try Self.connection(requiresRepair: false))
        XCTAssertNotNil(frames["composer-field"])
        XCTAssertNil(frames["expired-link-line"])
    }

    @MainActor
    func testExpiredLinkHidesRedCards() throws {
        let banner = RefusalNoticeBanner(title: "지시를 보내지 못했습니다", detail: "인증이 필요합니다.")
            .frame(width: 360)
        let alive = NSHostingView(rootView: banner.expiredLink(from: try Self.connection(requiresRepair: false), reconnect: {}))
        let expired = NSHostingView(rootView: banner.expiredLink(from: try Self.connection(requiresRepair: true), reconnect: {}))
        XCTAssertGreaterThan(alive.fittingSize.height, 0)
        XCTAssertEqual(expired.fittingSize.height, 0)
    }

    @MainActor
    private static func composerFrames(provider: String, connection: ConnectionState) -> [String: CGRect] {
        final class Box: @unchecked Sendable {
            var frames: [String: CGRect] = [:]
        }
        let box = Box()
        let view = ExpiredComposerHarness(provider: provider, connection: connection)
            .frame(width: 390)
            .onPreferenceChange(ComposerActionFramePreferenceKey.self) { next in
                box.frames = next
            }
        let host = NSHostingView(rootView: view)
        let fitting = host.fittingSize
        host.frame = CGRect(x: 0, y: 0, width: 390, height: max(260, fitting.height))
        host.layoutSubtreeIfNeeded()
        RunLoop.main.run(until: Date(timeIntervalSinceNow: 0.02))
        host.layoutSubtreeIfNeeded()
        return box.frames
    }
    #endif
}

#if os(macOS)
private struct ExpiredComposerHarness: View {
    let provider: String
    let connection: ConnectionState
    @State private var text = "포스터 문구도 같이 확인해 줘."
    @FocusState private var isFocused: Bool

    var body: some View {
        UnifiedChatComposer(
            text: $text,
            placeholder: "메시지 입력",
            isSending: false,
            canSend: true,
            isFocused: $isFocused,
            projectModel: provider,
            onSubmit: {}
        )
        .expiredLink(from: connection, reconnect: {})
    }
}
#endif
