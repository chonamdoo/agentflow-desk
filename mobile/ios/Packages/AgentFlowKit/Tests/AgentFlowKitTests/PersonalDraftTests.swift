@testable import AgentFlowData
@testable import AgentFlowDomain
@testable import AgentFlowFeatures
import Foundation
import XCTest

private final class DraftServer: URLProtocol, @unchecked Sendable {
    private static let lock = NSLock()
    nonisolated(unsafe) private static var replies: [String: [(Int, String)]] = [:]
    nonisolated(unsafe) private static var posts: [(path: String, body: String)] = []

    nonisolated(unsafe) private static var heldPath: String?
    nonisolated(unsafe) private static var held: DraftServer?

    static func reset(_ next: [String: [(Int, String)]], holding path: String? = nil) {
        lock.withLock {
            replies = next
            posts = []
            heldPath = path
            held = nil
        }
    }

    static var holding: Bool { lock.withLock { held != nil } }

    static func release() {
        let waiting = lock.withLock {
            defer { held = nil }
            return held
        }
        waiting?.respond()
    }

    private static func hold(_ server: DraftServer) -> Bool {
        lock.withLock {
            guard let heldPath, server.request.url?.path == heldPath else { return false }
            self.heldPath = nil
            held = server
            return true
        }
    }

    static var received: [(path: String, body: String)] { lock.withLock { posts } }

    private static func reply(_ request: URLRequest, body: String) -> (Int, String) {
        lock.withLock {
            let path = request.url?.path ?? ""
            if request.httpMethod == "POST" { posts.append((path, body)) }
            guard var queue = replies[path], let next = queue.first else { return (404, "{}") }
            if queue.count > 1 { queue.removeFirst() }
            replies[path] = queue
            return next
        }
    }

    private static func body(of request: URLRequest) -> String {
        if let data = request.httpBody { return String(decoding: data, as: UTF8.self) }
        guard let stream = request.httpBodyStream else { return "" }
        stream.open()
        defer { stream.close() }
        var data = Data()
        var buffer = [UInt8](repeating: 0, count: 1024)
        while true {
            let count = stream.read(&buffer, maxLength: buffer.count)
            guard count > 0 else { break }
            data.append(contentsOf: buffer[0..<count])
        }
        return String(decoding: data, as: UTF8.self)
    }

    override class func canInit(with request: URLRequest) -> Bool { true }
    override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }
    override func stopLoading() {
        Self.lock.withLock {
            if Self.held === self { Self.held = nil }
        }
    }

    override func startLoading() {
        if !Self.hold(self) { respond() }
    }

    private func respond() {
        let (status, text) = Self.reply(request, body: Self.body(of: request))
        guard let url = request.url,
              let response = HTTPURLResponse(url: url, statusCode: status, httpVersion: nil, headerFields: nil) else {
            client?.urlProtocol(self, didFailWithError: URLError(.badURL))
            return
        }
        client?.urlProtocol(self, didReceive: response, cacheStoragePolicy: .notAllowed)
        client?.urlProtocol(self, didLoad: Data(text.utf8))
        client?.urlProtocolDidFinishLoading(self)
    }
}

private final class DraftTokens: SecureTokenStore, @unchecked Sendable {
    private let lock = NSLock()
    private var storage: [String: String] = [:]
    func saveToken(_ token: String, forKey key: String) throws { lock.withLock { storage[key] = token } }
    func loadToken(forKey key: String) -> String? { lock.withLock { storage[key] } }
    func deleteToken(forKey key: String) { lock.withLock { _ = storage.removeValue(forKey: key) } }
}

private let identity = ReplyStyleContext(accountId: "user:1", deviceId: "ios.2")
private let settings = ReplyStyleSettings(identity: identity, count: 1)

private func source(_ requestId: String = "r:1") -> PersonalDraftSource {
    PersonalDraftSource(id: UUID(), identity: identity, requestId: requestId, body: "감사합니다")
}

