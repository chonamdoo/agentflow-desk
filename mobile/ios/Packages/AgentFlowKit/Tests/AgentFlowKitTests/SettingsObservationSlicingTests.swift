@testable import AgentFlowData
@testable import AgentFlowDesignSystem
@testable import AgentFlowDomain
@testable import AgentFlowFeatures
import Foundation
import SwiftUI
import XCTest
#if os(macOS)
import AppKit
#endif

private final class SettingsBodyEvalCounter: @unchecked Sendable {
    private let lock = NSLock()
    private var counts: [String: Int] = [:]

    func record(_ key: String) {
        lock.lock()
        counts[key, default: 0] += 1
        lock.unlock()
    }

    func value(for key: String) -> Int {
        lock.lock()
        defer { lock.unlock() }
        return counts[key, default: 0]
    }

    func snapshot() -> [String: Int] {
        lock.lock()
        defer { lock.unlock() }
        return counts
    }
}

private final class StubAccountFailoverRepo: AccountFailoverRepository, @unchecked Sendable {
    func load() async throws -> AccountFailoverSnapshot {
        AccountFailoverSnapshot(
            policies: [
                .claude: ProviderFailoverPolicyData(autoSwitchOnLimit: false, backupAccountIds: ["acc-c1"]),
                .codex: ProviderFailoverPolicyData(autoSwitchOnLimit: false, backupAccountIds: ["acc-x1"]),
            ],
            accounts: [
                ProviderAccountItem(id: "acc-c1", provider: .claude, label: "Claude 1", authMode: "subscription_cli", enabled: true, priority: 0),
                ProviderAccountItem(id: "acc-x1", provider: .codex, label: "Codex 1", authMode: "subscription_cli", enabled: true, priority: 0),
            ]
        )
    }

    func patchPolicy(
        provider: AccountFailoverProvider,
        autoSwitchOnLimit: Bool?,
        backupAccountIds: [String]?
    ) async throws -> [AccountFailoverProvider: ProviderFailoverPolicyData] {
        [
            provider: ProviderFailoverPolicyData(
                autoSwitchOnLimit: autoSwitchOnLimit ?? false,
                backupAccountIds: backupAccountIds ?? []
            )
        ]
    }
}

final class SettingsObservationSlicingTests: XCTestCase {
    @MainActor
    private func makeStores() throws -> (ConnectionStore, BotsStore, AccountFailoverStore) {
        let profile = RemoteHostProfile(
            id: "desk-1",
            label: "Mac Studio",
            baseURL: try XCTUnwrap(URL(string: "https://desk.tail.ts.net")),
            scope: .standard,
            transport: .tailscaleMagicDNS
        )
        let devices = [
            PairedDevice(id: "dev-1", label: "iPhone 18 Pro", lastSeenAt: nil, isCurrent: true, scope: "mobile:standard", biometricKeyRegistered: true),
            PairedDevice(id: "dev-2", label: "iPad Pro", lastSeenAt: nil, isCurrent: false, scope: "mobile:readonly", biometricKeyRegistered: false),
        ]
        let initialConnectionState = ConnectionState(
            profiles: [profile],
            activeProfileId: profile.id,
            health: ServerHealth(ok: false, name: "Desk", version: "0.7.12", uptimeSec: 12),
            isCheckingHealth: false,
            devices: devices,
            serverPush: ServerPushStatus(apns: true, fcm: false),
            pushRegistration: .registered
        )
        let connection = ConnectionStore(initialState: initialConnectionState, reducer: ConnectionReducer()) { _, _ in }

        let initialInstalls = [
            McpInstallSummary(installId: "mcp-1", titleKo: "GitHub MCP", transport: "stdio", riskTier: "low", pinnedVersion: "1.0.0", enabled: true, targetBotIds: ["b1"], lastTestOk: true, lastToolCount: 5),
            McpInstallSummary(installId: "mcp-2", titleKo: "Slack MCP", transport: "http", riskTier: "medium", pinnedVersion: "2.1.0", enabled: true, targetBotIds: ["b1"], lastTestOk: false, lastToolCount: 0),
        ]
        let initialConnectors = [
            ConnectorHealthSummary(id: "conn-1", kind: "slack", label: "Slack Work", transportMode: "socket", state: "connected", hasCredentials: true, accountLabel: "@team", boundBotCount: 2),
            ConnectorHealthSummary(id: "conn-2", kind: "telegram", label: "Telegram Ops", transportMode: "polling", state: "disconnected", hasCredentials: true, accountLabel: "@ops", boundBotCount: 1),
        ]
        let bots = BotsStore(
            initialState: BotsState(mcpInstalls: initialInstalls, connectors: initialConnectors),
            reducer: BotsReducer()
        ) { _, _ in }

        let accountFailover = AppStores.makeAccountFailoverStore(accountFailoverRepo: StubAccountFailoverRepo())
        return (connection, bots, accountFailover)
    }

