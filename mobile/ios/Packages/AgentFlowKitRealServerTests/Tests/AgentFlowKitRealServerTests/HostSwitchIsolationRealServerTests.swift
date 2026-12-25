@testable import AgentFlowData
import AgentFlowDomain
@testable import AgentFlowFeatures
import Factory
import Foundation
import XCTest

#if os(macOS)
private struct ForwardedRequestRecord: Sendable {
    let port: Int
    let method: String
    let path: String
    let authorization: String?
}

private actor RealServerPauseGate {
    private var entered = false
    private var released = false
    private var enteredWaiters: [CheckedContinuation<Void, Never>] = []
    private var releaseWaiters: [CheckedContinuation<Void, Never>] = []

    func pause() async {
        entered = true
        let waiters = enteredWaiters
        enteredWaiters.removeAll()
        for waiter in waiters {
            waiter.resume()
        }
        if !released {
            await withCheckedContinuation { continuation in
                releaseWaiters.append(continuation)
            }
        }
    }

    func waitUntilEntered() async {
        if entered { return }
        await withCheckedContinuation { continuation in
            enteredWaiters.append(continuation)
        }
    }

    func release() {
        released = true
        let waiters = releaseWaiters
        releaseWaiters.removeAll()
        for waiter in waiters {
            waiter.resume()
        }
    }
}

private final class RealServerForwardingGateProtocol: URLProtocol, @unchecked Sendable {
    private static let lock = NSLock()
    nonisolated(unsafe) private static var records: [ForwardedRequestRecord] = []
    nonisolated(unsafe) private static var matchPort: Int?
    nonisolated(unsafe) private static var matchPath: String?
    nonisolated(unsafe) private static var gate: RealServerPauseGate?
    private var forwardTask: Task<Void, Never>?

    static func reset() {
        lock.lock()
        records = []
        matchPort = nil
        matchPath = nil
        gate = nil
        lock.unlock()
    }

    static func installGate(port: Int, path: String, gate: RealServerPauseGate) {
        lock.lock()
        matchPort = port
        matchPath = path
        Self.gate = gate
        lock.unlock()
    }

    static func clearGate() {
        lock.lock()
        matchPort = nil
        matchPath = nil
        gate = nil
        lock.unlock()
    }

    static func recorded() -> [ForwardedRequestRecord] {
        lock.lock()
        defer { lock.unlock() }
        return records
    }

    override class func canInit(with request: URLRequest) -> Bool { true }
    override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }

    override func startLoading() {
        let outgoing = request
        let port = outgoing.url?.port ?? 0
        let path = outgoing.url?.path ?? ""
        let record = ForwardedRequestRecord(
            port: port,
            method: outgoing.httpMethod ?? "GET",
            path: path,
            authorization: outgoing.value(forHTTPHeaderField: "Authorization")
        )

        Self.lock.lock()
        Self.records.append(record)
        let activeGate: RealServerPauseGate?
        if Self.matchPort == port && Self.matchPath == path {
            activeGate = Self.gate
            Self.matchPort = nil
            Self.matchPath = nil
            Self.gate = nil
        } else {
            activeGate = nil
        }
        Self.lock.unlock()

        forwardTask = Task {
            do {
                let (data, response) = try await URLSession.shared.data(for: outgoing)
                if let activeGate {
                    await activeGate.pause()
                }
                self.client?.urlProtocol(self, didReceive: response, cacheStoragePolicy: .notAllowed)
                self.client?.urlProtocol(self, didLoad: data)
                self.client?.urlProtocolDidFinishLoading(self)
            } catch {
                self.client?.urlProtocol(self, didFailWithError: error)
            }
        }
    }

    override func stopLoading() {
        forwardTask?.cancel()
        forwardTask = nil
    }
}

final class HostSwitchIsolationRealServerTests: XCTestCase {
    private let defaultsProfilesKey = "agentflow.remote.profiles.v1"
    private let defaultsActiveKey = "agentflow.remote.activeProfileId.v1"

    override func setUp() {
        super.setUp()
        UserDefaults.standard.removeObject(forKey: defaultsProfilesKey)
        UserDefaults.standard.removeObject(forKey: defaultsActiveKey)
        RealServerForwardingGateProtocol.reset()
    }

    override func tearDown() {
        RealServerForwardingGateProtocol.reset()
        UserDefaults.standard.removeObject(forKey: defaultsProfilesKey)
        UserDefaults.standard.removeObject(forKey: defaultsActiveKey)
        super.tearDown()
    }

