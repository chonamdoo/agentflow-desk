import AgentFlowData
import Foundation
import XCTest

final class MobileSubscriptionTests: XCTestCase {
    private func accounts() throws -> ProviderAccountsResponseDTO {
        let json = """
        {"accounts":[
          {"account":{"id":"one","providerKind":"claude","label":"개인","authMode":"subscription_cli","enabled":true,"priority":0}},
          {"account":{"id":"two","providerKind":"claude-code","label":"작업","authMode":"subscription_cli","enabled":true,"priority":1}},
          {"account":{"id":"three","providerKind":"codex","authMode":"subscription_cli","enabled":true,"priority":2}},
          {"account":{"id":"disabled","providerKind":"agy","authMode":"subscription_cli","enabled":false}},
          {"account":{"id":"api","providerKind":"claude","authMode":"direct_api","enabled":true}}
        ]}
        """
        return try JSONDecoder().decode(ProviderAccountsResponseDTO.self, from: Data(json.utf8))
    }

    func testGroupsOnlyEnabledSubscriptionsAndKeepsSeparateWindowsForSelectedAccount() throws {
        let json = """
        {"windows":[
          {"provider":"claude","accountId":"one","windowId":"5h","label":"5h","status":"limited","usedPercent":100},
          {"provider":"claude","accountId":"two","windowId":"weekly","label":"7d","status":"ok","usedPercent":12},
          {"provider":"claude","accountId":"two","windowId":"5h","label":"5h","status":"ok","usedPercent":44},
          {"provider":"claude","accountId":"three","windowId":"weekly","label":"7d","status":"ok","usedPercent":99},
          {"provider":"codex","accountId":"three","windowId":"weekly","label":"7d","status":"expired","usedPercent":5},
          {"provider":"codex","accountId":"three","windowId":"5h","label":"5h","status":"ok","stale":true,"usedPercent":5}
        ]}
        """
        let limits = try JSONDecoder().decode(UsageLimitsDTO.self, from: Data(json.utf8))
        let services = MobileSubscription.groups(accounts: try accounts(), limits: limits, selected: "two")
        XCTAssertEqual(services.map(\.id), ["claude", "codex"])
        let selected = try XCTUnwrap(services.first?.accounts.first)
        XCTAssertEqual(services.first?.accounts.map(\.id), ["two", "one"])
        XCTAssertEqual(selected.primary?.remaining, 56)
        XCTAssertEqual(selected.periods.map(\.remaining), [88, 56])
        XCTAssertEqual(services.first?.accounts.last?.primary?.remaining, 0)
        XCTAssertTrue(try XCTUnwrap(services.last?.accounts.first).periods.isEmpty)
    }

    func testMissingUsageDoesNotImplyNoQuotaLeft() throws {
        let services = MobileSubscription.groups(accounts: try accounts(), limits: nil, selected: nil)
        XCTAssertEqual(services.flatMap(\.accounts).map(\.id), ["one", "two", "three"])
        XCTAssertTrue(services.flatMap(\.accounts).allSatisfy { $0.primary == nil })
    }
}
