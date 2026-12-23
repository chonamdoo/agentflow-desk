@testable import AgentFlowData
@testable import AgentFlowDomain
@testable import AgentFlowFeatures
import Foundation
import XCTest

#if os(macOS)
final class ProjectOpenCountRealServerTests: XCTestCase {
    private func repoRoot() -> URL {
        var url = URL(fileURLWithPath: #filePath)
        for _ in 0..<7 { url.deleteLastPathComponent() }
        return url
    }

    private static func post(
        _ server: RealAfDeskServerHandle,
        _ path: String,
        _ body: [String: Any],
        token: String?
    ) async throws -> (Int, [String: Any]) {
        var req = URLRequest(url: server.baseURL.appendingPathComponent(path))
        req.httpMethod = "POST"
        if let token { req.setValue("Bearer \(token)", forHTTPHeaderField: "Authorization") }
        req.setValue("application/json", forHTTPHeaderField: "Content-Type")
        req.httpBody = try JSONSerialization.data(withJSONObject: body)
        let (data, response) = try await URLSession.shared.data(for: req)
        let status = (response as? HTTPURLResponse)?.statusCode ?? 0
        return (status, (try? JSONSerialization.jsonObject(with: data) as? [String: Any]) ?? [:])
    }

    private static func git(_ arguments: [String], in directory: URL) throws {
        let process = Process()
        process.executableURL = URL(fileURLWithPath: "/usr/bin/git")
        process.arguments = ["-C", directory.path] + arguments
        try process.run()
        process.waitUntilExit()
        XCTAssertEqual(process.terminationStatus, 0)
    }

    private static func fakeGitHub(in directory: URL) throws -> URL {
        let row = { (number: Int, state: String, draft: Bool) -> [String: Any] in
            ["number": number, "title": "t\(number)", "url": "https://github.com/acme/widget/\(number)", "state": state, "isDraft": draft]
        }
        try JSONSerialization.data(withJSONObject: [row(1, "OPEN", false), row(2, "OPEN", false), row(3, "CLOSED", false)])
            .write(to: directory.appendingPathComponent("issues.json"))
        try JSONSerialization.data(withJSONObject: [row(4, "OPEN", false), row(5, "OPEN", true), row(6, "MERGED", false)])
            .write(to: directory.appendingPathComponent("prs.json"))
        let script = directory.appendingPathComponent("gh")
        try """
        #!/bin/sh
        case "$1 $2" in
          "api user") echo '{"login":"tester"}' ;;
          "issue list") /bin/cat "\(directory.path)/issues.json" ;;
          "pr list") /bin/cat "\(directory.path)/prs.json" ;;
          *) exit 1 ;;
        esac
        """.write(to: script, atomically: true, encoding: .utf8)
        try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: script.path)
        return script
    }

    @MainActor
    private func shown(
        _ project: ProjectSummary,
        profile: RemoteHostProfile,
        repo: LiveAgentFlowRepository
    ) async -> [String] {
        let request = ProjectOpenCountsRequest(
            scope: DirectoryScope(ConnectionState(profiles: [profile], activeProfileId: profile.id)),
            projectID: project.id,
            hasRepository: project.githubRepository != nil,
            active: true
        )
        var state = ProjectOpenCountsState()
        state.begin(request)
        for kind in ProjectOpenKind.allCases {
            let result = await ProjectOpenCountReader.read(kind, request: request, client: repo.workspace(for: profile))
            state.finish(result.count, of: kind, for: request)
        }
        return ProjectOpenKind.allCases.map { state.visible($0, for: request).spokenText(now: Date()) }
    }

    @MainActor
    func testProjectOverviewCountsFollowTheRealServerCacheForStandardAndReadonlyPhones() async throws {
        guard let bin = ProcessInfo.processInfo.environment["AFDESK_SERVER_BIN"]?
            .trimmingCharacters(in: .whitespacesAndNewlines),
              FileManager.default.isExecutableFile(atPath: bin) else {
            return XCTFail("AFDESK_SERVER_BIN must point to an executable af-desk-server binary")
        }
        let fixtures = FileManager.default.temporaryDirectory.appendingPathComponent("af-ios-2875-\(UUID().uuidString)", isDirectory: true)
        let linked = fixtures.appendingPathComponent("linked", isDirectory: true)
        let unlinked = fixtures.appendingPathComponent("unlinked", isDirectory: true)
        try FileManager.default.createDirectory(at: linked, withIntermediateDirectories: true)
        try FileManager.default.createDirectory(at: unlinked, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: fixtures) }
        try Self.git(["init", "--quiet"], in: linked)
        try Self.git(["remote", "add", "origin", "git@github.com:acme/widget.git"], in: linked)
        let gh = try Self.fakeGitHub(in: fixtures)

