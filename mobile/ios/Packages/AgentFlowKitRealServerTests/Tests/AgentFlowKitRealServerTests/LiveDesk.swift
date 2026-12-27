#if os(macOS)
@testable import AgentFlowData
import AgentFlowDomain
import Foundation
import XCTest

struct PairedPhone: Sendable {
    let api: AgentFlowAPIClient
    let profiles: RemoteProfileStore
    let profile: RemoteHostProfile

    func repository() -> LiveAgentFlowRepository {
        LiveAgentFlowRepository(apiClient: api, profileStore: profiles, signer: RealServerStubSigner())
    }
}

@MainActor
final class LiveDesk {
    let baseURL: URL
    let token: String
    let homeDir: URL
    private var phones: [PairedPhone] = []

    init(baseURL: URL, token: String, homeDir: URL) {
        self.baseURL = baseURL
        self.token = token
        self.homeDir = homeDir
    }

    static func run(
        providerScript: String? = nil,
        extraEnvironment: [String: String] = [:],
        _ body: @MainActor (LiveDesk) async throws -> Void
    ) async throws {
        guard let bin = ProcessInfo.processInfo.environment["AFDESK_SERVER_BIN"]?
            .trimmingCharacters(in: .whitespacesAndNewlines),
              FileManager.default.isExecutableFile(atPath: bin) else {
            return XCTFail("AFDESK_SERVER_BIN must point to an executable af-desk-server binary")
        }
        let repoRoot = (0..<7).reduce(URL(fileURLWithPath: #filePath)) { url, _ in url.deletingLastPathComponent() }
        let server = try RealAfDeskServerHandle.start(
            serverBinPath: bin,
            migrationsDir: repoRoot.appendingPathComponent("server-rs/crates/af-desk-db/migrations", isDirectory: true),
            providerScriptOverride: providerScript,
            extraEnvironment: extraEnvironment
        )
        let desk = LiveDesk(baseURL: server.baseURL, token: server.token, homeDir: server.homeDir)
        do {
            try await desk.call("POST", "/api/setup/complete")
            try await body(desk)
        } catch {
            await desk.forgetPhones()
            await server.stop()
            throw error
        }
        await desk.forgetPhones()
        await server.stop()
    }

    private func forgetPhones() async {
        for phone in phones.reversed() {
            do { try await phone.profiles.deleteProfile(id: phone.profile.id) } catch { XCTFail("짝지은 기기를 지우지 못했습니다: \(error)") }
        }
        phones = []
    }

    @discardableResult
    func call(_ method: String, _ path: String, _ body: [String: Any] = [:], token: String? = nil) async throws -> [String: Any] {
        var request = URLRequest(url: baseURL.appendingPathComponent(path))
        request.httpMethod = method
        request.setValue("Bearer \(token ?? self.token)", forHTTPHeaderField: "Authorization")
        request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        if method != "GET" { request.httpBody = try JSONSerialization.data(withJSONObject: body) }
        let (data, response) = try await URLSession.shared.data(for: request)
        let status = (response as? HTTPURLResponse)?.statusCode ?? 0
        guard (200..<300).contains(status) else {
            throw DomainError.serverRefused(code: "\(status)", message: String(decoding: data, as: UTF8.self))
        }
        return try JSONSerialization.jsonObject(with: data) as? [String: Any] ?? [:]
    }

    func pair(_ scope: MobileScope, shownAs profileScope: MobileScope? = nil, projectIds: [String] = []) async throws -> PairedPhone {
        var request: [String: Any] = ["allowLoopback": true, "scope": scope.rawValue]
        if !projectIds.isEmpty { request["projectIds"] = projectIds }
        let issued = try await call("POST", "/api/network/mobile-pair", request)
        let exchanged = try await call("POST", "/api/auth/pair/exchange", [
            "code": try XCTUnwrap(issued["code"] as? String), "scope": scope.rawValue,
            "deviceName": "iOS \(scope.rawValue)", "platform": "ios",
            "env": issued["environmentId"] as? String ?? ""
        ])
        let api = AgentFlowAPIClient()
        let profiles = RemoteProfileStore(tokenStore: RealServerTokenStore(), apiClient: api)
        let profile = RemoteHostProfile(
            id: "\(scope.rawValue)-\(projectIds.joined())-\(baseURL.absoluteString)", label: "Live", baseURL: baseURL, scope: profileScope ?? scope
        )
        try await profiles.saveProfile(profile, bearerToken: try XCTUnwrap(exchanged["sessionToken"] as? String))
        _ = try await profiles.selectProfile(id: profile.id)
        let phone = PairedPhone(api: api, profiles: profiles, profile: profile)
        phones.append(phone)
        return phone
    }

    func makeBot(_ slug: String) async throws -> String {
        let made = try await call("POST", "/api/bots", ["slug": slug, "displayName": slug, "kind": "specialist", "role": "ops"])
        return try XCTUnwrap((made["bot"] as? [String: Any])?["botId"] as? String)
    }

    @discardableResult
    func sql(_ statement: String) throws -> String {
        let process = Process()
        let output = Pipe()
        process.executableURL = URL(fileURLWithPath: "/usr/bin/sqlite3")
        process.arguments = ["-bail", "-cmd", ".timeout 10000", homeDir.appendingPathComponent("agentflow.db").path, statement]
        process.standardOutput = output
        try process.run()
        let data = output.fileHandleForReading.readDataToEndOfFile()
        process.waitUntilExit()
        XCTAssertEqual(process.terminationStatus, 0, statement)
        return String(decoding: data, as: UTF8.self).trimmingCharacters(in: .whitespacesAndNewlines)
    }

    func wait(_ message: String, _ condition: @MainActor () async throws -> Bool) async throws {
        for _ in 0..<200 {
            if try await condition() { return }
            try await Task.sleep(for: .milliseconds(50))
        }
        XCTFail("기다렸지만 바뀌지 않았습니다: \(message)")
    }
}

@MainActor
func assertRefused(
    _ message: String, codes: Set<String> = ["forbidden", "mobile_readonly"],
    file: StaticString = #filePath, line: UInt = #line,
    _ operation: @MainActor () async throws -> Void
) async {
    do {
        try await operation()
        XCTFail("서버가 받아들였습니다: \(message)", file: file, line: line)
    } catch DomainError.serverRefused(let code, let reason) {
        XCTAssertTrue(codes.contains(code), "\(message): \(code) \(reason)", file: file, line: line)
    } catch {
        XCTFail("서버의 거절이 아닌 오류입니다: \(message): \(error)", file: file, line: line)
    }
}
#endif
