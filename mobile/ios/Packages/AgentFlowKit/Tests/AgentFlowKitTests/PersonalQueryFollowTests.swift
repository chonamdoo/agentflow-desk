#if os(macOS)
@testable import AgentFlowData
import AgentFlowDomain
@testable import AgentFlowFeatures
import AppKit
import os
import SwiftUI
import XCTest

private final class FollowClock: Sendable {
    private let elapsed = OSAllocatedUnfairLock<TimeInterval>(initialState: 0)
    private let started = Date()

    func advance(_ seconds: TimeInterval) { elapsed.withLock { $0 += seconds } }
    func now() -> Date { elapsed.withLock { started.addingTimeInterval($0) } }
}

private struct FollowCalendars: PersonalCalendarBusyProviding {
    func authorizationState() -> PersonalCalendarAuthorizationState { .fullAccess }
    func requestAccess() async -> PersonalCalendarAuthorizationState { .fullAccess }
    func availableCalendars() -> [PersonalCalendarDescriptor] {
        [PersonalCalendarDescriptor(id: "cal-work", title: "업무", sourceTitle: "iCloud")]
    }
    func fetchBusyIntervals(calendarIds: Set<String>, scope: PersonalCalendarBusyScope) throws -> [PersonalBusyInterval] { [] }
}

private struct FollowBiometrics: BiometricAuthenticator {
    func authenticate(reason: String) async -> Result<Void, DomainError> { .success(()) }
}

@MainActor
@Observable
private final class ShownScreen {
    var isShown = true
}

private struct LeavableScreen: View {
    let shown: ShownScreen
    let store: PersonalDeviceStore

    var body: some View {
        if shown.isShown { PersonalDeviceHubView(store: store) } else { Text("다른 화면") }
    }
}

@MainActor
final class PersonalQueryFollowTests: XCTestCase {
    private let presence = "PUT /api/personal-connections/device-presence"
    private let pending = "GET /api/personal-connections/device/pending"
    private let respond = "POST /api/personal-connections/device/respond"
    private let clock = FollowClock()

