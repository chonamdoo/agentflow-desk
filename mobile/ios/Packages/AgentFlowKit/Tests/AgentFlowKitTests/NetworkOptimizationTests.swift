import AgentFlowAGUI
@testable import AgentFlowData
import AgentFlowDomain
@testable import AgentFlowFeatures
import Foundation
import XCTest

private final class NetOptTokenStore: SecureTokenStore, @unchecked Sendable {
    private let lock = NSLock()
    private var tokens: [String: String] = [:]

    func saveToken(_ token: String, forKey key: String) throws {
        lock.withLock { tokens[key] = token }
    }

    func loadToken(forKey key: String) -> String? {
        lock.withLock { tokens[key] }
    }

    func deleteToken(forKey key: String) {
        lock.withLock { _ = tokens.removeValue(forKey: key) }
    }
}

private final class NetOptMockSocket: DeskWebSocketConnection, @unchecked Sendable {
    private let lock = NSLock()
    private var queue: [URLSessionWebSocketTask.Message]
    private var pendingError: Error?
    private var waiters: [CheckedContinuation<URLSessionWebSocketTask.Message, Error>] = []
    private var closed = false
    private let respondToPing: Bool
    private let mockCloseCodeRawValue: Int
    private(set) var cancelCodes: [URLSessionWebSocketTask.CloseCode] = []
    private(set) var pingCount = 0

    var closeCodeRawValue: Int { mockCloseCodeRawValue }

    init(
        initialMessages: [String] = [],
        respondToPing: Bool = true,
        closeCodeRawValue: Int = URLSessionWebSocketTask.CloseCode.invalid.rawValue
    ) {
        self.queue = initialMessages.map { .string($0) }
        self.respondToPing = respondToPing
        self.mockCloseCodeRawValue = closeCodeRawValue
    }

    func sendPing(pongReceiveHandler: @escaping @Sendable (Error?) -> Void) {
        let shouldRespond = lock.withLock { () -> Bool in
            pingCount += 1
            return respondToPing
        }
        if shouldRespond {
            pongReceiveHandler(nil)
        }
    }

    func resume() {}

    func enqueue(_ text: String) {
        let waiter: CheckedContinuation<URLSessionWebSocketTask.Message, Error>? = lock.withLock {
            if !waiters.isEmpty {
                return waiters.removeFirst()
            }
            queue.append(.string(text))
            return nil
        }
        waiter?.resume(returning: .string(text))
    }

    func fail(_ error: Error) {
        let pending: [CheckedContinuation<URLSessionWebSocketTask.Message, Error>] = lock.withLock {
            let current = waiters
            waiters.removeAll()
            if current.isEmpty {
                pendingError = error
            }
            return current
        }
        for waiter in pending {
            waiter.resume(throwing: error)
        }
    }

    func receive() async throws -> URLSessionWebSocketTask.Message {
        enum Immediate {
            case message(URLSessionWebSocketTask.Message)
            case error(Error)
        }
        let immediate: Immediate? = lock.withLock {
            if !queue.isEmpty {
                return .message(queue.removeFirst())
            }
            if let error = pendingError {
                pendingError = nil
                return .error(error)
            }
            return nil
        }
        if let immediate {
            switch immediate {
            case .message(let message):
                return message
            case .error(let error):
                throw error
            }
        }
        return try await withCheckedThrowingContinuation { continuation in
            let alreadyClosed = lock.withLock { () -> Bool in
                if closed {
                    return true
                }
                waiters.append(continuation)
                return false
            }
            if alreadyClosed {
                continuation.resume(throwing: CancellationError())
            }
        }
    }

    func send(_ message: URLSessionWebSocketTask.Message) async throws {}

    func cancel(with closeCode: URLSessionWebSocketTask.CloseCode, reason: Data?) {
        let pending: [CheckedContinuation<URLSessionWebSocketTask.Message, Error>] = lock.withLock {
            cancelCodes.append(closeCode)
            closed = true
            let current = waiters
            waiters.removeAll()
            return current
        }
        for waiter in pending {
            waiter.resume(throwing: CancellationError())
        }
    }
}

private final class NetOptBiometricSigner: BiometricSigner, @unchecked Sendable {
    var isHardwareSecureEnclaveAvailable: Bool { false }
    func existingPublicKey() -> String? { nil }
    func createKeyIfNeeded() throws -> String { "pub" }
    func sign(payload: String, reason: String) async -> Result<String, DomainError> { .success("sig") }
}

private final class NetOptURLProtocolState: @unchecked Sendable {
    let lock = NSLock()
    var requestCount = 0
    var seenIfNoneMatch: [String?] = []
    var handler: (@Sendable (URLRequest, Int) -> NetOptURLProtocol.Reply)?
}

private final class NetOptSocketBox: @unchecked Sendable {
    private let lock = NSLock()
    private var sockets: [NetOptMockSocket] = []

    func append(_ socket: NetOptMockSocket) {
        lock.withLock { sockets.append(socket) }
    }

    var first: NetOptMockSocket? {
        lock.withLock { sockets.first }
    }
}

private final class NetOptDelayBox: @unchecked Sendable {
    private let lock = NSLock()
    private var delays: [Double] = []

    func append(_ delay: Double) {
        lock.withLock { delays.append(delay) }
    }

    var count: Int {
        lock.withLock { delays.count }
    }

    var snapshot: [Double] {
        lock.withLock { delays }
    }
}

