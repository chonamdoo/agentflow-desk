@testable import AgentFlowData
@testable import AgentFlowDesignSystem
@testable import AgentFlowDomain
@testable import AgentFlowFeatures
import Foundation
import Observation
import SwiftUI
import XCTest
#if os(macOS)
import AppKit
#endif

private final class FailoverMockURLProtocol: URLProtocol, @unchecked Sendable {
    private static let lock = NSLock()
    nonisolated(unsafe) private static var handler: ((URLRequest) throws -> (HTTPURLResponse, Data))?

    static func configure(_ block: @escaping (URLRequest) throws -> (HTTPURLResponse, Data)) {
        lock.lock()
        handler = block
        lock.unlock()
    }

    override class func canInit(with request: URLRequest) -> Bool { true }
    override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }

    override func startLoading() {
        Self.lock.lock()
        let active = Self.handler
        Self.lock.unlock()
        guard let active else {
            client?.urlProtocol(self, didFailWithError: URLError(.badURL))
            return
        }
        do {
            let (response, data) = try active(request)
            client?.urlProtocol(self, didReceive: response, cacheStoragePolicy: .notAllowed)
            client?.urlProtocol(self, didLoad: data)
            client?.urlProtocolDidFinishLoading(self)
        } catch {
            client?.urlProtocol(self, didFailWithError: error)
        }
    }

    override func stopLoading() {}
}

private final class FailoverTokenStore: SecureTokenStore, @unchecked Sendable {
    private var storage: [String: String] = [:]
    func saveToken(_ token: String, forKey key: String) throws { storage[key] = token }
    func loadToken(forKey key: String) -> String? { storage[key] }
    func deleteToken(forKey key: String) { storage.removeValue(forKey: key) }
}

private actor FailoverServerStub {
    var policies: [String: [String: Any]] = [
        "claude": ["autoSwitchOnLimit": false, "backupAccountIds": ["acc-c1"]],
        "codex": ["autoSwitchOnLimit": false, "backupAccountIds": ["acc-x1", "acc-x2"]],
        "agy": ["autoSwitchOnLimit": false, "backupAccountIds": [] as [String]],
    ]
    var patchedBodies: [[String: Any]] = []
    var rejectNextError: String?

    var customUsageWindows: [[String: Any]]?

    func setRejectNext(_ message: String?) {
        rejectNextError = message
    }

    func setUsageWindows(_ windows: [[String: Any]]) {
        customUsageWindows = windows
    }

    func handle(method: String, path: String, bodyData: Data?) throws -> (Int, Data) {
        if path == "/api/snapshot" && method == "GET" {
            let payload: [String: Any] = [
                "seq": 1,
                "serverVersion": "0.7.12",
                "settings": ["providers": ["accountFailover": policies]],
            ]
            return (200, try JSONSerialization.data(withJSONObject: payload))
        }
        if path == "/api/provider-accounts" && method == "GET" {
            let payload: [String: Any] = [
                "accounts": [
                    ["id": "acc-c1", "account": ["id": "acc-c1", "providerKind": "claude", "label": "Claude 개인", "authMode": "subscription_cli", "enabled": true, "priority": 0]],
                    ["id": "acc-x1", "account": ["id": "acc-x1", "providerKind": "codex", "label": "Codex 주계정", "authMode": "subscription_cli", "enabled": true, "priority": 0]],
                    ["id": "acc-x2", "account": ["id": "acc-x2", "providerKind": "codex", "label": "Codex 백업", "authMode": "subscription_cli", "enabled": true, "priority": 1]],
                    ["id": "acc-a1", "account": ["id": "acc-a1", "providerKind": "agy", "label": "Agy 기본", "authMode": "subscription_cli", "enabled": true, "priority": 0]],
                ],
            ]
            return (200, try JSONSerialization.data(withJSONObject: payload))
        }
        if path == "/api/usage/limits" && method == "GET" {
            let windows = customUsageWindows ?? [
                ["provider": "codex", "accountId": "acc-x1", "windowId": "5h", "label": "5h", "status": "limited", "usedPercent": 100.0],
                ["provider": "codex", "accountId": "acc-x2", "windowId": "5h", "label": "5h", "status": "ok", "usedPercent": 28.0],
            ]
            return (200, try JSONSerialization.data(withJSONObject: ["windows": windows]))
        }
        if path == "/api/settings" && method == "PATCH" {
            let json = (try? JSONSerialization.jsonObject(with: bodyData ?? Data())) as? [String: Any] ?? [:]
            patchedBodies.append(json)
            if let err = rejectNextError {
                rejectNextError = nil
                let errPayload = ["error": ["code": "invalid_settings_patch", "message": err]]
                return (400, try JSONSerialization.data(withJSONObject: errPayload))
            }
            if let providers = json["providers"] as? [String: Any],
               let failover = providers["accountFailover"] as? [String: Any] {
                for (prov, raw) in failover {
                    guard let obj = raw as? [String: Any] else { continue }
                    var cur = policies[prov] ?? ["autoSwitchOnLimit": false, "backupAccountIds": [] as [String]]
                    if let auto = obj["autoSwitchOnLimit"] as? Bool {
                        cur["autoSwitchOnLimit"] = auto
                    }
                    if let backups = obj["backupAccountIds"] as? [String] {
                        cur["backupAccountIds"] = backups
                    }
                    policies[prov] = cur
                }
            }
            let resp: [String: Any] = ["providers": ["accountFailover": policies]]
            return (200, try JSONSerialization.data(withJSONObject: resp))
        }
        return (404, Data("{}".utf8))
    }
}

