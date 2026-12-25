@testable import AgentFlowData
import AgentFlowDomain
@testable import AgentFlowFeatures
import Foundation
import XCTest

#if os(macOS)
final class SessionGitRealServerTests: XCTestCase {
    private static let headSha = String(repeating: "a", count: 40)

    private struct LateFileService: SessionGitService {
        let client: SessionGitClient
        let beforeCommit: @Sendable () throws -> Void

        func status(sessionID: String) async throws -> SessionGitStatus { try await client.status(sessionID: sessionID) }
        func diff(sessionID: String) async throws -> [DiffFile] { try await client.diff(sessionID: sessionID) }
        func commit(sessionID: String, message: String, scope: SessionGitCommitScope) async throws -> String {
            try beforeCommit()
            return try await client.commit(sessionID: sessionID, message: message, scope: scope)
        }
        func push(sessionID: String, refspec: String) async throws {
            try await client.push(sessionID: sessionID, refspec: refspec)
        }
        func syncPullRequests(projectID: String) async throws { try await client.syncPullRequests(projectID: projectID) }
        func pullRequest(sessionID: String) async throws -> SessionPullRequestLink {
            try await client.pullRequest(sessionID: sessionID)
        }
        func merge(pullRequestID: String, headSha: String) async throws -> Bool {
            try await client.merge(pullRequestID: pullRequestID, headSha: headSha)
        }
    }

    private struct Workspace {
        let root: URL
        var repo: URL { root.appendingPathComponent("repo", isDirectory: true) }
        var remote: URL { root.appendingPathComponent("remote.git", isDirectory: true) }
        var gh: URL { root.appendingPathComponent("fake-gh") }
        var ghLog: URL { root.appendingPathComponent("gh.log") }
        var mergedMarker: URL { root.appendingPathComponent("merged") }
    }

    private static func git(_ arguments: [String], in directory: URL) throws -> String {
        let process = Process()
        process.executableURL = URL(fileURLWithPath: "/usr/bin/git")
        process.arguments = arguments
        process.currentDirectoryURL = directory
        var environment = ProcessInfo.processInfo.environment
        environment["GIT_CONFIG_GLOBAL"] = "/dev/null"
        environment["GIT_CONFIG_SYSTEM"] = "/dev/null"
        process.environment = environment
        let output = Pipe()
        process.standardOutput = output
        process.standardError = output
        try process.run()
        let data = output.fileHandleForReading.readDataToEndOfFile()
        process.waitUntilExit()
        let text = String(decoding: data, as: UTF8.self).trimmingCharacters(in: .whitespacesAndNewlines)
        guard process.terminationStatus == 0 else {
            throw NSError(domain: "SessionGitRealServerTests", code: 1, userInfo: [NSLocalizedDescriptionKey: text])
        }
        return text
    }

