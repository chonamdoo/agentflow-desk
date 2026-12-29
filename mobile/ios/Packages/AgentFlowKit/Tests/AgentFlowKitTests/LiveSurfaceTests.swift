@testable import AgentFlowData
@testable import AgentFlowDomain
@testable import AgentFlowFeatures
import Foundation
import XCTest

private final class MockLiveSurfaceSocket: LiveSurfaceWebSocketTask, @unchecked Sendable {
    enum Behavior: Sendable {
        case failSend
        case failInputSend
        case failReceive
        case readyThenFail
        case hold
    }

    private let lock = NSLock()
    private let behavior: Behavior
    private var sentTexts: [String] = []
    private var deliveredReady = false
    private var holdContinuation: CheckedContinuation<URLSessionWebSocketTask.Message, Error>?

    init(behavior: Behavior) {
        self.behavior = behavior
    }

    var sent: [String] {
        lock.withLock { sentTexts }
    }

    func resume() {}

    func send(_ message: URLSessionWebSocketTask.Message) async throws {
        if behavior == .failSend {
            throw URLError(.cannotConnectToHost)
        }
        if case .string(let text) = message {
            if behavior == .failInputSend && text.contains("\"type\":\"input\"") {
                throw URLError(.networkConnectionLost)
            }
            lock.withLock { sentTexts.append(text) }
        }
    }