@MainActor
@Observable
private final class ObservedFailoverSliceHolder {
    var slice: AccountFailoverSettingsSlice

    init(_ slice: AccountFailoverSettingsSlice) {
        self.slice = slice
    }
}

private struct ObservedFailoverHostView: View {
    let holder: ObservedFailoverSliceHolder

    var body: some View {
        AccountFailoverSectionView(
            state: holder.slice,
            onRetryLoad: {},
            onToggleAutoSwitch: { _, _ in },
            onMoveBackup: { _, _, _ in },
            onAddBackup: { _, _ in },
            onRemoveBackup: { _, _ in }
        )
    }
}

private final class BodyEvaluationCounter: @unchecked Sendable {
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
}

final class AccountFailoverSettingsTests: XCTestCase {
    @MainActor
    private func makeRepo(server: FailoverServerStub) async throws -> LiveAccountFailoverRepository {
        FailoverMockURLProtocol.configure { request in
            let bodyData: Data? = {
                if let data = request.httpBody { return data }
                guard let stream = request.httpBodyStream else { return nil }
                stream.open()
                defer { stream.close() }
                var data = Data()
                let bufferSize = 1024
                let buffer = UnsafeMutablePointer<UInt8>.allocate(capacity: bufferSize)
                defer { buffer.deallocate() }
                while stream.hasBytesAvailable {
                    let read = stream.read(buffer, maxLength: bufferSize)
                    if read > 0 { data.append(buffer, count: read) } else { break }
                }
                return data
            }()
            let url = try XCTUnwrap(request.url)
            let method = request.httpMethod ?? "GET"
            let path = url.path
            let box = UncheckedResultBox()
            let sem = DispatchSemaphore(value: 0)
            Task {
                do {
                    let (status, respData) = try await server.handle(method: method, path: path, bodyData: bodyData)
                    let response = HTTPURLResponse(
                        url: url,
                        statusCode: status,
                        httpVersion: nil,
                        headerFields: ["Content-Type": "application/json"]
                    )!
                    box.set(.success((response, respData)))
                } catch {
                    box.set(.failure(error))
                }
                sem.signal()
            }
            sem.wait()
            return try box.get()
        }
        let config = URLSessionConfiguration.ephemeral
        config.protocolClasses = [FailoverMockURLProtocol.self]
        let apiClient = AgentFlowAPIClient(session: URLSession(configuration: config))
        let profileStore = RemoteProfileStore(tokenStore: FailoverTokenStore(), apiClient: apiClient)
        let profile = RemoteHostProfile(
            id: "desk-1",
            label: "Desk",
            baseURL: try XCTUnwrap(URL(string: "https://desk.tail.ts.net")),
            scope: .standard
        )
        try await profileStore.saveProfile(profile, bearerToken: "tok_test")
        _ = try await profileStore.selectProfile(id: profile.id)
        return LiveAccountFailoverRepository(apiClient: apiClient, profileStore: profileStore)
    }

