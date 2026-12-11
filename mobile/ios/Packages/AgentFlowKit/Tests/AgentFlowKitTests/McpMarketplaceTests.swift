@testable import AgentFlowData
@testable import AgentFlowDomain
@testable import AgentFlowFeatures
#if os(macOS)
import AppKit
#endif
import Foundation
import SwiftUI
import XCTest

final class McpMarketplaceTests: XCTestCase {
    @MainActor
    func testMcpReducerLoadsReadOnlyInstallsAndDistinguishesAttachment() {
        let reducer = BotsReducer()
        let attached = McpInstallSummary(
            installId: "github",
            titleKo: "GitHub",
            transport: "streamable-http",
            riskTier: "mutating_requires_approval",
            pinnedVersion: "https://api.githubcopilot.com/mcp/",
            enabled: true,
            targetBotIds: ["bot-1"],
            lastTestOk: true,
            lastToolCount: 5
        )
        let otherBotOnly = McpInstallSummary(
            installId: "slack",
            titleKo: "Slack",
            transport: "streamable-http",
            riskTier: "read_only",
            pinnedVersion: "https://mcp.slack.test/",
            enabled: true,
            targetBotIds: ["bot-2"],
            lastTestOk: true,
            lastToolCount: 3
        )
        let disabled = McpInstallSummary(
            installId: "postgres",
            titleKo: "PostgreSQL",
            transport: "stdio",
            riskTier: "read_only",
            pinnedVersion: "1.0.0",
            enabled: false,
            targetBotIds: ["bot-1"],
            lastTestOk: true,
            lastToolCount: 2
        )
        let loaded = reducer.reduce(state: BotsState(), intent: .mcpInstallsLoaded([attached, otherBotOnly, disabled]))
        XCTAssertEqual(loaded.state.mcpInstalls.count, 3)

        let rows = BotLiveRunView.readOnlyMcpRows(installs: loaded.state.mcpInstalls, botId: "bot-1")
        XCTAssertEqual(rows.count, 3)
        XCTAssertTrue(rows[0].isAttached)
        XCTAssertEqual(rows[0].attachmentLabel, "연결됨")
        XCTAssertEqual(rows[0].attachmentTone, .done)
        XCTAssertEqual(rows[0].detailText, "streamable-http · 정상 · 5도구")

        XCTAssertFalse(rows[1].isAttached)
        XCTAssertEqual(rows[1].attachmentLabel, "연결 안 됨")
        XCTAssertEqual(rows[1].attachmentTone, .idle)
        XCTAssertEqual(rows[1].detailText, "streamable-http · 이 봇에 연결 안 됨")

        XCTAssertFalse(rows[2].isAttached)
        XCTAssertEqual(rows[2].attachmentLabel, "연결 안 됨")
        XCTAssertEqual(rows[2].attachmentTone, .idle)
        XCTAssertEqual(rows[2].detailText, "stdio · 비활성")

        XCTAssertEqual(BotLiveRunView.mcpReadOnlyNoticeText, "MCP 연결은 데스크톱에서 바꿀 수 있습니다.")

        let failed = reducer.reduce(state: loaded.state, intent: .mcpFailed("불러오기 실패"))
        XCTAssertEqual(failed.state.mcpError, "불러오기 실패")
    }

    @MainActor
    func testBotLiveRunViewRendersReadOnlyMcpWithoutToggleControls() {
        let attached = McpInstallSummary(
            installId: "github",
            titleKo: "GitHub",
            transport: "streamable-http",
            riskTier: "read_only",
            pinnedVersion: "1.0.0",
            enabled: true,
            targetBotIds: ["bot-1"],
            lastTestOk: true,
            lastToolCount: 4
        )
        let unattached = McpInstallSummary(
            installId: "postgres",
            titleKo: "PostgreSQL",
            transport: "stdio",
            riskTier: "read_only",
            pinnedVersion: "1.0.0",
            enabled: false,
            targetBotIds: ["bot-1"],
            lastTestOk: true,
            lastToolCount: 2
        )
        let view = BotLiveRunView(
            botId: "bot-1",
            botName: "Alpha",
            runId: nil,
            hasPendingApproval: false,
            mcpInstalls: [attached, unattached],
            sessionScope: .standard,
            onSendPrompt: { _, _, _, _ in },
            onSubmitForm: { _, _ in },
            onOpenApproval: { _ in },
            onOpenApprovals: {}
        )
        let mcpProperties = Set(
            Mirror(reflecting: view).children
                .compactMap(\.label)
                .filter { $0.localizedCaseInsensitiveContains("mcp") }
        )
        XCTAssertEqual(mcpProperties, ["mcpInstalls", "mcpError", "mcpPreviewServers", "mcpPreviewError"])

        #if os(macOS)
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
        #endif
    }

    #if os(macOS)
    @MainActor
    private static func countSwitches(in view: NSView) -> Int {
        var total = view is NSSwitch ? 1 : 0
        for child in view.subviews {
            total += countSwitches(in: child)
        }
        return total
    }
    #endif

    func testMcpInstallDtoDecodesGracefully() throws {
        let json = """
        {
          "installs": [
            {
              "installId": "postgres",
              "titleKo": "PostgreSQL",
              "name": "postgres",
              "transport": "stdio",
              "riskTier": "read_only",
              "pinnedVersion": "npm:@modelcontextprotocol/server-postgres@0.6.2",
              "enabled": true,
              "targetBotIds": ["bot-1"],
              "lastTestOk": true,
              "lastToolCount": 2
            }
          ]
        }
        """
        let decoded = try JSONDecoder().decode(McpInstallsResponseDTO.self, from: Data(json.utf8))
        let mapped = decoded.installs.map(DtoMapper.mapMcpInstall)
        XCTAssertEqual(mapped.count, 1)
        XCTAssertEqual(mapped[0].installId, "postgres")
        XCTAssertEqual(mapped[0].pinnedVersion, "npm:@modelcontextprotocol/server-postgres@0.6.2")
        XCTAssertTrue(mapped[0].isAttached(toBot: "bot-1"))
    }
}
