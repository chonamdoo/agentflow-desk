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
    var deleteError: Error?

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
        }
        if let injectedError = lock.withLock({ deleteError }) {
            throw injectedError
        }
        lock.withLock {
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
                label: "기기 2대 열림",
                iconName: "iphone",
                statusDot: .reconnecting,
                accessibilityLabel: "기기 2대 열림, 실행 화면 열기"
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
                label: "2/4 실행 중",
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
                deviceAccessibilityLabel: "기기 2대 열림, 실행 화면 열기",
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
        XCTAssertEqual(ProjectSessionView.composerPlaceholder(projectId: nil), "이어서 시키기")
        XCTAssertEqual(ProjectSessionView.composerPlaceholder(projectId: ""), "이어서 시키기")
        XCTAssertEqual(ProjectSessionView.composerPlaceholder(projectId: "   "), "이어서 시키기")
        XCTAssertEqual(ProjectSessionView.composerPlaceholder(projectId: "proj-1"), "이어서 시키기")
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
        let controls = view.headActions(surface: single, isReadonly: false, isDisconnected: false)
        XCTAssertEqual(controls.map(\.label), ["뒤로", "홈"])
        XCTAssertEqual(actions.map(\.label), ["스트림 새로고침", "화면 회전", "최근 앱", "넘겨받기", "미러링 종료"])
        XCTAssertFalse(actions.contains { $0.label == "기기 전환" })
        XCTAssertFalse(actions.contains { $0.label == "전원 종료" })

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

    func testLiveSurfaceCoordinateMapperInverseRotationAndClamping() {
        let size = CGSize(width: 200, height: 100)

        let normalTap = LiveSurfaceCoordinateMapper.map(point: CGPoint(x: 40, y: 25), in: size, rotated: false)
        XCTAssertEqual(normalTap.x, 0.2, accuracy: 0.0001)
        XCTAssertEqual(normalTap.y, 0.25, accuracy: 0.0001)

        let topRight = LiveSurfaceCoordinateMapper.map(point: CGPoint(x: 200, y: 0), in: size, rotated: true)
        XCTAssertEqual(topRight.x, 0.0, accuracy: 0.0001)
        XCTAssertEqual(topRight.y, 0.0, accuracy: 0.0001)

        let bottomRight = LiveSurfaceCoordinateMapper.map(point: CGPoint(x: 200, y: 100), in: size, rotated: true)
        XCTAssertEqual(bottomRight.x, 1.0, accuracy: 0.0001)
        XCTAssertEqual(bottomRight.y, 0.0, accuracy: 0.0001)

        let bottomLeft = LiveSurfaceCoordinateMapper.map(point: CGPoint(x: 0, y: 100), in: size, rotated: true)
        XCTAssertEqual(bottomLeft.x, 1.0, accuracy: 0.0001)
        XCTAssertEqual(bottomLeft.y, 1.0, accuracy: 0.0001)

        let topLeft = LiveSurfaceCoordinateMapper.map(point: CGPoint(x: 0, y: 0), in: size, rotated: true)
        XCTAssertEqual(topLeft.x, 0.0, accuracy: 0.0001)
        XCTAssertEqual(topLeft.y, 1.0, accuracy: 0.0001)

        let center = LiveSurfaceCoordinateMapper.map(point: CGPoint(x: 100, y: 50), in: size, rotated: true)
        XCTAssertEqual(center.x, 0.5, accuracy: 0.0001)
        XCTAssertEqual(center.y, 0.5, accuracy: 0.0001)

        let swipeStart = LiveSurfaceCoordinateMapper.map(point: CGPoint(x: 160, y: 20), in: size, rotated: true)
        let swipeEnd = LiveSurfaceCoordinateMapper.map(point: CGPoint(x: 40, y: 80), in: size, rotated: true)
        XCTAssertEqual(swipeStart.x, 0.2, accuracy: 0.0001)
        XCTAssertEqual(swipeStart.y, 0.2, accuracy: 0.0001)
        XCTAssertEqual(swipeEnd.x, 0.8, accuracy: 0.0001)
        XCTAssertEqual(swipeEnd.y, 0.8, accuracy: 0.0001)

        let clamped = LiveSurfaceCoordinateMapper.map(point: CGPoint(x: -50, y: 300), in: size, rotated: true)
        XCTAssertEqual(clamped.x, 1.0, accuracy: 0.0001)
        XCTAssertEqual(clamped.y, 1.0, accuracy: 0.0001)

        let zero = LiveSurfaceCoordinateMapper.map(point: CGPoint(x: 10, y: 10), in: .zero, rotated: true)
        XCTAssertEqual(zero.x, 0.0, accuracy: 0.0001)
        XCTAssertEqual(zero.y, 0.0, accuracy: 0.0001)
    }

    @MainActor
    func testStopActiveSurfaceGuardsErrorsAndResetsDraftAndRotation() async throws {
        func makeSurface(_ id: String, name: String) -> LiveSurfaceSummary {
            LiveSurfaceSummary(
                surfaceId: id,
                sessionId: "s-1",
                kind: .android,
                state: .live,
                displayName: name,
                actions: LiveSurfaceActionCapabilities(tap: true, swipe: true, unicodeText: true, home: true, back: true, enter: true),
                controlEpoch: 1,
                controlOwner: .user,
                canControl: true
            )
        }

        let first = makeSurface("surf-1", name: "Pixel 10")
        let second = makeSurface("surf-2", name: "iPhone 18")
        let client = MirrorMenuTestClient(surfaces: [first, second])
        let model = LiveSurfaceMirrorViewModel(reconnectSleep: { _ in })
        await model.load(
            sessionId: "s-1",
            contextKey: "desk",
            scope: .standard,
            capabilities: LiveSurfaceCapabilities(surface: true, android: true, remoteControl: true),
            client: client
        )
        model.openOverlay(client: client)

        await model.stopActiveSurface(client: nil)
        XCTAssertEqual(model.surfaces.count, 2)
        XCTAssertEqual(client.deletedIds, [])

        client.deleteError = DomainError.serverRefused(code: "http_500", message: "boom")
        model.toggleRotation()
        model.textInputDraft = "초안"
        await model.stopActiveSurface(client: client)
        XCTAssertEqual(model.errorMessage, "미러링을 종료하지 못했어요.")
        XCTAssertEqual(model.surfaces.count, 2)
        XCTAssertTrue(model.isActiveSurfaceRotated)
        XCTAssertNil(model.stoppingSurfaceId)

        client.deleteError = nil
        model.handleServerEvent(
            .ready(
                surfaceId: "surf-1",
                kind: .android,
                state: .live,
                generation: 1,
                controlEpoch: 1,
                controlOwner: .user,
                canControl: true,
                actions: first.actions,
                geometry: nil
            )
        )
        model.handleServerEvent(
            .controlChanged(
                surfaceId: "surf-1",
                controlEpoch: 2,
                controlOwner: .user,
                controlOwnerLabel: nil,
                canControl: true,
                previousEpoch: 1
            )
        )
        model.toggleControl()
        model.handleServerEvent(
            .controlChanged(
                surfaceId: "surf-1",
                controlEpoch: 3,
                controlOwner: .user,
                controlOwnerLabel: nil,
                canControl: true,
                previousEpoch: 2
            )
        )
        model.textInputDraft = "다음 기기로 새면 안됨"
        model.openTextInput()
        model.clearErrorMessage()
        await model.stopActiveSurface(client: client)
        XCTAssertEqual(model.activeSurface?.surfaceId, "surf-2")
        XCTAssertEqual(model.textInputDraft, "")
        XCTAssertFalse(model.isShowingTextInput)
        XCTAssertFalse(model.isActiveSurfaceRotated)
        XCTAssertEqual(model.statusToast, "미러링을 종료했어요")

        client.deleteError = DomainError.serverRefused(code: LiveSurfaceContract.errorNotFound, message: "missing")
        await model.stopActiveSurface(client: client)
        XCTAssertTrue(model.surfaces.isEmpty)
        XCTAssertFalse(model.isPresented)

        let third = makeSurface("surf-3", name: "Pixel 11")
        let gatedClient = GatedDeleteLiveSurfaceClient(surfaces: [third])
        let staleModel = LiveSurfaceMirrorViewModel(reconnectSleep: { _ in })
        await staleModel.load(
            sessionId: "s-1",
            contextKey: "desk",
            scope: .standard,
            capabilities: LiveSurfaceCapabilities(surface: true, android: true, remoteControl: true),
            client: gatedClient
        )
        let stopTask = Task { await staleModel.stopActiveSurface(client: gatedClient) }
        await gatedClient.waitUntilDeleteStarted()
        await staleModel.stopActiveSurface(client: gatedClient)
        XCTAssertEqual(gatedClient.deleteCallCount, 1)
        staleModel.close()
        let fourth = makeSurface("surf-4", name: "New Session Device")
        gatedClient.setSurfaces([fourth])
        await staleModel.load(
            sessionId: "s-2",
            contextKey: "desk",
            scope: .standard,
            capabilities: LiveSurfaceCapabilities(surface: true, android: true, remoteControl: true),
            client: gatedClient
        )
        gatedClient.releaseDelete()
        await stopTask.value
        XCTAssertEqual(staleModel.surfaces.map(\.surfaceId), ["surf-4"])
        XCTAssertNil(staleModel.stoppingSurfaceId)
    }

    @MainActor
    func testSwitchSurfaceDuringInFlightDeleteKeepsTargetConnectedAndPreservesDraftAndRotation() async throws {
        func makeSurface(_ id: String, name: String) -> LiveSurfaceSummary {
            LiveSurfaceSummary(
                surfaceId: id,
                sessionId: "s-1",
                kind: .android,
                state: .live,
                displayName: name,
                actions: LiveSurfaceActionCapabilities(tap: true, swipe: true, unicodeText: true, home: true, back: true, enter: true),
                controlEpoch: 1,
                controlOwner: .user,
                canControl: true
            )
        }

        let first = makeSurface("surf-a", name: "Pixel 10")
        let second = makeSurface("surf-b", name: "iPhone 18")
        let gatedClient = GatedDeleteLiveSurfaceClient(surfaces: [first, second])
        let model = LiveSurfaceMirrorViewModel(reconnectSleep: { _ in })
        await model.load(
            sessionId: "s-1",
            contextKey: "desk",
            scope: .standard,
            capabilities: LiveSurfaceCapabilities(surface: true, android: true, remoteControl: true),
            client: gatedClient
        )
        model.openOverlay(client: gatedClient)
        await gatedClient.waitUntilSocketCreated(minCount: 1)

        let stopTask = Task { await model.stopActiveSurface(client: gatedClient) }
        await gatedClient.waitUntilDeleteStarted()

        model.selectSurface(second, client: gatedClient)
        await gatedClient.waitUntilSocketCreated(minCount: 2)
        model.handleServerEvent(
            .ready(
                surfaceId: "surf-b",
                kind: .android,
                state: .live,
                generation: 1,
                controlEpoch: 1,
                controlOwner: .user,
                canControl: true,
                actions: second.actions,
                geometry: nil
            )
        )
        model.toggleControl()
        model.handleServerEvent(
            .controlChanged(
                surfaceId: "surf-b",
                controlEpoch: 2,
                controlOwner: .user,
                controlOwnerLabel: nil,
                canControl: true,
                previousEpoch: 1
            )
        )
        model.toggleRotation()
        model.openTextInput()
        XCTAssertTrue(model.isShowingTextInput)
        model.textInputDraft = "B 초안"
        let ticketsBeforeRelease = gatedClient.ticketCount
        let cancelsBeforeRelease = gatedClient.socketCancelCount

        gatedClient.releaseDelete()
        await stopTask.value

        XCTAssertEqual(model.surfaces.map(\.surfaceId), ["surf-b"])
        XCTAssertEqual(model.activeSurface?.surfaceId, "surf-b")
        XCTAssertTrue(model.isShowingOverlay)
        XCTAssertTrue(model.isActiveSurfaceRotated)
        XCTAssertTrue(model.isShowingTextInput)
        XCTAssertEqual(model.textInputDraft, "B 초안")
        XCTAssertNil(model.stoppingSurfaceId)
        XCTAssertEqual(gatedClient.ticketCount, ticketsBeforeRelease)
        XCTAssertEqual(gatedClient.socketCancelCount, cancelsBeforeRelease)
    }

    @MainActor
    func testSwitchSurfaceAndStartStoppingTargetPreservesTargetStoppingStateWhenOldDeleteCompletes() async throws {
        func makeSurface(_ id: String, name: String) -> LiveSurfaceSummary {
            LiveSurfaceSummary(
                surfaceId: id,
                sessionId: "s-1",
                kind: .android,
                state: .live,
                displayName: name,
                actions: LiveSurfaceActionCapabilities(tap: true, swipe: true, unicodeText: true, home: true, back: true, enter: true),
                controlEpoch: 1,
                controlOwner: .user,
                canControl: true
            )
        }

        let first = makeSurface("surf-a", name: "Pixel 10")
        let second = makeSurface("surf-b", name: "iPhone 18")
        let gatedClient = GatedDeleteLiveSurfaceClient(surfaces: [first, second])
        let model = LiveSurfaceMirrorViewModel(reconnectSleep: { _ in })
        await model.load(
            sessionId: "s-1",
            contextKey: "desk",
            scope: .standard,
            capabilities: LiveSurfaceCapabilities(surface: true, android: true, remoteControl: true),
            client: gatedClient
        )
        model.openOverlay(client: gatedClient)

        let stopATask = Task { await model.stopActiveSurface(client: gatedClient) }
        await gatedClient.waitUntilDeleteStarted(surfaceId: "surf-a")

        model.selectSurface(second, client: gatedClient)
        XCTAssertNil(model.stoppingSurfaceId)
        let stopBTask = Task { await model.stopActiveSurface(client: gatedClient) }
        await gatedClient.waitUntilDeleteStarted(surfaceId: "surf-b")
        XCTAssertEqual(model.stoppingSurfaceId, "surf-b")

        gatedClient.releaseDelete(surfaceId: "surf-a")
        await stopATask.value
        XCTAssertEqual(model.stoppingSurfaceId, "surf-b")
        XCTAssertEqual(model.surfaces.map(\.surfaceId), ["surf-b"])
        gatedClient.releaseDelete(surfaceId: "surf-b")
        await stopBTask.value
        XCTAssertTrue(model.surfaces.isEmpty)
        XCTAssertNil(model.stoppingSurfaceId)
    }

    func testBundledMonoBrandVectorsParseNonEmptySvgPaths() {
        for slug in ["codex", "opencode"] {
            guard case .monoVector(_, let viewBox, let pathData, _) = ProviderBrandResolver.resolve(
                providerId: slug,
                displayName: slug.capitalized
            ) else {
                XCTFail("Expected mono vector mark for \(slug)")
                continue
            }
            XCTAssertGreaterThan(viewBox, 0)
            let segments = SvgPathParser.parse(pathData)
            XCTAssertFalse(segments.isEmpty, "Expected non-empty parsed SVG segments for \(slug)")
        }
    }

    @MainActor
    func testUnifiedLiveActivityScrollDockCoversAllFourStates() {
        let activeState = NaraLiveActivityState.resolve(
            deviceCount: 1,
            activeDeviceName: "iPhone 18 Pro",
            activeAgentCount: 1,
            totalAgentCount: 2
        )

        XCTAssertFalse(NaraLiveActivityScrollDock.shouldShowDock(
            state: .hidden,
            isScrolledUp: false,
            isKeyboardVisible: false,
            isHiddenByDock: false
        ))
        XCTAssertFalse(NaraLiveActivityScrollDock.shouldShowDock(
            state: activeState,
            isScrolledUp: true,
            isKeyboardVisible: true,
            isHiddenByDock: false
        ))
        XCTAssertFalse(NaraLiveActivityScrollDock.shouldShowDock(
            state: activeState,
            isScrolledUp: true,
            isKeyboardVisible: false,
            isHiddenByDock: true
        ))

        let pillOnly = HostedScreen(
            NaraLiveActivityScrollDock(
                state: activeState,
                isScrolledUp: false,
                onOpenDevices: {},
                onOpenAgents: {},
                onScrollToBottom: {}
            ),
            width: 390,
            height: 120
        )
        XCTAssertNotNil(pillOnly.element("nara-live-activity-pill"))
        XCTAssertNil(pillOnly.element(NaraLiveActivityScrollDock.scrollButtonIdentifier))
        pillOnly.close()

        let both = HostedScreen(
            NaraLiveActivityScrollDock(
                state: activeState,
                isScrolledUp: true,
                onOpenDevices: {},
                onOpenAgents: {},
                onScrollToBottom: {}
            ),
            width: 390,
            height: 120
        )
        XCTAssertNotNil(both.element("nara-live-activity-pill"))
        XCTAssertNotNil(both.element(NaraLiveActivityScrollDock.scrollButtonIdentifier))
        both.close()

        let scrollOnly = HostedScreen(
            NaraLiveActivityScrollDock(
                state: .hidden,
                isScrolledUp: true,
                onOpenDevices: {},
                onOpenAgents: {},
                onScrollToBottom: {}
            ),
            width: 390,
            height: 120
        )
        XCTAssertNil(scrollOnly.element("nara-live-activity-pill"))
        XCTAssertNotNil(scrollOnly.element(NaraLiveActivityScrollDock.scrollButtonIdentifier))
        scrollOnly.close()
    }

    @MainActor
    func testAgentsSheetUsesWorkIdLabelNotBranch() {
        let items = [
            NaraAgentItem(
                id: "item-1",
                title: "하위 작업",
                status: .running,
                providerId: "claude",
                providerName: "Claude",
                branchLabel: "thread-123"
            )
        ]
        let screen = HostedScreen(
            NaraAgentsSheet(items: items, onClose: {}),
            width: 390,
            height: 600
        )
        defer { screen.close() }
        XCTAssertTrue(screen.press("nara-agent-row-item-1"))
        screen.settle()
        let texts = screen.texts()
        XCTAssertTrue(texts.contains("작업 ID"))
        XCTAssertFalse(texts.contains("브랜치"))
    }
}

