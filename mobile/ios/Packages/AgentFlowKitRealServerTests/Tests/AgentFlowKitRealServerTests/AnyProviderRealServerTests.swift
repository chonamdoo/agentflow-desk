@testable import AgentFlowData
import AgentFlowDomain
@testable import AgentFlowFeatures
import Foundation
import XCTest

#if os(macOS)
final class AnyProviderRealServerTests: XCTestCase {
    private var migrationsDir: URL {
        var root = URL(fileURLWithPath: #filePath)
        for _ in 0..<7 { root.deleteLastPathComponent() }
        return root.appendingPathComponent("server-rs/crates/af-desk-db/migrations", isDirectory: true)
    }

    private static func post(_ url: URL, token: String?, body: [String: Any]) async throws -> (Int, [String: Any]) {
        var request = URLRequest(url: url)
        request.httpMethod = "POST"
        if let token {
            request.setValue("Bearer \(token)", forHTTPHeaderField: "Authorization")
        }
        request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        request.httpBody = try JSONSerialization.data(withJSONObject: body)
        let (data, response) = try await URLSession.shared.data(for: request)
        let object = (try? JSONSerialization.jsonObject(with: data) as? [String: Any]) ?? [:]
        return ((response as? HTTPURLResponse)?.statusCode ?? 0, object)
    }

    private static func phone(_ server: RealAfDeskServerHandle, scope: MobileScope) async throws -> (RemoteProfileStore, RemoteHostProfile) {
        let wire = scope == .standard ? "mobile:standard" : "mobile:readonly"
        let (pairStatus, pair) = try await post(
            server.baseURL.appendingPathComponent("/api/network/mobile-pair"),
            token: server.token,
            body: ["allowLoopback": true, "scope": wire]
        )
        XCTAssertEqual(pairStatus, 200)
        let (exchangeStatus, exchange) = try await post(
            server.baseURL.appendingPathComponent("/api/auth/pair/exchange"),
            token: nil,
            body: ["code": try XCTUnwrap(pair["code"] as? String), "scope": wire, "deviceName": "iOS provider list", "platform": "ios"]
        )
        XCTAssertEqual(exchangeStatus, 200)
        let store = RemoteProfileStore(tokenStore: RealServerTokenStore())
        let profile = RemoteHostProfile(id: server.baseURL.absoluteString, label: wire, baseURL: server.baseURL, scope: scope)
        try await store.saveProfile(profile, bearerToken: try XCTUnwrap(exchange["sessionToken"] as? String))
        _ = try await store.selectProfile(id: profile.id)
        return (store, profile)
    }

    func testPhoneShowsAccountsUnderTheServerProviderNamesAndReadOnlyCannotAdd() async throws {
        let server = try RealAfDeskServerHandle.start(
            serverBinPath: try XCTUnwrap(ProcessInfo.processInfo.environment["AFDESK_SERVER_BIN"]),
            migrationsDir: migrationsDir
        )
        do {
            try await Self.verify(server)
        } catch {
            await server.stop()
            throw error
        }
        await server.stop()
    }

    private static func verify(_ server: RealAfDeskServerHandle) async throws {
        let (setupStatus, _) = try await post(
            server.baseURL.appendingPathComponent("/api/setup/complete"), token: server.token, body: [:]
        )
        XCTAssertLessThan(setupStatus, 300)
        let (createStatus, created) = try await post(
            server.baseURL.appendingPathComponent("/api/provider-accounts"),
            token: server.token,
            body: [
                "providerKind": "agy", "label": "desk-agy", "authMode": "subscription_cli",
                "profileIsolation": "isolated_dir", "enabled": false,
            ]
        )
        XCTAssertLessThan(createStatus, 300, "\(created)")

        for scope in [MobileScope.standard, .readonly] {
            let (store, profile) = try await phone(server, scope: scope)
            let api = AgentFlowAPIClient()
            let client = WorkspaceClient(api: api, profiles: store, host: profile)

            let providers = try await client.providerDirectory()
            let loaded = try await LiveAccountFailoverRepository(apiClient: api, profileStore: store).load()

            XCTAssertEqual(loaded.providers, providers)
            XCTAssertEqual(providers.name(for: "antigravity"), "Antigravity")
            XCTAssertEqual(providers.entry("claude-code")?.id.wire, "claude")
            XCTAssertEqual(loaded.accounts.first { $0.label == "desk-agy" }?.providerName, "Antigravity")
        }

        let (readOnlyStore, readOnlyProfile) = try await phone(server, scope: .readonly)
        let readOnly = WorkspaceClient(api: AgentFlowAPIClient(), profiles: readOnlyStore, host: readOnlyProfile)
        do {
            try await readOnly.addAccount(ProviderId("agy"), label: "phone-agy")
            XCTFail("mobile:readonly must not add an account")
        } catch DomainError.serverRefused(let code, _) {
            XCTAssertEqual(code, "mobile_readonly")
        }
    }
}
#endif
