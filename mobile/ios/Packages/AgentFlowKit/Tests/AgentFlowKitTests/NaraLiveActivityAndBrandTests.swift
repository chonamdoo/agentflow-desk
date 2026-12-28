#if os(macOS)
@testable import AgentFlowDesignSystem
@testable import AgentFlowDomain
@testable import AgentFlowFeatures
import Foundation
import SwiftUI
import XCTest

private final class MirrorMenuTestClient: LiveSurfaceClientProtocol, @unchecked Sendable {
    private let lock = NSLock()
    var surfaces: [LiveSurfaceSummary]
    var capabilities: LiveSurfaceCapabilities
    var deletedIds: [String] = []
    var ticketCount = 0

    init(
        surfaces: [LiveSurfaceSummary],
        capabilities: LiveSurfaceCapabilities = LiveSurfaceCapabilities(surface: true, android: true, remoteControl: true)
    ) {
        self.surfaces = surfaces
        self.capabilities = capabilities
    }

    func fetchCapabilities() async throws -> LiveSurfaceCapabilities {
        lock.withLock { capabilities }
    }

    func listSurfaces(sessionId: String) async throws -> LiveSurfaceListResponse {
        LiveSurfaceListResponse(surfaces: lock.withLock { surfaces }, mobileSingleSurfaceEnforced: true)
    }

    func createSurface(sessionId: String, request: LiveSurfaceCreateRequest) async throws -> LiveSurfaceSummary {
        throw DomainError.serverRefused(code: "unsupported", message: "unused")
    }

    func fetchSurface(surfaceId: String) async throws -> LiveSurfaceSummary {
        try XCTUnwrap(lock.withLock { surfaces.first { $0.surfaceId == surfaceId } })
    }

    func deleteSurface(surfaceId: String) async throws {
        lock.withLock {
            deletedIds.append(surfaceId)
            surfaces.removeAll { $0.surfaceId == surfaceId }
        }
    }

    func issueTicket(surfaceId: String) async throws -> LiveSurfaceTicketResponse {
        lock.withLock { ticketCount += 1 }
        return LiveSurfaceTicketResponse(
            surfaceId: surfaceId,
            ticket: "lst_menu",
            wsPath: "/ws/live-surface",
            expiresAt: "2026-12-28T16:00:00Z",
            ttlSecs: 30,
            ticketScope: "live_surface",
            canControl: true
        )
    }

    func listDevices() async throws -> [LiveSurfaceDevice] { [] }

    func webSocketURL(surfaceId: String, ticket: String) async -> URL? {
        URL(string: "wss://desk.tail.ts.net/ws/live-surface?surfaceId=\(surfaceId)")
    }

    func makeWebSocket(url: URL) -> any LiveSurfaceWebSocketTask {
        NoopLiveSurfaceSocket()
    }
}

private final class NoopLiveSurfaceSocket: LiveSurfaceWebSocketTask, @unchecked Sendable {
    func resume() {}
    func send(_ message: URLSessionWebSocketTask.Message) async throws {}
    func receive() async throws -> URLSessionWebSocketTask.Message {
        try await Task.sleep(for: .seconds(5))
        throw CancellationError()
    }
    func cancel(with closeCode: URLSessionWebSocketTask.CloseCode, reason: Data?) {}
}