private final class TrackingLiveSurfaceSocket: LiveSurfaceWebSocketTask, @unchecked Sendable {
    private let onCancel: () -> Void

    init(onCancel: @escaping () -> Void) {
        self.onCancel = onCancel
    }

    func resume() {}
    func send(_ message: URLSessionWebSocketTask.Message) async throws {}
    func receive() async throws -> URLSessionWebSocketTask.Message {
        try await Task.sleep(for: .seconds(5))
        throw CancellationError()
    }
    func cancel(with closeCode: URLSessionWebSocketTask.CloseCode, reason: Data?) {
        onCancel()
    }
}

private final class GatedDeleteLiveSurfaceClient: LiveSurfaceClientProtocol, @unchecked Sendable {
    private let lock = NSLock()
    private var surfaces: [LiveSurfaceSummary]
    private var deleteCalls = 0
    private var ticketCalls = 0
    private var socketCreated = 0
    private var socketCancels = 0
    private var startedIds: Set<String> = []
    private var startedWaiters: [(String?, CheckedContinuation<Void, Never>)] = []
    private var socketWaiters: [(Int, CheckedContinuation<Void, Never>)] = []
    private var releaseGates: [(String, CheckedContinuation<Void, Never>)] = []
    private var releasedIds: Set<String> = []
    private var releaseAll = false

