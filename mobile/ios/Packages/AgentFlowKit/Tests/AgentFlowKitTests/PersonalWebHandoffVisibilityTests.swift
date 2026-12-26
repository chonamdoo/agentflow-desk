#if os(macOS)
@testable import AgentFlowData
import AgentFlowDesignSystem
import AgentFlowDomain
@testable import AgentFlowFeatures
import AppKit
import SwiftUI
import XCTest

private struct StubCalendarProvider: PersonalCalendarBusyProviding, Sendable {
    func authorizationState() -> PersonalCalendarAuthorizationState { .notDetermined }
    func requestAccess() async -> PersonalCalendarAuthorizationState { .denied }
    func availableCalendars() -> [PersonalCalendarDescriptor] { [] }
    func fetchBusyIntervals(calendarIds: Set<String>, scope: PersonalCalendarBusyScope) throws -> [PersonalBusyInterval] { [] }
}

private struct StubBiometrics: BiometricAuthenticator, Sendable {
    func authenticate(reason: String) async -> Result<Void, DomainError> { .success(()) }
}

private actor StubPersonalDeviceClient: PersonalDeviceClientProtocol {
    var capabilities: PersonalCapabilitiesSnapshot
    var handoffStatus: PersonalWebHandoffStatus
    private(set) var handoffFetchCount = 0

    init(capabilities: PersonalCapabilitiesSnapshot, handoffStatus: PersonalWebHandoffStatus) {
        self.capabilities = capabilities
        self.handoffStatus = handoffStatus
    }

    func fetchOverview(webSessionId: String?) async throws -> PersonalOverviewPayload {
        PersonalOverviewPayload(
            capabilities: capabilities,
            connections: [],
            pendingQueries: [],
            actions: [],
            webHandoffStatus: handoffStatus,
            deviceId: "dev-1"
        )
    }

    func updatePresence(
        online: Bool,
        supportedKinds: [PersonalQueryKind],
        ttlSecs: UInt64
    ) async throws -> PersonalDevicePresenceState {
        PersonalDevicePresenceState(deviceId: "dev-1", online: online, supportedKinds: supportedKinds)
    }

    func fetchPendingQueries() async throws -> (deviceId: String, requests: [PersonalDevicePendingRequest]) {
        ("dev-1", [])
    }

    func respondToQuery(
        request: PersonalDevicePendingRequest,
        decision: PersonalDeviceDecision,
        payload: PersonalDeviceResponsePayload?
    ) async throws -> PersonalDeviceRespondOutcome {
        PersonalDeviceRespondOutcome(recorded: true, requestId: request.requestId, status: decision.rawValue)
    }

    func fetchPersonalActions() async throws -> [PersonalActionRecord] { [] }
    func fetchPersonalAction(actionId: String) async throws -> PersonalActionRecord {
        throw DomainError.serverRefused(code: "not_found", message: "missing")
    }
    func fetchPersonalActionAudit(actionId: String) async throws -> [PersonalActionAuditEntry] { [] }
    func approvePersonalAction(_ action: PersonalActionRecord) async throws -> PersonalActionRecord { action }
    func executePersonalAction(_ action: PersonalActionRecord) async throws -> PersonalActionExecutionOutcome {
        throw DomainError.serverRefused(code: "unsupported", message: "unsupported")
    }
    func reconcilePersonalAction(actionId: String, providerResultId: String?) async throws -> PersonalActionReconciliationOutcome {
        throw DomainError.serverRefused(code: "unsupported", message: "unsupported")
    }
    func rejectPersonalAction(actionId: String, reason: String?) async throws -> PersonalActionRecord {
        throw DomainError.serverRefused(code: "unsupported", message: "unsupported")
    }

    func fetchWebHandoffStatus(
        sessionId: String?,
        capability: PersonalCapabilityState
    ) async throws -> PersonalWebHandoffStatus {
        handoffFetchCount += 1
        return handoffStatus
    }
}

