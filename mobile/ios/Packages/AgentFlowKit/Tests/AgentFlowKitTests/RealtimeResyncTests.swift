@testable import AgentFlowData
import AgentFlowDomain
import Foundation
import XCTest

private final class ResyncMemoryTokenStore: SecureTokenStore, @unchecked Sendable {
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

private final class ResyncMockSocket: DeskWebSocketConnection, @unchecked Sendable {
    enum Step: Sendable {
        case receive(String)
        case fail
        case hold
    }

    private let lock = NSLock()
    private var steps: [Step]
    private var sentPayloads: [String] = []
    private var holdContinuation: CheckedContinuation<URLSessionWebSocketTask.Message, Error>?

    init(steps: [Step]) {
        self.steps = steps
    }

    var sent: [String] {
        lock.withLock { sentPayloads }
    }

    func resume() {}

    func receive() async throws -> URLSessionWebSocketTask.Message {
        let step = lock.withLock { () -> Step in
            if steps.isEmpty { return .hold }
            return steps.removeFirst()
        }
        switch step {
        case .receive(let text):
            return .string(text)
        case .fail:
            throw URLError(.networkConnectionLost)
        case .hold:
            return try await withCheckedThrowingContinuation { cont in
                lock.withLock { holdContinuation = cont }
            }
        }
    }

    func send(_ message: URLSessionWebSocketTask.Message) async throws {
        if case .string(let text) = message {
            lock.withLock { sentPayloads.append(text) }
        }
    }

    func cancel(with closeCode: URLSessionWebSocketTask.CloseCode, reason: Data?) {
        let cont = lock.withLock { () -> CheckedContinuation<URLSessionWebSocketTask.Message, Error>? in
            let current = holdContinuation
            holdContinuation = nil
            return current
        }
        cont?.resume(throwing: CancellationError())
    }
}

private final class ResyncSocketQueue: @unchecked Sendable {
    private let lock = NSLock()
    private var sockets: [ResyncMockSocket]

    init(_ sockets: [ResyncMockSocket]) {
        self.sockets = sockets
    }