private actor FakeAccess: PersonalDraftAccess {
    private var keys: [String] = []
    private var created: Result<PersonalDraftSource, PersonalDraftFailure>
    private var examples: Result<[String], PersonalDraftFailure> = .success(["e1"])
    private var waiting: CheckedContinuation<StyledPersonalDraft, any Error>?

    init(_ created: Result<PersonalDraftSource, PersonalDraftFailure> = .success(source())) {
        self.created = created
    }

    var requestKeys: [String] { keys }
    var applying: Bool { waiting != nil }

    private var holdsExamples = false
    private var reading: CheckedContinuation<Void, Never>?
    private(set) var reads = 0

    var readingExamples: Bool { reading != nil }

    func setExamples(_ next: Result<[String], PersonalDraftFailure>) { examples = next }

    func holdExamples() { holdsExamples = true }

    func releaseExamples() {
        holdsExamples = false
        reading?.resume()
        reading = nil
    }

    func finishApply() {
        waiting?.resume(returning: StyledPersonalDraft(body: "고맙습니다", examples: ["e1"]))
        waiting = nil
    }

    func createPersonalDraft(_ settings: ReplyStyleSettings, key: String, input: String) async throws -> PersonalDraftSource {
        keys.append(key)
        if holdsCreation { await withCheckedContinuation { creation = $0 } }
        return try created.get()
    }

    private var holdsCreation = false
    private var creation: CheckedContinuation<Void, Never>?

    var creating: Bool { creation != nil }

    func holdCreation() { holdsCreation = true }

    func releaseCreation() {
        holdsCreation = false
        creation?.resume()
        creation = nil
    }

    func applyPersonalStyle(_ settings: ReplyStyleSettings, to draft: PersonalDraftSource) async throws -> StyledPersonalDraft {
        try await withCheckedThrowingContinuation { waiting = $0 }
    }

    func personalExamples(_ settings: ReplyStyleSettings) async throws -> [String] {
        reads += 1
        if holdsExamples { await withCheckedContinuation { reading = $0 } }
        return try examples.get()
    }
}

final class PersonalDraftTests: XCTestCase {
    private static let context = #"{"accountId":"user:1","deviceId":"ios.2"}"#
    private static let contextPath = "/api/personal-assist/context"
    private static let stylePath = "/api/personal-assist/style"
    private static let createPath = "/api/personal-assist/drafts"
    private static let applyPath = "/api/personal-assist/drafts/r:1/apply-style"

