#if os(macOS)
@testable import AgentFlowDesignSystem
@testable import AgentFlowDomain
@testable import AgentFlowFeatures
import AppKit
import SwiftUI
import XCTest

@MainActor
@Observable
private final class ConversationScene {
    var isDecisionPending = true
    var connection = ConversationConnection.connecting
}

private struct ConversationWithDecision: View {
    static let decisionHeight: CGFloat = 90
    let tracker: ScrollToEndTracker
    let scene: ConversationScene

    var body: some View {
        VStack(spacing: 0) {
            Color.clear
            Text("정할 카드")
                .frame(maxWidth: .infinity)
                .frame(height: Self.decisionHeight)
                .hidesScrollToEndPill(id: "card", while: scene.isDecisionPending)
        }
        .scrollToEndPill(tracker)
        .safeAreaInset(edge: .bottom, spacing: 0) {
            Color.clear
                .frame(height: 60)
                .accessibilityElement()
                .accessibilityIdentifier("composer")
        }
    }
}

private struct ConnectionScene: View {
    let scene: ConversationScene

    var body: some View {
        ConversationConnectionLine(connection: scene.connection)
    }
}

@MainActor
final class ConversationScrollAndStatusTests: XCTestCase {
    func testPillAppearsFarFromTheEndAndStaysUntilTheEndIsNear() {
        let tracker = ScrollToEndTracker()
        let steps: [(distance: CGFloat, height: CGFloat, shown: Bool)] = [
            (0, 600, false), (159, 600, false), (160, 600, true), (49, 600, true), (48, 600, false),
            (100, 600, false), (400, 600, true), (400, 159, false), (400, 160, true)
        ]
        for step in steps {
            tracker.scrolled(distanceFromEnd: step.distance, viewportHeight: step.height)
            XCTAssertEqual(tracker.isShown, step.shown, "\(step)")
        }
    }

    func testPillGivesWayToAPendingDecisionAndJumpsWhenPressed() throws {
        for (scheme, width) in [(ColorScheme.light, CGFloat(320)), (.dark, 320), (.light, 430)] {
            let tracker = ScrollToEndTracker()
            let scene = ConversationScene()
            var jumps = 0
            tracker.jump = { jumps += 1 }
            let screen = HostedScreen(
                ConversationWithDecision(tracker: tracker, scene: scene),
                colorScheme: scheme,
                width: width,
                height: 640
            )
            defer { screen.close() }

            tracker.scrolled(distanceFromEnd: 400, viewportHeight: 580)
            screen.settle()
            XCTAssertFalse(screen.press(ScrollToEndPill.accessibilityId))

            scene.isDecisionPending = false
            screen.settle()
            XCTAssertTrue(screen.shows("맨 아래로"))
            XCTAssertTrue(screen.press(ScrollToEndPill.accessibilityId))
            XCTAssertEqual(jumps, 1)

            let pill = try XCTUnwrap(screen.frame(ScrollToEndPill.accessibilityId))
            let composer = try XCTUnwrap(screen.frame("composer"))
            XCTAssertGreaterThanOrEqual(pill.height, 44)
            XCTAssertEqual(pill.midX, composer.midX, accuracy: 1)
            let visibleGap = pill.minY + (pill.height - ScrollToEndPill.height) / 2 - composer.maxY
            XCTAssertEqual(visibleGap, 8, accuracy: 1)
            XCTAssertGreaterThanOrEqual(pill.minX - composer.minX, 8)
            print("IOS_PILL_MEASURE width=\(width) pill=\(pill.width)x\(pill.height) gap=\(visibleGap)")

            tracker.scrolled(distanceFromEnd: 0, viewportHeight: 580)
            screen.settle()
            XCTAssertFalse(screen.press(ScrollToEndPill.accessibilityId))
            XCTAssertEqual(jumps, 1)
        }
    }

    func testOpeningAConversationNeverLooksEmptyAndGoingOfflineKeepsTheDraft() {
        let store = ProjectSessionStore(
            initialState: ProjectSessionState(sessionId: "s", isLoading: true),
            reducer: ProjectSessionReducer()
        ) { _, _ in }
        let screen = HostedScreen(ProjectSessionView(sessionId: "s", projectName: "", initialTitle: "", store: store))
        defer { screen.close() }

        XCTAssertNotNil(screen.element("conversation-loading"))
        XCTAssertFalse(screen.shows("아직 대화 내용이 없어요"))

        store.send(.updateComposer("쓰던 글"))
        store.send(.loadFailed("The Internet connection appears to be offline.", generation: store.state.loadGeneration))
        screen.settle()
        XCTAssertNil(screen.element("conversation-loading"))
        XCTAssertNotNil(screen.element("conversation-reconnect"))
        XCTAssertEqual(store.state.composerText, "쓰던 글")
        XCTAssertTrue(screen.shows("쓰던 글"))
    }

    func testFirstConnectionIsAnnouncedOnlyWhenItTakesLong() async {
        let scene = ConversationScene()
        let screen = HostedScreen(ConnectionScene(scene: scene))
        defer { screen.close() }

        XCTAssertFalse(screen.shows("연결 중…"))
        await waitForScreen("오래 걸리는 첫 연결") { screen.shows("연결 중…") }

        scene.connection = .reconnecting
        screen.settle()
        XCTAssertTrue(screen.shows("다시 연결하는 중…"))

        scene.connection = .connected
        screen.settle()
        XCTAssertNil(screen.element("conversation-connection-line"))
    }

    func testRefusalsAndConfirmationsUseColorOnlyForTheFailureIcon() throws {
        for scheme in [ColorScheme.light, .dark] {
            let confirm = NaraAlert(
                model: NaraAlertModel(id: "stop", title: "모두 멈출까요?", message: "진행 중인 일을 멈춰요.", primaryLabel: "모두 멈추기", secondaryLabel: "취소"),
                onPrimary: {},
                onSecondary: {}
            )
            XCTAssertNil(try coloredColumns(confirm, scheme), "확인 창에 색이 있습니다")

            let refusal = RefusalNoticeBanner(title: "보내지 못했습니다", detail: "호스트가 답하지 않았습니다.")
            let colored = try XCTUnwrap(try coloredColumns(refusal, scheme), "실패 아이콘이 보이지 않습니다")
            XCTAssertLessThanOrEqual(colored.upperBound, 12 + 20 + 1)
        }
    }

    private func coloredColumns(_ view: some View, _ scheme: ColorScheme) throws -> ClosedRange<Int>? {
        let renderer = ImageRenderer(
            content: view
                .frame(width: 320)
                .background(AgentFlowPalette.resolved(for: scheme).bg)
                .environment(\.colorScheme, scheme)
        )
        renderer.scale = 1
        let image = NSBitmapImageRep(cgImage: try XCTUnwrap(renderer.cgImage))
        let columns = (0..<image.pixelsWide).filter { x in
            (0..<image.pixelsHigh).contains { y in
                guard let color = image.colorAt(x: x, y: y)?.usingColorSpace(.sRGB) else { return false }
                let parts = [color.redComponent, color.greenComponent, color.blueComponent]
                return parts.max()! - parts.min()! > 0.08
            }
        }
        guard let first = columns.first, let last = columns.last else { return nil }
        return first...last
    }
}
#endif
