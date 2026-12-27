@testable import AgentFlowData
import AgentFlowDomain
@testable import AgentFlowFeatures
import AppKit
import Foundation
import SwiftUI
import XCTest

#if os(macOS)
final class McpReadOnlyRealServerTests: XCTestCase {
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

    @MainActor
    private static func countSwitches(in view: NSView) -> Int {
        var total = view is NSSwitch ? 1 : 0
        for child in view.subviews {
            total += countSwitches(in: child)
        }
        return total
    }

    @MainActor
    func testMobileStandardTokenReadsMcpAttachmentStatesAndServerDeniesPatch() async throws {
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
        do {

        let (setupStatus, _) = try await Self.requestJSON(
            method: "POST",
            url: server.baseURL.appendingPathComponent("/api/setup/complete"),
            token: server.token,
            body: [:]
        )
        XCTAssertLessThan(setupStatus, 300)

        let (bot1Status, bot1Body) = try await Self.requestJSON(
            method: "POST",
            url: server.baseURL.appendingPathComponent("/api/bots"),
            token: server.token,
            body: [
                "displayName": "MCP Target Bot",
                "role": "Verifier",
                "kind": "assistant",
                "autonomyLevel": 1
            ]
        )
        XCTAssertLessThan(bot1Status, 300)
        let bot1Id = try XCTUnwrap(
            ((bot1Body["bot"] as? [String: Any])?["botId"] as? String)
                ?? (bot1Body["botId"] as? String)
        )

        let (bot2Status, bot2Body) = try await Self.requestJSON(
            method: "POST",
            url: server.baseURL.appendingPathComponent("/api/bots"),
            token: server.token,
            body: [
                "displayName": "Other Bot",
                "role": "Other",
                "kind": "assistant",
                "autonomyLevel": 1
            ]
        )
        XCTAssertLessThan(bot2Status, 300)
        let bot2Id = try XCTUnwrap(
            ((bot2Body["bot"] as? [String: Any])?["botId"] as? String)
                ?? (bot2Body["botId"] as? String)
        )

        let installSpecs: [(String, String, Bool, [String])] = [
            ("mcp-attached", "Attached MCP", true, [bot1Id]),
            ("mcp-disabled", "Disabled MCP", false, [bot1Id]),
            ("mcp-other-bot", "Other Bot MCP", true, [bot2Id])
        ]
        for (installId, name, enabled, targets) in installSpecs {
            let (st, body) = try await Self.requestJSON(
                method: "POST",
                url: server.baseURL.appendingPathComponent("/api/mcp-marketplace/install"),
                token: server.token,
                body: [
                    "installId": installId,
                    "catalogId": "custom",
                    "name": name,
                    "publisher": "test",
                    "trustTier": "community_pinned",
                    "category": "dev_code",
                    "transport": "stdio",
                    "riskTier": "read_only",
                    "pinnedVersion": "1.0.0",
                    "enabled": enabled,
                    "specWithoutSecrets": [
                        "type": "stdio",
                        "command": "/usr/bin/true",
                        "args": []
                    ],
                    "secrets": [:],
                    "targetProviders": ["claude"],
                    "targetBotIds": targets,
                    "confirmedByOwner": true
                ]
            )
            XCTAssertEqual(st, 201, "Install \(installId) failed: \(body)")
        }

        let (pairStatus, pairBody) = try await Self.requestJSON(
            method: "POST",
            url: server.baseURL.appendingPathComponent("/api/network/mobile-pair"),
            token: server.token,
            body: ["allowLoopback": true, "scope": "mobile:standard"]
        )
        XCTAssertEqual(pairStatus, 200)
        let pairCode = try XCTUnwrap(pairBody["code"] as? String)

        let (exStatus, exBody) = try await Self.requestJSON(
            method: "POST",
            url: server.baseURL.appendingPathComponent("/api/auth/pair/exchange"),
            token: nil,
            body: [
                "code": pairCode,
                "scope": "mobile:standard",
                "deviceName": "iOS RealServer MCP",
                "platform": "ios"
            ]
        )
        XCTAssertEqual(exStatus, 200)
        let mobileToken = try XCTUnwrap(exBody["sessionToken"] as? String)
        XCTAssertTrue(mobileToken.hasPrefix("cds_"))

        let (patchStatus, _) = try await Self.requestJSON(
            method: "PATCH",
            url: server.baseURL.appendingPathComponent("/api/mcp-marketplace/installs/mcp-attached"),
            token: mobileToken,
            body: ["enabled": false, "botId": bot1Id]
        )
        XCTAssertEqual(patchStatus, 403)

        let tokenStore = RealServerTokenStore()
        let profileStore = RemoteProfileStore(tokenStore: tokenStore)
        let profile = RemoteHostProfile(
            id: server.baseURL.absoluteString,
            label: "RealServerMcpReadOnly",
            baseURL: server.baseURL,
            scope: .standard
        )
        try await profileStore.saveProfile(profile, bearerToken: mobileToken)
        _ = try await profileStore.selectProfile(id: profile.id)

        let botRepo = LiveAgentFlowRepository(
            apiClient: AgentFlowAPIClient(),
            profileStore: profileStore,
            signer: RealServerStubSigner()
        )
        let installs = try await botRepo.fetchMcpInstalls()
        let rows = BotLiveRunView.readOnlyMcpRows(installs: installs, botId: bot1Id)
        let byId = Dictionary(uniqueKeysWithValues: rows.map { ($0.id, $0) })

        let attachedRow = try XCTUnwrap(byId["mcp-attached"])
        XCTAssertTrue(attachedRow.isAttached)
        XCTAssertEqual(attachedRow.attachmentLabel, "연결됨")
        XCTAssertEqual(attachedRow.attachmentTone, .done)

        let disabledRow = try XCTUnwrap(byId["mcp-disabled"])
        XCTAssertFalse(disabledRow.isAttached)
        XCTAssertEqual(disabledRow.attachmentLabel, "연결 안 됨")
        XCTAssertEqual(disabledRow.attachmentTone, .idle)
        XCTAssertEqual(disabledRow.detailText, "stdio · 비활성")

        let otherBotRow = try XCTUnwrap(byId["mcp-other-bot"])
        XCTAssertFalse(otherBotRow.isAttached)
        XCTAssertEqual(otherBotRow.attachmentLabel, "연결 안 됨")
        XCTAssertEqual(otherBotRow.attachmentTone, .idle)
        XCTAssertEqual(otherBotRow.detailText, "stdio · 이 봇에 연결 안 됨")

        let view = BotLiveRunView(
            botId: bot1Id,
            botName: "MCP Target Bot",
            runId: nil,
            hasPendingApproval: false,
            mcpInstalls: installs,
            sessionScope: .standard,
            onSendPrompt: { _, _, _, _ in },
            onSubmitForm: { _, _ in },
            onOpenApproval: { _ in },
            onOpenApprovals: {}
        )
        let probeHost = NSHostingController(
            rootView: Toggle("", isOn: .constant(true)).labelsHidden().toggleStyle(.switch)
        )
        probeHost.view.frame = NSRect(x: 0, y: 0, width: 120, height: 40)
        probeHost.view.layoutSubtreeIfNeeded()
        XCTAssertEqual(Self.countSwitches(in: probeHost.view), 1)

        let host = NSHostingController(rootView: view.toggleStyle(.switch))
        host.view.frame = NSRect(x: 0, y: 0, width: 375, height: 800)
        host.view.layoutSubtreeIfNeeded()
        XCTAssertEqual(Self.countSwitches(in: host.view), 0)

        await server.stop()
        } catch {
            await server.stop()
            throw error
        }
    }
}
#endif
