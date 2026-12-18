@testable import AgentFlowAGUI
@testable import AgentFlowData
@testable import AgentFlowDesignSystem
import AgentFlowDomain
@testable import AgentFlowFeatures
import Foundation
import XCTest

private final class CardRecoveryURLProtocol: URLProtocol, @unchecked Sendable {
    private static let lock = NSLock()
    nonisolated(unsafe) private static var answer: (status: Int, body: String) = (200, "")
    nonisolated(unsafe) private static var captured: [URLRequest] = []

    static func configure(status: Int = 200, body: String) {
        lock.withLock {
            answer = (status, body)
            captured = []
        }
    }

    static var requests: [URLRequest] { lock.withLock { captured } }

    static func makeSession() -> URLSession {
        let config = URLSessionConfiguration.ephemeral
        config.protocolClasses = [CardRecoveryURLProtocol.self]
        return URLSession(configuration: config)
    }

    override class func canInit(with request: URLRequest) -> Bool { true }
    override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }
    override func stopLoading() {}

    override func startLoading() {
        let answer = Self.lock.withLock {
            Self.captured.append(request)
            return Self.answer
        }
        guard let url = request.url,
              let response = HTTPURLResponse(url: url, statusCode: answer.status, httpVersion: nil, headerFields: nil) else {
            client?.urlProtocol(self, didFailWithError: URLError(.badURL))
            return
        }
        client?.urlProtocol(self, didReceive: response, cacheStoragePolicy: .notAllowed)
        client?.urlProtocol(self, didLoad: Data(answer.body.utf8))
        client?.urlProtocolDidFinishLoading(self)
    }
}

private final class CardRecoveryTokenStore: SecureTokenStore, @unchecked Sendable {
    private let lock = NSLock()
    private var tokens: [String: String] = [:]

    func saveToken(_ token: String, forKey key: String) throws { lock.withLock { tokens[key] = token } }
    func loadToken(forKey key: String) -> String? { lock.withLock { tokens[key] } }
    func deleteToken(forKey key: String) { lock.withLock { tokens[key] = nil } }
}

private struct CardRecoverySigner: BiometricSigner {
    var isHardwareSecureEnclaveAvailable: Bool { true }
    func existingPublicKey() -> String? { nil }
    func createKeyIfNeeded() throws -> String { "stub-key" }
    func sign(payload: String, reason: String) async -> Result<String, DomainError> { .success("sig") }
}

private final class CardRecoveryStream: AgUiStreamingClient, DeskProgressStreamingClient, @unchecked Sendable {
    private let lock = NSLock()
    private var continuation: AsyncStream<AgUiStreamOutput>.Continuation?
    private var hosts: [String?] = []

    var isSubscribed: Bool { lock.withLock { continuation != nil } }
    var subscribedHosts: [String?] { lock.withLock { hosts } }

    func stream(url: URL, bearerToken: String?) -> AsyncStream<AgUiStreamOutput> {
        AsyncStream { continuation in
            self.lock.withLock {
                self.continuation = continuation
                self.hosts.append(url.host)
            }
        }
    }

    func streamProgressEvents(botId: String, runId: String?) -> AsyncStream<AgUiEvent> {
        AsyncStream { $0.finish() }
    }

    func emit(_ output: AgUiStreamOutput) {
        let active = lock.withLock { continuation }
        active?.yield(output)
    }
}

@MainActor
private final class CardRecoveryClient: GenUiCardClient {
    private(set) var requestCount = 0
    private var pending: [CheckedContinuation<GenUiCardList, any Error>] = []

    func fetchGenUiCards(host: RemoteHostProfile, botId: String) async throws -> GenUiCardList {
        requestCount += 1
        return try await withCheckedThrowingContinuation { pending.append($0) }
    }

    func answerOldest(_ result: Result<GenUiCardList, any Error>) {
        pending.removeFirst().resume(with: result)
    }

    func finish() {
        pending.forEach { $0.resume(throwing: CancellationError()) }
        pending = []
    }
}

final class GenUiCardRecoveryTests: XCTestCase {
    private let thread = GenUiThread(hostId: "https://desk.tail.ts.net", botId: "bot-a")
    private let rejected = #"{"messages":[]}"#

    private func content(
        _ block: String, bot: String = "bot-a", status: String = "open", title: String = "신청", extra: String = ""
    ) -> String {
        #"{"blockId":"\#(block)","botId":"\#(bot)","status":"\#(status)","kind":"form","title":"\#(title)"\#(extra)}"#
    }

