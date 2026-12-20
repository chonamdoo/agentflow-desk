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
        _ block: String, bot: String = "bot-a", status: String = "open", title: String = "신청",
        fields: String = #"[{"id":"env","label":"환경","value":"dev"}]"#, extra: String = ""
    ) -> String {
        #"{"blockId":"\#(block)","botId":"\#(bot)","status":"\#(status)","kind":"form","title":"\#(title)","fields":\#(fields)\#(extra)}"#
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

        XCTAssertEqual(state.activities, play([try card("gen_1"), try card("gen_2")], on: GenUiSubmissionAuthority()).activities)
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

    private func decode(_ raw: String) throws -> AgUiEvent {
        try SseLineParser.decodeAgUiEvent(from: SseFrame(data: raw))
    }

    private func savedSnapshot(_ rest: String, owner: String? = nil) -> String {
        let route = owner.map { #""botId":"\#($0)","# } ?? ""
        return #"{"type":"ACTIVITY_SNAPSHOT","activityType":"genui",\#(route)"messageId":"genui:saved","content":\#(rest)"#
    }

    private func savedChoice(owner: String?) throws -> AgUiEvent {
        let choice = #"{"kind":"choice_list","title":"t","options":[{"id":"a","title":"A"}]},"timestamp":3}"#
        return try decode(savedSnapshot(choice, owner: owner))
    }

    @MainActor
    func testAMixedOwnerCreatesNoCardAndHoldsItsBotUntilAFullRead() throws {
        for time in ["1", "null"] {
            let raw = savedSnapshot(#"{"botId":"bot-a","botId":null},"timestamp":\#(time)}"#)
            let direct = try decode(raw)
            let restored = try decode(String(decoding: try JSONEncoder().encode(direct), as: UTF8.self))
            for (path, damage) in [("direct", direct), ("restored", restored)] {
                for owner in ["bot-a", "bot-b", nil] {
                    let name = "\(time) \(path) \(owner ?? "none")"
                    let authority = GenUiSubmissionAuthority()
                    let before = play([try card("second")], on: authority)
                    XCTAssertFalse(authority.isHeld(thread, blockId: "second"), name)

                    let damaged = authority.receive(damage, in: thread, state: before)
                    XCTAssertEqual(damaged, before, name)
                    XCTAssertFalse(authority.beginSubmission(thread, blockId: "saved"), name)
                    XCTAssertFalse(authority.beginSubmission(thread, blockId: "second"), name)
                    let other = GenUiThread(hostId: thread.hostId, botId: "bot-b")
                    XCTAssertTrue(authority.beginSubmission(other, blockId: "saved"), name)

                    let reopened = authority.receive(try savedChoice(owner: owner), in: thread, state: damaged)
                    if owner == "bot-b" {
                        XCTAssertEqual(reopened, damaged, name)
                        XCTAssertEqual(reopened, before, name)
                        XCTAssertNil(reopened.activities.first { $0.id == "genui:saved" }, name)
                        XCTAssertFalse(authority.beginSubmission(thread, blockId: "saved"), name)
                        XCTAssertFalse(authority.beginSubmission(thread, blockId: "second"), name)

                        XCTAssertTrue(try recover(authority, with: list(content("second"))), name)
                        XCTAssertFalse(authority.isHeld(thread, blockId: "second"), name)
                        XCTAssertTrue(authority.isHeld(thread, blockId: "saved"), name)
                        continue
                    }

                    let shown = try XCTUnwrap(reopened.activities.first { $0.id == "genui:saved" }, name)
                    let block = try XCTUnwrap(GenUiActivityMapper.block(from: shown, agentName: ""), name)
                    XCTAssertEqual(block.rawKind, "choice_list", name)
                    XCTAssertEqual(block.options.map(\.id), ["a"], name)
                    XCTAssertEqual(shown.boundBotId, owner, name)
                    XCTAssertTrue(authority.isHeld(shown, in: thread), name)
                    XCTAssertFalse(authority.beginSubmission(thread, blockId: "saved"), name)
                    XCTAssertFalse(authority.beginSubmission(thread, blockId: "second"), name)

                    XCTAssertTrue(try recover(authority, with: list(content("second"))), name)
                    XCTAssertFalse(authority.isHeld(thread, blockId: "second"), name)
                    XCTAssertTrue(authority.isHeld(shown, in: thread), name)
                    XCTAssertTrue(try recover(authority, with: list(content("saved"), content("second"))), name)
                    XCTAssertFalse(authority.isHeld(shown, in: thread), name)
                }
            }
        }
    }

    func testBotUnscopedRawFrameRecoveryStillReopensForAnotherBot() throws {
        let raw = savedSnapshot(#"{"botId":"bot-a","botId":null},"timestamp":1}"#)
        let direct = try decode(raw)
        let restored = try decode(String(decoding: try JSONEncoder().encode(direct), as: UTF8.self))
        for (path, damage) in [("direct", direct), ("restored", restored)] {
            let marker = AgUiStateReducer.apply(damage, to: AgUiSessionState())
            let rejectedMarker = try XCTUnwrap(marker.activities.first { $0.id == "genui:saved" }, path)
            XCTAssertTrue(rejectedMarker.isRejected, path)
            XCTAssertNil(rejectedMarker.boundBotId, path)

            let reopened = AgUiStateReducer.apply(try savedChoice(owner: "bot-b"), to: marker)
            let shown = try XCTUnwrap(reopened.activities.first { $0.id == "genui:saved" }, path)
            let block = try XCTUnwrap(GenUiActivityMapper.block(from: shown, agentName: ""), path)
            XCTAssertFalse(shown.isRejected, path)
            XCTAssertEqual(shown.boundBotId, "bot-b", path)
            XCTAssertEqual(block.rawKind, "choice_list", path)
            XCTAssertEqual(block.options.map(\.id), ["a"], path)
        }
    }

    @MainActor
    func testOuterValidBotWithMixedContentOwnerHoldsTheWholeThread() throws {
        XCTAssertEqual(GenUiOwner.resolve(outer: .valid("bot-a"), content: ["bot-a", nil]), .unreadable)
        XCTAssertEqual(GenUiOwner.resolve(outer: .valid("bot-a"), content: ["bot-b", nil]), .conflict)
        XCTAssertEqual(GenUiOwner.resolve(outer: .valid("bot-a"), content: ["bot-a"]), .valid("bot-a"))
        XCTAssertEqual(GenUiOwner.resolve(outer: .valid("bot-a"), content: [nil]), .valid("bot-a"))

        for time in ["1", "null"] {
            let raw = savedSnapshot(#"{"botId":"bot-a","botId":null},"timestamp":\#(time)}"#, owner: "bot-a")
            let direct = try decode(raw)
            let restored = try decode(String(decoding: try JSONEncoder().encode(direct), as: UTF8.self))
            for (path, damage) in [("direct", direct), ("restored", restored)] {
                let name = "mixed-outer \(time) \(path)"
                let authority = GenUiSubmissionAuthority()
                let before = play([try card("saved"), try card("second")], on: authority)
                let after = authority.receive(damage, in: thread, state: before)
                XCTAssertEqual(after, before, name)
                XCTAssertFalse(authority.beginSubmission(thread, blockId: "saved"), name)
                XCTAssertFalse(authority.beginSubmission(thread, blockId: "second"), name)
                let other = GenUiThread(hostId: thread.hostId, botId: "bot-b")
                XCTAssertTrue(authority.beginSubmission(other, blockId: "saved"), name)
            }
        }

        let conflicting = savedSnapshot(#"{"botId":"bot-b","botId":null},"timestamp":1}"#, owner: "bot-a")
        XCTAssertThrowsError(try decode(conflicting)) { error in
            XCTAssertEqual(error as? GenUiEnvelopeError, .untrustedIdentity)
        }

        let singleNullContent = savedSnapshot(#"{"botId":null},"timestamp":null}"#, owner: "bot-a")
        let singleMatchingContent = savedSnapshot(#"{"botId":"bot-a"},"timestamp":null}"#, owner: "bot-a")
        for control in [singleNullContent, singleMatchingContent] {
            let authority = GenUiSubmissionAuthority()
            let before = play([try card("saved"), try card("second")], on: authority)
            let after = authority.receive(try decode(control), in: thread, state: before)
            XCTAssertEqual(after.activities, before.activities, control)
            XCTAssertFalse(authority.beginSubmission(thread, blockId: "saved"), control)
            XCTAssertTrue(authority.beginSubmission(thread, blockId: "second"), control)
        }

        let cleanAuthority = GenUiSubmissionAuthority()
        let cleanState = play([try card("saved"), try card("second")], on: cleanAuthority)
        XCTAssertEqual(cleanState.activities.count, 2)
        XCTAssertTrue(cleanAuthority.beginSubmission(thread, blockId: "saved"))
        XCTAssertTrue(cleanAuthority.beginSubmission(thread, blockId: "second"))
    }

    @MainActor
    func testADamagedFrameWithOneReadableTargetHoldsOnlyThatCard() throws {
        let definite = [
            #"{"meta":{"messageId":"genui:other"}}"#, #"{"meta":{"note":"genui:other"}}"#,
            #"{"meta":{"messageId":"genui:other"}},"timestamp":2"#, #"{"botId":"bot-a"},"timestamp":null}"#
        ].map { savedSnapshot($0) }
        for raw in definite {
            for owner in ["bot-a", nil] {
                let authority = GenUiSubmissionAuthority()
                let before = play([try savedChoice(owner: owner), try card("second")], on: authority)
                let after = authority.receive(try decode(raw), in: thread, state: before)
                XCTAssertEqual(after.activities, before.activities, raw)
                XCTAssertFalse(authority.beginSubmission(thread, blockId: "saved"), raw)
                XCTAssertTrue(authority.beginSubmission(thread, blockId: "second"), raw)
            }
            XCTAssertTrue(play([try decode(raw)], on: GenUiSubmissionAuthority()).activities.isEmpty, raw)
        }
    }

    @MainActor
    func testAnotherBotsFrameNeitherHoldsNorReleasesThisThread() throws {
        let authority = GenUiSubmissionAuthority()
        let before = play([try card("gen_1")], on: authority)
        let afterReject = authority.receive(try frame("genui:gen_1", bot: "bot-b", content: rejected), in: thread, state: before)
        XCTAssertEqual(afterReject, before)
        XCTAssertFalse(authority.isHeld(thread, blockId: "gen_1"))

        let afterForeignCard = authority.receive(try card("gen_2", bot: "bot-b"), in: thread, state: before)
        XCTAssertEqual(afterForeignCard, before)
        XCTAssertTrue(play([try card("gen_1", bot: "bot-b")], on: authority).activities.isEmpty)

        let unscopedForeign = AgUiStateReducer.apply(try card("gen_1", bot: "bot-b"), to: AgUiSessionState())
        authority.holdThread(thread)
        XCTAssertTrue(try recover(authority, with: list(content("gen_1"))))
        XCTAssertFalse(authority.isHeld(thread, blockId: "gen_1"))
        XCTAssertTrue(authority.isHeld(try XCTUnwrap(unscopedForeign.activities.first), in: thread))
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
        let withBadConversation = #"{"blocks":[\#(content("gen_1", extra: #","conversationId":"c1""#)),\#(content("gen_4", extra: #","conversationId":7"#))]}"#
        XCTAssertNil(GenUiCardList(data: Data(withBadConversation.utf8), botId: "bot-a"))

        let authority = GenUiSubmissionAuthority()
        authority.holdThread(thread)
        XCTAssertTrue(try recover(authority, with: list(
            content("gen_1", extra: #","conversationId":"c1""#),
            content("gen_2", extra: #","conversationId":"c2""#),
            content("gen_3", extra: #","conversationId":null"#)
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

    @MainActor
    func testAnAcceptedCardIsNeverSentTwiceOnAHealthyThread() async throws {
        let (store, host, api) = try await makeStore()
        let authority = GenUiSubmissionAuthority()
        let repo = LiveAgentFlowRepository(
            apiClient: api, profileStore: store, signer: CardRecoverySigner(), genUiAuthority: authority
        )
        CardRecoveryURLProtocol.configure(
            status: 201, body: #"{"blockId":"gen_1","approvalId":"apr_1","cardId":"apr:apr_1"}"#
        )
        _ = try await repo.submitGenUi(host: host, botId: "bot-a", blockId: "gen_1", values: ["env": "dev"])
        do {
            _ = try await repo.submitGenUi(host: host, botId: "bot-a", blockId: "gen_1", values: ["env": "dev"])
            XCTFail("an accepted card must not be sent again")
        } catch {}
        XCTAssertEqual(CardRecoveryURLProtocol.requests.count, 1)
        XCTAssertTrue(authority.beginSubmission(thread, blockId: "gen_2"))
        XCTAssertTrue(authority.beginSubmission(GenUiThread(hostId: host.id, botId: "bot-b"), blockId: "gen_1"))
    }

    @MainActor
    func testAnOlderFrameAfterRecoveryHoldsTheCardUntilTheNextRead() throws {
        let older = try card("gen_1", title: "이전")
        for holdsThread in [false, true] {
            let authority = GenUiSubmissionAuthority()
            var events = [try card("gen_1"), try card("gen_2")]
            if !holdsThread { events.append(try frame("genui:gen_1", content: rejected)) }
            var state = play(events, on: authority)
            if holdsThread { authority.holdThread(thread) }
            let open = try list(content("gen_1"), content("gen_2"))
            XCTAssertTrue(try recover(authority, with: open))

            state = authority.receive(try card("gen_1"), in: thread, state: state)
            XCTAssertFalse(authority.isHeld(thread, blockId: "gen_1"))
            state = authority.receive(older, in: thread, state: state)
            XCTAssertEqual(state.activities.map { authority.isHeld($0, in: thread) }, [true, false])
            XCTAssertFalse(authority.beginSubmission(thread, blockId: "gen_1"))
            state = authority.receive(try card("gen_1"), in: thread, state: state)
            XCTAssertTrue(authority.isHeld(thread, blockId: "gen_1"))

            XCTAssertTrue(try recover(authority, with: open))
            XCTAssertTrue(authority.beginSubmission(thread, blockId: "gen_1"))
        }
    }

    @MainActor
    func testARecoveredCardTheServerClosedIsNotReopenedByAReplay() throws {
        for status in ["submitted", "dismissed"] {
            let authority = GenUiSubmissionAuthority()
            var state = play([try card("gen_1"), try frame("genui:gen_1", content: rejected)], on: authority)
            XCTAssertTrue(try recover(authority, with: list(content("gen_1"))))
            _ = authority.receive(try frame("genui:gen_2", content: rejected), in: thread, state: state)
            XCTAssertTrue(try recover(authority, with: list(content("gen_1", status: status))))
            state = authority.receive(try card("gen_1"), in: thread, state: state)
            XCTAssertTrue(authority.isHeld(try XCTUnwrap(state.activities.first), in: thread), status)
            XCTAssertFalse(authority.beginSubmission(thread, blockId: "gen_1"), status)
        }
    }

    @MainActor
    func testUpdatesOfAnotherCardDoNotStarveRecovery() throws {
        let authority = GenUiSubmissionAuthority()
        let state = play([try card("gen_1"), try card("gen_2")], on: authority)
        authority.holdThread(thread)
        let ticket = try XCTUnwrap(authority.beginRecovery(thread))
        _ = authority.receive(try card("gen_2", title: "수정"), in: thread, state: state)

        let answer = try list(content("gen_1"), content("gen_2"))
        XCTAssertEqual(authority.freshCards(in: answer, for: ticket)?.cards.map(\.blockId), ["gen_1"])
        XCTAssertFalse(authority.finishRecovery(ticket, with: answer))
        XCTAssertFalse(authority.isHeld(thread, blockId: "gen_1"))
        XCTAssertTrue(authority.isHeld(thread, blockId: "gen_2"))
    }

    @MainActor
    func testAStrippedOpenFormNeitherReleasesNorReplacesTheCard() throws {
        let nested = #","content":{"title":"신청"}"#
        let conflict = #","payload":{"fields":[{"id":"other","label":"다른 값"}]}"#
        let stripped = [
            content("gen_1", fields: "[]"), content("gen_1", fields: "null"),
            content("gen_1", fields: #"[{"id":"env","label":"환경"},{"id":"gone"}]"#),
            content("gen_1", extra: nested), content("gen_1", extra: conflict),
            content("gen_1", extra: #","submitLabel":"승인""#)
        ]
        for body in stripped {
            let mixed = #"{"blocks":[\#(body),\#(content("gen_2"))]}"#
            XCTAssertNil(GenUiCardList(data: Data(mixed.utf8), botId: "bot-a"), body)
        }
    }

    @MainActor
    func testARecoveryListWithAnyDamagedOrRejectedCardIsRejectedAsAWhole() async throws {
        let valid = content("gen_2")
        let damagedEntries = [
            #"{"blockId":"gen_1","botId":"bot-a","status":"open","messages":[]}"#,
            #"{"blockId":"gen_1","botId":"bot-a","status":"open","components":[{"id":"root","component":"Unknown"}]}"#,
            content("gen_1", fields: "[]"),
            content("gen_1", extra: #","conversationId":7"#)
        ]
        for damaged in damagedEntries {
            for body in [
                #"{"blocks":[\#(damaged),\#(valid)]}"#,
                #"{"blocks":[\#(valid),\#(damaged)]}"#
            ] {
                XCTAssertNil(GenUiCardList(data: Data(body.utf8), botId: "bot-a"), body)
            }
        }

        let (store, host, api) = try await makeStore()
        let client = LiveGenUiCardClient(apiClient: api, profileStore: store)
        let authority = GenUiSubmissionAuthority()
        authority.holdThread(thread)
        let mixedBody = #"{"blocks":[\#(valid),{"blockId":"gen_1","botId":"bot-a","status":"open","messages":[]}]}"#
        CardRecoveryURLProtocol.configure(body: mixedBody)
        await assertFetchFails(client, host: host)
        XCTAssertTrue(authority.isHeld(thread, blockId: "gen_1"))
        XCTAssertTrue(authority.isHeld(thread, blockId: "gen_2"))

        let cleanBody = #"{"blocks":[\#(content("gen_1", status: "submitted")),\#(valid)]}"#
        CardRecoveryURLProtocol.configure(body: cleanBody)
        let clean = try await client.fetchGenUiCards(host: host, botId: "bot-a")
        XCTAssertEqual(clean.cards.map(\.isOpen), [false, true])
        XCTAssertTrue(try recover(authority, with: clean))
        XCTAssertTrue(authority.isHeld(thread, blockId: "gen_1"))
        XCTAssertFalse(authority.isHeld(thread, blockId: "gen_2"))

        let allOpen = try list(content("gen_1"), valid)
        XCTAssertTrue(try recover(authority, with: allOpen))
        XCTAssertFalse(authority.isHeld(thread, blockId: "gen_1"))
        XCTAssertFalse(authority.isHeld(thread, blockId: "gen_2"))
    }

    func testOnlyACompleteListOfThisBotIsReadable() throws {
        let one = content("gen_1")
        let broken = [
            "", "{}", #"{"blocks":null}"#, #"{"blocks":[\#(one)"#, #"{"blocks":[\#(one),\#(one)]}"#,
            #"{"blocks":[\#(one)],"blocks":[]}"#, #"{"blocks":[\#(one),null]}"#,
            #"{"blocks":[\#(one),\#(content("gen_2", bot: "bot-b"))]}"#,
            #"{"blocks":[\#(one),{"blockId":"gen_2","status":"open"}]}"#,
            #"{"blocks":[\#(one),{"botId":"bot-a","status":"open"}]}"#,
            #"{"blocks":[\#(one),\#(content(" gen_2 "))]}"#, #"{"blocks":[\#(one),\#(content(" gen_1 "))]}"#,
            #"{"blocks":[\#(one),\#(content("gen 2"))]}"#,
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
    func testAReadonlyHostNeverSendsACard() async throws {
        let (store, host, api) = try await makeStore(scope: .readonly)
        let authority = GenUiSubmissionAuthority()
        let repo = LiveAgentFlowRepository(
            apiClient: api, profileStore: store, signer: CardRecoverySigner(), genUiAuthority: authority
        )
        CardRecoveryURLProtocol.configure(
            status: 201, body: #"{"blockId":"gen_1","approvalId":"apr_1","cardId":"apr:apr_1"}"#
        )
        let refused = DomainError.serverRefused(code: "mobile_readonly", message: "읽기 전용 연결에서는 변경할 수 없습니다.")
        do {
            _ = try await repo.submitGenUi(botId: "bot-a", blockId: "gen_1", values: [:])
            XCTFail("a readonly host must not send a card")
        } catch {
            XCTAssertEqual(error as? DomainError, refused)
        }
        do {
            _ = try await repo.submitGenUi(host: host, botId: "bot-a", blockId: "gen_1", values: [:])
            XCTFail("a readonly host must not send a card")
        } catch {
            XCTAssertEqual(error as? DomainError, refused)
        }
        XCTAssertEqual(CardRecoveryURLProtocol.requests.count, 0)
        XCTAssertFalse(authority.isHeld(thread, blockId: "gen_1"))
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
        let key = GenUiSubmission.storageKey(hostId: host.id, botId: "bot-a", blockId: "gen_1")
        XCTAssertEqual(sent.state.pendingSubmissions, [key])
        XCTAssertTrue(BotsReducer().reduce(state: sent.state, intent: intent).effects.isEmpty)
    }

    func testPendingFailedAndAcceptedSubmissionsStayWithTheirHostAndBot() throws {
        let first = try makeOtherHost()
        let second = RemoteHostProfile(id: thread.hostId, label: "Desk", baseURL: try XCTUnwrap(URL(string: thread.hostId)))
        func submit(_ host: RemoteHostProfile, _ bot: String) -> BotsIntent {
            .submitGenUiOnHost(host: host, botId: bot, blockId: "gen_1", values: [:])
        }
        func key(_ host: RemoteHostProfile, _ bot: String) -> String {
            GenUiSubmission.storageKey(hostId: host.id, botId: bot, blockId: "gen_1")
        }
        let reducer = BotsReducer()
        let pending = reducer.reduce(state: BotsState(), intent: submit(first, "bot-a")).state
        let receipt = GenUiSubmission(blockId: "gen_1", approvalId: "apr_1", cardId: nil)
        let accepted = reducer.reduce(state: pending, intent: .genUiSubmitted(receipt, key: key(first, "bot-a"))).state
        XCTAssertEqual(accepted.pendingSubmissions, [])
        XCTAssertEqual(accepted.acceptedSubmissions, [key(first, "bot-a"): "apr_1"])
        for state in [pending, accepted] {
            XCTAssertTrue(reducer.reduce(state: state, intent: submit(first, "bot-a")).effects.isEmpty)
            XCTAssertEqual(reducer.reduce(state: state, intent: submit(first, "bot-b")).effects.count, 1)
            XCTAssertEqual(reducer.reduce(state: state, intent: submit(second, "bot-a")).effects.count, 1)
        }

        let both = reducer.reduce(state: pending, intent: submit(first, "bot-b")).state
        let failed = reducer.reduce(
            state: both, intent: .genUiFailed(blockId: "gen_1", message: "거절", key: key(first, "bot-b"))
        ).state
        XCTAssertEqual(failed.pendingSubmissions, [key(first, "bot-a")])
        XCTAssertEqual(failed.failedSubmissions, [key(first, "bot-b"): "거절"])
        XCTAssertNotEqual(
            GenUiSubmission.storageKey(hostId: "h", botId: "a:1", blockId: "b"),
            GenUiSubmission.storageKey(hostId: "h", botId: "a", blockId: ":1b")
        )
    }

    @MainActor
    func testRecoveryKeepsEditedFieldsAndRefreshesUntouchedOnes() {
        let name = GenUiField(id: "name", label: "이름", value: "")
        let old = [name, GenUiField(id: "env", label: "환경", value: "dev"), GenUiField(id: "gone", label: "삭제", value: "x")]
        let new = [name, GenUiField(id: "env", label: "환경", value: "staging"), GenUiField(id: "added", label: "추가", value: "y")]
        XCTAssertEqual(
            GenUiFrameView.values(["name": "카페", "env": "prod", "gone": "z"], from: old, to: new),
            ["name": "카페", "env": "prod", "added": "y"]
        )
        XCTAssertEqual(
            GenUiFrameView.values(["name": "", "env": "dev", "gone": "x"], from: old, to: new),
            ["name": "", "env": "staging", "added": "y"]
        )
        XCTAssertEqual(GenUiFrameView.values(["env": ""], from: old, to: new)["env"], "")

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
    func testSavedCardsLoadByHostBotAndConversationWithoutReplacingLiveOrReplaying() async throws {
        let (view, stream, cards) = try await makeLiveView()
        defer { view.disconnect(); cards.finish() }
        let initial = try XCTUnwrap(view.cardQuery)
        let first = Task { await view.refreshSavedCards() }
        try await waitUntil { cards.requestCount == 1 }
        view.requestCardRefresh()
        XCTAssertNotEqual(view.cardQuery, initial)
        let second = Task { await view.refreshSavedCards() }
        try await waitUntil { cards.requestCount == 2 }
        cards.answerOldest(.success(try list(content("stale"))))
        await first.value
        func visible(_ conversation: String? = nil, host: String? = nil, bot: String = "bot-a") -> [AgUiActivityItem] {
            view.visibleActivities(hostId: host ?? thread.hostId, botId: bot, conversationId: conversation)
        }
        XCTAssertEqual(visible().count, 2)
        cards.answerOldest(.success(try list(
            content("stored"), content("gen_1", title: "stale"), content("sent", status: "submitted"),
            content("other", extra: #","conversationId":"abc""#), content("closed", status: "cancelled")
        )))
        await second.value
        XCTAssertEqual(visible().map(\.id), ["genui:gen_1", "genui:gen_2", "genui:stored", "genui:sent"])
        XCTAssertEqual(visible().prefix(2).map(\.content), view.sessionState.activities.map(\.content))
        XCTAssertTrue(view.isSubmissionHeld(try XCTUnwrap(visible().last)))
        let stored = try XCTUnwrap(visible().first { $0.id == "genui:stored" })
        XCTAssertFalse(view.isSubmissionHeld(stored))
        let failed = Task { await view.refreshSavedCards() }
        try await waitUntil { cards.requestCount == 3 }
        cards.answerOldest(.failure(DomainError.networkFailure("offline")))
        await failed.value
        XCTAssertEqual(visible().count, 4)
        XCTAssertTrue(view.isSubmissionHeld(stored))
        XCTAssertEqual(visible("xyz").count, 2)
        XCTAssertEqual(visible(host: "other").count, 2)
        XCTAssertEqual(visible(bot: "bot-b").count, 2)
        view.updateActiveConversationId("abc")
        XCTAssertEqual(visible("abc").count, 2)
        let reload = Task { await view.refreshSavedCards() }
        try await waitUntil { cards.requestCount == 4 }
        cards.answerOldest(.success(try list(
            content("stored"), content("other", extra: #","conversationId":"abc""#)
        )))
        await reload.value
        XCTAssertEqual(visible("abc").map(\.id), ["genui:gen_1", "genui:gen_2", "genui:other"])
        let last = Task { await view.refreshSavedCards() }
        try await waitUntil { cards.requestCount == 5 }
        view.disconnect()
        XCTAssertNil(view.cardQuery)
        view.reconnect()
        try await waitUntil { stream.subscribedHosts.count == 2 }
        stream.emit(.status(.connected))
        try await waitUntil { view.cardQuery != nil }
        XCTAssertEqual(visible("abc").count, 2)
        cards.answerOldest(.success(try list(content("late", extra: #","conversationId":"abc""#))))
        await last.value
        XCTAssertEqual(visible("abc").count, 2)
    }

    @MainActor
    func testCanonicalEquivalentConversationIdsCannotShareSavedCards() async throws {
        let (view, _, cards) = try await makeLiveView()
        defer { view.disconnect(); cards.finish() }
        let first = "\u{e9}"
        let second = "e\u{301}"
        view.updateActiveConversationId(first)
        let query = try XCTUnwrap(view.cardQuery)
        let load = Task { await view.refreshSavedCards() }
        try await waitUntil { cards.requestCount == 1 }
        cards.answerOldest(.success(try list(content("exact", extra: #","conversationId":"\#(first)""#))))
        await load.value
        func saved(_ id: String) -> AgUiActivityItem? {
            view.visibleActivities(hostId: thread.hostId, botId: thread.botId, conversationId: id)
                .first { $0.id == "genui:exact" }
        }
        let original = try XCTUnwrap(saved(first))
        XCTAssertNil(saved(second))
        XCTAssertFalse(view.isSubmissionHeld(original))
        view.updateActiveConversationId(second)
        XCTAssertNotEqual(query, view.cardQuery)
        XCTAssertNil(saved(first))
        XCTAssertNil(saved(second))
        XCTAssertTrue(view.isSubmissionHeld(original))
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
    private func emit(_ raw: String, to stream: CardRecoveryStream) {
        do {
            stream.emit(.event(try SseLineParser.decodeAgUiEvent(from: SseFrame(data: raw))))
        } catch is GenUiEnvelopeError {
            stream.emit(.unverifiedGenUi)
        } catch {
            XCTFail("unexpected \(error)")
        }
    }

    @MainActor
    func testReportedRawDamageKeepsTheScreenAndHoldsOnlyWhatItNames() async throws {
        let head = #"{"type":"ACTIVITY_SNAPSHOT","activityType":"genui","messageId":"genui:gen_1","content":"#
        let cases: [(name: String, raw: String, held: [Bool])] = [
            ("A", head + #"{},"meta":1 2,"botId""#, [true, true]),
            ("B", head + #"{"meta":{"messageId":"genui:other"}}"#, [true, false]),
            ("C", head + #"{"botId":"bot-a","botId":null},"timestamp":1}"#, [true, true])
        ]
        for item in cases {
            let archive = makeArchive()
            let (view, stream, cards) = try await makeLiveView(authority: GenUiSubmissionAuthority(archive: archive))
            let before = view.sessionState.activities
            emit(item.raw, to: stream)
            try await waitUntil { cards.requestCount == 1 }
            XCTAssertEqual(view.sessionState.activities, before, item.name)
            XCTAssertEqual(held(in: view), item.held, item.name)

            cards.answerOldest(.failure(URLError(.notConnectedToInternet)))
            stream.emit(.status(.reconnecting(attempt: 1)))
            try await waitUntil { view.sessionState.connectionStatus == .reconnecting(attempt: 1) }
            XCTAssertEqual(view.sessionState.activities, before, item.name)
            XCTAssertEqual(held(in: view), item.held, item.name)

            let restarted = GenUiSubmissionAuthority(archive: archive)
            XCTAssertEqual(["gen_1", "gen_2"].map { restarted.isHeld(thread, blockId: $0) }, item.held, item.name)
            let other = GenUiThread(hostId: thread.hostId, botId: "bot-b")
            XCTAssertTrue(restarted.beginSubmission(other, blockId: "gen_1"), item.name)

            stream.emit(.status(.connected))
            try await waitUntil { cards.requestCount == 2 }
            cards.answerOldest(.success(try list(content("gen_1"), content("gen_2"))))
            try await waitUntil { held(in: view) == [false, false] }
            view.disconnect()
        }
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

    @MainActor
    func testAFrameNamingConflictingOrUnreadableBlockIdsHoldsTheWholeThread() throws {
        let conflictingSnapshot = try frame("genui:saved", content: content("other"))
        let nullBlockId = try frame("genui:saved", content: #"{"blockId":null,"botId":"bot-a","status":"open","kind":"form","title":"t","fields":[{"id":"a","label":"A"}]}"#)
        let numericBlockId = try frame("genui:saved", content: #"{"blockId":17,"botId":"bot-a","status":"open","kind":"form","title":"t","fields":[{"id":"a","label":"A"}]}"#)
        let blankBlockId = try frame("genui:saved", content: #"{"blockId":" ","botId":"bot-a","status":"open","kind":"form","title":"t","fields":[{"id":"a","label":"A"}]}"#)
        let conflictingPatch = try decode(#"{"type":"ACTIVITY_DELTA","activityType":"genui","botId":"bot-a","messageId":"genui:saved","patch":[{"op":"replace","path":"/blockId","value":"other"}],"timestamp":2}"#)
        let nullPatch = try decode(#"{"type":"ACTIVITY_DELTA","activityType":"genui","botId":"bot-a","messageId":"genui:saved","patch":[{"op":"replace","path":"/blockId","value":null}],"timestamp":2}"#)

        for (label, event) in [
            ("conflictingSnapshot", conflictingSnapshot),
            ("nullBlockId", nullBlockId),
            ("numericBlockId", numericBlockId),
            ("blankBlockId", blankBlockId),
            ("conflictingPatch", conflictingPatch),
            ("nullPatch", nullPatch)
        ] {
            let authority = GenUiSubmissionAuthority()
            let before = play([try card("saved"), try card("other")], on: authority)
            let after = authority.receive(event, in: thread, state: before)
            XCTAssertEqual(after, before, label)
            XCTAssertTrue(authority.isHeld(thread, blockId: "saved"), label)
            XCTAssertTrue(authority.isHeld(thread, blockId: "other"), label)
            XCTAssertFalse(authority.beginSubmission(thread, blockId: "saved"), label)
            XCTAssertFalse(authority.beginSubmission(thread, blockId: "other"), label)
            let otherBot = GenUiThread(hostId: thread.hostId, botId: "bot-b")
            XCTAssertFalse(authority.isHeld(otherBot, blockId: "saved"), label)
            XCTAssertTrue(authority.beginSubmission(otherBot, blockId: "saved"), label)
        }

        let matchingAuthority = GenUiSubmissionAuthority()
        let beforeMatching = play([try card("saved"), try card("other")], on: matchingAuthority)
        let matchingDamaged = try frame("genui:saved", content: #"{"blockId":"saved","botId":"bot-a","messages":[]}"#)
        let afterMatching = matchingAuthority.receive(matchingDamaged, in: thread, state: beforeMatching)
        XCTAssertEqual(afterMatching.activities, beforeMatching.activities)
        XCTAssertTrue(matchingAuthority.isHeld(thread, blockId: "saved"))
        XCTAssertFalse(matchingAuthority.isHeld(thread, blockId: "other"))
        XCTAssertFalse(matchingAuthority.beginSubmission(thread, blockId: "saved"))
        XCTAssertTrue(matchingAuthority.beginSubmission(thread, blockId: "other"))
    }

    @MainActor
    func testACorruptHoldArchiveFailsClosedUntilServerRecoveryWithoutOverwritingEvidence() throws {
        let payloads: [(String, Any)] = [
            ("corrupt-bytes", Data("not-valid-json".utf8)),
            ("wrong-type", "corrupt-string")
        ]
        for (label, value) in payloads {
            let suite = "genui-corrupt-archive-\(UUID().uuidString)"
            addTeardownBlock { UserDefaults.standard.removePersistentDomain(forName: suite) }
            let defaults = try XCTUnwrap(UserDefaults(suiteName: suite))
            defaults.set(value, forKey: GenUiHoldArchive.key)
            let archive = GenUiHoldArchive(suiteName: suite)
            XCTAssertEqual(archive.loadState(), .corrupt, label)

            let authority = GenUiSubmissionAuthority(archive: archive)
            let otherBot = GenUiThread(hostId: thread.hostId, botId: "bot-b")
            let state = play([try card("gen_1"), try card("gen_2")], on: authority)
            XCTAssertTrue(authority.isHeld(thread, blockId: "gen_1"), label)
            XCTAssertTrue(authority.isHeld(try XCTUnwrap(state.activities.first), in: thread), label)
            XCTAssertFalse(authority.beginSubmission(thread, blockId: "gen_1"), label)
            XCTAssertTrue(authority.isHeld(otherBot, blockId: "gen_1"), label)
            XCTAssertFalse(authority.beginSubmission(otherBot, blockId: "gen_1"), label)

            XCTAssertTrue(try recover(authority, with: list(content("gen_1"))), label)
            XCTAssertFalse(authority.isHeld(thread, blockId: "gen_1"), label)
            XCTAssertTrue(authority.isHeld(thread, blockId: "gen_2"), label)
            XCTAssertTrue(authority.beginSubmission(thread, blockId: "gen_1"), label)
            XCTAssertTrue(authority.isHeld(otherBot, blockId: "gen_1"), label)

            XCTAssertEqual(archive.loadState(), .corrupt, label)
            let restarted = GenUiSubmissionAuthority(archive: archive)
            XCTAssertTrue(restarted.isHeld(thread, blockId: "gen_1"), label)
            XCTAssertTrue(restarted.isHeld(otherBot, blockId: "gen_1"), label)
            XCTAssertFalse(restarted.beginSubmission(thread, blockId: "gen_1"), label)
            XCTAssertFalse(restarted.beginSubmission(otherBot, blockId: "gen_1"), label)
        }
    }

    @MainActor
    func testAnAcceptedSubmissionBlocksResubmissionWithoutTriggeringRecoveryReads() async throws {
        let archive = makeArchive()
        let authority = GenUiSubmissionAuthority(archive: archive)
        XCTAssertTrue(authority.beginSubmission(thread, blockId: "gen_1"))
        authority.finishSubmission(thread, blockId: "gen_1", accepted: true)

        XCTAssertTrue(authority.isHeld(thread, blockId: "gen_1"))
        XCTAssertFalse(authority.beginSubmission(thread, blockId: "gen_1"))
        XCTAssertNil(authority.beginRecovery(thread))
        let state = play([try card("gen_1"), try card("gen_2")], on: authority)
        XCTAssertTrue(authority.isHeld(try XCTUnwrap(state.activities.first), in: thread))
        XCTAssertFalse(authority.isHeld(try XCTUnwrap(state.activities.last), in: thread))
        XCTAssertNil(authority.beginRecovery(thread))
        XCTAssertTrue(authority.beginSubmission(thread, blockId: "gen_2"))

        let restarted = GenUiSubmissionAuthority(archive: archive)
        XCTAssertTrue(restarted.isHeld(thread, blockId: "gen_1"))
        XCTAssertFalse(restarted.beginSubmission(thread, blockId: "gen_1"))
        XCTAssertTrue(restarted.isHeld(thread, blockId: "gen_2"))
        XCTAssertTrue(try recover(restarted, with: list(content("gen_1"), content("gen_2"))))
        XCTAssertFalse(restarted.beginSubmission(thread, blockId: "gen_1"))
        XCTAssertTrue(restarted.beginSubmission(thread, blockId: "gen_2"))
        XCTAssertNil(restarted.beginRecovery(thread))

        let liveAuthority = GenUiSubmissionAuthority()
        let (view, stream, cards) = try await makeLiveView(authority: liveAuthority)
        XCTAssertTrue(liveAuthority.beginSubmission(thread, blockId: "gen_1"))
        liveAuthority.finishSubmission(thread, blockId: "gen_1", accepted: true)
        XCTAssertEqual(held(in: view), [true, false])
        stream.emit(.status(.connected))
        stream.emit(.event(try card("gen_2", title: "수정")))
        try await waitUntil { view.sessionState.activities.last?.content["title"] == .string("수정") }
        XCTAssertEqual(cards.requestCount, 0)
        view.disconnect()
    }
}
