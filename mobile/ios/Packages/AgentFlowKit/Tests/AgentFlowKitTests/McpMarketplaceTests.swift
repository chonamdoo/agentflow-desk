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

        let toggling = reducer.reduce(
            state: loaded.state,
            intent: .toggleMcpForBot(installId: "github", botId: "bot-2", enabled: true)
        )
        XCTAssertTrue(toggling.state.mcpBusyInstallIds.contains("github"))
        XCTAssertEqual(toggling.effects, [.patchMcpInstall(installId: "github", botId: "bot-2", enabled: true)])

        let updatedInstall = McpInstallSummary(
            installId: "github",
            titleKo: "GitHub",
            transport: "streamable-http",
            riskTier: "mutating_requires_approval",
            pinnedVersion: "https://api.githubcopilot.com/mcp/",
            enabled: true,
            targetBotIds: ["bot-1", "bot-2"],
            lastTestOk: true,
            lastToolCount: 5
        )
        let toggled = reducer.reduce(state: toggling.state, intent: .mcpToggled(updatedInstall))
        XCTAssertTrue(toggled.state.mcpBusyInstallIds.isEmpty)
        XCTAssertTrue(toggled.state.mcpInstalls[0].isAttached(toBot: "bot-2"))

        let loadFailed = reducer.reduce(state: toggled.state, intent: .mcpLoadFailed("새로고침 불러오기 실패"))
        XCTAssertEqual(loadFailed.state.mcpError, "새로고침 불러오기 실패")
        XCTAssertEqual(loadFailed.state.mcpErrorSource, .load)
        XCTAssertEqual(loadFailed.state.mcpInstalls.count, 3)
        XCTAssertEqual(
            BotLiveRunView.mcpErrorBannerTitle(source: loadFailed.state.mcpErrorSource),
            "MCP 연결 목록 불러오기 실패"
        )

        let togglingAgain = reducer.reduce(
            state: loadFailed.state,
            intent: .toggleMcpForBot(installId: "github", botId: "bot-2", enabled: false)
        )
        XCTAssertNil(togglingAgain.state.mcpError)
        XCTAssertNil(togglingAgain.state.mcpErrorSource)
        XCTAssertTrue(togglingAgain.state.mcpBusyInstallIds.contains("github"))

        let toggleFailed = reducer.reduce(state: togglingAgain.state, intent: .mcpToggleFailed("연결 변경 실패"))
        XCTAssertEqual(toggleFailed.state.mcpError, "연결 변경 실패")
        XCTAssertEqual(toggleFailed.state.mcpErrorSource, .toggle)
        XCTAssertTrue(toggleFailed.state.mcpBusyInstallIds.isEmpty)
        XCTAssertEqual(
            BotLiveRunView.mcpErrorBannerTitle(source: toggleFailed.state.mcpErrorSource),
            "MCP 연결 변경 실패"
        )
    }

    @MainActor
    func testMcpErrorBannerTitleDistinguishesRefreshLoadFailureFromToggleFailure() {
        let reducer = BotsReducer()
        let installed = McpInstallSummary(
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
        let loaded = reducer.reduce(state: BotsState(), intent: .mcpInstallsLoaded([installed]))
        let refreshFailed = reducer.reduce(
            state: loaded.state,
            intent: .mcpLoadFailed("MCP 연결 목록을 불러오지 못했습니다: HTTP 503")
        )
        XCTAssertFalse(refreshFailed.state.mcpInstalls.isEmpty)
        XCTAssertEqual(refreshFailed.state.mcpErrorSource, .load)
        XCTAssertEqual(
            BotLiveRunView.mcpErrorBannerTitle(source: refreshFailed.state.mcpErrorSource),
            "MCP 연결 목록 불러오기 실패"
        )
        XCTAssertEqual(
            BotLiveRunView.mcpErrorBannerTitle(source: nil),
            "MCP 연결 목록 불러오기 실패"
        )

        let toggleFailed = reducer.reduce(
            state: loaded.state,
            intent: .mcpToggleFailed("읽기 전용 세션에서는 MCP 연결을 바꿀 수 없습니다.")
        )
        XCTAssertEqual(toggleFailed.state.mcpErrorSource, .toggle)
        XCTAssertEqual(
            BotLiveRunView.mcpErrorBannerTitle(source: toggleFailed.state.mcpErrorSource),
            "MCP 연결 변경 실패"
        )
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
            canToggleMcp: true,
            sessionScope: .standard,
            onToggleMcp: { _, _ in },
            onSendPrompt: { _, _, _, _ in },
            onSubmitForm: { _, _ in },
            onOpenApproval: { _ in },
            onOpenApprovals: {}
        )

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

        let enabledView = BotLiveRunView(
            botId: "bot-1",
            botName: "Alpha",
            runId: nil,
            hasPendingApproval: false,
            mcpInstalls: [attached, unattached],
            canToggleMcp: true,
            mcpToggleAvailable: true,
            sessionScope: .standard,
            onToggleMcp: { _, _ in },
            onSendPrompt: { _, _, _, _ in },
            onSubmitForm: { _, _ in },
            onOpenApproval: { _ in },
            onOpenApprovals: {}
        )
        let enabledHost = NSHostingController(rootView: enabledView.toggleStyle(.switch))
        enabledHost.view.frame = NSRect(x: 0, y: 0, width: 375, height: 800)
        enabledHost.view.layoutSubtreeIfNeeded()
        XCTAssertEqual(Self.countSwitches(in: enabledHost.view), 2)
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