        let server = try RealAfDeskServerHandle.start(
            serverBinPath: bin,
            migrationsDir: repoRoot().appendingPathComponent("server-rs/crates/af-desk-db/migrations", isDirectory: true),
            extraEnvironment: ["AFDESK_TEST_GH_BIN": gh.path, "AFDESK_ISOLATED_BIN_DIR": fixtures.path]
        )
        let profileStore = RemoteProfileStore(tokenStore: RealServerTokenStore())
        var caught: Error?
        do {
            _ = try await Self.post(server, "/api/setup/complete", [:], token: server.token)
            var projectIds: [String] = []
            for directory in [linked, unlinked] {
                let (status, body) = try await Self.post(
                    server, "/api/projects", ["source": ["type": "local", "path": directory.path]], token: server.token
                )
                XCTAssertLessThan(status, 300, "\(body)")
                projectIds.append(try XCTUnwrap((body["project"] as? [String: Any])?["id"] as? String))
            }

            var phones: [RemoteHostProfile] = []
            var tokens: [String] = []
            for scope in [MobileScope.standard, .readonly] {
                let raw = scope.rawValue
                let (_, pair) = try await Self.post(server, "/api/network/mobile-pair", ["allowLoopback": true, "scope": raw], token: server.token)
                let (status, exchange) = try await Self.post(
                    server, "/api/auth/pair/exchange",
                    ["code": try XCTUnwrap(pair["code"] as? String), "scope": raw, "deviceName": "iOS counts", "platform": "ios"],
                    token: nil
                )
                XCTAssertEqual(status, 200)
                let token = try XCTUnwrap(exchange["sessionToken"] as? String)
                let phone = RemoteHostProfile(id: "\(server.baseURL.absoluteString)#\(raw)", label: raw, baseURL: server.baseURL, scope: scope)
                try await profileStore.saveProfile(phone, bearerToken: token)
                phones.append(phone)
                tokens.append(token)
            }
            let repo = LiveAgentFlowRepository(apiClient: AgentFlowAPIClient(), profileStore: profileStore, signer: RealServerStubSigner())

            _ = try await profileStore.selectProfile(id: phones[0].id)
            let projects = try await repo.fetchProjectsWithCapabilities().projects
            let project = try XCTUnwrap(projects.first { $0.id == projectIds[0] })
            let plain = try XCTUnwrap(projects.first { $0.id == projectIds[1] })
            XCTAssertEqual(project.githubRepository, "acme/widget")

            let before = await shown(project, profile: phones[0], repo: repo)
            let never = "가져온 적 없음, 연결된 컴퓨터가 아직 GitHub에서 가져오지 않았습니다."
            XCTAssertEqual(before, [never, never])

            let (refused, _) = try await Self.post(server, "/api/projects/\(project.id)/github/sync", [:], token: tokens[1])
            XCTAssertEqual(refused, 403)
            let (synced, syncBody) = try await Self.post(server, "/api/projects/\(project.id)/github/sync", [:], token: server.token)
            XCTAssertEqual(synced, 200, "\(syncBody)")

            let after = await shown(project, profile: phones[0], repo: repo)
            XCTAssertEqual(after, ["2개, 방금 확인", "2개, 방금 확인"])
            let other = await shown(plain, profile: phones[0], repo: repo)
            XCTAssertEqual(other, ["GitHub 연결 없음", "GitHub 연결 없음"])

            _ = try await profileStore.selectProfile(id: phones[1].id)
            let readonly = await shown(project, profile: phones[1], repo: repo)
            XCTAssertEqual(readonly, ["2개, 방금 확인", "2개, 방금 확인"])
        } catch {
            caught = error
        }
        for suffix in ["mobile:standard", "mobile:readonly"] {
            try? await profileStore.deleteProfile(id: "\(server.baseURL.absoluteString)#\(suffix)")
        }
        await server.stop()
        if let caught { throw caught }
    }
}
#endif
