@testable import AgentFlowData
import AgentFlowDomain
@testable import AgentFlowFeatures
import Foundation
import SwiftUI
import XCTest
#if os(macOS)
import AppKit
#endif

private final class CompletionCheckUsageURLProtocol: URLProtocol, @unchecked Sendable {
    private static let lock = NSLock()
    nonisolated(unsafe) private static var answers: [String: (Int, String)] = [:]
    nonisolated(unsafe) private static var asked: [String] = []

    static func configure(_ next: [String: (Int, String)]) {
        lock.lock()
        answers = next
        asked = []
        lock.unlock()
    }

    static func paths() -> [String] {
        lock.lock()
        defer { lock.unlock() }
        return asked
    }

    override class func canInit(with request: URLRequest) -> Bool { true }
    override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }
    override func stopLoading() {}

    override func startLoading() {
        guard let url = request.url else { return }
        let path = url.path(percentEncoded: false)
        Self.lock.lock()
        Self.asked.append(path)
        let answer = Self.answers[path]
        Self.lock.unlock()
        guard let answer, let response = HTTPURLResponse(
            url: url, statusCode: answer.0, httpVersion: nil, headerFields: ["Content-Type": "application/json"]
        ) else {
            client?.urlProtocol(self, didFailWithError: URLError(.networkConnectionLost))
            return
        }
        client?.urlProtocol(self, didReceive: response, cacheStoragePolicy: .notAllowed)
        client?.urlProtocol(self, didLoad: Data(answer.1.utf8))
        client?.urlProtocolDidFinishLoading(self)
    }
}

private struct UsageReader: ComposerUsageRepository {
    let answer: @Sendable (ComposerUsageScope) async throws -> CompletionCheckUsage?

    func fetchContextUsage(for scope: ComposerUsageScope) async throws -> ComposerUsage? { nil }

    func fetchCompletionCheckUsage(for scope: ComposerUsageScope) async throws -> CompletionCheckUsage? {
        try await answer(scope)
    }
}

private actor AskedSessions {
    private(set) var ids: [String] = []

    func add(_ id: String) { ids.append(id) }
}

final class CompletionCheckUsageTests: XCTestCase {
    private let usagePath = "/api/usage/sessions/s-1"
    private let priced = #"{"turns":2,"totalTokens":18400,"inputTokens":18000,"costUsd":0.31,"unpricedTurns":0}"#
    private let one = CompletionCheckUsage(turns: 1, totalTokens: 9_100, costUsd: 0.15)

    private static func host(_ id: String = "usage-host") throws -> RemoteHostProfile {
        RemoteHostProfile(
            id: id, label: "Desk", baseURL: try XCTUnwrap(URL(string: "https://desk.tail.ts.net")), scope: .readonly
        )
    }

    private func read(_ answer: (Int, String)?, active: String = "usage-host") async throws -> CompletionCheckUsage? {
        var answers: [String: (Int, String)] = [:]
        answers[usagePath] = answer
        CompletionCheckUsageURLProtocol.configure(answers)
        let configuration = URLSessionConfiguration.ephemeral
        configuration.protocolClasses = [CompletionCheckUsageURLProtocol.self]
        return try await Self.repository(active, configuration)
            .fetchCompletionCheckUsage(for: ComposerUsageScope(profile: Self.host(), sessionID: "s-1"))
    }

    private static func repository(_ active: String, _ configuration: URLSessionConfiguration) async throws -> LiveAgentFlowRepository {
        let api = AgentFlowAPIClient(session: URLSession(configuration: configuration))
        let profiles = RemoteProfileStore(tokenStore: InMemoryTokenStore(), apiClient: api)
        let profile = try host(active)
        try await profiles.saveProfile(profile, bearerToken: "cds_test_token")
        _ = try await profiles.selectProfile(id: profile.id)
        return LiveAgentFlowRepository(apiClient: api, profileStore: profiles, signer: StubSigner())
    }

