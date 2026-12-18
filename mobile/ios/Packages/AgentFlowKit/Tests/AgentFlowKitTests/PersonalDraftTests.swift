@testable import AgentFlowData
@testable import AgentFlowDomain
@testable import AgentFlowFeatures
import Foundation
import XCTest

private final class DraftServer: URLProtocol, @unchecked Sendable {
    private static let lock = NSLock()
    nonisolated(unsafe) private static var replies: [String: [(Int, String)]] = [:]
    nonisolated(unsafe) private static var posts: [(path: String, body: String)] = []

    static func reset(_ next: [String: [(Int, String)]]) {
        lock.withLock {
            replies = next
            posts = []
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
    override func stopLoading() {}

    override func startLoading() {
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

    func setExamples(_ next: Result<[String], PersonalDraftFailure>) { examples = next }

    func finishApply() {
        waiting?.resume(returning: StyledPersonalDraft(body: "고맙습니다", examples: ["e1"]))
        waiting = nil
    }

    func createPersonalDraft(_ settings: ReplyStyleSettings, key: String, input: String) async throws -> PersonalDraftSource {
        keys.append(key)
        return try created.get()
    }

    func applyPersonalStyle(_ settings: ReplyStyleSettings, to draft: PersonalDraftSource) async throws -> StyledPersonalDraft {
        try await withCheckedThrowingContinuation { waiting = $0 }
    }

    func personalExamples(_ settings: ReplyStyleSettings) async throws -> [String] { try examples.get() }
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

    private func makeClient() async throws -> WorkspaceClient {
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
        let client = try await makeClient()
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
        let client = try await makeClient()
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
        state.edit("직접 고친 글")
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
        editor.edit(at.source, "직접 고친 글")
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