    init(surfaces: [LiveSurfaceSummary]) {
        self.surfaces = surfaces
    }

    var deleteCallCount: Int {
        lock.withLock { deleteCalls }
    }

    var ticketCount: Int {
        lock.withLock { ticketCalls }
    }

    var socketCancelCount: Int {
        lock.withLock { socketCancels }
    }

    func setSurfaces(_ next: [LiveSurfaceSummary]) {
        lock.withLock { surfaces = next }
    }

    func waitUntilDeleteStarted(surfaceId: String? = nil) async {
        let alreadyStarted = lock.withLock {
            if let surfaceId {
                return startedIds.contains(surfaceId)
            }
            return !startedIds.isEmpty
        }
        if alreadyStarted { return }
        await withCheckedContinuation { continuation in
            lock.withLock {
                let ready = surfaceId.map { startedIds.contains($0) } ?? !startedIds.isEmpty
                if ready {
                    continuation.resume()
                } else {
                    startedWaiters.append((surfaceId, continuation))
                }
            }
        }
    }

    func waitUntilSocketCreated(minCount: Int) async {
        let alreadyCreated = lock.withLock { socketCreated >= minCount }
        if alreadyCreated { return }
        await withCheckedContinuation { continuation in
            lock.withLock {
                if socketCreated >= minCount {
                    continuation.resume()
                } else {
                    socketWaiters.append((minCount, continuation))
                }
            }
        }
    }

