@testable import AgentFlowData
@testable import AgentFlowDomain
@testable import AgentFlowFeatures
import Foundation
import XCTest

final class SendDesk: @unchecked Sendable {
    enum Reply {
        case json(Int, String)
        case fail(URLError.Code)
        case held
    }

    struct Call: Equatable {
        let path: String
        let body: String
    }

    static let shared = SendDesk()
    static let sha = String(repeating: "a", count: 64)
    static let preview = #"{"connectorId":"team-chat", "kind":"acme_chat","accountLabel":"회사 계정","recipientsOrTarget":["C_TEAM"],"#
        + #""bodyPreview":"배포 \"끝\" }],{ \\","payloadSha256":"\#(sha)","futureFlag":true,"ratio":1.10,"#
        + #""bigId":900719925474099312345,"exp":1E+2,"nested":{"keep":[1, 2.50,null]}}"#
    static let sendBody = #"{"approvalId":"send-1","botId":"bot-1","runId":"run-1","policyEpoch":3,"preview":\#(preview),"requestAgainOnFailure":true}"#
    static let sent = Reply.json(200, #"{"ok":true,"approvalId":"send-1","deliveredAt":"2026-12-23T03:40:12.120Z"}"#)

    private let lock = NSLock()
    private var recorded: [Call] = []
    private var timeouts: [String: TimeInterval] = [:]
    private var queue: [Reply] = []
    private var status = "pending"
    private var preview = SendDesk.preview
    private var issue: Reply = .json(201, "{}")
    private var dispatch: Reply = .json(200, "{}")
    private var held: SendDeskURLProtocol?

    private func locked<T>(_ body: () -> T) -> T {
        lock.lock()
        defer { lock.unlock() }
        return body()
    }

    func reset(status: String = "pending", preview: String = SendDesk.preview) {
        locked {
            recorded = []
            timeouts = [:]
            queue = []
            self.status = status
            self.preview = preview
            issue = .json(201, #"{"ticket":{"ticketId":"tkt-1","approvalId":"send-1","mac":"m"}}"#)
            dispatch = .json(200, #"{"dispatched":true}"#)
            held = nil
        }
    }

    func answer(issue reply: Reply) { locked { issue = reply } }
    func answer(dispatch reply: Reply) { locked { dispatch = reply } }
    func answer(send replies: Reply...) { locked { queue += replies } }
    func forget() { locked { status = "gone" } }
    func approveElsewhere() { locked { status = "approved" } }
    func breakList() { locked { status = "broken" } }
    var calls: [Call] { locked { recorded } }
    var paths: [String] { calls.map(\.path) }
    var sendBodies: [String] { calls.filter { $0.path.hasSuffix("/send-execute") }.map(\.body) }
    var isHolding: Bool { locked { held != nil } }
    func timeout(of path: String) -> TimeInterval? { locked { timeouts[path] } }

    func release(_ code: Int, _ body: String) {
        let waiting = locked { () -> SendDeskURLProtocol? in
            defer { held = nil }
            return held
        }
        waiting?.finish(code, body)
    }

    private func card(_ status: String) -> String {
        #"{"approvalId":"send-1","cardId":"card-1","botId":"bot-1","botName":"알림 봇","runId":"run-1","actionId":"connector.send","#
            + #""actionClass":"send","payloadSha256":"\#(Self.sha)","policyEpoch":3,"status":"\#(status)","reversible":true,"#
            + #""tainted":false,"createdAt":"2026-12-23T03:40:00.000Z","expiresAt":"2099-12-23T03:40:00.000Z","sendPreview": \#(preview) }"#
    }

    fileprivate func receive(_ loader: SendDeskURLProtocol, path: String, method: String, body: String, timeout: TimeInterval) {
        let reply: Reply = locked {
            timeouts[path] = timeout
            if method == "POST" { recorded.append(Call(path: path, body: body)) }
            switch path {
            case "/api/bots/approvals":
                if status == "broken" { return .json(500, "{}") }
                let pending = status == "pending" ? card(status) : ""
                let cards = status == "gone" ? "" : card(status)
                return .json(200, #"{ "cards": [\#(cards)], "approvals": [\#(pending)] }"#)
            case "/api/bots/tickets/issue":
                return issue
            case "/api/bots/tickets/dispatch":
                if case .json(200, _) = dispatch { status = body.contains("deny") ? "gone" : "approved" }
                return dispatch
            case "/api/inbox":
                return .json(200, "[]")
            case "/api/tool-approvals":
                return .json(200, #"{"approvals":[]}"#)
            default:
                guard path.hasSuffix("/send-execute"), !queue.isEmpty else { return .json(500, "{}") }
                let next = queue.removeFirst()
                if case .held = next { held = loader }
                if case .json(let code, let text) = next, code == 200 || text.contains("\"delivery\"") { status = "gone" }
                return next
            }
        }
        switch reply {
        case .json(let code, let text): loader.finish(code, text)
        case .fail(let code): loader.fail(code)
        case .held: break
        }
    }
}

final class SendDeskURLProtocol: URLProtocol, @unchecked Sendable {
    override class func canInit(with request: URLRequest) -> Bool { true }
    override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }
    override func stopLoading() {}

    override func startLoading() {
        let path = request.url.flatMap { URLComponents(url: $0, resolvingAgainstBaseURL: false)?.percentEncodedPath } ?? ""
        SendDesk.shared.receive(
            self, path: path, method: request.httpMethod ?? "", body: Self.body(of: request), timeout: request.timeoutInterval
        )
    }

    func finish(_ code: Int, _ body: String) {
        guard let url = request.url,
              let response = HTTPURLResponse(url: url, statusCode: code, httpVersion: nil, headerFields: nil) else { return fail(.badURL) }
        client?.urlProtocol(self, didReceive: response, cacheStoragePolicy: .notAllowed)
        client?.urlProtocol(self, didLoad: Data(body.utf8))
        client?.urlProtocolDidFinishLoading(self)
    }

    func fail(_ code: URLError.Code) {
        client?.urlProtocol(self, didFailWithError: URLError(code))
    }

    private static func body(of request: URLRequest) -> String {
        if let body = request.httpBody { return String(decoding: body, as: UTF8.self) }
        guard let stream = request.httpBodyStream else { return "" }
        stream.open()
        defer { stream.close() }
        var data = Data()
        var buffer = [UInt8](repeating: 0, count: 4096)
        while stream.hasBytesAvailable {
            let count = stream.read(&buffer, maxLength: buffer.count)
            guard count > 0 else { break }
            data.append(buffer, count: count)
        }
        return String(decoding: data, as: UTF8.self)
    }
}

final class HeldSendRepository: OutboundSendRepository, @unchecked Sendable {
    private let lock = NSLock()
    private var begun = false
    private var stopped = false

    var isStarted: Bool { lock.withLock { begun } }
    var isCancelled: Bool { lock.withLock { stopped } }

    func send(_ approval: ApprovalRequest, host: RemoteHostProfile) async throws -> OutboundSendResult {
        lock.withLock { begun = true }
        do {
            try await Task.sleep(for: .seconds(60))
        } catch {
            lock.withLock { stopped = true }
            throw error
        }
        return .sent()
    }
}

actor CountingBiometrics: BiometricAuthenticator {
    private(set) var count = 0

    func authenticate(reason: String) async -> Result<Void, DomainError> {
        count += 1
        return .success(())
    }
}

@MainActor
final class SendPhone {
    let profiles: RemoteProfileStore
    let sender: LiveOutboundSendRepository
    let repository: LiveAgentFlowRepository
    let biometrics: CountingBiometrics
    let host: RemoteHostProfile
    let store: InboxStore
    let access = ApprovalAccess()

    init(scope: MobileScope = .standard, sending: (any OutboundSendRepository)? = nil) async throws {
        let config = URLSessionConfiguration.ephemeral
        config.protocolClasses = [SendDeskURLProtocol.self]
        let api = AgentFlowAPIClient(session: URLSession(configuration: config))
        let profiles = RemoteProfileStore(tokenStore: InMemoryTokenStore(), apiClient: api)
        let host = RemoteHostProfile(
            id: "https://desk.tail.ts.net",
            label: "Desk",
            baseURL: try XCTUnwrap(URL(string: "https://desk.tail.ts.net")),
            scope: scope
        )
        try await profiles.saveProfile(host, bearerToken: "synthetic")
        _ = try await profiles.selectProfile(id: host.id)
        let repository = LiveAgentFlowRepository(apiClient: api, profileStore: profiles, signer: StubSigner())
        let sender = LiveOutboundSendRepository(apiClient: api, profileStore: profiles)
        let used: any OutboundSendRepository = sending ?? sender
        let access = self.access
        let biometrics = CountingBiometrics()
        let resolve = ResolveApprovalUseCase(repository: repository, biometrics: biometrics)
        self.biometrics = biometrics
        self.profiles = profiles
        self.host = host
        self.repository = repository
        self.sender = sender
        store = InboxStore(initialState: InboxState(), reducer: InboxReducer()) { effect, dispatch in
            if case .executeSend(let approval, let connection, let attempt) = effect {
                return AppStores.startSend(
                    approval, connection: connection, attempt: attempt, access: access,
                    host: { host }, repository: used, dispatch: dispatch
                )
            }
            Task { @MainActor in
                switch effect {
                case .fetchApprovals(let generation):
                    do {
                        dispatch(.loaded(try await repository.fetchPendingApprovals(), generation: generation))
                    } catch {
                        dispatch(.loadFailed(error.localizedDescription, generation: generation, unauthorized: false))
                    }
                case .executeDecision(let approval, let decision, let reason, let connection, let attempt):
                    let key = ApprovalDraftKey(approval: approval)
                    do {
                        let outcome = try await resolve.execute(approval: approval, decision: decision, denialReason: reason)
                        dispatch(.decisionSubmitted(outcome, key: key, connection: connection, attempt: attempt))
                    } catch {
                        dispatch(.decisionFailed(key: key, message: error.localizedDescription, connection: connection, attempt: attempt))
                    }
                case .executeSend, .observeApprovals, .sessionUnauthorized:
                    break
                }
            }
        }
        access.onRevoke = { [weak store = self.store] error in store?.send(.accessLost(error.localizedDescription)) }
    }

    var card: OutboundSendCard? { store.state.outboundSends["send-1"] }

    func status() throws -> OutboundSendStatus {
        OutboundSendStatus(approval: try XCTUnwrap(OutboundSendStatus.approval("send-1", in: store.state)), card: card)
    }

    func open() async throws {
        store.send(.load)
        try await wait { !self.store.state.isLoading }
    }

    func approve() { store.send(.decide(approvalId: "send-1", decision: .approve)) }

    func settle() async throws -> OutboundSendResult {
        try await wait { self.card?.result != nil && !self.store.state.isLoading }
        return try XCTUnwrap(card?.result)
    }

    func wait(_ condition: @MainActor () -> Bool) async throws {
        for _ in 0..<2000 where !condition() { try await Task.sleep(for: .milliseconds(5)) }
        XCTAssertTrue(condition(), "\(store.state.outboundSends) \(store.state.decisionErrors)")
    }
}