    private func makeStore(_ desk: ScreenActionDesk, scope: MobileScope = .standard) -> PersonalDeviceStore {
        desk.server.reply(presence, #"{"deviceId":"phone","online":true,"supportedKinds":["calendar_busy","contact_selected"]}"#)
        desk.server.reply(respond, #"{"recorded":true,"requestId":"ask-1","status":"accepted"}"#)
        ask(desk, [])
        return PersonalDeviceStore(
            boundary: PersonalDeviceBoundaryKey(
                profileId: desk.profile.id,
                environmentId: desk.profile.environmentId,
                baseURL: desk.profile.baseURL.absoluteString,
                scope: scope,
                pairedGeneration: 1,
                requiresRepair: false
            ),
            client: LivePersonalDeviceClient(api: desk.api, profileStore: desk.profiles, boundHost: desk.profile),
            calendarProvider: FollowCalendars(),
            biometrics: FollowBiometrics(),
            now: { [clock] in clock.now() }
        )
    }

    private func ask(_ desk: ScreenActionDesk, _ ids: [String], secondsLeft: TimeInterval = 600) {
        let expiresAt = ISO8601DateFormatter().string(from: clock.now().addingTimeInterval(secondsLeft))
        let requests = ids.map {
            """
            {"requestId":"\($0)","deviceId":"phone","botId":"bot-1","conversationId":"conv-1","queryKind":"calendar_busy",
            "scope":{"timeZone":"Asia/Seoul","start":"2027-01-15T09:00:00+09:00","end":"2027-01-15T11:00:00+09:00"},
            "expiresAt":"\(expiresAt)","permissionVersion":1}
            """
        }
        desk.server.reply(pending, #"{"deviceId":"phone","requests":[\#(requests.joined(separator: ","))]}"#)
    }

    private func held(_ route: String) -> String { "desk.tail.ts.net \(route)" }

    private func isOnline(_ request: ScreenActionRequest) -> Bool? {
        (try? JSONSerialization.jsonObject(with: Data(request.body.utf8)) as? [String: Any])?["online"] as? Bool
    }

    private func readOnce(_ store: PersonalDeviceStore) async {
        await store.followPendingQueries(pause: { throw CancellationError() })
    }

    private func follow(_ store: PersonalDeviceStore) -> Task<Void, Never> {
        Task { await store.followPendingQueries(pause: { try await Task.sleep(for: .milliseconds(5)) }) }
    }

    func testAQuestionAppearsOnTheOpenScreenAndReadingEndsWhenItCloses() async throws {
        let desk = try await ScreenActionDesk()
        let store = makeStore(desk)
        let shown = ShownScreen()
        let screen = HostedScreen(LeavableScreen(shown: shown, store: store))
        defer { screen.close() }

        try await Task.sleep(for: .milliseconds(200))
        XCTAssertTrue(desk.server.requests(pending).isEmpty)

        XCTAssertTrue(screen.press("personal-device-presence-toggle"))
        await waitForScreen("켜자마자 한 번 읽음") { desk.server.requests(self.pending).count == 1 }
        XCTAssertNil(screen.element("personal-query-deny-ask-1"))

        ask(desk, ["ask-1"])
        try await Task.sleep(for: .milliseconds(2500))
        await waitForScreen("새로고침 없이 질문이 보임") {
            screen.settle()
            return screen.element("personal-query-deny-ask-1") != nil
        }
        XCTAssertEqual(desk.server.requests("GET /api/snapshot").count, 0)

        shown.isShown = false
        await waitForScreen("화면을 나감") {
            screen.settle()
            return screen.element("personal-device-presence-toggle") == nil
        }
        let reads = desk.server.requests(pending).count
        try await Task.sleep(for: .milliseconds(3500))
        XCTAssertEqual(desk.server.requests(pending).count, reads)
    }

    func testTurningReceivingOffEndsReading() async throws {
        let desk = try await ScreenActionDesk()
        let store = makeStore(desk)
        await store.setPresenceOnline(true)
        ask(desk, ["ask-1"])
        let following = follow(store)
        await waitForScreen("질문을 읽음") { store.pendingQueries.count == 1 }

        desk.server.reply(presence, #"{"deviceId":"phone","online":false,"supportedKinds":[]}"#)
        await store.setPresenceOnline(false)
        await following.value

        XCTAssertFalse(store.isReceivingQueries)
        XCTAssertTrue(store.pendingQueries.isEmpty)
        XCTAssertEqual(store.endedQueries.map(\.requestId), ["ask-1"])
        let reads = desk.server.requests(pending).count
        try await Task.sleep(for: .milliseconds(50))
        XCTAssertEqual(desk.server.requests(pending).count, reads)
    }

    func testLeavingTheAppEndsReadingAndComingBackStartsItAgain() async throws {
        let desk = try await ScreenActionDesk()
        let store = makeStore(desk)
        await store.setPresenceOnline(true)
        let following = follow(store)
        await waitForScreen("읽기 시작") { !desk.server.requests(self.pending).isEmpty }

        store.observeScenePhase(.background)
        await following.value
        XCTAssertFalse(store.isReceivingQueries)

        clock.advance(120)
        store.observeScenePhase(.active)
        XCTAssertTrue(store.isReceivingQueries)
        ask(desk, ["ask-1"])
        await readOnce(store)
        XCTAssertEqual(store.pendingQueries.map(\.requestId), ["ask-1"])
        XCTAssertEqual(desk.server.requests(presence).count, 2)
    }

    func testReceivingIsRenewedBeforeTheServerForgetsThePhone() async throws {
        let desk = try await ScreenActionDesk()
        let store = makeStore(desk)
        await store.setPresenceOnline(true)

        clock.advance(29)
        await readOnce(store)
        XCTAssertEqual(desk.server.requests(presence).count, 1)

        clock.advance(2)
        await readOnce(store)
        await readOnce(store)
        let sent = desk.server.requests(presence)
        XCTAssertEqual(sent.count, 2)
        let body = try XCTUnwrap(JSONSerialization.jsonObject(with: Data(XCTUnwrap(sent.last).body.utf8)) as? [String: Any])
        XCTAssertEqual(body["online"] as? Bool, true)
        XCTAssertEqual(body["ttlSecs"] as? Int, 60)
    }

    func testAnExpiredQuestionSaysItCannotBeAnswered() async throws {
        let desk = try await ScreenActionDesk()
        let store = makeStore(desk)
        await store.setPresenceOnline(true)
        ask(desk, ["ask-1"], secondsLeft: 20)
        await readOnce(store)
        store.prepareCalendarConsent(for: try XCTUnwrap(store.pendingQueries.first))
        XCTAssertNotNil(store.activeConsentPreview)

        clock.advance(25)
        await readOnce(store)

        XCTAssertNil(store.activeConsentPreview)
        XCTAssertTrue(store.pendingQueries.isEmpty)
        let screen = HostedScreen(PersonalDeviceHubView(store: store))
        defer { screen.close() }
        XCTAssertNotNil(screen.element("personal-query-ended-ask-1"))
        XCTAssertNil(screen.element("personal-query-deny-ask-1"))
        XCTAssertTrue(desk.server.requests(respond).isEmpty)
    }

    func testAQuestionTakenBackClosesItsPreview() async throws {
        let desk = try await ScreenActionDesk()
        let store = makeStore(desk)
        await store.setPresenceOnline(true)
        ask(desk, ["ask-1"])
        await readOnce(store)
        store.prepareCalendarConsent(for: try XCTUnwrap(store.pendingQueries.first))

        ask(desk, [])
        await readOnce(store)
        XCTAssertNil(store.activeConsentPreview)
        XCTAssertEqual(store.endedQueries.map(\.requestId), ["ask-1"])

        ask(desk, ["ask-2"])
        await readOnce(store)
        XCTAssertEqual(store.pendingQueries.map(\.requestId), ["ask-2"])
        XCTAssertTrue(store.endedQueries.isEmpty)
    }

    func testAQuestionExpiresOnTheScreenAfterReceivingWasRefused() async throws {
        let desk = try await ScreenActionDesk()
        let store = makeStore(desk)
        await store.setPresenceOnline(true)
        ask(desk, ["ask-1"], secondsLeft: 40)
        await readOnce(store)

        clock.advance(31)
        desk.server.reply(presence, status: 403, #"{"error":{"code":"readonly_device_forbidden","message":"거절"}}"#)
        await readOnce(store)
        XCTAssertFalse(store.isReceivingQueries)
        XCTAssertEqual(store.pendingQueries.map(\.requestId), ["ask-1"])

        clock.advance(15)
        let screen = HostedScreen(PersonalDeviceHubView(store: store))
        defer { screen.close() }
        await waitForScreen("끝난 질문을 치움") {
            screen.settle()
            return screen.element("personal-query-ended-ask-1") != nil
        }
        XCTAssertNil(screen.element("personal-query-deny-ask-1"))
    }

    func testAnAnswerThatArrivesAfterReceivingIsTurnedOffIsDropped() async throws {
        let desk = try await ScreenActionDesk()
        let store = makeStore(desk)
        await store.setPresenceOnline(true)
        ask(desk, ["ask-1"])
        await readOnce(store)

        desk.server.hold(held(pending))
        let late = Task { await self.readOnce(store) }
        await waitForScreen("읽는 중") { desk.server.waiting(self.held(self.pending)) == 1 }
        desk.server.reply(presence, #"{"deviceId":"phone","online":false,"supportedKinds":[]}"#)
        await store.setPresenceOnline(false)
        desk.server.release(held(pending))
        await late.value

        XCTAssertTrue(store.pendingQueries.isEmpty)
        XCTAssertEqual(store.endedQueries.map(\.requestId), ["ask-1"])
    }

    func testARefreshStartedWhileTurningOffDoesNotBringBackAQuestion() async throws {
        let desk = try await ScreenActionDesk()
        let store = makeStore(desk)
        desk.server.reply("GET /api/snapshot", "{}")
        await store.setPresenceOnline(true)
        ask(desk, ["ask-1"])
        await readOnce(store)

        desk.server.reply(presence, #"{"deviceId":"phone","online":false,"supportedKinds":[]}"#)
        desk.server.hold(held(presence))
        let turningOff = Task { await store.setPresenceOnline(false) }
        await waitForScreen("수신 끄는 중") { desk.server.waiting(self.held(self.presence)) == 1 }

        desk.server.hold(held(pending))
        let lateRefresh = Task { await store.refreshOverview() }
        await waitForScreen("새로고침 중") { desk.server.waiting(self.held(self.pending)) == 1 }

        desk.server.release(held(presence))
        await turningOff.value
        XCTAssertFalse(store.isPresenceOnline)
        XCTAssertTrue(store.pendingQueries.isEmpty)

        desk.server.release(held(pending))
        await lateRefresh.value

        XCTAssertFalse(store.isPresenceOnline)
        XCTAssertTrue(store.pendingQueries.isEmpty)
        XCTAssertEqual(store.endedQueries.map(\.requestId), ["ask-1"])
    }

    func testTurningOffIsTheLastThingSentAfterTheOneRenewal() async throws {
        let desk = try await ScreenActionDesk()
        let store = makeStore(desk)
        await store.setPresenceOnline(true)
        clock.advance(31)

        desk.server.hold(held(presence))
        let first = follow(store)
        await waitForScreen("갱신 중") { desk.server.waiting(self.held(self.presence)) == 1 }
        first.cancel()
        let second = follow(store)
        try await Task.sleep(for: .milliseconds(50))
        XCTAssertEqual(desk.server.requests(presence).count, 2)

        desk.server.reply(presence, #"{"deviceId":"phone","online":false,"supportedKinds":[]}"#)
        let off = Task { await store.setPresenceOnline(false) }
        try await Task.sleep(for: .milliseconds(50))
        XCTAssertEqual(desk.server.requests(presence).count, 2)

        desk.server.release(held(presence))
        await off.value
        await first.value
        await second.value

        XCTAssertEqual(desk.server.requests(presence).map { self.isOnline($0) }, [true, true, false])
        XCTAssertFalse(store.isPresenceOnline)
    }

    func testReadingResumesAfterTheAppWasBrieflyInactive() async throws {
        let desk = try await ScreenActionDesk()
        let store = makeStore(desk)
        await store.setPresenceOnline(true)
        let following = follow(store)
        defer { following.cancel() }
        await waitForScreen("읽기 시작") { !desk.server.requests(self.pending).isEmpty }

        store.observeScenePhase(.inactive)
        try await Task.sleep(for: .milliseconds(50))
        let reads = desk.server.requests(pending).count
        try await Task.sleep(for: .milliseconds(50))
        XCTAssertEqual(desk.server.requests(pending).count, reads)

        store.observeScenePhase(.active)
        await waitForScreen("같은 읽기가 이어짐") { desk.server.requests(self.pending).count > reads }
    }

    func testARefreshThatDropsAQuestionClosesItsPreview() async throws {
        let desk = try await ScreenActionDesk()
        let store = makeStore(desk)
        desk.server.reply("GET /api/snapshot", "{}")
        await store.setPresenceOnline(true)
        ask(desk, ["ask-1"])
        await readOnce(store)
        store.prepareCalendarConsent(for: try XCTUnwrap(store.pendingQueries.first))

        ask(desk, [])
        await store.refreshOverview()

        XCTAssertNil(store.activeConsentPreview)
        XCTAssertTrue(store.pendingQueries.isEmpty)
        XCTAssertEqual(store.endedQueries.map(\.requestId), ["ask-1"])
    }

    func testTheEndedNoticeStaysWhileAnotherQuestionIsStillOpen() async throws {
        let desk = try await ScreenActionDesk()
        let store = makeStore(desk)
        await store.setPresenceOnline(true)
        ask(desk, ["ask-1", "ask-2"])
        await readOnce(store)

        ask(desk, ["ask-2"])
        await readOnce(store)
        await readOnce(store)
        XCTAssertEqual(store.endedQueries.map(\.requestId), ["ask-1"])

        ask(desk, ["ask-2", "ask-3"])
        await readOnce(store)
        XCTAssertTrue(store.endedQueries.isEmpty)
    }

    func testOneQuestionIsAnsweredOnlyOnce() async throws {
        let desk = try await ScreenActionDesk()
        let store = makeStore(desk)
        await store.setPresenceOnline(true)
        ask(desk, ["ask-1"])
        await readOnce(store)
        let question = try XCTUnwrap(store.pendingQueries.first)
        store.prepareCalendarConsent(for: question)

        desk.server.hold(held(respond))
        let first = Task { await store.confirmConsentAndSend() }
        await waitForScreen("답을 보내는 중") { desk.server.waiting(self.held(self.respond)) == 1 }
        await store.confirmConsentAndSend()
        await store.denyPendingQuery(question)
        await readOnce(store)
        XCTAssertEqual(store.pendingQueries.map(\.requestId), ["ask-1"])
        desk.server.release(held(respond))
        await first.value

        await readOnce(store)
        XCTAssertEqual(desk.server.requests(respond).count, 1)
        XCTAssertTrue(store.pendingQueries.isEmpty)
        XCTAssertTrue(store.endedQueries.isEmpty)
    }

    func testAnAnswerGivenElsewhereIsNotSentAgain() async throws {
        let desk = try await ScreenActionDesk()
        let store = makeStore(desk)
        await store.setPresenceOnline(true)
        ask(desk, ["ask-1"])
        await readOnce(store)
        desk.server.reply(respond, status: 409, #"{"error":{"code":"duplicate_response","message":"Response already submitted"}}"#)

        await store.denyPendingQuery(try XCTUnwrap(store.pendingQueries.first))
        await readOnce(store)

        XCTAssertEqual(store.errorBanner, "이미 답한 질문이에요. 다시 보내지 않았어요.")
        XCTAssertTrue(store.pendingQueries.isEmpty)
        XCTAssertEqual(desk.server.requests(respond).count, 1)
    }

    func testOnlyARefusalTurnsReceivingOff() async throws {
        let desk = try await ScreenActionDesk()
        let store = makeStore(desk)
        await store.setPresenceOnline(true)
        ask(desk, ["ask-1"])
        await readOnce(store)

        desk.server.reply(pending, status: 0, "")
        await readOnce(store)
        XCTAssertTrue(store.isReceivingQueries)
        XCTAssertEqual(store.pendingQueries.map(\.requestId), ["ask-1"])

        clock.advance(31)
        desk.server.reply(presence, status: 403, #"{"error":{"code":"readonly_device_forbidden","message":"거절"}}"#)
        await readOnce(store)
        XCTAssertFalse(store.isReceivingQueries)
        XCTAssertNotNil(store.errorBanner)
    }

    func testAReadOnlyPhoneNeverReadsQuestions() async throws {
        let desk = try await ScreenActionDesk(scope: .readonly)
        let store = makeStore(desk, scope: .readonly)
        await store.setPresenceOnline(true)
        await readOnce(store)
        XCTAssertTrue(desk.server.requests(presence).isEmpty)
        XCTAssertTrue(desk.server.requests(pending).isEmpty)
    }

    func testEndedAndPendingQueriesRenderAndFitAt320pt() async throws {
        let desk = try await ScreenActionDesk()
        let store = makeStore(desk)
        await store.setPresenceOnline(true)
        ask(desk, ["ask-ended", "ask-open"])
        await readOnce(store)
        ask(desk, ["ask-open"])
        await readOnce(store)
        XCTAssertEqual(store.endedQueries.map(\.requestId), ["ask-ended"])
        XCTAssertEqual(store.pendingQueries.map(\.requestId), ["ask-open"])

        let screen = HostedScreen(PersonalDeviceHubView(store: store))
        defer { screen.close() }
        XCTAssertNotNil(screen.element("personal-query-ended-ask-ended"))
        XCTAssertNotNil(screen.element("personal-query-deny-ask-open"))
        XCTAssertNil(screen.element("personal-query-deny-ask-ended"))

        let captureDir = ProcessInfo.processInfo.environment["AF_CAPTURE_PERSONAL_QUERY_DIR"]
            .flatMap { $0.isEmpty ? nil : $0 }
        if let captureDir {
            try FileManager.default.createDirectory(atPath: captureDir, withIntermediateDirectories: true)
        }
        for (name, scheme, width) in [
            ("personal-query-light-320.png", ColorScheme.light, CGFloat(320)),
            ("personal-query-dark-320.png", ColorScheme.dark, CGFloat(320)),
            ("personal-query-light-375.png", ColorScheme.light, CGFloat(375)),
            ("personal-query-dark-375.png", ColorScheme.dark, CGFloat(375))
        ] {
            let height: CGFloat = width == 320 ? 1160 : 1040
            let root = PersonalDeviceHubView(store: store)
                .frame(width: width, height: height)
                .environment(\.colorScheme, scheme)
            let host = NSHostingView(rootView: root)
            let window = NSWindow(
                contentRect: NSRect(x: 0, y: 0, width: width, height: height),
                styleMask: [.borderless],
                backing: .buffered,
                defer: false
            )
            window.appearance = NSAppearance(named: scheme == .dark ? .darkAqua : .aqua)
            window.contentView = host
            host.frame = NSRect(x: 0, y: 0, width: width, height: height)
            host.layoutSubtreeIfNeeded()
            window.displayIfNeeded()
            XCTAssertGreaterThan(host.fittingSize.height, 0)
            XCTAssertLessThanOrEqual(host.fittingSize.width, width)
            if let captureDir,
               let rep = host.bitmapImageRepForCachingDisplay(in: host.bounds) {
                host.cacheDisplay(in: host.bounds, to: rep)
                let png = try XCTUnwrap(rep.representation(using: .png, properties: [:]))
                XCTAssertGreaterThan(png.count, 0)
                try png.write(to: URL(fileURLWithPath: "\(captureDir)/\(name)"))
            }
            window.orderOut(nil)
        }
    }
}
#endif
