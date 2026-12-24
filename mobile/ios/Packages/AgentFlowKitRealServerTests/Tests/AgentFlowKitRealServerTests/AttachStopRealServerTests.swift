@testable import AgentFlowData
import AgentFlowDomain
@testable import AgentFlowFeatures
import Foundation
import XCTest

#if os(macOS)
final class AttachStopRealServerTests: XCTestCase {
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

    private static func executable(_ url: URL, _ script: String) throws {
        try script.write(to: url, atomically: true, encoding: .utf8)
        try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: url.path)
    }

    private static func installFakeAf(fixture: URL, root: URL, dataDir: URL) throws {
        let bin = root.appendingPathComponent("bin", isDirectory: true)
        let state = bin.appendingPathComponent("fake-af-state", isDirectory: true)
        try FileManager.default.createDirectory(at: state, withIntermediateDirectories: true)
        let af = bin.appendingPathComponent("af")
        try executable(af, String(contentsOf: fixture, encoding: .utf8))
        try root.appendingPathComponent("af-state").path
            .write(to: state.appendingPathComponent("state_root"), atomically: true, encoding: .utf8)
        var providers: [String: Any] = [:]
        for name in ["claude", "codex"] {
            let script = bin.appendingPathComponent(name)
            try executable(script, "#!/bin/sh\nexit 1\n")
            providers[name] = ["path": script.path]
        }
        try JSONSerialization.data(withJSONObject: ["schema": 1, "af": ["path": af.path], "providers": providers])
            .write(to: dataDir.appendingPathComponent("tools.lock.json"))
        let start = Process()
        start.executableURL = af
        start.arguments = [
            "start", "--origin", "card:stopped",
            "--host", "0190a1b2-c3d4-7e5f-8a9b-00000000f00d",
            "--provider", "claude", "task"
        ]
        start.standardOutput = FileHandle.nullDevice
        try start.run()
        start.waitUntilExit()
        XCTAssertEqual(start.terminationStatus, 0)
    }

    @MainActor
    private func shown(
        projectID: String,
        profile: RemoteHostProfile,
        repo: LiveAgentFlowRepository
    ) async -> [AttachStop]? {
        let request = AttachStopRequest(
            scope: DirectoryScope(ConnectionState(profiles: [profile], activeProfileId: profile.id)),
            projectID: projectID,
            active: true,
            reloading: false
        )
        var state = AttachStopState()
        state.begin(request)
        let result = await AttachStopReader.read(request, client: repo.workspace(for: profile))
        state.finish(result.stops, for: request)
        if state.hasFailed(projectID: projectID, scope: request.scope) { return nil }
        return state.visible(projectID: projectID, scope: request.scope)
    }

    @MainActor
    func testStandardAndReadonlyPhonesSeeWhyTheRealServerDidNotAttach() async throws {
        guard let bin = ProcessInfo.processInfo.environment["AFDESK_SERVER_BIN"]?
            .trimmingCharacters(in: .whitespacesAndNewlines),
              FileManager.default.isExecutableFile(atPath: bin) else {
            return XCTFail("AFDESK_SERVER_BIN must point to an executable af-desk-server binary")
        }
        let isolated = FileManager.default.temporaryDirectory.appendingPathComponent("af-ios-2854-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: isolated, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: isolated) }
        let fixture = repoRoot().appendingPathComponent("server-rs/crates/af-desk-server/tests/fixtures/fake_af_stateful.sh")

        let server = try RealAfDeskServerHandle.start(
            serverBinPath: bin,
            migrationsDir: repoRoot().appendingPathComponent("server-rs/crates/af-desk-db/migrations", isDirectory: true),
            extraEnvironment: ["AFDESK_ISOLATED_BIN_DIR": isolated.path],
            prepare: { root, dataDir in
                try AttachStopRealServerTests.installFakeAf(fixture: fixture, root: root, dataDir: dataDir)
            }
        )
        let profileStore = RemoteProfileStore(tokenStore: RealServerTokenStore())
        var caught: Error?
        do {
            _ = try await Self.post(server, "/api/setup/complete", [:], token: server.token)
            var phones: [RemoteHostProfile] = []
            for scope in [MobileScope.standard, .readonly] {
                let raw = scope.rawValue
                let (_, pair) = try await Self.post(server, "/api/network/mobile-pair", ["allowLoopback": true, "scope": raw], token: server.token)
                let (status, exchange) = try await Self.post(
                    server, "/api/auth/pair/exchange",
                    ["code": try XCTUnwrap(pair["code"] as? String), "scope": raw, "deviceName": "iOS stops", "platform": "ios"],
                    token: nil
                )
                XCTAssertEqual(status, 200)
                let token = try XCTUnwrap(exchange["sessionToken"] as? String)
                let phone = RemoteHostProfile(id: "\(server.baseURL.absoluteString)#\(raw)", label: raw, baseURL: server.baseURL, scope: scope)
                try await profileStore.saveProfile(phone, bearerToken: token)
                phones.append(phone)
            }
            let repo = LiveAgentFlowRepository(apiClient: AgentFlowAPIClient(), profileStore: profileStore, signer: RealServerStubSigner())

            for phone in phones {
                _ = try await profileStore.selectProfile(id: phone.id)
                var stops: [AttachStop] = []
                let deadline = Date().addingTimeInterval(40)
                while stops.isEmpty && Date() < deadline {
                    stops = await shown(projectID: "fake", profile: phone, repo: repo) ?? []
                    if stops.isEmpty { try await Task.sleep(for: .milliseconds(250)) }
                }
                XCTAssertEqual(stops.map(\.code), ["needs_interactive_session"], phone.label)
                XCTAssertEqual(stops.map(\.title), ["card:stopped"], phone.label)
                XCTAssertEqual(stops.first?.reasonText(), "비대화형 권한 방식이 없어 대화형 세션이 필요합니다.", phone.label)
                let other = await shown(projectID: "no-such-project", profile: phone, repo: repo)
                XCTAssertEqual(other, [], phone.label)
            }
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