    private func repoRootFromTestFile() -> URL {
        URL(fileURLWithPath: #filePath)
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .deletingLastPathComponent()
    }

    private static func requestJSON(
        method: String,
        url: URL,
        token: String?,
        body: [String: Any]?
    ) async throws -> (Int, [String: Any]) {
        var req = URLRequest(url: url)
        req.httpMethod = method
        if let token {
            req.setValue("Bearer \(token)", forHTTPHeaderField: "Authorization")
        }
        if let body {
            req.setValue("application/json", forHTTPHeaderField: "Content-Type")
            req.httpBody = try JSONSerialization.data(withJSONObject: body)
        }
        let (data, response) = try await URLSession.shared.data(for: req)
        let status = (response as? HTTPURLResponse)?.statusCode ?? 0
        let obj = (try? JSONSerialization.jsonObject(with: data) as? [String: Any]) ?? [:]
        return (status, obj)
    }

    private func seedHost(
        server: RealAfDeskServerHandle,
        prefix: String
    ) async throws {
        let (setupStatus, _) = try await Self.requestJSON(
            method: "POST",
            url: server.baseURL.appendingPathComponent("/api/setup/complete"),
            token: server.token,
            body: [:]
        )
        XCTAssertLessThan(setupStatus, 300)

        for provider in ["claude", "codex", "agy"] {
            let (status, body) = try await Self.requestJSON(
                method: "POST",
                url: server.baseURL.appendingPathComponent("/api/provider-accounts"),
                token: server.token,
                body: [
                    "providerKind": provider,
                    "label": "\(prefix)-\(provider)",
                    "authMode": "subscription_cli",
                    "profileIsolation": "isolated_dir",
                    "enabled": false
                ]
            )
            XCTAssertLessThan(status, 300, "Failed seeding \(prefix)-\(provider): \(body)")
        }
    }

    private static func pairMobile(
        server: RealAfDeskServerHandle,
        scope: String,
        deviceName: String
    ) async throws -> (token: String, hostId: String) {
        let (pairStatus, pairBody) = try await Self.requestJSON(
            method: "POST",
            url: server.baseURL.appendingPathComponent("/api/network/mobile-pair"),
            token: server.token,
            body: ["allowLoopback": true, "scope": scope]
        )
        XCTAssertEqual(pairStatus, 200, "Pair creation failed: \(pairBody)")
        let pairCode = try XCTUnwrap(pairBody["code"] as? String)

        let (exStatus, exBody) = try await Self.requestJSON(
            method: "POST",
            url: server.baseURL.appendingPathComponent("/api/auth/pair/exchange"),
            token: nil,
            body: [
                "code": pairCode,
                "scope": scope,
                "deviceName": deviceName,
                "platform": "ios"
            ]
        )
        XCTAssertEqual(exStatus, 200, "Pair exchange failed: \(exBody)")
        let sessionToken = try XCTUnwrap(exBody["sessionToken"] as? String)
        let hostId = (exBody["hostId"] as? String) ?? server.baseURL.absoluteString
        return (sessionToken, hostId)
    }

    func testTwoRealServersIsolateDelayedResponsesTokensFailoverProvidersAndReadonlyAcrossHostSwitch() async throws {
        guard let rawServerBin = ProcessInfo.processInfo.environment["AFDESK_SERVER_BIN"]?
            .trimmingCharacters(in: .whitespacesAndNewlines),
              !rawServerBin.isEmpty,
              FileManager.default.isExecutableFile(atPath: rawServerBin) else {
            return XCTFail("AFDESK_SERVER_BIN must point to an executable af-desk-server binary")
        }

        let migrationsDir = repoRootFromTestFile()
            .appendingPathComponent("server-rs/crates/af-desk-db/migrations", isDirectory: true)
        let serverA = try RealAfDeskServerHandle.start(
            serverBinPath: rawServerBin,
            migrationsDir: migrationsDir
        )
        let serverB: RealAfDeskServerHandle
        do {
            serverB = try RealAfDeskServerHandle.start(
                serverBinPath: rawServerBin,
                migrationsDir: migrationsDir
            )
        } catch {
            await serverA.stop()
            throw error
        }

        do {
        let portA = try XCTUnwrap(serverA.baseURL.port)
        let portB = try XCTUnwrap(serverB.baseURL.port)
        XCTAssertNotEqual(portA, portB)

        try await seedHost(server: serverA, prefix: "HostA")
        try await seedHost(server: serverB, prefix: "HostB")

        let pairA1 = try await Self.pairMobile(server: serverA, scope: "mobile:standard", deviceName: "iPhone-Host-A-v1")
        let pairBStd = try await Self.pairMobile(server: serverB, scope: "mobile:standard", deviceName: "iPhone-Host-B-std")
        let pairBReadOnly = try await Self.pairMobile(server: serverB, scope: "mobile:readonly", deviceName: "iPhone-Host-B-ro")

        let config = URLSessionConfiguration.ephemeral
        config.protocolClasses = [RealServerForwardingGateProtocol.self]
        let apiClient = AgentFlowAPIClient(session: URLSession(configuration: config))
        let tokenStore = RealServerTokenStore()
        let profileStore = RemoteProfileStore(tokenStore: tokenStore, apiClient: apiClient)

        let profileA = RemoteHostProfile(
            id: serverA.baseURL.absoluteString,
            label: "Real Host A",
            baseURL: serverA.baseURL,
            environmentId: pairA1.hostId,
            scope: .standard
        )
        let profileB = RemoteHostProfile(
            id: serverB.baseURL.absoluteString,
            label: "Real Host B",
            baseURL: serverB.baseURL,
            environmentId: pairBStd.hostId,
            scope: .standard
        )

        try await profileStore.saveProfile(profileA, bearerToken: pairA1.token)
        try await profileStore.saveProfile(profileB, bearerToken: pairBStd.token)
        _ = try await profileStore.selectProfile(id: profileA.id)

        let liveRepo = LiveAgentFlowRepository(apiClient: apiClient, profileStore: profileStore, signer: RealServerStubSigner())
        let surfaceRepo = LiveSurfaceRepository(apiClient: apiClient, profileStore: profileStore, approvals: liveRepo)
        let healthRepo = LiveHealthStudioRepository(apiClient: apiClient, profileStore: profileStore)
        let failoverRepo = LiveAccountFailoverRepository(apiClient: apiClient, profileStore: profileStore)

        let boardGate = RealServerPauseGate()
        RealServerForwardingGateProtocol.installGate(port: portA, path: "/api/af/state", gate: boardGate)
        let hostABoardTask = Task {
            try await surfaceRepo.fetchBoard()
        }
        await boardGate.waitUntilEntered()
        _ = try await profileStore.selectProfile(id: profileB.id)
        await boardGate.release()

        do {
            _ = try await hostABoardTask.value
            XCTFail("Delayed Host A fetchBoard must be rejected after switch to Host B")
        } catch let error as DomainError {
            XCTAssertEqual(error, .noActiveProfile)
        }
        let afterBoardRecords = RealServerForwardingGateProtocol.recorded()
        XCTAssertEqual(afterBoardRecords.map(\.path), ["/api/af/state"])
        XCTAssertEqual(afterBoardRecords.map(\.port), [portA])

        _ = try await profileStore.selectProfile(id: profileA.id)
        let failoverGate = RealServerPauseGate()
        RealServerForwardingGateProtocol.installGate(port: portA, path: "/api/snapshot", gate: failoverGate)
        let hostAFailoverTask = Task {
            try await failoverRepo.load()
        }
        await failoverGate.waitUntilEntered()
        _ = try await profileStore.selectProfile(id: profileB.id)
        let hostBFailover = try await failoverRepo.load()
        await failoverGate.release()

        do {
            _ = try await hostAFailoverTask.value
            XCTFail("Delayed Host A accountFailover.load must be rejected after switch to Host B")
        } catch let error as DomainError {
            XCTAssertEqual(error, .noActiveProfile)
        }

        let hostBLabels = Set(hostBFailover.accounts.map(\.label))
        XCTAssertTrue(hostBLabels.contains("HostB-claude"))
        XCTAssertTrue(hostBLabels.contains("HostB-codex"))
        XCTAssertTrue(hostBLabels.contains("HostB-agy"))
        XCTAssertFalse(hostBLabels.contains("HostA-claude"))
        XCTAssertFalse(hostBLabels.contains("HostA-codex"))
        XCTAssertFalse(hostBLabels.contains("HostA-agy"))

        let (revokeStatus, _) = try await Self.requestJSON(
            method: "DELETE",
            url: serverA.baseURL.appendingPathComponent("/api/mobile/devices/current"),
            token: pairA1.token,
            body: nil
        )
        XCTAssertLessThan(revokeStatus, 300)

        _ = try await profileStore.selectProfile(id: profileA.id)
        let revokedGate = RealServerPauseGate()
        RealServerForwardingGateProtocol.installGate(port: portA, path: "/api/mobile/devices", gate: revokedGate)
        let hostADevicesTask = Task {
            try await surfaceRepo.fetchDevices()
        }
        await revokedGate.waitUntilEntered()
        _ = try await profileStore.selectProfile(id: profileB.id)
        await revokedGate.release()

        do {
            _ = try await hostADevicesTask.value
            XCTFail("Delayed Host A 401 from revoked token must be suppressed after switch to Host B")
        } catch let error as DomainError {
            XCTAssertEqual(error, .noActiveProfile)
        }

        let hostBDevices = try await surfaceRepo.fetchDevices()
        XCTAssertTrue(hostBDevices.devices.contains { $0.label == "iPhone-Host-B-std" })
        XCTAssertFalse(hostBDevices.devices.contains { $0.label == "iPhone-Host-A-v1" })

        let profileBReadOnly = RemoteHostProfile(
            id: serverB.baseURL.absoluteString,
            label: "Real Host B ReadOnly",
            baseURL: serverB.baseURL,
            environmentId: pairBReadOnly.hostId,
            scope: .readonly
        )
        try await profileStore.saveProfile(profileBReadOnly, bearerToken: pairBReadOnly.token)
        _ = try await profileStore.selectProfile(id: profileBReadOnly.id)

        let recordCountBeforeReadOnly = RealServerForwardingGateProtocol.recorded().count
        let workspaceBReadOnly = liveRepo.workspace(for: profileBReadOnly)
        do {
            try await workspaceBReadOnly.addAccount(.claude, label: "ReadOnly-Should-Not-Write")
            XCTFail("Readonly profile must reject workspace write before network")
        } catch DomainError.serverRefused(let code, _) {
            XCTAssertEqual(code, "mobile_readonly")
        }
        do {
            _ = try await healthRepo.createOncallReproPlan(
                CreateOncallReproPlanInput(
                    title: "Readonly Repro",
                    incidentSummary: "Must be blocked"
                )
            )
            XCTFail("Readonly profile must reject repro plan creation before network")
        } catch DomainError.serverRefused(let code, _) {
            XCTAssertEqual(code, "mobile_readonly")
        }
        XCTAssertEqual(RealServerForwardingGateProtocol.recorded().count, recordCountBeforeReadOnly)

        let pairA2 = try await Self.pairMobile(server: serverA, scope: "mobile:standard", deviceName: "iPhone-Host-A-v2")
        try await profileStore.saveProfile(profileA, bearerToken: pairA2.token)
        _ = try await profileStore.selectProfile(id: profileA.id)

        let hostADevicesAfterReturn = try await surfaceRepo.fetchDevices()
        XCTAssertTrue(hostADevicesAfterReturn.devices.contains { $0.label == "iPhone-Host-A-v2" })
        XCTAssertFalse(hostADevicesAfterReturn.devices.contains { $0.label == "iPhone-Host-B-std" })

        let hostAFailoverAfterReturn = try await failoverRepo.load()
        let hostALabels = Set(hostAFailoverAfterReturn.accounts.map(\.label))
        XCTAssertTrue(hostALabels.contains("HostA-claude"))
        XCTAssertTrue(hostALabels.contains("HostA-codex"))
        XCTAssertTrue(hostALabels.contains("HostA-agy"))
        XCTAssertFalse(hostALabels.contains("HostB-claude"))
        XCTAssertFalse(hostALabels.contains("HostB-codex"))
        XCTAssertFalse(hostALabels.contains("HostB-agy"))

        let allRecords = RealServerForwardingGateProtocol.recorded()
        let allowedTokensA: Set<String> = ["Bearer \(pairA1.token)", "Bearer \(pairA2.token)"]
        let allowedTokensB: Set<String> = ["Bearer \(pairBStd.token)", "Bearer \(pairBReadOnly.token)"]

        let recordsA = allRecords.filter { $0.port == portA }
        let recordsB = allRecords.filter { $0.port == portB }
        XCTAssertFalse(recordsA.isEmpty)
        XCTAssertFalse(recordsB.isEmpty)
        for record in recordsA {
            XCTAssertTrue(
                allowedTokensA.contains(record.authorization ?? ""),
                "Cross-host token leak to Host A on \(record.path): \(String(describing: record.authorization))"
            )
        }
        for record in recordsB {
            XCTAssertTrue(
                allowedTokensB.contains(record.authorization ?? ""),
                "Cross-host token leak to Host B on \(record.path): \(String(describing: record.authorization))"
            )
        }
        await serverB.stop()
        await serverA.stop()
        } catch {
            await serverB.stop()
            await serverA.stop()
            throw error
        }
    }

    @MainActor
    func testRevokedDeviceDisconnectDeletesLocalProfile() async throws {
        guard let rawServerBin = ProcessInfo.processInfo.environment["AFDESK_SERVER_BIN"]?
            .trimmingCharacters(in: .whitespacesAndNewlines),
              !rawServerBin.isEmpty,
              FileManager.default.isExecutableFile(atPath: rawServerBin) else {
            return XCTFail("AFDESK_SERVER_BIN must point to an executable af-desk-server binary")
        }
        let migrationsDir = repoRootFromTestFile()
            .appendingPathComponent("server-rs/crates/af-desk-db/migrations", isDirectory: true)
        let server = try RealAfDeskServerHandle.start(
            serverBinPath: rawServerBin,
            migrationsDir: migrationsDir
        )
        defer {
            Container.shared.manager.reset()
            Scope.singleton.reset()
        }
        var caught: Error?
        do {
            let (setupStatus, _) = try await Self.requestJSON(
                method: "POST",
                url: server.baseURL.appendingPathComponent("/api/setup/complete"),
                token: server.token,
                body: [:]
            )
            XCTAssertLessThan(setupStatus, 300)
            let paired = try await Self.pairMobile(server: server, scope: "mobile:standard", deviceName: "iPhone-Revoke")

            let apiClient = AgentFlowAPIClient()
            let tokenStore = RealServerTokenStore()
            let profileStore = RemoteProfileStore(tokenStore: tokenStore, apiClient: apiClient)
            let profile = RemoteHostProfile(
                id: server.baseURL.absoluteString,
                label: "Revoke Target",
                baseURL: server.baseURL,
                environmentId: paired.hostId,
                scope: .standard
            )
            try await profileStore.saveProfile(profile, bearerToken: paired.token)
            _ = try await profileStore.selectProfile(id: profile.id)

            Container.shared.manager.reset()
            Scope.singleton.reset()
            Container.shared.apiClient.register { apiClient }
            Container.shared.remoteProfileStore.register { profileStore }
            Container.shared.biometricSigner.register { RealServerStubSigner() }
            let stores = AppStores(receivesSystemNotifications: false)

            stores.connection.send(.load)
            for _ in 0..<200 {
                if stores.connection.state.activeProfile?.id == profile.id { break }
                try await Task.sleep(for: .milliseconds(50))
            }
            XCTAssertEqual(stores.connection.state.activeProfile?.id, profile.id)

            let (revokeStatus, _) = try await Self.requestJSON(
                method: "DELETE",
                url: server.baseURL.appendingPathComponent("/api/mobile/devices/current"),
                token: paired.token,
                body: nil
            )
            XCTAssertLessThan(revokeStatus, 300)
            let (probeStatus, _) = try await Self.requestJSON(
                method: "GET",
                url: server.baseURL.appendingPathComponent("/api/mobile/devices"),
                token: paired.token,
                body: nil
            )
            XCTAssertEqual(probeStatus, 401)

            stores.connection.send(.loadDevices)
            for _ in 0..<200 {
                if stores.connection.state.requiresRepair { break }
                try await Task.sleep(for: .milliseconds(50))
            }
            XCTAssertTrue(stores.connection.state.requiresRepair)

            stores.connection.send(.disconnectThisDevice)
            for _ in 0..<200 {
                if stores.connection.state.profiles.isEmpty && stores.connection.state.activeProfile == nil { break }
                try await Task.sleep(for: .milliseconds(50))
            }
            XCTAssertTrue(stores.connection.state.profiles.isEmpty)
            XCTAssertNil(stores.connection.state.activeProfile)
            XCTAssertNil(stores.connection.state.disconnectError)
            let remaining = await profileStore.loadProfiles()
            XCTAssertEqual(remaining, [])
            let storedToken = await profileStore.bearerToken(for: profile.id)
            XCTAssertNil(storedToken)
            XCTAssertNil(tokenStore.loadToken(forKey: "token.\(profile.id)"))
        } catch {
            caught = error
        }
        await server.stop()
        if let caught { throw caught }
    }
}
#endif