private final class NetOptURLProtocol: URLProtocol, @unchecked Sendable {
    struct Reply: Sendable {
        let statusCode: Int
        let headers: [String: String]
        let body: Data
        let delayNanoseconds: UInt64
    }

    private static let state = NetOptURLProtocolState()

    static func reset(handler: @escaping @Sendable (URLRequest, Int) -> Reply) {
        state.lock.withLock {
            state.requestCount = 0
            state.seenIfNoneMatch = []
            state.handler = handler
        }
    }

    static func snapshotState() -> (count: Int, ifNoneMatchHeaders: [String?]) {
        state.lock.withLock { (state.requestCount, state.seenIfNoneMatch) }
    }

    static func makeSession() -> URLSession {
        let config = URLSessionConfiguration.ephemeral
        config.protocolClasses = [NetOptURLProtocol.self]
        return URLSession(configuration: config)
    }

    override class func canInit(with request: URLRequest) -> Bool { true }
    override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }

    override func startLoading() {
        let capturedRequest = request
        let (index, currentHandler) = Self.state.lock.withLock { () -> (Int, (@Sendable (URLRequest, Int) -> Reply)?) in
            Self.state.requestCount += 1
            Self.state.seenIfNoneMatch.append(capturedRequest.value(forHTTPHeaderField: "If-None-Match"))
            return (Self.state.requestCount, Self.state.handler)
        }
        guard let url = capturedRequest.url, let currentHandler else {
            client?.urlProtocol(self, didFailWithError: URLError(.badServerResponse))
            return
        }
        DispatchQueue.global().async {
            let reply = currentHandler(capturedRequest, index)
            if reply.delayNanoseconds > 0 {
                Thread.sleep(forTimeInterval: Double(reply.delayNanoseconds) / 1_000_000_000.0)
            }
            guard let response = HTTPURLResponse(
                url: url,
                statusCode: reply.statusCode,
                httpVersion: "HTTP/1.1",
                headerFields: reply.headers
            ) else {
                self.client?.urlProtocol(self, didFailWithError: URLError(.badServerResponse))
                return
            }
            self.client?.urlProtocol(self, didReceive: response, cacheStoragePolicy: .notAllowed)
            if !reply.body.isEmpty {
                self.client?.urlProtocol(self, didLoad: reply.body)
            }
            self.client?.urlProtocolDidFinishLoading(self)
        }
    }

    override func stopLoading() {}
}

final class NetworkOptimizationTests: XCTestCase {
    private struct TestSnapshot: Codable, Equatable, Sendable {
        let rev: Int
        let label: String
    }

    private func makeProfileStore(host: String, id: String = "host-opt") async throws -> (RemoteProfileStore, RemoteHostProfile) {
        let baseURL = try XCTUnwrap(URL(string: host))
        let store = RemoteProfileStore(tokenStore: NetOptTokenStore(), apiClient: AgentFlowAPIClient())
        let profile = RemoteHostProfile(id: id, label: "Desk", baseURL: baseURL, scope: .standard)
        try await store.saveProfile(profile, bearerToken: "tok-1")
        _ = try await store.selectProfile(id: profile.id)
        return (store, profile)
    }

    private func waitUntil(timeoutSeconds: Double = 3.0, _ condition: @escaping @Sendable () -> Bool) async -> Bool {
        let deadline = Date().addingTimeInterval(timeoutSeconds)
        while Date() < deadline {
            if condition() { return true }
            try? await Task.sleep(for: .milliseconds(10))
        }
        return condition()
    }

