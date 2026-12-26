#if os(macOS)
@testable import AgentFlowData
@testable import AgentFlowDomain
@testable import AgentFlowFeatures
import Factory
import os
import SwiftUI
import XCTest

private struct IdleRealtimeClient: RoomRealtimeClient {
    func streamRoomEvents(roomId: String) -> AsyncStream<DeskRoomEvent> { AsyncStream { $0.finish() } }
    func streamAccountFailoverEvents() -> AsyncStream<DeskFailoverRealtimeEvent> { AsyncStream { $0.finish() } }
}

private actor GatedUsageRepository: UsageRepository {
    private let stale: UsageOverview
    private let fresh: UsageOverview
    private var callCount = 0
    private var firstEntered = false
    private var firstReleased = false
    private var firstReturned = false
    private(set) var firstCallWasCancelled = false
    private var firstEnteredWaiter: CheckedContinuation<Void, Never>?
    private var firstReleaseWaiter: CheckedContinuation<Void, Never>?
    private var firstReturnedWaiter: CheckedContinuation<Void, Never>?

    init(stale: UsageOverview, fresh: UsageOverview) {
        self.stale = stale
        self.fresh = fresh
    }

    func fetchUsage(now: Date) async throws -> UsageOverview {
        callCount += 1
        if callCount == 1 {
            firstEntered = true
            firstEnteredWaiter?.resume()
            firstEnteredWaiter = nil
            if !firstReleased {
                await withCheckedContinuation { continuation in
                    firstReleaseWaiter = continuation
                }
            }
            firstCallWasCancelled = Task.isCancelled
            firstReturned = true
            firstReturnedWaiter?.resume()
            firstReturnedWaiter = nil
            return stale
        }
        return fresh
    }

    func waitForFirstCall() async {
        if firstEntered { return }
        await withCheckedContinuation { continuation in
            firstEnteredWaiter = continuation
        }
    }

    func releaseFirstCall() {
        firstReleased = true
        firstReleaseWaiter?.resume()
        firstReleaseWaiter = nil
    }

    func waitForFirstReturn() async {
        if firstReturned { return }
        await withCheckedContinuation { continuation in
            firstReturnedWaiter = continuation
        }
    }
}

@MainActor
final class HostSwitchWiringTests: XCTestCase {
    private let deskHost = "desk.tail.ts.net"
    private let studioHost = "studio.tail.ts.net"
    private let loads = [
        "GET /api/bots/status", "GET /api/host/status", "GET /api/bots/rooms", "GET /api/sessions/resumable", "GET /api/inbox"
    ]
    private let stopBot = "POST /api/bots/rooms/r-desk/halt"

    override func setUp() async throws {
        QaResumeAnchorStore().clear()
        PushTokenCenter.shared.update(deviceToken: Data([0xab, 0xcd]))
    }

    override func tearDown() async throws {
        QaResumeAnchorStore().clear()
        resetDependencies()
    }

    private func resetDependencies() {
        Container.shared.manager.reset()
        Scope.singleton.reset()
    }

