@testable import AgentFlowData
import AgentFlowDomain
import Foundation
import XCTest

private final class FileRestoreURLProtocol: URLProtocol, @unchecked Sendable {
    enum Answer {
        case reply(Int, String)
        case fail(URLError.Code)
    }

    private static let lock = NSLock()
    nonisolated(unsafe) private static var answers: [String: Answer] = [:]
    nonisolated(unsafe) private static var sent: [String] = []

    static func configure(_ next: [String: Answer]) {
        lock.lock()
        answers = next
        sent = []
        lock.unlock()
    }

    static func posts() -> [String] {
        lock.lock()
        defer { lock.unlock() }
        return sent.filter { $0.hasPrefix("POST") }
    }

    private static func read(_ request: URLRequest) -> Data {
        if let body = request.httpBody { return body }
        guard let stream = request.httpBodyStream else { return Data() }
        stream.open()
        defer { stream.close() }
        var data = Data()
        var buffer = [UInt8](repeating: 0, count: 1024)
        while true {
            let count = stream.read(&buffer, maxLength: buffer.count)
            guard count > 0 else { return data }
            data.append(contentsOf: buffer[0..<count])
        }
    }

    override class func canInit(with request: URLRequest) -> Bool { true }
    override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }
    override func stopLoading() {}

    override func startLoading() {
        guard let url = request.url else { return }
        let path = url.path(percentEncoded: false)
        let body = String(decoding: Self.read(request), as: UTF8.self)
        Self.lock.lock()
        Self.sent.append("\(request.httpMethod ?? "") \(path) \(body)")
        let answer = Self.answers[path] ?? .reply(404, "{}")
        Self.lock.unlock()
        switch answer {
        case .fail(let code):
            client?.urlProtocol(self, didFailWithError: URLError(code))
        case .reply(let status, let text):
            guard let response = HTTPURLResponse(
                url: url, statusCode: status, httpVersion: nil, headerFields: ["Content-Type": "application/json"]
            ) else { return }
            client?.urlProtocol(self, didReceive: response, cacheStoragePolicy: .notAllowed)
            client?.urlProtocol(self, didLoad: Data(text.utf8))
            client?.urlProtocolDidFinishLoading(self)
        }
    }
}

final class FileRestoreClientTests: XCTestCase {
    private let idleAgent = #""role":"agent","status":"idle""#

    private func makeClient(
        scope: MobileScope = .standard
    ) async throws -> (client: FileRestoreClient, profiles: RemoteProfileStore) {
        let configuration = URLSessionConfiguration.ephemeral
        configuration.protocolClasses = [FileRestoreURLProtocol.self]
        let api = AgentFlowAPIClient(session: URLSession(configuration: configuration))
        let profiles = RemoteProfileStore(tokenStore: InMemoryTokenStore(), apiClient: api)
        let profile = RemoteHostProfile(
            id: "restore-host", label: "Desk",
            baseURL: try XCTUnwrap(URL(string: "https://desk.tail.ts.net")), scope: scope
        )
        try await profiles.saveProfile(profile, bearerToken: "cds_test_token")
        _ = try await profiles.selectProfile(id: profile.id)
        let host = await profiles.activeProfile()
        return (FileRestoreClient(api: api, profiles: profiles, host: try XCTUnwrap(host)), profiles)
    }

    private func checkpoint(_ index: Int, _ turn: String?) -> String {
        let turn = turn.map { "\"\($0)\"" } ?? "null"
        return """
        {"sessionId":"s","index":\(index),"ref":"refs/x/\(index)","commit":"c\(index)","turnId":\(turn),"createdAt":"2026-12-03T01:0\(index):00Z"}
        """
    }

    private func said(_ turn: String, _ position: Int, _ text: String) -> String {
        """
        {"sessionId":"s","turnId":"\(turn)","position":\(position),"createdAt":"2026-12-03T00:0\(position):00.000Z",\
        "item":{"id":"u-\(position)","kind":"user_message","input":{"text":"\(text)","origin":"owner"}}}
        """
    }

