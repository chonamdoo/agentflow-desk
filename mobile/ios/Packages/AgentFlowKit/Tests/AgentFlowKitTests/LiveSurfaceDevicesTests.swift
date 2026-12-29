#if os(macOS)
@testable import AgentFlowData
@testable import AgentFlowDomain
@testable import AgentFlowFeatures
import Foundation
import SwiftUI
import XCTest

private final class QuietSocket: LiveSurfaceWebSocketTask, @unchecked Sendable {
    private let lock = NSLock()
    private var texts: [String] = []
    private var waiting: CheckedContinuation<URLSessionWebSocketTask.Message, Error>?
    private var cancelled = false
    private let ignoresCancel: Bool

    init(ignoresCancel: Bool = false) {
        self.ignoresCancel = ignoresCancel
    }

    func deliver(_ result: Result<URLSessionWebSocketTask.Message, Error>) {
        let current = lock.withLock {
            defer { waiting = nil }
            return waiting
        }
        current?.resume(with: result)
    }

    var isReceiving: Bool { lock.withLock { waiting != nil } }

    func types() -> [String] {
        lock.withLock { texts }.compactMap {
            (try? JSONSerialization.jsonObject(with: Data($0.utf8)) as? [String: Any])?["type"] as? String
        }
    }

    var isCancelled: Bool { lock.withLock { cancelled } }

    func resume() {}

    func send(_ message: URLSessionWebSocketTask.Message) async throws {
        if case .string(let text) = message { lock.withLock { texts.append(text) } }
    }

    func receive() async throws -> URLSessionWebSocketTask.Message {
        try await withCheckedThrowingContinuation { next in
            let closed = lock.withLock {
                if !cancelled { waiting = next }
                return cancelled
            }
            if closed { next.resume(throwing: CancellationError()) }
        }
    }

    func cancel(with closeCode: URLSessionWebSocketTask.CloseCode, reason: Data?) {
        let current = lock.withLock {
            cancelled = true
            guard !ignoresCancel else { return CheckedContinuation<URLSessionWebSocketTask.Message, Error>?.none }
            defer { waiting = nil }
            return waiting
        }
        current?.resume(throwing: CancellationError())
    }
}

private final class Gate: @unchecked Sendable {
    private let lock = NSLock()
    private var isHeld = false
    private var waiters: [CheckedContinuation<Void, Never>] = []

    var waiting: Int { lock.withLock { waiters.count } }

    func hold() { lock.withLock { isHeld = true } }

    func pass() async {
        await withCheckedContinuation { next in
            let goes = lock.withLock {
                if isHeld { waiters.append(next) }
                return !isHeld
            }
            if goes { next.resume() }
        }
    }

    func release() {
        let ready = lock.withLock {
            isHeld = false
            defer { waiters = [] }
            return waiters
        }
        ready.forEach { $0.resume() }
    }
}

private final class DeskStub: LiveSurfaceClientProtocol, LiveSurfaceDevicePowerClientProtocol, @unchecked Sendable {
    private let lock = NSLock()
    private var open: [LiveSurfaceSummary]
    private var created: [LiveSurfaceCreateRequest] = []
    private var opened: [(id: String, socket: QuietSocket)] = []
    private var deleted: [String] = []
    private var shutDown: [(LiveSurfaceKind, String)] = []
    private var deviceEntries: [LiveSurfaceDevice]
    private var shutdownFailure: DomainError?
    private let refusal: DomainError?
    private let goneIds: Set<String>
    private let ignoresCancel: Bool
    let creating = Gate()
    let ticketing = Gate()
    let shuttingDown = Gate()
    private var latest: LiveSurfaceCapabilities
    private let canControl: Bool

    init(
        open: [LiveSurfaceSummary] = [],
        deviceEntries: [LiveSurfaceDevice] = devices,
        refusal: DomainError? = nil,
        shutdownFailure: DomainError? = nil,
        latest: LiveSurfaceCapabilities = allTools,
        canControl: Bool = true,
        goneIds: Set<String> = [],
        ignoresCancel: Bool = false
    ) {
        self.goneIds = goneIds
        self.ignoresCancel = ignoresCancel
        self.open = open
        self.deviceEntries = deviceEntries
        self.refusal = refusal
        self.shutdownFailure = shutdownFailure
        self.latest = latest
        self.canControl = canControl
    }

    var requests: [LiveSurfaceCreateRequest] { lock.withLock { created } }
    var deletions: [String] { lock.withLock { deleted } }
    var shutdowns: [(LiveSurfaceKind, String)] { lock.withLock { shutDown } }
    var sockets: [(id: String, socket: QuietSocket)] { lock.withLock { opened } }

    func fetchCapabilities() async throws -> LiveSurfaceCapabilities { lock.withLock { latest } }

    func closeAll() { lock.withLock { open = [] } }

    func setOpen(_ next: [LiveSurfaceSummary]) { lock.withLock { open = next } }

    func setDevices(_ next: [LiveSurfaceDevice]) { lock.withLock { deviceEntries = next } }

    func setShutdownFailure(_ next: DomainError?) { lock.withLock { shutdownFailure = next } }

    func report(_ next: LiveSurfaceCapabilities) { lock.withLock { latest = next } }

    func listSurfaces(sessionId: String) async throws -> LiveSurfaceListResponse {
        LiveSurfaceListResponse(surfaces: lock.withLock { open }, mobileSingleSurfaceEnforced: true)
    }

    func createSurface(sessionId: String, request: LiveSurfaceCreateRequest) async throws -> LiveSurfaceSummary {
        await creating.pass()
        return try lock.withLock {
            created.append(request)
            if let refusal { throw refusal }
            let made = surface("made-\(created.count)", request.kind, name: request.targetId ?? "Chrome", canControl: canControl)
            open.append(made)
            return made
        }
    }

    func fetchSurface(surfaceId: String) async throws -> LiveSurfaceSummary {
        try XCTUnwrap(lock.withLock { open.first { $0.surfaceId == surfaceId } })
    }

    func deleteSurface(surfaceId: String) async throws {
        lock.withLock {
            deleted.append(surfaceId)
            open.removeAll { $0.surfaceId == surfaceId }
        }
    }

    func shutdownDevice(platform: LiveSurfaceKind, deviceId: String) async throws {
        await shuttingDown.pass()
        try lock.withLock {
            if let shutdownFailure { throw shutdownFailure }
            shutDown.append((platform, deviceId))
        }
    }

    func issueTicket(surfaceId: String) async throws -> LiveSurfaceTicketResponse {
        await ticketing.pass()
        if goneIds.contains(surfaceId) {
            lock.withLock { open.removeAll { $0.surfaceId == surfaceId } }
            throw DomainError.serverRefused(code: LiveSurfaceContract.errorNotFound, message: "gone")
        }
        return LiveSurfaceTicketResponse(
            surfaceId: surfaceId, ticket: "lst_test", wsPath: "/ws/live-surface", expiresAt: "2026-12-28T15:00:00Z",
            ttlSecs: 30, ticketScope: "live_surface", canControl: canControl
        )
    }

    func listDevices() async throws -> [LiveSurfaceDevice] { lock.withLock { deviceEntries } }

    func webSocketURL(surfaceId: String, ticket: String) async -> URL? {
        URL(string: "wss://desk.tail.ts.net/ws/live-surface?surfaceId=\(surfaceId)")
    }

    func makeWebSocket(url: URL) -> any LiveSurfaceWebSocketTask {
        let socket = QuietSocket(ignoresCancel: ignoresCancel)
        let id = URLComponents(url: url, resolvingAgainstBaseURL: false)?.queryItems?.first?.value ?? ""
        lock.withLock { opened.append((id, socket)) }
        return socket
    }
}

