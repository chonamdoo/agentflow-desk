@testable import AgentFlowData
import AgentFlowDomain
@testable import AgentFlowFeatures
import Foundation
import XCTest

#if os(macOS)
final class EmptyProjectRealServerTests: XCTestCase {
    private static let af = """
    #!/bin/sh
    set -eu
    ROOT="__ROOT__"
    case "$1" in
      host) echo 11111111-1111-4111-8111-111111111111 ;;
      state-root) printf '{"resolved":"%s"}\\n' "$AGENT_FLOW_STATE_ROOT" ;;
      status)
        rows=""
        [ ! -f "$ROOT/rows" ] || rows=$(cat "$ROOT/rows")
        printf '{"schema":"af-board/1","state_root":"%s","projects":[%s]}\\n' "$AGENT_FLOW_STATE_ROOT" "$rows" ;;
      project)
        [ "$2" = add ] || exit 0
        name=$(basename "$3")
        if [ "$name" = refused ]; then echo 'af: refused by test' >&2; exit 2; fi
        echo "$3" >> "$ROOT/added"
        [ ! -f "$ROOT/rows" ] || printf ',' >> "$ROOT/rows"
        printf '{"id":"made-project","path":"%s","board":{"cards":[],"runs":[]}}' "$3" >> "$ROOT/rows"
        printf '{"project":{"id":"made-project","path":"%s"}}\\n' "$3" ;;
      *) echo '{"ok":true}' ;;
    esac
    """

    private static func installAf(root: URL, home: URL) throws {
        let binary = root.appendingPathComponent("af")
        try af.replacingOccurrences(of: "__ROOT__", with: root.path)
            .write(to: binary, atomically: true, encoding: .utf8)
        try FileManager.default.setAttributes([.posixPermissions: 0o700], ofItemAtPath: binary.path)
        try JSONSerialization.data(withJSONObject: ["schema": 1, "af": ["path": binary.path]])
            .write(to: home.appendingPathComponent("tools.lock.json"))
    }

    private static func post(_ baseURL: URL, _ path: String, token: String?, _ body: [String: Any]) async throws -> [String: Any] {
        var request = URLRequest(url: baseURL.appendingPathComponent(path))
        request.httpMethod = "POST"
        if let token { request.setValue("Bearer \(token)", forHTTPHeaderField: "Authorization") }
        request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        request.httpBody = try JSONSerialization.data(withJSONObject: body)
        let (data, response) = try await URLSession.shared.data(for: request)
        let status = (response as? HTTPURLResponse)?.statusCode ?? 0
        XCTAssertLessThan(status, 300, "\(path): \(String(decoding: data, as: UTF8.self))")
        return try XCTUnwrap(try JSONSerialization.jsonObject(with: data) as? [String: Any])
    }

    private static func pair(_ baseURL: URL, owner: String, scope: String, projects: [String] = []) async throws -> String {
        let pairing = try await post(
            baseURL, "/api/network/mobile-pair", token: owner,
            ["allowLoopback": true, "scope": scope, "projectIds": projects]
        )
        let device = try await post(baseURL, "/api/auth/pair/exchange", token: nil, [
            "code": try XCTUnwrap(pairing["code"] as? String),
            "scope": scope,
            "deviceId": "phone-\(scope)-\(projects.count)",
            "deviceName": "Phone",
            "platform": "ios"
        ])
        return try XCTUnwrap(device["sessionToken"] as? String)
    }

    @MainActor
    private final class OpenedProjects {
        var ids: [String] = []
    }

    @MainActor
    private struct Phone {
        let repo: LiveAgentFlowRepository
        let workspace: WorkspaceClient
        let connection: ConnectionStore

        init(baseURL: URL, token: String) async throws {
            let host = RemoteHostProfile(id: baseURL.absoluteString, label: "Phone", baseURL: baseURL)
            let api = AgentFlowAPIClient()
            let profiles = RemoteProfileStore(tokenStore: RealServerTokenStore(), apiClient: api)
            try await profiles.saveProfile(host, bearerToken: token)
            _ = try await profiles.selectProfile(id: host.id)
            repo = LiveAgentFlowRepository(apiClient: api, profileStore: profiles, signer: RealServerStubSigner())
            workspace = repo.workspace(for: host)
            connection = ConnectionStore(
                initialState: ConnectionState(profiles: [host], activeProfileId: host.id), reducer: ConnectionReducer()
            ) { _, _ in }
        }

