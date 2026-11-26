@testable import AgentFlowData
@testable import AgentFlowDomain
import Foundation
import XCTest

final class McpMarketplaceTests: XCTestCase {
    func testMcpReducerLoadsAndTogglesPerBot() {
        let reducer = BotsReducer()
        let install = McpInstallSummary(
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
        let loaded = reducer.reduce(state: BotsState(), intent: .mcpInstallsLoaded([install]))
        XCTAssertEqual(loaded.state.mcpInstalls.count, 1)
        XCTAssertTrue(loaded.state.mcpInstalls[0].isAttached(toBot: "bot-1"))
        XCTAssertFalse(loaded.state.mcpInstalls[0].isAttached(toBot: "bot-2"))
        XCTAssertEqual(loaded.state.mcpInstalls[0].healthLabelKo, "정상 · 5도구")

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
    }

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