    private static func style(_ id: String) -> (Int, String) {
        (200, #"{"accountId":"user:1","styleActive":true,"examples":[{"accountId":"user:1","exampleId":"\#(id)"}]}"#)
    }

    private static func makeClient() async throws -> WorkspaceClient {
        let config = URLSessionConfiguration.ephemeral
        config.protocolClasses = [DraftServer.self]
        let api = AgentFlowAPIClient(session: URLSession(configuration: config))
        let store = RemoteProfileStore(tokenStore: DraftTokens(), apiClient: api)
        let profile = RemoteHostProfile(
            id: "draft-desk", label: "Desk",
            baseURL: try XCTUnwrap(URL(string: "https://desk.tail.ts.net")), scope: .standard
        )
        try await store.saveProfile(profile, bearerToken: "tok_test")
        _ = try await store.selectProfile(id: profile.id)
        let active = await store.activeProfile()
        return WorkspaceClient(api: api, profiles: store, host: try XCTUnwrap(active))
    }

    private func failure<T>(_ operation: () async throws -> T) async -> PersonalDraftFailure? {
        do {
            _ = try await operation()
            return nil
        } catch {
            return error as? PersonalDraftFailure
        }
    }

    func testClientSendsOnlyContractBodiesAndDiscardsChangedExamples() async throws {
        let client = try await Self.makeClient()
        DraftServer.reset([
            Self.contextPath: [(200, Self.context)],
            Self.stylePath: [Self.style("e1"), Self.style("e1"), Self.style("e1"), Self.style("e2")],
            Self.createPath: [(200, #"{"requestId":"r:1","draft":"감사합니다"}"#)],
            Self.applyPath: [(200, #"{"requestId":"r:1","styledDraft":"고맙습니다"}"#)],
        ])
        let draft = try await client.createPersonalDraft(settings, key: "key", input: "감사 인사")
        XCTAssertEqual(draft.body, "감사합니다")
        let styled = try await client.applyPersonalStyle(settings, to: draft)
        XCTAssertEqual(styled, StyledPersonalDraft(body: "고맙습니다", examples: ["e1"]))
        let changed = await failure { try await client.applyPersonalStyle(settings, to: draft) }
        XCTAssertEqual(changed, .refused("style_changed"))

        let posts = DraftServer.received
        XCTAssertEqual(posts.map(\.path), [Self.createPath, Self.applyPath, Self.applyPath])
        let first = try JSONDecoder().decode([String: String].self, from: Data(posts[0].body.utf8))
        XCTAssertEqual(first, ["clientRequestId": "key", "input": "감사 인사"])
        XCTAssertEqual(posts[1].body, "{}")
    }

    func testClientDeniesAChangedDeviceBeforeSendingAndKeepsRefusalCodes() async throws {
        let client = try await Self.makeClient()
        DraftServer.reset([
            Self.contextPath: [(200, #"{"accountId":"user:1","deviceId":"ios.3"}"#)],
            Self.stylePath: [Self.style("e1")],
        ])
        let denied = await failure { try await client.applyPersonalStyle(settings, to: source()) }
        XCTAssertEqual(denied, .denied)
        XCTAssertTrue(DraftServer.received.isEmpty)

        DraftServer.reset([
            Self.contextPath: [(200, Self.context)],
            Self.stylePath: [Self.style("e1")],
            Self.applyPath: [(422, #"{"error":{"code":"style_facts_unverified"}}"#)],
        ])
        let refused = await failure { try await client.applyPersonalStyle(settings, to: source()) }
        XCTAssertEqual(refused, .refused("style_facts_unverified"))
    }

    func testFailuresSeparateAccessLossRefusalAndUnknownResults() {
        for status in [401, 403, 503] {
            XCTAssertEqual(PersonalDraftFailure(status: status, code: "draft_expired"), .denied)
        }
        XCTAssertEqual(PersonalDraftFailure(status: 400, code: "secret_detected"), .rejected)
        XCTAssertEqual(PersonalDraftFailure(status: 422, code: "style_example_too_long"), .rejected)
        XCTAssertEqual(PersonalDraftFailure(status: 409, code: "style_pending"), .refused("style_pending"))
        XCTAssertEqual(PersonalDraftFailure(status: 500, code: nil), .unconfirmed)
    }

    func testPrivateNoticesAreParsedFromRealtimeFrames() {
        let frame = Data(#"{"type":"events","events":[{"seq":1,"type":"personal_assist.style_changed","payload":{},"sessionId":null,"ts":1766000000000},{"seq":2,"type":"personal_assist.access_revoked","payload":{},"sessionId":null,"ts":1766000000000},{"seq":3,"type":"room.updated","payload":{},"ts":1766000000000}]}"#.utf8)
        XCTAssertEqual(DeskRealtimeFrameParser.parsePersonalAssistNotices(from: frame), [.styleChanged, .accessRevoked])
    }

    func testOnlyTheCurrentVersionCanBeAppliedOrRestored() {
        let styled = StyledPersonalDraft(body: "고맙습니다", examples: ["e1"])
        var state = PersonalDraftState(source())
        let first = state.version
        XCTAssertTrue(state.start(at: first))
        XCTAssertFalse(state.start(at: first))
        state.finish(at: first, .success(styled))
        let applied = state.version
        state.undo(at: first)
        XCTAssertEqual(state.body, "고맙습니다")
        state.undo(at: applied)
        XCTAssertEqual(state.body, "감사합니다")
        XCTAssertEqual(state.phase, .closed)
        XCTAssertFalse(state.start(at: state.version))

        state = PersonalDraftState(source())
        XCTAssertTrue(state.start(at: state.version))
        state.finish(at: state.version, .success(styled))
        let beforeEdit = state.version
        state.edit(at: beforeEdit, "직접 고친 글")
        state.undo(at: beforeEdit)
        state.undo(at: state.version)
        XCTAssertEqual(state.body, "직접 고친 글")
    }

    func testOnlyRetryableFailuresAllowAnotherApply() {
        for code in ["style_pending", "draft_pending", "style_unavailable"] {
            var state = PersonalDraftState(source())
            XCTAssertTrue(state.start(at: state.version))
            state.finish(at: state.version, .failure(.refused(code)))
            XCTAssertEqual(state.phase, .ready)
        }
        for code in ["style_changed", "draft_expired", "style_facts_unverified", "style_unknown"] {
            var state = PersonalDraftState(source())
            XCTAssertTrue(state.start(at: state.version))
            state.finish(at: state.version, .failure(.refused(code)))
            XCTAssertEqual(state.phase, .closed)
            XCTAssertEqual(state.body, "감사합니다")
        }
    }

    @MainActor
    private func wait(_ condition: () async -> Bool) async throws {
        for _ in 0..<200 {
            if await condition() { return }
            try await Task.sleep(for: .milliseconds(10))
        }
        XCTFail("condition was not met")
    }

    @MainActor
    private func opened(_ access: FakeAccess) async throws -> PersonalDraftEditor {
        let editor = PersonalDraftEditor()
        editor.bind(settings)
        editor.reopen(true)
        editor.type("감사 인사")
        editor.create(access, settings)
        try await wait { !editor.creating }
        return editor
    }

    @MainActor
    func testLateRepliesNeverReplaceAnEditOrAReopenedDraft() async throws {
        let access = FakeAccess()
        let editor = try await opened(access)
        let at = try XCTUnwrap(editor.state).version
        editor.apply(access, settings, at: at)
        try await wait { await access.applying }
        editor.edit(at: at, "직접 고친 글")
        await access.finishApply()
        try await Task.sleep(for: .milliseconds(50))
        XCTAssertEqual(editor.state?.body, "직접 고친 글")

        let other = try await opened(access)
        other.apply(access, settings, at: try XCTUnwrap(other.state).version)
        try await wait { await access.applying }
        other.clear()
        await access.finishApply()
        try await Task.sleep(for: .milliseconds(50))
        XCTAssertNil(other.state)
        XCTAssertFalse(other.opened)
    }

    @MainActor
    func testHiddenDraftReturnsOnlyAfterAccessIsCheckedAndDenialClearsIt() async throws {
        let access = FakeAccess()
        let editor = try await opened(access)
        editor.hide()
        XCTAssertFalse(editor.confirmed)
        editor.recheck(access, settings)
        try await wait { editor.confirmed }
        XCTAssertEqual(editor.state?.body, "감사합니다")
        await access.setExamples(.failure(.denied))
        editor.recheck(access, settings)
        try await wait { editor.denials == 1 }
        XCTAssertNil(editor.state)
        XCTAssertFalse(editor.opened)
    }

    func testTerminalRefusalSurvivesAFailedOwnerCheckButNotAnOwnerChange() async throws {
        let client = try await Self.makeClient()
        let refusal = [(422, #"{"error":{"code":"style_facts_unverified"}}"#)]
        DraftServer.reset([
            Self.contextPath: [(200, Self.context), (500, "{}")],
            Self.stylePath: [Self.style("e1")],
            Self.applyPath: refusal,
        ])
        let kept = await failure { try await client.applyPersonalStyle(settings, to: source()) }
        XCTAssertEqual(kept, .refused("style_facts_unverified"))
        XCTAssertEqual(DraftServer.received.count, 1)

        DraftServer.reset([
            Self.contextPath: [(200, Self.context), (200, #"{"accountId":"user:1","deviceId":"ios.3"}"#)],
            Self.stylePath: [Self.style("e1")],
            Self.applyPath: refusal,
        ])
        let denied = await failure { try await client.applyPersonalStyle(settings, to: source()) }
        XCTAssertEqual(denied, .denied)
    }

    func testDotPathIdsAreRejectedBeforeAnyApplyRequest() async throws {
        let client = try await Self.makeClient()
        for id in [".", ".."] {
            DraftServer.reset([
                Self.contextPath: [(200, Self.context)],
                Self.stylePath: [Self.style("e1")],
                Self.createPath: [(200, #"{"requestId":"\#(id)","draft":"감사합니다"}"#)],
            ])
            let applied = await failure { try await client.applyPersonalStyle(settings, to: source(id)) }
            XCTAssertEqual(applied, .invalidReply)
            XCTAssertTrue(DraftServer.received.isEmpty)
            let created = await failure { try await client.createPersonalDraft(settings, key: "key", input: "감사 인사") }
            XCTAssertEqual(created, .invalidReply)
        }
        XCTAssertTrue(ReplyStyleContext.validPathId("r.1"))
    }

    @MainActor
    func testCancellationDuringTheAccessCheckNeverSendsApply() async throws {
        let client = try await Self.makeClient()
        let interruptions: [@MainActor (PersonalDraftEditor, PersonalDraftVersion) -> Void] = [
            { $0.edit(at: $1, "직접 고친 글") },
            { editor, _ in editor.examplesChanged() },
            { editor, _ in editor.beginExamplesChange() },
            { editor, _ in editor.cancelApply() },
            { editor, _ in editor.suspend() },
            { editor, _ in editor.clear() },
        ]
        for interrupt in interruptions {
            let editor = try await opened(FakeAccess())
            let at = try XCTUnwrap(editor.state).version
            DraftServer.reset([
                Self.contextPath: [(200, Self.context)],
                Self.stylePath: [Self.style("e1")],
                Self.applyPath: [(200, #"{"requestId":"r:1","styledDraft":"고맙습니다"}"#)],
            ], holding: Self.contextPath)
            editor.apply(client, settings, at: at)
            try await wait { DraftServer.holding }
            interrupt(editor, at)
            DraftServer.release()
            try await Task.sleep(for: .milliseconds(100))
            XCTAssertTrue(DraftServer.received.isEmpty)
            XCTAssertNotEqual(editor.state?.phase, .pending)
            XCTAssertNotEqual(editor.state?.body, "고맙습니다")
        }
    }

    @MainActor
    func testApplyWaitsUntilAnExampleChangeEnds() async throws {
        let access = FakeAccess()
        let editor = try await opened(access)
        let at = try XCTUnwrap(editor.state).version
        editor.beginExamplesChange()
        editor.apply(access, settings, at: at)
        XCTAssertEqual(editor.state?.phase, .ready)
        editor.endExamplesChange()
        editor.apply(access, settings, at: at)
        XCTAssertEqual(editor.state?.phase, .pending)
        try await wait { await access.applying }
        await access.finishApply()
        try await wait { editor.state?.phase == .applied }
    }

    @MainActor
    func testDelayedEditsCannotOverwriteUndoOrRevocation() async throws {
        for revoked in [false, true] {
            let access = FakeAccess()
            let editor = try await opened(access)
            let first = try XCTUnwrap(editor.state).version
            editor.apply(access, settings, at: first)
            try await wait { await access.applying }
            await access.finishApply()
            try await wait { editor.state?.phase == .applied }
            let applied = try XCTUnwrap(editor.state).version
            editor.edit(at: first, "늦은 입력")
            XCTAssertEqual(editor.state?.body, "고맙습니다")
            if revoked { editor.examplesChanged() } else { editor.undo(at: applied) }
            editor.edit(at: applied, "늦은 입력")
            XCTAssertEqual(editor.state?.body, "감사합니다")
            editor.clear()
            editor.edit(at: applied, "늦은 입력")
            XCTAssertNil(editor.state)
        }
    }

    @MainActor
    func testRapidTypingFromOneRenderedVersionKeepsEveryEdit() async throws {
        let access = FakeAccess()
        let editor = try await opened(access)
        let rendered = try XCTUnwrap(editor.state).version
        for text in ["감", "감사", "감사해", "감사해요"] {
            editor.edit(at: rendered, text)
            XCTAssertEqual(editor.state?.body, text)
        }
        let next = try XCTUnwrap(editor.state).version
        editor.edit(at: next, "감사해요!")
        editor.edit(at: next, "감사해요!!")
        XCTAssertEqual(editor.state?.body, "감사해요!!")
        XCTAssertEqual(editor.state?.phase, .closed)
    }

    func testAnEditFromANewerRenderedVersionRejectsOlderOnes() {
        var state = PersonalDraftState(source())
        let first = state.version
        XCTAssertTrue(state.edit(at: first, "첫째"))
        let second = state.version
        XCTAssertTrue(state.edit(at: second, "둘째"))
        XCTAssertFalse(state.edit(at: first, "늦은 입력"))
        XCTAssertEqual(state.body, "둘째")
        XCTAssertTrue(state.edit(at: second, "둘째 이어쓰기"))
        XCTAssertFalse(state.edit(at: first, "늦은 입력"))
        XCTAssertTrue(state.edit(at: state.version, "셋째"))
        XCTAssertFalse(state.edit(at: second, "늦은 입력"))
        XCTAssertEqual(state.body, "셋째")
    }

    @MainActor
    func testReconnectHidesAnOpenEditorUntilTheCheckSucceeds() async throws {
        for drafted in [false, true] {
            let access = FakeAccess()
            let editor: PersonalDraftEditor
            if drafted {
                editor = try await opened(access)
            } else {
                editor = PersonalDraftEditor()
                editor.bind(settings)
                editor.reopen(true)
                editor.type("감사 인사")
            }
            XCTAssertTrue(editor.confirmed)
            await access.setExamples(.failure(.unconfirmed))
            editor.refresh(access, settings) { XCTFail("an open editor must recheck") }
            XCTAssertFalse(editor.confirmed)
            try await wait { editor.recheckFailed }
            XCTAssertFalse(editor.confirmed)

            await access.setExamples(.success(["e1"]))
            editor.recheck(access, settings)
            XCTAssertFalse(editor.recheckFailed)
            try await wait { editor.confirmed }
            XCTAssertEqual(editor.input, drafted ? "" : "감사 인사")
            XCTAssertEqual(editor.state?.body, drafted ? "감사합니다" : nil)

            await access.setExamples(.failure(.denied))
            editor.refresh(access, settings) { XCTFail("an open editor must recheck") }
            XCTAssertFalse(editor.confirmed)
            try await wait { editor.denials == 1 }
            XCTAssertFalse(editor.opened)
            XCTAssertNil(editor.state)
            XCTAssertEqual(editor.input, "")
        }
    }

    @MainActor
    func testReconnectDuringCreationKeepsTheLateDraftHiddenUntilChecked() async throws {
        let access = FakeAccess()
        await access.holdCreation()
        await access.setExamples(.failure(.unconfirmed))
        let editor = PersonalDraftEditor()
        editor.bind(settings)
        editor.reopen(true)
        editor.type("감사 인사")
        editor.create(access, settings)
        try await wait { await access.creating }
        editor.refresh(access, settings) { XCTFail("an open editor must recheck") }
        XCTAssertFalse(editor.confirmed)
        await access.releaseCreation()
        try await wait { editor.recheckFailed }
        XCTAssertEqual(editor.state?.body, "감사합니다")
        XCTAssertFalse(editor.confirmed)
        await access.setExamples(.success(["e1"]))
        editor.recheck(access, settings)
        try await wait { editor.confirmed }
        let keys = await access.requestKeys
        XCTAssertEqual(keys.count, 1)
    }

    @MainActor
    func testAnExampleChangeNeverStopsACreationOrARecheck() async throws {
        let access = FakeAccess()
        await access.holdCreation()
        let editor = PersonalDraftEditor()
        editor.bind(settings)
        editor.reopen(true)
        editor.type("감사 인사")
        editor.create(access, settings)
        try await wait { await access.creating }
        editor.beginExamplesChange()
        editor.cancelApply()
        editor.examplesChanged()
        XCTAssertTrue(editor.creating)
        await access.releaseCreation()
        try await wait { !editor.creating }
        XCTAssertEqual(editor.state?.body, "감사합니다")
        XCTAssertEqual(editor.state?.phase, .ready)
        XCTAssertNil(editor.requestNotice)
        editor.endExamplesChange()

        await access.holdExamples()
        editor.recheck(access, settings)
        try await wait { await access.readingExamples }
        editor.beginExamplesChange()
        editor.cancelApply()
        editor.examplesChanged()
        XCTAssertFalse(editor.confirmed)
        await access.releaseExamples()
        try await wait { editor.confirmed }
        editor.endExamplesChange()
        XCTAssertEqual(editor.state?.body, "감사합니다")
        let keys = await access.requestKeys
        let reads = await access.reads
        XCTAssertEqual(keys.count, 1)
        XCTAssertEqual(reads, 1)
    }

    @MainActor
    func testHidingACreationRecoversWithoutCreatingAgainUntilAsked() async throws {
        for (background, rechecking) in [(false, false), (false, true), (true, false), (true, true)] {
            let access = FakeAccess()
            await access.holdCreation()
            let editor = PersonalDraftEditor()
            editor.bind(settings)
            editor.reopen(true)
            editor.type("감사 인사")
            editor.create(access, settings)
            try await wait { await access.creating }
            if rechecking {
                editor.refresh(access, settings) { XCTFail("an open editor must recheck") }
            }
            if background { editor.suspend() } else { editor.hide() }
            XCTAssertFalse(editor.creating)
            XCTAssertFalse(editor.confirmed)
            XCTAssertEqual(editor.requestNotice, PersonalDraftEditor.unconfirmedRequest)

            await access.releaseCreation()
            try await Task.sleep(for: .milliseconds(50))
            XCTAssertNil(editor.state)
            let hiddenReads = await access.reads
            XCTAssertEqual(hiddenReads, 0)

            XCTAssertEqual(editor.resume(), background)
            await access.setExamples(.failure(.unconfirmed))
            editor.refresh(access, settings) { XCTFail("an open editor must recheck") }
            try await wait { editor.recheckFailed }
            XCTAssertFalse(editor.confirmed)
            await access.setExamples(.success(["e1"]))
            editor.recheck(access, settings)
            try await wait { editor.confirmed }
            XCTAssertFalse(editor.recheckFailed)
            XCTAssertFalse(editor.creating)
            XCTAssertNil(editor.state)
            XCTAssertEqual(editor.input, "감사 인사")
            let recovered = await access.requestKeys
            XCTAssertEqual(recovered.count, 1)

            editor.create(access, settings)
            try await wait { editor.state != nil }
            XCTAssertFalse(editor.creating)
            XCTAssertEqual(editor.state?.body, "감사합니다")
            let retried = await access.requestKeys
            XCTAssertEqual(retried, [recovered[0], recovered[0]])
        }
    }

    @MainActor
    func testReconnectCheckStillRunsWhenAnApplyIsInterrupted() async throws {
        let interruptions: [@MainActor (PersonalDraftEditor, PersonalDraftVersion) -> Void] = [
            { $0.edit(at: $1, "직접 고친 글") },
            { editor, _ in editor.examplesChanged() },
            { editor, _ in editor.beginExamplesChange() },
        ]
        for interrupt in interruptions {
            let access = FakeAccess()
            let editor = try await opened(access)
            let at = try XCTUnwrap(editor.state).version
            editor.apply(access, settings, at: at)
            try await wait { await access.applying }
            editor.refresh(access, settings) { XCTFail("an open editor must recheck") }
            XCTAssertFalse(editor.confirmed)
            interrupt(editor, at)
            XCTAssertFalse(editor.confirmed)
            try await wait { editor.confirmed }
            await access.finishApply()
            try await Task.sleep(for: .milliseconds(50))
            XCTAssertNotEqual(editor.state?.body, "고맙습니다")
        }
    }

    @MainActor
    func testAnOlderCheckCannotUncoverTheDraftWhileALoadIsQueued() async throws {
        let access = FakeAccess()
        let editor = try await opened(access)
        await access.holdExamples()
        editor.recheck(access, settings)
        try await wait { await access.readingExamples }
        XCTAssertFalse(editor.admitLoad(busy: true))
        var loads = 0
        editor.refresh(access, settings) { loads += 1 }
        XCTAssertEqual(loads, 1)
        await access.releaseExamples()
        try await Task.sleep(for: .milliseconds(50))
        XCTAssertFalse(editor.confirmed)
        editor.recheck(access, settings)
        try await wait { editor.confirmed }
        XCTAssertEqual(editor.state?.body, "감사합니다")
    }

    @MainActor
    func testQueuedLoadsWaitForTheForeground() async throws {
        let access = FakeAccess()
        let editor = try await opened(access)
        var loads = 0
        let load: () -> Void = {
            if editor.admitLoad(busy: false) { loads += 1 }
        }
        XCTAssertFalse(editor.admitLoad(busy: true))
        XCTAssertTrue(editor.loadQueued)
        load()
        XCTAssertEqual(loads, 1)
        XCTAssertFalse(editor.loadQueued)

        XCTAssertFalse(editor.admitLoad(busy: true))
        editor.suspend()
        load()
        XCTAssertEqual(loads, 1)
        XCTAssertTrue(editor.loadQueued)
        XCTAssertTrue(editor.resume())
        editor.refresh(access, settings) { load() }
        XCTAssertEqual(loads, 2)
        XCTAssertFalse(editor.loadQueued)
        XCTAssertFalse(editor.confirmed)
        editor.recheck(access, settings)
        try await wait { editor.confirmed }

        editor.suspend()
        load()
        editor.dropQueuedLoad()
        XCTAssertTrue(editor.resume())
        editor.refresh(access, settings) { load() }
        XCTAssertEqual(loads, 2)
        try await wait { editor.confirmed }
    }

    @MainActor
    func testHiddenDraftStaysHiddenUntilARecheckSucceeds() async throws {
        let access = FakeAccess()
        let editor = try await opened(access)
        editor.hide()
        await access.setExamples(.failure(.unconfirmed))
        editor.recheck(access, settings)
        try await wait { editor.recheckFailed }
        XCTAssertFalse(editor.confirmed)
        XCTAssertEqual(editor.state?.body, "감사합니다")
        await access.setExamples(.success(["e1"]))
        editor.recheck(access, settings)
        try await wait { editor.confirmed }
        XCTAssertFalse(editor.recheckFailed)
    }

    @MainActor
    func testRefreshLoadsWithoutASessionOrAnOpenEditor() async throws {
        let access = FakeAccess()
        let editor = PersonalDraftEditor()
        var loads = 0
        XCTAssertFalse(editor.resume())
        editor.refresh(access, nil) { loads += 1 }
        editor.refresh(access, settings) { loads += 1 }
        XCTAssertEqual(loads, 2)
        editor.reopen(true)
        editor.refresh(access, nil) { loads += 1 }
        XCTAssertEqual(loads, 3)
        editor.suspend()
        editor.refresh(access, nil) { loads += 1 }
        XCTAssertEqual(loads, 3)
        XCTAssertTrue(editor.resume())
        XCTAssertFalse(editor.resume())
        editor.refresh(access, nil) { loads += 1 }
        XCTAssertEqual(loads, 4)
        XCTAssertFalse(editor.confirmed)
        let reads = await access.reads
        XCTAssertEqual(reads, 0)
    }

    @MainActor
    func testOpenEditorWithoutADraftStaysHiddenUntilAccessIsConfirmed() async throws {
        let access = FakeAccess()
        let editor = PersonalDraftEditor()
        var loads = 0
        editor.bind(settings)
        editor.reopen(true)
        editor.type("감사 인사")
        editor.suspend()
        XCTAssertFalse(editor.confirmed)
        editor.resume()
        await access.setExamples(.failure(.unconfirmed))
        editor.refresh(access, settings) { loads += 1 }
        try await wait { editor.recheckFailed }
        XCTAssertFalse(editor.confirmed)
        editor.create(access, settings)
        XCTAssertFalse(editor.creating)
        await access.setExamples(.success([]))
        editor.refresh(access, settings) { loads += 1 }
        try await wait { editor.confirmed }
        XCTAssertNil(editor.state)
        XCTAssertEqual(editor.input, "감사 인사")
        await access.setExamples(.failure(.denied))
        editor.refresh(access, settings) { loads += 1 }
        try await wait { editor.denials == 1 }
        XCTAssertFalse(editor.opened)
        XCTAssertEqual(editor.input, "")
        XCTAssertEqual(loads, 0)
        let keys = await access.requestKeys
        XCTAssertTrue(keys.isEmpty)
    }

    @MainActor
    func testReconnectRefreshNeverPostsOrInterruptsAnApply() async throws {
        let client = try await Self.makeClient()
        DraftServer.reset([
            Self.contextPath: [(200, Self.context)],
            Self.stylePath: [Self.style("e1")],
        ])
        let editor = PersonalDraftEditor()
        editor.bind(settings)
        editor.reopen(true)
        editor.hide()
        editor.refresh(client, settings) { XCTFail("an open editor must recheck") }
        try await wait { editor.confirmed }
        XCTAssertTrue(DraftServer.received.isEmpty)

        let access = FakeAccess()
        let applying = try await opened(access)
        applying.apply(access, settings, at: try XCTUnwrap(applying.state).version)
        try await wait { await access.applying }
        applying.refresh(access, settings) { XCTFail("an open editor must recheck") }
        XCTAssertEqual(applying.state?.phase, .pending)
        XCTAssertFalse(applying.confirmed)
        let before = await access.reads
        XCTAssertEqual(before, 0)
        await access.finishApply()
        try await wait { applying.confirmed }
        XCTAssertEqual(applying.state?.phase, .applied)
        XCTAssertEqual(applying.state?.body, "고맙습니다")
        let after = await access.reads
        XCTAssertEqual(after, 1)
    }

    @MainActor
    func testBackgroundInvalidatesARunningRecheckAndBlocksNewOnes() async throws {
        let access = FakeAccess()
        let editor = try await opened(access)
        editor.hide()
        await access.holdExamples()
        editor.recheck(access, settings)
        try await wait { await access.readingExamples }
        editor.suspend()
        await access.releaseExamples()
        editor.recheck(access, settings)
        try await Task.sleep(for: .milliseconds(50))
        XCTAssertFalse(editor.confirmed)
        let reads = await access.reads
        XCTAssertEqual(reads, 1)
        editor.resume()
        editor.recheck(access, settings)
        try await wait { editor.confirmed }
    }

    @MainActor
    func testOnlyASettingsUpdateChangesTheOwnerAndStaleActionsAreIgnored() async throws {
        for changed in [
            ReplyStyleContext(accountId: "user:2", deviceId: "ios.2"),
            ReplyStyleContext(accountId: "user:1", deviceId: "ios.3"),
        ] {
            let other = ReplyStyleSettings(identity: changed, count: 1)
            let operations: [@MainActor (PersonalDraftEditor, FakeAccess, PersonalDraftVersion) -> Void] = [
                { editor, access, at in editor.apply(access, other, at: at) },
                { editor, access, _ in editor.recheck(access, other) },
                { editor, access, _ in editor.refresh(access, other) {} },
                { editor, access, _ in editor.create(access, other) },
            ]
            for operation in operations {
                let access = FakeAccess()
                let editor = try await opened(access)
                operation(editor, access, try XCTUnwrap(editor.state).version)
                XCTAssertEqual(editor.state?.body, "감사합니다")
                XCTAssertEqual(editor.state?.phase, .ready)
                XCTAssertTrue(editor.confirmed)
                try await Task.sleep(for: .milliseconds(20))
                let applying = await access.applying
                let reads = await access.reads
                let keys = await access.requestKeys
                XCTAssertFalse(applying)
                XCTAssertEqual(reads, 0)
                XCTAssertEqual(keys.count, 1)
                XCTAssertFalse(editor.bind(settings))
            }

            let access = FakeAccess()
            let editor = try await opened(access)
            XCTAssertTrue(editor.bind(other))
            XCTAssertNil(editor.state)
            XCTAssertFalse(editor.opened)
            editor.reopen(true)
            editor.type("새 계정의 글")
            editor.create(access, settings)
            editor.recheck(access, settings)
            XCTAssertFalse(editor.creating)
            XCTAssertTrue(editor.opened)
            XCTAssertTrue(editor.confirmed)
            XCTAssertEqual(editor.input, "새 계정의 글")
            XCTAssertFalse(editor.bind(other))
            editor.create(access, other)
            XCTAssertTrue(editor.creating)
        }
    }

    @MainActor
    func testUnconfirmedCreationRetriesWithTheSameKey() async throws {
        let access = FakeAccess(.failure(.unconfirmed))
        let editor = try await opened(access)
        XCTAssertEqual(editor.input, "감사 인사")
        XCTAssertEqual(editor.requestNotice, PersonalDraftEditor.unconfirmedRequest)
        editor.create(access, settings)
        try await wait { !editor.creating }
        editor.type("다른 요청")
        editor.create(access, settings)
        try await wait { !editor.creating }
        let keys = await access.requestKeys
        XCTAssertEqual(keys.count, 3)
        XCTAssertEqual(keys[0], keys[1])
        XCTAssertNotEqual(keys[1], keys[2])
    }
}