    private func body(_ field: String, sessionId: String = "s-1", turns: String = "[]") -> (Int, String) {
        let whole = #"{"turns":9,"totalTokens":99999,"costUsd":9.9,"unpricedTurns":0}"#
        return (200, #"{"sessionId":"\#(sessionId)","totals":\#(whole),"turns":\#(turns)\#(field)}"#)
    }

    private func field(_ turns: String, _ unknown: Int, _ status: String, _ totals: String) -> String {
        #","completionChecks":{"turns":\#(turns),"unknownTurns":\#(unknown),"usageStatus":"\#(status)","totals":\#(totals)}"#
    }

    func testAutomaticTurnUsageKeepsUnknownApartFromZero() async throws {
        let unpriced = #"{"turns":2,"totalTokens":18400,"costUsd":0,"unpricedTurns":1}"#
        let unknown = CompletionCheckUsage(turns: 2)
        let cases: [(String, CompletionCheckUsage?)] = [
            (field("2", 0, "observed", priced), CompletionCheckUsage(turns: 2, totalTokens: 18_400, costUsd: 0.31)),
            (field("2", 0, "observed", unpriced), CompletionCheckUsage(turns: 2, totalTokens: 18_400)),
            (
                field("3", 1, "partial", priced),
                CompletionCheckUsage(turns: 3, unknownTurns: 1, totalTokens: 18_400, costUsd: 0.31)
            ),
            (field("2", 0, "partial", priced), unknown),
            (field("2", 2, "unknown", "null"), unknown),
            (field("2", 0, "a_new_status", priced), unknown),
            (field("null", 0, "observed", priced), nil),
            (#","completionChecks":null"#, nil),
            (#","completionChecks":[]"#, nil),
            ("", nil)
        ]
        for (field, expected) in cases {
            let usage = try await read(body(field))
            XCTAssertEqual(usage, expected, field)
        }
        XCTAssertEqual(CompletionCheckUsageURLProtocol.paths().last, usagePath)
    }

    func testAProviderTheAppHasNeverSeenShowsTheWholeAmount() async throws {
        let turns = #"[{"turnId":"t-2","provider":"next-local-llm","model":"never-seen-1","totals":null}]"#
        let usage = try await read(body(field("2", 0, "observed", priced), turns: turns))
        let shown = [check("cc_1", "t-2", "t-3")].withUsage(usage)
        XCTAssertEqual(
            shown.first.flatMap { CompletionCheckPresentation($0).cost.last },
            CompletionCheckRow("그동안 쓴 양", value: "토큰 18,400 · 약 $0.31")
        )
    }

    func testAFailedReadOrAnotherConversationOrComputerGivesNoAmount() async throws {
        let whole = field("2", 0, "observed", priced)
        let failures: [((Int, String)?, String)] = [
            (nil, "usage-host"),
            ((404, "{}"), "usage-host"),
            ((200, "{"), "usage-host"),
            (body(whole, sessionId: "s-2"), "usage-host"),
            (body(whole), "other-host")
        ]
        for (answer, active) in failures {
            do {
                _ = try await read(answer, active: active)
                XCTFail("\(String(describing: answer)) \(active)")
            } catch {}
        }
    }

    func testAFailedReadKeepsTheServerSentenceAndThePermissionGuide() async throws {
        let unread = "사용량을 불러오지 못했어요."
        func refusal(_ status: Int, _ code: String, _ message: String) -> (Int, String) {
            (status, #"{"error":{"code":"\#(code)","message":"\#(message)"}}"#)
        }
        let cases: [((Int, String)?, String)] = [
            (nil, unread),
            ((500, "{}"), unread),
            (body("", sessionId: "s-2"), unread),
            (refusal(500, "internal", "usage ledger is busy"), "처리하지 못했습니다 (internal)."),
            (refusal(500, "internal", "사용량 기록이 잠겨 있어요."), "사용량 기록이 잠겨 있어요."),
            ((500, #"{"error":{"message":"usage ledger is busy"}}"#), unread),
            (
                refusal(404, "session_not_found", "session s-1 not found"),
                "대화를 찾을 수 없습니다. 새로 고친 뒤 다시 확인해 주세요."
            ),
            (refusal(409, "estop_active", "estop is active"), "전체 봇 멈춤이 켜져 있어 실행할 수 없습니다."),
            (
                refusal(403, "mobile_scope_denied", "scope denied"),
                "보기만 권한으로 연결된 기기에서는 할 수 없습니다. 컴퓨터에서 권한을 확인해 주세요."
            ),
            (refusal(403, "project_forbidden", "project forbidden"), "이 프로젝트에 접근할 권한이 없습니다.")
        ]
        for (answer, words) in cases {
            do {
                _ = try await read(answer)
                XCTFail(words)
            } catch {
                XCTAssertEqual(CompletionCheckUsageFailure.words(error), words)
            }
        }
    }

    @MainActor
    func testTheCardSaysWhyTheAmountIsUnknown() async throws {
        let permission = "보기만 권한으로 연결된 기기에서는 할 수 없습니다. 컴퓨터에서 권한을 확인해 주세요."
        let cases: [(@Sendable () throws -> CompletionCheckUsage?, String)] = [
            ({ throw URLError(.networkConnectionLost) }, "사용량을 불러오지 못했어요."),
            ({ throw DomainError.serverRefused(code: "mobile_scope_denied", message: "scope denied") }, permission),
            ({ nil }, "이 대화의 합계만 알 수 있어요.")
        ]
        for (answer, note) in cases {
            let source = ComposerUsageSource(profile: try Self.host(), repository: UsageReader { _ in try answer() })
            let checks = [check("cc_1", "t-2")]
            let request = CompletionCheckUsageRequest(source: source, sessionId: "s-1", checks: checks)
            let reading = CompletionCheckUsageReading()
            await reading.read(request, from: source)
            XCTAssertEqual(
                reading.applied(to: checks, for: request).first.flatMap { CompletionCheckPresentation($0).cost.last },
                CompletionCheckRow("그동안 쓴 양", note: note, value: "모름")
            )
        }
    }

    private func check(_ id: String, _ turns: String...) -> CompletionCheck {
        CompletionCheck(
            id: id, state: "reported", status: "passed", returnedCount: turns.count, autoTurnIds: turns, afterMessageId: "a-1"
        )
    }

    func testTheConversationTotalIsShownOnlyOnTheOneResultItBelongsTo() {
        let two = CompletionCheckUsage(turns: 2, totalTokens: 18_400)
        XCTAssertEqual([check("cc_0"), check("cc_1", "t-2", "t-3")].withUsage(two).map(\.usage), [nil, two])
        XCTAssertEqual([check("cc_1", "t-2", "t-2")].withUsage(two).map(\.usage), [nil])
        XCTAssertEqual([check("cc_1", "t-2", "t-3")].withUsage(one).map(\.usage), [nil])
        XCTAssertEqual([check("cc_1", "t-2")].withUsage(nil).map(\.usage), [nil])
        XCTAssertEqual([check("cc_1")].withUsage(one).map(\.usage), [nil])
        XCTAssertEqual([check("cc_1", "t-2"), check("cc_2", "t-3")].withUsage(two).map(\.usage), [nil, nil])
        XCTAssertEqual([check("cc_1", "t-2"), check("cc_2", "t-queued")].withUsage(one).map(\.usage), [nil, nil])
    }

    func testTheAmountIsANumberOnlyWhenTheServerKnowsIt() {
        func amount(_ usage: CompletionCheckUsage?, returned: Int? = 2) -> CompletionCheckRow? {
            var check = CompletionCheck(id: "cc_1", state: "reported", status: "passed", returnedCount: returned)
            check.usage = usage
            return CompletionCheckPresentation(check).cost.last
        }
        func row(_ value: String, _ note: String? = nil) -> CompletionCheckRow {
            CompletionCheckRow("그동안 쓴 양", note: note, value: value)
        }
        func known(_ tokens: Int, _ cost: Double?, unknown: Int = 0) -> CompletionCheckUsage {
            CompletionCheckUsage(turns: 2, unknownTurns: unknown, totalTokens: tokens, costUsd: cost)
        }
        XCTAssertEqual(amount(known(18_400, 0.3126)), row("토큰 18,400 · 약 $0.31"))
        XCTAssertEqual(amount(known(9_100, 0.004)), row("토큰 9,100 · $0.01 미만"))
        XCTAssertEqual(amount(known(0, 0)), row("토큰 0 · 약 $0.00"))
        XCTAssertEqual(amount(known(9_100, nil)), row("토큰 9,100"))
        XCTAssertEqual(amount(known(9_100, 0.15, unknown: 1)), row("토큰 9,100 · 약 $0.15", "1개 턴은 모름"))
        XCTAssertEqual(amount(CompletionCheckUsage(turns: 2)), row("모름", "아직 받지 못한 기록이 있어요."))
        XCTAssertEqual(amount(nil), row("모름", "이 대화의 합계만 알 수 있어요."))
        XCTAssertEqual(amount(nil, returned: nil), row("모름", "이 대화의 합계만 알 수 있어요."))
        XCTAssertEqual(amount(nil, returned: 0), row("없음"))
    }

    func testAnAmountStillBeingReadIsNotCalledUnknown() {
        func shown(_ usage: CompletionCheckUsage?, _ checks: [CompletionCheck]) -> [CompletionCheckRow?] {
            checks.withUsage(usage, isLoading: true).map { CompletionCheckPresentation($0).cost.last }
        }
        let title = "그동안 쓴 양"
        let loading = CompletionCheckRow(title, value: "불러오는 중…")
        let unknown = CompletionCheckRow(title, note: "이 대화의 합계만 알 수 있어요.", value: "모름")
        let returned = check("cc_1", "t-2")
        XCTAssertEqual(shown(nil, [check("cc_0"), returned]), [CompletionCheckRow(title, value: "없음"), loading])
        XCTAssertEqual(shown(CompletionCheckUsage(turns: 2, totalTokens: 18_400), [returned]), [loading])
        XCTAssertEqual(shown(CompletionCheckUsage(turns: 1), [returned]), [loading])
        XCTAssertEqual(
            shown(CompletionCheckUsage(turns: 1, totalTokens: 9_100), [returned]),
            [CompletionCheckRow(title, value: "토큰 9,100")]
        )
        XCTAssertEqual(shown(nil, [returned, check("cc_2", "t-3")]), [unknown, unknown])
    }

    @MainActor
    func testTheConversationShowsWhileTheAmountHasNotArrived() async throws {
        let detail = """
        {"session":{"id":"s-1","projectId":"p1","title":"대화","status":"idle","provider":"next-local-llm"},"turns":[],
         "items":[{"sessionId":"s-1","turnId":"t-1","position":1,
           "item":{"id":"a-1","kind":"assistant_message","status":"completed","text":"고쳤어요"}},
          {"sessionId":"s-1","turnId":"t-1","position":2,"item":{"id":"cc_1","kind":"completion_check",
           "state":"reported","status":"passed","returnedCount":1,"autoTurnIds":["t-2"]}}]}
        """
        CompletionCheckUsageURLProtocol.configure(["/api/sessions/s-1": (200, detail)])
        let configuration = URLSessionConfiguration.ephemeral
        configuration.protocolClasses = [CompletionCheckUsageURLProtocol.self]
        let loaded = try await Self.repository("usage-host", configuration).fetchSessionDetail(sessionId: "s-1")
        XCTAssertEqual(loaded.messages.map(\.id), ["a-1"])
        XCTAssertFalse(CompletionCheckUsageURLProtocol.paths().contains(usagePath))

        let known = one
        let (started, start) = AsyncStream<Void>.makeStream()
        let (gate, release) = AsyncStream<Void>.makeStream()
        let source = ComposerUsageSource(profile: try Self.host(), repository: UsageReader { _ in
            start.yield()
            for await _ in gate { break }
            return known
        })
        let request = CompletionCheckUsageRequest(source: source, sessionId: "s-1", checks: loaded.completionChecks)
        let reading = CompletionCheckUsageReading()
        func amount() -> String? {
            loaded.completionChecks
                .withUsage(reading.current(for: request), isLoading: reading.isReading(request))
                .first.flatMap { CompletionCheckPresentation($0).cost.last?.value }
        }
        XCTAssertEqual(amount(), "불러오는 중…")
        let task = Task { await reading.read(request, from: source) }
        for await _ in started { break }
        XCTAssertEqual(amount(), "불러오는 중…")
        release.yield()
        await task.value
        XCTAssertEqual(amount(), "토큰 9,100 · 약 $0.15")
    }

    @MainActor
    func testAShownAmountDoesNotStayAfterAFailureOrInTheNextConversation() async throws {
        let known = one
        let good = ComposerUsageSource(profile: try Self.host(), repository: UsageReader { _ in known })
        let broken = ComposerUsageSource(
            profile: try Self.host(), repository: UsageReader { _ in throw URLError(.networkConnectionLost) }
        )
        let other = ComposerUsageSource(profile: try Self.host("other-host"), repository: UsageReader { _ in known })
        func request(_ source: ComposerUsageSource, _ session: String) -> CompletionCheckUsageRequest {
            CompletionCheckUsageRequest(source: source, sessionId: session, checks: [check("cc_1", "t-2")])
        }
        let reading = CompletionCheckUsageReading()
        await reading.read(request(good, "s-1"), from: good)
        XCTAssertEqual(reading.current(for: request(good, "s-1")), known)
        XCTAssertNil(reading.current(for: request(good, "s-2")))
        XCTAssertNil(reading.current(for: request(other, "s-1")))
        await reading.read(request(broken, "s-1"), from: broken)
        XCTAssertNil(reading.current(for: request(broken, "s-1")))
        XCTAssertFalse(reading.isReading(request(broken, "s-1")))
    }

    @MainActor
    func testALateAnswerDoesNotReplaceTheNextConversationOrComputer() async throws {
        for (nextHost, nextSession) in [("usage-host", "s-2"), ("other-host", "s-1")] {
            let known = one
            let (started, start) = AsyncStream<Void>.makeStream()
            let (gate, release) = AsyncStream<Void>.makeStream()
            let late = ComposerUsageSource(profile: try Self.host(), repository: UsageReader { _ in
                start.yield()
                for await _ in gate { break }
                return CompletionCheckUsage(turns: 1, totalTokens: 1)
            })
            let next = ComposerUsageSource(profile: try Self.host(nextHost), repository: UsageReader { _ in known })
            let first = CompletionCheckUsageRequest(source: late, sessionId: "s-1", checks: [check("cc_1", "t-2")])
            let second = CompletionCheckUsageRequest(source: next, sessionId: nextSession, checks: [check("cc_1", "t-2")])
            let reading = CompletionCheckUsageReading()
            let task = Task { await reading.read(first, from: late) }
            for await _ in started { break }
            task.cancel()
            XCTAssertTrue(reading.isReading(second))
            await reading.read(second, from: next)
            release.yield()
            await task.value
            XCTAssertEqual(reading.current(for: second), known)
            XCTAssertFalse(reading.isReading(second))
            XCTAssertNil(reading.current(for: first))
        }
    }

    @MainActor
    func testOnlyAFailedReadIsAskedForAgain() async throws {
        let known = one
        let asked = AskedSessions()
        let source = ComposerUsageSource(profile: try Self.host(), repository: UsageReader { scope in
            await asked.add(scope.sessionID)
            if await asked.ids.count == 1 { throw URLError(.networkConnectionLost) }
            return known
        })
        let reading = CompletionCheckUsageReading()
        func request() -> CompletionCheckUsageRequest {
            CompletionCheckUsageRequest(
                source: source, sessionId: "s-1", checks: [check("cc_1", "t-2")], attempt: reading.attempt
            )
        }
        await reading.read(request(), from: source)
        XCTAssertNil(reading.current(for: request()))
        XCTAssertFalse(reading.isReading(request()))
        reading.retryIfFailed()
        XCTAssertTrue(reading.isReading(request()))
        await reading.read(request(), from: source)
        XCTAssertEqual(reading.current(for: request()), known)
        reading.retryIfFailed()
        XCTAssertFalse(reading.isReading(request()))
    }

    #if os(macOS)
    @MainActor
    func testComingBackToTheAppReadsAFailedAmountOnceMore() async throws {
        let known = one
        let asked = AskedSessions()
        let source = ComposerUsageSource(profile: try Self.host(), repository: UsageReader { scope in
            await asked.add(scope.sessionID)
            if await asked.ids.count == 1 { throw URLError(.networkConnectionLost) }
            return known
        })
        let projects = ProjectsStore(
            initialState: ProjectsState(serverCapabilities: .allAvailable), reducer: ProjectsReducer()
        ) { _, _ in }
        let store = ProjectSessionStore(
            initialState: state("s-1", [check("cc_1", "t-2")]), reducer: ProjectSessionReducer()
        ) { _, _ in }
        func view(_ phase: ScenePhase) -> some View {
            ProjectSessionView(sessionId: "s-1", projectName: "", initialTitle: "", store: store, projectsStore: projects)
                .environment(\.composerUsageSource, source)
                .environment(\.scenePhase, phase)
                .frame(width: 390, height: 640)
        }
        let hosted = NSHostingView(rootView: view(.active))
        hosted.frame = NSRect(x: 0, y: 0, width: 390, height: 640)
        let window = NSWindow(contentRect: hosted.frame, styleMask: .borderless, backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentView = hosted
        defer {
            window.contentView = nil
            window.close()
        }
        func show(_ phase: ScenePhase, expecting total: Int) async throws -> Int {
            hosted.rootView = view(phase)
            hosted.layoutSubtreeIfNeeded()
            let deadline = Date(timeIntervalSinceNow: 5)
            while await asked.ids.count < total, Date() < deadline {
                try await Task.sleep(for: .milliseconds(20))
            }
            try await Task.sleep(for: .milliseconds(300))
            return await asked.ids.count
        }
        let opened = try await show(.active, expecting: 1)
        XCTAssertEqual(opened, 1)
        _ = try await show(.background, expecting: 1)
        let returned = try await show(.active, expecting: 2)
        XCTAssertEqual(returned, 2)
        _ = try await show(.background, expecting: 2)
        let again = try await show(.active, expecting: 2)
        XCTAssertEqual(again, 2)
    }

    @MainActor
    private func state(_ session: String, _ checks: [CompletionCheck], messages: [String] = ["a-1"]) -> ProjectSessionState {
        var state = ProjectSessionState(
            sessionId: session,
            session: ProjectSessionSummary(
                id: session, projectId: "p1", title: "대화", status: "idle", provider: "local-llm"
            ),
            messages: messages.map { ProjectSessionMessage(id: $0, role: .assistant, content: "고쳤어요") }
        )
        state.completionChecks = checks
        return state
    }

    @MainActor
    private func asked(
        _ states: [(state: ProjectSessionState, total: Int)],
        capabilities: PhaseBServerCapabilities = .allAvailable
    ) async throws -> [String] {
        let known = one
        let asked = AskedSessions()
        let source = ComposerUsageSource(profile: try Self.host(), repository: UsageReader { scope in
            await asked.add(scope.sessionID)
            return known
        })
        let projects = ProjectsStore(
            initialState: ProjectsState(serverCapabilities: capabilities), reducer: ProjectsReducer()
        ) { _, _ in }
        func view(_ state: ProjectSessionState) -> some View {
            let store = ProjectSessionStore(initialState: state, reducer: ProjectSessionReducer()) { _, _ in }
            return ProjectSessionView(
                sessionId: state.sessionId, projectName: "", initialTitle: "", store: store, projectsStore: projects
            )
            .environment(\.composerUsageSource, source)
            .frame(width: 390, height: 640)
        }
        let first = try XCTUnwrap(states.first?.state)
        let hosted = NSHostingView(rootView: view(first))
        hosted.frame = NSRect(x: 0, y: 0, width: 390, height: 640)
        let window = NSWindow(contentRect: hosted.frame, styleMask: .borderless, backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentView = hosted
        defer {
            window.contentView = nil
            window.close()
        }
        for (state, total) in states {
            hosted.rootView = view(state)
            hosted.layoutSubtreeIfNeeded()
            let deadline = Date(timeIntervalSinceNow: 5)
            while await asked.ids.count < total, Date() < deadline {
                try await Task.sleep(for: .milliseconds(20))
            }
            try await Task.sleep(for: .milliseconds(200))
        }
        return await asked.ids
    }

    @MainActor
    func testTheAmountIsReadWhenTheConversationOpensAndAgainOnlyWhenTheResultChanges() async throws {
        let returned = [check("cc_1", "t-2")]
        let sessions = try await asked([
            (state("s-1", returned), 1),
            (state("s-1", returned, messages: ["a-1", "a-2"]), 1),
            (state("s-1", [check("cc_1", "t-2", "t-3")]), 2),
            (state("s-2", returned), 3)
        ])
        XCTAssertEqual(sessions, ["s-1", "s-1", "s-2"])
    }

    @MainActor
    func testAConversationWithoutAutomaticTurnsOrWithAClosedFeatureAsksForNothing() async throws {
        let without = try await asked([(state("s-1", []), 0), (state("s-1", [check("cc_1")]), 0)])
        XCTAssertEqual(without, [])
        let closed = try await asked([(state("s-1", [check("cc_1", "t-2")]), 0)], capabilities: .unavailable)
        XCTAssertEqual(closed, [])
    }

    @MainActor
    func testTheAmountWrapsBelowItsNameWhenThePhoneIsNarrow() {
        func size(_ width: CGFloat) -> CGSize {
            var card = check("cc_1", "t-2")
            card.usage = CompletionCheckUsage(turns: 1, totalTokens: 1_234_567_890, costUsd: 1_234.5)
            return NSHostingView(rootView: CompletionCheckCard(check: card).frame(width: width)).fittingSize
        }
        XCTAssertLessThanOrEqual(size(180).width, 180.5)
        XCTAssertGreaterThan(size(180).height, size(400).height)
    }
    #endif
}
