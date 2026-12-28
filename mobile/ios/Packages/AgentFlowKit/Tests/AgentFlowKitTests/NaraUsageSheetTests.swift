@testable import AgentFlowData
@testable import AgentFlowDesignSystem
@testable import AgentFlowDomain
@testable import AgentFlowFeatures
import Foundation
import SwiftUI
import XCTest

final class NaraUsageSheetTests: XCTestCase {
    func testPaceMathRespectsBoundariesAndStrictWindowContract() {
        let now = Date(timeIntervalSince1970: 1_800_000_000)
        let halfLeft = now.addingTimeInterval(150 * 60)

        XCTAssertEqual(
            NaraUsagePaceMath.timeRemainingPercent(resetsAt: halfLeft, windowMinutes: 300, now: now),
            50.0
        )
        XCTAssertEqual(NaraUsagePaceMath.pace(remainingPercent: 56, resetsAt: halfLeft, windowMinutes: 300, now: now), .comfortable)
        XCTAssertEqual(NaraUsagePaceMath.pace(remainingPercent: 55, resetsAt: halfLeft, windowMinutes: 300, now: now), .onPace)
        XCTAssertEqual(NaraUsagePaceMath.pace(remainingPercent: 50, resetsAt: halfLeft, windowMinutes: 300, now: now), .onPace)
        XCTAssertEqual(NaraUsagePaceMath.pace(remainingPercent: 45, resetsAt: halfLeft, windowMinutes: 300, now: now), .onPace)
        XCTAssertEqual(NaraUsagePaceMath.pace(remainingPercent: 44, resetsAt: halfLeft, windowMinutes: 300, now: now), .fastBurn)

        XCTAssertNil(NaraUsagePaceMath.timeRemainingFraction(resetsAt: halfLeft, windowMinutes: nil, now: now))
        XCTAssertNil(NaraUsagePaceMath.pace(remainingPercent: 70, resetsAt: halfLeft, windowMinutes: nil, now: now))
        XCTAssertNil(NaraUsagePaceMath.timeRemainingFraction(resetsAt: halfLeft, windowMinutes: 0, now: now))
        XCTAssertNil(NaraUsagePaceMath.timeRemainingFraction(resetsAt: halfLeft, windowMinutes: -60, now: now))
        XCTAssertNil(NaraUsagePaceMath.timeRemainingFraction(resetsAt: nil, windowMinutes: 300, now: now))
        XCTAssertNil(NaraUsagePaceMath.pace(remainingPercent: 70, resetsAt: nil, windowMinutes: 300, now: now))
        XCTAssertNil(NaraUsagePaceMath.pace(remainingPercent: nil, resetsAt: halfLeft, windowMinutes: 300, now: now))

        XCTAssertEqual(
            NaraUsagePaceMath.timeRemainingFraction(resetsAt: now.addingTimeInterval(-30), windowMinutes: 300, now: now),
            0
        )
        XCTAssertEqual(
            NaraUsagePaceMath.timeRemainingFraction(resetsAt: now.addingTimeInterval(600 * 60), windowMinutes: 300, now: now),
            1
        )

        XCTAssertFalse(NaraUsagePaceMath.isLowWarning(remainingPercent: 0, warnRemainingPercent: 20))
        XCTAssertTrue(NaraUsagePaceMath.isLowWarning(remainingPercent: 1, warnRemainingPercent: 20))
        XCTAssertTrue(NaraUsagePaceMath.isLowWarning(remainingPercent: 20, warnRemainingPercent: 20))
        XCTAssertFalse(NaraUsagePaceMath.isLowWarning(remainingPercent: 21, warnRemainingPercent: 20))
        XCTAssertFalse(NaraUsagePaceMath.isLowWarning(remainingPercent: nil, warnRemainingPercent: 20))
    }