    private static func prepareWorkspace() throws -> Workspace {
        let root = FileManager.default.temporaryDirectory
            .appendingPathComponent("af-ios-session-git-\(UUID().uuidString)", isDirectory: true)
        let workspace = Workspace(root: root)
        try FileManager.default.createDirectory(at: workspace.repo, withIntermediateDirectories: true)
        try FileManager.default.createDirectory(at: workspace.remote, withIntermediateDirectories: true)
        _ = try git(["init", "--bare", "-b", "main"], in: workspace.remote)
        _ = try git(["init", "-b", "main"], in: workspace.repo)
        _ = try git(["config", "user.name", "Tester"], in: workspace.repo)
        _ = try git(["config", "user.email", "tester@example.com"], in: workspace.repo)
        _ = try git(["config", "commit.gpgsign", "false"], in: workspace.repo)
        _ = try git(["remote", "add", "origin", "https://github.com/example/ios-git.git"], in: workspace.repo)
        _ = try git(["remote", "set-url", "--push", "origin", workspace.remote.path], in: workspace.repo)
        try write("one\n", to: "a.txt", in: workspace)
        _ = try git(["add", "a.txt"], in: workspace.repo)
        _ = try git(["commit", "-m", "initial"], in: workspace.repo)
        _ = try git(["switch", "-c", "feat/ios-git"], in: workspace.repo)
        try ghScript(workspace).write(to: workspace.gh, atomically: true, encoding: .utf8)
        try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: workspace.gh.path)
        return workspace
    }

    private static func write(_ text: String, to name: String, in workspace: Workspace) throws {
        try text.write(to: workspace.repo.appendingPathComponent(name), atomically: true, encoding: .utf8)
    }

    private static func ghScript(_ workspace: Workspace) -> String {
        let common = """
        "number":7,"title":"iOS git","isDraft":false,"url":"https://github.com/example/ios-git/pull/7",\
        "headRefName":"feat/ios-git","baseRefName":"main","headRefOid":"\(headSha)",\
        "statusCheckRollup":[{"name":"ci","status":"COMPLETED","conclusion":"SUCCESS","detailsUrl":"https://ci.example/1"}],\
        "author":{"login":"octocat"},"reviewDecision":"APPROVED","mergeable":"MERGEABLE",\
        "createdAt":"2026-12-01T00:00:00Z","updatedAt":"2026-12-03T00:00:00Z","closedAt":null
        """
        let detail = """
        "mergeStateStatus":"CLEAN","body":"body","additions":2,"deletions":1,"changedFiles":1,\
        "files":[{"path":"a.txt","status":"MODIFIED","additions":2,"deletions":1}],"reviews":[],"commits":[]
        """
        return """
        #!/bin/sh
        echo "$@" >> "\(workspace.ghLog.path)"
        STATE='"state":"OPEN","mergedAt":null'
        if [ -f "\(workspace.mergedMarker.path)" ]; then
          STATE='"state":"MERGED","mergedAt":"2026-12-04T00:00:00Z"'
        fi
        case "$1 $2" in
          "api user") echo '{"login":"octocat","name":"The Octocat"}'; exit 0 ;;
          "issue list") echo '[]'; exit 0 ;;
          "pr list") echo '[{\(common),'"$STATE"'}]'; exit 0 ;;
          "pr view") echo '{\(common),\(detail),'"$STATE"'}'; exit 0 ;;
          "pr merge")
            case "$*" in
              *"--match-head-commit \(headSha)"*) : > "\(workspace.mergedMarker.path)"; exit 0 ;;
            esac
            ;;
        esac
        echo "unexpected gh arguments: $*" >&2
        exit 1
        """
    }

    @MainActor
    private static func request(
        _ baseURL: URL, _ path: String, token: String?, body: [String: Any]
    ) async throws -> (Int, [String: Any]) {
        var request = URLRequest(url: try XCTUnwrap(URL(string: baseURL.absoluteString + path)))
        request.httpMethod = "POST"
        if let token { request.setValue("Bearer \(token)", forHTTPHeaderField: "Authorization") }
        request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        request.httpBody = try JSONSerialization.data(withJSONObject: body)
        let (data, response) = try await URLSession.shared.data(for: request)
        let object = (try? JSONSerialization.jsonObject(with: data) as? [String: Any]) ?? [:]
        return ((response as? HTTPURLResponse)?.statusCode ?? 0, object)
    }

    private static func created(_ body: [String: Any], _ key: String) throws -> String {
        try XCTUnwrap(((body[key] as? [String: Any])?["id"] as? String) ?? (body["id"] as? String))
    }

    @MainActor
    private static func pairedClient(
        _ baseURL: URL, ownerToken: String, scope: MobileScope
    ) async throws -> (client: SessionGitClient, token: String) {
        let (pairStatus, pair) = try await request(
            baseURL, "/api/network/mobile-pair", token: ownerToken,
            body: ["allowLoopback": true, "scope": scope.rawValue]
        )
        XCTAssertEqual(pairStatus, 200)
        let (exchangeStatus, exchange) = try await request(
            baseURL, "/api/auth/pair/exchange", token: nil,
            body: [
                "code": try XCTUnwrap(pair["code"] as? String), "scope": scope.rawValue,
                "deviceName": "iOS \(scope.rawValue)", "platform": "ios"
            ]
        )
        XCTAssertEqual(exchangeStatus, 200)
        let token = try XCTUnwrap(exchange["sessionToken"] as? String)
        let api = AgentFlowAPIClient(connectionIdStore: RealtimeConnectionIdStore())
        let profiles = RemoteProfileStore(tokenStore: RealServerTokenStore(), apiClient: api)
        let profile = RemoteHostProfile(id: scope.rawValue, label: "Desk", baseURL: baseURL, scope: scope)
        try await profiles.saveProfile(profile, bearerToken: token)
        _ = try await profiles.selectProfile(id: profile.id)
        return (SessionGitClient(api: api, profiles: profiles, host: profile), token)
    }

    @MainActor
    private static func openConversation(
        _ baseURL: URL, ownerToken: String, folder: URL
    ) async throws -> (projectID: String, sessionID: String) {
        let (setup, _) = try await request(baseURL, "/api/setup/complete", token: ownerToken, body: [:])
        XCTAssertLessThan(setup, 300)
        let (projectStatus, project) = try await request(
            baseURL, "/api/projects", token: ownerToken, body: ["name": "iOS Git", "path": folder.path]
        )
        XCTAssertLessThan(projectStatus, 300)
        let projectID = try created(project, "project")
        let (sessionStatus, session) = try await request(
            baseURL, "/api/sessions", token: ownerToken,
            body: [
                "projectId": projectID, "cwd": folder.path, "title": "iOS Git",
                "provider": "claude", "role": "agent", "autonomy": "supervised"
            ]
        )
        XCTAssertLessThan(sessionStatus, 300)
        return (projectID, try created(session, "session"))
    }

    @MainActor
    private func drive(baseURL: URL, ownerToken: String, workspace: Workspace) async throws {
        let (projectID, sessionID) = try await Self.openConversation(
            baseURL, ownerToken: ownerToken, folder: workspace.repo
        )
        let standard = try await Self.pairedClient(baseURL, ownerToken: ownerToken, scope: .standard)
        let store = SessionGitStore()
        store.attach(standard.client, sessionID: sessionID)
        await store.reload()
        XCTAssertNil(store.link?.pullRequest)
        await store.reload(syncing: projectID)
        XCTAssertNil(store.syncNotice)
        XCTAssertEqual(store.link?.pullRequest?.number, 7)

        try Self.write("one\ntwo\n", to: "a.txt", in: workspace)
        try Self.write("new\n", to: "b.txt", in: workspace)
        try Self.write("later\n", to: "c.txt", in: workspace)
        let before = try Self.git(["rev-parse", "HEAD"], in: workspace.repo)

        let readonly = try await Self.pairedClient(baseURL, ownerToken: ownerToken, scope: .readonly)
        let pullRequestID = try XCTUnwrap(RemoteHostProfile.encodePathSegment("\(projectID):7"))
        let refusals: [(String, [String: Any])] = [
            ("/api/sessions/\(sessionID)/git/commit", ["message": "blocked"]),
            ("/api/sessions/\(sessionID)/git/push", ["branch": "feat/ios-git"]),
            ("/api/prs/\(pullRequestID)/merge", ["method": "squash", "sha": Self.headSha]),
            ("/api/projects/\(projectID)/github/sync", [:])
        ]
        for (path, body) in refusals {
            let (status, _) = try await Self.request(baseURL, path, token: readonly.token, body: body)
            XCTAssertEqual(status, 403, path)
        }
        do {
            _ = try await readonly.client.commit(sessionID: sessionID, message: "blocked", scope: .paths(["a.txt"]))
            XCTFail("읽기 전용 연결이 커밋했습니다.")
        } catch DomainError.serverRefused(let code, _) {
            XCTAssertEqual(code, "mobile_readonly")
        }
        let readonlyStore = SessionGitStore()
        readonlyStore.attach(readonly.client, sessionID: sessionID)
        await readonlyStore.reload()
        XCTAssertEqual(readonlyStore.status?.pushableBranch, "feat/ios-git")
        XCTAssertEqual(readonlyStore.link?.pullRequest?.number, 7)
        XCTAssertEqual(try Self.git(["rev-parse", "HEAD"], in: workspace.repo), before)
        XCTAssertEqual(try Self.git(["for-each-ref"], in: workspace.remote), "")
        XCTAssertFalse(FileManager.default.fileExists(atPath: workspace.mergedMarker.path))

        await store.reload()
        XCTAssertNil(store.statusNotice)
        XCTAssertNil(store.diffNotice)
        XCTAssertNil(store.linkNotice)
        XCTAssertEqual(store.diff?.first { $0.path == "a.txt" }?.additions, 1)
        XCTAssertEqual(store.link?.pullRequest?.changedFiles, 1)
        for file in store.status?.files ?? [] where !["a.txt", "b.txt"].contains(file.path) {
            store.toggle(file)
        }
        XCTAssertEqual(Set(store.selectedFiles.map(\.path)), ["a.txt", "b.txt"])

        store.message = "휴대폰에서 커밋"
        await store.commit(access: nil)
        XCTAssertNil(store.gitNotice)
        let head = try Self.git(["rev-parse", "HEAD"], in: workspace.repo)
        XCTAssertNotEqual(head, before)
        XCTAssertEqual(store.lastCommit?.sha, head)
        XCTAssertEqual(try Self.git(["log", "-1", "--format=%s"], in: workspace.repo), "휴대폰에서 커밋")
        let saved = try Self.git(["show", "--name-only", "--format=", "HEAD"], in: workspace.repo)
        XCTAssertEqual(Set(saved.split(separator: "\n").map(String.init)), ["a.txt", "b.txt"])

        await store.reload()
        let left = store.status?.files.map(\.path) ?? []
        XCTAssertTrue(left.contains("c.txt"))
        XCTAssertFalse(left.contains("a.txt"))
        await store.push(.work, access: nil)
        XCTAssertNil(store.gitNotice)
        XCTAssertEqual(try Self.git(["rev-parse", "refs/heads/feat/ios-git"], in: workspace.remote), head)

        await store.reload()
        await store.push(.base, access: nil)
        XCTAssertNil(store.gitNotice)
        XCTAssertEqual(store.lastPush, "main")
        XCTAssertEqual(try Self.git(["rev-parse", "refs/heads/main"], in: workspace.remote), head)

        await store.reload()
        XCTAssertNil(store.mergeBlocker(access: nil))
        await store.merge(access: nil)
        XCTAssertNil(store.mergeNotice)
        XCTAssertEqual(store.lastMerge, "main")
        await store.reload()
        XCTAssertEqual(store.link?.pullRequest?.state, "merged")
        XCTAssertEqual(store.mergeBlocker(access: nil), "이미 병합된 PR이에요.")
        let log = try String(contentsOf: workspace.ghLog, encoding: .utf8)
        let merges = log.split(separator: "\n").filter { $0.hasPrefix("pr merge 7 ") }
        XCTAssertEqual(merges.count, 1)
        XCTAssertEqual(merges.first?.contains("--squash"), true)
    }

    @MainActor
    private func keepUnseenFilesOut(baseURL: URL, ownerToken: String, workspace: Workspace) async throws {
        let (_, sessionID) = try await Self.openConversation(baseURL, ownerToken: ownerToken, folder: workspace.repo)
        try Self.write("one\ntwo\n", to: "a.txt", in: workspace)
        _ = try Self.git(["add", "a.txt"], in: workspace.repo)
        try Self.write("one\ntwo\nthree\n", to: "a.txt", in: workspace)
        try Self.write("new\n", to: "b.txt", in: workspace)
        let phone = try await Self.pairedClient(baseURL, ownerToken: ownerToken, scope: .standard)
        let late = workspace.repo.appendingPathComponent("late.txt")
        let store = SessionGitStore()
        store.attach(
            LateFileService(client: phone.client) { try "late\n".write(to: late, atomically: true, encoding: .utf8) },
            sessionID: sessionID
        )
        await store.reload()
        XCTAssertEqual(store.selectedFiles.map(\.path).sorted(), ["a.txt", "b.txt"])
        store.message = "본 파일만"
        await store.commit(access: nil)
        XCTAssertNil(store.gitNotice)
        XCTAssertNotNil(store.lastCommit)
        XCTAssertEqual(try Self.git(["show", "--name-only", "--format=", "HEAD"], in: workspace.repo), "a.txt\nb.txt")
        XCTAssertEqual(try Self.git(["show", "HEAD:a.txt"], in: workspace.repo), "one\ntwo")
        XCTAssertEqual(try Self.git(["diff", "--name-only"], in: workspace.repo), "a.txt")
        XCTAssertEqual(try Self.git(["ls-files", "--others", "--exclude-standard"], in: workspace.repo), "late.txt")
    }

    @MainActor
    private func refuseSubfolderPaths(baseURL: URL, ownerToken: String, workspace: Workspace) async throws {
        let folder = workspace.repo.appendingPathComponent("packages/sub", isDirectory: true)
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        try Self.write("sub\n", to: "packages/sub/a.txt", in: workspace)
        _ = try Self.git(["add", "."], in: workspace.repo)
        _ = try Self.git(["commit", "-m", "sub"], in: workspace.repo)
        try Self.write("one\ntwo\n", to: "a.txt", in: workspace)
        try Self.write("sub\nother\n", to: "packages/sub/a.txt", in: workspace)
        let before = try Self.git(["rev-parse", "HEAD"], in: workspace.repo)
        let (_, sessionID) = try await Self.openConversation(baseURL, ownerToken: ownerToken, folder: folder)
        let phone = try await Self.pairedClient(baseURL, ownerToken: ownerToken, scope: .standard)
        let store = SessionGitStore()
        store.attach(phone.client, sessionID: sessionID)
        await store.reload()
        let twin = try XCTUnwrap(store.status?.files.first { $0.path == "packages/sub/a.txt" })
        store.toggle(twin)
        XCTAssertEqual(store.selectedFiles.map(\.path), ["a.txt"])
        store.message = "맨 위 파일"
        await store.commit(access: nil)
        XCTAssertNil(store.lastCommit)
        XCTAssertEqual(store.gitNotice?.detail.contains("하위 폴더에서 시작한 대화"), true)
        XCTAssertEqual(try Self.git(["rev-parse", "HEAD"], in: workspace.repo), before)
        XCTAssertEqual(try Self.git(["diff", "--cached", "--name-only"], in: workspace.repo), "")
        await store.reload()
        XCTAssertNotNil(store.commitBlocker(access: nil))

        _ = try Self.git(["add", "a.txt"], in: workspace.repo)
        await store.reload()
        XCTAssertNil(store.commitBlocker(access: nil))
        await store.commit(access: nil)
        XCTAssertNil(store.gitNotice)
        XCTAssertEqual(try Self.git(["show", "--name-only", "--format=", "HEAD"], in: workspace.repo), "a.txt")
        XCTAssertEqual(try Self.git(["diff", "--name-only"], in: workspace.repo), "packages/sub/a.txt")
    }

    @MainActor
    func testCommitPushAndMergeReachTheServerAndComeBackToTheScreen() async throws {
        try await withServer { try await self.drive(baseURL: $0, ownerToken: $1, workspace: $2) }
    }

    @MainActor
    func testFilesTheScreenNeverShowedStayOutOfTheCommit() async throws {
        try await withServer { try await self.keepUnseenFilesOut(baseURL: $0, ownerToken: $1, workspace: $2) }
    }

    @MainActor
    func testSubfolderConversationNeverCommitsTheFileWithTheSameName() async throws {
        try await withServer { try await self.refuseSubfolderPaths(baseURL: $0, ownerToken: $1, workspace: $2) }
    }

    @MainActor
    private func withServer(_ body: @MainActor (URL, String, Workspace) async throws -> Void) async throws {
        guard let serverBin = ProcessInfo.processInfo.environment["AFDESK_SERVER_BIN"]?
            .trimmingCharacters(in: .whitespacesAndNewlines),
              !serverBin.isEmpty, FileManager.default.isExecutableFile(atPath: serverBin) else {
            return XCTFail("AFDESK_SERVER_BIN must point to an executable af-desk-server binary")
        }
        var repoRoot = URL(fileURLWithPath: #filePath)
        for _ in 0..<7 { repoRoot.deleteLastPathComponent() }
        let workspace = try Self.prepareWorkspace()
        defer { try? FileManager.default.removeItem(at: workspace.root) }
        let server = try RealAfDeskServerHandle.start(
            serverBinPath: serverBin,
            migrationsDir: repoRoot.appendingPathComponent("server-rs/crates/af-desk-db/migrations", isDirectory: true),
            extraEnvironment: ["AFDESK_TEST_GH_BIN": workspace.gh.path]
        )
        let baseURL = server.baseURL
        let token = server.token
        do {
            try await body(baseURL, token, workspace)
        } catch {
            await server.stop()
            throw error
        }
        await server.stop()
    }
}
#endif