    #if os(macOS)
    @MainActor
    private func pumpRunLoop(controller: NSHostingController<some View>, window: NSWindow) {
        for _ in 0..<3 {
            RunLoop.main.run(until: Date().addingTimeInterval(0.03))
            window.layoutIfNeeded()
            controller.view.layoutSubtreeIfNeeded()
        }
    }
    #endif

    @MainActor
    func testSettingsBodyEvaluationsIsolateConnectionDevicesMcpConnectorsAndFailover() throws {
        #if os(macOS)
        let (connection, bots, accountFailover) = try makeStores()
        let counter = SettingsBodyEvalCounter()
        let settingsObserver = SettingsBodyObserver { key in
            counter.record(key)
        }
        let failoverObserver = AccountFailoverBodyObserver { key in
            counter.record("failover:\(key)")
        }

        let rootView = SettingsView(
            connection: connection,
            bots: bots,
            accountFailover: accountFailover,
            onOpenQa: {},
            onOpenHealthStudio: {},
            onOpenUsage: {},
            onOpenIncidents: {},
            onOpenCapabilities: {},
            onOpenResultCodes: {},
            onOpenDesignReference: { _ in },
            onPair: {}
        )
        .environment(\.settingsBodyObserver, settingsObserver)
        .environment(\.accountFailoverBodyObserver, failoverObserver)
        .frame(width: 390)

        let controller = NSHostingController(rootView: rootView)
        let window = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 390, height: 1800),
            styleMask: [.titled],
            backing: .buffered,
            defer: false
        )
        window.isReleasedWhenClosed = false
        window.contentViewController = controller
        window.makeKeyAndOrderFront(nil)
        controller.view.frame = NSRect(x: 0, y: 0, width: 390, height: 1800)
        window.layoutIfNeeded()
        window.displayIfNeeded()
        pumpRunLoop(controller: controller, window: window)

        let baseline = counter.snapshot()
        XCTAssertEqual(baseline["settings-root"], 1)
        XCTAssertGreaterThanOrEqual(baseline["this-device", default: 0], 1)
        XCTAssertEqual(baseline["connection"], 1)
        XCTAssertEqual(baseline["device-list"], 1)
        XCTAssertEqual(baseline["device-row:dev-1"], 1)
        XCTAssertEqual(baseline["device-row:dev-2"], 1)
        XCTAssertEqual(baseline["browse"], 1)
        XCTAssertEqual(baseline["mcp-section"], 1)
        XCTAssertEqual(baseline["mcp-row:mcp-1"], 1)
        XCTAssertEqual(baseline["mcp-row:mcp-2"], 1)
        XCTAssertEqual(baseline["connectors-section"], 1)
        XCTAssertEqual(baseline["connector-row:conn-1"], 1)
        XCTAssertEqual(baseline["connector-row:conn-2"], 1)
        XCTAssertEqual(baseline["desktop-only"], 1)
        XCTAssertEqual(baseline["diagnostics"], 1)
        XCTAssertEqual(baseline["about"], 1)

        connection.send(.healthChecked(ServerHealth(ok: true, name: "Desk", version: "0.7.12", uptimeSec: 30)))
        pumpRunLoop(controller: controller, window: window)
        let afterHealth = counter.snapshot()
        XCTAssertGreaterThan(afterHealth["connection", default: 0], baseline["connection", default: 0])
        XCTAssertEqual(afterHealth["settings-root"], baseline["settings-root"])
        XCTAssertEqual(afterHealth["this-device"], baseline["this-device"])
        XCTAssertEqual(afterHealth["device-list"], baseline["device-list"])
        XCTAssertEqual(afterHealth["device-row:dev-1"], baseline["device-row:dev-1"])
        XCTAssertEqual(afterHealth["device-row:dev-2"], baseline["device-row:dev-2"])
        XCTAssertEqual(afterHealth["mcp-section"], baseline["mcp-section"])
        XCTAssertEqual(afterHealth["mcp-row:mcp-1"], baseline["mcp-row:mcp-1"])
        XCTAssertEqual(afterHealth["mcp-row:mcp-2"], baseline["mcp-row:mcp-2"])
        XCTAssertEqual(afterHealth["connectors-section"], baseline["connectors-section"])
        XCTAssertEqual(afterHealth["connector-row:conn-1"], baseline["connector-row:conn-1"])
        XCTAssertEqual(afterHealth["connector-row:conn-2"], baseline["connector-row:conn-2"])
        XCTAssertEqual(afterHealth["diagnostics"], baseline["diagnostics"])
        XCTAssertEqual(afterHealth["browse"], baseline["browse"])
        XCTAssertEqual(afterHealth["desktop-only"], baseline["desktop-only"])
        XCTAssertEqual(afterHealth["about"], baseline["about"])
        XCTAssertEqual(afterHealth["failover:header"], baseline["failover:header"])
        XCTAssertEqual(afterHealth["failover:provider:claude"], baseline["failover:provider:claude"])
        XCTAssertEqual(afterHealth["failover:provider:codex"], baseline["failover:provider:codex"])

        let updatedDevices = DeviceDirectory(
            devices: [
                PairedDevice(id: "dev-1", label: "iPhone 18 Pro", lastSeenAt: nil, isCurrent: true, scope: "mobile:standard", biometricKeyRegistered: true),
                PairedDevice(id: "dev-2", label: "iPad Pro M4", lastSeenAt: nil, isCurrent: false, scope: "mobile:readonly", biometricKeyRegistered: false),
            ],
            push: ServerPushStatus(apns: true, fcm: false)
        )
        connection.send(.devicesLoaded(updatedDevices))
        pumpRunLoop(controller: controller, window: window)
        let afterDevices = counter.snapshot()
        XCTAssertGreaterThan(afterDevices["device-list", default: 0], afterHealth["device-list", default: 0])
        XCTAssertGreaterThan(afterDevices["device-row:dev-2", default: 0], afterHealth["device-row:dev-2", default: 0])
        XCTAssertEqual(afterDevices["device-row:dev-1"], afterHealth["device-row:dev-1"])
        XCTAssertEqual(afterDevices["settings-root"], afterHealth["settings-root"])
        XCTAssertEqual(afterDevices["this-device"], afterHealth["this-device"])
        XCTAssertEqual(afterDevices["connection"], afterHealth["connection"])
        XCTAssertEqual(afterDevices["mcp-section"], afterHealth["mcp-section"])
        XCTAssertEqual(afterDevices["mcp-row:mcp-1"], afterHealth["mcp-row:mcp-1"])
        XCTAssertEqual(afterDevices["mcp-row:mcp-2"], afterHealth["mcp-row:mcp-2"])
        XCTAssertEqual(afterDevices["connectors-section"], afterHealth["connectors-section"])
        XCTAssertEqual(afterDevices["connector-row:conn-1"], afterHealth["connector-row:conn-1"])
        XCTAssertEqual(afterDevices["connector-row:conn-2"], afterHealth["connector-row:conn-2"])
        XCTAssertEqual(afterDevices["diagnostics"], afterHealth["diagnostics"])
        XCTAssertEqual(afterDevices["failover:provider:claude"], afterHealth["failover:provider:claude"])
        XCTAssertEqual(afterDevices["failover:provider:codex"], afterHealth["failover:provider:codex"])

        let updatedInstalls = [
            McpInstallSummary(installId: "mcp-1", titleKo: "GitHub MCP", transport: "stdio", riskTier: "low", pinnedVersion: "1.0.0", enabled: true, targetBotIds: ["b1"], lastTestOk: true, lastToolCount: 5),
            McpInstallSummary(installId: "mcp-2", titleKo: "Slack MCP", transport: "http", riskTier: "medium", pinnedVersion: "2.2.0", enabled: true, targetBotIds: ["b1"], lastTestOk: true, lastToolCount: 9),
        ]
        bots.send(.mcpInstallsLoaded(updatedInstalls))
        pumpRunLoop(controller: controller, window: window)
        let afterMcp = counter.snapshot()
        XCTAssertGreaterThan(afterMcp["mcp-section", default: 0], afterDevices["mcp-section", default: 0])
        XCTAssertGreaterThan(afterMcp["mcp-row:mcp-2", default: 0], afterDevices["mcp-row:mcp-2", default: 0])
        XCTAssertEqual(afterMcp["mcp-row:mcp-1"], afterDevices["mcp-row:mcp-1"])
        XCTAssertEqual(afterMcp["settings-root"], afterDevices["settings-root"])
        XCTAssertEqual(afterMcp["connection"], afterDevices["connection"])
        XCTAssertEqual(afterMcp["device-list"], afterDevices["device-list"])
        XCTAssertEqual(afterMcp["device-row:dev-1"], afterDevices["device-row:dev-1"])
        XCTAssertEqual(afterMcp["device-row:dev-2"], afterDevices["device-row:dev-2"])
        XCTAssertEqual(afterMcp["connectors-section"], afterDevices["connectors-section"])
        XCTAssertEqual(afterMcp["connector-row:conn-1"], afterDevices["connector-row:conn-1"])
        XCTAssertEqual(afterMcp["connector-row:conn-2"], afterDevices["connector-row:conn-2"])
        XCTAssertEqual(afterMcp["diagnostics"], afterDevices["diagnostics"])

        let updatedConnectors = [
            ConnectorHealthSummary(id: "conn-1", kind: "slack", label: "Slack Work", transportMode: "socket", state: "connected", hasCredentials: true, accountLabel: "@team", boundBotCount: 2),
            ConnectorHealthSummary(id: "conn-2", kind: "telegram", label: "Telegram Ops", transportMode: "polling", state: "connected", hasCredentials: true, accountLabel: "@ops", boundBotCount: 3),
        ]
        bots.send(.connectorsLoaded(updatedConnectors))
        pumpRunLoop(controller: controller, window: window)
        let afterConnectors = counter.snapshot()
        XCTAssertGreaterThan(afterConnectors["connectors-section", default: 0], afterMcp["connectors-section", default: 0])
        XCTAssertGreaterThan(afterConnectors["connector-row:conn-2", default: 0], afterMcp["connector-row:conn-2", default: 0])
        XCTAssertEqual(afterConnectors["connector-row:conn-1"], afterMcp["connector-row:conn-1"])
        XCTAssertEqual(afterConnectors["settings-root"], afterMcp["settings-root"])
        XCTAssertEqual(afterConnectors["connection"], afterMcp["connection"])
        XCTAssertEqual(afterConnectors["device-list"], afterMcp["device-list"])
        XCTAssertEqual(afterConnectors["device-row:dev-1"], afterMcp["device-row:dev-1"])
        XCTAssertEqual(afterConnectors["device-row:dev-2"], afterMcp["device-row:dev-2"])
        XCTAssertEqual(afterConnectors["mcp-section"], afterMcp["mcp-section"])
        XCTAssertEqual(afterConnectors["mcp-row:mcp-1"], afterMcp["mcp-row:mcp-1"])
        XCTAssertEqual(afterConnectors["mcp-row:mcp-2"], afterMcp["mcp-row:mcp-2"])
        XCTAssertEqual(afterConnectors["diagnostics"], afterMcp["diagnostics"])

        bots.send(.loaded([
            BotSummary(
                id: "b1",
                slug: "coder",
                displayName: "개발 봇",
                role: "developer",
                state: .working,
                cardState: .working,
                autonomyLevel: 1,
                policyEpoch: 1,
                pendingApprovals: 0
            )
        ]))
        connection.send(.updatePairingInput("agentflow://pair?host=example.ts.net"))
        pumpRunLoop(controller: controller, window: window)
        let afterUnrelated = counter.snapshot()
        XCTAssertEqual(afterUnrelated, afterConnectors)

        accountFailover.send(.setAutoSwitch(provider: .codex, enabled: true))
        pumpRunLoop(controller: controller, window: window)
        let afterFailover = counter.snapshot()
        XCTAssertGreaterThan(afterFailover["failover:provider:codex", default: 0], afterUnrelated["failover:provider:codex", default: 0])
        XCTAssertEqual(afterFailover["failover:header"], afterUnrelated["failover:header"])
        XCTAssertEqual(afterFailover["failover:provider:claude"], afterUnrelated["failover:provider:claude"])
        XCTAssertEqual(afterFailover["settings-root"], afterUnrelated["settings-root"])
        XCTAssertEqual(afterFailover["connection"], afterUnrelated["connection"])
        XCTAssertEqual(afterFailover["device-list"], afterUnrelated["device-list"])
        XCTAssertEqual(afterFailover["mcp-section"], afterUnrelated["mcp-section"])
        XCTAssertEqual(afterFailover["connectors-section"], afterUnrelated["connectors-section"])
        XCTAssertEqual(afterFailover["diagnostics"], afterUnrelated["diagnostics"])

        window.close()
        #endif
    }

    @MainActor
    func testStandaloneDeviceListSectionIsolatesUnrelatedConnectionChanges() throws {
        #if os(macOS)
        let (connection, _, _) = try makeStores()
        let counter = SettingsBodyEvalCounter()
        let observer = SettingsBodyObserver { key in
            counter.record(key)
        }
        let view = DeviceListSection(connection: connection)
            .environment(\.settingsBodyObserver, observer)
            .frame(width: 375)
        let controller = NSHostingController(rootView: view)
        let window = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 375, height: 600),
            styleMask: [.titled],
            backing: .buffered,
            defer: false
        )
        window.isReleasedWhenClosed = false
        window.contentViewController = controller
        window.makeKeyAndOrderFront(nil)
        controller.view.frame = NSRect(x: 0, y: 0, width: 375, height: 600)
        window.layoutIfNeeded()
        window.displayIfNeeded()
        pumpRunLoop(controller: controller, window: window)

        let baselineList = counter.value(for: "device-list")
        let baselineDev1 = counter.value(for: "device-row:dev-1")
        let baselineDev2 = counter.value(for: "device-row:dev-2")
        XCTAssertEqual(baselineList, 1)
        XCTAssertEqual(baselineDev1, 1)
        XCTAssertEqual(baselineDev2, 1)

        connection.send(.healthChecked(ServerHealth(ok: true, name: "Desk", version: "0.7.12", uptimeSec: 99)))
        connection.send(.updatePairingInput("ignored"))
        pumpRunLoop(controller: controller, window: window)

        XCTAssertEqual(counter.value(for: "device-list"), baselineList)
        XCTAssertEqual(counter.value(for: "device-row:dev-1"), baselineDev1)
        XCTAssertEqual(counter.value(for: "device-row:dev-2"), baselineDev2)

        connection.send(.devicesLoaded(DeviceDirectory(
            devices: [
                PairedDevice(id: "dev-1", label: "iPhone 18 Pro", lastSeenAt: nil, isCurrent: true, scope: "mobile:standard", biometricKeyRegistered: true),
                PairedDevice(id: "dev-2", label: "iPad Pro Renamed", lastSeenAt: nil, isCurrent: false, scope: "mobile:readonly", biometricKeyRegistered: false),
            ],
            push: ServerPushStatus(apns: true, fcm: false)
        )))
        pumpRunLoop(controller: controller, window: window)

        XCTAssertEqual(counter.value(for: "device-list"), baselineList + 1)
        XCTAssertEqual(counter.value(for: "device-row:dev-1"), baselineDev1)
        XCTAssertEqual(counter.value(for: "device-row:dev-2"), baselineDev2 + 1)

        window.close()
        #endif
    }

    @MainActor
    func testSettingsViewRendersInDarkAndLightModeAndSlicesAreEquatable() throws {
        #if os(macOS)
        let (connection, bots, accountFailover) = try makeStores()
        for scheme in [ColorScheme.light, ColorScheme.dark] {
            let rootView = SettingsView(
                connection: connection,
                bots: bots,
                accountFailover: accountFailover,
                onOpenQa: {},
                onOpenHealthStudio: {},
                onOpenUsage: {},
                onOpenIncidents: {},
                onOpenCapabilities: {},
                onOpenResultCodes: {},
                onOpenDesignReference: { _ in },
                onPair: {}
            )
            .environment(\.colorScheme, scheme)
            .frame(width: 390)
            let controller = NSHostingController(rootView: rootView)
            let size = controller.sizeThatFits(in: CGSize(width: 390, height: 1400))
            XCTAssertGreaterThan(size.height, 400)
            XCTAssertLessThanOrEqual(size.width, 390.5)
        }
        #endif
        let connSliceA = SettingsConnectionSlice(state: ConnectionState())
        let connSliceB = SettingsConnectionSlice(state: ConnectionState(pairingInput: "changed"))
        XCTAssertEqual(connSliceA, connSliceB)

        let diagSliceA = SettingsDiagnosticsSlice(state: ConnectionState())
        let diagSliceB = SettingsDiagnosticsSlice(state: ConnectionState(isCheckingHealth: true))
        XCTAssertEqual(diagSliceA, diagSliceB)
    }
}