    func testGroupingHandlesZeroOneAndMultipleAccountsInServerOrder() {
        let windows = [
            UsageLimitWindow(
                id: "p1:a1:w1",
                label: "Provider One · 내 계정 · 5시간 세션",
                status: .ok,
                usedPercent: 29,
                resetsAt: nil,
                provider: "p1",
                providerDisplayName: "Provider One",
                accountId: "a1",
                accountLabel: "내 계정",
                rawLabel: "5시간 세션"
            ),
            UsageLimitWindow(
                id: "p1:a2:w1",
                label: "Provider One · 회사 계정 · 이번 주",
                status: .warning,
                usedPercent: 91,
                resetsAt: nil,
                provider: "p1",
                providerDisplayName: "Provider One",
                accountId: "a2",
                accountLabel: "회사 계정",
                rawLabel: "이번 주"
            ),
            UsageLimitWindow(
                id: "p1:a2:w2",
                label: "Provider One · 회사 계정 · 5시간 세션",
                status: .ok,
                usedPercent: 20,
                resetsAt: nil,
                provider: "p1",
                providerDisplayName: "Provider One",
                accountId: "a2",
                accountLabel: "회사 계정",
                rawLabel: "5시간 세션"
            ),
            UsageLimitWindow(
                id: "p1:a3:w1",
                label: "Provider One · 보조 계정 · 이번 주",
                status: .ok,
                usedPercent: nil,
                resetsAt: nil,
                provider: "p1",
                providerDisplayName: "Provider One",
                accountId: "a3",
                accountLabel: "보조 계정",
                rawLabel: "이번 주"
            ),
            UsageLimitWindow(
                id: "p2:solo:w1",
                label: "Provider Two · 이번 주",
                status: .ok,
                usedPercent: 40,
                resetsAt: nil,
                provider: "p2",
                providerDisplayName: "Provider Two",
                accountId: "solo",
                accountLabel: "개인",
                rawLabel: "이번 주"
            )
        ]
        let summaries = [
            UsageProviderAccountSummary(
                id: "p1:paused",
                provider: "p1",
                accountId: "paused",
                displayName: "Provider One",
                accountLabel: "예비 계정",
                state: "billing_inactive",
                unavailableReason: "billing_inactive"
            ),
            UsageProviderAccountSummary(
                id: "p3:none",
                provider: "p3",
                accountId: "none",
                displayName: "Local Provider",
                unavailableReason: "not_supported"
            )
        ]

        let groups = NaraUsageGrouping.group(windows: windows, summaries: summaries, hostLabel: "집 Mac")
        XCTAssertEqual(groups.map(\.provider), ["p1", "p2", "p3"])

        let first = groups[0]
        XCTAssertEqual(first.primaryAccount?.accountId, "a1")
        XCTAssertEqual(first.additionalAccounts.map(\.accountId), ["a2", "a3", "paused"])
        XCTAssertEqual(first.additionalAccounts[0].lowestRemainingPercent, 9)
        XCTAssertNil(first.additionalAccounts[1].lowestRemainingPercent)
        XCTAssertTrue(first.additionalAccounts[2].billingInactive)

        let second = groups[1]
        XCTAssertEqual(second.primaryAccount?.accountId, "solo")
        XCTAssertTrue(second.additionalAccounts.isEmpty)

        let third = groups[2]
        XCTAssertTrue(third.accounts.isEmpty)
        XCTAssertEqual(third.unavailableReason, "not_supported")
        XCTAssertFalse(NaraUsageGrouping.unavailableCopy(for: third.unavailableReason).isEmpty)
    }

    func testStaleBannerFormattingAndOfflineSuppression() {
        XCTAssertEqual(
            NaraUsageStaleCopy.bannerMessage(failedHostNames: ["집 Mac"], isOffline: false),
            "집 Mac 한도를 새로고침하지 못했어요. 마지막으로 확인한 값을 보여 줘요."
        )
        XCTAssertEqual(
            NaraUsageStaleCopy.bannerMessage(failedHostNames: ["집 Mac", "사무실 Mini"], isOffline: false),
            "집 Mac, 사무실 Mini 한도를 새로고침하지 못했어요. 마지막으로 확인한 값을 보여 줘요."
        )
        XCTAssertNil(NaraUsageStaleCopy.bannerMessage(failedHostNames: ["   "], isOffline: false))
        XCTAssertNil(NaraUsageStaleCopy.bannerMessage(failedHostNames: ["집 Mac"], isOffline: true))
    }

