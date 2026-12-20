@testable import AgentFlowData
import AgentFlowDomain
@testable import AgentFlowFeatures
import Foundation
import XCTest

#if os(macOS)
final class SubagentStopRealServerTests: XCTestCase {
    private func repoRootFromTestFile() -> URL {
        URL(fileURLWithPath: #filePath)
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .deletingLastPathComponent()
    }

    private static func requestJSON(
        method: String,
        url: URL,
        token: String?,
        body: [String: Any]?
    ) async throws -> (Int, [String: Any]) {
        var req = URLRequest(url: url)
        req.httpMethod = method
        if let token {
            req.setValue("Bearer \(token)", forHTTPHeaderField: "Authorization")
        }
        if let body {
            req.setValue("application/json", forHTTPHeaderField: "Content-Type")
            req.httpBody = try JSONSerialization.data(withJSONObject: body)
        }
        let (data, response) = try await URLSession.shared.data(for: req)
        let status = (response as? HTTPURLResponse)?.statusCode ?? 0
        let obj = (try? JSONSerialization.jsonObject(with: data) as? [String: Any]) ?? [:]
        return (status, obj)
    }

    private static func pairMobileToken(
        baseURL: URL,
        ownerToken: String,
        scope: String,
        deviceName: String
    ) async throws -> String {
        let (pairStatus, pairBody) = try await requestJSON(
            method: "POST",
            url: baseURL.appendingPathComponent("/api/network/mobile-pair"),
            token: ownerToken,
            body: ["allowLoopback": true, "scope": scope]
        )
        XCTAssertEqual(pairStatus, 200)
        let pairCode = try XCTUnwrap(pairBody["code"] as? String)
        let (exStatus, exBody) = try await requestJSON(
            method: "POST",
            url: baseURL.appendingPathComponent("/api/auth/pair/exchange"),
            token: nil,
            body: [
                "code": pairCode,
                "scope": scope,
                "deviceName": deviceName,
                "platform": "ios"
            ]
        )
        XCTAssertEqual(exStatus, 200)
        let mobileToken = try XCTUnwrap(exBody["sessionToken"] as? String)
        XCTAssertTrue(mobileToken.hasPrefix("cds_"))
        return mobileToken
    }

    @MainActor
    func testLiveProjectRepositorySubagentStopWireContractAndReadonlyFailClosed() async throws {
        guard let rawServerBin = ProcessInfo.processInfo.environment["AFDESK_SERVER_BIN"]?
            .trimmingCharacters(in: .whitespacesAndNewlines),
              !rawServerBin.isEmpty,
              FileManager.default.isExecutableFile(atPath: rawServerBin) else {
            return XCTFail("AFDESK_SERVER_BIN must point to an executable af-desk-server binary")
        }

        let migrationsDir = repoRootFromTestFile()
            .appendingPathComponent("server-rs/crates/af-desk-db/migrations", isDirectory: true)
        let server = try RealAfDeskServerHandle.start(
            serverBinPath: rawServerBin,
            migrationsDir: migrationsDir
        )
        let tempProjectDir = FileManager.default.temporaryDirectory
            .appendingPathComponent("af-ios-subagent-proj-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: tempProjectDir, withIntermediateDirectories: true)
        defer {
            try? FileManager.default.removeItem(at: tempProjectDir)
        }

        do {
            let (setupStatus, _) = try await Self.requestJSON(
                method: "POST",
                url: server.baseURL.appendingPathComponent("/api/setup/complete"),
                token: server.token,
                body: [:]
            )
            XCTAssertLessThan(setupStatus, 300)

            let (projStatus, projBody) = try await Self.requestJSON(
                method: "POST",
                url: server.baseURL.appendingPathComponent("/api/projects"),
                token: server.token,
                body: [
                    "name": "iOS Subagent Stop Project",
                    "path": tempProjectDir.path
                ]
            )
            XCTAssertLessThan(projStatus, 300)
            let projectId = try XCTUnwrap(
                ((projBody["project"] as? [String: Any])?["id"] as? String)
                    ?? (projBody["id"] as? String)
            )

            let (sessStatus, sessBody) = try await Self.requestJSON(
                method: "POST",
                url: server.baseURL.appendingPathComponent("/api/sessions"),
                token: server.token,
                body: [
                    "projectId": projectId,
                    "title": "Subagent Parent",
                    "provider": "claude",
                    "role": "agent"
                ]
            )
            XCTAssertLessThan(sessStatus, 300)
            let sessionId = try XCTUnwrap(
                ((sessBody["session"] as? [String: Any])?["id"] as? String)
                    ?? (sessBody["id"] as? String)
            )

            let standardToken = try await Self.pairMobileToken(
                baseURL: server.baseURL,
                ownerToken: server.token,
                scope: "mobile:standard",
                deviceName: "iOS Standard Subagent"
            )
            let readonlyToken = try await Self.pairMobileToken(
                baseURL: server.baseURL,
                ownerToken: server.token,
                scope: "mobile:readonly",
                deviceName: "iOS Readonly Subagent"
            )

            let (roRawStatus, roRawBody) = try await Self.requestJSON(
                method: "POST",
                url: server.baseURL.appendingPathComponent("/api/sessions/\(sessionId)/subagents/stop"),
                token: readonlyToken,
                body: ["itemId": "missing-child", "controlId": "unissued"]
            )
            XCTAssertEqual(roRawStatus, 403)
            XCTAssertEqual((roRawBody["error"] as? [String: Any])?["code"] as? String, "forbidden")

            let roTokenStore = RealServerTokenStore()
            let roProfileStore = RemoteProfileStore(tokenStore: roTokenStore)
            let roProfile = RemoteHostProfile(
                id: "ro-\(server.baseURL.absoluteString)",
                label: "ReadOnly",
                baseURL: server.baseURL,
                scope: .readonly
            )
            try await roProfileStore.saveProfile(roProfile, bearerToken: readonlyToken)
            _ = try await roProfileStore.selectProfile(id: roProfile.id)
            let roRepo = LiveAgentFlowRepository(
                apiClient: AgentFlowAPIClient(),
                profileStore: roProfileStore,
                signer: RealServerStubSigner()
            )

            do {
                _ = try await roRepo.stopSubagent(sessionId: sessionId, itemId: "missing-child", controlId: "unissued")
                XCTFail("Expected readonly profile to fail closed before sending stopSubagent")
            } catch let DomainError.serverRefused(code, _) {
                XCTAssertEqual(code, "mobile_readonly")
            }

            let stdTokenStore = RealServerTokenStore()
            let stdProfileStore = RemoteProfileStore(tokenStore: stdTokenStore)
            let stdProfile = RemoteHostProfile(
                id: "std-\(server.baseURL.absoluteString)",
                label: "Standard",
                baseURL: server.baseURL,
                scope: .standard
            )
            try await stdProfileStore.saveProfile(stdProfile, bearerToken: standardToken)
            _ = try await stdProfileStore.selectProfile(id: stdProfile.id)
            let stdRepo = LiveAgentFlowRepository(
                apiClient: AgentFlowAPIClient(),
                profileStore: stdProfileStore,
                signer: RealServerStubSigner()
            )

            do {
                _ = try await stdRepo.stopSubagent(sessionId: sessionId, itemId: "missing-child", controlId: "unissued")
                XCTFail("Expected real server 404 subagent_not_found")
            } catch let DomainError.serverRefused(code, _) {
                XCTAssertEqual(code, "subagent_not_found")
            }

            do {
                _ = try await stdRepo.stopSubagent(sessionId: sessionId, itemId: "missing-child", controlId: " padded ")
                XCTFail("Expected client validation to reject padded controlId")
            } catch DomainError.invalidInput {
            }

            let detail = try await stdRepo.fetchSessionDetail(sessionId: sessionId)
            XCTAssertEqual(detail.session.id, sessionId)
            XCTAssertTrue(detail.observedSubagents.isEmpty)

            await server.stop()
        } catch {
            await server.stop()
            throw error
        }
    }
}
#endif