    func testI1MultiplexesSixConcurrentSubscribersIntoSingleSocketAndClosesOnZeroRefs() async throws {
        let (profileStore, _) = try await makeProfileStore(host: "https://mux-unit.tail.ts.net")
        let socketBox = NetOptSocketBox()
        let client = LiveDeskRoomRealtimeClient(
            profileStore: profileStore,
            webSocketFactory: { _ in
                let socket = NetOptMockSocket(initialMessages: [#"{"type":"hello","protocolVersion":1,"seq":10}"#])
                socketBox.append(socket)
                return socket
            },
            retrySleep: { _ in }
        )

        final class Counter: @unchecked Sendable {
            let lock = NSLock()
            var workspace = 0
            var hostResources = 0
            var inbox = 0
        }
        let counter = Counter()

        let tasks: [Task<Void, Never>] = [
            Task {
                for await _ in client.streamWorkspaceEvents() {
                    counter.lock.withLock { counter.workspace += 1 }
                }
            },
            Task {
                for await _ in client.streamAccountFailoverEvents() {
                    break
                }
            },
            Task {
                for await _ in client.streamInboxEvents() {
                    counter.lock.withLock { counter.inbox += 1 }
                }
            },
            Task {
                for await _ in client.streamHostResourcesEvents() {
                    counter.lock.withLock { counter.hostResources += 1 }
                }
            },
            Task {
                for await _ in client.streamRoomEvents(roomId: "room-1") {
                    break
                }
            },
            Task {
                for await _ in client.streamSessionEvents(sessionId: "sess-1") {
                    break
                }
            }
        ]

        let subscribed = await waitUntil { client.hub.subscriberCount == 6 && client.hub.isSocketOpen }
        XCTAssertTrue(subscribed)
        XCTAssertEqual(client.hub.openedSocketCount, 1)
        XCTAssertEqual(client.hub.subscriberCount, 6)

        socketBox.first?.enqueue(#"{"type":"events","events":[{"seq":11,"type":"inbox.updated","payload":{}}]}"#)

        let fanout = await waitUntil {
            counter.lock.withLock {
                counter.workspace >= 1 && counter.hostResources >= 1 && counter.inbox >= 1
            }
        }
        XCTAssertTrue(fanout)

        let repo = LiveAgentFlowRepository(
            apiClient: AgentFlowAPIClient(),
            profileStore: profileStore,
            signer: NetOptBiometricSigner(),
            realtimeClient: client
        )
        let activeProfile = await profileStore.activeProfile()
        let active = try XCTUnwrap(activeProfile)
        let workspace = repo.workspace(for: active)
        let botClient = workspace.botDashboardMemoryClient()
        XCTAssertTrue(botClient.realtime.hub === client.hub)

        for task in tasks {
            task.cancel()
        }
        let drained = await waitUntil { client.hub.subscriberCount == 0 && !client.hub.isSocketOpen }
        XCTAssertTrue(drained)
        let firstSocket = socketBox.first
        XCTAssertEqual(firstSocket?.cancelCodes.contains(.normalClosure), true)
    }

    func testI1InvalidatingHubClosesSocketAndReconnectsOnEndpointChange() async throws {
        let (profileStore, _) = try await makeProfileStore(host: "https://mux-switch.tail.ts.net", id: "host-a")
        let client = LiveDeskRoomRealtimeClient(
            profileStore: profileStore,
            webSocketFactory: { _ in
                NetOptMockSocket(initialMessages: [#"{"type":"hello","protocolVersion":1,"seq":1}"#])
            },
            retrySleep: { _ in }
        )

        let task = Task {
            for await _ in client.streamWorkspaceEvents() {
                if Task.isCancelled { break }
            }
        }
        let openedFirst = await waitUntil { client.hub.openedSocketCount == 1 && client.hub.isSocketOpen }
        XCTAssertTrue(openedFirst)

        let nextURL = try XCTUnwrap(URL(string: "https://mux-switch-2.tail.ts.net"))
        let nextProfile = RemoteHostProfile(id: "host-b", label: "Desk B", baseURL: nextURL, scope: .standard)
        try await profileStore.saveProfile(nextProfile, bearerToken: "tok-2")
        _ = try await profileStore.selectProfile(id: nextProfile.id)
        client.invalidateHub()

        let openedSecond = await waitUntil { client.hub.openedSocketCount == 2 && client.hub.isSocketOpen }
        XCTAssertTrue(openedSecond)
        task.cancel()
        let drained = await waitUntil { client.hub.subscriberCount == 0 }
        XCTAssertTrue(drained)
    }

    func testI2CoalescesConcurrentSnapshotRequestsAndHandles304WithoutRedecode() async throws {
        let baseURL = try XCTUnwrap(URL(string: "https://snap-opt.tail.ts.net"))
        let payload = try JSONEncoder().encode(TestSnapshot(rev: 7, label: "ok"))
        NetOptURLProtocol.reset { _, index in
            if index == 1 {
                return .init(
                    statusCode: 200,
                    headers: ["ETag": "\"snap-v7\"", "Content-Type": "application/json"],
                    body: payload,
                    delayNanoseconds: 60_000_000
                )
            }
            if index == 2 {
                return .init(
                    statusCode: 304,
                    headers: ["ETag": "\"snap-v7\""],
                    body: Data(),
                    delayNanoseconds: 0
                )
            }
            let nextPayload = try! JSONEncoder().encode(TestSnapshot(rev: 8, label: "fresh"))
            return .init(
                statusCode: 200,
                headers: ["ETag": "\"snap-v8\"", "Content-Type": "application/json"],
                body: nextPayload,
                delayNanoseconds: 0
            )
        }

        let api = AgentFlowAPIClient(session: NetOptURLProtocol.makeSession())
        let results = try await withThrowingTaskGroup(of: TestSnapshot.self) { group in
            for _ in 0..<6 {
                group.addTask {
                    try await api.get(baseURL: baseURL, path: "/api/snapshot", bearerToken: "tok-a")
                }
            }
            var collected: [TestSnapshot] = []
            for try await item in group {
                collected.append(item)
            }
            return collected
        }
        XCTAssertEqual(results.count, 6)
        XCTAssertTrue(results.allSatisfy { $0 == TestSnapshot(rev: 7, label: "ok") })
        let afterCoalesce = NetOptURLProtocol.snapshotState()
        XCTAssertEqual(afterCoalesce.count, 1)
        XCTAssertEqual(afterCoalesce.ifNoneMatchHeaders, [nil])

        let stats1 = await api.snapshotCacheStats()
        XCTAssertEqual(stats1.networkRequests, 1)
        XCTAssertEqual(stats1.coalescedHits, 5)
        XCTAssertEqual(stats1.decodeCount, 1)

        let cachedHit: TestSnapshot = try await api.get(baseURL: baseURL, path: "/api/snapshot", bearerToken: "tok-a")
        XCTAssertEqual(cachedHit, TestSnapshot(rev: 7, label: "ok"))
        let after304 = NetOptURLProtocol.snapshotState()
        XCTAssertEqual(after304.count, 2)
        XCTAssertEqual(after304.ifNoneMatchHeaders, [nil, "\"snap-v7\""])

        let stats2 = await api.snapshotCacheStats()
        XCTAssertEqual(stats2.notModifiedHits, 1)
        XCTAssertEqual(stats2.decodedCacheHits, 6)
        XCTAssertEqual(stats2.decodeCount, 1)

        let differentAuth: TestSnapshot = try await api.get(baseURL: baseURL, path: "/api/snapshot", bearerToken: "tok-b")
        XCTAssertEqual(differentAuth, TestSnapshot(rev: 8, label: "fresh"))
        let afterAuthSwitch = NetOptURLProtocol.snapshotState()
        XCTAssertEqual(afterAuthSwitch.count, 3)
        XCTAssertNil(afterAuthSwitch.ifNoneMatchHeaders[2])
    }

    @MainActor
    func testI2BackgroundPollPausesWhileWebsocketOpenOver60Seconds() async {
        final class ClockState: @unchecked Sendable {
            var elapsed: TimeInterval = 0
            var refreshes = 0
        }
        let openClock = ClockState()
        var stalenessChecks = 0
        await RootView.runSnapshotPollLoop(
            isRealtimeOpen: true,
            intervalSeconds: 20,
            sleep: { seconds in
                openClock.elapsed += seconds
                if openClock.elapsed > 60 { throw CancellationError() }
            },
            onCheckStaleness: { stalenessChecks += 1 },
            refresh: { openClock.refreshes += 1 }
        )
        XCTAssertEqual(openClock.refreshes, 0)
        XCTAssertEqual(stalenessChecks, 3)

        let closedClock = ClockState()
        await RootView.runSnapshotPollLoop(
            isRealtimeOpen: false,
            intervalSeconds: 20,
            sleep: { seconds in
                closedClock.elapsed += seconds
                if closedClock.elapsed > 60 { throw CancellationError() }
            },
            refresh: { closedClock.refreshes += 1 }
        )
        XCTAssertEqual(closedClock.refreshes, 3)
    }

    @MainActor
    func testI3ProjectSessionSyncLoopSkipsPollingWhenRealtimeConnected() async {
        final class Probe: @unchecked Sendable {
            var sleeps: [TimeInterval] = []
            var refreshes = 0
            var fetchCalls = 0
        }
        let session = ProjectSessionSummary(id: "sess-i3", projectId: "p1", title: "PM", status: "idle", role: "pm")
        let probe = Probe()
        let store = ProjectSessionStore(
            initialState: ProjectSessionState(sessionId: session.id, session: session, isRealtimeConnected: true),
            reducer: ProjectSessionReducer()
        ) { effect, dispatch in
            if case .fetchSession(_, let generation) = effect {
                probe.fetchCalls += 1
                dispatch(.loaded(ProjectSessionDetail(session: session, messages: []), generation: generation))
            }
        }

        await ProjectSessionView.runSyncLoop(
            sessionId: session.id,
            store: store,
            cachedSession: session,
            gateOnRealtimeConnected: true,
            sleep: { seconds in
                probe.sleeps.append(seconds)
                throw CancellationError()
            },
            onRefresh: { probe.refreshes += 1 }
        )
        XCTAssertEqual(probe.sleeps, [])
        XCTAssertEqual(probe.refreshes, 0)
        XCTAssertEqual(probe.fetchCalls, 0)

        ProjectSessionView.handleRealtimeEvent(.disconnected(sessionId: session.id), store: store)
        XCTAssertFalse(store.state.isRealtimeConnected)

        await ProjectSessionView.runSyncLoop(
            sessionId: session.id,
            store: store,
            cachedSession: session,
            gateOnRealtimeConnected: true,
            sleep: { seconds in
                probe.sleeps.append(seconds)
                if probe.sleeps.count >= 2 { throw CancellationError() }
            },
            onRefresh: { probe.refreshes += 1 }
        )
        XCTAssertEqual(probe.sleeps, [5, 5])
        XCTAssertEqual(probe.refreshes, 1)
        XCTAssertEqual(probe.fetchCalls, 1)

        ProjectSessionView.handleRealtimeEvent(.resync(sessionId: session.id), store: store) {
            probe.refreshes += 1
        }
        XCTAssertTrue(store.state.isRealtimeConnected)
        XCTAssertEqual(probe.refreshes, 2)
    }

    func testI4JitteredBackoffBoundsForRealtimeAndAgUiPolicies() async throws {
        var low = DeskRealtimeReconnectState()
        XCTAssertEqual(low.recordFailureDelaySeconds(jitterRatio: 0.2, randomUnit: { 0.0 }), 0.6, accuracy: 0.0001)
        XCTAssertEqual(low.recordFailureDelaySeconds(jitterRatio: 0.2, randomUnit: { 0.0 }), 1.2, accuracy: 0.0001)
        XCTAssertEqual(low.recordFailureDelaySeconds(jitterRatio: 0.2, randomUnit: { 0.0 }), 2.4, accuracy: 0.0001)

        var mid = DeskRealtimeReconnectState()
        XCTAssertEqual(mid.recordFailureDelaySeconds(jitterRatio: 0.2, randomUnit: { 0.5 }), 0.75, accuracy: 0.0001)
        XCTAssertEqual(mid.recordFailureDelaySeconds(jitterRatio: 0.2, randomUnit: { 0.5 }), 1.5, accuracy: 0.0001)

        var high = DeskRealtimeReconnectState()
        XCTAssertEqual(high.recordFailureDelaySeconds(jitterRatio: 0.2, randomUnit: { 1.0 }), 0.9, accuracy: 0.0001)
        XCTAssertEqual(high.recordFailureDelaySeconds(jitterRatio: 0.2, randomUnit: { 1.0 }), 1.8, accuracy: 0.0001)
        XCTAssertEqual(high.recordFailureDelaySeconds(jitterRatio: 0.2, randomUnit: { 1.0 }), 3.6, accuracy: 0.0001)
        for _ in 0..<10 {
            let delay = high.recordFailureDelaySeconds(jitterRatio: 0.2, randomUnit: { 1.0 })
            XCTAssertGreaterThan(delay, 0.0)
            XCTAssertLessThanOrEqual(delay, 15.0)
        }
        XCTAssertEqual(DeskRealtimeReconnectState.applyJitter(to: 15.0, jitterRatio: 0.2, maxDelay: 15.0, randomUnit: { 1.0 }), 15.0, accuracy: 0.0001)
        XCTAssertEqual(DeskRealtimeReconnectState.applyJitter(to: 15.0, jitterRatio: 0.2, maxDelay: 15.0, randomUnit: { 0.0 }), 12.0, accuracy: 0.0001)
        XCTAssertGreaterThan(DeskRealtimeReconnectState.applyJitter(to: 0.0001, jitterRatio: 1.0, maxDelay: 15.0, randomUnit: { 0.0 }), 0.0)

        let policy = AgUiReconnectPolicy(initialDelaySeconds: 1.0, maxDelaySeconds: 10.0, multiplier: 2.0, jitterRatio: 0.2)
        XCTAssertEqual(policy.jitteredDelaySeconds(forAttempt: 1, randomUnit: { 0.0 }), 0.8, accuracy: 0.0001)
        XCTAssertEqual(policy.jitteredDelaySeconds(forAttempt: 1, randomUnit: { 0.5 }), 1.0, accuracy: 0.0001)
        XCTAssertEqual(policy.jitteredDelaySeconds(forAttempt: 1, randomUnit: { 1.0 }), 1.2, accuracy: 0.0001)
        XCTAssertEqual(policy.jitteredDelaySeconds(forAttempt: 5, randomUnit: { 0.0 }), 8.0, accuracy: 0.0001)
        XCTAssertEqual(policy.jitteredDelaySeconds(forAttempt: 5, randomUnit: { 1.0 }), 10.0, accuracy: 0.0001)
        XCTAssertLessThanOrEqual(policy.jitteredDelaySeconds(forAttempt: 5, randomUnit: { 1.0 }), 10.0)

        let (profileStore, _) = try await makeProfileStore(host: "https://jitter-unit.tail.ts.net")
        let delayBox = NetOptDelayBox()
        let client = LiveDeskRoomRealtimeClient(
            profileStore: profileStore,
            webSocketFactory: { _ in
                let socket = NetOptMockSocket()
                socket.fail(URLError(.networkConnectionLost))
                return socket
            },
            retrySleep: { delay in
                delayBox.append(delay)
            },
            jitterRatio: 0.2,
            randomUnit: { 1.0 }
        )
        let streamTask = Task {
            for await _ in client.streamWorkspaceEvents() {
                if Task.isCancelled { break }
            }
        }
        let sawTwoRetries = await waitUntil { delayBox.count >= 2 }
        streamTask.cancel()
        XCTAssertTrue(sawTwoRetries)
        let delays = delayBox.snapshot
        XCTAssertEqual(delays[0], 0.9, accuracy: 0.0001)
        XCTAssertEqual(delays[1], 1.8, accuracy: 0.0001)
    }

    func testR2HalfOpenSocketPingTimeoutClosesAndReconnects() async throws {
        let (profileStore, _) = try await makeProfileStore(host: "https://ping-timeout.tail.ts.net")
        let socketBox = NetOptSocketBox()
        let client = LiveDeskRoomRealtimeClient(
            profileStore: profileStore,
            webSocketFactory: { _ in
                let socket = NetOptMockSocket(
                    initialMessages: [#"{"type":"hello","protocolVersion":1,"seq":5}"#],
                    respondToPing: false
                )
                socketBox.append(socket)
                return socket
            },
            retrySleep: { _ in },
            pingIdleIntervalSeconds: 0.03,
            pongTimeoutSeconds: 0.03
        )
        let eventBox = NetOptDelayBox()
        let task = Task {
            for await event in client.streamHostResourcesEvents() {
                if case .disconnected = event {
                    eventBox.append(1)
                }
            }
        }
        let reconnected = await waitUntil(timeoutSeconds: 3.0) {
            client.hub.openedSocketCount >= 2 && eventBox.count >= 1
        }
        task.cancel()
        XCTAssertTrue(reconnected)
        XCTAssertEqual(socketBox.first?.cancelCodes.contains(.goingAway), true)
    }

    func testR2SnapshotMutationEpochIsolatesInFlightAndPreventsCachePollution() async throws {
        let baseURL = try XCTUnwrap(URL(string: "https://snap-epoch.tail.ts.net"))
        let gate = DispatchSemaphore(value: 0)
        NetOptURLProtocol.reset { request, index in
            if request.httpMethod == "POST" {
                return .init(
                    statusCode: 200,
                    headers: ["Content-Type": "application/json"],
                    body: Data(#"{"rev":1,"label":"mutated"}"#.utf8),
                    delayNanoseconds: 0
                )
            }
            if index == 1 {
                _ = gate.wait(timeout: .now() + 2.0)
                return .init(
                    statusCode: 200,
                    headers: ["ETag": "\"old\"", "Content-Type": "application/json"],
                    body: Data(#"{"rev":1,"label":"stale"}"#.utf8),
                    delayNanoseconds: 0
                )
            }
            return .init(
                statusCode: 200,
                headers: ["ETag": "\"new\"", "Content-Type": "application/json"],
                body: Data(#"{"rev":2,"label":"fresh"}"#.utf8),
                delayNanoseconds: 0
            )
        }

        let api = AgentFlowAPIClient(session: NetOptURLProtocol.makeSession())
        let staleTask = Task {
            try await api.get(baseURL: baseURL, path: "/api/snapshot", bearerToken: "tok") as TestSnapshot
        }
        let startedStale = await waitUntil { NetOptURLProtocol.snapshotState().count == 1 }
        XCTAssertTrue(startedStale)
        let staleCancelTask = Task {
            try await api.get(baseURL: baseURL, path: "/api/snapshot", bearerToken: "tok") as TestSnapshot
        }
        try? await Task.sleep(for: .milliseconds(20))

        let _: TestSnapshot = try await api.post(
            baseURL: baseURL,
            path: "/api/items",
            body: TestSnapshot(rev: 1, label: "write"),
            bearerToken: "tok"
        )
        let fresh: TestSnapshot = try await api.get(baseURL: baseURL, path: "/api/snapshot", bearerToken: "tok")
        XCTAssertEqual(fresh, TestSnapshot(rev: 2, label: "fresh"))
        staleCancelTask.cancel()
        do {
            _ = try await staleCancelTask.value
            XCTFail("Expected CancellationError for cancelled stale waiter")
        } catch is CancellationError {
        }
        gate.signal()
        let stale = try await staleTask.value
        XCTAssertEqual(stale, TestSnapshot(rev: 1, label: "stale"))
        let afterBoth = NetOptURLProtocol.snapshotState()
        XCTAssertEqual(afterBoth.count, 3)
        XCTAssertNil(afterBoth.ifNoneMatchHeaders[2])
    }

    func testR2SnapshotCacheCleared304RetriesOnceWithoutIfNoneMatch() async throws {
        let baseURL = try XCTUnwrap(URL(string: "https://snap-304-retry.tail.ts.net"))
        let api = AgentFlowAPIClient(session: NetOptURLProtocol.makeSession())
        let gate = DispatchSemaphore(value: 0)
        NetOptURLProtocol.reset { _, index in
            if index == 1 {
                return .init(
                    statusCode: 200,
                    headers: ["ETag": "\"v1\"", "Content-Type": "application/json"],
                    body: Data(#"{"rev":1,"label":"v1"}"#.utf8),
                    delayNanoseconds: 0
                )
            }
            if index == 2 {
                _ = gate.wait(timeout: .now() + 2.0)
                return .init(
                    statusCode: 304,
                    headers: ["ETag": "\"v1\""],
                    body: Data(),
                    delayNanoseconds: 0
                )
            }
            return .init(
                statusCode: 200,
                headers: ["ETag": "\"v2\"", "Content-Type": "application/json"],
                body: Data(#"{"rev":2,"label":"v2"}"#.utf8),
                delayNanoseconds: 0
            )
        }
        let first: TestSnapshot = try await api.get(baseURL: baseURL, path: "/api/snapshot", bearerToken: "tok")
        XCTAssertEqual(first, TestSnapshot(rev: 1, label: "v1"))

        let secondTaskA = Task {
            try await api.get(baseURL: baseURL, path: "/api/snapshot", bearerToken: "tok") as TestSnapshot
        }
        let secondTaskB = Task {
            try await api.get(baseURL: baseURL, path: "/api/snapshot", bearerToken: "tok") as TestSnapshot
        }
        let sentConditional = await waitUntil { NetOptURLProtocol.snapshotState().count == 2 }
        XCTAssertTrue(sentConditional)
        try? await Task.sleep(for: .milliseconds(20))
        api.clearSnapshotCache(for: baseURL)
        gate.signal()

        let recoveredA = try await secondTaskA.value
        let recoveredB = try await secondTaskB.value
        XCTAssertEqual(recoveredA, TestSnapshot(rev: 2, label: "v2"))
        XCTAssertEqual(recoveredB, TestSnapshot(rev: 2, label: "v2"))
        let state = NetOptURLProtocol.snapshotState()
        XCTAssertEqual(state.count, 3)
        XCTAssertEqual(state.ifNoneMatchHeaders, [nil, "\"v1\"", nil])
    }

    func testR2SnapshotPartialAndFullWaiterImmediateCancel() async throws {
        let baseURL = try XCTUnwrap(URL(string: "https://snap-cancel.tail.ts.net"))
        let gate = DispatchSemaphore(value: 0)
        NetOptURLProtocol.reset { _, _ in
            _ = gate.wait(timeout: .now() + 5.0)
            return .init(
                statusCode: 200,
                headers: ["Content-Type": "application/json"],
                body: Data(#"{"rev":9,"label":"ok"}"#.utf8),
                delayNanoseconds: 0
            )
        }
        let api = AgentFlowAPIClient(session: NetOptURLProtocol.makeSession())
        let waiter1 = Task {
            try await api.get(baseURL: baseURL, path: "/api/snapshot", bearerToken: "tok") as TestSnapshot
        }
        let waiter2 = Task {
            try await api.get(baseURL: baseURL, path: "/api/snapshot", bearerToken: "tok") as TestSnapshot
        }
        let started = await waitUntil { NetOptURLProtocol.snapshotState().count == 1 }
        XCTAssertTrue(started)

        waiter1.cancel()
        do {
            _ = try await waiter1.value
            XCTFail("Expected CancellationError for cancelled waiter")
        } catch is CancellationError {
        }
        gate.signal()
        let survivor = try await waiter2.value
        XCTAssertEqual(survivor, TestSnapshot(rev: 9, label: "ok"))
        XCTAssertEqual(NetOptURLProtocol.snapshotState().count, 1)

        NetOptURLProtocol.reset { _, _ in
            _ = gate.wait(timeout: .now() + 5.0)
            return .init(
                statusCode: 200,
                headers: ["Content-Type": "application/json"],
                body: Data(#"{"rev":10,"label":"never"}"#.utf8),
                delayNanoseconds: 0
            )
        }
        let solo = Task {
            try await api.get(baseURL: baseURL, path: "/api/snapshot", bearerToken: "tok") as TestSnapshot
        }
        let soloStarted = await waitUntil { NetOptURLProtocol.snapshotState().count == 1 }
        XCTAssertTrue(soloStarted)
        let cancelStart = Date()
        solo.cancel()
        do {
            _ = try await solo.value
            XCTFail("Expected CancellationError for solo waiter")
        } catch is CancellationError {
        }
        XCTAssertLessThan(Date().timeIntervalSince(cancelStart), 1.0)
        gate.signal()
    }

    func testR2SnapshotPerCallerErrorClassificationDoesNotCrossContaminate() async throws {
        let baseURL = try XCTUnwrap(URL(string: "https://snap-classify.tail.ts.net"))
        NetOptURLProtocol.reset { _, _ in
            .init(
                statusCode: 401,
                headers: ["Content-Type": "application/json"],
                body: Data(#"{"error":{"code":"unauthorized","message":"nope"}}"#.utf8),
                delayNanoseconds: 60_000_000
            )
        }
        let api = AgentFlowAPIClient(session: NetOptURLProtocol.makeSession())
        async let standardCall: Result<TestSnapshot, Error> = {
            do {
                return .success(try await api.get(baseURL: baseURL, path: "/api/snapshot", bearerToken: "tok"))
            } catch {
                return .failure(error)
            }
        }()
        async let styleCall: Result<TestSnapshot, Error> = {
            do {
                return .success(try await api.get(baseURL: baseURL, path: "/api/snapshot", bearerToken: "tok", classifyReplyStyle: true))
            } catch {
                return .failure(error)
            }
        }()
        let (stdResult, styleResult) = await (standardCall, styleCall)
        if case .failure(let err) = stdResult, case DomainError.unauthorized = err {
        } else {
            XCTFail("Expected DomainError.unauthorized")
        }
        if case .failure(let err) = styleResult, let styleErr = err as? ReplyStyleFailure {
            XCTAssertEqual(styleErr, .denied)
        } else {
            XCTFail("Expected ReplyStyleFailure")
        }
        XCTAssertEqual(NetOptURLProtocol.snapshotState().count, 1)
    }

    func testR2InvalidateHubWakesPendingBackoffImmediately() async throws {
        let (profileStore, _) = try await makeProfileStore(host: "https://backoff-wake.tail.ts.net")
        let enteredBackoff = NetOptDelayBox()
        let client = LiveDeskRoomRealtimeClient(
            profileStore: profileStore,
            webSocketFactory: { _ in
                let socket = NetOptMockSocket()
                socket.fail(URLError(.networkConnectionLost))
                return socket
            },
            retrySleep: { _ in
                enteredBackoff.append(1)
                try? await Task.sleep(for: .seconds(15))
            }
        )
        let task = Task {
            for await _ in client.streamWorkspaceEvents() {
                if Task.isCancelled { break }
            }
        }
        let sleeping = await waitUntil { enteredBackoff.count == 1 }
        XCTAssertTrue(sleeping)

        let startedAt = Date()
        client.invalidateHub()
        let reopened = await waitUntil(timeoutSeconds: 2.0) { client.hub.openedSocketCount >= 2 }
        let elapsed = Date().timeIntervalSince(startedAt)
        task.cancel()
        XCTAssertTrue(reopened)
        XCTAssertLessThan(elapsed, 2.0)
    }

    func testR2LateJoinOnDisconnectedHubAndServerRestartedHeadSeq() async throws {
        let (profileStore, _) = try await makeProfileStore(host: "https://late-join.tail.ts.net")
        let socketBox = NetOptSocketBox()
        let client = LiveDeskRoomRealtimeClient(
            profileStore: profileStore,
            webSocketFactory: { _ in
                let socket = NetOptMockSocket(initialMessages: [
                    #"{"type":"hello","protocolVersion":1,"seq":100}"#,
                    #"{"type":"resync","reason":"server_restarted","seq":3,"headSeq":3}"#
                ])
                socketBox.append(socket)
                return socket
            },
            retrySleep: { _ in
                try? await Task.sleep(for: .seconds(10))
            }
        )
        let firstTask = Task {
            for await _ in client.streamWorkspaceEvents() {
                if Task.isCancelled { break }
            }
        }
        let connected = await waitUntil { client.hub.isSocketOpen }
        XCTAssertTrue(connected)

        let lateSessionBox = NetOptDelayBox()
        let secondTask = Task {
            for await event in client.streamSessionEvents(sessionId: "sess-r") {
                if case .changed = event {
                    lateSessionBox.append(1)
                    break
                }
            }
        }
        try? await Task.sleep(for: .milliseconds(50))
        socketBox.first?.enqueue(#"{"type":"events","events":[{"seq":4,"type":"session.todo_plan.changed","payload":{"sessionId":"sess-r"}}]}"#)
        let sawAfterRestart = await waitUntil { lateSessionBox.count == 1 }
        XCTAssertTrue(sawAfterRestart)

        secondTask.cancel()
        socketBox.first?.fail(URLError(.networkConnectionLost))
        let dropped = await waitUntil { !client.hub.isSocketOpen }
        XCTAssertTrue(dropped)

        let disconnectReplay = NetOptDelayBox()
        let thirdTask = Task {
            for await event in client.streamSessionEvents(sessionId: "sess-r") {
                if case .disconnected = event {
                    disconnectReplay.append(1)
                    break
                }
            }
        }
        let sawDisconnectReplay = await waitUntil { disconnectReplay.count == 1 }
        thirdTask.cancel()
        firstTask.cancel()
        XCTAssertTrue(sawDisconnectReplay)
    }

    func testR2SessionAndWorkspaceEventMappings() {
        var cursor = DeskRealtimeFrameParser.SessionCursor()
        cursor.resume(from: 10, subscribingFrom: 10, previous: nil)
        let types = [
            ("session.queue.updated", #"{"type":"events","events":[{"seq":11,"type":"session.queue.updated","payload":{"sessionId":"s1"}}]}"#),
            ("session.todo_plan.changed", #"{"type":"events","events":[{"seq":12,"type":"session.todo_plan.changed","payload":{"sessionId":"s1"}}]}"#),
            ("session.needs_input", #"{"type":"events","events":[{"seq":13,"type":"session.needs_input","payload":{"sessionId":"s1"}}]}"#),
            ("agent.turn.started", #"{"type":"events","events":[{"seq":14,"type":"agent.turn.started","payload":{"sessionId":"s1"}}]}"#),
            ("todo_list", #"{"type":"events","events":[{"seq":15,"type":"agent.item.updated","payload":{"sessionId":"s1","item":{"kind":"todo_list"}}}]}"#)
        ]
        for (label, json) in types {
            let parsed = DeskRealtimeFrameParser.parseSessionEvents(from: Data(json.utf8), sessionId: "s1", cursor: &cursor)
            XCTAssertEqual(parsed, [.changed(sessionId: "s1")], label)
        }
        let estop = DeskRealtimeFrameParser.parseWorkspaceEvents(
            from: Data(#"{"type":"events","events":[{"seq":16,"type":"bots.estop.updated","payload":{}}]}"#.utf8)
        )
        XCTAssertEqual(estop, [.estopUpdated])
    }

    @MainActor
    func testR2RunSyncLoopContinuesWhileAwaitingReplyOrActiveTurnWhenRealtimeConnected() async {
        final class Probe: @unchecked Sendable {
            var sleeps: [TimeInterval] = []
            var refreshes = 0
        }
        let session = ProjectSessionSummary(id: "sess-active", projectId: "p1", title: "PM", status: "running", role: "pm")
        let probe = Probe()
        let store = ProjectSessionStore(
            initialState: ProjectSessionState(sessionId: session.id, session: session, isRealtimeConnected: true, isAwaitingReply: true),
            reducer: ProjectSessionReducer()
        ) { effect, dispatch in
            if case .fetchSession(_, let generation) = effect {
                dispatch(.loaded(ProjectSessionDetail(session: session, messages: []), generation: generation))
            }
        }
        await ProjectSessionView.runSyncLoop(
            sessionId: session.id,
            store: store,
            cachedSession: session,
            gateOnRealtimeConnected: true,
            sleep: { seconds in
                probe.sleeps.append(seconds)
                if probe.sleeps.count >= 2 { throw CancellationError() }
            },
            onRefresh: { probe.refreshes += 1 }
        )
        XCTAssertEqual(probe.sleeps.count, 2)
        XCTAssertEqual(probe.refreshes, 1)
    }

    func testR3ProbeOrReconnectWakesStalledHandshakeAndUnauthorizedEmitsDisconnectedBeforeFinished() async throws {
        let (profileStore, _) = try await makeProfileStore(host: "https://probe-stalled.tail.ts.net")
        let socketBox = NetOptSocketBox()
        let probeClient = LiveDeskRoomRealtimeClient(
            profileStore: profileStore,
            webSocketFactory: { _ in
                let socket = NetOptMockSocket(initialMessages: [])
                socketBox.append(socket)
                return socket
            },
            retrySleep: { _ in
                try? await Task.sleep(for: .seconds(10))
            },
            handshakeTimeoutSeconds: 10.0
        )
        let probeTask = Task {
            for await _ in probeClient.streamWorkspaceEvents() {
                if Task.isCancelled { break }
            }
        }
        let openedFirst = await waitUntil { probeClient.hub.openedSocketCount == 1 }
        XCTAssertTrue(openedFirst)
        probeClient.probeOrReconnect()
        let reopened = await waitUntil(timeoutSeconds: 2.0) { probeClient.hub.openedSocketCount >= 2 }
        probeTask.cancel()
        XCTAssertTrue(reopened)
        XCTAssertEqual(socketBox.first?.cancelCodes.contains(.goingAway), true)

        let unauthClient = LiveDeskRoomRealtimeClient(
            profileStore: profileStore,
            webSocketFactory: { _ in
                let socket = NetOptMockSocket(closeCodeRawValue: LiveDeskRoomRealtimeClient.unauthorizedCloseCode)
                socket.fail(URLError(.networkConnectionLost))
                return socket
            },
            retrySleep: { _ in }
        )
        var events: [DeskSessionEvent] = []
        for await event in unauthClient.streamSessionEvents(sessionId: "sess-unauth") {
            events.append(event)
        }
        XCTAssertEqual(events, [.disconnected(sessionId: "sess-unauth")])
    }
}