    private func answer(_ desk: ScreenActionDesk, from host: String, name: String, estopActive: Bool) {
        let room = #"{"roomId":"r-\#(name)","name":"\#(name) 방","mode":"normal","state":"ACTIVE","members":["b1"]}"#
        desk.server.reply("\(host) GET /api/bots/status", #"{"active":\#(estopActive),"estopEpoch":4}"#)
        desk.server.reply(
            "\(host) GET /api/host/status", #"{"mode":"boot-hold","headlessHost":true,"canResume":true,"instanceId":"\#(name)"}"#
        )
        desk.server.reply("\(host) GET /api/bots/rooms", #"{"rooms":[\#(room)]}"#)
        desk.server.reply("\(host) GET /api/bots/rooms/r-\(name)", #"{"room":\#(room)}"#)
        desk.server.reply("\(host) POST /api/bots/rooms/r-\(name)/halt", #"{"room":\#(room)}"#)
        desk.server.reply("\(host) GET /api/sessions/resumable", #"{"sessions":[{"id":"s-\#(name)","title":"\#(name) 대화"}]}"#)
        desk.server.reply("\(host) GET /api/inbox", #"[{"id":"n-\#(name)","title":"\#(name) 알림","kind":"info","status":"open"}]"#)
    }

    private func prepare() async throws -> (desk: ScreenActionDesk, studio: RemoteHostProfile) {
        let desk = try await ScreenActionDesk()
        let studio = try ScreenActionDesk.host("studio")
        try await desk.profiles.saveProfile(studio, bearerToken: "studio-token")
        _ = try await desk.profiles.selectProfile(id: desk.profile.id)
        for route in ["GET /api/health", "GET /api/mobile/devices"] { desk.server.reply(route, #"{"ok":true,"devices":[]}"#) }
        desk.server.reply("POST /api/mobile/push-token", #"{"ok":true,"registered":true}"#)
        answer(desk, from: deskHost, name: "desk", estopActive: true)
        answer(desk, from: studioHost, name: "studio", estopActive: false)
        resetDependencies()
        Container.shared.apiClient.register { desk.api }
        Container.shared.remoteProfileStore.register { desk.profiles }
        Container.shared.biometricSigner.register { ScreenActionSigner() }
        Container.shared.roomRealtimeClient.register { IdleRealtimeClient() }
        return (desk, studio)
    }

    private func open(_ stores: AppStores) -> HostedScreen {
        HostedScreen(RootView(router: AppRouter(), stores: stores))
    }

    private func summary(_ stores: AppStores) -> [String] {
        [
            stores.halt.state.statusKnown ? "정지 \(stores.halt.state.estop.active)" : "정지 모름",
            "호스트 \(stores.hostMode.state.status?.instanceId ?? "모름")",
            "방 \(stores.bots.state.rooms.map(\.id))",
            "이어갈 대화 \(stores.bots.state.resumableSessions.map(\.id))",
            "알림 \(stores.notifications.state.items.map(\.id))",
            "다시 연결 \(stores.connection.state.requiresRepair)"
        ]
    }

    private func expected(_ name: String, estopActive: Bool) -> [String] {
        ["정지 \(estopActive)", "호스트 \(name)", #"방 ["r-\#(name)"]"#, #"이어갈 대화 ["s-\#(name)"]"#, #"알림 ["n-\#(name)"]"#, "다시 연결 false"]
    }

    private func waitFor(_ name: String, estopActive: Bool, in stores: AppStores, line: UInt = #line) async {
        await waitForScreen("\(name) 화면", line: line) { self.summary(stores) == self.expected(name, estopActive: estopActive) }
        XCTAssertEqual(summary(stores), expected(name, estopActive: estopActive), line: line)
    }

    private func waitForFirstComputer(_ desk: ScreenActionDesk, in stores: AppStores) async {
        await waitForScreen("컴퓨터를 안 뒤의 요청") {
            stores.connection.state.activeProfile != nil && desk.server.requests("GET /api/bots/status").count >= 2
        }
        await waitFor("desk", estopActive: true, in: stores)
    }

    func testAnswersRequestedBeforeTheComputerIsKnownNeverReachTheNextComputer() async throws {
        for unauthorized in [false, true] {
            let (desk, studio) = try await prepare()
            let held = loads.map { "\(deskHost) \($0)" }
            if unauthorized {
                for route in held { desk.server.reply(route, status: 401, #"{"error":{"code":"unauthorized","message":"만료"}}"#) }
            }
            held.forEach(desk.server.hold)
            let stores = AppStores(receivesSystemNotifications: false)
            XCTAssertNil(stores.connection.state.activeProfile)
            let screen = open(stores)
            defer { screen.close() }
            await waitForScreen("컴퓨터를 알기 전과 뒤의 요청") {
                stores.connection.state.activeProfile?.id == desk.profile.id && held.allSatisfy { desk.server.waiting($0) >= 2 }
            }

            stores.connection.send(.selectProfile(studio.id))
            await waitFor("studio", estopActive: false, in: stores)
            held.forEach(desk.server.release)
            try await Task.sleep(for: .milliseconds(400))
            XCTAssertEqual(summary(stores), expected("studio", estopActive: false))
            XCTAssertNil(stores.bots.state.detailError)
        }
    }

    func testRoomStopAnsweredAfterTheSwitchStaysOutOfTheNewComputer() async throws {
        for unauthorized in [false, true] {
            let (desk, studio) = try await prepare()
            let stores = AppStores(receivesSystemNotifications: false)
            let screen = open(stores)
            defer { screen.close() }
            await waitForFirstComputer(desk, in: stores)
            stores.roomDetail.send(.open(roomId: "r-desk"))
            await waitForScreen("방") { stores.roomDetail.state.room?.id == "r-desk" }
            let held = "\(deskHost) \(stopBot)"
            if unauthorized { desk.server.reply(held, status: 401, #"{"error":{"code":"unauthorized","message":"만료"}}"#) }
            desk.server.hold(held)
            stores.roomDetail.send(.stopBot(botId: "b1"))
            await waitForScreen("정지 요청") { desk.server.waiting(held) == 1 }

            stores.connection.send(.selectProfile(studio.id))
            await waitFor("studio", estopActive: false, in: stores)
            desk.server.release(held)
            try await Task.sleep(for: .milliseconds(400))
            XCTAssertEqual(summary(stores), expected("studio", estopActive: false))
            XCTAssertEqual(stores.roomDetail.state, RoomDetailState())
            XCTAssertEqual(desk.server.requests(stopBot).count, 1)
        }
    }

    func testSwitchingAndRemovingComputersClearsTheScreenByItself() async throws {
        let (desk, studio) = try await prepare()
        let stores = AppStores(receivesSystemNotifications: false)
        let screen = open(stores)
        defer { screen.close() }
        await waitForFirstComputer(desk, in: stores)
        await waitForScreen("첫 컴퓨터에 푸시 등록") { stores.connection.state.pushRegistration == .registered }
        XCTAssertEqual(stores.board.state.cards, [])
        stores.qa.send(.resumeAnchorRestored(QaResumeAnchor(afRun: "run", requestId: "q-desk", platform: nil, attempt: nil)))

        let held = loads.map { "\(studioHost) \($0)" }
        held.forEach(desk.server.hold)
        stores.connection.send(.selectProfile(studio.id))
        await waitForScreen("새 컴퓨터에 보낸 요청") { held.allSatisfy { desk.server.waiting($0) >= 1 } }
        assertCleared(stores)

        stores.connection.send(.deleteProfile(desk.profile.id))
        await waitForScreen("쓰지 않는 컴퓨터 삭제") { stores.connection.state.profiles.count == 1 }
        stores.connection.send(.deleteProfile(studio.id))
        await waitForScreen("마지막 컴퓨터 삭제") { stores.connection.state.activeProfile == nil }
        held.forEach(desk.server.release)
        try await Task.sleep(for: .milliseconds(400))
        assertCleared(stores)
        XCTAssertFalse(stores.connection.state.requiresRepair)
    }

    private func assertCleared(_ stores: AppStores, line: UInt = #line) {
        XCTAssertEqual(stores.halt.state, GlobalHaltState(), line: line)
        XCTAssertNil(stores.hostMode.state.status, line: line)
        XCTAssertEqual(stores.bots.state.rooms, [], line: line)
        XCTAssertEqual(stores.bots.state.resumableSessions, [], line: line)
        XCTAssertEqual(stores.notifications.state.items, [], line: line)
        XCTAssertNil(stores.qa.state.resumeAnchor, line: line)
    }

    func testRequestsQueuedForTheOldComputerAreNotSentToTheNextOne() async throws {
        for switches in [false, true] {
            let (desk, studio) = try await prepare()
            let stores = AppStores(receivesSystemNotifications: false)
            let vpn = stores.connection.state.vpnStatus
            stores.connection.send(.loaded(profiles: [desk.profile, studio], activeId: desk.profile.id, vpn: vpn))
            stores.bots.send(.load)
            stores.roomDetail.send(.open(roomId: "r-desk"))
            if switches { stores.connection.send(.loaded(profiles: [desk.profile, studio], activeId: studio.id, vpn: vpn)) }
            try await Task.sleep(for: .milliseconds(300))
            for route in ["GET /api/bots/rooms", "GET /api/bots/rooms/r-desk"] {
                XCTAssertEqual(desk.server.requests(route).count, switches ? 0 : 1, route)
            }
        }
    }

    func testNoComputerAnswerIsDroppedAfterAComputerCameAndWent() throws {
        let desk = try ScreenActionDesk.host("desk")
        let reducer = ConnectionReducer()
        var state = ConnectionState()
        let before = state.computerKey
        XCTAssertEqual(state.computerKey, before)
        let vpn = state.vpnStatus
        state = reducer.reduce(state: state, intent: .loaded(profiles: [desk], activeId: desk.id, vpn: vpn)).state
        let known = state.computerKey
        XCTAssertNotEqual(known, before)
        state = reducer.reduce(state: state, intent: .loaded(profiles: [desk], activeId: desk.id, vpn: vpn)).state
        XCTAssertEqual(state.computerKey, known)
        state = reducer.reduce(state: state, intent: .deleteProfile(desk.id)).state
        state = reducer.reduce(state: state, intent: .profileDeleted(desk.id, activeId: nil)).state
        XCTAssertNil(state.activeProfile)
        XCTAssertNotEqual(state.computerKey, before)
    }

    func testHostScopeRejectsNilHost() {
        let nilScope = HostScope { nil }
        XCTAssertFalse(nilScope.isCurrent)
        var delivered = 0
        let receive = nilScope.limit { (_: Int) in delivered += 1 }
        receive(1)
        XCTAssertEqual(delivered, 0)

        var active: String? = "desk-1"
        let validScope = HostScope { active }
        XCTAssertTrue(validScope.isCurrent)
        validScope.limit { (_: Int) in delivered += 1 }(2)
        XCTAssertEqual(delivered, 1)
        active = nil
        XCTAssertFalse(validScope.isCurrent)
        validScope.limit { (_: Int) in delivered += 1 }(3)
        XCTAssertEqual(delivered, 1)
    }

    private func waitForUsageState(
        _ store: UsageStore,
        until predicate: @MainActor (UsageState) -> Bool
    ) async {
        while !predicate(store.state) {
            await withCheckedContinuation { (continuation: CheckedContinuation<Void, Never>) in
                let resumed = OSAllocatedUnfairLock(initialState: false)
                withObservationTracking {
                    _ = store.state
                } onChange: {
                    let shouldResume = resumed.withLock { flag in
                        if flag { return false }
                        flag = true
                        return true
                    }
                    if shouldResume {
                        continuation.resume()
                    }
                }
            }
        }
    }

    func testLateFirstUsageResponseDoesNotOverwriteNewerLoad() async throws {
        let (desk, _) = try await prepare()
        let stale = UsageOverview(
            rangeFrom: "2026-11-26",
            rangeTo: "2026-12-25",
            timezone: "UTC",
            totalCostUsd: 11.0,
            averagePerDayUsd: 0.5,
            dailyUsd: [11.0],
            dailyLabels: ["2026-12-25"],
            billedBySubscription: false,
            limits: [],
            budgets: []
        )
        let fresh = UsageOverview(
            rangeFrom: "2026-11-26",
            rangeTo: "2026-12-25",
            timezone: "UTC",
            totalCostUsd: 22.0,
            averagePerDayUsd: 1.0,
            dailyUsd: [22.0],
            dailyLabels: ["2026-12-25"],
            billedBySubscription: false,
            limits: [],
            budgets: []
        )
        let stub = GatedUsageRepository(stale: stale, fresh: fresh)
        Container.shared.usageRepository.register { stub }
        let stores = AppStores(receivesSystemNotifications: false)
        stores.connection.send(.loaded(profiles: [desk.profile], activeId: desk.profile.id, vpn: stores.connection.state.vpnStatus))

        stores.usage.send(.load)
        await stub.waitForFirstCall()

        stores.usage.send(.load)
        await waitForUsageState(stores.usage) { $0.overview == fresh && !$0.isLoading }

        await stub.releaseFirstCall()
        await stub.waitForFirstReturn()
        for _ in 0..<10 {
            await Task.yield()
        }

        let firstCancelled = await stub.firstCallWasCancelled
        XCTAssertTrue(firstCancelled)
        XCTAssertEqual(stores.usage.state.overview, fresh)
        XCTAssertFalse(stores.usage.state.isLoading)
        XCTAssertNil(stores.usage.state.errorMessage)
    }
}
#endif
