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
            ],
            providers: knownProviders
        )
    }

    func patchPolicy(
        provider: ProviderId,
        autoSwitchOnLimit: Bool?,
        backupAccountIds: [String]?
    ) async throws -> [ProviderId: ProviderFailoverPolicyData] {
        [
            provider: ProviderFailoverPolicyData(
                autoSwitchOnLimit: autoSwitchOnLimit ?? false,
                backupAccountIds: backupAccountIds ?? []
            )
        ]
    }
}

#if os(macOS)
@MainActor
@Observable
private final class SettingsHostModel {
    var connection: ConnectionStore
    var accountFailover: AccountFailoverStore
    var onPair: () -> Void
    var onOpenUsage: () -> Void
    var onOpenResultCodes: () -> Void

    init(
        connection: ConnectionStore,
        accountFailover: AccountFailoverStore,
        onPair: @escaping () -> Void,
        onOpenUsage: @escaping () -> Void,
        onOpenResultCodes: @escaping () -> Void
    ) {
        self.connection = connection
        self.accountFailover = accountFailover
        self.onPair = onPair
        self.onOpenUsage = onOpenUsage
        self.onOpenResultCodes = onOpenResultCodes
    }
}

private struct SettingsHostView: View {
    let model: SettingsHostModel
    let bots: BotsStore

