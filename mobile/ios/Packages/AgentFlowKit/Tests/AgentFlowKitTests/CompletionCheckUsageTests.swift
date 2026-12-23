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

final class CompletionCheckUsageTests: XCTestCase {
    private let detailPath = "/api/sessions/s-1"
    private let usagePath = "/api/usage/sessions/s-1"
    private let totals = """
    {"turns":2,"totalTokens":18400,"inputTokens":18000,"outputTokens":400,"costUsd":0.31,
     "resolvedCostUsd":0.31,"estimatedCostUsd":0.31,"unpricedTurns":0}
    """

    private func check(_ id: String, _ autoTurnIds: String) -> String {
        """
        {"sessionId":"s-1","threadId":"th-1","turnId":"t-\(id)","position":1,"item":{"id":"\(id)","kind":"completion_check",
         "state":"reported","status":"passed","returnedCount":2,"maxReturns":3,"failures":[],"autoTurnIds":\(autoTurnIds)}}
        """
    }

    private func answer(_ completionChecks: String?, sessionId: String = "s-1") -> (Int, String) {
        let field = completionChecks.map { #","completionChecks":\#($0)"# } ?? ""
        return (200, """
        {"sessionId":"\(sessionId)","totals":{"turns":9,"totalTokens":99999,"costUsd":9.9},"turns":[]\(field)}
        """)
    }

    private func loadedUsage(
        _ usage: (Int, String)?,
        checks: [String]? = nil
    ) async throws -> [CompletionCheckUsage?] {
        let items = (checks ?? [check("cc_1", #"["t-2","t-3"]"#)]).joined(separator: ",")
        var answers = [detailPath: (200, """
        {"session":{"id":"s-1","projectId":"proj-1","title":"대화","status":"idle","provider":"local-llm"},
         "turns":[],"items":[\(items)]}
        """)]
        answers[usagePath] = usage
        CompletionCheckUsageURLProtocol.configure(answers)
        let configuration = URLSessionConfiguration.ephemeral
        configuration.protocolClasses = [CompletionCheckUsageURLProtocol.self]
        let api = AgentFlowAPIClient(session: URLSession(configuration: configuration))
        let profiles = RemoteProfileStore(tokenStore: InMemoryTokenStore(), apiClient: api)
        let profile = RemoteHostProfile(
            id: "usage-host", label: "Desk", baseURL: try XCTUnwrap(URL(string: "https://desk.tail.ts.net"))
        )
        try await profiles.saveProfile(profile, bearerToken: "cds_test_token")
        _ = try await profiles.selectProfile(id: profile.id)
        let repo = LiveAgentFlowRepository(apiClient: api, profileStore: profiles, signer: StubSigner())
        return try await repo.fetchSessionDetail(sessionId: "s-1").completionChecks.map(\.usage)
    }

    func testTheAmountOfTheOnlyChainIsReadFromTheAutomaticTurns() async throws {
        let usage = try await loadedUsage(
            answer(#"{"turns":2,"unknownTurns":0,"usageStatus":"observed","totals":\#(totals)}"#)
        )
        XCTAssertEqual(usage, [CompletionCheckUsage(totalTokens: 18_400, costUsd: 0.31)])
        XCTAssertEqual(CompletionCheckUsageURLProtocol.paths().suffix(2), [detailPath, usagePath])
    }

    func testADifferentOrMissingCountLeavesTheAmountUnknown() async throws {
        let observed = #""unknownTurns":0,"usageStatus":"observed","totals":\#(totals)"#
        for completionChecks in [#"{"turns":3,\#(observed)}"#, #"{"turns":1,\#(observed)}"#, "{\(observed)}", "null", nil] {
            let usage = try await loadedUsage(answer(completionChecks))
            XCTAssertEqual(usage, [nil], completionChecks ?? "없음")
        }
    }

    func testAFailedOrForeignReadStillOpensTheConversation() async throws {
        let whole = #"{"turns":2,"unknownTurns":0,"usageStatus":"observed","totals":\#(totals)}"#
        let failures: [(Int, String)?] = [
            nil, (404, "{}"), (500, "{}"), (200, "{"), answer(#"{"turns":"many"}"#), answer(whole, sessionId: "s-2")
        ]
        for failure in failures {
            let usage = try await loadedUsage(failure)
            XCTAssertEqual(usage, [nil], failure.map { "\($0.0) \($0.1)" } ?? "연결 끊김")
        }
    }

    func testTurnsTheServerDoesNotKnowAreNotShownAsASmallerAmount() async throws {
        for completionChecks in [
            #"{"turns":2,"unknownTurns":1,"usageStatus":"partial","totals":\#(totals)}"#,
            #"{"turns":2,"unknownTurns":2,"usageStatus":"unknown","totals":null}"#,
            #"{"turns":2,"unknownTurns":0,"usageStatus":"a_new_status","totals":\#(totals)}"#
        ] {
            let usage = try await loadedUsage(answer(completionChecks))
            XCTAssertEqual(usage, [CompletionCheckUsage()], completionChecks)
        }
        let unpriced = #"{"turns":2,"totalTokens":18400,"costUsd":0.1,"unpricedTurns":1}"#
        let usage = try await loadedUsage(
            answer(#"{"turns":2,"unknownTurns":0,"usageStatus":"observed","totals":\#(unpriced)}"#)
        )
        XCTAssertEqual(usage, [CompletionCheckUsage(totalTokens: 18_400)])
    }

    func testTwoChainsNeverShareOneAmount() async throws {
        let usage = try await loadedUsage(
            answer(#"{"turns":1,"unknownTurns":0,"usageStatus":"observed","totals":\#(totals)}"#),
            checks: [check("cc_1", #"["t-2"]"#), check("cc_2", #"["t-queued"]"#)]
        )
        XCTAssertEqual(usage, [nil, nil])
        XCTAssertFalse(CompletionCheckUsageURLProtocol.paths().contains(usagePath))
    }

    func testAConversationWithoutAutomaticTurnsAsksForNothingMore() async throws {
        let unread = try await loadedUsage(nil, checks: [check("cc_1", "[]")])
        XCTAssertEqual(unread, [nil])
        XCTAssertFalse(CompletionCheckUsageURLProtocol.paths().contains(usagePath))
        let empty = try await loadedUsage(nil, checks: [])
        XCTAssertTrue(empty.isEmpty)
        XCTAssertFalse(CompletionCheckUsageURLProtocol.paths().contains(usagePath))
    }

    private func passed(_ usage: CompletionCheckUsage?, returned: Int? = 2) -> CompletionCheck {
        var check = CompletionCheck(id: "cc_1", state: "reported", status: "passed", returnedCount: returned)
        check.usage = usage
        return check
    }

    func testTheAmountIsANumberOnlyWhenTheServerKnowsAllOfIt() {
        func amount(_ usage: CompletionCheckUsage?, returned: Int? = 2) -> CompletionCheckRow? {
            CompletionCheckPresentation(passed(usage, returned: returned)).cost.last
        }
        func row(_ value: String, _ note: String? = nil) -> CompletionCheckRow {
            CompletionCheckRow("그동안 쓴 양", note: note, value: value)
        }
        XCTAssertEqual(amount(CompletionCheckUsage(totalTokens: 18_400, costUsd: 0.3126)), row("토큰 18,400 · 약 $0.31"))
        XCTAssertEqual(amount(CompletionCheckUsage(totalTokens: 9_100, costUsd: 0.004)), row("토큰 9,100 · $0.01 미만"))
        XCTAssertEqual(amount(CompletionCheckUsage(totalTokens: 0, costUsd: 0)), row("토큰 0 · 약 $0.00"))
        XCTAssertEqual(amount(CompletionCheckUsage(totalTokens: 9_100)), row("토큰 9,100 · 금액 모름"))
        XCTAssertEqual(amount(CompletionCheckUsage()), row("모름", "아직 받지 못한 기록이 있어요."))
        XCTAssertEqual(amount(nil), row("모름", "이 대화의 합계만 알 수 있어요."))
        XCTAssertEqual(amount(nil, returned: nil), row("모름", "이 대화의 합계만 알 수 있어요."))
        XCTAssertEqual(amount(nil, returned: 0), row("없음"))
    }

    #if os(macOS)
    @MainActor
    func testTheAmountWrapsBelowItsNameWhenThePhoneIsNarrow() {
        func size(_ width: CGFloat) -> CGSize {
            let check = passed(CompletionCheckUsage(totalTokens: 1_234_567_890, costUsd: 1_234.5))
            return NSHostingView(rootView: CompletionCheckCard(check: check).frame(width: width)).fittingSize
        }
        XCTAssertLessThanOrEqual(size(180).width, 180.5)
        XCTAssertGreaterThan(size(180).height, size(400).height)
    }
    #endif
}