    func testSurfaceMapperMapsUsageWave2Fields() throws {
        let reportJSON = """
        {
          "timezone": "Asia/Seoul",
          "days": ["2026-12-27", "2026-12-28"],
          "totals": {
            "costUsd": 12.5,
            "resolvedCostUsd": 12.5,
            "costStatus": "estimated",
            "totalTokens": 45000,
            "inputTokens": 20000,
            "outputTokens": 5000,
            "cacheReadTokens": 20000,
            "unpricedTurns": 1
          },
          "series": {
            "provider": [
              {"key": "p1", "label": "Provider One", "costUsd": 12.5, "tokens": 45000, "dailyCostUsd": [5.0, 7.5], "dailyTokens": [20000, 25000]}
            ],
            "model": [
              {"key": "m1", "label": "Model A", "costUsd": 12.5, "tokens": 45000, "dailyCostUsd": [5.0, 7.5], "dailyTokens": [20000, 25000]}
            ]
          },
          "billing": {"p1": "subscription"}
        }
        """.data(using: .utf8)!
        let limitsJSON = """
        {
          "warnPercent": 80,
          "billing": {"p1": "subscription"},
          "windows": [
            {
              "provider": "p1",
              "accountId": "acct-1",
              "accountLabel": "내 계정",
              "windowId": "5h",
              "label": "5시간 세션",
              "status": "ok",
              "usedPercent": 30.0,
              "windowMinutes": 300,
              "resetsAt": "2026-12-28T10:00:00Z",
              "stale": true
            }
          ],
          "summary": {
            "refreshAfterSeconds": 60,
            "entries": [
              {
                "provider": "p1",
                "accountId": "acct-1",
                "displayName": "Provider One",
                "accountLabel": "내 계정",
                "state": "ok",
                "validity": "stale",
                "manualRefreshAllowed": true,
                "minIntervalSeconds": 60
              }
            ]
          }
        }
        """.data(using: .utf8)!
        let budgetsJSON = #"{"budgets":[]}"#.data(using: .utf8)!

        let report = try JSONDecoder().decode(UsageReportDTO.self, from: reportJSON)
        let limits = try JSONDecoder().decode(UsageLimitsDTO.self, from: limitsJSON)
        let budgets = try JSONDecoder().decode(UsageBudgetsDTO.self, from: budgetsJSON)
        let overview = SurfaceMapper.usage(report: report, limits: limits, budgets: budgets, projectNames: [:])

        XCTAssertEqual(overview.warnPercent, 80)
        XCTAssertEqual(overview.warnRemainingPercent, 20)
        XCTAssertTrue(overview.hasStaleWindows)
        XCTAssertEqual(overview.totalTokens, 45_000)
        XCTAssertEqual(overview.unpricedTurnCount, 1)
        XCTAssertEqual(overview.limits.first?.windowMinutes, 300)
        XCTAssertEqual(overview.limits.first?.rawLabel, "5시간 세션")
        XCTAssertEqual(overview.limits.first?.stale, true)
        XCTAssertEqual(overview.providerSeries.first?.tokens, 45_000)
        XCTAssertEqual(overview.modelSeries.first?.label, "Model A")
    }

    @MainActor
    func testUsageSheetRespectsSingleSlotCoordinatorAndTokenFormatting() {
        let router = AppRouter()
        router.isPairingPresented = true
        router.isUsagePresented = true
        XCTAssertFalse(router.isUsagePresented)
        XCTAssertEqual(router.sheetCoordinator.activeSheetId, "pairing")
        XCTAssertEqual(router.sheetCoordinator.rejectedNestedSheetCount, 1)

        router.isPairingPresented = false
        router.isUsagePresented = true
        XCTAssertTrue(router.isUsagePresented)
        XCTAssertEqual(router.sheetCoordinator.activeSheetId, "usage-sheet")

        router.leavePreviousComputer()
        XCTAssertFalse(router.isUsagePresented)
        XCTAssertNil(router.sheetCoordinator.activeSheetId)

        XCTAssertEqual(NaraUsageFormatters.tokenCount(950), "950")
        XCTAssertEqual(NaraUsageFormatters.tokenCount(12_000), "1.2만")
        XCTAssertEqual(NaraUsageFormatters.tokenCount(20_000), "2만")
        XCTAssertEqual(NaraUsageFormatters.tokenCount(1_250_000), "125만")
    }

    @MainActor
    func testBrandLogoInnerRingVisibleOnlyInLightMode() {
        let env = EnvironmentValues()
        let lightAlpha = BrandLogoView.innerRingColor(for: .light).resolve(in: env).opacity
        let darkAlpha = BrandLogoView.innerRingColor(for: .dark).resolve(in: env).opacity
        XCTAssertGreaterThan(lightAlpha, 0)
        XCTAssertEqual(darkAlpha, 0)
    }
}
