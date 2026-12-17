import AgentFlowDomain
import Foundation
import XCTest
@testable import AgentFlowData
@testable import AgentFlowFeatures

final class ChannelIndexTests: XCTestCase {
    func testCountsDistinguishAllMatchedAndEmptyResultsFromPartialLoads() {
        let rows = [ChannelIndex.Entry.service("Gmail")]
        func title(_ filters: ChannelIndex, complete: Bool = true) -> String? {
            filters.resultTitle(count: filters.filter(rows).count, isComplete: complete)
        }
        XCTAssertEqual(title(ChannelIndex(order: .name, query: "  ")), "전체 연결 · 1")
        XCTAssertEqual(title(ChannelIndex(query: "Gmail")), "검색 결과 · 1")
        XCTAssertEqual(title(ChannelIndex(group: .mail)), "검색 결과 · 1")
        XCTAssertEqual(title(ChannelDestination.installed.initialFilter), "검색 결과 · 0")
        XCTAssertEqual(title(ChannelIndex(), complete: false), "확인된 연결 · 1")
        XCTAssertNil(title(.management, complete: false))
        XCTAssertFalse(ChannelIndex(order: .name, query: " ").filtered)
        XCTAssertEqual(ChannelIndex().resultTitle(count: 0, isComplete: true), "전체 연결 · 0")
        XCTAssertTrue(ChannelIndex.management.filtered)
    }

    func testDisconnectedAccountAndSearchGuideNeverAppearAsConnected() {
        let gmail = ConnectorHealthSummary(id: "a", kind: "gmail", label: "Inbox", transportMode: "oauth_polling", state: "disconnected")
        let entries: [ChannelIndex.Entry] = [.service("Slack"), .channel(gmail)]
        XCTAssertEqual(ChannelIndex(query: " slack ").filter(entries).map(\.name), ["Slack"])
        XCTAssertEqual(ChannelIndex(status: .inactive).filter(entries).map(\.name), ["Gmail"])
        XCTAssertTrue(ChannelIndex(status: .active).filter(entries).isEmpty)
        XCTAssertTrue(ChannelIndex(source: .desk, query: "slack").filter(entries).isEmpty)
    }

    func testInUseEntryExcludesDisconnectedAndErroredAccountsButManagementKeepsThem() {
        func gmail(_ state: String) -> ChannelIndex.Entry {
            .channel(ConnectorHealthSummary(id: state, kind: "gmail", label: "Inbox", transportMode: "oauth_polling", state: state))
        }
        let rows = [gmail("disconnected"), gmail("error"), gmail("connected"), .service("Gmail")]
        XCTAssertEqual(ChannelDestination.installed.initialFilter.filter(rows).map(\.id), ["channel-connected"])
        XCTAssertEqual(ChannelIndex.management.filter(rows).map(\.id), ["channel-disconnected", "channel-error", "channel-connected"])
    }

    func testInstalledDoesNotMeanHealthyOrAttached() {
        func tool(_ id: String, _ tested: Bool?) -> ChannelIndex.Entry {
            .installed(McpInstallSummary(installId: id, titleKo: "Tool", transport: "stdio", riskTier: "read_only", pinnedVersion: "1", enabled: true, targetBotIds: [], lastTestOk: tested))
        }
        let rows = [tool("error", false), tool("pending", nil), tool("ok", true)]
        XCTAssertEqual(ChannelIndex(status: .issue).filter(rows).map(\.id), ["installed-error"])
        XCTAssertEqual(ChannelIndex(status: .unknown).filter(rows).map(\.id), ["installed-pending"])
        XCTAssertEqual(ChannelIndex(status: .active).filter(rows).map(\.id), ["installed-ok"])
    }

    func testCardsDistinguishCatalogEntriesFromAccountStateAndActualBotAssignments() {
        let guide = ChannelIndex.Entry.service("Gmail")
        let account = ChannelIndex.Entry.channel(ConnectorHealthSummary(id: "g", kind: "gmail", label: "Inbox", transportMode: "oauth_polling", state: "disconnected"))
        let disabled = ChannelIndex.Entry.installed(McpInstallSummary(installId: "a", titleKo: "Tool", transport: "stdio", riskTier: "read_only", pinnedVersion: "1", enabled: false, targetBotIds: ["x", "y"], lastTestOk: true))
        XCTAssertEqual(account.name, guide.name)
        XCTAssertTrue(guide.caption.contains("목록"))
        XCTAssertTrue(account.caption.contains("미연결"))
        XCTAssertEqual(account.summary, "Inbox · OAuth 동기화")
        XCTAssertTrue(disabled.caption.contains("미연결"))
        XCTAssertEqual(disabled.summary, "stdio · 연결된 봇 2개")
    }

    func testSameProfileWithDifferentEnvironmentDoesNotShareChannelSheet() {
        let url = URL(fileURLWithPath: "/host")
        func scope(_ name: String) -> DirectoryScope {
            let host = RemoteHostProfile(id: "p", label: "Desk", baseURL: url, environmentId: name)
            return DirectoryScope(ConnectionState(profiles: [host], activeProfileId: host.id))
        }
        XCTAssertNotEqual(scope("alpha"), scope("beta"))
    }
}
