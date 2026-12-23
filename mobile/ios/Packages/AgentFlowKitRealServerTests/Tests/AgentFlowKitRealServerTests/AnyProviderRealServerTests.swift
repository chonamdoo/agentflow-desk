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

    private static func get(_ url: URL, token: String) async throws -> (Int, [String: Any]) {
        var request = URLRequest(url: url)
        request.setValue("Bearer \(token)", forHTTPHeaderField: "Authorization")
        return try await send(request)
    }

    private static func post(_ url: URL, token: String?, body: [String: Any]) async throws -> (Int, [String: Any]) {
        var request = URLRequest(url: url)
        request.httpMethod = "POST"
        if let token {
            request.setValue("Bearer \(token)", forHTTPHeaderField: "Authorization")
        }
        request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        request.httpBody = try JSONSerialization.data(withJSONObject: body)
        return try await send(request)
    }

    private static func send(_ request: URLRequest) async throws -> (Int, [String: Any]) {
        let (data, response) = try await URLSession.shared.data(for: request)
        let object = (try? JSONSerialization.jsonObject(with: data) as? [String: Any]) ?? [:]
        return ((response as? HTTPURLResponse)?.statusCode ?? 0, object)
    }

    private static func phone(
        _ server: RealAfDeskServerHandle,
        scope: MobileScope
    ) async throws -> (RemoteProfileStore, RemoteHostProfile, String) {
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
        let sessionToken = try XCTUnwrap(exchange["sessionToken"] as? String)
        try await store.saveProfile(profile, bearerToken: sessionToken)
        _ = try await store.selectProfile(id: profile.id)
        return (store, profile, sessionToken)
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
        let (snapshotStatus, snapshot) = try await get(
            server.baseURL.appendingPathComponent("/api/snapshot"), token: server.token
        )
        XCTAssertEqual(snapshotStatus, 200)
        let listed = try XCTUnwrap(snapshot["providers"] as? [[String: Any]])
        XCTAssertFalse(listed.isEmpty)
        let accountsURL = server.baseURL.appendingPathComponent("/api/provider-accounts")
        for provider in listed where provider["loginCommand"] is String {
            let id = try XCTUnwrap(provider["id"] as? String)
            let (createStatus, created) = try await post(accountsURL, token: server.token, body: account(id, label: "desk-\(id)"))
            XCTAssertLessThan(createStatus, 300, "\(id): \(created)")
        }

        for scope in [MobileScope.standard, .readonly] {
            let (store, profile, _) = try await phone(server, scope: scope)
            let api = AgentFlowAPIClient()
            let client = WorkspaceClient(api: api, profiles: store, host: profile)

            let providers = try await client.providerDirectory()
            let loaded = try await LiveAccountFailoverRepository(apiClient: api, profileStore: store).load()
            let slices = AccountFailoverProjection.buildSlices(snapshot: loaded)

            XCTAssertEqual(loaded.providers, providers)
            XCTAssertEqual(providers.entries.map(\.id.wire), listed.compactMap { $0["id"] as? String })
            for provider in listed {
                let id = try XCTUnwrap(provider["id"] as? String)
                let name = try XCTUnwrap(provider["displayName"] as? String)
                XCTAssertEqual(providers.name(for: id), name)
                for alias in provider["aliases"] as? [String] ?? [] {
                    XCTAssertEqual(providers.entry(alias)?.id.wire, id)
                }
                XCTAssertEqual(slices.first { $0.provider.wire == id }?.providerName, name)
                if provider["loginCommand"] is String {
                    XCTAssertEqual(loaded.accounts.first { $0.label == "desk-\(id)" }?.providerName, name)
                }
            }
        }

        let (readOnlyStore, readOnlyProfile, readOnlyToken) = try await phone(server, scope: .readonly)
        let readOnly = WorkspaceClient(api: AgentFlowAPIClient(), profiles: readOnlyStore, host: readOnlyProfile)
        let first = try XCTUnwrap(listed.first?["id"] as? String)
        do {
            try await readOnly.addAccount(ProviderId(first), label: "phone-\(first)")
            XCTFail("mobile:readonly must not add an account")
        } catch DomainError.serverRefused(let code, _) {
            XCTAssertEqual(code, "mobile_readonly")
        }
        let (directStatus, direct) = try await post(accountsURL, token: readOnlyToken, body: account(first, label: "phone-direct"))
        XCTAssertEqual(directStatus, 403, "\(direct)")
        let (listStatus, list) = try await get(accountsURL, token: server.token)
        XCTAssertEqual(listStatus, 200)
        let labels = (list["accounts"] as? [[String: Any]] ?? []).compactMap {
            ($0["account"] as? [String: Any])?["label"] as? String
        }
        XCTAssertFalse(labels.isEmpty)
        XCTAssertFalse(labels.contains { $0.hasPrefix("phone-") })
    }

    private static func account(_ providerKind: String, label: String) -> [String: Any] {
        [
            "providerKind": providerKind, "label": label, "authMode": "subscription_cli",
            "profileIsolation": "isolated_dir", "enabled": false,
        ]
    }
}
#endif