final class NaraLiveActivityAndBrandTests: XCTestCase {
    func testLiveActivityPillResolvesAllThreeStatesAndHidesProperly() {
        XCTAssertEqual(
            NaraLiveActivityState.resolve(deviceCount: 0, activeDeviceName: nil, activeAgentCount: 0, totalAgentCount: 0),
            .hidden
        )

        XCTAssertEqual(
            NaraLiveActivityState.resolve(
                deviceCount: 1,
                activeDeviceName: "iPhone 18 Pro",
                deviceIconName: "iphone",
                deviceStatusDot: .live,
                activeAgentCount: 0,
                totalAgentCount: 0,
                isKeyboardVisible: true
            ),
            .hidden
        )

        XCTAssertEqual(
            NaraLiveActivityState.resolve(
                deviceCount: 1,
                activeDeviceName: "iPhone 18 Pro",
                activeAgentCount: 2,
                totalAgentCount: 3,
                isHiddenByDock: true
            ),
            .hidden
        )

        let singleDevice = NaraLiveActivityState.resolve(
            deviceCount: 1,
            activeDeviceName: "iPhone 18 Pro",
            deviceIconName: "iphone",
            deviceStatusDot: .live,
            activeAgentCount: 0,
            totalAgentCount: 0
        )
        XCTAssertEqual(
            singleDevice,
            .devicesOnly(
                count: 1,
                label: "iPhone 18 Pro",
                iconName: "iphone",
                statusDot: .live,
                accessibilityLabel: "iPhone 18 Pro, 실행 화면 열기"
            )
        )

        let multiDevice = NaraLiveActivityState.resolve(
            deviceCount: 2,
            activeDeviceName: "Pixel 10",
            deviceIconName: "iphone",
            deviceStatusDot: .reconnecting,
            activeAgentCount: 0,
            totalAgentCount: 2
        )
        XCTAssertEqual(
            multiDevice,
            .devicesOnly(
                count: 2,
                label: "기기 2대",
                iconName: "iphone",
                statusDot: .reconnecting,
                accessibilityLabel: "기기 2대, 실행 화면 열기"
            )
        )

        let agentsOnly = NaraLiveActivityState.resolve(
            deviceCount: 0,
            activeDeviceName: nil,
            activeAgentCount: 2,
            totalAgentCount: 4
        )
        XCTAssertEqual(
            agentsOnly,
            .agentsOnly(
                activeCount: 2,
                totalCount: 4,
                label: "2/4",
                accessibilityLabel: "에이전트 4개 중 2개 실행 중"
            )
        )

        let both = NaraLiveActivityState.resolve(
            deviceCount: 2,
            activeDeviceName: "Pixel 10",
            deviceIconName: "iphone",
            deviceStatusDot: .live,
            activeAgentCount: 3,
            totalAgentCount: 4
        )
        XCTAssertEqual(
            both,
            .both(
                deviceCount: 2,
                deviceIconName: "iphone",
                deviceStatusDot: .live,
                deviceAccessibilityLabel: "기기 2대, 실행 화면 열기",
                activeAgentCount: 3,
                totalAgentCount: 4,
                agentsAccessibilityLabel: "에이전트 4개 중 3개 실행 중"
            )
        )
    }

    @MainActor
    func testLiveActivityPillAndAgentsSheetRenderInteractiveControls() {
        let state = NaraLiveActivityState.resolve(
            deviceCount: 2,
            activeDeviceName: "Pixel 10",
            activeAgentCount: 1,
            totalAgentCount: 3
        )
        let pillScreen = HostedScreen(
            NaraLiveActivityPill(state: state, onOpenDevices: {}, onOpenAgents: {}),
            width: 390,
            height: 120
        )
        XCTAssertNotNil(pillScreen.element("live-surface-open-chip"))
        XCTAssertNotNil(pillScreen.element("nara-live-activity-agents"))
        pillScreen.close()

        let items = [
            NaraAgentItem(id: "a1", title: "실행 중 작업", status: .running, providerId: "claude", providerName: "Claude", elapsedLabel: "12초", canStop: false),
            NaraAgentItem(id: "a2", title: "멈춤 가능 작업", status: .running, providerId: "codex", providerName: "Codex", elapsedLabel: "25초", canStop: true, stopIdentifier: "session-subagent-stop-a2"),
            NaraAgentItem(id: "a3", title: "완료된 작업", status: .completed, canStop: true)
        ]
        let sheetScreen = HostedScreen(
            NaraAgentsSheet(items: items, onClose: {}, onStop: { _ in }),
            width: 390,
            height: 600
        )
        XCTAssertTrue(sheetScreen.texts().contains { $0.contains("에이전트 · 2개 실행 중") })
        XCTAssertNil(sheetScreen.element("nara-agent-stop-a1"))
        XCTAssertNotNil(sheetScreen.element("session-subagent-stop-a2"))
        XCTAssertNil(sheetScreen.element("nara-agent-stop-a3"))
        sheetScreen.close()
    }

