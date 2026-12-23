@testable import AgentFlowData
import AgentFlowDomain
import Foundation
import XCTest

private final class SessionGitURLProtocol: URLProtocol, @unchecked Sendable {
    struct Sent {
        let method: String
        let path: String
        let body: [String: Any]
    }

    private static let lock = NSLock()
    nonisolated(unsafe) private static var answer: ((String, String) -> (Int, String))?
    nonisolated(unsafe) private static var sent: [Sent] = []

    static func configure(_ block: @escaping (String, String) -> (Int, String)) {
        lock.lock()
        answer = block
        sent = []
        lock.unlock()
    }

    static func requests() -> [Sent] {
        lock.lock()
        defer { lock.unlock() }
        return sent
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
        let method = request.httpMethod ?? ""
        let path = url.path(percentEncoded: false)
        let body = (try? JSONSerialization.jsonObject(with: Self.read(request)) as? [String: Any]) ?? [:]
        Self.lock.lock()
        Self.sent.append(Sent(method: method, path: path, body: body))
        let answer = Self.answer
        Self.lock.unlock()
        guard let answer else {
            client?.urlProtocol(self, didFailWithError: URLError(.badURL))
            return
        }
        let (status, text) = answer(method, path)
        guard let response = HTTPURLResponse(
            url: url, statusCode: status, httpVersion: nil, headerFields: ["Content-Type": "application/json"]
        ) else { return }
        client?.urlProtocol(self, didReceive: response, cacheStoragePolicy: .notAllowed)
        client?.urlProtocol(self, didLoad: Data(text.utf8))
        client?.urlProtocolDidFinishLoading(self)
    }
}

final class SessionGitClientTests: XCTestCase {
    private func makeClient(scope: MobileScope = .standard) async throws -> SessionGitClient {
        let configuration = URLSessionConfiguration.ephemeral
        configuration.protocolClasses = [SessionGitURLProtocol.self]
        let api = AgentFlowAPIClient(session: URLSession(configuration: configuration))
        let profiles = RemoteProfileStore(tokenStore: InMemoryTokenStore(), apiClient: api)
        let profile = RemoteHostProfile(
            id: "git-host", label: "Desk",
            baseURL: try XCTUnwrap(URL(string: "https://desk.tail.ts.net")), scope: scope
        )
        try await profiles.saveProfile(profile, bearerToken: "cds_test_token")
        _ = try await profiles.selectProfile(id: profile.id)
        let host = await profiles.activeProfile()
        return SessionGitClient(api: api, profiles: profiles, host: try XCTUnwrap(host))
    }

    func testStatusKeepsPathsBranchesAndFileStates() async throws {
        let client = try await makeClient()
        SessionGitURLProtocol.configure { _, _ in
            (200, """
            {"clean":false,"branch":"feat/apply","baseBranch":"origin/main","ahead":2,"behind":1,"truncated":true,"files":[
            {"path":"한글 폴더/파일 -> 이름.txt","index":"?","workingTree":"?","status":"??"},
            {"path":"src/a.ts","index":"M","workingTree":" ","status":"M "},
            {"path":"src/b.ts","index":"U","workingTree":"U","status":"UU"},
            {"path":"new.ts","index":"R","workingTree":" ","status":"R ","origPath":"old.ts"}]}
            """)
        }
        let status = try await client.status(sessionID: "s1")
        XCTAssertEqual(status.pushableBranch, "feat/apply")
        XCTAssertEqual(status.pushableBase, "main")
        XCTAssertEqual(status.ahead, 2)
        XCTAssertEqual(status.behind, 1)
        XCTAssertTrue(status.truncated)
        XCTAssertEqual(status.files.map(\.path), ["한글 폴더/파일 -> 이름.txt", "src/a.ts", "src/b.ts", "new.ts"])
        XCTAssertEqual(status.files.map(\.isStaged), [false, true, false, true])
        XCTAssertEqual(status.files.map(\.isConflicted), [false, false, true, false])
        XCTAssertEqual(status.files.last?.originalPath, "old.ts")
        XCTAssertEqual(SessionGitURLProtocol.requests().map(\.path), ["/api/sessions/s1/git/status"])
    }