    func receive() async throws -> URLSessionWebSocketTask.Message {
        switch behavior {
        case .failReceive:
            throw URLError(.networkConnectionLost)
        case .readyThenFail:
            let shouldSend = lock.withLock { () -> Bool in
                if deliveredReady { return false }
                deliveredReady = true
                return true
            }
            if shouldSend {
                return .string(#"{"type":"ready","surfaceId":"surf-1","kind":"android","state":"live","generation":1,"controlEpoch":2,"controlOwner":"user","canControl":true,"actions":{"tap":true,"swipe":true,"unicodeText":true,"home":true,"back":true,"enter":true}}"#)
            }
            throw URLError(.networkConnectionLost)
        case .failSend, .failInputSend, .hold:
            return try await withCheckedThrowingContinuation { cont in
                lock.withLock { holdContinuation = cont }
            }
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

private final class MockLiveSurfaceClient: LiveSurfaceClientProtocol, @unchecked Sendable {
    private let lock = NSLock()
    private let sockets: [MockLiveSurfaceSocket]
    private var socketIndex = 0
    private var fetchCapabilitiesCount = 0
    private var listCallCount = 0
    private var ticketCallCount = 0
    private var listResult: Result<[LiveSurfaceSummary], Error>
    private var ticketError: Error?

    init(
        surface: LiveSurfaceSummary,
        sockets: [MockLiveSurfaceSocket],
        ticketError: Error? = nil
    ) {
        self.listResult = .success([surface])
        self.sockets = sockets
        self.ticketError = ticketError
    }

    func setListResult(_ result: Result<[LiveSurfaceSummary], Error>) {
        lock.withLock { listResult = result }
    }

    func setTicketError(_ error: Error?) {
        lock.withLock { ticketError = error }
    }

    var capabilitiesCalls: Int {
        lock.withLock { fetchCapabilitiesCount }
    }

    var listCalls: Int {
        lock.withLock { listCallCount }
    }

    var ticketCalls: Int {
        lock.withLock { ticketCallCount }
    }

    var wsCreatedCount: Int {
        lock.withLock { socketIndex }
    }

    func fetchCapabilities() async throws -> LiveSurfaceCapabilities {
        lock.withLock { fetchCapabilitiesCount += 1 }
        return LiveSurfaceCapabilities(surface: true, android: true, ios: true, chrome: true, remoteControl: true)
    }

    func listSurfaces(sessionId: String) async throws -> LiveSurfaceListResponse {
        let result = lock.withLock { () -> Result<[LiveSurfaceSummary], Error> in
            listCallCount += 1
            return listResult
        }
        return LiveSurfaceListResponse(surfaces: try result.get(), mobileSingleSurfaceEnforced: true)
    }

    func createSurface(sessionId: String, request: LiveSurfaceCreateRequest) async throws -> LiveSurfaceSummary {
        try listResult.get()[0]
    }

    func fetchSurface(surfaceId: String) async throws -> LiveSurfaceSummary {
        try listResult.get()[0]
    }

    func deleteSurface(surfaceId: String) async throws {}

    func listDevices() async throws -> [LiveSurfaceDevice] { [] }

    func issueTicket(surfaceId: String) async throws -> LiveSurfaceTicketResponse {
        let err = lock.withLock { () -> Error? in
            ticketCallCount += 1
            return ticketError
        }
        if let err {
            throw err
        }
        return LiveSurfaceTicketResponse(
            surfaceId: surfaceId,
            ticket: "lst_test",
            wsPath: "/ws/live-surface?surfaceId=\(surfaceId)",
            expiresAt: "2026-12-26T15:00:00Z",
            ttlSecs: 30,
            ticketScope: "live_surface",
            canControl: true
        )
    }

    func webSocketURL(surfaceId: String, ticket: String) async -> URL? {
        URL(string: "wss://desk.tail.ts.net/ws/live-surface?surfaceId=\(surfaceId)&ticket=\(ticket)")
    }

    func makeWebSocket(url: URL) -> any LiveSurfaceWebSocketTask {
        lock.withLock {
            let idx = min(socketIndex, max(0, sockets.count - 1))
            socketIndex += 1
            return sockets[idx]
        }
    }
}

final class LiveSurfaceTests: XCTestCase {
    private func fixturesDir() -> URL {
        var url = URL(fileURLWithPath: #filePath)
        for _ in 0..<7 {
            url.deleteLastPathComponent()
        }
        return url.appendingPathComponent("design/fixtures/live-surface/v1", isDirectory: true)
    }

    private func loadData(_ filename: String) throws -> Data {
        try Data(contentsOf: fixturesDir().appendingPathComponent(filename))
    }

    private func loadObject(_ filename: String) throws -> [String: Any] {
        let data = try loadData(filename)
        return try XCTUnwrap(try JSONSerialization.jsonObject(with: data) as? [String: Any])
    }

    private func hexToData(_ hex: String) throws -> Data {
        var data = Data()
        var index = hex.startIndex
        while index < hex.endIndex {
            let next = hex.index(index, offsetBy: 2)
            let byte = try XCTUnwrap(UInt8(hex[index..<next], radix: 16))
            data.append(byte)
            index = next
        }
        return data
    }

    func testFixture05BinaryFrameHeaderAndPayloadBounds() throws {
        let root = try loadObject("05-binary-frame-header.json")
        XCTAssertEqual(root["headerLengthBytes"] as? Int, LiveSurfaceContract.frameHeaderLength)
        XCTAssertEqual(root["maxFrameBytes"] as? Int, LiveSurfaceContract.maxFrameBytes)

        let validHeaders = try XCTUnwrap(root["validHeaders"] as? [[String: Any]])
        for item in validHeaders {
            let name = try XCTUnwrap(item["name"] as? String)
            let hex = try XCTUnwrap(item["hex"] as? String)
            let expected = try XCTUnwrap(item["header"] as? [String: Any])
            let headerData = try hexToData(hex)
            guard case .success(let decoded) = LiveSurfaceFrameDecoder.decodeHeader(from: headerData) else {
                return XCTFail("expected valid header for \(name)")
            }
            XCTAssertEqual(Int(decoded.version), expected["version"] as? Int, name)
            XCTAssertEqual(decoded.codec.name, expected["codec"] as? String, name)
            XCTAssertEqual(Int(decoded.rotationDeg), expected["rotationDeg"] as? Int, name)
            XCTAssertEqual(decoded.generation, (expected["generation"] as? NSNumber)?.uint64Value, name)
            XCTAssertEqual(decoded.frameSeq, (expected["frameSeq"] as? NSNumber)?.uint64Value, name)
            XCTAssertEqual(decoded.timestampMs, (expected["timestampMs"] as? NSNumber)?.uint64Value, name)
            XCTAssertEqual(Int(decoded.width), expected["width"] as? Int, name)
            XCTAssertEqual(Int(decoded.height), expected["height"] as? Int, name)

            XCTAssertEqual(LiveSurfaceFrameDecoder.decodeFrame(from: headerData), .failure(.emptyPayload), name)
            var withPayload = headerData
            withPayload.append(contentsOf: [0xFF, 0xD8, 0xFF])
            guard case .success(let frame) = LiveSurfaceFrameDecoder.decodeFrame(from: withPayload) else {
                return XCTFail("expected valid frame for \(name)")
            }
            XCTAssertEqual(frame.payload, Data([0xFF, 0xD8, 0xFF]))
        }

        let invalidHeaders = try XCTUnwrap(root["invalidHeaders"] as? [[String: Any]])
        for item in invalidHeaders {
            let name = try XCTUnwrap(item["name"] as? String)
            let hex = try XCTUnwrap(item["hex"] as? String)
            guard case .failure = LiveSurfaceFrameDecoder.decodeHeader(from: try hexToData(hex)) else {
                return XCTFail("expected failure for \(name)")
            }
        }
    }

    func testFixture01RestAndTicketDecoding() throws {
        let root = try loadObject("01-rest-and-ticket.json")
        let listData = try JSONSerialization.data(withJSONObject: try XCTUnwrap(root["listResponse"]))
        let list = try JSONDecoder().decode(LiveSurfaceListResponse.self, from: listData)
        XCTAssertTrue(list.mobileSingleSurfaceEnforced)
        XCTAssertEqual(list.surfaces.count, 3)
        XCTAssertEqual(list.surfaces[0].kind, .android)
        XCTAssertTrue(list.surfaces[0].kind.supportsBackButton)
        XCTAssertEqual(list.surfaces[1].kind, .ios)
        XCTAssertFalse(list.surfaces[1].kind.supportsBackButton)
        XCTAssertEqual(list.surfaces[2].kind, .chrome)
        XCTAssertTrue(list.surfaces[2].kind.supportsBackButton)

        let ticketData = try JSONSerialization.data(withJSONObject: try XCTUnwrap(root["ticketResponse"]))
        let ticket = try JSONDecoder().decode(LiveSurfaceTicketResponse.self, from: ticketData)
        XCTAssertTrue(ticket.isValidScope)
        XCTAssertEqual(ticket.ttlSecs, LiveSurfaceContract.defaultTicketTTLSecs)

        let url = LiveSurfaceClient.makeWebSocketURL(
            baseURL: try XCTUnwrap(URL(string: "https://desk.tail.ts.net")),
            surfaceId: "surf-and-001",
            ticket: "lst_example"
        )
        XCTAssertEqual(url?.absoluteString, "wss://desk.tail.ts.net/ws/live-surface?surfaceId=surf-and-001&ticket=lst_example")
    }

    func testFixture02EventsAndInputValidation() throws {
        let root = try loadObject("02-ws-control-and-input.json")
        let serverEvents = try XCTUnwrap(root["serverEvents"] as? [[String: Any]])
        XCTAssertEqual(serverEvents.count, 7)
        for item in serverEvents {
            let name = try XCTUnwrap(item["name"] as? String)
            let data = try JSONSerialization.data(withJSONObject: try XCTUnwrap(item["event"]))
            let decoded = LiveSurfaceEventDecoder.decode(from: data)
            if case .unknown = decoded {
                XCTFail("failed to decode server event \(name)")
            }
        }

        XCTAssertNotNil(LiveSurfaceInputValidator.validateTap(point: .init(x: 1.2, y: 0.5), controlEpoch: 3, canControl: true))
        XCTAssertNotNil(LiveSurfaceInputValidator.validateTap(point: .init(x: 0.5, y: -0.05), controlEpoch: 3, canControl: true))
        XCTAssertEqual(
            LiveSurfaceInputValidator.validateTap(point: .init(x: 0.5, y: 0.5), controlEpoch: nil, canControl: true),
            .missingControlEpoch
        )
        XCTAssertEqual(
            LiveSurfaceInputValidator.validateText("한", isComposing: true, actionComposing: false, controlEpoch: 3, canControl: true),
            .composingRejected
        )
        XCTAssertEqual(
            LiveSurfaceInputValidator.validateText("한", isComposing: false, actionComposing: true, controlEpoch: 3, canControl: true),
            .composingRejected
        )
        let tooLong = String(repeating: "a", count: LiveSurfaceContract.maxTextBytes + 1)
        XCTAssertEqual(
            LiveSurfaceInputValidator.validateText(tooLong, isComposing: false, actionComposing: false, controlEpoch: 3, canControl: true),
            .textTooLarge
        )
        XCTAssertEqual(
            LiveSurfaceInputValidator.validateKey(.back, kind: .ios, controlEpoch: 3, canControl: true),
            .backUnsupported
        )
        XCTAssertNil(LiveSurfaceInputValidator.validateKey(.back, kind: .android, controlEpoch: 3, canControl: true))
        XCTAssertEqual(
            LiveSurfaceInputValidator.validateKey(.home, kind: .android, controlEpoch: 3, canControl: false),
            .readOnlyForbidden
        )
    }

    func testFixture03FrameAckBackpressureSequence() throws {
        let root = try loadObject("03-states-and-fencing.json")
        let backpressure = try XCTUnwrap(root["frameAckBackpressure"] as? [String: Any])
        var state = LiveSurfaceFrameAckState()
        for step in try XCTUnwrap(backpressure["sequence"] as? [[String: Any]]) {
            let op = try XCTUnwrap(step["op"] as? String)
            let gen = try XCTUnwrap((step["generation"] as? NSNumber)?.uint64Value)
            let seq = try XCTUnwrap((step["seq"] as? NSNumber)?.uint64Value)
            let expectDropped = try XCTUnwrap((step["expectDroppedTotal"] as? NSNumber)?.uint64Value)
            if op == "frame" {
                let expectSend = try XCTUnwrap(step["expectSend"] as? Bool)
                XCTAssertEqual(state.receiveFrame(generation: gen, seq: seq), expectSend)
            } else {
                let expectFlush = (step["expectFlushSeq"] as? NSNumber)?.uint64Value
                XCTAssertEqual(state.receiveAck(generation: gen, seq: seq), expectFlush)
            }
            XCTAssertEqual(state.droppedTotal, expectDropped)
        }
    }

    func testCapabilitiesFailClosedAndMirrorCopy() {
        let disabled = LiveSurfaceCapabilities.from(schema: 1, items: nil)
        XCTAssertFalse(disabled.surface)
        XCTAssertFalse(disabled.supports(kind: .android))
        XCTAssertFalse(disabled.allowsRemoteControl(kind: .android, scope: .standard))

        let phaseB = PhaseBServerCapabilities.resolve(
            schema: 1,
            items: [
                LiveSurfaceContract.capLiveSurface: .available,
                LiveSurfaceContract.capLiveAndroid: .available,
                LiveSurfaceContract.capLiveRemoteControl: .available
            ]
        )
        XCTAssertTrue(phaseB.liveSurface.allowsRemoteControl(kind: .android, scope: .standard))
        XCTAssertFalse(phaseB.liveSurface.allowsRemoteControl(kind: .android, scope: .readonly))

        let s1 = LiveSurfaceSummary(surfaceId: "1", sessionId: "s", kind: .android, state: .live, displayName: "Pixel 10")
        let s2 = LiveSurfaceSummary(surfaceId: "2", sessionId: "s", kind: .chrome, state: .live, displayName: "Chrome")
        XCTAssertEqual(LiveSurfaceMirrorCopy.chipText(surfaces: [s1], active: s1), "실행 화면 열림 · Pixel 10")
        XCTAssertEqual(LiveSurfaceMirrorCopy.chipText(surfaces: [s1, s2], active: s1), "실행 화면 2개 열림")

        let reconnecting = LiveSurfaceSummary(surfaceId: "1", sessionId: "s", kind: .android, state: .reconnecting, displayName: "Pixel 10")
        XCTAssertEqual(LiveSurfaceMirrorCopy.chipText(surfaces: [reconnecting], active: reconnecting), "다시 연결하는 중 · Pixel 10")

        let sensitive = LiveSurfaceSummary(
            surfaceId: "1",
            sessionId: "s",
            kind: .android,
            state: .paused,
            displayName: "Pixel 10",
            reasonCode: LiveSurfaceContract.errorSensitiveScreen
        )
        XCTAssertEqual(LiveSurfaceMirrorCopy.controlStatusTitle(surface: sensitive, isReadonly: false), "인증 화면이 있어 일시 정지됐어요")
        XCTAssertEqual(LiveSurfaceMirrorCopy.controlStatusTitle(surface: s1, isReadonly: true), "보기만 할 수 있어요")
    }

    @MainActor
    func testViewModelControlGuardsDraftPreservationAndCachedCapabilities() async {
        let caps = LiveSurfaceCapabilities(surface: true, android: true, ios: false, chrome: false, remoteControl: true)
        let agentOwned = LiveSurfaceSummary(
            surfaceId: "surf-1",
            sessionId: "s-1",
            kind: .android,
            state: .live,
            displayName: "Pixel 10",
            controlEpoch: 2,
            controlOwner: .agent,
            canControl: true
        )
        let socket = MockLiveSurfaceSocket(behavior: .hold)
        let client = MockLiveSurfaceClient(surface: agentOwned, sockets: [socket])
        let vm = LiveSurfaceMirrorViewModel(reconnectSleep: { _ in })

        await vm.load(sessionId: "s-1", scope: .standard, capabilities: caps, client: client)
        XCTAssertEqual(client.capabilitiesCalls, 0)
        XCTAssertTrue(vm.canDisplayChip)

        vm.handleServerEvent(.ready(surfaceId: "surf-1", kind: .android, state: .live, generation: 1, controlEpoch: 2, controlOwner: .agent, canControl: true, actions: agentOwned.actions, geometry: nil))
        vm.sendKey(.home)
        XCTAssertFalse(vm.isAwaitingControlClaim)
        XCTAssertTrue(socket.sent.isEmpty)

        vm.handleServerEvent(.ready(surfaceId: "surf-1", kind: .android, state: .live, generation: 1, controlEpoch: 2, controlOwner: .agent, canControl: true, actions: LiveSurfaceActionCapabilities(tap: true, swipe: true, unicodeText: true, home: true, back: true, enter: true), geometry: nil))
        vm.sendKey(.home)
        XCTAssertTrue(vm.isAwaitingControlClaim)

        vm.textInputDraft = "유지할 글"
        let blocked = await vm.submitTextInput()
        XCTAssertFalse(blocked)
        XCTAssertEqual(vm.statusToast, "넘겨받기를 누르면 직접 다룰 수 있어요")
        XCTAssertEqual(vm.textInputDraft, "유지할 글")

        vm.handleServerEvent(.error(code: LiveSurfaceContract.errorDeviceBooting, message: "booting", retryable: true, controlEpoch: 2, inputId: nil))
        XCTAssertFalse(vm.isAwaitingControlClaim)
        vm.toggleControl()
        XCTAssertTrue(vm.isAwaitingControlClaim)
        vm.handleServerEvent(.controlChanged(surfaceId: "surf-1", controlEpoch: 3, controlOwner: .user, controlOwnerLabel: "You", canControl: true, previousEpoch: 2))
        XCTAssertTrue(vm.isControllingLocally)
        XCTAssertFalse(socket.sent.contains { $0.contains("\"kind\":\"key\"") })

        vm.handleServerEvent(.ready(surfaceId: "surf-1", kind: .android, state: .live, generation: 1, controlEpoch: 3, controlOwner: .agent, canControl: true, actions: LiveSurfaceActionCapabilities(tap: true, swipe: true, unicodeText: true, home: true, back: true, enter: true), geometry: nil))
        vm.sendKey(.home)
        XCTAssertTrue(vm.isAwaitingControlClaim)
        vm.handleServerEvent(.error(code: LiveSurfaceContract.errorSensitiveScreen, message: "sensitive", retryable: false, controlEpoch: 3, inputId: nil))
        XCTAssertFalse(vm.isAwaitingControlClaim)
        vm.handleServerEvent(.state(surfaceId: "surf-1", state: .live, generation: 2, lastFrameAt: nil, pauseReason: nil, reasonCode: nil, message: nil))
        vm.toggleControl()
        XCTAssertTrue(vm.isAwaitingControlClaim)
        vm.handleServerEvent(.controlChanged(surfaceId: "surf-1", controlEpoch: 4, controlOwner: .user, controlOwnerLabel: "You", canControl: true, previousEpoch: 3))
        XCTAssertTrue(vm.isControllingLocally)
        XCTAssertFalse(socket.sent.contains { $0.contains("\"kind\":\"key\"") })
        vm.disconnect()
    }

    @MainActor
    func testViewModelReconnectsAndKeepsDraftWhenSendFails() async {
        let caps = LiveSurfaceCapabilities(surface: true, android: true, ios: false, chrome: false, remoteControl: true)
        let actions = LiveSurfaceActionCapabilities(tap: true, swipe: true, unicodeText: true, home: true, back: true, enter: true)
        let userOwned = LiveSurfaceSummary(
            surfaceId: "surf-1",
            sessionId: "s-1",
            kind: .android,
            state: .live,
            displayName: "Pixel 10",
            actions: actions,
            controlEpoch: 2,
            controlOwner: .user,
            canControl: true
        )
        let first = MockLiveSurfaceSocket(behavior: .readyThenFail)
        let second = MockLiveSurfaceSocket(behavior: .hold)
        let client = MockLiveSurfaceClient(surface: userOwned, sockets: [first, second])
        let vm = LiveSurfaceMirrorViewModel(reconnectSleep: { _ in })

        await vm.load(sessionId: "s-1", scope: .standard, capabilities: caps, client: client)
        vm.openOverlay(client: client)
        for _ in 0..<50 where client.wsCreatedCount < 2 {
            try? await Task.sleep(for: .milliseconds(20))
        }
        XCTAssertGreaterThanOrEqual(client.wsCreatedCount, 2)
        vm.disconnect()

        let failSocket = MockLiveSurfaceSocket(behavior: .failInputSend)
        let failClient = MockLiveSurfaceClient(surface: userOwned, sockets: [failSocket])
        await vm.load(sessionId: "s-1", scope: .standard, capabilities: caps, client: failClient)
        vm.openOverlay(client: failClient)
        try? await Task.sleep(for: .milliseconds(50))
        vm.handleServerEvent(.ready(surfaceId: "surf-1", kind: .android, state: .live, generation: 1, controlEpoch: 2, controlOwner: .user, canControl: true, actions: actions, geometry: nil))
        vm.toggleControl()
        vm.handleServerEvent(.controlChanged(surfaceId: "surf-1", controlEpoch: 3, controlOwner: .user, controlOwnerLabel: nil, canControl: true, previousEpoch: 2))
        XCTAssertTrue(vm.holdsLocalControlLease)
        vm.textInputDraft = "전송 실패 초안"
        let sent = await vm.submitTextInput()
        XCTAssertFalse(sent)
        XCTAssertEqual(vm.textInputDraft, "전송 실패 초안")
        vm.disconnect()
    }

    @MainActor
    func testTerminalTicketErrorStopsReconnectAndDiscardsFrame() async {
        let caps = LiveSurfaceCapabilities(surface: true, android: true, ios: false, chrome: false, remoteControl: true)
        let surface = LiveSurfaceSummary(
            surfaceId: "surf-404",
            sessionId: "s-1",
            kind: .android,
            state: .live,
            displayName: "Pixel 10",
            controlEpoch: 1,
            controlOwner: .none,
            canControl: true
        )
        let client = MockLiveSurfaceClient(
            surface: surface,
            sockets: [MockLiveSurfaceSocket(behavior: .hold)],
            ticketError: DomainError.serverRefused(code: LiveSurfaceContract.errorNotFound, message: "not found")
        )
        let vm = LiveSurfaceMirrorViewModel(reconnectSleep: { _ in })
        await vm.load(sessionId: "s-1", scope: .standard, capabilities: caps, client: client)
        client.setListResult(.success([]))
        vm.openOverlay(client: client)
        try? await Task.sleep(for: .milliseconds(80))
        XCTAssertEqual(client.ticketCalls, 1)
        XCTAssertFalse(vm.isShowingOverlay)
        XCTAssertNil(vm.latestFrameData)
        XCTAssertTrue(vm.surfaces.isEmpty)
    }

    @MainActor
    func testSensitivePauseDeviceLockControlLeaseAndInputAckRules() async {
        let caps = LiveSurfaceCapabilities(surface: true, android: true, ios: false, chrome: false, remoteControl: true)
        let noTextActions = LiveSurfaceActionCapabilities(tap: true, swipe: true, unicodeText: false, home: true, back: false, enter: false)
        let surface = LiveSurfaceSummary(
            surfaceId: "surf-1",
            sessionId: "s-1",
            kind: .android,
            state: .live,
            displayName: "Pixel 10",
            actions: noTextActions,
            controlEpoch: 1,
            controlOwner: .user,
            canControl: true
        )
        let socket = MockLiveSurfaceSocket(behavior: .hold)
        let client = MockLiveSurfaceClient(surface: surface, sockets: [socket])
        let vm = LiveSurfaceMirrorViewModel(reconnectSleep: { _ in })
        await vm.load(sessionId: "s-1", scope: .standard, capabilities: caps, client: client)
        vm.openOverlay(client: client)
        try? await Task.sleep(for: .milliseconds(50))

        vm.handleServerEvent(.ready(surfaceId: "surf-1", kind: .android, state: .live, generation: 1, controlEpoch: 1, controlOwner: .user, canControl: true, actions: noTextActions, geometry: nil))
        XCTAssertFalse(vm.holdsLocalControlLease)
        XCTAssertEqual(
            LiveSurfaceMirrorCopy.controlStatusTitle(surface: surface, isReadonly: false, holdsLocalControlLease: vm.holdsLocalControlLease),
            "다른 기기에서 다루는 중"
        )
        vm.toggleControl()
        vm.handleServerEvent(.controlChanged(surfaceId: "surf-1", controlEpoch: 2, controlOwner: .user, controlOwnerLabel: nil, canControl: true, previousEpoch: 1))
        XCTAssertTrue(vm.holdsLocalControlLease)
        XCTAssertEqual(
            LiveSurfaceMirrorCopy.controlStatusTitle(surface: vm.activeSurface!, isReadonly: false, holdsLocalControlLease: vm.holdsLocalControlLease),
            "내가 다루는 중"
        )
        vm.openTextInput()
        XCTAssertFalse(vm.isShowingTextInput)

        let textActions = LiveSurfaceActionCapabilities(tap: true, swipe: true, unicodeText: true, home: true, back: true, enter: true)
        vm.handleServerEvent(.ready(surfaceId: "surf-1", kind: .android, state: .live, generation: 1, controlEpoch: 2, controlOwner: .user, canControl: true, actions: textActions, geometry: nil))
        XCTAssertFalse(vm.holdsLocalControlLease)
        vm.toggleControl()
        vm.handleServerEvent(.controlChanged(surfaceId: "surf-1", controlEpoch: 3, controlOwner: .user, controlOwnerLabel: nil, canControl: true, previousEpoch: 2))
        vm.textInputDraft = "안녕하세요"
        let sent = await vm.submitTextInput()
        XCTAssertTrue(sent)
        XCTAssertEqual(vm.textInputDraft, "안녕하세요")
        let pendingId = try! XCTUnwrap(vm.pendingTextInputId)
        vm.handleServerEvent(.inputAck(inputId: pendingId, controlEpoch: 3, accepted: false))
        XCTAssertEqual(vm.textInputDraft, "안녕하세요")
        XCTAssertEqual(vm.statusToast, "글자를 넣지 못했어요")

        let sentAgain = await vm.submitTextInput()
        XCTAssertTrue(sentAgain)
        let pendingId2 = try! XCTUnwrap(vm.pendingTextInputId)
        vm.handleServerEvent(.inputAck(inputId: pendingId2, controlEpoch: 3, accepted: true))
        XCTAssertEqual(vm.textInputDraft, "")
        XCTAssertEqual(vm.statusToast, "글자를 넣었어요")

        var frame = Data([0x41, 0x46, 0x4C, 0x53, 1, 2, 0, 0])
        frame.append(contentsOf: [0, 0, 0, 0, 0, 0, 0, 1])
        frame.append(contentsOf: [0, 0, 0, 0, 0, 0, 0, 1])
        frame.append(contentsOf: [0, 0, 0, 0, 0, 0, 0, 10])
        frame.append(contentsOf: [0x01, 0x00, 0x02, 0x00])
        frame.append(contentsOf: [0x89, 0x50, 0x4E, 0x47])
        vm.handleBinaryFrame(frame)
        XCTAssertNotNil(vm.latestFrameData)
        XCTAssertTrue(vm.canCaptureCurrentFrame)

        vm.handleServerEvent(.state(surfaceId: "surf-1", state: .paused, generation: 1, lastFrameAt: nil, pauseReason: .sensitiveScreen, reasonCode: LiveSurfaceContract.errorSensitiveScreen, message: nil))
        XCTAssertNil(vm.latestFrameData)
        XCTAssertFalse(vm.canCaptureCurrentFrame)

        vm.handleServerEvent(.state(surfaceId: "surf-1", state: .paused, generation: 1, lastFrameAt: nil, pauseReason: .deviceLocked, reasonCode: LiveSurfaceContract.errorDeviceLocked, message: nil))
        XCTAssertEqual(
            LiveSurfaceMirrorCopy.controlStatusTitle(surface: vm.activeSurface!, isReadonly: false, holdsLocalControlLease: false),
            "기기가 잠겨 있어요"
        )

        let formatted = LiveSurfaceMirrorCopy.formatLastFrameTime("2026-12-26T13:40:15.123Z")
        XCTAssertEqual(formatted?.count, 8)
        XCTAssertEqual(formatted?.filter({ $0 == ":" }).count, 2)

        vm.handleScenePhase(.inactive, client: client)
        try? await Task.sleep(for: .milliseconds(30))
        XCTAssertFalse(socket.sent.contains { $0.contains("\"type\":\"pause\"") })

        vm.handleScenePhase(.background, client: client)
        try? await Task.sleep(for: .milliseconds(30))
        XCTAssertTrue(socket.sent.contains { $0.contains("\"type\":\"pause\"") && $0.contains("backgrounded") })
        vm.disconnect()
    }

    @MainActor
    func testDoubleToggleControlSendsSingleClaimAndClosed409TerminatesWithKoreanMessage() async {
        let caps = LiveSurfaceCapabilities(surface: true, android: true, ios: false, chrome: false, remoteControl: true)
        let surface = LiveSurfaceSummary(
            surfaceId: "surf-dup",
            sessionId: "s-1",
            kind: .android,
            state: .live,
            displayName: "Pixel 10",
            controlEpoch: 1,
            controlOwner: .none,
            canControl: true
        )
        let socket = MockLiveSurfaceSocket(behavior: .hold)
        let client = MockLiveSurfaceClient(surface: surface, sockets: [socket])
        let vm = LiveSurfaceMirrorViewModel(reconnectSleep: { _ in })
        await vm.load(sessionId: "s-1", scope: .standard, capabilities: caps, client: client)
        vm.openOverlay(client: client)
        try? await Task.sleep(for: .milliseconds(40))

        vm.handleServerEvent(.ready(surfaceId: "surf-dup", kind: .android, state: .live, generation: 1, controlEpoch: 1, controlOwner: .none, canControl: true, actions: surface.actions, geometry: nil))
        vm.toggleControl()
        vm.toggleControl()
        try? await Task.sleep(for: .milliseconds(40))
        let claims = socket.sent.filter { $0.contains("\"type\":\"control.claim\"") }
        XCTAssertEqual(claims.count, 1)
        XCTAssertTrue(vm.isAwaitingControlClaim)

        vm.handleServerEvent(.controlChanged(surfaceId: "surf-dup", controlEpoch: 2, controlOwner: .user, controlOwnerLabel: nil, canControl: true, previousEpoch: 1))
        XCTAssertFalse(vm.isAwaitingControlClaim)
        XCTAssertTrue(vm.holdsLocalControlLease)
        vm.disconnect()

        let closedClient = MockLiveSurfaceClient(
            surface: surface,
            sockets: [MockLiveSurfaceSocket(behavior: .hold)],
            ticketError: DomainError.serverRefused(code: LiveSurfaceContract.errorClosed, message: "Live surface closed after zero active viewers.")
        )
        await vm.load(sessionId: "s-1", scope: .standard, capabilities: caps, client: closedClient)
        closedClient.setListResult(.success([]))
        vm.openOverlay(client: closedClient)
        try? await Task.sleep(for: .milliseconds(80))
        XCTAssertEqual(closedClient.ticketCalls, 1)
        XCTAssertFalse(vm.isShowingOverlay)
        XCTAssertEqual(vm.errorMessage, "실행 화면이 종료되었어요.")
    }

    @MainActor
    func testTransientRefreshFailurePreservesExistingSurfaces() async {
        let caps = LiveSurfaceCapabilities(surface: true, android: true, ios: false, chrome: false, remoteControl: true)
        let surface = LiveSurfaceSummary(surfaceId: "surf-1", sessionId: "s-1", kind: .android, state: .live, displayName: "Pixel 10", canControl: true)
        let client = MockLiveSurfaceClient(surface: surface, sockets: [MockLiveSurfaceSocket(behavior: .hold)])
        let vm = LiveSurfaceMirrorViewModel(reconnectSleep: { _ in })
        await vm.load(sessionId: "s-1", scope: .standard, capabilities: caps, client: client)
        XCTAssertEqual(vm.surfaces.count, 1)

        client.setListResult(.failure(DomainError.networkFailure("offline")))
        await vm.refreshSurfaces(client: client)
        XCTAssertEqual(vm.surfaces.count, 1)
    }
}