        func create(_ name: String) async -> (opened: [String], creation: EmptyProjectCreation) {
            let creation = EmptyProjectCreation()
            let workspace = self.workspace
            let opened = OpenedProjects()
            creation.edit(name)
            await creation.create(connection, send: { try await workspace.createEmptyProject(name: $0) }) { opened.ids.append($0) }?.value
            return (opened.ids, creation)
        }
    }

    @MainActor
    func testANameMakesAListedProjectAndEveryRefusalShowsItsReason() async throws {
        guard let bin = ProcessInfo.processInfo.environment["AFDESK_SERVER_BIN"]?
            .trimmingCharacters(in: .whitespacesAndNewlines),
              FileManager.default.isExecutableFile(atPath: bin) else {
            return XCTFail("AFDESK_SERVER_BIN must point to an executable af-desk-server binary")
        }
        var repoRoot = URL(fileURLWithPath: #filePath)
        for _ in 0..<7 { repoRoot.deleteLastPathComponent() }
        let server = try RealAfDeskServerHandle.start(
            serverBinPath: bin,
            migrationsDir: repoRoot.appendingPathComponent("server-rs/crates/af-desk-db/migrations", isDirectory: true),
            prepare: { try Self.installAf(root: $0, home: $1) }
        )
        var caught: Error?
        do {
            _ = try await Self.post(server.baseURL, "/api/setup/complete", token: server.token, [:])
            let phone = try await Phone(baseURL: server.baseURL, token: Self.pair(server.baseURL, owner: server.token, scope: "mobile:standard"))

            let made = await phone.create(" 봄 모집 ")
            XCTAssertNil(made.creation.notice)
            XCTAssertEqual(made.opened, ["made-project"])
            let id = try XCTUnwrap(made.opened.first)
            let folder = server.homeDir.appendingPathComponent("projects/봄 모집", isDirectory: true)
            XCTAssertTrue(FileManager.default.fileExists(atPath: folder.appendingPathComponent(".git").path))
            let listed = try await phone.repo.fetchProjects()
            XCTAssertEqual(listed.filter { $0.id == id }.map(\.name), ["봄 모집"])

            let again = await phone.create("봄 모집")
            XCTAssertEqual(again.opened, [])
            XCTAssertEqual(again.creation.name, "봄 모집")
            guard case .refused(let taken) = again.creation.notice else {
                throw DomainError.invalidInput("\(String(describing: again.creation.notice))")
            }
            XCTAssertTrue(taken.contains("이미 있어요"), taken)

            let bad = await phone.create("a/b")
            guard case .refused(let badName) = bad.creation.notice else {
                throw DomainError.invalidInput("\(String(describing: bad.creation.notice))")
            }
            XCTAssertTrue(badName.contains("이름"), badName)

            let refusedByAf = await phone.create("refused")
            XCTAssertEqual(refusedByAf.opened, [])
            XCTAssertEqual(refusedByAf.creation.notice, .refused("af: refused by test"))

            let readonly = try await Phone(baseURL: server.baseURL, token: Self.pair(server.baseURL, owner: server.token, scope: "mobile:readonly"))
            let restricted = try await Phone(baseURL: server.baseURL, token: Self.pair(server.baseURL, owner: server.token, scope: "mobile:standard", projects: [id]))
            for (denied, code) in [(readonly, "forbidden"), (restricted, "project_add_restricted")] {
                let attempt = await denied.create("denied")
                XCTAssertEqual(attempt.opened, [], code)
                XCTAssertEqual(attempt.creation.notice, .refused(EmptyProjectReply.refusal(code: code, message: nil)))
            }
            XCTAssertFalse(FileManager.default.fileExists(atPath: server.homeDir.appendingPathComponent("projects/denied").path))
            let after = try await phone.repo.fetchProjects()
            XCTAssertEqual(after.map(\.id), listed.map(\.id))
            let added = try String(contentsOf: server.rootDir.appendingPathComponent("added"), encoding: .utf8)
            XCTAssertEqual(added.split(separator: "\n").count, 1)
        } catch {
            caught = error
        }
        await server.stop()
        if let caught { throw caught }
    }
}
#endif