    private final class UncheckedResultBox: @unchecked Sendable {
        private let lock = NSLock()
        private var result: Result<(HTTPURLResponse, Data), Error>?
        func set(_ r: Result<(HTTPURLResponse, Data), Error>) {
            lock.lock()
            result = r
            lock.unlock()
        }
        func get() throws -> (HTTPURLResponse, Data) {
            lock.lock()
            defer { lock.unlock() }
            return try result!.get()
        }
    }

    @MainActor
    func testTogglePersistenceAndBackupReorderThroughServerSettingsApi() async throws {
        let server = FailoverServerStub()
        let repo = try await makeRepo(server: server)
        let store = AppStores.makeAccountFailoverStore(accountFailoverRepo: repo)

        store.send(.load)
        for _ in 0..<40 {
            if !store.state.isLoading && !store.state.snapshot.accounts.isEmpty { break }
            try await Task.sleep(for: .milliseconds(25))
        }

        let initialCodex = try XCTUnwrap(store.state.settingsSlice.slices.first { $0.provider == .codex })
        XCTAssertFalse(initialCodex.autoSwitchOnLimit)
        XCTAssertEqual(initialCodex.backupAccounts.map(\.id), ["acc-x1", "acc-x2"])
        XCTAssertEqual(initialCodex.backupAccounts.map(\.isLimited), [true, false])
        XCTAssertEqual(initialCodex.backupAccounts[1].remainingPercent, 72)

        store.send(.setAutoSwitch(provider: .codex, enabled: true))
        for _ in 0..<40 {
            if store.state.savingProviders.isEmpty { break }
            try await Task.sleep(for: .milliseconds(25))
        }
        let toggledCodex = try XCTUnwrap(store.state.settingsSlice.slices.first { $0.provider == .codex })
        XCTAssertTrue(toggledCodex.autoSwitchOnLimit)

        store.send(.moveBackup(provider: .codex, accountId: "acc-x2", delta: -1))
        for _ in 0..<40 {
            if store.state.savingProviders.isEmpty { break }
            try await Task.sleep(for: .milliseconds(25))
        }
        let reorderedCodex = try XCTUnwrap(store.state.settingsSlice.slices.first { $0.provider == .codex })
        XCTAssertEqual(reorderedCodex.backupAccounts.map(\.id), ["acc-x2", "acc-x1"])

        await server.setRejectNext("Server rejected unknown backup account")
        store.send(.addBackup(provider: .agy, accountId: "acc-a1"))
        for _ in 0..<40 {
            if store.state.savingProviders.isEmpty { break }
            try await Task.sleep(for: .milliseconds(25))
        }
        let agySlice = try XCTUnwrap(store.state.settingsSlice.slices.first { $0.provider == .agy })
        XCTAssertTrue(agySlice.backupAccounts.isEmpty)
        XCTAssertNotNil(agySlice.errorMessage)
    }