    func testBranchNameRejectsDetachedHeadsAndCommits() {
        XCTAssertNil(SessionGitBranch.named("HEAD (no branch)"))
        XCTAssertNil(SessionGitBranch.named(String(repeating: "a1", count: 20)))
        XCTAssertNil(SessionGitBranch.named("a:b"))
        XCTAssertNil(SessionGitBranch.named(nil))
        XCTAssertEqual(SessionGitBranch.named("refs/heads/feat/a"), "feat/a")
    }

    func testCommitBodyMatchesEachSelection() async throws {
        let client = try await makeClient()
        SessionGitURLProtocol.configure { _, _ in (200, #"{"ok":true,"sha":"0123456789"}"#) }
        let sha = try await client.commit(sessionID: "s1", message: "고침", scope: .paths(["a.ts"]))
        _ = try await client.commit(sessionID: "s1", message: "고침", scope: .stagedOnly)
        XCTAssertEqual(sha, "0123456789")
        let sent = SessionGitURLProtocol.requests()
        XCTAssertEqual(sent.map(\.path), Array(repeating: "/api/sessions/s1/git/commit", count: 2))
        XCTAssertEqual(sent.map { $0.body["message"] as? String }, ["고침", "고침"])
        XCTAssertEqual(sent.map { $0.body["stageAll"] as? Bool }, [false, false])
        XCTAssertEqual(sent[0].body["paths"] as? [String], [".git", "a.ts"])
        XCTAssertNil(sent[1].body["paths"])
    }

    func testCommitScopeNamesEveryShownFileAndLeavesStagedPartsAsTheyAre() {
        let edited = SessionGitFile(path: "a", index: " ", workingTree: "M")
        let staged = SessionGitFile(path: "b", index: "D", workingTree: " ")
        let other = SessionGitFile(path: "c", index: "?", workingTree: "?")
        let partly = SessionGitFile(path: "d", index: "M", workingTree: "M")
        let conflicted = SessionGitFile(path: "e", index: "U", workingTree: "U")
        XCTAssertEqual(SessionGitCommitScope.resolve(selected: [edited, staged, other]), .paths(["a", "c"]))
        XCTAssertEqual(SessionGitCommitScope.resolve(selected: [edited, staged, partly]), .paths(["a"]))
        XCTAssertEqual(SessionGitCommitScope.resolve(selected: [staged, partly]), .stagedOnly)
        XCTAssertEqual(SessionGitCommitScope.resolve(selected: [conflicted]), .paths(["e"]))
        XCTAssertEqual([edited, staged, other, partly, conflicted].map(\.isPartlyStaged), [false, false, false, true, false])
    }

    func testRefreshAsksTheServerToReadThePullRequestsOfTheProject() async throws {
        let client = try await makeClient()
        SessionGitURLProtocol.configure { _, _ in (200, #"{"ok":true,"projectId":"p 1","syncedPrs":1,"prs":[],"issues":[]}"#) }
        try await client.syncPullRequests(projectID: "p 1")
        let sent = SessionGitURLProtocol.requests()
        XCTAssertEqual(sent.map(\.method), ["POST"])
        XCTAssertEqual(sent.map(\.path), ["/api/projects/p 1/github/sync"])
    }

    func testSignedOutGithubDoesNotSignThePhoneOut() async throws {
        let client = try await makeClient()
        SessionGitURLProtocol.configure { _, _ in
            (401, #"{"error":{"code":"gh_unauthenticated","message":"gh auth login required"}}"#)
        }
        do {
            try await client.syncPullRequests(projectID: "p1")
            XCTFail("GitHub 로그인이 풀린 것을 성공으로 읽었습니다.")
        } catch DomainError.serverRefused(let code, let message) {
            XCTAssertEqual(code, "gh_unauthenticated")
            XCTAssertEqual(message, "gh auth login required")
        }
    }

    func testPushNeverAsksForForce() async throws {
        let client = try await makeClient()
        SessionGitURLProtocol.configure { _, _ in (200, #"{"ok":true,"remote":"origin","branch":"feat/a"}"#) }
        try await client.push(sessionID: "s1", refspec: "feat/a")
        let sent = try XCTUnwrap(SessionGitURLProtocol.requests().first)
        XCTAssertEqual(sent.path, "/api/sessions/s1/git/push")
        XCTAssertEqual(sent.body["branch"] as? String, "feat/a")
        XCTAssertEqual(sent.body.count, 1)
    }

    func testPullRequestReadsLinkThenLiveDetailAndMergesTheShownCommit() async throws {
        let client = try await makeClient()
        SessionGitURLProtocol.configure { method, path in
            if method == "POST" { return (200, #"{"ok":true,"merged":true}"#) }
            if path.hasSuffix("/github") {
                return (200, #"{"connection":{"connected":true},"issue":null,"pr":{"id":"p1:42","number":42}}"#)
            }
            return (200, """
            {"id":"p1:42","number":42,"title":"제목","state":"open","headBranch":"feat/a","baseBranch":"main",
            "headSha":"abc1234","checks":{"state":"success","total":4,"passed":4,"failed":0,"pending":0},
            "reviewDecision":"approved","mergeable":"mergeable","linkedIssues":[38],"changedFiles":2,
            "reviews":[{"author":"a","state":"changes_requested"},{"author":"a","state":"approved"},{"author":"b","state":"commented"}],
            "files":[{"path":"x.ts","status":"modified","additions":3,"deletions":1}]}
            """)
        }
        let link = try await client.pullRequest(sessionID: "s1")
        let pullRequest = try XCTUnwrap(link.pullRequest)
        XCTAssertTrue(link.connected)
        XCTAssertEqual(pullRequest.checks.total, 4)
        XCTAssertEqual(pullRequest.approvals, 1)
        XCTAssertEqual(pullRequest.linkedIssues, [38])
        XCTAssertEqual(pullRequest.changedFiles, 2)
        let merged = try await client.merge(pullRequestID: pullRequest.id, headSha: pullRequest.headSha)
        XCTAssertTrue(merged)
        let sent = SessionGitURLProtocol.requests()
        XCTAssertEqual(sent.map(\.path), ["/api/sessions/s1/github", "/api/prs/p1:42", "/api/prs/p1:42/merge"])
        XCTAssertEqual(sent.last?.body["method"] as? String, "squash")
        XCTAssertEqual(sent.last?.body["sha"] as? String, "abc1234")
    }

    func testMissingLiveFilesStayUnknownInsteadOfZero() async throws {
        let client = try await makeClient()
        SessionGitURLProtocol.configure { _, path in
            path.hasSuffix("/github")
                ? (200, #"{"connection":{"connected":false,"message":"gh 로그인이 필요해요"},"pr":{"id":"p1:42"}}"#)
                : (200, #"{"id":"p1:42","number":42,"changedFiles":0,"files":[]}"#)
        }
        let link = try await client.pullRequest(sessionID: "s1")
        XCTAssertFalse(link.connected)
        XCTAssertEqual(link.connectionMessage, "gh 로그인이 필요해요")
        XCTAssertEqual(link.pullRequest?.number, 42)
        XCTAssertNil(link.pullRequest?.changedFiles)
    }

    func testReadonlyConnectionNeverSendsWrites() async throws {
        let client = try await makeClient(scope: .readonly)
        SessionGitURLProtocol.configure { _, _ in (200, #"{"ok":true,"merged":true}"#) }
        let writes: [() async throws -> Void] = [
            { _ = try await client.commit(sessionID: "s1", message: "고침", scope: .paths(["a.ts"])) },
            { try await client.syncPullRequests(projectID: "p1") },
            { try await client.push(sessionID: "s1", refspec: "feat/a") },
            { _ = try await client.merge(pullRequestID: "p1:42", headSha: "abc1234") }
        ]
        for write in writes {
            do {
                try await write()
                XCTFail("읽기 전용 연결이 요청을 보냈습니다.")
            } catch DomainError.serverRefused(let code, _) {
                XCTAssertEqual(code, "mobile_readonly")
            }
        }
        XCTAssertTrue(SessionGitURLProtocol.requests().isEmpty)
    }

    func testRefusalKeepsServerCodeAndMessage() async throws {
        let client = try await makeClient()
        SessionGitURLProtocol.configure { _, _ in
            (409, #"{"error":{"code":"head_sha_mismatch","message":"Head branch was modified"}}"#)
        }
        do {
            _ = try await client.merge(pullRequestID: "p1:42", headSha: "abc1234")
            XCTFail("서버의 거절을 성공으로 읽었습니다.")
        } catch DomainError.serverRefused(let code, let message) {
            XCTAssertEqual(code, "head_sha_mismatch")
            XCTAssertEqual(message, "Head branch was modified")
        }
    }
}