private let personalPhone = "R3CW123456"
private let simulatorId = "12345678-1234-4234-8234-1234567890AB"
private let allTools = LiveSurfaceCapabilities(surface: true, android: true, ios: true, chrome: true, remoteControl: true)
private let devices = [
    LiveSurfaceDevice(platform: .android, deviceId: "emulator-5554", name: "Pixel 10", state: "device"),
    LiveSurfaceDevice(platform: .android, deviceId: personalPhone, name: "SM_S921N", state: "device"),
    LiveSurfaceDevice(platform: .android, deviceId: "avd:Tablet", name: "Tablet", state: "stopped"),
    LiveSurfaceDevice(platform: .ios, deviceId: simulatorId, name: "iPhone 17", state: "Booted")
]

private func surface(
    _ id: String,
    _ kind: LiveSurfaceKind,
    name: String,
    canControl: Bool = true
) -> LiveSurfaceSummary {
    LiveSurfaceSummary(
        surfaceId: id, sessionId: "s-1", kind: kind, state: .live, displayName: name,
        actions: LiveSurfaceActionCapabilities(tap: true, swipe: true, unicodeText: true, home: true, back: kind != .ios, enter: true),
        controlEpoch: 1, controlOwner: .agent, canControl: canControl
    )
}

private func frame(_ seq: UInt8) -> Data {
    Data([0x41, 0x46, 0x4C, 0x53, 1, 2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, seq]
        + [0, 0, 0, 0, 0, 0, 0, 10, 0x01, 0x00, 0x02, 0x00, 0x89, 0x50, 0x4E, 0x47])
}

@MainActor
final class LiveSurfaceDevicesTests: XCTestCase {
    private func loaded(
        _ stub: DeskStub,
        scope: MobileScope? = .standard,
        capabilities: LiveSurfaceCapabilities = allTools
    ) async -> LiveSurfaceMirrorViewModel {
        let model = LiveSurfaceMirrorViewModel(reconnectSleep: { _ in try? await Task.sleep(for: .milliseconds(5)) })
        await model.load(sessionId: "s-1", contextKey: "desk", scope: scope, capabilities: capabilities, client: stub)
        await model.openDevices(client: stub)
        return model
    }

    private func choice(_ model: LiveSurfaceMirrorViewModel, _ kind: LiveSurfaceKind) throws -> LiveSurfaceChoice {
        try XCTUnwrap(model.choices.first { $0.kind == kind })
    }

    private func state(_ next: LiveSurfaceState, _ reason: String? = nil) -> LiveSurfaceServerEvent {
        .state(
            surfaceId: "made-1", state: next, generation: 1, lastFrameAt: nil,
            pauseReason: nil, reasonCode: reason, message: nil
        )
    }

    private func ready(_ surface: LiveSurfaceSummary) -> LiveSurfaceServerEvent {
        .ready(
            surfaceId: surface.surfaceId, kind: surface.kind, state: .live, generation: 1, controlEpoch: 1,
            controlOwner: .agent, canControl: true, actions: surface.actions, geometry: nil
        )
    }

    func testPersonalPhonesAreNeverListedOrOpened() async throws {
        let stub = DeskStub(open: [surface("mine", .android, name: personalPhone)])
        let model = await loaded(stub)
        XCTAssertFalse(model.choices.contains { $0.targetId == personalPhone || $0.surfaceId == "mine" }, "\(model.choices)")
        XCTAssertEqual(try choice(model, .android).targetId, "emulator-5554")
        for id in [personalPhone, "192.168.0.7:5555", nil] {
            let forced = LiveSurfaceChoice(kind: .android, targetId: id, name: "SM_S921N", availability: .closed)
            stub.closeAll()
            await model.open(forced, client: stub)
            XCTAssertEqual(model.errorMessage, LiveSurfaceOpenCopy.noRunningDevice(.android))
        }
        XCTAssertTrue(stub.requests.isEmpty)
        XCTAssertFalse(model.isShowingOverlay)
    }

    func testLateCreationNeverReopensAClosedOrDowngradedMirror() async throws {
        for downgrade in [nil, MobileScope.readonly, .standard] as [MobileScope?] {
            let stub = DeskStub(open: [surface("a", .android, name: "emulator-5554")])
            let model = await loaded(stub)
            await model.open(try choice(model, .android), client: stub)
            stub.creating.hold()
            let ios = try choice(model, .ios)
            let opening = Task { await model.open(ios, client: stub) }
            await waitForScreen("생성 대기") { stub.creating.waiting == 1 }
            if downgrade == .standard {
                model.closeOverlay(client: stub)
            } else {
                await model.load(sessionId: "s-1", contextKey: "desk", scope: downgrade, capabilities: allTools, client: stub)
            }
            XCTAssertNil(model.openingChoice)
            stub.creating.release()
            await opening.value
            XCTAssertFalse(model.isShowingOverlay)
            XCTAssertEqual(stub.deletions, ["made-1"])
            XCTAssertFalse(model.surfaces.contains { $0.surfaceId == "made-1" })
            model.close()
        }
    }

    func testFailedReopenLeavesTheEmptyMirror() async throws {
        let stub = DeskStub(
            open: [surface("gone", .android, name: "emulator-5554")],
            refusal: .serverRefused(code: "in_use", message: "refused"), goneIds: ["gone"]
        )
        let model = await loaded(stub)
        stub.creating.hold()
        await model.open(try choice(model, .android), client: stub)
        await waitForScreen("다시 만들기") { stub.creating.waiting == 1 }
        XCTAssertNil(model.activeSurface)
        let screen = HostedScreen(LiveSurfaceStageView(viewModel: model, client: stub), height: 844)
        defer { screen.close() }
        XCTAssertTrue(screen.isEnabled("live-surface-close"), "\(screen.identifiers())")
        stub.creating.release()
        await waitForScreen("목록으로 돌아감") { model.presentation == .devices }
        XCTAssertEqual(model.errorMessage, "다른 대화에서 이 기기를 쓰고 있어요. 그 대화에서 닫으면 열 수 있어요.")
        model.close()
    }

    func testControlStaysLockedUntilTheSocketIsReady() async throws {
        let android = surface("a", .android, name: "emulator-5554")
        let stub = DeskStub(open: [android])
        let model = await loaded(stub)
        await model.open(try choice(model, .android), client: stub)
        await waitForScreen("연결") { stub.sockets.first?.socket.isReceiving == true }
        XCTAssertEqual(model.activeSurface?.state, .live)
        let view = LiveSurfaceMirrorView(viewModel: model, client: stub)
        let beforeReadyMenu = view.overflowActions(surface: try XCTUnwrap(model.activeSurface), isReadonly: false, isDisconnected: false)
        let beforeClaim = try XCTUnwrap(beforeReadyMenu.first { $0.id == "live-surface-control-toggle" })
        XCTAssertFalse(beforeClaim.isEnabled)
        model.toggleControl()
        XCTAssertFalse(model.isAwaitingControlClaim)

        model.handleServerEvent(ready(android))
        let readyMenu = view.overflowActions(surface: try XCTUnwrap(model.activeSurface), isReadonly: false, isDisconnected: false)
        let claimItem = try XCTUnwrap(readyMenu.first { $0.id == "live-surface-control-toggle" })
        XCTAssertTrue(claimItem.isEnabled)
        claimItem.action()
        await waitForScreen("제어 요청") { stub.sockets[0].socket.types().filter { $0 == "control.claim" }.count == 1 }
        model.close()
    }