    private func frame(_ message: String, bot: String = "bot-a", content: String) throws -> AgUiEvent {
        let head = #""type":"ACTIVITY_SNAPSHOT","messageId":"\#(message)","activityType":"genui","botId":"\#(bot)""#
        return try SseLineParser.decodeAgUiEvent(from: SseFrame(data: #"{\#(head),"replace":true,"content":\#(content)}"#))
    }

    private func card(_ block: String, bot: String = "bot-a", title: String = "신청") throws -> AgUiEvent {
        try frame("genui:\(block)", bot: bot, content: content(block, bot: bot, title: title))
    }

    private func list(_ blocks: String..., bot: String = "bot-a") throws -> GenUiCardList {
        let body = #"{"blocks":[\#(blocks.joined(separator: ","))]}"#
        return try XCTUnwrap(GenUiCardList(data: Data(body.utf8), botId: bot), body)
    }

    @MainActor
    private func play(_ events: [AgUiEvent], on authority: GenUiSubmissionAuthority) -> AgUiSessionState {
        events.reduce(AgUiSessionState()) { authority.receive($1, in: thread, state: $0) }
    }

    @MainActor
    private func recover(_ authority: GenUiSubmissionAuthority, with list: GenUiCardList) throws -> Bool {
        let ticket = try XCTUnwrap(authority.beginRecovery(thread))
        return authority.finishRecovery(ticket, with: list)
    }

    private func makeArchive() -> GenUiHoldArchive {
        let suite = "genui-card-recovery-\(UUID().uuidString)"
        addTeardownBlock { UserDefaults.standard.removePersistentDomain(forName: suite) }
        return GenUiHoldArchive(suiteName: suite)
    }

    @MainActor
    func testADefiniteRejectionHoldsOnlyItsCardUntilTheServerSaysItIsOpen() throws {
        let authority = GenUiSubmissionAuthority()
        let state = play([
            try card("gen_1"), try card("gen_2"), try frame("genui:gen_1", content: rejected)
        ], on: authority)

        XCTAssertEqual(state.activities.map(\.isRejected), [true, false])
        XCTAssertTrue(authority.isHeld(thread, blockId: "gen_1"))
        XCTAssertFalse(authority.isHeld(thread, blockId: "gen_2"))

        let replayed = authority.receive(try card("gen_1"), in: thread, state: state)
        XCTAssertEqual(replayed.activities.map(\.isRejected), [false, false])
        XCTAssertTrue(authority.isHeld(thread, blockId: "gen_1"))

        XCTAssertTrue(try recover(authority, with: list(content("gen_2"))))
        XCTAssertTrue(authority.isHeld(thread, blockId: "gen_1"))
        XCTAssertTrue(try recover(authority, with: list(content("gen_1", status: "submitted"))))
        XCTAssertTrue(authority.isHeld(thread, blockId: "gen_1"))
        XCTAssertTrue(try recover(authority, with: list(content("gen_1"))))
        XCTAssertFalse(authority.isHeld(thread, blockId: "gen_1"))
        XCTAssertNil(authority.beginRecovery(thread))
    }

    @MainActor
    func testAnAmbiguousFrameKeepsTheScreenAndHoldsOnlyItsHostAndBot() throws {
        let ambiguous: [AgUiEvent] = [
            .genUiActivity(GenUiActivityEvent(messageId: "genui:gen_1", owner: .unreadable, change: .rejectedSnapshot)),
            .genUiActivity(GenUiActivityEvent(messageId: "genui:gen_1", owner: .conflict, change: .rejectedSnapshot)),
            try frame("genui:", content: content("gen_1"))
        ]
        for event in ambiguous {
            let authority = GenUiSubmissionAuthority()
            let before = play([try card("gen_1"), try card("gen_2")], on: authority)
            XCTAssertFalse(authority.isHeld(thread, blockId: "gen_1"))

            XCTAssertEqual(authority.receive(event, in: thread, state: before), before)
            XCTAssertTrue(authority.isHeld(thread, blockId: "gen_1"))
            XCTAssertTrue(authority.isHeld(thread, blockId: "gen_2"))
            for other in [
                GenUiThread(hostId: thread.hostId, botId: "bot-b"),
                GenUiThread(hostId: "https://other.tail.ts.net", botId: thread.botId)
            ] {
                XCTAssertFalse(authority.isHeld(other, blockId: "gen_1"))
                XCTAssertTrue(authority.beginSubmission(other, blockId: "gen_1"))
            }
        }
    }

    @MainActor
    func testAnotherBotsFrameNeitherHoldsNorReleasesThisThread() throws {
        let authority = GenUiSubmissionAuthority()
        _ = play([try card("gen_1"), try frame("genui:gen_1", bot: "bot-b", content: rejected)], on: authority)
        XCTAssertFalse(authority.isHeld(thread, blockId: "gen_1"))

        let state = play([try card("gen_1", bot: "bot-b")], on: authority)
        authority.holdThread(thread)
        XCTAssertTrue(try recover(authority, with: list(content("gen_1"))))
        XCTAssertFalse(authority.isHeld(thread, blockId: "gen_1"))
        XCTAssertTrue(authority.isHeld(try XCTUnwrap(state.activities.first), in: thread))
    }

    @MainActor
    func testOnlyTheNewestAnswerStartedAfterTheLastDamageReleasesACard() throws {
        let authority = GenUiSubmissionAuthority()
        let open = try list(content("gen_1"))
        authority.holdThread(thread)

        let beforeDamage = try XCTUnwrap(authority.beginRecovery(thread))
        authority.holdThread(thread)
        XCTAssertFalse(authority.finishRecovery(beforeDamage, with: open))

        let older = try XCTUnwrap(authority.beginRecovery(thread))
        let newest = try XCTUnwrap(authority.beginRecovery(thread))
        XCTAssertFalse(authority.finishRecovery(older, with: open))
        XCTAssertFalse(authority.finishRecovery(
            newest, with: try list(content("gen_1", bot: "bot-b"), bot: "bot-b")
        ))
        XCTAssertTrue(authority.isHeld(thread, blockId: "gen_1"))

        XCTAssertTrue(authority.finishRecovery(newest, with: open))
        XCTAssertFalse(authority.isHeld(thread, blockId: "gen_1"))
        XCTAssertTrue(authority.isHeld(thread, blockId: "gen_absent"))

        authority.holdThread(thread)
        XCTAssertTrue(authority.isHeld(thread, blockId: "gen_1"))
    }

    @MainActor
    func testTheFullListOfTheBotReleasesItsCardsInEveryConversation() throws {
        let authority = GenUiSubmissionAuthority()
        authority.holdThread(thread)
        XCTAssertTrue(try recover(authority, with: list(
            content("gen_1", extra: #","conversationId":"c1""#),
            content("gen_2", extra: #","conversationId":"c2""#),
            content("gen_3", extra: #","conversationId":null"#),
            content("gen_4", extra: #","conversationId":7"#)
        )))
        XCTAssertEqual(
            ["gen_1", "gen_2", "gen_3", "gen_4"].map { authority.isHeld(thread, blockId: $0) },
            [false, false, false, true]
        )
    }

    @MainActor
    func testARestartKeepsEveryHoldUntilTheServerAnswers() throws {
        let archive = makeArchive()
        let damaged = GenUiSubmissionAuthority(archive: archive)
        _ = play([try card("gen_1"), try card("gen_2"), try frame("genui:gen_1", content: rejected)], on: damaged)

        let restarted = GenUiSubmissionAuthority(archive: archive)
        let state = play([try card("gen_1"), try card("gen_2")], on: restarted)
        XCTAssertEqual(state.activities.map { restarted.isHeld($0, in: thread) }, [true, false])
        XCTAssertFalse(restarted.beginSubmission(thread, blockId: "gen_1"))
        XCTAssertFalse(restarted.isHeld(GenUiThread(hostId: "https://other.tail.ts.net", botId: "bot-a"), blockId: "gen_1"))
        XCTAssertFalse(restarted.isHeld(GenUiThread(hostId: thread.hostId, botId: "bot-b"), blockId: "gen_1"))
        XCTAssertTrue(try recover(restarted, with: list(content("gen_1"))))

        let recovered = GenUiSubmissionAuthority(archive: archive)
        XCTAssertFalse(recovered.isHeld(thread, blockId: "gen_1"))
        XCTAssertNil(recovered.beginRecovery(thread))

        recovered.holdThread(thread)
        let ambiguous = GenUiSubmissionAuthority(archive: archive)
        XCTAssertTrue(ambiguous.isHeld(thread, blockId: "gen_2"))
        XCTAssertTrue(try recover(ambiguous, with: list(content("gen_2"))))
        XCTAssertFalse(ambiguous.isHeld(thread, blockId: "gen_2"))
        XCTAssertTrue(GenUiSubmissionAuthority(archive: archive).isHeld(thread, blockId: "gen_2"))
    }

    @MainActor
    func testARestartNeverRepeatsASubmission() throws {
        let archive = makeArchive()
        let open = try list(content("gen_1"), content("gen_2"))
        let first = GenUiSubmissionAuthority(archive: archive)
        XCTAssertTrue(first.beginSubmission(thread, blockId: "gen_1"))
        XCTAssertTrue(first.beginSubmission(thread, blockId: "gen_2"))
        first.finishSubmission(thread, blockId: "gen_2", accepted: true)
        let shown = play([try card("gen_2")], on: first)
        XCTAssertTrue(first.isHeld(try XCTUnwrap(shown.activities.first), in: thread))

        let restarted = GenUiSubmissionAuthority(archive: archive)
        XCTAssertFalse(restarted.beginSubmission(thread, blockId: "gen_1"))
        XCTAssertFalse(restarted.beginSubmission(thread, blockId: "gen_2"))
        XCTAssertTrue(try recover(restarted, with: open))
        XCTAssertTrue(restarted.beginSubmission(thread, blockId: "gen_1"))
        XCTAssertFalse(restarted.beginSubmission(thread, blockId: "gen_2"))
    }

    @MainActor
    func testAHealthyCardIsNeitherHeldNorStored() throws {
        let archive = makeArchive()
        let authority = GenUiSubmissionAuthority(archive: archive)
        let state = play([try card("gen_1"), try card("gen_1", title: "수정")], on: authority)
        XCTAssertFalse(authority.isHeld(try XCTUnwrap(state.activities.first), in: thread))
        XCTAssertNil(authority.beginRecovery(thread))
        XCTAssertEqual(archive.load(), [])
    }

    @MainActor
    func testAnOlderOpenFrameCannotReopenACardTheServerClosed() throws {
        for status in ["submitted", "dismissed", "expired"] {
            let authority = GenUiSubmissionAuthority()
            let closed = play([
                try card("gen_1"), try frame("genui:gen_1", content: content("gen_1", status: status))
            ], on: authority)
            XCTAssertTrue(authority.isHeld(try XCTUnwrap(closed.activities.first), in: thread), status)
            let replayed = authority.receive(try card("gen_1"), in: thread, state: closed)
            XCTAssertTrue(authority.isHeld(try XCTUnwrap(replayed.activities.first), in: thread), status)
            XCTAssertFalse(authority.beginSubmission(thread, blockId: "gen_1"), status)
        }
    }

    @MainActor
    func testAFailedSubmissionWaitsForTheServerState() throws {
        let authority = GenUiSubmissionAuthority()
        XCTAssertTrue(authority.beginSubmission(thread, blockId: "gen_1"))
        authority.finishSubmission(thread, blockId: "gen_1", accepted: false)
        XCTAssertFalse(authority.beginSubmission(thread, blockId: "gen_1"))
        XCTAssertFalse(authority.isHeld(thread, blockId: "gen_2"))
        XCTAssertTrue(try recover(authority, with: list(content("gen_1"))))
        XCTAssertTrue(authority.beginSubmission(thread, blockId: "gen_1"))
    }

    @MainActor
    func testASubmissionIsNotRepeatedByRecovery() throws {
        let authority = GenUiSubmissionAuthority()
        let open = try list(content("gen_1"))
        XCTAssertTrue(authority.beginSubmission(thread, blockId: "gen_1"))
        XCTAssertFalse(authority.beginSubmission(thread, blockId: "gen_1"))
        authority.holdThread(thread)
        XCTAssertTrue(try recover(authority, with: open))
        XCTAssertTrue(authority.isHeld(thread, blockId: "gen_1"))

        let duringSubmission = try XCTUnwrap(authority.beginRecovery(thread))
        authority.finishSubmission(thread, blockId: "gen_1", accepted: false)
        XCTAssertFalse(authority.finishRecovery(duringSubmission, with: open))
        XCTAssertFalse(authority.beginSubmission(thread, blockId: "gen_1"))

        XCTAssertTrue(try recover(authority, with: open))
        XCTAssertTrue(authority.beginSubmission(thread, blockId: "gen_1"))
        authority.finishSubmission(thread, blockId: "gen_1", accepted: true)
        XCTAssertTrue(try recover(authority, with: open))
        XCTAssertFalse(authority.beginSubmission(thread, blockId: "gen_1"))
    }

    func testOnlyACompleteListOfThisBotIsReadable() throws {
        let one = content("gen_1")
        let broken = [
            "", "{}", #"{"blocks":null}"#, #"{"blocks":[\#(one)"#, #"{"blocks":[\#(one),\#(one)]}"#,
            #"{"blocks":[\#(one)],"blocks":[]}"#, #"{"blocks":[\#(one),null]}"#,
            #"{"blocks":[\#(one),\#(content("gen_2", bot: "bot-b"))]}"#,
            #"{"blocks":[\#(one),{"blockId":"gen_2","status":"open"}]}"#,
            #"{"blocks":[\#(one),{"botId":"bot-a","status":"open"}]}"#,
            #"{"blocks":[\#(content("gen_1", extra: #","status":"submitted""#))]}"#
        ]
        for body in broken {
            XCTAssertNil(GenUiCardList(data: Data(body.utf8), botId: "bot-a"), body)
        }
        XCTAssertEqual(try list(one, content("gen_2")).cards.map(\.isOpen), [true, true])
        XCTAssertEqual(try list().cards, [])
        let closed = [
            content("gen_1", status: "submitted"), content("gen_1", extra: #","approvalId":"apr_1""#),
            content("gen_1", extra: #","submittedValues":{}"#)
        ]
        for entry in closed {
            XCTAssertEqual(try list(entry).cards.map(\.isOpen), [false], entry)
        }
    }

    func testTheStreamReportsAnUnreadableCardWithoutReportingOtherDamage() async throws {
        let missingId = #"{"type":"ACTIVITY_SNAPSHOT","activityType":"genui","content":{}}"#
        let otherDamage = #"{"type":"ACTIVITY_SNAPSHOT","activityType":"note"}"#
        let valid = #"{"type":"RUN_STARTED","threadId":"b1","runId":"r1","timestamp":1}"#
        CardRecoveryURLProtocol.configure(body: [otherDamage, missingId, valid].map { "data: \($0)\n\n" }.joined())
        let client = URLSessionAgUiStreamClient(
            session: CardRecoveryURLProtocol.makeSession(), reconnectPolicy: AgUiReconnectPolicy(maxAttempts: 0)
        )
        let url = try XCTUnwrap(URL(string: "http://127.0.0.1:4317/api/ag-ui/bots/b1/stream"))
        var outputs: [AgUiStreamOutput] = []
        for await output in client.stream(url: url, bearerToken: nil) {
            if case .status = output { continue }
            outputs.append(output)
        }
        XCTAssertEqual(outputs.count, 2)
        XCTAssertEqual(outputs.first, .unverifiedGenUi)
        guard case .event? = outputs.last else { return XCTFail("the next valid event must still arrive") }
    }

    @MainActor
    private func makeStore(
        scope: MobileScope = .standard, token: String? = "cds_test_token"
    ) async throws -> (store: RemoteProfileStore, host: RemoteHostProfile, api: AgentFlowAPIClient) {
        let api = AgentFlowAPIClient(session: CardRecoveryURLProtocol.makeSession())
        let store = RemoteProfileStore(tokenStore: CardRecoveryTokenStore(), apiClient: api)
        let host = RemoteHostProfile(
            id: thread.hostId, label: "Desk", baseURL: try XCTUnwrap(URL(string: thread.hostId)), scope: scope
        )
        try await store.saveProfile(host, bearerToken: token)
        _ = try await store.selectProfile(id: host.id)
        return (store, host, api)
    }

    @MainActor
    private func assertFetchFails(_ client: LiveGenUiCardClient, host: RemoteHostProfile, line: UInt = #line) async {
        do {
            _ = try await client.fetchGenUiCards(host: host, botId: "bot-a")
            XCTFail("an unusable answer must not become a card list", line: line)
        } catch {}
    }

    @MainActor
    func testTheCardListIsReadWithoutCacheFromTheWritableHostOnly() async throws {
        let (store, host, api) = try await makeStore()
        let client = LiveGenUiCardClient(apiClient: api, profileStore: store)
        let body = #"{"blocks":[\#(content("gen_1"))]}"#
        CardRecoveryURLProtocol.configure(body: body)
        let found = try await client.fetchGenUiCards(host: host, botId: "bot-a")
        XCTAssertEqual(found.cards.map(\.blockId), ["gen_1"])
        let request = try XCTUnwrap(CardRecoveryURLProtocol.requests.first)
        XCTAssertEqual(request.httpMethod, "GET")
        XCTAssertEqual(request.url?.path, "/api/bots/bot-a/genui")
        XCTAssertEqual(request.cachePolicy, .reloadIgnoringLocalCacheData)

        for (status, answer) in [(500, body), (206, body), (200, #"{"blocks":[{}]}"#)] {
            CardRecoveryURLProtocol.configure(status: status, body: answer)
            await assertFetchFails(client, host: host)
        }

        CardRecoveryURLProtocol.configure(body: body)
        let other = RemoteHostProfile(
            id: "https://other.tail.ts.net", label: "Other", baseURL: try XCTUnwrap(URL(string: "https://other.tail.ts.net"))
        )
        await assertFetchFails(client, host: other)
        let readonly = try await makeStore(scope: .readonly)
        await assertFetchFails(
            LiveGenUiCardClient(apiClient: readonly.api, profileStore: readonly.store), host: readonly.host
        )
        XCTAssertEqual(CardRecoveryURLProtocol.requests.count, 0)
    }

    @MainActor
    func testAHeldOrInFlightCardNeverReachesTheSubmitRoute() async throws {
        let (store, _, api) = try await makeStore()
        let authority = GenUiSubmissionAuthority()
        let repo = LiveAgentFlowRepository(
            apiClient: api, profileStore: store, signer: CardRecoverySigner(), genUiAuthority: authority
        )
        CardRecoveryURLProtocol.configure(
            status: 201, body: #"{"blockId":"gen_1","approvalId":"apr_1","cardId":"apr:apr_1"}"#
        )
        func isRefusedLocally() async -> Bool {
            do {
                _ = try await repo.submitGenUi(botId: "bot-a", blockId: "gen_1", values: [:])
                return false
            } catch {
                return CardRecoveryURLProtocol.requests.isEmpty
            }
        }
        authority.holdThread(thread)
        let isHeldRefused = await isRefusedLocally()
        XCTAssertTrue(isHeldRefused)

        XCTAssertTrue(try recover(authority, with: list(content("gen_1"))))
        XCTAssertTrue(authority.beginSubmission(thread, blockId: "gen_1"))
        let isSecondRefused = await isRefusedLocally()
        XCTAssertTrue(isSecondRefused)
        authority.finishSubmission(thread, blockId: "gen_1", accepted: false)

        XCTAssertTrue(try recover(authority, with: list(content("gen_1"))))
        let submission = try await repo.submitGenUi(botId: "bot-a", blockId: "gen_1", values: [:])
        XCTAssertEqual(submission.approvalId, "apr_1")
        XCTAssertEqual(CardRecoveryURLProtocol.requests.map { $0.url?.path }, ["/api/bots/bot-a/genui/gen_1/submit"])
        XCTAssertFalse(authority.beginSubmission(thread, blockId: "gen_1"))
    }

    private func makeOtherHost() throws -> RemoteHostProfile {
        let url = "https://other.tail.ts.net"
        return RemoteHostProfile(id: url, label: "Other", baseURL: try XCTUnwrap(URL(string: url)))
    }

    @MainActor
    func testASubmissionNeverMovesToAnotherHost() async throws {
        let (store, host, api) = try await makeStore()
        let authority = GenUiSubmissionAuthority()
        let repo = LiveAgentFlowRepository(
            apiClient: api, profileStore: store, signer: CardRecoverySigner(), genUiAuthority: authority
        )
        let other = try makeOtherHost()
        try await store.saveProfile(other, bearerToken: "cds_other_token")
        _ = try await store.selectProfile(id: other.id)
        CardRecoveryURLProtocol.configure(
            status: 201, body: #"{"blockId":"gen_1","approvalId":"apr_1","cardId":"apr:apr_1"}"#
        )
        do {
            _ = try await repo.submitGenUi(host: host, botId: "bot-a", blockId: "gen_1", values: [:])
            XCTFail("a card of another host must not be sent to the active host")
        } catch {
            XCTAssertEqual(error as? DomainError, .noActiveProfile)
        }
        XCTAssertEqual(CardRecoveryURLProtocol.requests.count, 0)

        _ = try await store.selectProfile(id: host.id)
        let sent = try await repo.submitGenUi(host: host, botId: "bot-a", blockId: "gen_1", values: [:])
        XCTAssertEqual(sent.approvalId, "apr_1")
        XCTAssertEqual(CardRecoveryURLProtocol.requests.map { $0.url?.host }, ["desk.tail.ts.net"])
    }

    @MainActor
    func testAHostWithoutATokenCanStillRecover() async throws {
        let (store, host, api) = try await makeStore(token: nil)
        CardRecoveryURLProtocol.configure(body: #"{"blocks":[\#(content("gen_1"))]}"#)
        let found = try await LiveGenUiCardClient(apiClient: api, profileStore: store)
            .fetchGenUiCards(host: host, botId: "bot-a")
        XCTAssertEqual(found.cards.map(\.isOpen), [true])
    }

    func testAHostBoundSubmissionKeepsItsHostAndIsSentOnce() throws {
        let host = try makeOtherHost()
        let intent = BotsIntent.submitGenUiOnHost(host: host, botId: "bot-a", blockId: "gen_1", values: ["a": "1"])
        let sent = BotsReducer().reduce(state: BotsState(), intent: intent)
        XCTAssertEqual(
            sent.effects, [.submitGenUiOnHost(host: host, botId: "bot-a", blockId: "gen_1", values: ["a": "1"])]
        )
        XCTAssertEqual(sent.state.pendingSubmissions, ["gen_1"])
        XCTAssertTrue(BotsReducer().reduce(state: sent.state, intent: intent).effects.isEmpty)
    }

    @MainActor
    func testRecoveredFormsAndChoicesUseTheServerValues() {
        let name = GenUiField(id: "name", label: "이름", value: "")
        let old = [name, GenUiField(id: "env", label: "환경", value: "dev"), GenUiField(id: "gone", label: "삭제", value: "x")]
        let new = [name, GenUiField(id: "env", label: "환경", value: "staging"), GenUiField(id: "added", label: "추가", value: "y")]
        XCTAssertEqual(
            GenUiFrameView.values(["name": "카페", "env": "prod", "gone": "z"], from: old, to: new),
            ["name": "카페", "env": "staging", "added": "y"]
        )

        let kept = GenUiOption(id: "a", title: "A", subtitle: "")
        let changed = GenUiOption(id: "b", title: "B", subtitle: "")
        let fresh = [kept, GenUiOption(id: "b", title: "B2", subtitle: ""), GenUiOption(id: "c", title: "C", subtitle: "", selected: true)]
        XCTAssertEqual(GenUiFrameView.selection(["a"], from: [kept, changed], to: fresh), ["a"])
        XCTAssertEqual(GenUiFrameView.selection(["b"], from: [kept, changed], to: fresh), ["c"])
    }

    @MainActor
    private func waitUntil(_ condition: @MainActor () -> Bool, line: UInt = #line) async throws {
        let deadline = Date().addingTimeInterval(2)
        while !condition() {
            guard Date() < deadline else { return XCTFail("condition was not met", line: line) }
            try await Task.sleep(for: .milliseconds(5))
        }
    }

    @MainActor
    private func held(in view: BotLiveStreamViewModel) -> [Bool] {
        view.sessionState.activities.map { view.isSubmissionHeld($0) }
    }

    @MainActor
    private func makeLiveView(
        store: RemoteProfileStore? = nil, authority: GenUiSubmissionAuthority = GenUiSubmissionAuthority()
    ) async throws -> (view: BotLiveStreamViewModel, stream: CardRecoveryStream, cards: CardRecoveryClient) {
        var profiles = store
        if profiles == nil { profiles = try await makeStore().store }
        let stream = CardRecoveryStream()
        let cards = CardRecoveryClient()
        let view = BotLiveStreamViewModel(
            client: stream, progressClient: stream, profileStore: try XCTUnwrap(profiles), cardClient: cards,
            cardAuthority: authority,
            recoveryPolicy: AgUiReconnectPolicy(initialDelaySeconds: 0, maxDelaySeconds: 0, maxAttempts: 1)
        )
        view.connect(botId: "bot-a", runId: nil)
        try await waitUntil { stream.isSubscribed }
        stream.emit(.status(.connected))
        stream.emit(.event(try card("gen_1")))
        stream.emit(.event(try card("gen_2")))
        try await waitUntil { view.sessionState.activities.count == 2 }
        XCTAssertEqual(held(in: view), [false, false])
        XCTAssertEqual(cards.requestCount, 0)
        return (view, stream, cards)
    }

    @MainActor
    func testTheLiveViewReleasesOnlyOpenCardsItAlreadyShows() async throws {
        let (view, stream, cards) = try await makeLiveView()
        let before = view.sessionState.activities
        stream.emit(.unverifiedGenUi)
        try await waitUntil { cards.requestCount == 1 }
        XCTAssertEqual(view.sessionState.activities, before)
        XCTAssertEqual(held(in: view), [true, true])

        cards.answerOldest(.success(try list(content("gen_1", title: "최신"), content("gen_new"))))
        try await waitUntil { held(in: view) == [false, true] }
        XCTAssertEqual(view.sessionState.activities.map(\.id), before.map(\.id))
        XCTAssertEqual(view.sessionState.activities.first?.content["title"], .string("최신"))
        XCTAssertEqual(view.sessionState.activities.last, before.last)
        view.disconnect()
    }

    @MainActor
    func testTheLiveViewAsksAgainWhenDamageArrivesDuringARequest() async throws {
        let (view, stream, cards) = try await makeLiveView()
        stream.emit(.unverifiedGenUi)
        try await waitUntil { cards.requestCount == 1 }
        stream.emit(.unverifiedGenUi)
        stream.emit(.status(.reconnecting(attempt: 1)))
        try await waitUntil { view.sessionState.connectionStatus == .reconnecting(attempt: 1) }
        XCTAssertEqual(cards.requestCount, 1)

        let open = try list(content("gen_1"), content("gen_2"))
        cards.answerOldest(.success(open))
        try await waitUntil { cards.requestCount == 2 }
        XCTAssertEqual(held(in: view), [true, true])
        cards.answerOldest(.success(open))
        try await waitUntil { held(in: view) == [false, false] }
        view.disconnect()
    }

    @MainActor
    func testTheLiveViewStaysHeldOfflineAndRecoversOnceOnline() async throws {
        let (view, stream, cards) = try await makeLiveView()
        stream.emit(.unverifiedGenUi)
        try await waitUntil { cards.requestCount == 1 }
        cards.answerOldest(.failure(URLError(.notConnectedToInternet)))
        stream.emit(.status(.reconnecting(attempt: 1)))
        try await waitUntil { view.sessionState.connectionStatus == .reconnecting(attempt: 1) }
        XCTAssertEqual(held(in: view), [true, true])

        stream.emit(.status(.connected))
        try await waitUntil { cards.requestCount == 2 }
        stream.emit(.event(try card("gen_1", title: "재생")))
        try await waitUntil { view.sessionState.activities.first?.content["title"] == .string("재생") }
        XCTAssertEqual(held(in: view), [true, true])

        let open = try list(content("gen_1"), content("gen_2"))
        cards.answerOldest(.success(open))
        try await waitUntil { cards.requestCount == 3 }
        cards.answerOldest(.success(open))
        try await waitUntil { held(in: view) == [false, false] }
        view.disconnect()
        cards.finish()
    }

    @MainActor
    func testASwitchedHostNeverInheritsCardsOrDamageOfTheOldStream() async throws {
        let (store, host, _) = try await makeStore()
        let authority = GenUiSubmissionAuthority()
        let (view, stream, cards) = try await makeLiveView(store: store, authority: authority)
        let shown = try XCTUnwrap(view.sessionState.activities.first)
        let other = try makeOtherHost()
        XCTAssertFalse(view.isSubmissionHeld(shown, onHost: host.id))
        XCTAssertTrue(view.isSubmissionHeld(shown, onHost: other.id))

        try await store.saveProfile(other, bearerToken: "cds_other_token")
        _ = try await store.selectProfile(id: other.id)
        stream.emit(.unverifiedGenUi)
        try await waitUntil { cards.requestCount == 1 }
        XCTAssertTrue(authority.isHeld(thread, blockId: "gen_1"))
        XCTAssertFalse(authority.isHeld(GenUiThread(hostId: other.id, botId: "bot-a"), blockId: "gen_1"))

        view.reconnect()
        try await waitUntil { stream.subscribedHosts == ["desk.tail.ts.net", "other.tail.ts.net"] }
        XCTAssertEqual(view.sessionState.activities, [])
        cards.answerOldest(.success(try list(content("gen_1"))))
        stream.emit(.event(try card("gen_1")))
        try await waitUntil { view.sessionState.activities.count == 1 }
        XCTAssertEqual(held(in: view), [false])
        XCTAssertTrue(authority.isHeld(thread, blockId: "gen_1"))
        view.disconnect()
    }

    @MainActor
    func testARestartedViewReadsTheServerBeforeItReopensAReplayedCard() async throws {
        let archive = makeArchive()
        GenUiSubmissionAuthority(archive: archive).holdThread(thread)
        let (store, _, _) = try await makeStore()
        let stream = CardRecoveryStream()
        let cards = CardRecoveryClient()
        let view = BotLiveStreamViewModel(
            client: stream, progressClient: stream, profileStore: store, cardClient: cards,
            cardAuthority: GenUiSubmissionAuthority(archive: archive),
            recoveryPolicy: AgUiReconnectPolicy(initialDelaySeconds: 0, maxDelaySeconds: 0, maxAttempts: 1)
        )
        view.connect(botId: "bot-a", runId: nil)
        try await waitUntil { stream.isSubscribed }
        stream.emit(.event(try card("gen_1", title: "재생")))
        try await waitUntil { cards.requestCount == 1 }
        XCTAssertEqual(held(in: view), [true])
        cards.answerOldest(.success(try list(content("gen_1", title: "최신"))))
        try await waitUntil { held(in: view) == [false] }
        XCTAssertEqual(view.sessionState.activities.first?.content["title"], .string("최신"))
        view.disconnect()
    }
}