final class PersonalWebHandoffVisibilityTests: XCTestCase {
    @MainActor
    private static func makeStore(
        schemaVerified: Bool,
        webHandoff: PersonalCapabilityState
    ) async -> (PersonalDeviceStore, StubPersonalDeviceClient) {
        let capabilities = PersonalCapabilitiesSnapshot(
            schemaVerified: schemaVerified,
            connectorRead: .available,
            webRead: .available,
            webHandoff: webHandoff,
            deviceQuery: .available,
            assistAction: .available
        )
        let status = PersonalWebHandoffStatus.ownerHostGuidance(capability: webHandoff, webSessionId: "ws-1")
        let client = StubPersonalDeviceClient(capabilities: capabilities, handoffStatus: status)
        let boundary = PersonalDeviceBoundaryKey(
            profileId: "host-1",
            environmentId: nil,
            baseURL: "https://desk.example",
            scope: .standard,
            pairedGeneration: 1,
            requiresRepair: false
        )
        let store = PersonalDeviceStore(
            boundary: boundary,
            client: client,
            calendarProvider: StubCalendarProvider(),
            biometrics: StubBiometrics()
        )
        await store.refreshOverview()
        return (store, client)
    }

    @MainActor
    func testWebHandoffCapabilityGatesFetchAndRefreshButtonVisibility() async {
        let (offStore, offClient) = await Self.makeStore(schemaVerified: true, webHandoff: .unavailable)
        await offStore.refreshWebHandoffStatus(sessionId: "ws-1")
        let offFetchCount = await offClient.handoffFetchCount
        XCTAssertEqual(offFetchCount, 0)
        let offScreen = HostedScreen(PersonalDeviceHubView(store: offStore), width: 320, height: 1400)
        XCTAssertNil(offScreen.element("personal-web-handoff-refresh"))
        offScreen.close()

        let (unverifiedStore, unverifiedClient) = await Self.makeStore(schemaVerified: false, webHandoff: .available)
        await unverifiedStore.refreshWebHandoffStatus(sessionId: "ws-1")
        let unverifiedFetchCount = await unverifiedClient.handoffFetchCount
        XCTAssertEqual(unverifiedFetchCount, 0)
        let unverifiedScreen = HostedScreen(PersonalDeviceHubView(store: unverifiedStore), width: 320, height: 1400)
        XCTAssertNil(unverifiedScreen.element("personal-web-handoff-refresh"))
        unverifiedScreen.close()

        let (onStore, onClient) = await Self.makeStore(schemaVerified: true, webHandoff: .available)
        await onStore.refreshWebHandoffStatus(sessionId: "ws-1")
        let onFetchCount = await onClient.handoffFetchCount
        XCTAssertEqual(onFetchCount, 1)
        let onScreen = HostedScreen(PersonalDeviceHubView(store: onStore), width: 320, height: 1400)
        XCTAssertNotNil(onScreen.element("personal-web-handoff-refresh"))
        onScreen.close()
    }

    @MainActor
    func testCaptureWebHandoffVisibilityIfRequested() async throws {
        guard let outputDir = ProcessInfo.processInfo.environment["AF_CAPTURE_WEB_HANDOFF_DIR"],
              !outputDir.isEmpty else {
            return
        }
        let dirURL = URL(fileURLWithPath: outputDir, isDirectory: true)
        try FileManager.default.createDirectory(at: dirURL, withIntermediateDirectories: true)

        let (offStore, _) = await Self.makeStore(schemaVerified: true, webHandoff: .unavailable)
        let (onStore, _) = await Self.makeStore(schemaVerified: true, webHandoff: .available)

        for (label, store) in [("off", offStore), ("on", onStore)] {
            for (schemeName, scheme) in [("light", ColorScheme.light), ("dark", ColorScheme.dark)] {
                let view = PersonalDeviceHubView(store: store)
                    .frame(width: 320, height: 1200)
                    .environment(\.colorScheme, scheme)
                let hosting = NSHostingView(rootView: view)
                hosting.appearance = NSAppearance(named: scheme == .dark ? .darkAqua : .aqua)
                hosting.frame = NSRect(x: 0, y: 0, width: 320, height: 1200)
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
                try png.write(to: dirURL.appendingPathComponent("web-handoff-\(label)-\(schemeName)-320.png"))
            }
        }
    }
}
#endif