    @MainActor
    func testBodyEvaluationCountMatchesAndroidDonutHoleParitySet() throws {
        #if os(macOS)
        let snapshot = AccountFailoverSnapshot(
            policies: [
                .claude: ProviderFailoverPolicyData(autoSwitchOnLimit: false, backupAccountIds: ["acc-c1"]),
                .codex: ProviderFailoverPolicyData(autoSwitchOnLimit: false, backupAccountIds: ["acc-x1", "acc-x2"]),
                .agy: ProviderFailoverPolicyData(autoSwitchOnLimit: false, backupAccountIds: ["acc-a1"]),
            ],
            accounts: [
                ProviderAccountItem(id: "acc-c1", provider: .claude, label: "Claude 1", authMode: "subscription_cli", enabled: true, priority: 0),
                ProviderAccountItem(id: "acc-x1", provider: .codex, label: "Codex 1", authMode: "subscription_cli", enabled: true, priority: 0),
                ProviderAccountItem(id: "acc-x2", provider: .codex, label: "Codex 2", authMode: "subscription_cli", enabled: true, priority: 1),
                ProviderAccountItem(id: "acc-a1", provider: .agy, label: "Agy 1", authMode: "subscription_cli", enabled: true, priority: 0),
            ]
        )
        let holder = ObservedFailoverSliceHolder(
            AccountFailoverSettingsSlice(slices: AccountFailoverProjection.buildSlices(snapshot: snapshot))
        )
        let counter = BodyEvaluationCounter()
        let observer = AccountFailoverBodyObserver { key in
            counter.record(key)
        }
        let rootView = ObservedFailoverHostView(holder: holder)
            .environment(\.accountFailoverBodyObserver, observer)
            .frame(width: 375)
        let controller = NSHostingController(rootView: rootView)
        let window = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 375, height: 900),
            styleMask: [.titled],
            backing: .buffered,
            defer: false
        )
        window.isReleasedWhenClosed = false
        window.contentViewController = controller
        window.makeKeyAndOrderFront(nil)
        controller.view.frame = NSRect(x: 0, y: 0, width: 375, height: 900)
        window.layoutIfNeeded()
        window.displayIfNeeded()
        RunLoop.main.run(until: Date().addingTimeInterval(0.05))
        window.layoutIfNeeded()
        window.displayIfNeeded()
        RunLoop.main.run(until: Date().addingTimeInterval(0.05))

        XCTAssertEqual(counter.value(for: "header"), 1)
        XCTAssertEqual(counter.value(for: "provider:claude"), 1)
        XCTAssertEqual(counter.value(for: "provider:codex"), 1)
        XCTAssertEqual(counter.value(for: "provider:agy"), 1)

        let toggledSnapshot = AccountFailoverSnapshot(
            policies: [
                .claude: ProviderFailoverPolicyData(autoSwitchOnLimit: false, backupAccountIds: ["acc-c1"]),
                .codex: ProviderFailoverPolicyData(autoSwitchOnLimit: true, backupAccountIds: ["acc-x1", "acc-x2"]),
                .agy: ProviderFailoverPolicyData(autoSwitchOnLimit: false, backupAccountIds: ["acc-a1"]),
            ],
            accounts: snapshot.accounts
        )
        holder.slice = AccountFailoverSettingsSlice(slices: AccountFailoverProjection.buildSlices(snapshot: toggledSnapshot))
        RunLoop.main.run(until: Date().addingTimeInterval(0.05))
        controller.view.layoutSubtreeIfNeeded()

        XCTAssertEqual(counter.value(for: "header"), 1)
        XCTAssertEqual(counter.value(for: "provider:claude"), 1)
        XCTAssertEqual(counter.value(for: "provider:codex"), 2)
        XCTAssertEqual(counter.value(for: "provider:agy"), 1)

        let reorderedSnapshot = AccountFailoverSnapshot(
            policies: [
                .claude: ProviderFailoverPolicyData(autoSwitchOnLimit: false, backupAccountIds: ["acc-c1"]),
                .codex: ProviderFailoverPolicyData(autoSwitchOnLimit: true, backupAccountIds: ["acc-x2", "acc-x1"]),
                .agy: ProviderFailoverPolicyData(autoSwitchOnLimit: false, backupAccountIds: ["acc-a1"]),
            ],
            accounts: snapshot.accounts
        )
        holder.slice = AccountFailoverSettingsSlice(slices: AccountFailoverProjection.buildSlices(snapshot: reorderedSnapshot))
        RunLoop.main.run(until: Date().addingTimeInterval(0.05))
        controller.view.layoutSubtreeIfNeeded()

        XCTAssertEqual(counter.value(for: "header"), 1)
        XCTAssertEqual(counter.value(for: "provider:claude"), 1)
        XCTAssertEqual(counter.value(for: "provider:codex"), 3)
        XCTAssertEqual(counter.value(for: "provider:agy"), 1)

        let shotDir = URL(fileURLWithPath: "/tmp/af-p0-s26-7-mobile-screenshots")
        try FileManager.default.createDirectory(at: shotDir, withIntermediateDirectories: true)
        for isDark in [true, false] {
            let themed = AccountFailoverSectionView(
                state: holder.slice,
                onRetryLoad: {},
                onToggleAutoSwitch: { _, _ in },
                onMoveBackup: { _, _, _ in },
                onAddBackup: { _, _ in },
                onRemoveBackup: { _, _ in }
            )
            .padding(16)
            .background(AgentFlowPalette.resolved(for: isDark ? .dark : .light).bg)
            .environment(\.colorScheme, isDark ? .dark : .light)
            .frame(width: 375)
            let shotController = NSHostingController(rootView: themed)
            let size = shotController.sizeThatFits(in: CGSize(width: 375, height: CGFloat.greatestFiniteMagnitude))
            XCTAssertGreaterThan(size.height, 200)
            XCTAssertLessThanOrEqual(size.width, 375.5)
            shotController.view.frame = CGRect(origin: .zero, size: CGSize(width: 375, height: size.height))
            shotController.view.layoutSubtreeIfNeeded()
            if let rep = shotController.view.bitmapImageRepForCachingDisplay(in: shotController.view.bounds) {
                shotController.view.cacheDisplay(in: shotController.view.bounds, to: rep)
                if let png = rep.representation(using: .png, properties: [:]) {
                    let fileName = isDark ? "ios-failover-dark.png" : "ios-failover-light.png"
                    try png.write(to: shotDir.appendingPathComponent(fileName))
                }
            }
        }
        window.close()
        #endif
    }

    @MainActor
    func testFailoverRealtimeParsingAndSection6Copy() throws {
        let frame = Data("""
        {"type":"events","events":[
          {"seq":10,"type":"provider.failover","payload":{
            "scope":"session","reason":"usage_limit_reached",
            "from":{"provider":"codex","accountId":"acc-x1","accountLabel":"Codex 주계정"},
            "to":{"provider":"codex","accountId":"acc-x2","accountLabel":"Codex 백업"},
            "resetsAt":"2026-12-06T18:00:00Z","targetId":"s1"
          }},
          {"seq":11,"type":"provider.limit_reached","payload":{
            "sessionId":"s1","provider":"codex","message":"limit",
            "resetsAt":"2026-12-06T18:00:00Z","allBackupsLimited":true
          }}
        ]}
        """.utf8)
        let parsed = DeskRealtimeFrameParser.parseAccountFailoverEvents(from: frame)
        XCTAssertEqual(parsed.count, 2)
        guard case .failover(let toast) = parsed[0] else {
            return XCTFail("Expected failover event")
        }
        guard case .limitReached(let limit) = parsed[1] else {
            return XCTFail("Expected limitReached event")
        }
        XCTAssertEqual(
            FailoverNoticeCopy.failoverToastTitle,
            "사용 한도로 백업 계정으로 자동 전환했습니다"
        )
        XCTAssertEqual(
            FailoverNoticeCopy.allBackupsLimitedTitle(provider: "Codex"),
            "Codex 백업 계정이 모두 사용 한도에 도달했습니다"
        )
        XCTAssertEqual(
            FailoverNoticeCopy.quotaBadgeLabel(remainingPercent: 72, isLimited: false),
            "잔여 72%"
        )
        XCTAssertEqual(
            FailoverNoticeCopy.quotaBadgeLabel(remainingPercent: nil, isLimited: true),
            "한도 도달"
        )
        XCTAssertEqual(
            FailoverNoticeCopy.quotaBadgeLabel(remainingPercent: nil, isLimited: false),
            "잔여량 미확인"
        )

        let bannerSize = NSHostingController(
            rootView: FailoverToastBannerView(event: toast, onOpenSettings: {}, onDismiss: {}).frame(width: 375)
        ).sizeThatFits(in: CGSize(width: 375, height: CGFloat.greatestFiniteMagnitude))
        XCTAssertGreaterThan(bannerSize.height, 40)

        let sheetSize = NSHostingController(
            rootView: LimitReachedNoticeSheet(notice: limit, onEnableAutoSwitch: {}, onOpenSettings: {}, onDismiss: {}).frame(width: 375, height: 480)
        ).sizeThatFits(in: CGSize(width: 375, height: 480))
        XCTAssertGreaterThan(sheetSize.height, 100)
    }

    @MainActor
    func testStaleAndExpiredUsageWindowsAreExcludedFromQuotaSummary() async throws {
        let server = FailoverServerStub()
        await server.setUsageWindows([
            ["provider": "codex", "accountId": "acc-x1", "windowId": "5h", "label": "5h", "status": "expired", "usedPercent": 100.0, "stale": false],
            ["provider": "codex", "accountId": "acc-x2", "windowId": "7d", "label": "7d", "status": "limited", "usedPercent": 100.0, "stale": true],
        ])
        let repo = try await makeRepo(server: server)
        let snapshot = try await repo.load()
        let x1 = try XCTUnwrap(snapshot.accounts.first { $0.id == "acc-x1" })
        let x2 = try XCTUnwrap(snapshot.accounts.first { $0.id == "acc-x2" })
        XCTAssertFalse(x1.isLimited)
        XCTAssertNil(x1.remainingPercent)
        XCTAssertFalse(x2.isLimited)
        XCTAssertNil(x2.remainingPercent)
        XCTAssertEqual(FailoverNoticeCopy.quotaBadgeLabel(remainingPercent: x1.remainingPercent, isLimited: x1.isLimited), "잔여량 미확인")
    }

    @MainActor
    func testConcurrentPatchesStaleLoadResetAndRootIsolationParity() throws {
        let reducer = AccountFailoverReducer()
        let initialSnapshot = AccountFailoverSnapshot(
            policies: [
                .claude: ProviderFailoverPolicyData(autoSwitchOnLimit: false, backupAccountIds: ["acc-c1"]),
                .codex: ProviderFailoverPolicyData(autoSwitchOnLimit: false, backupAccountIds: ["acc-x1"]),
            ],
            accounts: [
                ProviderAccountItem(id: "acc-c1", provider: .claude, label: "Claude 1", authMode: "subscription_cli", enabled: true, priority: 0),
                ProviderAccountItem(id: "acc-x1", provider: .codex, label: "Codex 1", authMode: "subscription_cli", enabled: true, priority: 0),
                ProviderAccountItem(id: "acc-a1", provider: .agy, label: "Agy 1", authMode: "subscription_cli", enabled: true, priority: 0),
            ]
        )
        var state = reducer.reduce(state: AccountFailoverState(), intent: .load).state
        state = reducer.reduce(state: state, intent: .loaded(initialSnapshot, generation: state.loadGeneration, startEpoch: 0)).state

        let claudePatch = reducer.reduce(state: state, intent: .setAutoSwitch(provider: .claude, enabled: true))
        state = claudePatch.state
        let codexPatch = reducer.reduce(state: state, intent: .setAutoSwitch(provider: .codex, enabled: true))
        state = codexPatch.state
        guard case .patchPolicy(.claude, _, _, let claudeGen, _) = claudePatch.effects.first,
              case .patchPolicy(.codex, _, _, let codexGen, _) = codexPatch.effects.first else {
            return XCTFail("Expected patch effects")
        }
        state = reducer.reduce(state: state, intent: .patchSucceeded(provider: .codex, policies: [.claude: ProviderFailoverPolicyData(autoSwitchOnLimit: false, backupAccountIds: ["acc-c1"]), .codex: ProviderFailoverPolicyData(autoSwitchOnLimit: true, backupAccountIds: ["acc-x1"])], generation: codexGen)).state
        state = reducer.reduce(state: state, intent: .patchSucceeded(provider: .claude, policies: [.claude: ProviderFailoverPolicyData(autoSwitchOnLimit: true, backupAccountIds: ["acc-c1"]), .codex: ProviderFailoverPolicyData(autoSwitchOnLimit: false, backupAccountIds: ["acc-x1"])], generation: claudeGen)).state
        XCTAssertEqual(state.snapshot.policies[.claude]?.autoSwitchOnLimit, true)
        XCTAssertEqual(state.snapshot.policies[.codex]?.autoSwitchOnLimit, true)

        let limitNotice = ProviderLimitReachedNotice(sessionId: "s1", projectId: nil, provider: "agy", model: nil, accountId: "acc-a0", accountLabel: nil, resetsAt: nil, allBackupsLimited: false, recommendedBackupAccountId: "acc-a1", recommendedBackupAccountLabel: "Agy 1", message: "limit", lastPrompt: nil)
        let enableRes = reducer.reduce(state: state, intent: .enableAutoSwitchFromLimitNotice(limitNotice))
        guard case .patchPolicy(.agy, true, ["acc-a1"], let agyGen, true) = enableRes.effects.first else {
            return XCTFail("Expected recommendedBackupAccountId when backups empty")
        }
        let failedShell = reducer.reduce(state: enableRes.state, intent: .patchFailed(provider: .agy, message: "403 readonly", generation: agyGen, fromLimitNotice: true)).state
        XCTAssertEqual(failedShell.shellErrorMessage, "403 readonly")
        let resetState = reducer.reduce(state: failedShell, intent: .resetForConnectionChange).state
        XCTAssertTrue(resetState.snapshot.policies.isEmpty)
        XCTAssertNil(resetState.shellErrorMessage)
        XCTAssertNotEqual(limitNotice.id, ProviderLimitReachedNotice(sessionId: "s1", projectId: nil, provider: "codex", model: nil, accountId: "acc-x1", accountLabel: nil, resetsAt: nil, allBackupsLimited: false, recommendedBackupAccountId: nil, recommendedBackupAccountLabel: nil, message: "limit", lastPrompt: nil).id)

        #if os(macOS)
        final class EmptyRepo: AccountFailoverRepository, @unchecked Sendable {
            func load() async throws -> AccountFailoverSnapshot { AccountFailoverSnapshot() }
            func patchPolicy(provider: AccountFailoverProvider, autoSwitchOnLimit: Bool?, backupAccountIds: [String]?) async throws -> [AccountFailoverProvider: ProviderFailoverPolicyData] { [:] }
        }
        let store = AppStores.makeAccountFailoverStore(accountFailoverRepo: EmptyRepo())
        let outerCounter = BodyEvaluationCounter()
        struct OuterShellStub: View {
            let store: AccountFailoverStore
            let counter: BodyEvaluationCounter
            var body: some View {
                let _ = counter.record("outerShell")
                VStack {
                    AccountFailoverToastHost(store: store, onOpenSettings: {})
                    AccountFailoverSettingsContainer(store: store)
                }
                .background(AccountFailoverLimitSheetHost(store: store, onOpenSettings: {}))
            }
        }
        let host = NSHostingController(rootView: OuterShellStub(store: store, counter: outerCounter).frame(width: 375, height: 600))
        let win = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 375, height: 600), styleMask: [.titled], backing: .buffered, defer: false)
        win.isReleasedWhenClosed = false
        win.contentViewController = host
        win.makeKeyAndOrderFront(nil)
        win.layoutIfNeeded()
        win.displayIfNeeded()
        RunLoop.main.run(until: Date().addingTimeInterval(0.05))
        let baseline = outerCounter.value(for: "outerShell")
        store.send(.loaded(initialSnapshot, generation: store.state.loadGeneration, startEpoch: 0))
        RunLoop.main.run(until: Date().addingTimeInterval(0.05))
        host.view.layoutSubtreeIfNeeded()
        store.send(.setAutoSwitch(provider: .codex, enabled: true))
        RunLoop.main.run(until: Date().addingTimeInterval(0.05))
        host.view.layoutSubtreeIfNeeded()
        XCTAssertEqual(outerCounter.value(for: "outerShell"), baseline)
        win.close()
        #endif
    }

    @MainActor
    func testLimitNoticeBeforeLoadOmitsBackupsAndResetKeepsEpochMonotonic() throws {
        let reducer = AccountFailoverReducer()
        let agyNotice = ProviderLimitReachedNotice(
            sessionId: "s1", projectId: nil, provider: "agy", model: nil, accountId: "acc-a0",
            accountLabel: nil, resetsAt: nil, allBackupsLimited: false,
            recommendedBackupAccountId: "acc-a1", recommendedBackupAccountLabel: "Agy 1",
            message: "limit", lastPrompt: nil
        )
        let preLoad = reducer.reduce(state: AccountFailoverState(), intent: .enableAutoSwitchFromLimitNotice(agyNotice))
        guard case .patchPolicy(.agy, true, nil, _, true) = preLoad.effects.first else {
            return XCTFail("Expected nil backupAccountIds before snapshot load")
        }

        let loadedSnapshot = AccountFailoverSnapshot(
            policies: [.agy: ProviderFailoverPolicyData(autoSwitchOnLimit: false, backupAccountIds: [])],
            accounts: [ProviderAccountItem(id: "acc-a1", provider: .agy, label: "Agy 1", authMode: "subscription_cli", enabled: true, priority: 0)]
        )
        var loadedState = reducer.reduce(state: AccountFailoverState(), intent: .load).state
        loadedState = reducer.reduce(state: loadedState, intent: .loaded(loadedSnapshot, generation: loadedState.loadGeneration, startEpoch: 0)).state
        let postLoad = reducer.reduce(state: loadedState, intent: .enableAutoSwitchFromLimitNotice(agyNotice))
        guard case .patchPolicy(.agy, true, ["acc-a1"], _, true) = postLoad.effects.first else {
            return XCTFail("Expected [recommendedId] after snapshot load with empty backups")
        }

        var connState = AccountFailoverState()
        let hostAPatch = reducer.reduce(state: connState, intent: .setAutoSwitch(provider: .codex, enabled: true))
        guard case .patchPolicy(.codex, true, nil, let genA, false) = hostAPatch.effects.first else {
            return XCTFail("Expected host A patch effect")
        }
        XCTAssertEqual(genA, 1)
        connState = reducer.reduce(state: hostAPatch.state, intent: .resetForConnectionChange).state
        XCTAssertFalse(connState.hasLoadedSnapshot)

        let hostBPatch = reducer.reduce(state: connState, intent: .setAutoSwitch(provider: .codex, enabled: false))
        guard case .patchPolicy(.codex, false, nil, let genB, false) = hostBPatch.effects.first else {
            return XCTFail("Expected host B patch effect")
        }
        XCTAssertGreaterThanOrEqual(genB, 2)
        connState = hostBPatch.state

        let staleSuccess = reducer.reduce(
            state: connState,
            intent: .patchSucceeded(provider: .codex, policies: [.codex: ProviderFailoverPolicyData(autoSwitchOnLimit: true, backupAccountIds: ["acc-old"])], generation: genA)
        ).state
        XCTAssertEqual(staleSuccess.savingProviders, [.codex])
        XCTAssertNil(staleSuccess.snapshot.policies[.codex])

        let staleFail = reducer.reduce(
            state: staleSuccess,
            intent: .patchFailed(provider: .codex, message: "host A err", generation: genA, fromLimitNotice: true)
        ).state
        XCTAssertEqual(staleFail.savingProviders, [.codex])
        XCTAssertNil(staleFail.providerErrors[.codex])
        XCTAssertNil(staleFail.shellErrorMessage)

        let hostBDone = reducer.reduce(
            state: staleFail,
            intent: .patchSucceeded(provider: .codex, policies: [.codex: ProviderFailoverPolicyData(autoSwitchOnLimit: false, backupAccountIds: ["acc-new"])], generation: genB)
        ).state
        XCTAssertTrue(hostBDone.savingProviders.isEmpty)
        XCTAssertEqual(hostBDone.snapshot.policies[.codex], ProviderFailoverPolicyData(autoSwitchOnLimit: false, backupAccountIds: ["acc-new"]))
    }
}
