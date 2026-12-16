@testable import AgentFlowData
import AgentFlowDomain
import CryptoKit
import Foundation
import XCTest

private final class IsolatedHostTokenStore: SecureTokenStore, @unchecked Sendable {
    private let lock = NSLock()
    private var tokens: [String: String] = [:]

    func saveToken(_ token: String, forKey key: String) throws {
        lock.lock()
        tokens[key] = token
        lock.unlock()
    }

    func loadToken(forKey key: String) -> String? {
        lock.lock()
        defer { lock.unlock() }
        return tokens[key]
    }

    func deleteToken(forKey key: String) {
        lock.lock()
        tokens.removeValue(forKey: key)
        lock.unlock()
    }
}

private struct HostIsolationStubSigner: BiometricSigner {
    var isHardwareSecureEnclaveAvailable: Bool { true }
    func existingPublicKey() -> String? { nil }
    func createKeyIfNeeded() throws -> String { "stub-key" }
    func sign(payload: String, reason: String) async -> Result<String, DomainError> { .success("sig") }
}

private struct RecordedHostRequest: Sendable {
    let method: String
    let host: String
    let path: String
    let authorization: String?
}

private final class HostSwitchURLProtocol: URLProtocol, @unchecked Sendable {
    private static let lock = NSLock()
    nonisolated(unsafe) private static var handler: (@Sendable (URLRequest) async throws -> (HTTPURLResponse, Data))?
    nonisolated(unsafe) private static var records: [RecordedHostRequest] = []
    private var loadTask: Task<Void, Never>?

    static func configure(_ block: @escaping @Sendable (URLRequest) async throws -> (HTTPURLResponse, Data)) {
        lock.lock()
        handler = block
        records = []
        lock.unlock()
    }

    static func recorded() -> [RecordedHostRequest] {
        lock.lock()
        defer { lock.unlock() }
        return records
    }

    override class func canInit(with request: URLRequest) -> Bool { true }
    override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }

    override func startLoading() {
        let currentRequest = request
        let entry = RecordedHostRequest(
            method: currentRequest.httpMethod ?? "GET",
            host: currentRequest.url?.host ?? "",
            path: currentRequest.url?.path ?? "",
            authorization: currentRequest.value(forHTTPHeaderField: "Authorization")
        )
        Self.lock.lock()
        Self.records.append(entry)
        let active = Self.handler
        Self.lock.unlock()

        guard let active else {
            client?.urlProtocol(self, didFailWithError: URLError(.badURL))
            return
        }

        let owner: HostSwitchURLProtocol = self
        let work: @Sendable () async -> Void = { [owner, active, currentRequest] in
            do {
                let (response, data) = try await active(currentRequest)
                guard !Task.isCancelled else { return }
                owner.client?.urlProtocol(owner, didReceive: response, cacheStoragePolicy: .notAllowed)
                owner.client?.urlProtocol(owner, didLoad: data)
                owner.client?.urlProtocolDidFinishLoading(owner)
            } catch {
                guard !Task.isCancelled else { return }
                owner.client?.urlProtocol(owner, didFailWithError: error)
            }
        }
        loadTask = Task(operation: work)
    }

    override func stopLoading() {
        loadTask?.cancel()
        loadTask = nil
    }
}