    var body: some View {
        SettingsView(
            connection: model.connection,
            bots: bots,
            accountFailover: model.accountFailover,
            onOpenUsage: model.onOpenUsage,
            onOpenIncidents: {},
            onOpenCapabilities: {},
            onOpenResultCodes: model.onOpenResultCodes,
            onOpenDesignReference: { _ in },
            onPair: model.onPair
        )
    }
}
#endif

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

    #if os(macOS)
    @MainActor
    func testConnectedAccountHeaderAppearsOnceAndStaysOutOfUpdates() throws {
        let (connection, bots, failover) = try makeStores()
        let settings = SettingsView(
            connection: connection,
            bots: bots,
            accountFailover: failover,
            onOpenUsage: {},
            onOpenIncidents: {},
            onOpenCapabilities: {},
            onOpenResultCodes: {},
            onOpenDesignReference: { _ in },
            onPair: {}
        )
        let suite = UUID().uuidString
        let defaults = try XCTUnwrap(UserDefaults(suiteName: suite))
        defer { defaults.removePersistentDomain(forName: suite) }
        func headerEvaluations(tab: String, focused: Bool) -> Int {
            defaults.set(tab, forKey: "desk.accountsSubTab")
            let page = focused ? settings.focused(
                on: .accounts,
                router: AppRouter(),
                images: ImagePreferences(outcome: nil, retry: {})
            ) : settings
            let counter = SettingsBodyEvalCounter()
            let view = page
                .defaultAppStorage(defaults)
                .environment(\.accountFailoverBodyObserver, AccountFailoverBodyObserver { counter.record($0) })
                .frame(width: 390, height: 2600)
            let host = NSHostingController(rootView: view)
            host.view.frame = NSRect(x: 0, y: 0, width: 390, height: 2600)
            let window = NSWindow(contentRect: host.view.frame, styleMask: [.borderless], backing: .buffered, defer: false)
            window.isReleasedWhenClosed = false
            window.contentViewController = host
            defer { window.close() }
            pumpRunLoop(controller: host, window: window)
            failover.send(.load)
            pumpRunLoop(controller: host, window: window)
            return counter.value(for: "header")
        }
        for _ in 0..<20 where headerEvaluations(tab: "accounts", focused: true) != 1 {
            RunLoop.main.run(until: Date().addingTimeInterval(0.1))
        }
        for tab in ["accounts", "cli-updates"] {
            for focused in [true, false] {
                let expected = focused && tab == "cli-updates" ? 0 : 1
                XCTAssertEqual(headerEvaluations(tab: tab, focused: focused), expected, "tab=\(tab), focused=\(focused)")
            }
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

        accountFailover.send(.loaded(AccountFailoverSnapshot(
            policies: [:],
            accounts: [
                ProviderAccountItem(id: "acc-c1", provider: .claude, label: "Claude 1", authMode: "subscription_cli", enabled: true, priority: 0),
                ProviderAccountItem(id: "acc-x1", provider: .codex, label: "Codex 1", authMode: "subscription_cli", enabled: true, priority: 0, displayAlias: "노을"),
            ],
            allowConversationAccountSwitch: false,
            providers: knownProviders
        ), generation: accountFailover.state.loadGeneration, startEpoch: accountFailover.state.policyEpoch))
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
    func testBotSettingsFillTheAvailableColumnInBothThemes() throws {
        let (connection, _, _) = try makeStores()
        let controls = PreferenceControls(
            page: .bots,
            connection: connection,
            failover: nil,
            router: AppRouter(),
            images: ImagePreferences(outcome: nil, retry: {}),
            onSelectPage: nil
        )
        for scheme in [ColorScheme.light, ColorScheme.dark] {
            let content = VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
                controls
            }
            .environment(\.colorScheme, scheme)
            .padding(.horizontal, AgentFlowSpace.u4)
            let renderer = ImageRenderer(content: content)
            for width in [320, 390] {
                renderer.proposedSize = ProposedViewSize(width: CGFloat(width), height: nil)
                let image = try XCTUnwrap(renderer.cgImage)
                XCTAssertEqual(image.width, width)
                XCTAssertEqual(try botButtonRowsAtTrailingEdge(image), [0, 1, 2], "\(scheme) \(width)pt")
            }
        }
    }

    private func botButtonRowsAtTrailingEdge(_ image: CGImage) throws -> [Int] {
        let rightEdge = image.width - Int(AgentFlowSpace.u4) - 1
        var pixels = [UInt8](repeating: 0, count: image.height * 4)
        try pixels.withUnsafeMutableBytes { bytes in
            let context = try XCTUnwrap(CGContext(
                data: bytes.baseAddress,
                width: 1,
                height: image.height,
                bitsPerComponent: 8,
                bytesPerRow: 4,
                space: CGColorSpaceCreateDeviceRGB(),
                bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue
            ))
            context.draw(image, in: CGRect(x: -rightEdge, y: 0, width: image.width, height: image.height))
        }
        let opaque = stride(from: 3, to: pixels.count, by: 4).map { pixels[$0] > 128 }
        let buttons = opaque.split(separator: false).filter { $0.count >= Int(AgentFlowSpace.u2) }
        return buttons.map { span in
            let center = (span.startIndex + span.endIndex) / 2
            return center * 3 / image.height
        }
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

    @MainActor
    func testHiddenGatesDoNotInjectPhantomVStackSpacingWhenDisconnectedOrMcpEmpty() throws {
        #if os(macOS)
        let disconnected = ConnectionStore(initialState: ConnectionState(), reducer: ConnectionReducer()) { _, _ in }
        let emptyBots = BotsStore(initialState: BotsState(), reducer: BotsReducer()) { _, _ in }
        let failover = AppStores.makeAccountFailoverStore(accountFailoverRepo: StubAccountFailoverRepo())

        let baselineVStack = VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
            Color.clear.frame(height: 20)
            Color.clear.frame(height: 20)
        }
        .frame(width: 390)
        let gatedVStack = VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
            Color.clear.frame(height: 20)
            SettingsDeviceListGate(connection: disconnected)
            SettingsDisconnectGate(connection: disconnected)
            SettingsAccountFailoverGate(connection: disconnected, accountFailover: failover)
            SettingsMcpContainer(bots: emptyBots, fallbackInstalls: [])
            Color.clear.frame(height: 20)
        }
        .frame(width: 390)

        let baselineSize = NSHostingController(rootView: baselineVStack)
            .sizeThatFits(in: CGSize(width: 390, height: 400))
        let gatedSize = NSHostingController(rootView: gatedVStack)
            .sizeThatFits(in: CGSize(width: 390, height: 400))
        XCTAssertEqual(baselineSize.height, 52, accuracy: 0.5)
        XCTAssertEqual(gatedSize.height, baselineSize.height, accuracy: 0.5)

        let settingsWithoutFailover = SettingsView(
            connection: disconnected,
            bots: emptyBots,
            accountFailover: nil,
            onOpenUsage: {},
            onOpenIncidents: {},
            onOpenCapabilities: {},
            onOpenResultCodes: {},
            onOpenDesignReference: { _ in },
            onPair: {}
        )
        .frame(width: 390)
        let settingsWithFailover = SettingsView(
            connection: disconnected,
            bots: emptyBots,
            accountFailover: failover,
            onOpenUsage: {},
            onOpenIncidents: {},
            onOpenCapabilities: {},
            onOpenResultCodes: {},
            onOpenDesignReference: { _ in },
            onPair: {}
        )
        .frame(width: 390)

        let sizeWithout = NSHostingController(rootView: settingsWithoutFailover)
            .sizeThatFits(in: CGSize(width: 390, height: 1400))
        let sizeWith = NSHostingController(rootView: settingsWithFailover)
            .sizeThatFits(in: CGSize(width: 390, height: 1400))
        XCTAssertEqual(sizeWith.height, sizeWithout.height, accuracy: 0.5)
        #endif
    }

    @MainActor
    func testSettingsEquatableWrappersTrackStoreIdentityAndDispatchLatestClosures() throws {
        #if os(macOS)
        final class ActionBox: @unchecked Sendable {
            var actions: [String: @MainActor () -> Void] = [:]
        }

        var invocations: [String] = []
        let disconnectedConn = ConnectionStore(initialState: ConnectionState(), reducer: ConnectionReducer()) { _, _ in }
        let failoverA = AppStores.makeAccountFailoverStore(accountFailoverRepo: StubAccountFailoverRepo())
        let bots = BotsStore(initialState: BotsState(), reducer: BotsReducer()) { _, _ in }

        let model = SettingsHostModel(
            connection: disconnectedConn,
            accountFailover: failoverA,
            onPair: { invocations.append("pair-v1") },
            onOpenUsage: { invocations.append("usage-v1") },
            onOpenResultCodes: { invocations.append("codes-v1") }
        )

        let counter = SettingsBodyEvalCounter()
        let actionBox = ActionBox()
        let settingsObserver = SettingsBodyObserver(
            onEvaluate: { counter.record($0) },
            onCaptureAction: { key, fn in
                DispatchQueue.main.async {
                    actionBox.actions[key] = fn
                }
            }
        )
        let failoverObserver = AccountFailoverBodyObserver { counter.record("failover:\($0)") }
        let rootView = SettingsHostView(model: model, bots: bots)
            .environment(\.settingsBodyObserver, settingsObserver)
            .environment(\.accountFailoverBodyObserver, failoverObserver)
            .frame(width: 390)

        let controller = NSHostingController(rootView: rootView)
        let window = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 390, height: 1400),
            styleMask: [.titled],
            backing: .buffered,
            defer: false
        )
        window.isReleasedWhenClosed = false
        window.contentViewController = controller
        window.makeKeyAndOrderFront(nil)
        controller.view.frame = NSRect(x: 0, y: 0, width: 390, height: 1400)
        window.layoutIfNeeded()
        window.displayIfNeeded()
        pumpRunLoop(controller: controller, window: window)

        let baseline = counter.snapshot()
        let pairV1 = try XCTUnwrap(actionBox.actions["pair"])
        let usageV1 = try XCTUnwrap(actionBox.actions["usage"])
        let codesV1 = try XCTUnwrap(actionBox.actions["result-codes"])

        model.onPair = { invocations.append("pair-v2") }
        model.onOpenUsage = { invocations.append("usage-v2") }
        model.onOpenResultCodes = { invocations.append("codes-v2") }
        pumpRunLoop(controller: controller, window: window)

        let afterClosureUpdate = counter.snapshot()
        XCTAssertEqual(afterClosureUpdate["connection"], baseline["connection"])
        XCTAssertEqual(afterClosureUpdate["browse"], baseline["browse"])
        XCTAssertEqual(afterClosureUpdate["diagnostics"], baseline["diagnostics"])

        pairV1()
        usageV1()
        codesV1()
        XCTAssertEqual(invocations, ["pair-v2", "usage-v2", "codes-v2"])

        let (connectedA, _, _) = try makeStores()
        model.connection = connectedA
        pumpRunLoop(controller: controller, window: window)
        let afterConnectA = counter.snapshot()
        XCTAssertEqual(afterConnectA["device-list"], 1)
        XCTAssertEqual(afterConnectA["failover:header"], 1)

        let (connectedB, _, failoverB) = try makeStores()
        model.connection = connectedB
        model.accountFailover = failoverB
        pumpRunLoop(controller: controller, window: window)
        let beforeNewStoreMutation = counter.snapshot()

        connectedA.send(.devicesLoaded(DeviceDirectory(
            devices: [PairedDevice(id: "dev-stale", label: "Stale", lastSeenAt: nil, isCurrent: true, scope: "mobile:standard", biometricKeyRegistered: true)],
            push: ServerPushStatus(apns: false, fcm: false)
        )))
        failoverA.send(.loaded(AccountFailoverSnapshot(
            policies: [:],
            accounts: [ProviderAccountItem(id: "acc-c1", provider: .claude, label: "Claude", authMode: "subscription_cli", enabled: true, priority: 0, displayAlias: "아침")],
            allowConversationAccountSwitch: false,
            providers: knownProviders
        ), generation: failoverA.state.loadGeneration, startEpoch: failoverA.state.policyEpoch))
        pumpRunLoop(controller: controller, window: window)
        XCTAssertEqual(counter.value(for: "device-list"), beforeNewStoreMutation["device-list"])
        XCTAssertEqual(counter.value(for: "failover:provider:claude"), beforeNewStoreMutation["failover:provider:claude"])

        connectedB.send(.devicesLoaded(DeviceDirectory(
            devices: [PairedDevice(id: "dev-new", label: "New Store Device", lastSeenAt: nil, isCurrent: true, scope: "mobile:standard", biometricKeyRegistered: true)],
            push: ServerPushStatus(apns: false, fcm: false)
        )))
        failoverB.send(.loaded(AccountFailoverSnapshot(
            policies: [:],
            accounts: [
                ProviderAccountItem(id: "acc-c1", provider: .claude, label: "Claude 1", authMode: "subscription_cli", enabled: true, priority: 0),
                ProviderAccountItem(id: "acc-x1", provider: .codex, label: "Codex 1", authMode: "subscription_cli", enabled: true, priority: 0, displayAlias: "노을"),
            ],
            allowConversationAccountSwitch: false,
            providers: knownProviders
        ), generation: failoverB.state.loadGeneration, startEpoch: failoverB.state.policyEpoch))
        pumpRunLoop(controller: controller, window: window)
        XCTAssertGreaterThan(counter.value(for: "device-list"), beforeNewStoreMutation["device-list", default: 0])
        XCTAssertGreaterThan(counter.value(for: "failover:provider:codex"), beforeNewStoreMutation["failover:provider:codex", default: 0])

        window.close()
        #endif
    }

    @MainActor
    func testSettingsConnectorsContainerPrefersAuthoritativeNilStoreErrorOverFallback() throws {
        let botsWithNilError = BotsStore(
            initialState: BotsState(connectors: [], connectorsError: nil),
            reducer: BotsReducer()
        ) { _, _ in }

        let authoritativeSlice = SettingsConnectorsContainer.resolveSlice(
            bots: botsWithNilError,
            fallbackConnectors: [],
            fallbackError: "stale fallback error"
        )
        XCTAssertNil(authoritativeSlice.errorMessage)

        let fallbackSlice = SettingsConnectorsContainer.resolveSlice(
            bots: nil,
            fallbackConnectors: [],
            fallbackError: "authoritative fallback error"
        )
        XCTAssertEqual(fallbackSlice.errorMessage, "authoritative fallback error")

        #if os(macOS)
        let longError = String(repeating: "긴 연결 오류 메시지 ", count: 20)
        let baselineSize = NSHostingController(
            rootView: SettingsConnectorsContainer(
                bots: botsWithNilError,
                fallbackConnectors: [],
                fallbackError: nil
            )
            .frame(width: 390)
        ).sizeThatFits(in: CGSize(width: 390, height: 1000))

        let authoritativeSize = NSHostingController(
            rootView: SettingsConnectorsContainer(
                bots: botsWithNilError,
                fallbackConnectors: [],
                fallbackError: longError
            )
            .frame(width: 390)
        ).sizeThatFits(in: CGSize(width: 390, height: 1000))

        let fallbackSize = NSHostingController(
            rootView: SettingsConnectorsContainer(
                bots: nil,
                fallbackConnectors: [],
                fallbackError: longError
            )
            .frame(width: 390)
        ).sizeThatFits(in: CGSize(width: 390, height: 1000))

        XCTAssertEqual(authoritativeSize.height, baselineSize.height, accuracy: 0.5)
        XCTAssertGreaterThan(fallbackSize.height, baselineSize.height + 15)
        #endif
    }
}