    private func answered(_ turn: String, _ position: Int) -> String {
        """
        {"sessionId":"s","turnId":"\(turn)","position":\(position),"item":{"id":"a-\(position)","kind":"assistant_message","text":{"parts":[]}}}
        """
    }

    private func timeline(
        session: String? = nil, checkpoints: [String]? = nil, items: [String]? = nil
    ) async throws -> FileRestoreTimeline {
        let points = checkpoints ?? [checkpoint(0, nil), checkpoint(1, "t1"), checkpoint(2, "t2")]
        let words = items ?? [said("t1", 1, "날짜 넣어 줘"), said("t2", 3, "마감일도 넣어 줘")]
        FileRestoreURLProtocol.configure([
            "/api/sessions/s/checkpoints": .reply(200, #"{"checkpoints":[\#(points.joined(separator: ","))]}"#),
            "/api/sessions/s": .reply(200, """
            {"session":{"id":"s","provider":"someday-cli",\(session ?? idleAgent)},"items":[\(words.joined(separator: ","))]}
            """)
        ])
        return try await makeClient().client.timeline(sessionID: "s")
    }

    private func restore(_ answer: FileRestoreURLProtocol.Answer) async throws -> FileRestoreResult {
        let client = try await makeClient().client
        FileRestoreURLProtocol.configure(["/api/sessions/s/restore": answer])
        return try await client.restore(sessionID: "s", turnID: "t2")
    }

    func testPointsAreNewestFirstAndNamedByTheWordsThatStartedTheAnswer() async throws {
        let read = try await timeline(items: [
            said("t2", 5, "나중에 덧붙인 말"),
            answered("t1", 2),
            said("t1", 1, #"\n  날짜를   넣어 줘\n자세한 설명"#),
            said("t2", 3, "")
        ])
        let clock = ISO8601DateFormatter()
        XCTAssertEqual(read, FileRestoreTimeline(
            points: [
                FileRestorePoint(turnID: "t2", title: "", date: clock.date(from: "2026-12-03T00:03:00Z")),
                FileRestorePoint(turnID: "t1", title: "날짜를 넣어 줘", date: clock.date(from: "2026-12-03T00:01:00Z"))
            ],
            block: nil
        ))
    }

    func testAnAnswerWithNothingBeforeItIsNotOffered() async throws {
        let two = try await timeline(checkpoints: [checkpoint(0, "t1"), checkpoint(1, "t2")])
        XCTAssertEqual(two.points.map(\.turnID), ["t2"])
        let one = try await timeline(checkpoints: [checkpoint(0, "t1"), checkpoint(1, "t1")])
        XCTAssertEqual(one.points, [])
    }

    func testAConversationThatCannotBeRestoredSaysWhy() async throws {
        let cases: [(String, FileRestoreBlock?)] = [
            (idleAgent, nil),
            (#""role":"pm","status":"idle""#, .notAvailable),
            (#""role":"agent","status":"idle","afRun":"run-1""#, .notAvailable),
            (#""role":"agent","status":"running""#, .busy),
            (#""role":"agent","status":"waiting""#, .busy),
            (#""role":"agent","status":"idle","archivedAt":"2026-12-03T00:00:00Z""#, .archived),
            (#""role":"agent","status":"idle","worktreeRemovedAt":"2026-12-03T00:00:00Z""#, .folderRemoved)
        ]
        for (fields, expected) in cases {
            let read = try await timeline(session: fields)
            XCTAssertEqual(read.block, expected, fields)
        }
        let noGit = try await timeline(checkpoints: [])
        XCTAssertEqual(noGit.block, .notAvailable)
        let fresh = try await timeline(checkpoints: [], items: [])
        XCTAssertEqual(fresh.block, .noAnswerYet)
    }

    func testTheRestoreNamesTheAnswerAndCountsWhatTheServerChanged() async throws {
        let result = try await restore(
            .reply(200, #"{"index":1,"restored":["a","b"],"deleted":["new"],"lessonCaptureFailed":false}"#)
        )
        XCTAssertEqual(result, .done(restored: 2, deleted: 1))
        XCTAssertEqual(FileRestoreURLProtocol.posts(), [#"POST /api/sessions/s/restore {"turnId":"t2"}"#])
    }

    func testEveryRefusalKeepsItsReasonAndIsSentOnce() async throws {
        let cases: [(Int, String, String)] = [
            (409, "turn_running", "답변이 진행 중"),
            (409, "session_archived", "보관한 대화"),
            (409, "worktree_removed", "작업 폴더가 지워져"),
            (409, "session_read_only", "읽기만 하는 대화"),
            (409, "restore_failed", "일부 파일이 이미 바뀌었을 수 있"),
            (404, "checkpoint_not_found", "기록을 찾지 못해"),
            (400, "no_baseline", "앞선 기록이 없어"),
            (400, "not_a_git_repo", "Git으로 관리하는 폴더"),
            (403, "forbidden", "권한"),
            (503, "shutting_down", "꺼지는 중"),
            (409, "someday_reason", "Cannot restore files")
        ]
        for (status, code, words) in cases {
            let result = try await restore(
                .reply(status, #"{"error":{"code":"\#(code)","message":"Cannot restore files"}}"#)
            )
            guard case .refused(let reason) = result else {
                XCTFail("\(code): \(result)")
                continue
            }
            XCTAssertTrue(reason.contains(words), "\(code): \(reason)")
            XCTAssertEqual(FileRestoreURLProtocol.posts().count, 1, code)
        }
    }

    func testALostOrBrokenAnswerIsNeverReportedAsDone() async throws {
        let answers: [FileRestoreURLProtocol.Answer] = [
            .fail(.networkConnectionLost),
            .fail(.timedOut),
            .reply(200, "{}"),
            .reply(200, "not json"),
            .reply(500, #"{"error":{"code":"internal","message":"boom"}}"#),
            .reply(503, "")
        ]
        for answer in answers {
            let result = try await restore(answer)
            XCTAssertEqual(result, .unknown, "\(answer)")
            XCTAssertEqual(FileRestoreURLProtocol.posts().count, 1)
        }
    }

    func testARequestThatNeverLeftThePhoneIsNotCalledUnknown() async throws {
        let result = try await restore(.fail(.cannotConnectToHost))
        guard case .refused(let reason) = result else { return XCTFail("\(result)") }
        XCTAssertTrue(reason.contains("되돌리지 않았어요"), reason)
    }

    func testAnotherComputerNeverGetsTheRequest() async throws {
        let (client, profiles) = try await makeClient()
        let other = RemoteHostProfile(
            id: "other-desk", label: "Other", baseURL: try XCTUnwrap(URL(string: "https://other.tail.ts.net"))
        )
        try await profiles.saveProfile(other, bearerToken: "cds_other_token")
        _ = try await profiles.selectProfile(id: other.id)
        FileRestoreURLProtocol.configure(["/api/sessions/s/restore": .reply(200, #"{"restored":[],"deleted":[]}"#)])
        let result = try await client.restore(sessionID: "s", turnID: "t2")
        guard case .refused = result else { return XCTFail("\(result)") }
        XCTAssertEqual(FileRestoreURLProtocol.posts(), [])
    }

    func testAViewOnlyPhoneSendsNothingAndAnEndedPairingIsReported() async throws {
        let viewOnly = try await makeClient(scope: .readonly).client
        FileRestoreURLProtocol.configure([:])
        let refused = try await viewOnly.restore(sessionID: "s", turnID: "t2")
        guard case .refused(let reason) = refused else { return XCTFail("\(refused)") }
        XCTAssertTrue(reason.contains("권한"), reason)
        XCTAssertEqual(FileRestoreURLProtocol.posts(), [])
        do {
            let result = try await restore(.reply(401, #"{"error":{"code":"unauthorized","message":"no"}}"#))
            XCTFail("\(result)")
        } catch DomainError.unauthorized {
            XCTAssertEqual(FileRestoreURLProtocol.posts().count, 1)
        }
    }
}