    func next() -> ResyncMockSocket {
        lock.withLock {
            if !sockets.isEmpty { return sockets.removeFirst() }
            return ResyncMockSocket(steps: [.hold])
        }
    }
}

final class RealtimeResyncTests: XCTestCase {
    func testResyncFrameParsesServerResyncAndLegacyResyncRequired() {
        let restarted = Data(#"{"type":"resync","reason":"server_restarted","seq":3,"requestedFromSeq":10,"headSeq":3}"#.utf8)
        let gap = Data(#"{"type":"resync","reason":"gap","seq":10,"requestedFromSeq":2,"minAvailableSeq":6,"headSeq":10}"#.utf8)
        let lagged = Data(#"{"type":"resync","reason":"too_far_behind","seq":14}"#.utf8)
        let legacy = Data(#"{"type":"resync_required","headSeq":18}"#.utf8)
        let negative = Data(#"{"type":"resync","reason":"gap","seq":-5}"#.utf8)
        let hello = Data(#"{"type":"hello","seq":22}"#.utf8)

        XCTAssertEqual(
            DeskRealtimeFrameParser.resyncFrame(from: restarted),
            DeskRealtimeFrameParser.ResyncFrame(reason: "server_restarted", resumeSeq: 3)
        )
        XCTAssertEqual(
            DeskRealtimeFrameParser.resyncFrame(from: gap),
            DeskRealtimeFrameParser.ResyncFrame(reason: "gap", resumeSeq: 10)
        )
        XCTAssertEqual(
            DeskRealtimeFrameParser.resyncFrame(from: lagged),
            DeskRealtimeFrameParser.ResyncFrame(reason: "too_far_behind", resumeSeq: 14)
        )
        XCTAssertEqual(
            DeskRealtimeFrameParser.resyncFrame(from: legacy),
            DeskRealtimeFrameParser.ResyncFrame(reason: "resync_required", resumeSeq: 18)
        )
        XCTAssertEqual(
            DeskRealtimeFrameParser.resyncFrame(from: negative),
            DeskRealtimeFrameParser.ResyncFrame(reason: "gap", resumeSeq: nil)
        )
        XCTAssertTrue(DeskRealtimeFrameParser.isResyncRequired(from: gap))
        XCTAssertTrue(DeskRealtimeFrameParser.isResyncRequired(from: legacy))
        XCTAssertNil(DeskRealtimeFrameParser.resyncFrame(from: hello))
        XCTAssertNil(DeskRealtimeFrameParser.maxEventSequence(from: restarted))
        XCTAssertNil(DeskRealtimeFrameParser.maxEventSequence(from: gap))
        XCTAssertNil(DeskRealtimeFrameParser.maxEventSequence(from: lagged))
        XCTAssertNil(DeskRealtimeFrameParser.maxEventSequence(from: legacy))
        XCTAssertNil(DeskRealtimeFrameParser.maxEventSequence(from: hello))
    }

    func testRecordResyncLowersSequenceOnlyOnServerRestarted() {
        var state = DeskRealtimeReconnectState(lastSeenSeq: 10, hasConnectedBefore: true)

        XCTAssertTrue(state.recordResync(.init(reason: "gap", resumeSeq: 4)))
        XCTAssertEqual(state.lastSeenSeq, 10)

        XCTAssertTrue(state.recordResync(.init(reason: "too_far_behind", resumeSeq: 12)))
        XCTAssertEqual(state.lastSeenSeq, 12)

        XCTAssertTrue(state.recordResync(.init(reason: "resync_required", resumeSeq: 9)))
        XCTAssertEqual(state.lastSeenSeq, 12)

        XCTAssertTrue(state.recordResync(.init(reason: "server_restarted", resumeSeq: 3)))
        XCTAssertEqual(state.lastSeenSeq, 3)

        let helloDecision = state.handleHello(headSeq: 5)
        XCTAssertEqual(helloDecision.subscribeFromSeq, 3)
        XCTAssertTrue(helloDecision.shouldResync)
    }

    func testStreamSessionEventsHandlesResyncAndSubscribesFromAdjustedSequence() async throws {
        let baseURL = try XCTUnwrap(URL(string: "https://resync-unit.tail.ts.net"))
        let tokenStore = ResyncMemoryTokenStore()
        let profileStore = RemoteProfileStore(tokenStore: tokenStore, apiClient: AgentFlowAPIClient())
        let profile = RemoteHostProfile(id: "resync-std", label: "Desk", baseURL: baseURL, scope: .standard)
        try await profileStore.saveProfile(profile, bearerToken: "tok")
        _ = try await profileStore.selectProfile(id: profile.id)

        let progressAfterRestart = #"{"type":"events","events":[{"seq":4,"type":"agent.turn.completed","payload":{"sessionId":"sess-1","turnId":"t-4"}}]}"#
        let socket1 = ResyncMockSocket(steps: [
            .receive(#"{"type":"hello","protocolVersion":1,"seq":10}"#),
            .receive(#"{"type":"resync","reason":"gap","seq":4,"headSeq":4}"#),
            .receive(#"{"type":"resync","reason":"too_far_behind","seq":14}"#),
            .receive(#"{"type":"resync","reason":"server_restarted","seq":3,"headSeq":3}"#),
            .receive(progressAfterRestart),
            .fail
        ])
        let socket2 = ResyncMockSocket(steps: [
            .receive(#"{"type":"hello","protocolVersion":1,"seq":5}"#),
            .hold
        ])
        let queue = ResyncSocketQueue([socket1, socket2])
        let client = LiveDeskRoomRealtimeClient(
            profileStore: profileStore,
            webSocketFactory: { _ in queue.next() },
            retrySleep: { _ in }
        )

        var events: [DeskSessionEvent] = []
        for await event in client.streamSessionEvents(sessionId: "sess-1") {
            events.append(event)
            if events.count == 6 {
                break
            }
        }

        XCTAssertEqual(
            events,
            [
                .resync(sessionId: "sess-1"),
                .resync(sessionId: "sess-1"),
                .resync(sessionId: "sess-1"),
                .terminal(sessionId: "sess-1", turnId: "t-4"),
                .disconnected(sessionId: "sess-1"),
                .resync(sessionId: "sess-1")
            ]
        )
        XCTAssertEqual(socket2.sent, [#"{"type":"subscribe","fromSeq":4}"#])
    }
}