    func testProviderBrandResolverMatchesAllSixProvidersAndDistinguishesClaudeFromCodex() {
        let slugs = ["claude", "codex", "gemini", "antigravity", "agy", "opencode"]
        var resolvedMarks: [String: ProviderBrandMark] = [:]
        for slug in slugs {
            let mark = ProviderBrandResolver.resolve(providerId: slug, displayName: slug.capitalized)
            XCTAssertNotNil(mark, "Missing bundled brand icon for \(slug)")
            resolvedMarks[slug] = mark
        }
        XCTAssertNotEqual(resolvedMarks["claude"], resolvedMarks["codex"])
        XCTAssertNil(ProviderBrandResolver.resolve(providerId: "unknown_provider_xyz", displayName: "Unknown"))

        if case .colorImage(let claudeSlug, let url) = resolvedMarks["claude"] {
            XCTAssertEqual(claudeSlug, "claude")
            XCTAssertTrue(FileManager.default.fileExists(atPath: url.path))
        } else {
            XCTFail("Expected color image for claude")
        }

        if case .monoVector(let codexSlug, let viewBox, let pathData, _) = resolvedMarks["codex"] {
            XCTAssertEqual(codexSlug, "codex")
            XCTAssertGreaterThan(viewBox, 0)
            XCTAssertFalse(pathData.isEmpty)
        } else {
            XCTFail("Expected mono vector for codex")
        }

        if case .monoVector(let opencodeSlug, let viewBox, let pathData, _) = resolvedMarks["opencode"] {
            XCTAssertEqual(opencodeSlug, "opencode")
            XCTAssertGreaterThan(viewBox, 0)
            XCTAssertFalse(pathData.isEmpty)
        } else {
            XCTFail("Expected mono vector for opencode")
        }
    }

    func testProjectlessPlaceholderUsesGenericMessageCopy() {
        XCTAssertEqual(ProjectSessionView.composerPlaceholder(projectId: nil), "메시지 보내기")
        XCTAssertEqual(ProjectSessionView.composerPlaceholder(projectId: ""), "메시지 보내기")
        XCTAssertEqual(ProjectSessionView.composerPlaceholder(projectId: "   "), "메시지 보내기")
        XCTAssertEqual(ProjectSessionView.composerPlaceholder(projectId: "proj-1"), "프로젝트 대화에 메시지 보내기")
    }

    @MainActor
    func testMirrorRotationStopAndSingleDeviceMenu() async throws {
        let single = LiveSurfaceSummary(
            surfaceId: "surf-1",
            sessionId: "s-1",
            kind: .android,
            state: .live,
            displayName: "Pixel 10",
            actions: LiveSurfaceActionCapabilities(tap: true, swipe: true, unicodeText: true, home: true, back: true, enter: true),
            controlEpoch: 1,
            controlOwner: .agent,
            canControl: true
        )
        let client = MirrorMenuTestClient(surfaces: [single])
        let model = LiveSurfaceMirrorViewModel(reconnectSleep: { _ in })
        await model.load(
            sessionId: "s-1",
            contextKey: "desk",
            scope: .standard,
            capabilities: LiveSurfaceCapabilities(surface: true, android: true, remoteControl: true),
            client: client
        )
        model.openOverlay(client: client)
        let view = LiveSurfaceMirrorView(viewModel: model, client: client)

        let actions = view.overflowActions(surface: single, isReadonly: false, isDisconnected: false)
        XCTAssertEqual(actions.map(\.label), ["스트림 다시 불러오기", "최근 앱", "화면 회전", "뒤로", "글자 입력", "기기 끄기"])
        XCTAssertFalse(actions.contains { $0.label == "기기 전환" })

        XCTAssertFalse(model.isActiveSurfaceRotated)
        model.toggleRotation()
        XCTAssertTrue(model.isActiveSurfaceRotated)
        model.toggleRotation()
        XCTAssertFalse(model.isActiveSurfaceRotated)

        await model.stopActiveSurface(client: client)
        XCTAssertEqual(client.deletedIds, ["surf-1"])
        XCTAssertTrue(model.surfaces.isEmpty)
        XCTAssertFalse(model.isPresented)
    }
}
#endif