    func testTheOldSocketCannotTouchTheNewScreen() async throws {
        for late in [Result<URLSessionWebSocketTask.Message, Error>.success(.data(frame(9))),
                     .success(.string(#"{"type":"error","code":"forbidden","message":"no","retryable":false}"#)),
                     .failure(URLError(.networkConnectionLost))] {
            let ios = surface("b", .ios, name: simulatorId)
            let stub = DeskStub(open: [surface("a", .android, name: "emulator-5554"), ios], ignoresCancel: true)
            let model = await loaded(stub)
            await model.open(try choice(model, .android), client: stub)
            await waitForScreen("A") { stub.sockets.first?.socket.isReceiving == true }
            await model.open(try choice(model, .ios), client: stub)
            await waitForScreen("B") { stub.sockets.count == 2 && stub.sockets[1].socket.isReceiving }
            model.handleServerEvent(ready(ios))
            stub.sockets[0].socket.deliver(late)
            try await Task.sleep(for: .milliseconds(30))
            XCTAssertNil(model.latestFrameData)
            XCTAssertEqual(model.activeSurface?.surfaceId, "b")
            XCTAssertTrue(model.canControlActiveSurface())
            XCTAssertFalse(stub.sockets[1].socket.isCancelled)
            XCTAssertEqual(stub.sockets.count, 2)
            stub.sockets[1].socket.deliver(.success(.data(frame(1))))
            await waitForScreen("B 화면") { model.latestFrameData != nil }
            model.close()
            stub.sockets[1].socket.deliver(.failure(CancellationError()))
        }
    }

    func testBackgroundWhileConnectingPausesAfterWatch() async throws {
        let stub = DeskStub(open: [surface("a", .android, name: "emulator-5554")])
        let model = await loaded(stub)
        stub.ticketing.hold()
        await model.open(try choice(model, .android), client: stub)
        await waitForScreen("티켓 대기") { stub.ticketing.waiting == 1 }
        model.handleScenePhase(.background, client: stub)
        stub.ticketing.release()
        await waitForScreen("숨긴 채 연결") { stub.sockets.first?.socket.isReceiving == true }
        let socket = stub.sockets[0].socket
        model.handleServerEvent(ready(try XCTUnwrap(model.activeSurface)))
        model.handleServerEvent(.state(
            surfaceId: "a", state: .live, generation: 1, lastFrameAt: nil, pauseReason: nil, reasonCode: nil, message: nil
        ))
        try await Task.sleep(for: .milliseconds(30))
        XCTAssertEqual(socket.types(), ["hello", "watch", "pause"])
        model.handleScenePhase(.active, client: stub)
        await waitForScreen("돌아옴") { socket.types().last == "resume" }
        model.close()
    }

    func testIosHasNoBackAndTheMenuOffersSwitching() async throws {
        let stub = DeskStub(open: [surface("b", .ios, name: simulatorId)])
        let model = await loaded(stub)
        await model.open(try choice(model, .ios), client: stub)
        let forged = LiveSurfaceSummary(
            surfaceId: "b", sessionId: "s-1", kind: .ios, state: .live, displayName: simulatorId,
            actions: LiveSurfaceActionCapabilities(tap: true, swipe: true, unicodeText: true, home: true, back: true, enter: true),
            canControl: true
        )
        let view = LiveSurfaceMirrorView(viewModel: model, client: stub)
        for item in [try XCTUnwrap(model.activeSurface), forged] {
            XCTAssertEqual(view.headActions(surface: item, isReadonly: false, isDisconnected: false).map(\.id), ["live-surface-key-home"])
        }
        let menu = view.overflowActions(surface: forged, isReadonly: false, isDisconnected: false)
        XCTAssertEqual(menu.map(\.label), ["스트림 새로고침", "화면 회전", "최근 앱", "넘겨받기", "기기 전환", "미러링 종료", "전원 종료"])
        XCTAssertEqual(menu[4].choices.map(\.label), ["iPhone 17", "Pixel 10", "Tablet", "Chrome"])
        XCTAssertEqual(menu[4].choices[2].detail, "Android 에뮬레이터 · 꺼짐 · 켜기")

        await model.load(sessionId: "s-1", contextKey: "desk", scope: .readonly, capabilities: allTools, client: stub)
        await model.openDevices(client: stub)
        XCTAssertEqual(view.overflowActions(surface: forged, isReadonly: true, isDisconnected: false).map(\.label), ["스트림 새로고침"])
        model.close()
    }

    func testTheChipRefreshesCapabilities() async throws {
        let stub = DeskStub(open: [surface("a", .android, name: "emulator-5554")])
        let model = LiveSurfaceMirrorViewModel(reconnectSleep: { _ in })
        await model.load(
            sessionId: "s-1", scope: .standard, capabilities: LiveSurfaceCapabilities(surface: true, android: true), client: stub
        )
        model.openOverlay(client: stub)
        await waitForScreen("새 능력") { model.capabilities == allTools }
        XCTAssertFalse(model.isInputLocked)
        model.close()
    }

    func testCapabilitiesOpenOnlyWhatTheServerReports() async throws {
        let mixed = LiveSurfaceCapabilities.from(schema: 1, items: [
            LiveSurfaceContract.capLiveSurface: .available,
            LiveSurfaceContract.capLiveAndroid: .unavailable(reason: "missing_dependency"),
            LiveSurfaceContract.capLiveIOS: .unavailable(reason: "unsupported_platform"),
            LiveSurfaceContract.capLiveChrome: .available
        ])
        let model = await loaded(DeskStub(latest: mixed), capabilities: mixed)
        XCTAssertEqual(model.choices.map(\.kind), [.android, .ios, .chrome])
        XCTAssertEqual(try choice(model, .android).unavailableReason, "컴퓨터에 Android 개발 도구가 없어요. 설치하면 열 수 있어요.")
        XCTAssertEqual(try choice(model, .ios).unavailableReason, "Mac에 연결했을 때만 열 수 있어요.")
        XCTAssertEqual(try choice(model, .chrome).availability, .closed)
        XCTAssertFalse(mixed.allowsRemoteControl(kind: .chrome, scope: .standard))

        for closed in [LiveSurfaceCapabilities.from(schema: 1, items: nil), .from(schema: 2, items: [LiveSurfaceContract.capLiveSurface: .available])] {
            let hidden = await loaded(DeskStub(latest: closed), capabilities: closed)
            XCTAssertFalse(hidden.canOpenDevices)
            XCTAssertFalse(hidden.isPresented)
            XCTAssertTrue(hidden.choices.allSatisfy { $0.unavailableReason != nil })
        }
    }

    func testOpensAndSwitchesOneDeviceAtATime() async throws {
        let stub = DeskStub()
        let model = await loaded(stub)
        XCTAssertEqual(model.choices.map(\.name), ["Pixel 10", "Tablet", "iPhone 17", "Chrome"])
        XCTAssertEqual(model.choices[1].requiresBoot, true)
        XCTAssertEqual(model.statusText(of: model.choices[1]), "꺼짐 · 켜기")

        await model.open(try choice(model, .android), client: stub)
        await waitForScreen("Android 연결") { stub.sockets.count == 1 }
        XCTAssertTrue(model.isShowingOverlay)
        XCTAssertEqual(model.activeSurface.map(model.displayName), "Pixel 10")
        model.handleBinaryFrame(frame(1))
        XCTAssertNotNil(model.latestFrameData)

        await model.open(try choice(model, .ios), client: stub)
        await waitForScreen("iOS 연결") { stub.sockets.count == 2 }
        XCTAssertNil(model.latestFrameData)
        XCTAssertTrue(stub.sockets[0].socket.isCancelled)

        await model.open(try choice(model, .android), client: stub)
        await waitForScreen("Android 다시 연결") { stub.sockets.count == 3 }
        XCTAssertEqual(stub.requests, [
            LiveSurfaceCreateRequest(kind: .android, targetId: "emulator-5554"),
            LiveSurfaceCreateRequest(kind: .ios, targetId: simulatorId)
        ])
        XCTAssertEqual(stub.sockets.map(\.id), ["made-1", "made-2", "made-1"])

        model.closeOverlay(client: stub)
        XCTAssertEqual(model.presentation, .devices)
        model.close()
        XCTAssertFalse(model.isPresented)
        XCTAssertTrue(model.surfaces.isEmpty)
        XCTAssertTrue(stub.sockets.allSatisfy(\.socket.isCancelled))
    }

    func testRefusalsShowKoreanReasonsAndStayOnTheList() async throws {
        let missing = LiveSurfaceCapabilities.from(schema: 1, items: [
            LiveSurfaceContract.capLiveSurface: .available,
            LiveSurfaceContract.capLiveAndroid: .unavailable(reason: "missing_dependency")
        ])
        let cases = [
            ("in_use", "다른 대화에서 이 기기를 쓰고 있어요. 그 대화에서 닫으면 열 수 있어요."),
            ("capability_unavailable", "컴퓨터에 Android 개발 도구가 없어요. 설치하면 열 수 있어요."),
            ("live_surface_limit_exceeded", "열어 둔 화면이 너무 많아요. 하나를 닫고 다시 열어 주세요.")
        ]
        for (code, message) in cases {
            let stub = DeskStub(refusal: .serverRefused(code: code, message: "refused"))
            let model = await loaded(stub)
            stub.report(missing)
            await model.open(try choice(model, .android), client: stub)
            XCTAssertEqual(model.errorMessage, message, code)
            XCTAssertEqual(model.presentation, .devices, code)
            XCTAssertNil(model.openingChoice, code)
            XCTAssertTrue(stub.sockets.isEmpty, code)
            XCTAssertEqual(try choice(model, .android).unavailableReason != nil, code == "capability_unavailable", code)
        }
    }

    func testForcedPauseResumesOnlyInForegroundAfterServerIsLive() async throws {
        let stub = DeskStub()
        let model = await loaded(stub)
        await model.open(try choice(model, .android), client: stub)
        await waitForScreen("연결") { stub.sockets.first?.socket.types().contains("watch") == true }
        let socket = stub.sockets[0].socket
        model.handleServerEvent(state(.starting))
        model.toggleControl()
        XCTAssertEqual(model.statusToast, "화면이 나오면 다시 눌러 주세요")
        model.handleServerEvent(state(.live))
        func resumes() -> Int { socket.types().filter { $0 == "resume" }.count }

        for (index, reason) in [LiveSurfaceContract.errorSensitiveScreen, LiveSurfaceContract.errorDeviceLocked].enumerated() {
            model.handleBinaryFrame(frame(UInt8(index * 2 + 1)))
            XCTAssertNotNil(model.latestFrameData)
            model.handleServerEvent(state(.paused, reason))
            XCTAssertNil(model.latestFrameData)
            model.handleBinaryFrame(frame(UInt8(index * 2 + 2)))
            XCTAssertNil(model.latestFrameData)
            model.handleServerEvent(state(.live))
            await waitForScreen("\(reason) 뒤 이어 보기") { resumes() == index + 1 }
        }
        model.handleServerEvent(state(.live))

        model.handleServerEvent(state(.paused, LiveSurfaceContract.errorDeviceLocked))
        model.handleScenePhase(.background, client: stub)
        model.handleServerEvent(state(.live))
        await waitForScreen("숨김 알림") { socket.types().last == "pause" }
        XCTAssertEqual(resumes(), 2)

        model.handleServerEvent(state(.paused, LiveSurfaceContract.errorDeviceLocked))
        model.handleScenePhase(.active, client: stub)
        await waitForScreen("돌아와서 이어 보기") { resumes() == 3 }
        model.handleServerEvent(.error(
            code: LiveSurfaceContract.errorDeviceLocked, message: "locked",
            retryable: true, controlEpoch: nil, inputId: nil
        ))
        model.handleServerEvent(state(.live))
        await waitForScreen("거절 뒤 다시 이어 보기") { resumes() == 4 }
        model.close()
    }

    func testReadonlyPhoneOnlyWatchesOpenDevices() async throws {
        let stub = DeskStub(open: [surface("made-1", .android, name: "emulator-5554", canControl: false)], canControl: false)
        let model = await loaded(stub, scope: .readonly)
        XCTAssertTrue(model.isInputLocked)
        XCTAssertEqual(model.statusText(of: try choice(model, .android)), "보기만")
        for kind in [LiveSurfaceKind.ios, .chrome] {
            await model.open(try choice(model, kind), client: stub)
            XCTAssertEqual(model.errorMessage, LiveSurfaceOpenCopy.readonlyClosed)
        }
        await model.open(try choice(model, .android), client: stub)
        await waitForScreen("보기 연결") { stub.sockets.first?.socket.types().contains("watch") == true }
        model.handleBinaryFrame(frame(1))
        XCTAssertNotNil(model.latestFrameData)
        XCTAssertFalse(model.canCaptureCurrentFrame)
        model.toggleControl()
        model.sendTap(x: 0.5, y: 0.5)
        model.sendKey(.home)
        model.openTextInput()

        let screen = HostedScreen(LiveSurfaceStageView(viewModel: model, client: stub), height: 844)
        defer { screen.close() }
        XCTAssertTrue(screen.texts().contains { $0.contains("보기만 할 수 있어요") }, "\(screen.texts())")
        for hidden in ["live-surface-key-home", "live-surface-key-back", "live-surface-control-toggle", "live-surface-text-input"] {
            XCTAssertNil(screen.element(hidden), hidden)
        }
        XCTAssertTrue(stub.requests.isEmpty)
        XCTAssertTrue(Set(stub.sockets[0].socket.types()).isSubset(of: ["hello", "watch", "frame.ack"]), "\(stub.sockets[0].socket.types())")

        let toolless = LiveSurfaceCapabilities(surface: true, android: true)
        await model.load(sessionId: "s-1", contextKey: "desk", scope: .standard, capabilities: toolless, client: stub)
        XCTAssertTrue(model.isInputLocked)
        model.close()
    }

    func testDeviceListAndMirrorFitNarrowPhones() async throws {
        let blocked = LiveSurfaceCapabilities(
            surface: true, android: true, chrome: true, remoteControl: true,
            unavailableReasons: [LiveSurfaceContract.capLiveIOS: "missing_dependency"]
        )
        for width in [320, 390] as [CGFloat] {
            for scheme in [ColorScheme.light, .dark] {
                let name = "\(width) \(scheme)"
                let stub = DeskStub(open: [surface("made-1", .android, name: "emulator-5554")], latest: blocked)
                let model = await loaded(stub, capabilities: blocked)
                let list = HostedScreen(LiveSurfaceStageView(viewModel: model, client: stub), colorScheme: scheme, width: width, height: 700)
                let tiles = try ["android", "ios", "chrome"].map { try XCTUnwrap(list.frame("live-surface-tile-\($0)"), $0) }
                XCTAssertEqual(tiles[0].width, tiles[2].width, accuracy: 1, name)
                XCTAssertGreaterThanOrEqual(tiles[1].minX - tiles[0].maxX, 8, name)
                XCTAssertGreaterThanOrEqual(tiles[2].minX - tiles[1].maxX, 8, name)
                XCTAssertEqual(tiles[2].maxX - tiles[0].minX, width - 32, accuracy: 1, name)
                let reason = try XCTUnwrap(list.frame("live-surface-reason-ios"), name)
                XCTAssertLessThanOrEqual(reason.width, width - 32, name)
                XCTAssertLessThanOrEqual(reason.maxY, (tiles.map(\.minY).min() ?? 0) - 8, name)
                XCTAssertFalse(list.isEnabled("live-surface-tile-ios"), name)
                XCTAssertTrue(list.press("live-surface-tile-android"), name)
                await waitForScreen("큰 화면 \(name)") { model.isShowingOverlay && stub.sockets.count == 1 }
                list.close()

                let mirror = HostedScreen(LiveSurfaceStageView(viewModel: model, client: stub), colorScheme: scheme, width: width, height: 700)
                let headControls = try [
                    "live-surface-switcher", "live-surface-status", "live-surface-close"
                ].map { try XCTUnwrap(mirror.frame($0), "\($0) \(mirror.identifiers())") }
                for (left, right) in zip(headControls, headControls.dropFirst()) {
                    XCTAssertLessThanOrEqual(left.maxX, right.minX + 1, name)
                }
                XCTAssertGreaterThanOrEqual(headControls[2].height, 44, name)
                let bottomControls = try [
                    "live-surface-key-back", "live-surface-key-home", "live-surface-open-text", "live-surface-menu"
                ].map { try XCTUnwrap(mirror.frame($0), "\($0) \(mirror.identifiers())") }
                for (left, right) in zip(bottomControls, bottomControls.dropFirst()) {
                    XCTAssertLessThanOrEqual(left.maxX, right.minX + 1, name)
                }
                for control in bottomControls { XCTAssertGreaterThanOrEqual(control.height, 44, name) }
                let viewport = try XCTUnwrap(mirror.frame("live-surface-viewport"), "\(mirror.identifiers())")
                XCTAssertGreaterThanOrEqual(headControls[2].minY - viewport.maxY, 8, name)
                XCTAssertGreaterThanOrEqual(viewport.minY - bottomControls[0].maxY, 8, name)
                mirror.close()
                model.close()
            }
        }
    }

    func testOpenRecentsGuardsControlAndShowsToastFeedback() async throws {
        let readonlyStub = DeskStub(open: [surface("ro-1", .android, name: "Pixel 10", canControl: false)])
        let readonlyModel = await loaded(readonlyStub)
        await readonlyModel.open(try choice(readonlyModel, .android), client: readonlyStub)
        readonlyModel.openRecents()
        XCTAssertNotNil(readonlyModel.statusToast)
        XCTAssertFalse(readonlyModel.statusToast?.isEmpty ?? true)
        XCTAssertFalse(readonlyStub.sockets.first?.socket.types().contains("swipe") ?? false)
        readonlyModel.close()

        let unclaimedSurface = surface("uc-1", .android, name: "Pixel 10", canControl: true)
        let unclaimedStub = DeskStub(open: [unclaimedSurface])
        let unclaimedModel = await loaded(unclaimedStub)
        await unclaimedModel.open(try choice(unclaimedModel, .android), client: unclaimedStub)
        unclaimedModel.handleServerEvent(ready(unclaimedSurface))
        unclaimedModel.openRecents()
        XCTAssertEqual(unclaimedModel.statusToast, "넘겨받기를 누르면 직접 다룰 수 있어요")
        XCTAssertFalse(unclaimedStub.sockets.first?.socket.types().contains("swipe") ?? false)
        unclaimedModel.close()
    }

    func testStoppedAvdChoicesAreExplicitlyBootableAndExcludeInvalidIds() async throws {
        for invalid in ["", "avd:", "avd:-flag", "avd:../escape", "avd:a b", "avd:foo:bar", personalPhone, "192.168.0.7:5555"] {
            XCTAssertFalse(LiveSurfaceDevice.isVirtual(kind: .android, deviceId: invalid), invalid)
        }
        for valid in ["emulator-5554", "avd:Pixel_Mirror", "avd:Pixel_API_35.1"] {
            XCTAssertTrue(LiveSurfaceDevice.isVirtual(kind: .android, deviceId: valid), valid)
        }
        let stoppedOnly = [
            LiveSurfaceDevice(platform: .android, deviceId: "avd:Pixel_Mirror", name: "Pixel_Mirror", state: "stopped"),
            LiveSurfaceDevice(platform: .android, deviceId: personalPhone, name: "SM_S921N", state: "device"),
            LiveSurfaceDevice(platform: .android, deviceId: "avd:-bad", name: "Bad", state: "stopped")
        ]
        let stub = DeskStub(deviceEntries: stoppedOnly)
        let model = await loaded(stub)
        XCTAssertTrue(stub.requests.isEmpty)
        let androidChoice = try choice(model, .android)
        XCTAssertEqual(androidChoice.targetId, "avd:Pixel_Mirror")
        XCTAssertTrue(androidChoice.requiresBoot)
        XCTAssertEqual(model.statusText(of: androidChoice), "꺼짐 · 켜기")
        XCTAssertFalse(model.choices.contains { $0.targetId == personalPhone || $0.targetId == "avd:-bad" })

        await model.open(androidChoice, client: stub)
        XCTAssertEqual(stub.requests, [LiveSurfaceCreateRequest(kind: .android, targetId: "avd:Pixel_Mirror")])
        XCTAssertEqual(model.activeDeviceName, "Pixel_Mirror")
        model.close()
    }

    func testAvdReusesAlreadyRunningEmulatorAndResolvesSerial() async throws {
        let initial = [
            LiveSurfaceDevice(platform: .android, deviceId: "avd:Pixel_Mirror", name: "Pixel_Mirror", state: "stopped"),
            LiveSurfaceDevice(platform: .android, deviceId: "emulator-5554", name: "Pixel_Mirror", state: "device")
        ]
        let stub = DeskStub(deviceEntries: initial)
        let model = await loaded(stub)
        let androidChoices = model.choices.filter { $0.kind == .android }
        XCTAssertEqual(androidChoices.count, 1)
        XCTAssertEqual(androidChoices[0].targetId, "emulator-5554")
        XCTAssertFalse(androidChoices[0].requiresBoot)
        model.close()

        let stoppedStub = DeskStub(deviceEntries: [
            LiveSurfaceDevice(platform: .android, deviceId: "avd:Tablet", name: "Tablet", state: "stopped")
        ])
        let bootModel = await loaded(stoppedStub)
        let tabletChoice = try choice(bootModel, .android)
        stoppedStub.setDevices([
            LiveSurfaceDevice(platform: .android, deviceId: "emulator-5556", name: "Tablet", state: "device")
        ])
        await bootModel.open(tabletChoice, client: stoppedStub)
        XCTAssertEqual(stoppedStub.requests, [LiveSurfaceCreateRequest(kind: .android, targetId: "emulator-5556")])
        XCTAssertEqual(bootModel.deviceList.runningSerial(for: try XCTUnwrap(bootModel.activeSurface)), "emulator-5556")
        bootModel.close()

        let upgradedList = LiveSurfaceDeviceList.loaded([
            LiveSurfaceDevice(platform: .android, deviceId: "emulator-5558", name: "Pixel_Mirror", state: "device")
        ])
        let avdSurface = LiveSurfaceSummary(surfaceId: "s-avd", sessionId: "s-1", kind: .android, state: .live, displayName: "avd:Pixel_Mirror")
        XCTAssertEqual(upgradedList.name(of: avdSurface), "Pixel_Mirror")
        XCTAssertEqual(upgradedList.runningSerial(for: avdSurface), "emulator-5558")
    }

    func testBootFailuresReleaseOnCloseAndPreserveDraft() async throws {
        let cases: [(String, String)] = [
            (LiveSurfaceContract.errorDeviceNotFound, LiveSurfaceOpenCopy.deviceNotFound),
            (LiveSurfaceContract.errorBootTimeout, LiveSurfaceOpenCopy.bootTimeout),
            (LiveSurfaceContract.errorBootFailed, LiveSurfaceOpenCopy.bootFailed),
            (LiveSurfaceContract.errorDeviceBooting, LiveSurfaceOpenCopy.deviceBooting),
            (LiveSurfaceContract.errorInvalidTargetId, "선택한 기기를 확인할 수 없어요. 목록을 새로 고쳐 주세요.")
        ]
        for (code, expected) in cases {
            let stub = DeskStub(refusal: .serverRefused(code: code, message: "err"))
            let model = await loaded(stub)
            await model.open(try choice(model, .android), client: stub)
            XCTAssertEqual(model.errorMessage, expected, code)
            XCTAssertEqual(model.presentation, .devices, code)
            model.close()
        }

        for (code, expected) in [(LiveSurfaceContract.errorBootTimeout, LiveSurfaceOpenCopy.bootTimeout),
                                 (LiveSurfaceContract.errorBootFailed, LiveSurfaceOpenCopy.bootFailed)] {
            let starting = LiveSurfaceSummary(
                surfaceId: "s-boot", sessionId: "s-1", kind: .android, state: .starting, displayName: "avd:Tablet",
                actions: LiveSurfaceActionCapabilities(tap: true, swipe: true, unicodeText: true, home: true, back: true, enter: true),
                controlEpoch: 1, controlOwner: .agent, canControl: true
            )
            let stub = DeskStub(open: [starting], deviceEntries: [
                LiveSurfaceDevice(platform: .android, deviceId: "avd:Tablet", name: "Tablet", state: "stopped")
            ])
            let model = await loaded(stub)
            await model.open(try choice(model, .android), client: stub)
            let view = LiveSurfaceMirrorView(viewModel: model, client: stub)
            XCTAssertTrue(view.headActions(surface: starting, isReadonly: false, isDisconnected: false).isEmpty)
            let startingMenu = view.overflowActions(surface: starting, isReadonly: false, isDisconnected: false).map(\.label)
            XCTAssertEqual(startingMenu, ["스트림 새로고침", "기기 전환", "미러링 종료"])
            XCTAssertEqual(model.statusDot, .reconnecting)
            await waitForScreen("부팅 WS 연결") { stub.sockets.first?.socket.isReceiving == true }
            let stateJson = "{\"type\":\"state\",\"surfaceId\":\"s-boot\",\"state\":\"error\",\"generation\":1,\"reasonCode\":\"\(code)\",\"message\":\"boot error\"}"
            stub.sockets[0].socket.deliver(.success(.string(stateJson)))
            await waitForScreen("부팅 오류 상태") { model.errorMessage == expected }
            let endedJson = "{\"type\":\"ended\",\"surfaceId\":\"s-boot\",\"generation\":2,\"reasonCode\":\"\(code)\",\"message\":\"Android emulator did not finish booting in time.\"}"
            stub.sockets[0].socket.deliver(.success(.string(endedJson)))
            await waitForScreen("부팅 종료 뒤 오류 보존") { model.presentation == .devices }
            XCTAssertEqual(model.errorMessage, expected)

            let screenStub = DeskStub(open: [starting], deviceEntries: [
                LiveSurfaceDevice(platform: .android, deviceId: "avd:Tablet", name: "Tablet", state: "stopped")
            ])
            let screenModel = await loaded(screenStub)
            await screenModel.open(try choice(screenModel, .android), client: screenStub)
            screenModel.handleServerEvent(.state(
                surfaceId: "s-boot", state: .error, generation: 1, lastFrameAt: nil,
                pauseReason: nil, reasonCode: code, message: "boot error"
            ))
            let errorScreen = HostedScreen(LiveSurfaceStageView(viewModel: screenModel, client: screenStub), height: 844)
            defer { errorScreen.close() }
            XCTAssertNil(errorScreen.element("live-surface-reconnect-button"))
            XCTAssertNotNil(errorScreen.element("live-surface-back-to-devices"))
            screenModel.close()
            model.close()
        }

        let startingNoCode = LiveSurfaceSummary(
            surfaceId: "s-boot-2", sessionId: "s-1", kind: .android, state: .starting, displayName: "avd:Tablet",
            actions: LiveSurfaceActionCapabilities(tap: true, swipe: true, unicodeText: true, home: true, back: true, enter: true),
            controlEpoch: 1, controlOwner: .agent, canControl: true
        )
        let noCodeStub = DeskStub(open: [startingNoCode], deviceEntries: [
            LiveSurfaceDevice(platform: .android, deviceId: "avd:Tablet", name: "Tablet", state: "stopped")
        ])
        let noCodeModel = await loaded(noCodeStub)
        await noCodeModel.open(try choice(noCodeModel, .android), client: noCodeStub)
        await waitForScreen("부팅 WS 연결 2") { noCodeStub.sockets.first?.socket.isReceiving == true }
        let stateJson = "{\"type\":\"state\",\"surfaceId\":\"s-boot-2\",\"state\":\"error\",\"generation\":1,\"reasonCode\":\"boot_timeout\",\"message\":\"timeout\"}"
        noCodeStub.sockets[0].socket.deliver(.success(.string(stateJson)))
        await waitForScreen("부팅 오류 상태 2") { noCodeModel.errorMessage == LiveSurfaceOpenCopy.bootTimeout }
        let endedNoCodeJson = "{\"type\":\"ended\",\"surfaceId\":\"s-boot-2\",\"generation\":2,\"message\":\"Android emulator did not finish booting in time.\"}"
        noCodeStub.sockets[0].socket.deliver(.success(.string(endedNoCodeJson)))
        await waitForScreen("코드 없는 종료 뒤 오류 보존") { noCodeModel.presentation == .devices }
        XCTAssertEqual(noCodeModel.errorMessage, LiveSurfaceOpenCopy.bootTimeout)
        noCodeModel.close()

        let liveAndroid = surface("s-live", .android, name: "emulator-5554")
        let closeStub = DeskStub(open: [liveAndroid])
        let closeModel = await loaded(closeStub)
        await closeModel.open(try choice(closeModel, .android), client: closeStub)
        await waitForScreen("연결됨") { closeStub.sockets.first?.socket.isReceiving == true }
        closeModel.handleServerEvent(ready(liveAndroid))
        closeModel.toggleControl()
        closeModel.handleServerEvent(.controlChanged(
            surfaceId: "s-live", controlEpoch: 2, controlOwner: .user, controlOwnerLabel: nil, canControl: true, previousEpoch: 1
        ))
        closeModel.textInputDraft = "보존할 초안"
        XCTAssertTrue(closeModel.holdsLocalControlLease)
        closeModel.closeOverlay(client: closeStub)
        XCTAssertFalse(closeModel.holdsLocalControlLease)
        XCTAssertEqual(closeModel.textInputDraft, "보존할 초안")
        XCTAssertTrue(closeStub.deletions.isEmpty)
        XCTAssertTrue(closeStub.shutdowns.isEmpty)
        await waitForScreen("제어권 해제") { closeStub.sockets[0].socket.types().contains("control.release") }
        await waitForScreen("구독 해제") { closeStub.sockets[0].socket.isCancelled }
        closeModel.close()
    }

    func testAmbiguousAndCaseSensitiveAvdNamesAndStaleSessionReuse() async throws {
        let duplicates = [
            LiveSurfaceDevice(platform: .android, deviceId: "emulator-5554", name: "Pixel_Mirror", state: "device"),
            LiveSurfaceDevice(platform: .android, deviceId: "emulator-5556", name: "Pixel_Mirror", state: "device")
        ]
        let dupStub = DeskStub(open: [surface("s-1", .android, name: "emulator-5554")], deviceEntries: duplicates)
        let dupModel = await loaded(dupStub)
        let androidChoices = dupModel.choices.filter { $0.kind == .android }
        XCTAssertEqual(androidChoices.map(\.targetId), ["emulator-5554", "emulator-5556"])
        XCTAssertNil(LiveSurfaceDeviceList.loaded(duplicates).runningDevice(forAvdName: "Pixel_Mirror"))
        let avdSurf = LiveSurfaceSummary(surfaceId: "s-amb", sessionId: "s-1", kind: .android, state: .live, displayName: "avd:Pixel_Mirror")
        XCTAssertNil(LiveSurfaceDeviceList.loaded(duplicates).runningSerial(for: avdSurf))
        dupModel.close()

        let caseSensitiveDevices = [
            LiveSurfaceDevice(platform: .android, deviceId: "avd:Pixel", name: "Pixel", state: "stopped"),
            LiveSurfaceDevice(platform: .android, deviceId: "emulator-5560", name: "pixel", state: "device")
        ]
        let caseStub = DeskStub(deviceEntries: caseSensitiveDevices)
        let caseModel = await loaded(caseStub)
        XCTAssertEqual(
            caseModel.choices.filter { $0.kind == .android }.map(\.targetId),
            ["emulator-5560", "avd:Pixel"]
        )
        caseModel.close()

        let staleStub = DeskStub(deviceEntries: [
            LiveSurfaceDevice(platform: .android, deviceId: "avd:Pixel_Mirror", name: "Pixel_Mirror", state: "stopped")
        ])
        let staleModel = await loaded(staleStub)
        let avdChoice = try choice(staleModel, .android)
        staleStub.setOpen([surface("web-surf", .android, name: "emulator-5554")])
        staleStub.setDevices([
            LiveSurfaceDevice(platform: .android, deviceId: "emulator-5554", name: "Pixel_Mirror", state: "device")
        ])
        await staleModel.open(avdChoice, client: staleStub)
        XCTAssertTrue(staleStub.requests.isEmpty)
        XCTAssertEqual(staleModel.activeSurface?.surfaceId, "web-surf")
        staleModel.close()
    }

    func testPowerOffAfterClosingOverlayClearsFlagAndReportsFailure() async throws {
        let androidA = surface("s-a", .android, name: "emulator-5554")
        let androidB = surface("s-b", .android, name: "emulator-5556")
        let stub = DeskStub(open: [androidA, androidB], deviceEntries: [
            LiveSurfaceDevice(platform: .android, deviceId: "emulator-5554", name: "Pixel A", state: "device"),
            LiveSurfaceDevice(platform: .android, deviceId: "emulator-5556", name: "Pixel B", state: "device")
        ])
        let model = await loaded(stub)
        await model.open(try XCTUnwrap(model.choices.first { $0.targetId == "emulator-5554" }), client: stub)
        XCTAssertTrue(model.canPowerOffActiveDevice(client: stub))

        stub.setShutdownFailure(.serverRefused(code: "http_500", message: "boom"))
        stub.shuttingDown.hold()
        model.requestPowerOffConfirmation(client: stub)
        let powerTask = Task { await model.confirmPowerOff(client: stub) }
        await waitForScreen("전원 종료 대기") { stub.shuttingDown.waiting == 1 }
        model.closeOverlay(client: stub)
        await model.open(try XCTUnwrap(model.choices.first { $0.targetId == "emulator-5556" }), client: stub)
        XCTAssertFalse(model.canPowerOffActiveDevice(client: stub))
        await model.stopActiveSurface(client: stub)
        XCTAssertTrue(stub.deletions.isEmpty)

        stub.shuttingDown.release()
        await powerTask.value
        XCTAssertEqual(model.errorMessage, LiveSurfaceOpenCopy.powerOffFailed)
        XCTAssertNil(model.poweringOffSurfaceId)
        XCTAssertTrue(model.canPowerOffActiveDevice(client: stub))
        model.close()
    }

    func testPowerOffForbiddenPreservesMirrorDraftAndSessionWhileUnauthorizedRevokes() async throws {
        let android = surface("s-a", .android, name: "emulator-5554")
        let stub = DeskStub(open: [android], deviceEntries: [
            LiveSurfaceDevice(platform: .android, deviceId: "emulator-5554", name: "Pixel 10", state: "device"),
            LiveSurfaceDevice(platform: .android, deviceId: "avd:Tablet", name: "Tablet", state: "stopped")
        ])
        let model = await loaded(stub)
        await model.open(try XCTUnwrap(model.choices.first { $0.targetId == "emulator-5554" }), client: stub)
        model.textInputDraft = "보존할 미러 초안"
        stub.setShutdownFailure(.serverRefused(code: LiveSurfaceContract.errorForbidden, message: "Project-scoped mobile sessions cannot boot or shut down shared host devices."))
        model.requestPowerOffConfirmation(client: stub)
        await model.confirmPowerOff(client: stub)
        XCTAssertFalse(model.isAuthRevoked)
        XCTAssertTrue(model.isShowingOverlay)
        XCTAssertTrue(model.canOpenDevices)
        XCTAssertEqual(model.surfaces.map(\.surfaceId), ["s-a"])
        XCTAssertEqual(model.textInputDraft, "보존할 미러 초안")
        XCTAssertEqual(model.errorMessage, LiveSurfaceOpenCopy.powerOffForbidden)

        let forbiddenBootStub = DeskStub(
            open: [android],
            deviceEntries: [
                LiveSurfaceDevice(platform: .android, deviceId: "emulator-5554", name: "Pixel 10", state: "device"),
                LiveSurfaceDevice(platform: .android, deviceId: "avd:Tablet", name: "Tablet", state: "stopped")
            ],
            refusal: .serverRefused(code: LiveSurfaceContract.errorForbidden, message: "scoped")
        )
        let bootModel = await loaded(forbiddenBootStub)
        let tablet = try XCTUnwrap(bootModel.choices.first { $0.targetId == "avd:Tablet" })
        await bootModel.open(tablet, client: forbiddenBootStub)
        XCTAssertFalse(bootModel.isAuthRevoked)
        XCTAssertEqual(bootModel.surfaces.map(\.surfaceId), ["s-a"])
        XCTAssertEqual(bootModel.errorMessage, LiveSurfaceOpenCopy.scopedBootForbidden)
        bootModel.close()

        stub.setShutdownFailure(.unauthorized)
        model.requestPowerOffConfirmation(client: stub)
        await model.confirmPowerOff(client: stub)
        XCTAssertTrue(model.isAuthRevoked)
        XCTAssertTrue(model.surfaces.isEmpty)
        XCTAssertFalse(model.isShowingOverlay)
        model.close()
    }

    func testPendingPowerOffClearsOnEndAndMatchesDoesNotHijackDuplicateName() async throws {
        let a = surface("s-a", .android, name: "emulator-5554")
        let b = surface("s-b", .android, name: "emulator-5556")
        let stub = DeskStub(open: [a, b], deviceEntries: [
            LiveSurfaceDevice(platform: .android, deviceId: "emulator-5554", name: "Pixel_Mirror", state: "device"),
            LiveSurfaceDevice(platform: .android, deviceId: "emulator-5556", name: "Pixel_Mirror", state: "device")
        ])
        let model = await loaded(stub)
        await model.open(try XCTUnwrap(model.choices.first { $0.targetId == "emulator-5554" }), client: stub)
        model.requestPowerOffConfirmation(client: stub)
        XCTAssertEqual(model.pendingPowerOffSurface?.surfaceId, "s-a")
        model.handleServerEvent(.ended(surfaceId: "s-a", generation: 2, reasonCode: nil, message: "closed"))
        XCTAssertNil(model.pendingPowerOffSurface)
        model.selectSurface(b, client: stub)
        XCTAssertNil(model.powerOffAlert)

        let avdOpen = surface("s-avd", .android, name: "avd:Pixel_Mirror")
        let duplicateDevices = LiveSurfaceDeviceList.loaded([
            LiveSurfaceDevice(platform: .android, deviceId: "emulator-5554", name: "Pixel_Mirror", state: "device"),
            LiveSurfaceDevice(platform: .android, deviceId: "emulator-5556", name: "Pixel_Mirror", state: "device")
        ])
        let secondChoice = LiveSurfaceChoice(kind: .android, targetId: "emulator-5556", name: "Pixel_Mirror", availability: .closed)
        XCTAssertFalse(secondChoice.matches(avdOpen, in: duplicateDevices))
        XCTAssertFalse(secondChoice.matches(avdOpen))
        model.close()
    }

    func testPowerOffRequiresSeparateConfirmationAndGuardsUnsupportedTargets() async throws {
        XCTAssertFalse(LiveSurfaceDevice.canShutdown(kind: .android, deviceId: "avd:Tablet"))
        XCTAssertFalse(LiveSurfaceDevice.canShutdown(kind: .android, deviceId: personalPhone))
        XCTAssertFalse(LiveSurfaceDevice.canShutdown(kind: .chrome, deviceId: nil))
        XCTAssertTrue(LiveSurfaceDevice.canShutdown(kind: .android, deviceId: "emulator-5554"))
        XCTAssertTrue(LiveSurfaceDevice.canShutdown(kind: .ios, deviceId: simulatorId))

        let android = surface("s-a", .android, name: "emulator-5554")
        let stub = DeskStub(open: [android, surface("s-c", .chrome, name: "Chrome")])
        let model = await loaded(stub)
        await model.open(try choice(model, .chrome), client: stub)
        XCTAssertFalse(model.canPowerOffActiveDevice(client: stub))

        await model.open(try choice(model, .android), client: stub)
        XCTAssertTrue(model.canPowerOffActiveDevice(client: stub))
        model.requestPowerOffConfirmation(client: stub)
        XCTAssertNotNil(model.powerOffAlert)
        model.cancelPowerOff()
        XCTAssertNil(model.powerOffAlert)
        XCTAssertTrue(stub.shutdowns.isEmpty)

        stub.setShutdownFailure(.serverRefused(code: "http_500", message: "boom"))
        model.requestPowerOffConfirmation(client: stub)
        await model.confirmPowerOff(client: stub)
        XCTAssertEqual(model.errorMessage, LiveSurfaceOpenCopy.powerOffFailed)
        XCTAssertTrue(model.surfaces.contains { $0.surfaceId == "s-a" })

        stub.setShutdownFailure(nil)
        model.requestPowerOffConfirmation(client: stub)
        await model.confirmPowerOff(client: stub)
        XCTAssertEqual(stub.shutdowns.count, 1)
        XCTAssertEqual(stub.shutdowns[0].0, .android)
        XCTAssertEqual(stub.shutdowns[0].1, "emulator-5554")
        XCTAssertEqual(stub.deletions, ["s-a"])
        XCTAssertFalse(model.surfaces.contains { $0.surfaceId == "s-a" })
        model.close()
    }

    func testCanBootMetadataBlocksScopedStoppedAvdAndDecodesMissingCompatibly() async throws {
        let json = """
        [
          {"platform":"android","deviceId":"emulator-5554","name":"Pixel 10","state":"device"},
          {"platform":"android","deviceId":"avd:Tablet_Off","name":"Tablet_Off","state":"stopped","canBoot":false,"bootBlockedReason":"Project-scoped mobile sessions cannot boot or shut down shared host devices."},
          {"platform":"android","deviceId":"avd:Tablet_On","name":"Tablet_On","state":"stopped","canBoot":true}
        ]
        """
        let decoded = try JSONDecoder().decode([LiveSurfaceDevice].self, from: Data(json.utf8))
        XCTAssertNil(decoded[0].canBoot)
        XCTAssertEqual(decoded[1].canBoot, false)
        XCTAssertNotNil(decoded[1].bootBlockedReason)
        XCTAssertEqual(decoded[2].canBoot, true)

        let stub = DeskStub(deviceEntries: decoded)
        let model = await loaded(stub)
        let offChoice = try XCTUnwrap(model.choices.first { $0.targetId == "avd:Tablet_Off" })
        let onChoice = try XCTUnwrap(model.choices.first { $0.targetId == "avd:Tablet_On" })
        XCTAssertEqual(offChoice.availability, .unavailable(reason: LiveSurfaceOpenCopy.scopedBootForbidden))
        XCTAssertFalse(offChoice.requiresBoot)
        XCTAssertEqual(model.statusText(of: offChoice), "제한됨")
        XCTAssertTrue(onChoice.requiresBoot)
        XCTAssertEqual(model.statusText(of: onChoice), "꺼짐 · 켜기")

        let listScreen = HostedScreen(LiveSurfaceStageView(viewModel: model, client: stub), width: 390, height: 700)
        defer { listScreen.close() }
        XCTAssertFalse(listScreen.isEnabled("live-surface-device-android-avd:Tablet_Off"))
        XCTAssertNotNil(listScreen.element("live-surface-reason-android-avd:Tablet_Off"))
        XCTAssertTrue(listScreen.texts().contains { $0.contains("켜진 기기만 연결할 수 있어요") }, "\(listScreen.texts())")

        await model.open(offChoice, client: stub)
        XCTAssertTrue(stub.requests.isEmpty)
        let forced = LiveSurfaceChoice(kind: .android, targetId: "avd:Tablet_Off", name: "Tablet_Off", availability: .closed)
        await model.open(forced, client: stub)
        XCTAssertTrue(stub.requests.isEmpty)
        XCTAssertEqual(model.errorMessage, LiveSurfaceOpenCopy.scopedBootForbidden)

        let runningChoice = try XCTUnwrap(model.choices.first { $0.targetId == "emulator-5554" })
        await model.open(runningChoice, client: stub)
        XCTAssertEqual(stub.requests, [LiveSurfaceCreateRequest(kind: .android, targetId: "emulator-5554")])
        model.close()
    }

    func testFastBoot404UnknownBootReasonAndUnloadedForbiddenCopy() async throws {
        XCTAssertEqual(
            LiveSurfaceOpenCopy.bootBlockedReason("Some future English restriction"),
            LiveSurfaceOpenCopy.genericBootBlocked
        )
        XCTAssertEqual(
            LiveSurfaceOpenCopy.bootBlockedReason(nil),
            LiveSurfaceOpenCopy.genericBootBlocked
        )
        XCTAssertEqual(
            LiveSurfaceOpenCopy.bootBlockedReason("Project-scoped mobile sessions cannot boot or shut down shared host devices."),
            LiveSurfaceOpenCopy.scopedBootForbidden
        )

        let starting = LiveSurfaceSummary(
            surfaceId: "s-fast-fail", sessionId: "s-1", kind: .android, state: .starting, displayName: "avd:Tablet",
            actions: LiveSurfaceActionCapabilities(tap: true, swipe: true, unicodeText: true, home: true, back: true, enter: true),
            controlEpoch: 1, controlOwner: .agent, canControl: true
        )
        let fastFailStub = DeskStub(
            open: [starting],
            deviceEntries: [LiveSurfaceDevice(platform: .android, deviceId: "avd:Tablet", name: "Tablet", state: "stopped")],
            goneIds: ["s-fast-fail"]
        )
        let fastFailModel = await loaded(fastFailStub)
        await fastFailModel.open(try choice(fastFailModel, .android), client: fastFailStub)
        await waitForScreen("빠른 부팅 실패 404") { fastFailModel.presentation == .devices && fastFailModel.errorMessage != nil }
        XCTAssertEqual(fastFailModel.errorMessage, LiveSurfaceOpenCopy.bootFailed)
        XCTAssertFalse(fastFailModel.isAuthRevoked)
        fastFailModel.close()

        let iosForbiddenStub = DeskStub(
            deviceEntries: [],
            refusal: .serverRefused(code: LiveSurfaceContract.errorForbidden, message: "Project-scoped mobile sessions must specify an explicit booted iOS simulator UDID.")
        )
        let iosModel = await loaded(iosForbiddenStub)
        let implicitIos = LiveSurfaceChoice(kind: .ios, targetId: nil, name: "iOS 시뮬레이터", availability: .closed)
        await iosModel.open(implicitIos, client: iosForbiddenStub)
        XCTAssertEqual(iosModel.errorMessage, LiveSurfaceOpenCopy.explicitIosRequired)
        XCTAssertFalse(iosModel.isAuthRevoked)
        iosModel.close()

        let avdForbiddenStub = DeskStub(
            deviceEntries: [],
            refusal: .serverRefused(code: LiveSurfaceContract.errorForbidden, message: "forbidden")
        )
        let avdModel = await loaded(avdForbiddenStub)
        let directAvd = LiveSurfaceChoice(kind: .android, targetId: "avd:Tablet", name: "Tablet", availability: .closed)
        await avdModel.open(directAvd, client: avdForbiddenStub)
        XCTAssertEqual(avdModel.errorMessage, LiveSurfaceOpenCopy.scopedBootForbidden)
        XCTAssertFalse(avdModel.isAuthRevoked)
        avdModel.close()
    }
}
#endif
