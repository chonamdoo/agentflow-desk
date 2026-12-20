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
    nonisolated(unsafe) private static var passesBeforeHold = 0
    nonisolated(unsafe) private static var held: DraftServer?

    static func reset(_ next: [String: [(Int, String)]], holding path: String? = nil, after passes: Int = 0) {
        lock.withLock {
            replies = next
            posts = []
            heldPath = path
            passesBeforeHold = passes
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
            guard passesBeforeHold == 0 else {
                passesBeforeHold -= 1
                return false
            }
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

private struct ClientApplyAccess: PersonalDraftAccess {
    let client: WorkspaceClient
    var creates = false

    func replyStyle(_ action: ReplyStyleAction) async throws -> ReplyStyleSettings {
        if case .load = action { return settings }
        return try await client.replyStyle(action)
    }

    func personalExamples(_ settings: ReplyStyleSettings) async throws -> [String] { ["e1"] }

    func createPersonalDraft(
        _ settings: ReplyStyleSettings, key: String, input: String, permit: PersonalSendPermit
    ) async throws -> PersonalDraftSource {
        guard creates else { return source() }
        return try await client.createPersonalDraft(settings, key: key, input: input, permit: permit)
    }

    func applyPersonalStyle(
        _ settings: ReplyStyleSettings, to draft: PersonalDraftSource, permit: PersonalSendPermit
    ) async throws -> StyledPersonalDraft {
        try await client.applyPersonalStyle(settings, to: draft, permit: permit)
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
        let draft = try await client.createPersonalDraft(settings, key: "key", input: "감사 인사", permit: PersonalSendPermit())
        XCTAssertEqual(draft.body, "감사합니다")
        let styled = try await client.applyPersonalStyle(settings, to: draft, permit: PersonalSendPermit())
        XCTAssertEqual(styled, StyledPersonalDraft(body: "고맙습니다", examples: ["e1"]))
        let changed = await failure { try await client.applyPersonalStyle(settings, to: draft, permit: PersonalSendPermit()) }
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
        let denied = await failure { try await client.applyPersonalStyle(settings, to: source(), permit: PersonalSendPermit()) }
        XCTAssertEqual(denied, .denied)
        XCTAssertTrue(DraftServer.received.isEmpty)

        DraftServer.reset([
            Self.contextPath: [(200, Self.context)],
            Self.stylePath: [Self.style("e1")],
            Self.applyPath: [(422, #"{"error":{"code":"style_facts_unverified"}}"#)],
        ])
        let refused = await failure { try await client.applyPersonalStyle(settings, to: source(), permit: PersonalSendPermit()) }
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
        let frame = Data(#"{"type":"events","events":[{"seq":0,"type":"personal_assist.capability_changed","payload":{},"sessionId":null,"ts":1766000000000},{"seq":1,"type":"personal_assist.style_changed","payload":{},"sessionId":null,"ts":1766000000000},{"seq":2,"type":"personal_assist.access_revoked","payload":{},"sessionId":null,"ts":1766000000000},{"seq":3,"type":"room.updated","payload":{},"ts":1766000000000}]}"#.utf8)
        XCTAssertEqual(
            DeskRealtimeFrameParser.parsePersonalAssistNotices(from: frame),
            [.capabilityChanged, .styleChanged, .accessRevoked]
        )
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
        XCTAssertFalse(state.edit(at: first, "늦은 입력"))
        state.undo(at: applied)
        XCTAssertEqual(state.body, "감사합니다")
        XCTAssertEqual(state.phase, .closed)
        XCTAssertFalse(state.edit(at: applied, "늦은 입력"))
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

    func testTerminalRefusalSurvivesAFailedOwnerCheckButNotAnOwnerChange() async throws {
        let client = try await Self.makeClient()
        let refusal = [(422, #"{"error":{"code":"style_facts_unverified"}}"#)]
        DraftServer.reset([
            Self.contextPath: [(200, Self.context), (500, "{}")],
            Self.stylePath: [Self.style("e1")],
            Self.applyPath: refusal,
        ])
        let kept = await failure { try await client.applyPersonalStyle(settings, to: source(), permit: PersonalSendPermit()) }
        XCTAssertEqual(kept, .refused("style_facts_unverified"))
        XCTAssertEqual(DraftServer.received.count, 1)

        DraftServer.reset([
            Self.contextPath: [(200, Self.context), (200, #"{"accountId":"user:1","deviceId":"ios.3"}"#)],
            Self.stylePath: [Self.style("e1")],
            Self.applyPath: refusal,
        ])
        let denied = await failure { try await client.applyPersonalStyle(settings, to: source(), permit: PersonalSendPermit()) }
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
            let applied = await failure { try await client.applyPersonalStyle(settings, to: source(id), permit: PersonalSendPermit()) }
            XCTAssertEqual(applied, .invalidReply)
            XCTAssertTrue(DraftServer.received.isEmpty)
            let created = await failure { try await client.createPersonalDraft(settings, key: "key", input: "감사 인사", permit: PersonalSendPermit()) }
            XCTAssertEqual(created, .invalidReply)
        }
        XCTAssertTrue(ReplyStyleContext.validPathId("r.1"))
    }

    @MainActor
    private func finishWork(_ authority: PersonalAssistAuthority) async {
        while let task = authority.task { await task.value }
    }

    @MainActor
    func testCancellationDuringTheAccessCheckNeverSendsApply() async throws {
        let access = ClientApplyAccess(client: try await Self.makeClient())
        let interruptions: [(@MainActor (PersonalAssistAuthority, PersonalAssistGrant, PersonalDraftVersion) -> Void)?] = [
            nil,
            { $0.edit("직접 고친 글", as: $1, at: $2) },
            { authority, _, _ in authority.stylesChanged() },
            { authority, _, _ in
                guard let operation = authority.applyOperation else { return XCTFail("apply is not running") }
                authority.cancelApply(operation)
            },
            { authority, _, _ in authority.refresh() },
            { authority, _, _ in authority.suspend() },
            { authority, _, _ in authority.revokeAccess() },
            { authority, _, _ in authority.handle(.capabilityChanged) },
            { authority, _, _ in authority.handle(.disconnected) },
        ]
        for interrupt in interruptions {
            let authority = PersonalAssistAuthority()
            authority.attach(access, suspended: false)
            await finishWork(authority)
            let grant = try XCTUnwrap(authority.grant)
            authority.open(grant)
            authority.type("감사 인사", as: grant)
            authority.create(grant)
            await finishWork(authority)
            let at = try XCTUnwrap(authority.editor.state).version
            DraftServer.reset([
                Self.contextPath: [(200, Self.context)],
                Self.stylePath: [Self.style("e1")],
                Self.applyPath: [(200, #"{"requestId":"r:1","styledDraft":"고맙습니다"}"#)],
            ], holding: Self.contextPath)
            authority.apply(grant, at: at)
            let task = try XCTUnwrap(authority.task)
            for _ in 0..<500 where !DraftServer.holding { try await Task.sleep(for: .milliseconds(10)) }
            XCTAssertTrue(DraftServer.holding)
            interrupt?(authority, grant, at)
            DraftServer.release()
            await task.value
            await finishWork(authority)
            XCTAssertNotEqual(authority.editor.state?.phase, .pending)
            if interrupt == nil {
                XCTAssertEqual(DraftServer.received.map(\.path), [Self.applyPath])
                XCTAssertEqual(authority.editor.state?.body, "고맙습니다")
            } else {
                XCTAssertTrue(DraftServer.received.isEmpty)
                XCTAssertNotEqual(authority.editor.state?.body, "고맙습니다")
            }
        }
    }

    private static func writeReplies() -> [String: [(Int, String)]] {
        [
            "/api/snapshot": [(
                200, #"{"capabilities":{"schema":1,"items":{"personal_assist.reply_style":{"state":"available"}}}}"#
            )],
            contextPath: [(200, context)],
            stylePath: [style("e1")],
            createPath: [(200, #"{"requestId":"r:1","draft":"감사합니다"}"#)],
            applyPath: [(200, #"{"requestId":"r:1","styledDraft":"고맙습니다"}"#)],
            stylePath + "/examples": [(201, #"{"example":{"accountId":"user:1","exampleId":"e1"}}"#)],
            stylePath + "/revoke": [(200, #"{"revoked":true}"#)],
        ]
    }

    @MainActor
    func testRefreshOrBackgroundDuringTheAccessCheckNeverSendsAChange() async throws {
        let access = ClientApplyAccess(client: try await Self.makeClient(), creates: true)
        let paths = [Self.createPath, Self.stylePath + "/examples", Self.stylePath + "/revoke"]
        let interruptions: [(@MainActor (PersonalAssistAuthority) -> Void)?] = [
            nil, { $0.refresh() }, { $0.suspend() },
        ]
        for path in paths {
            for interrupt in interruptions {
                let authority = PersonalAssistAuthority()
                authority.attach(access, suspended: false)
                await finishWork(authority)
                let grant = try XCTUnwrap(authority.grant)
                authority.open(grant)
                authority.type("감사 인사", as: grant)
                authority.typeExample("예문", as: grant)
                DraftServer.reset(Self.writeReplies(), holding: Self.contextPath)
                switch path {
                case Self.createPath: authority.create(grant)
                case Self.stylePath + "/examples": authority.save(grant)
                default: authority.revokeExamples(grant)
                }
                let task = try XCTUnwrap(authority.task)
                for _ in 0..<500 where !DraftServer.holding { try await Task.sleep(for: .milliseconds(10)) }
                XCTAssertTrue(DraftServer.holding)
                interrupt?(authority)
                DraftServer.release()
                await task.value
                await finishWork(authority)
                XCTAssertEqual(DraftServer.received.map(\.path), interrupt == nil ? [path] : [])
                if interrupt != nil {
                    XCTAssertEqual(authority.editor.input, "감사 인사")
                    XCTAssertEqual(authority.exampleText, "예문")
                }
            }
        }
    }

    func testAWithdrawnPermitStopsEveryPostAfterTheAccessCheck() async throws {
        let client = try await Self.makeClient()
        let operations: [(PersonalSendPermit) async throws -> Void] = [
            { _ = try await client.createPersonalDraft(settings, key: "key", input: "감사 인사", permit: $0) },
            { _ = try await client.applyPersonalStyle(settings, to: source(), permit: $0) },
            { _ = try await client.replyStyle(.save(settings, "예문", $0)) },
            { _ = try await client.replyStyle(.revoke(settings, $0)) },
        ]
        for operation in operations {
            DraftServer.reset(Self.writeReplies())
            let permit = PersonalSendPermit()
            XCTAssertTrue(permit.withdraw())
            do {
                try await operation(permit)
                XCTFail("withdrawn permit was accepted")
            } catch {
                XCTAssertTrue(error is CancellationError)
            }
            XCTAssertTrue(DraftServer.received.isEmpty)

            let sent = PersonalSendPermit()
            try await operation(sent)
            XCTAssertFalse(sent.withdraw())
            XCTAssertEqual(DraftServer.received.count, 1)
        }
    }

    func testChangedExamplesSurviveAFailedFinalCheckButNotAccessLoss() async throws {
        let client = try await Self.makeClient()
        let finals: [((Int, String), PersonalDraftFailure)] = [
            ((500, "{}"), .refused("style_changed")),
            ((200, "broken"), .refused("style_changed")),
            ((403, "{}"), .denied),
            ((200, #"{"accountId":"user:1","deviceId":"ios.3"}"#), .denied),
        ]
        for (last, expected) in finals {
            var replies = Self.writeReplies()
            replies[Self.contextPath] = [(200, Self.context), last]
            replies[Self.stylePath] = [Self.style("e1"), Self.style("e2")]
            DraftServer.reset(replies)
            let result = await failure {
                try await client.applyPersonalStyle(settings, to: source(), permit: PersonalSendPermit())
            }
            XCTAssertEqual(result, expected)
            XCTAssertEqual(DraftServer.received.count, 1)
        }
    }

    private static let otherDevice = (200, #"{"accountId":"user:1","deviceId":"ios.3"}"#)
    private static let missingExampleId = (
        200, #"{"accountId":"user:1","styleActive":true,"examples":[{"accountId":"user:1"}]}"#
    )

    func testStyleFailuresBeforeApplyRecheckTheOwnerAndNeverPost() async throws {
        let client = try await Self.makeClient()
        let operations: [() async throws -> Void] = [
            { _ = try await client.personalExamples(settings) },
            { _ = try await client.applyPersonalStyle(settings, to: source(), permit: PersonalSendPermit()) },
        ]
        let failures: [((Int, String), PersonalDraftFailure)] = [
            ((400, "{}"), .rejected),
            ((422, "{}"), .rejected),
            ((500, "{}"), .unconfirmed),
            ((200, "broken"), .unconfirmed),
            (Self.missingExampleId, .invalidReply),
            ((403, "{}"), .denied),
        ]
        for operation in operations {
            for (reply, kept) in failures {
                let owners: [((Int, String), PersonalDraftFailure)] = [
                    ((200, Self.context), kept), ((500, "{}"), kept),
                    ((403, "{}"), .denied), (Self.otherDevice, .denied),
                ]
                for (owner, expected) in owners {
                    var replies = Self.writeReplies()
                    replies[Self.contextPath] = [owner]
                    replies[Self.stylePath] = [reply]
                    DraftServer.reset(replies)
                    let result = await failure(operation)
                    XCTAssertEqual(result, expected, "style \(reply), owner \(owner)")
                    XCTAssertTrue(DraftServer.received.isEmpty)
                }
            }
        }
    }

    func testStyleFailuresAfterApplyStayUnconfirmedUnlessAccessIsLost() async throws {
        let client = try await Self.makeClient()
        let failures: [((Int, String), PersonalDraftFailure)] = [
            ((400, "{}"), .unconfirmed),
            ((422, #"{"error":{"code":"style_facts_unverified"}}"#), .unconfirmed),
            ((409, #"{"error":{"code":"style_unavailable"}}"#), .unconfirmed),
            ((500, "{}"), .unconfirmed),
            ((200, "broken"), .unconfirmed),
            (Self.missingExampleId, .unconfirmed),
            ((401, "{}"), .denied),
            ((403, "{}"), .denied),
        ]
        for (reply, kept) in failures {
            let owners: [((Int, String), PersonalDraftFailure)] = [
                ((200, Self.context), kept), ((500, "{}"), kept), ((200, "broken"), kept),
                ((403, "{}"), .denied), (Self.otherDevice, .denied),
            ]
            for (owner, expected) in owners {
                var replies = Self.writeReplies()
                replies[Self.contextPath] = [(200, Self.context), owner]
                replies[Self.stylePath] = [Self.style("e1"), reply]
                DraftServer.reset(replies)
                let result = await failure {
                    try await client.applyPersonalStyle(settings, to: source(), permit: PersonalSendPermit())
                }
                XCTAssertEqual(result, expected, "style \(reply), owner \(owner)")
                XCTAssertEqual(DraftServer.received.map(\.path), [Self.applyPath])
            }
        }
    }

    func testUnreadablePostRepliesRecheckTheOwnerAndAreNeverApplied() async throws {
        let client = try await Self.makeClient()
        let operations: [(String, () async throws -> Void)] = [
            (Self.createPath, {
                _ = try await client.createPersonalDraft(
                    settings, key: "key", input: "감사 인사", permit: PersonalSendPermit()
                )
            }),
            (Self.applyPath, {
                _ = try await client.applyPersonalStyle(settings, to: source(), permit: PersonalSendPermit())
            }),
        ]
        let owners: [((Int, String), PersonalDraftFailure)] = [
            ((200, Self.context), .unconfirmed), ((500, "{}"), .unconfirmed),
            ((403, "{}"), .denied), (Self.otherDevice, .denied),
        ]
        for (path, operation) in operations {
            for (owner, expected) in owners {
                var replies = Self.writeReplies()
                replies[Self.contextPath] = [(200, Self.context), owner]
                replies[path] = [(200, "broken")]
                DraftServer.reset(replies)
                let result = await failure(operation)
                XCTAssertEqual(result, expected, "\(path), owner \(owner)")
                XCTAssertEqual(DraftServer.received.map(\.path), [path])
            }
        }

        var state = PersonalDraftState(source())
        XCTAssertTrue(state.start(at: state.version))
        state.finish(at: state.version, .failure(.unconfirmed))
        XCTAssertEqual(state.phase, .ready)
        XCTAssertEqual(state.body, "감사합니다")
    }

    func testCancellationDuringStyleReadsIsNotReportedAsAFailure() async throws {
        let client = try await Self.makeClient()
        for passes in [0, 1] {
            DraftServer.reset(Self.writeReplies(), holding: Self.stylePath, after: passes)
            let task = Task {
                try await client.applyPersonalStyle(settings, to: source(), permit: PersonalSendPermit())
            }
            for _ in 0..<500 where !DraftServer.holding { try await Task.sleep(for: .milliseconds(10)) }
            XCTAssertTrue(DraftServer.holding)
            task.cancel()
            do {
                _ = try await task.value
                XCTFail("cancelled apply returned a draft")
            } catch {
                XCTAssertTrue(error is CancellationError)
            }
            XCTAssertEqual(DraftServer.received.count, passes)
        }
    }

    func testTheSameTextFromANewerVersionStillRejectsOlderInput() {
        var state = PersonalDraftState(source())
        let first = state.version
        XCTAssertTrue(state.edit(at: first, "첫째"))
        let second = state.version
        XCTAssertFalse(state.edit(at: second, "첫째"))
        XCTAssertEqual(state.version, second)
        XCTAssertFalse(state.edit(at: first, "늦은 입력"))
        XCTAssertEqual(state.body, "첫째")
        XCTAssertTrue(state.edit(at: second, "첫째 이어쓰기"))
    }

    @MainActor
    func testRapidTypingFromOneRenderedVersionKeepsEveryEdit() {
        var state = PersonalDraftState(source())
        let rendered = state.version
        for text in ["감", "감사", "감사해", "감사해요"] {
            XCTAssertTrue(state.edit(at: rendered, text))
            XCTAssertEqual(state.body, text)
        }
        let next = state.version
        state.edit(at: next, "감사해요!")
        state.edit(at: next, "감사해요!!")
        XCTAssertEqual(state.body, "감사해요!!")
        XCTAssertEqual(state.phase, .closed)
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

    func testAChangedRequestUsesANewKey() throws {
        var editor = PersonalDraftEditor(opened: true)
        editor.type("감사 인사")
        let first = try XCTUnwrap(editor.beginCreate(settings))
        editor.finishCreate(.failure(.unconfirmed))
        let second = try XCTUnwrap(editor.beginCreate(settings))
        editor.finishCreate(.failure(.unconfirmed))
        editor.type("다른 요청")
        let third = try XCTUnwrap(editor.beginCreate(settings))
        XCTAssertEqual(first.key, second.key)
        XCTAssertNotEqual(second.key, third.key)
    }

    func testRealtimeStreamEmitsCapabilityChangedDisconnectAndReconnect() async throws {
        final class ScriptedPersonalSocket: DeskWebSocketConnection, @unchecked Sendable {
            private let lock = NSLock()
            private var steps: [Result<URLSessionWebSocketTask.Message, any Error>]

            init(_ steps: [Result<URLSessionWebSocketTask.Message, any Error>]) {
                self.steps = steps
            }

            func resume() {}
            func send(_ message: URLSessionWebSocketTask.Message) async throws {}
            func cancel(with closeCode: URLSessionWebSocketTask.CloseCode, reason: Data?) {}

            func receive() async throws -> URLSessionWebSocketTask.Message {
                let next: Result<URLSessionWebSocketTask.Message, any Error>? = lock.withLock {
                    guard !steps.isEmpty else { return nil }
                    return steps.removeFirst()
                }
                guard let next else {
                    try await Task.sleep(for: .seconds(10))
                    throw CancellationError()
                }
                return try next.get()
            }
        }

        final class SocketQueue: @unchecked Sendable {
            private let lock = NSLock()
            private var sockets: [ScriptedPersonalSocket]
            init(_ sockets: [ScriptedPersonalSocket]) { self.sockets = sockets }
            func next() -> any DeskWebSocketConnection {
                lock.withLock {
                    guard !sockets.isEmpty else { return ScriptedPersonalSocket([]) }
                    return sockets.removeFirst()
                }
            }
        }

        let config = URLSessionConfiguration.ephemeral
        config.protocolClasses = [DraftServer.self]
        let api = AgentFlowAPIClient(session: URLSession(configuration: config))
        let store = RemoteProfileStore(tokenStore: DraftTokens(), apiClient: api)
        let profile = RemoteHostProfile(
            id: "ws-desk", label: "Desk",
            baseURL: try XCTUnwrap(URL(string: "https://desk.tail.ts.net")), scope: .standard
        )
        try await store.saveProfile(profile, bearerToken: "tok_test")
        _ = try await store.selectProfile(id: profile.id)

        let capabilityFrame = #"{"type":"events","events":[{"seq":0,"type":"personal_assist.capability_changed","payload":{},"sessionId":null,"ts":1766000000000}]}"#
        let revokedFrame = #"{"type":"events","events":[{"seq":1,"type":"personal_assist.access_revoked","payload":{},"sessionId":null,"ts":1766000000000}]}"#
        let styleFrame = #"{"type":"events","events":[{"seq":2,"type":"personal_assist.style_changed","payload":{},"sessionId":null,"ts":1766000000000}]}"#
        let queue = SocketQueue([
            ScriptedPersonalSocket([
                .success(.string(#"{"type":"hello","seq":1}"#)),
                .success(.string(capabilityFrame)),
                .success(.string(revokedFrame)),
                .failure(URLError(.networkConnectionLost)),
            ]),
            ScriptedPersonalSocket([
                .success(.string(#"{"type":"hello","seq":2}"#)),
                .success(.string(styleFrame)),
            ]),
        ])
        let realtime = LiveDeskRoomRealtimeClient(
            profileStore: store,
            webSocketFactory: { _ in queue.next() },
            retrySleep: { _ in }
        )

        var received: [PersonalAssistNotice] = []
        for await notice in realtime.streamPersonalAssistNotices() {
            received.append(notice)
            if received.count == 6 { break }
        }
        XCTAssertEqual(
            received,
            [.reconnected, .capabilityChanged, .accessRevoked, .disconnected, .reconnected, .styleChanged]
        )
    }

    private static let snapshotPath = "/api/snapshot"
    private static let availableSnapshot = (
        200, #"{"capabilities":{"schema":1,"items":{"personal_assist.reply_style":{"state":"available"}}}}"#
    )
    private static let unavailableSnapshot = (
        200, #"{"capabilities":{"schema":1,"items":{"personal_assist.reply_style":{"state":"unavailable","reason":"disabled"}}}}"#
    )
    private static let missingCapabilitySnapshot = (
        200, #"{"capabilities":{"schema":1,"items":{}}}"#
    )

    @MainActor
    private func openStyledAuthority(_ client: WorkspaceClient) async throws -> (PersonalAssistAuthority, PersonalAssistGrant, PersonalDraftVersion) {
        DraftServer.reset(Self.writeReplies())
        let authority = PersonalAssistAuthority()
        authority.attach(client, suspended: false)
        await finishWork(authority)
        let grant = try XCTUnwrap(authority.grant)
        authority.open(grant)
        authority.type("감사 인사", as: grant)
        authority.typeExample("임시 예문", as: grant)
        authority.create(grant)
        await finishWork(authority)
        let version = try XCTUnwrap(authority.editor.state?.version)
        authority.apply(grant, at: version)
        await finishWork(authority)
        XCTAssertEqual(authority.editor.state?.body, "고맙습니다")
        XCTAssertEqual(authority.editor.state?.phase, .applied)
        XCTAssertEqual(authority.exampleText, "임시 예문")
        return (authority, grant, try XCTUnwrap(authority.editor.state?.version))
    }

    @MainActor
    func testCapabilityChangedImmediatelyDiscardsAndRequiresSnapshotAndContextToReopen() async throws {
        let client = try await Self.makeClient()
        let blockedCases: [((Int, String), (Int, String), PersonalAssistGate.Stage)] = [
            (Self.unavailableSnapshot, (200, Self.context), .denied),
            (Self.missingCapabilitySnapshot, (200, Self.context), .denied),
            ((200, "{}"), (200, Self.context), .denied),
            ((500, "{}"), (200, Self.context), .failed(.settings)),
            ((503, "{}"), (200, Self.context), .denied),
            (Self.availableSnapshot, (403, "{}"), .denied),
            (Self.availableSnapshot, (503, "{}"), .denied),
            (Self.availableSnapshot, (401, "{}"), .denied),
        ]

        for (snapshotReply, contextReply, expectedStage) in blockedCases {
            let (authority, oldGrant, oldVersion) = try await openStyledAuthority(client)
            var replies = Self.writeReplies()
            replies[Self.snapshotPath] = [snapshotReply]
            replies[Self.contextPath] = [contextReply]
            DraftServer.reset(replies, holding: Self.snapshotPath)

            authority.handle(.capabilityChanged)
            XCTAssertNil(authority.grant)
            XCTAssertFalse(authority.editor.opened)
            XCTAssertNil(authority.editor.state)
            XCTAssertEqual(authority.editor.input, "")
            XCTAssertEqual(authority.exampleText, "")
            XCTAssertEqual(authority.gate.stage, .needsSettings)

            authority.open(oldGrant)
            authority.type("늦은 입력", as: oldGrant)
            authority.typeExample("늦은 예문", as: oldGrant)
            authority.edit("늦은 수정", as: oldGrant, at: oldVersion)
            XCTAssertFalse(authority.editor.opened)
            XCTAssertEqual(authority.exampleText, "")

            for _ in 0..<500 where !DraftServer.holding { try await Task.sleep(for: .milliseconds(10)) }
            XCTAssertTrue(DraftServer.holding)
            XCTAssertNil(authority.grant)
            DraftServer.release()
            await finishWork(authority)

            XCTAssertNil(authority.grant)
            XCTAssertEqual(authority.gate.stage, expectedStage)
            XCTAssertFalse(authority.editor.opened)
            XCTAssertNil(authority.editor.state)
            XCTAssertEqual(authority.exampleText, "")
        }

        let (authority, oldGrant, _) = try await openStyledAuthority(client)
        DraftServer.reset(Self.writeReplies(), holding: Self.contextPath)
        authority.handle(.capabilityChanged)
        XCTAssertNil(authority.grant)
        XCTAssertFalse(authority.editor.opened)
        XCTAssertNil(authority.editor.state)
        XCTAssertEqual(authority.exampleText, "")
        for _ in 0..<500 where !DraftServer.holding { try await Task.sleep(for: .milliseconds(10)) }
        XCTAssertTrue(DraftServer.holding)
        XCTAssertNil(authority.grant)
        DraftServer.release()
        await finishWork(authority)

        let freshGrant = try XCTUnwrap(authority.grant)
        XCTAssertNotEqual(freshGrant.generation, oldGrant.generation)
        XCTAssertNotEqual(freshGrant.draftSerial, oldGrant.draftSerial)
        XCTAssertFalse(authority.editor.opened)
        XCTAssertNil(authority.editor.state)
        XCTAssertEqual(authority.exampleText, "")
        authority.typeExample("옛 입력", as: oldGrant)
        XCTAssertEqual(authority.exampleText, "")
    }

    @MainActor
    func testCapabilityChangedDiscardsInFlightAndLateArrivingResponses() async throws {
        let client = try await Self.makeClient()
        let heldPaths = [Self.createPath, Self.applyPath, Self.stylePath + "/examples"]
        for heldPath in heldPaths {
            DraftServer.reset(Self.writeReplies())
            let authority = PersonalAssistAuthority()
            authority.attach(client, suspended: false)
            await finishWork(authority)
            let grant = try XCTUnwrap(authority.grant)
            authority.open(grant)
            authority.type("감사 인사", as: grant)
            authority.typeExample("예문 내용", as: grant)
            if heldPath == Self.applyPath {
                authority.create(grant)
                await finishWork(authority)
            }

            var replies = Self.writeReplies()
            replies[Self.snapshotPath] = heldPath == Self.stylePath + "/examples"
                ? [Self.availableSnapshot, Self.unavailableSnapshot]
                : [Self.unavailableSnapshot]
            DraftServer.reset(replies, holding: heldPath)

            switch heldPath {
            case Self.createPath:
                authority.create(grant)
            case Self.applyPath:
                let version = try XCTUnwrap(authority.editor.state?.version)
                authority.apply(grant, at: version)
            default:
                authority.save(grant)
            }
            let inFlight = try XCTUnwrap(authority.task)
            for _ in 0..<500 where !DraftServer.holding { try await Task.sleep(for: .milliseconds(10)) }
            XCTAssertTrue(DraftServer.holding)

            authority.handle(.capabilityChanged)
            XCTAssertNil(authority.grant)
            XCTAssertFalse(authority.editor.opened)
            XCTAssertNil(authority.editor.state)
            XCTAssertEqual(authority.editor.input, "")
            XCTAssertEqual(authority.exampleText, "")

            DraftServer.release()
            await inFlight.value
            await finishWork(authority)

            XCTAssertNil(authority.grant)
            XCTAssertEqual(authority.gate.stage, .denied)
            XCTAssertFalse(authority.editor.opened)
            XCTAssertNil(authority.editor.state)
            XCTAssertEqual(authority.editor.input, "")
            XCTAssertEqual(authority.exampleText, "")
        }

        DraftServer.reset(Self.writeReplies())
        let authority = PersonalAssistAuthority()
        authority.attach(client, suspended: false)
        await finishWork(authority)
        let grant = try XCTUnwrap(authority.grant)
        authority.open(grant)
        authority.type("감사 인사", as: grant)
        authority.create(grant)
        await finishWork(authority)
        let version = try XCTUnwrap(authority.editor.state?.version)
        DraftServer.reset(Self.writeReplies(), holding: Self.applyPath)
        authority.apply(grant, at: version)
        let inFlight = try XCTUnwrap(authority.task)
        for _ in 0..<500 where !DraftServer.holding { try await Task.sleep(for: .milliseconds(10)) }
        XCTAssertTrue(DraftServer.holding)
        authority.handle(.capabilityChanged)
        XCTAssertNil(authority.grant)
        XCTAssertNil(authority.editor.state)
        DraftServer.release()
        await inFlight.value
        await finishWork(authority)
        XCTAssertNotNil(authority.grant)
        XCTAssertFalse(authority.editor.opened)
        XCTAssertNil(authority.editor.state)
        XCTAssertEqual(authority.editor.input, "")
    }

    @MainActor
    func testCapabilityChangedReopensWhenFeatureBecomesAvailable() async throws {
        let client = try await Self.makeClient()
        var initial = Self.writeReplies()
        initial[Self.snapshotPath] = [Self.unavailableSnapshot]
        DraftServer.reset(initial)
        let authority = PersonalAssistAuthority()
        authority.attach(client, suspended: false)
        await finishWork(authority)
        XCTAssertNil(authority.grant)
        XCTAssertEqual(authority.gate.stage, .denied)

        DraftServer.reset(Self.writeReplies())
        authority.handle(.capabilityChanged)
        await finishWork(authority)
        XCTAssertNotNil(authority.grant)
        XCTAssertEqual(authority.gate.stage, .open)
    }

    @MainActor
    func testDisconnectAccessRevokedHttp503AndAccountSwitchImmediatelyDiscardAndBlock() async throws {
        let client = try await Self.makeClient()

        let (disconnectedAuthority, _, _) = try await openStyledAuthority(client)
        disconnectedAuthority.handle(.disconnected)
        XCTAssertNil(disconnectedAuthority.grant)
        XCTAssertEqual(disconnectedAuthority.gate.stage, .denied)
        XCTAssertFalse(disconnectedAuthority.editor.opened)
        XCTAssertNil(disconnectedAuthority.editor.state)
        XCTAssertEqual(disconnectedAuthority.exampleText, "")

        var unavailable = Self.writeReplies()
        unavailable[Self.snapshotPath] = [Self.unavailableSnapshot]
        DraftServer.reset(unavailable)
        disconnectedAuthority.handle(.reconnected)
        await finishWork(disconnectedAuthority)
        XCTAssertNil(disconnectedAuthority.grant)
        XCTAssertEqual(disconnectedAuthority.gate.stage, .denied)

        DraftServer.reset(Self.writeReplies())
        disconnectedAuthority.handle(.reconnected)
        await finishWork(disconnectedAuthority)
        XCTAssertNotNil(disconnectedAuthority.grant)
        XCTAssertFalse(disconnectedAuthority.editor.opened)
        XCTAssertNil(disconnectedAuthority.editor.state)
        XCTAssertEqual(disconnectedAuthority.exampleText, "")

        let (revokedAuthority, _, _) = try await openStyledAuthority(client)
        revokedAuthority.handle(.accessRevoked)
        XCTAssertNil(revokedAuthority.grant)
        XCTAssertEqual(revokedAuthority.gate.stage, .denied)
        XCTAssertFalse(revokedAuthority.editor.opened)
        XCTAssertNil(revokedAuthority.editor.state)
        XCTAssertEqual(revokedAuthority.exampleText, "")

        let mutationFailures: [(String, (Int, String), (Int, String), (Int, String))] = [
            (Self.createPath, Self.availableSnapshot, (200, Self.context), (503, "{}")),
            (Self.applyPath, Self.availableSnapshot, (200, Self.context), (503, "{}")),
            (Self.stylePath + "/examples", Self.availableSnapshot, (200, Self.context), (503, "{}")),
            (Self.stylePath + "/revoke", Self.availableSnapshot, (200, Self.context), (503, "{}")),
            (Self.stylePath + "/examples", Self.unavailableSnapshot, (200, Self.context), (201, "{}")),
            (Self.stylePath + "/revoke", Self.missingCapabilitySnapshot, (200, Self.context), (200, #"{"revoked":true}"#)),
            (Self.stylePath + "/examples", Self.availableSnapshot, (401, "{}"), (201, "{}")),
            (Self.stylePath + "/examples", Self.availableSnapshot, (200, #"{"accountId":"user:2","deviceId":"ios.2"}"#), (201, "{}")),
            (Self.createPath, Self.availableSnapshot, (200, #"{"accountId":"user:2","deviceId":"ios.2"}"#), (200, "{}")),
        ]
        for (path, snapshotReply, contextReply, postReply) in mutationFailures {
            DraftServer.reset(Self.writeReplies())
            let authority = PersonalAssistAuthority()
            authority.attach(client, suspended: false)
            await finishWork(authority)
            let grant = try XCTUnwrap(authority.grant)
            authority.open(grant)
            authority.type("감사 인사", as: grant)
            authority.typeExample("예문 저장", as: grant)
            if path == Self.applyPath {
                authority.create(grant)
                await finishWork(authority)
            }

            var replies = Self.writeReplies()
            replies[Self.snapshotPath] = [snapshotReply]
            replies[Self.contextPath] = [contextReply]
            replies[path] = [postReply]
            DraftServer.reset(replies)

            switch path {
            case Self.createPath:
                authority.create(grant)
            case Self.applyPath:
                let version = try XCTUnwrap(authority.editor.state?.version)
                authority.apply(grant, at: version)
            case Self.stylePath + "/examples":
                authority.save(grant)
            default:
                authority.revokeExamples(grant)
            }
            await finishWork(authority)

            XCTAssertNil(authority.grant, "path \(path) must clear grant")
            XCTAssertEqual(authority.gate.stage, .denied, "path \(path) must deny")
            XCTAssertFalse(authority.editor.opened)
            XCTAssertNil(authority.editor.state)
            XCTAssertEqual(authority.editor.input, "")
            XCTAssertEqual(authority.exampleText, "")
            if snapshotReply.1 != Self.availableSnapshot.1 || contextReply.0 != 200 || contextReply.1 != Self.context {
                XCTAssertTrue(DraftServer.received.isEmpty, "path \(path) must not post when blocked")
            }
        }

        let (detachedAuthority, _, _) = try await openStyledAuthority(client)
        detachedAuthority.detach()
        XCTAssertNil(detachedAuthority.grant)
        XCTAssertEqual(detachedAuthority.gate.stage, .denied)
        XCTAssertFalse(detachedAuthority.editor.opened)
        XCTAssertNil(detachedAuthority.editor.state)
        XCTAssertEqual(detachedAuthority.exampleText, "")
    }

    @MainActor
    func testDisconnectedBlocksResumeAndRefreshUntilReconnected() async throws {
        let client = try await Self.makeClient()
        let (authority, _, _) = try await openStyledAuthority(client)
        authority.handle(.disconnected)
        XCTAssertNil(authority.grant)
        XCTAssertEqual(authority.gate.stage, .denied)
        XCTAssertFalse(authority.editor.opened)
        XCTAssertNil(authority.editor.state)
        XCTAssertEqual(authority.exampleText, "")

        DraftServer.reset(Self.writeReplies())
        authority.suspend()
        authority.resume()
        authority.refresh()
        authority.retry()
        authority.handle(.styleChanged)
        await finishWork(authority)
        XCTAssertNil(authority.work)
        XCTAssertNil(authority.grant)
        XCTAssertEqual(authority.gate.stage, .denied)
        XCTAssertFalse(authority.editor.opened)

        authority.handle(.reconnected)
        await finishWork(authority)
        XCTAssertNotNil(authority.grant)
        XCTAssertEqual(authority.gate.stage, .open)
        XCTAssertFalse(authority.editor.opened)
        XCTAssertNil(authority.editor.state)

        authority.handle(.disconnected)
        authority.suspend()
        authority.handle(.reconnected)
        await finishWork(authority)
        XCTAssertNil(authority.work)
        XCTAssertNil(authority.grant)
        authority.resume()
        await finishWork(authority)
        XCTAssertNotNil(authority.grant)
        XCTAssertEqual(authority.gate.stage, .open)
    }

    @MainActor
    func testConnectionGatedAuthorityWaitsForInitialRealtimeConnectRegardlessOfAttachOrder() async throws {
        let client = try await Self.makeClient()
        DraftServer.reset(Self.writeReplies())

        let attachFirst = PersonalAssistAuthority(requiresConnection: true)
        attachFirst.attach(client, suspended: false)
        await finishWork(attachFirst)
        XCTAssertNil(attachFirst.work)
        XCTAssertNil(attachFirst.grant)
        XCTAssertEqual(attachFirst.gate.stage, .denied)

        attachFirst.handle(.reconnected)
        await finishWork(attachFirst)
        XCTAssertNotNil(attachFirst.grant)
        XCTAssertEqual(attachFirst.gate.stage, .open)

        attachFirst.detach()
        attachFirst.attach(client, suspended: false)
        await finishWork(attachFirst)
        XCTAssertNil(attachFirst.work)
        XCTAssertNil(attachFirst.grant)
        XCTAssertEqual(attachFirst.gate.stage, .denied)

        attachFirst.handle(.reconnected)
        await finishWork(attachFirst)
        XCTAssertNotNil(attachFirst.grant)

        let connectFirst = PersonalAssistAuthority(requiresConnection: true)
        connectFirst.handle(.reconnected)
        await finishWork(connectFirst)
        XCTAssertNil(connectFirst.work)
        XCTAssertNil(connectFirst.grant)
        connectFirst.attach(client, suspended: false)
        await finishWork(connectFirst)
        XCTAssertNotNil(connectFirst.grant)
        XCTAssertEqual(connectFirst.gate.stage, .open)
    }
}