private actor AsyncSwitchGate {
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

final class HostSwitchIsolationTests: XCTestCase {
    private let defaultsProfilesKey = "agentflow.remote.profiles.v1"
    private let defaultsActiveKey = "agentflow.remote.activeProfileId.v1"

    override func setUp() {
        super.setUp()
        UserDefaults.standard.removeObject(forKey: defaultsProfilesKey)
        UserDefaults.standard.removeObject(forKey: defaultsActiveKey)
    }

    override func tearDown() {
        UserDefaults.standard.removeObject(forKey: defaultsProfilesKey)
        UserDefaults.standard.removeObject(forKey: defaultsActiveKey)
        super.tearDown()
    }

    private static func makeHTTPResponse(_ url: URL, status: Int = 200, headers: [String: String] = ["Content-Type": "application/json"]) throws -> HTTPURLResponse {
        try XCTUnwrap(HTTPURLResponse(url: url, statusCode: status, httpVersion: "HTTP/1.1", headerFields: headers))
    }

    private func makeFixture() async throws -> (
        apiClient: AgentFlowAPIClient,
        profileStore: RemoteProfileStore,
        liveRepo: LiveAgentFlowRepository,
        surfaceRepo: LiveSurfaceRepository,
        hostModeRepo: LiveHostModeRepository,
        qaRepo: LiveQaRepository,
        healthRepo: LiveHealthStudioRepository,
        failoverRepo: LiveAccountFailoverRepository,
        profileA: RemoteHostProfile,
        profileB: RemoteHostProfile
    ) {
        let config = URLSessionConfiguration.ephemeral
        config.protocolClasses = [HostSwitchURLProtocol.self]
        let apiClient = AgentFlowAPIClient(session: URLSession(configuration: config))
        let tokenStore = IsolatedHostTokenStore()
        let profileStore = RemoteProfileStore(tokenStore: tokenStore, apiClient: apiClient)

        let urlA = try XCTUnwrap(URL(string: "https://host-a.tail.ts.net"))
        let urlB = try XCTUnwrap(URL(string: "https://host-b.tail.ts.net"))
        let profileA = RemoteHostProfile(
            id: urlA.absoluteString,
            label: "Host A",
            baseURL: urlA,
            environmentId: "env-host-a",
            scope: .standard
        )
        let profileB = RemoteHostProfile(
            id: urlB.absoluteString,
            label: "Host B",
            baseURL: urlB,
            environmentId: "env-host-b",
            scope: .standard
        )
        try await profileStore.saveProfile(profileA, bearerToken: "tok_host_a")
        try await profileStore.saveProfile(profileB, bearerToken: "tok_host_b")
        _ = try await profileStore.selectProfile(id: profileA.id)

        let liveRepo = LiveAgentFlowRepository(apiClient: apiClient, profileStore: profileStore, signer: HostIsolationStubSigner())
        let surfaceRepo = LiveSurfaceRepository(apiClient: apiClient, profileStore: profileStore, approvals: liveRepo)
        let hostModeRepo = LiveHostModeRepository(apiClient: apiClient, profileStore: profileStore)
        let qaRepo = LiveQaRepository(apiClient: apiClient, profileStore: profileStore)
        let healthRepo = LiveHealthStudioRepository(apiClient: apiClient, profileStore: profileStore)
        let failoverRepo = LiveAccountFailoverRepository(apiClient: apiClient, profileStore: profileStore)

        return (apiClient, profileStore, liveRepo, surfaceRepo, hostModeRepo, qaRepo, healthRepo, failoverRepo, profileA, profileB)
    }

    func testFetchBoardAbortsBeforeApprovalsAndNeverMixesAcrossHostSwitch() async throws {
        let fixture = try await makeFixture()
        let gate = AsyncSwitchGate()

        HostSwitchURLProtocol.configure { request in
            let url = try XCTUnwrap(request.url)
            if url.path == "/api/af/state" {
                await gate.pause()
                return (try Self.makeHTTPResponse(url), Data(#"{"projects":[],"runs":[]}"#.utf8))
            }
            return (try Self.makeHTTPResponse(url), Data(#"{"approvals":[],"cards":[]}"#.utf8))
        }

        let task = Task {
            try await fixture.surfaceRepo.fetchBoard()
        }

        await gate.waitUntilEntered()
        _ = try await fixture.profileStore.selectProfile(id: fixture.profileB.id)
        await gate.release()

        do {
            _ = try await task.value
            XCTFail("Delayed Host A board response must not return after switching to Host B")
        } catch let error as DomainError {
            XCTAssertEqual(error, .noActiveProfile)
        }

        let recorded = HostSwitchURLProtocol.recorded()
        XCTAssertEqual(recorded.map(\.path), ["/api/af/state"])
        XCTAssertEqual(recorded.map(\.host), ["host-a.tail.ts.net"])
        XCTAssertEqual(recorded.map(\.authorization), ["Bearer tok_host_a"])
    }

    func testFetchBoardStopsBetweenApprovalsAndInboxWhenHostSwitchesMidWay() async throws {
        let fixture = try await makeFixture()
        let gate = AsyncSwitchGate()

        HostSwitchURLProtocol.configure { request in
            let url = try XCTUnwrap(request.url)
            if url.path == "/api/af/state" {
                return (try Self.makeHTTPResponse(url), Data(#"{"projects":[],"runs":[]}"#.utf8))
            }
            if url.path == "/api/bots/approvals" {
                await gate.pause()
                return (try Self.makeHTTPResponse(url), Data(#"{"approvals":[],"cards":[]}"#.utf8))
            }
            return (try Self.makeHTTPResponse(url), Data(#"[]"#.utf8))
        }

        let task = Task {
            try await fixture.surfaceRepo.fetchBoard()
        }

        await gate.waitUntilEntered()
        _ = try await fixture.profileStore.selectProfile(id: fixture.profileB.id)
        await gate.release()

        do {
            _ = try await task.value
            XCTFail("Board fetch must reject when host switches during approvals call")
        } catch let error as DomainError {
            XCTAssertEqual(error, .noActiveProfile)
        }

        let recorded = HostSwitchURLProtocol.recorded()
        XCTAssertEqual(recorded.map(\.path), ["/api/af/state", "/api/bots/approvals"])
        XCTAssertTrue(recorded.allSatisfy { $0.host == "host-a.tail.ts.net" && $0.authorization == "Bearer tok_host_a" })
    }

    func testDelayedUnauthorizedFromHostADoesNotPropagateToHostBAcrossRepositories() async throws {
        let fixture = try await makeFixture()
        let workspaceA = fixture.liveRepo.workspace(for: fixture.profileA)

        let scenarios: [(String, @Sendable () async throws -> Void)] = [
            ("notifications", { _ = try await fixture.surfaceRepo.fetchNotifications() }),
            ("incidents", { _ = try await fixture.surfaceRepo.fetchIncidents() }),
            ("devices", { _ = try await fixture.surfaceRepo.fetchDevices() }),
            ("hostStatus", { _ = try await fixture.hostModeRepo.fetchHostStatus() }),
            ("qaNodes", { _ = try await fixture.qaRepo.fetchQaNodes() }),
            ("healthSummary", { _ = try await fixture.healthRepo.fetchBotSkillHealthSummary(days: 7) }),
            ("accountFailover", { _ = try await fixture.failoverRepo.load() }),
            ("workspaceSearch", { _ = try await workspaceA.search("query", projectId: nil, cursor: nil) }),
            ("workspaceModelSettings", { _ = try await workspaceA.modelSettings() })
        ]

        for (label, operation) in scenarios {
            _ = try await fixture.profileStore.selectProfile(id: fixture.profileA.id)
            let gate = AsyncSwitchGate()

            HostSwitchURLProtocol.configure { request in
                let url = try XCTUnwrap(request.url)
                await gate.pause()
                return (
                    try Self.makeHTTPResponse(url, status: 401),
                    Data(#"{"error":{"code":"unauthorized","message":"expired on A"}}"#.utf8)
                )
            }

            let task = Task {
                try await operation()
            }
            await gate.waitUntilEntered()
            _ = try await fixture.profileStore.selectProfile(id: fixture.profileB.id)
            await gate.release()

            do {
                try await task.value
                XCTFail("Scenario \(label) must reject delayed Host A 401 after switching to Host B")
            } catch let error as DomainError {
                XCTAssertEqual(error, .noActiveProfile, "Scenario \(label) must not surface Host A unauthorized onto Host B")
            }

            let recorded = HostSwitchURLProtocol.recorded()
            XCTAssertFalse(recorded.isEmpty, "Scenario \(label) should have fired request to Host A")
            XCTAssertTrue(recorded.allSatisfy { $0.host == "host-a.tail.ts.net" && $0.authorization == "Bearer tok_host_a" })
        }
    }

    func testTokenRotationOnSameHostRejectsStaleInFlightResponse() async throws {
        let fixture = try await makeFixture()
        let gate = AsyncSwitchGate()

        HostSwitchURLProtocol.configure { request in
            let url = try XCTUnwrap(request.url)
            await gate.pause()
            return (
                try Self.makeHTTPResponse(url),
                Data(#"{"devices":[{"id":"d-old","label":"Old Device","is_current":true}],"push":{"apns":false,"fcm":false}}"#.utf8)
            )
        }

        let task = Task {
            try await fixture.surfaceRepo.fetchDevices()
        }

        await gate.waitUntilEntered()
        try await fixture.profileStore.saveProfile(fixture.profileA, bearerToken: "tok_host_a_rotated")
        await gate.release()

        do {
            _ = try await task.value
            XCTFail("Stale response signed by rotated token must be discarded")
        } catch let error as DomainError {
            XCTAssertEqual(error, .noActiveProfile)
        }

        XCTAssertEqual(HostSwitchURLProtocol.recorded().map(\.authorization), ["Bearer tok_host_a"])
    }

    func testSaveVisionAbortsBeforePutWhenHostSwitchesDuringInitialGet() async throws {
        let fixture = try await makeFixture()
        let workspaceA = fixture.liveRepo.workspace(for: fixture.profileA)
        let gate = AsyncSwitchGate()

        HostSwitchURLProtocol.configure { request in
            let url = try XCTUnwrap(request.url)
            if request.httpMethod == "GET" {
                await gate.pause()
                return (try Self.makeHTTPResponse(url), Data(#"{"projectId":"p1","vision":"original"}"#.utf8))
            }
            XCTFail("PUT must not be dispatched after host switched")
            return (try Self.makeHTTPResponse(url), Data(#"{"projectId":"p1","vision":"draft"}"#.utf8))
        }

        let task = Task {
            try await workspaceA.saveVision("p1", original: "original", draft: "draft")
        }

        await gate.waitUntilEntered()
        _ = try await fixture.profileStore.selectProfile(id: fixture.profileB.id)
        await gate.release()

        do {
            try await task.value
            XCTFail("saveVision must abort when host switches during GET")
        } catch let error as DomainError {
            XCTAssertEqual(error, .noActiveProfile)
        }

        let recorded = HostSwitchURLProtocol.recorded()
        XCTAssertEqual(recorded.map(\.method), ["GET"])
        XCTAssertEqual(recorded.map(\.host), ["host-a.tail.ts.net"])
        XCTAssertEqual(recorded.map(\.authorization), ["Bearer tok_host_a"])
    }

    func testAccountFailoverSeparatesClaudeCodexAgyAcrossHostSwitchAndNeverLeaksTokens() async throws {
        let fixture = try await makeFixture()
        let gate = AsyncSwitchGate()

        HostSwitchURLProtocol.configure { request in
            let url = try XCTUnwrap(request.url)
            let isHostA = url.host == "host-a.tail.ts.net"
            if isHostA {
                XCTAssertEqual(request.value(forHTTPHeaderField: "Authorization"), "Bearer tok_host_a")
            } else {
                XCTAssertEqual(request.value(forHTTPHeaderField: "Authorization"), "Bearer tok_host_b")
            }

            if isHostA && url.path == "/api/snapshot" {
                await gate.pause()
            }

            if url.path == "/api/snapshot" {
                let body = isHostA
                    ? #"{"seq":1,"serverVersion":"1.0","settings":{"providers":{"accountFailover":{"claude":{"autoSwitchOnLimit":true,"backupAccountIds":["a-claude-backup"]},"codex":{"autoSwitchOnLimit":false,"backupAccountIds":[]},"agy":{"autoSwitchOnLimit":false,"backupAccountIds":[]}}}}}"#
                    : #"{"seq":2,"serverVersion":"1.0","settings":{"providers":{"accountFailover":{"claude":{"autoSwitchOnLimit":false,"backupAccountIds":[]},"codex":{"autoSwitchOnLimit":true,"backupAccountIds":["b-codex-backup"]},"agy":{"autoSwitchOnLimit":true,"backupAccountIds":["b-agy-backup"]}}}}}"#
                return (try Self.makeHTTPResponse(url), Data(body.utf8))
            }

            if url.path == "/api/provider-accounts" {
                let body = isHostA
                    ? #"{"accounts":[{"id":"a-claude","account":{"id":"a-claude","providerKind":"claude","label":"HostA Claude"}},{"id":"a-codex","account":{"id":"a-codex","providerKind":"codex","label":"HostA Codex"}},{"id":"a-agy","account":{"id":"a-agy","providerKind":"agy","label":"HostA Agy"}}]}"#
                    : #"{"accounts":[{"id":"b-claude","account":{"id":"b-claude","providerKind":"claude","label":"HostB Claude"}},{"id":"b-codex","account":{"id":"b-codex","providerKind":"codex","label":"HostB Codex"}},{"id":"b-agy","account":{"id":"b-agy","providerKind":"agy","label":"HostB Agy"}}]}"#
                return (try Self.makeHTTPResponse(url), Data(body.utf8))
            }

            return (try Self.makeHTTPResponse(url), Data(#"{"windows":[]}"#.utf8))
        }

        let hostALoad = Task {
            try await fixture.failoverRepo.load()
        }

        await gate.waitUntilEntered()
        _ = try await fixture.profileStore.selectProfile(id: fixture.profileB.id)
        let hostBSnapshot = try await fixture.failoverRepo.load()
        await gate.release()

        do {
            _ = try await hostALoad.value
            XCTFail("Delayed Host A account failover load must be rejected after switch to Host B")
        } catch let error as DomainError {
            XCTAssertEqual(error, .noActiveProfile)
        }

        XCTAssertEqual(Set(hostBSnapshot.accounts.map(\.id)), ["b-claude", "b-codex", "b-agy"])
        XCTAssertEqual(hostBSnapshot.accounts.first { $0.provider == .claude }?.label, "HostB Claude")
        XCTAssertEqual(hostBSnapshot.accounts.first { $0.provider == .codex }?.label, "HostB Codex")
        XCTAssertEqual(hostBSnapshot.accounts.first { $0.provider == .agy }?.label, "HostB Agy")
        XCTAssertEqual(hostBSnapshot.policies[.claude]?.autoSwitchOnLimit, false)
        XCTAssertEqual(hostBSnapshot.policies[.codex]?.autoSwitchOnLimit, true)
        XCTAssertEqual(hostBSnapshot.policies[.agy]?.autoSwitchOnLimit, true)

        let recorded = HostSwitchURLProtocol.recorded()
        XCTAssertTrue(recorded.filter { $0.host == "host-a.tail.ts.net" }.allSatisfy { $0.authorization == "Bearer tok_host_a" })
        XCTAssertTrue(recorded.filter { $0.host == "host-b.tail.ts.net" }.allSatisfy { $0.authorization == "Bearer tok_host_b" })
        XCTAssertEqual(recorded.filter { $0.host == "host-a.tail.ts.net" }.map(\.path), ["/api/snapshot"])
    }

    func testQueuedEvidenceImageAndQaArtifactAbortBeforeNetworkAfterHostSwitch() async throws {
        let fixture = try await makeFixture()
        let imageGate = BoundedConcurrencyGate(maxConcurrent: 1)
        let artifactGate = BoundedConcurrencyGate(maxConcurrent: 1)
        let surfaceRepo = LiveSurfaceRepository(
            apiClient: fixture.apiClient,
            profileStore: fixture.profileStore,
            approvals: fixture.liveRepo,
            imageGate: imageGate
        )
        let qaRepo = LiveQaRepository(
            apiClient: fixture.apiClient,
            profileStore: fixture.profileStore,
            artifactGate: artifactGate
        )

        let bytes = Data("img".utf8)
        let sha = SHA256.hash(data: bytes).map { String(format: "%02x", $0) }.joined()
        let evidenceItem = VisualEvidenceItem(
            id: "art-1",
            kind: "screenshot",
            mimeType: "image/png",
            sha256: sha,
            capturedAt: "2026-12-13T00:00:00Z",
            evidenceId: "ev-1"
        )
        let qaArtifact = QaArtifact(
            artifactId: "qa-art-1",
            kind: "screenshot",
            relPath: "a.png",
            sha256: sha,
            bytes: bytes.count
        )

        HostSwitchURLProtocol.configure { request in
            XCTFail("Queued request must abort before hitting network after host switch")
            return (try Self.makeHTTPResponse(XCTUnwrap(request.url)), bytes)
        }

        let holdImage = AsyncSwitchGate()
        let imageBlocker = Task {
            try await imageGate.withPermit {
                await holdImage.pause()
            }
        }
        await holdImage.waitUntilEntered()

        let queuedImage = Task {
            try await surfaceRepo.fetchEvidenceImage(evidenceItem)
        }

        let holdArtifact = AsyncSwitchGate()
        let artifactBlocker = Task {
            try await artifactGate.withPermit {
                await holdArtifact.pause()
            }
        }
        await holdArtifact.waitUntilEntered()

        let queuedArtifact = Task {
            try await qaRepo.fetchQaArtifactData(requestId: "req-1", platform: .ios, attempt: 1, artifact: qaArtifact)
        }

        try await Task.sleep(nanoseconds: 50_000_000)
        _ = try await fixture.profileStore.selectProfile(id: fixture.profileB.id)
        await holdImage.release()
        await holdArtifact.release()
        try await imageBlocker.value
        try await artifactBlocker.value

        do {
            _ = try await queuedImage.value
            XCTFail("Queued evidence image must throw noActiveProfile after host switch")
        } catch let error as DomainError {
            XCTAssertEqual(error, .noActiveProfile)
        }

        do {
            _ = try await queuedArtifact.value
            XCTFail("Queued QA artifact must throw noActiveProfile after host switch")
        } catch let error as DomainError {
            XCTAssertEqual(error, .noActiveProfile)
        }

        XCTAssertTrue(HostSwitchURLProtocol.recorded().isEmpty)
    }
}