    func releaseDelete(surfaceId: String? = nil) {
        let gates = lock.withLock { () -> [CheckedContinuation<Void, Never>] in
            if let surfaceId {
                releasedIds.insert(surfaceId)
                let matching = releaseGates.filter { $0.0 == surfaceId }.map(\.1)
                releaseGates.removeAll { $0.0 == surfaceId }
                return matching
            }
            releaseAll = true
            let current = releaseGates.map(\.1)
            releaseGates.removeAll()
            return current
        }
        for gate in gates {
            gate.resume()
        }
    }

    func fetchCapabilities() async throws -> LiveSurfaceCapabilities {
        LiveSurfaceCapabilities(surface: true, android: true, remoteControl: true)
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
        let waiters = lock.withLock { () -> [CheckedContinuation<Void, Never>] in
            deleteCalls += 1
            startedIds.insert(surfaceId)
            let ready = startedWaiters.filter { $0.0 == nil || $0.0 == surfaceId }.map(\.1)
            startedWaiters.removeAll { $0.0 == nil || $0.0 == surfaceId }
            return ready
        }
        for waiter in waiters {
            waiter.resume()
        }
        await withCheckedContinuation { continuation in
            let shouldResume = lock.withLock { () -> Bool in
                if releaseAll || releasedIds.contains(surfaceId) { return true }
                releaseGates.append((surfaceId, continuation))
                return false
            }
            if shouldResume {
                continuation.resume()
            }
        }
        lock.withLock {
            surfaces.removeAll { $0.surfaceId == surfaceId }
        }
    }

    func issueTicket(surfaceId: String) async throws -> LiveSurfaceTicketResponse {
        lock.withLock {
            ticketCalls += 1
        }
        return LiveSurfaceTicketResponse(
            surfaceId: surfaceId,
            ticket: "lst_gated",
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
        let waiters = lock.withLock { () -> [CheckedContinuation<Void, Never>] in
            socketCreated += 1
            let ready = socketWaiters.filter { $0.0 <= socketCreated }.map(\.1)
            socketWaiters.removeAll { $0.0 <= socketCreated }
            return ready
        }
        for waiter in waiters {
            waiter.resume()
        }
        return TrackingLiveSurfaceSocket { [weak self] in
            self?.lock.withLock {
                self?.socketCancels += 1
            }
        }
    }
}
#endif
