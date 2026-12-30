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

        XCTAssertNil(
            NaraUsagePaceMath.timeRemainingFraction(resetsAt: now.addingTimeInterval(-30), windowMinutes: 300, now: now)
        )
        XCTAssertNil(
            NaraUsagePaceMath.timeRemainingFraction(resetsAt: now, windowMinutes: 300, now: now)
        )
        XCTAssertNil(
            NaraUsagePaceMath.pace(remainingPercent: 50, resetsAt: now.addingTimeInterval(-30), windowMinutes: 300, now: now)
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
        XCTAssertEqual(groups.map(\.provider), ["p1", "p3", "p2"])

        let first = groups[0]
        XCTAssertEqual(first.primaryAccount?.accountId, "paused")
        XCTAssertTrue(first.primaryAccount?.billingInactive == true)
        XCTAssertEqual(first.additionalAccounts.map(\.accountId), ["a1", "a2", "a3"])
        XCTAssertEqual(first.additionalAccounts[1].lowestRemainingPercent, 9)
        XCTAssertEqual(first.additionalAccounts[1].worstStatus, .warning)
        XCTAssertNil(first.additionalAccounts[2].lowestRemainingPercent)

        let third = groups[1]
        XCTAssertEqual(third.accounts.count, 1)
        XCTAssertTrue(third.accounts[0].windows.isEmpty)
        XCTAssertEqual(third.accounts[0].accountLabel, "none")
        XCTAssertEqual(third.accounts[0].unavailableReason, "not_supported")
        XCTAssertFalse(NaraUsageGrouping.unavailableCopy(for: third.accounts[0].unavailableReason).isEmpty)

        let second = groups[2]
        XCTAssertEqual(second.primaryAccount?.accountId, "solo")
        XCTAssertTrue(second.additionalAccounts.isEmpty)
    }

    func testGroupingKeepsZeroWindowAuthFailedAccountAndMasksDefaultHostIds() {
        let windows = [
            UsageLimitWindow(
                id: "p1:default:p1:w1",
                label: "Provider One · 5시간 세션",
                status: .limited,
                usedPercent: nil,
                resetsAt: nil,
                provider: "p1",
                providerDisplayName: "Provider One",
                accountId: "default:p1",
                rawLabel: "5시간 세션"
            )
        ]
        let summaries = [
            UsageProviderAccountSummary(
                id: "p1:default:p1",
                provider: "p1",
                accountId: "default:p1",
                displayName: "Provider One",
                state: "ok",
                validity: "valid"
            ),
            UsageProviderAccountSummary(
                id: "p1:broken",
                provider: "p1",
                accountId: "broken",
                displayName: "Provider One",
                accountLabel: "회사 계정",
                state: "auth_failed",
                validity: "unavailable",
                unavailableReason: "auth_failed"
            ),
            UsageProviderAccountSummary(
                id: "p2:host:p2",
                provider: "p2",
                accountId: "host:p2",
                displayName: "Provider Two",
                state: "expired",
                validity: "unavailable",
                unavailableReason: "expired"
            )
        ]

        let groups = NaraUsageGrouping.group(windows: windows, summaries: summaries, hostLabel: "집 Mac")
        XCTAssertEqual(groups.map(\.provider), ["p1", "p2"])

        let primary = groups[0].primaryAccount
        XCTAssertEqual(primary?.accountLabel, "내 계정")
        XCTAssertNil(primary?.lowestRemainingPercent)
        XCTAssertEqual(primary?.worstStatus, .limited)

        let broken = groups[0].additionalAccounts.first
        XCTAssertEqual(broken?.accountId, "broken")
        XCTAssertEqual(broken?.accountLabel, "회사 계정")
        XCTAssertTrue(broken?.windows.isEmpty == true)
        XCTAssertEqual(broken?.unavailableReason, "auth_failed")
        XCTAssertEqual(NaraUsageGrouping.collapsedUnavailableLabel(for: broken?.unavailableReason), "로그인 필요")
        XCTAssertEqual(NaraUsageGrouping.unavailableCopy(for: broken?.unavailableReason), "로그인 상태를 확인해야 한도를 볼 수 있어요.")

        let hostDefault = groups[1].primaryAccount
        XCTAssertEqual(hostDefault?.accountLabel, "내 계정")
        XCTAssertEqual(NaraUsageGrouping.collapsedUnavailableLabel(for: hostDefault?.unavailableReason), "로그인 만료")
    }

    func testSeriesSliceUnpricedDistinguishesZeroTurnDayAndCalendarRanges() throws {
        let reportJSON = """
        {
          "timezone": "Asia/Seoul",
          "days": ["2026-12-26", "2026-12-27", "2026-12-28"],
          "totals": {
            "costUsd": 3.0,
            "resolvedCostUsd": null,
            "costStatus": "partial",
            "totalTokens": 1200,
            "unpricedTurns": 1
          },
          "series": {
            "provider": [
              {
                "key": "p1",
                "label": "Provider One",
                "costUsd": 3.0,
                "resolvedCostUsd": null,
                "costStatus": "partial",
                "unpricedTurns": 1,
                "tokens": 1200,
                "dailyCostUsd": [3.0, 0.0, 0.0],
                "dailyResolvedCostUsd": [3.0, null, null],
                "dailyTokens": [1000, 200, 0]
              }
            ]
          }
        }
        """.data(using: .utf8)!
        let limitsJSON = #"{"windows":[]}"#.data(using: .utf8)!
        let budgetsJSON = #"{"budgets":[]}"#.data(using: .utf8)!
        let overview = SurfaceMapper.usage(
            report: try JSONDecoder().decode(UsageReportDTO.self, from: reportJSON),
            limits: try JSONDecoder().decode(UsageLimitsDTO.self, from: limitsJSON),
            budgets: try JSONDecoder().decode(UsageBudgetsDTO.self, from: budgetsJSON),
            projectNames: [:]
        )
        let series = try XCTUnwrap(overview.providerSeries.first)
        XCTAssertEqual(series.costStatus, "partial")
        XCTAssertEqual(series.unpricedTurns, 1)
        XCTAssertEqual(series.dailyResolvedCostUsd, [3.0, nil, nil])

        let pricedDay = NaraUsageSeriesSliceSummary.evaluate(series: series, indices: [0])
        XCTAssertFalse(pricedDay.isUnpriced)
        XCTAssertFalse(pricedDay.isPartial)
        XCTAssertEqual(pricedDay.costUsd, 3.0)

        let unpricedDay = NaraUsageSeriesSliceSummary.evaluate(series: series, indices: [1])
        XCTAssertTrue(unpricedDay.isUnpriced)
        XCTAssertFalse(unpricedDay.isPartial)
        XCTAssertEqual(unpricedDay.tokens, 200)

        let zeroTurnDay = NaraUsageSeriesSliceSummary.evaluate(series: series, indices: [2])
        XCTAssertFalse(zeroTurnDay.isUnpriced)
        XCTAssertFalse(zeroTurnDay.isPartial)
        XCTAssertEqual(zeroTurnDay.costUsd, 0.0)
        XCTAssertEqual(zeroTurnDay.tokens, 0)

        let mixedSeries = UsageSeriesBreakdown(
            id: "provider:mixed",
            key: "mixed",
            label: "Mixed Provider",
            provider: "mixed",
            costUsd: 12.34,
            resolvedCostUsd: nil,
            costStatus: "partial",
            unpricedTurns: 1,
            tokens: 500,
            dailyCostUsd: [12.34, 0.0],
            dailyResolvedCostUsd: [nil, nil],
            dailyTokens: [500, 0]
        )
        let mixedDay = NaraUsageSeriesSliceSummary.evaluate(series: mixedSeries, indices: [0])
        XCTAssertFalse(mixedDay.isUnpriced)
        XCTAssertTrue(mixedDay.isPartial)
        XCTAssertEqual(mixedDay.costUsd, 12.34)
        XCTAssertEqual(mixedDay.tokens, 500)

        let zeroAfterMixed = NaraUsageSeriesSliceSummary.evaluate(series: mixedSeries, indices: [1])
        XCTAssertFalse(zeroAfterMixed.isUnpriced)
        XCTAssertFalse(zeroAfterMixed.isPartial)
        XCTAssertEqual(zeroAfterMixed.costUsd, 0.0)

        let zeroTokenUnpricedLegacy = UsageSeriesBreakdown(
            id: "provider:legacy-zero",
            key: "legacy-zero",
            label: "Legacy Zero",
            provider: "legacy-zero",
            costUsd: 0.0,
            resolvedCostUsd: nil,
            costStatus: "partial",
            unpricedTurns: 1,
            tokens: 0,
            dailyCostUsd: [0.0, 0.0],
            dailyResolvedCostUsd: [],
            dailyTokens: [0, 0]
        )
        let zeroLegacySlice = NaraUsageSeriesSliceSummary.evaluate(series: zeroTokenUnpricedLegacy, indices: [0])
        XCTAssertFalse(zeroLegacySlice.isUnpriced)
        XCTAssertFalse(zeroLegacySlice.isPartial)

        var calendar = Calendar(identifier: .gregorian)
        calendar.timeZone = TimeZone(identifier: "Asia/Seoul")!
        let dec31 = calendar.date(from: DateComponents(year: 2026, month: 12, day: 31, hour: 12))!
        var labels: [String] = []
        for offset in (-61)...0 {
            let day = calendar.date(byAdding: .day, value: offset, to: dec31)!
            let c = calendar.dateComponents([.year, .month, .day], from: day)
            labels.append(String(format: "%04d-%02d-%02d", c.year!, c.month!, c.day!))
        }
        let weekSlice = NaraUsageDateSlice.resolve(labels: labels, range: .week, now: dec31, timezoneIdentifier: "Asia/Seoul")
        XCTAssertEqual(labels[weekSlice.currentIndices.first!], "2026-12-28")
        XCTAssertEqual(labels[weekSlice.currentIndices.last!], "2026-12-31")
        XCTAssertEqual(labels[weekSlice.previousIndices.first!], "2026-12-21")
        XCTAssertEqual(labels[weekSlice.previousIndices.last!], "2026-12-27")
        XCTAssertEqual(weekSlice.priorLabelKo, "지난주")

        let monthSlice = NaraUsageDateSlice.resolve(labels: labels, range: .month, now: dec31, timezoneIdentifier: "Asia/Seoul")
        XCTAssertEqual(labels[monthSlice.currentIndices.first!], "2026-12-01")
        XCTAssertEqual(labels[monthSlice.currentIndices.last!], "2026-12-31")
        XCTAssertEqual(labels[monthSlice.previousIndices.first!], "2026-11-01")
        XCTAssertEqual(labels[monthSlice.previousIndices.last!], "2026-11-30")
        XCTAssertEqual(monthSlice.priorLabelKo, "지난달")

        let jan1 = calendar.date(from: DateComponents(year: 2027, month: 1, day: 1, hour: 0, minute: 30))!
        let postMidnightDay = NaraUsageDateSlice.resolve(labels: labels, range: .day, now: jan1, timezoneIdentifier: "Asia/Seoul")
        XCTAssertTrue(postMidnightDay.currentIndices.isEmpty)
        XCTAssertEqual(labels[postMidnightDay.previousIndices.first!], "2026-12-31")
        XCTAssertEqual(postMidnightDay.priorLabelKo, "어제")
    }

    func testCooldownOnlyReportsMinimumWhenAllVisibleAccountsCoolingDown() {
        let now = Date(timeIntervalSince1970: 1_800_000_000)
        let coolingLong = UsageProviderAccountSummary(
            id: "p1:a1",
            provider: "p1",
            accountId: "a1",
            displayName: "P1",
            nextFetchAllowedAt: now.addingTimeInterval(45)
        )
        let coolingShort = UsageProviderAccountSummary(
            id: "p2:a1",
            provider: "p2",
            accountId: "a1",
            displayName: "P2",
            nextFetchAllowedAt: now.addingTimeInterval(12)
        )
        let ready = UsageProviderAccountSummary(
            id: "p3:a1",
            provider: "p3",
            accountId: "a1",
            displayName: "P3",
            nextFetchAllowedAt: nil
        )
        XCTAssertNil(NaraUsageCooldown.minimumRemainingSeconds(summaries: [coolingLong, ready], now: now))
        XCTAssertEqual(NaraUsageCooldown.minimumRemainingSeconds(summaries: [coolingLong, coolingShort], now: now), 12)
        XCTAssertNil(NaraUsageCooldown.minimumRemainingSeconds(summaries: [], now: now))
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

    func testSurfaceMapperNormalizesDefaultAndHostAccountLabelsInMultiAccountWindows() throws {
        let reportJSON = #"{"days":[],"totals":{"costUsd":0}}"#.data(using: .utf8)!
        let limitsJSON = """
        {
          "windows": [
            {"provider":"p1","accountId":"default:p1","windowId":"5h","label":"5시간 세션","status":"ok","usedPercent":10},
            {"provider":"p1","accountId":"host:p1","windowId":"7d","label":"이번 주","status":"limited"}
          ],
          "summary": {
            "entries": [
              {"provider":"p1","accountId":"default:p1","displayName":"Provider One","state":"ok","validity":"valid"}
            ]
          }
        }
        """.data(using: .utf8)!
        let budgetsJSON = #"{"budgets":[]}"#.data(using: .utf8)!
        let overview = SurfaceMapper.usage(
            report: try JSONDecoder().decode(UsageReportDTO.self, from: reportJSON),
            limits: try JSONDecoder().decode(UsageLimitsDTO.self, from: limitsJSON),
            budgets: try JSONDecoder().decode(UsageBudgetsDTO.self, from: budgetsJSON),
            projectNames: [:]
        )
        XCTAssertEqual(overview.limits.map(\.label), [
            "Provider One · 내 계정 · 5시간 세션",
            "Provider One · 내 계정 · 이번 주"
        ])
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

    func testAccountBreakdownDecodesServerFieldsAndHandlesAbsentOrUnpricedHonesty() throws {
        let reportJSON = """
        {
          "timezone": "Asia/Seoul",
          "days": ["2026-12-23", "2026-12-24"],
          "totals": {"costUsd": 2.0, "totalTokens": 25000},
          "series": {},
          "billing": {},
          "byAccount": [
            {"key":"claude:acc-a","provider":"claude","accountId":"acc-a","label":"개인","totals":{"totalTokens":20000,"resolvedCostUsd":2.0,"costStatus":"reported","turns":3}},
            {"key":"claude:acc-b","provider":"claude","accountId":"acc-b","label":"업무","totals":{"totalTokens":5000,"costStatus":"unknown","unpricedTurns":2,"turns":2}}
          ],
          "dailyByAccount": [
            {"date":"2026-12-23","provider":"claude","accountId":"acc-a","label":"개인","totals":{"totalTokens":12000,"resolvedCostUsd":1.5,"costStatus":"reported","turns":2}},
            {"date":"2026-12-24","provider":"claude","accountId":"acc-a","label":"개인","totals":{"totalTokens":8000,"resolvedCostUsd":0.5,"costStatus":"reported","turns":1}},
            {"date":"2026-12-24","provider":"claude","accountId":"acc-b","label":"업무","totals":{"totalTokens":5000,"costStatus":"unknown","unpricedTurns":2,"turns":2}},
            {"date":"2026-12-01","provider":"claude","accountId":"acc-a","label":"개인","totals":{"totalTokens":99000,"resolvedCostUsd":9.0,"costStatus":"reported","turns":3}}
          ]
        }
        """.data(using: .utf8)!
        let limitsJSON = """
        {
          "windows": [],
          "summary": {
            "entries": [
              {"provider":"claude","accountId":"acc-a","displayName":"Claude","accountLabel":"개인","state":"ok","validity":"valid"},
              {"provider":"claude","accountId":"acc-b","displayName":"Claude","accountLabel":"업무","state":"ok","validity":"valid"}
            ]
          }
        }
        """.data(using: .utf8)!
        let overview = SurfaceMapper.usage(
            report: try JSONDecoder().decode(UsageReportDTO.self, from: reportJSON),
            limits: try JSONDecoder().decode(UsageLimitsDTO.self, from: limitsJSON),
            budgets: try JSONDecoder().decode(UsageBudgetsDTO.self, from: Data(#"{"budgets":[]}"#.utf8)),
            projectNames: [:]
        )
        let tokensResult = NaraUsageAccountBreakdown.compute(
            overview: overview,
            isTokens: true,
            selectedProvider: "claude",
            sliceLabels: ["2026-12-23", "2026-12-24"],
            hasAllDays: true,
            isFullRange: true
        )
        XCTAssertEqual(tokensResult.rows, [
            .init(label: "개인", value: "2만"),
            .init(label: "업무", value: "5,000")
        ])
        let costResult = NaraUsageAccountBreakdown.compute(
            overview: overview,
            isTokens: false,
            selectedProvider: "claude",
            sliceLabels: ["2026-12-23", "2026-12-24"],
            hasAllDays: true,
            isFullRange: true
        )
        XCTAssertEqual(costResult.rows, [
            .init(label: "개인", value: "$2.00"),
            .init(label: "업무", value: "가격 모름")
        ])
        XCTAssertEqual(costResult.totalLabel, "확인된 비용 $2.00")
        XCTAssertTrue(costResult.hasPartialUnpriced)

        let emptyDailyReportJSON = """
        {
          "timezone": "UTC",
          "days": ["2026-12-24"],
          "totals": {"costUsd": 1.25, "totalTokens": 3000},
          "series": {},
          "billing": {},
          "byAccount": [
            {"key":"claude:acc-a","provider":"claude","accountId":"acc-a","label":"default","totals":{"totalTokens":3000,"costUsd":1.25,"costStatus":"partial","unpricedTurns":1,"turns":2}},
            {"key":"claude:acc-z","provider":"claude","accountId":"acc-z","label":"무료","totals":{"totalTokens":1000,"costUsd":0.0,"costStatus":"partial","unpricedTurns":1,"turns":2}}
          ],
          "dailyByAccount": []
        }
        """.data(using: .utf8)!
        let fallbackOverview = SurfaceMapper.usage(
            report: try JSONDecoder().decode(UsageReportDTO.self, from: emptyDailyReportJSON),
            limits: try JSONDecoder().decode(UsageLimitsDTO.self, from: Data(#"{"windows":[],"summary":{"entries":[]}}"#.utf8)),
            budgets: try JSONDecoder().decode(UsageBudgetsDTO.self, from: Data(#"{"budgets":[]}"#.utf8)),
            projectNames: [:]
        )
        let directory = ProviderDirectory([ProviderEntry(id: ProviderId("claude"), displayName: "Claude")])
        let fallbackCost = NaraUsageAccountBreakdown.compute(
            overview: fallbackOverview,
            isTokens: false,
            selectedProvider: nil,
            sliceLabels: ["2026-12-24"],
            hasAllDays: true,
            isFullRange: true,
            providers: directory
        )
        XCTAssertEqual(fallbackCost.rows, [
            .init(label: "Claude · 내 계정", value: "$1.25 (일부)"),
            .init(label: "Claude · 무료", value: "$0.00 (일부)")
        ])
        XCTAssertEqual(fallbackCost.totalLabel, "확인된 비용 $1.25")
        XCTAssertTrue(fallbackCost.hasPartialUnpriced)
        let narrowEmptyFallback = NaraUsageAccountBreakdown.compute(
            overview: fallbackOverview,
            isTokens: false,
            selectedProvider: nil,
            sliceLabels: ["2026-12-24"],
            hasAllDays: true,
            isFullRange: false,
            providers: directory
        )
        XCTAssertTrue(narrowEmptyFallback.rows.isEmpty)
        XCTAssertEqual(narrowEmptyFallback.emptyMessage, "이 기간의 계정별 집계 정보가 없어요.")
        XCTAssertFalse(
            NaraUsageMetricsNotice.shouldShowEmptyNote(
                matchingSeriesEmpty: true,
                hasSelectedProvider: true,
                accountRowsEmpty: fallbackCost.rows.isEmpty
            )
        )
        XCTAssertTrue(
            NaraUsageMetricsNotice.shouldShowPartialHint(
                isTokens: false,
                bodyHasPartial: true,
                accountHasPartial: true
            )
        )
        XCTAssertFalse(
            NaraUsageMetricsNotice.shouldShowPartialHint(
                isTokens: true,
                bodyHasPartial: true,
                accountHasPartial: true
            )
        )

        let oldReportJSON = #"{"timezone":"UTC","days":["2026-12-24"],"totals":{"costUsd":0,"totalTokens":0},"series":{},"billing":{}}"#.data(using: .utf8)!
        let oldOverview = SurfaceMapper.usage(
            report: try JSONDecoder().decode(UsageReportDTO.self, from: oldReportJSON),
            limits: try JSONDecoder().decode(UsageLimitsDTO.self, from: limitsJSON),
            budgets: try JSONDecoder().decode(UsageBudgetsDTO.self, from: Data(#"{"budgets":[]}"#.utf8)),
            projectNames: [:]
        )
        XCTAssertNil(oldOverview.byAccount)
        XCTAssertNil(oldOverview.dailyByAccount)
        let oldResult = NaraUsageAccountBreakdown.compute(
            overview: oldOverview,
            isTokens: true,
            selectedProvider: "claude",
            sliceLabels: ["2026-12-24"],
            hasAllDays: true,
            isFullRange: true
        )
        XCTAssertTrue(oldResult.rows.isEmpty)
        XCTAssertEqual(oldResult.emptyMessage, "계정별 집계 정보가 없어요.")
    }

    func testHiddenModelsParityMatrixMatchesCrossPlatformRules() throws {
        let settingsJSON = """
        {
          "models": {
            "hidden": {"Codex": ["GPT-5.4-MINI", " "]}
          }
        }
        """.data(using: .utf8)!
        let preferences = try XCTUnwrap(try JSONDecoder().decode(DeskSettingsDTO.self, from: settingsJSON).models).domain
        let modelKeep = ComposerModel(
            accountId: "acc-1",
            provider: "codex",
            model: "gpt-5.4",
            label: "GPT-5.4"
        )
        let modelA1 = ComposerModel(
            accountId: "acc-1",
            provider: "codex",
            model: "gpt-5.4-mini",
            label: "GPT-5.4 Mini"
        )
        let modelA2 = ComposerModel(
            accountId: "acc-2",
            provider: "codex",
            model: "gpt-5.4-mini",
            label: "GPT-5.4 Mini"
        )
        let catalog = [modelKeep, modelA1, modelA2]

        struct Case {
            var selected: ComposerModel? = nil
            var currentModel: String? = nil
            var currentProvider: String? = nil
            var currentAccountId: String? = nil
            let expected: [String]
        }

        let cases: [Case] = [
            Case(expected: ["acc-1:gpt-5.4"]),
            Case(selected: modelA1, expected: ["acc-1:gpt-5.4", "acc-1:gpt-5.4-mini"]),
            Case(
                currentModel: "gpt-5.4-mini",
                currentProvider: "CODEX",
                currentAccountId: "acc-2",
                expected: ["acc-1:gpt-5.4", "acc-2:gpt-5.4-mini"]
            ),
            Case(
                currentModel: "gpt-5.4-mini",
                currentProvider: "codex",
                expected: ["acc-1:gpt-5.4", "acc-1:gpt-5.4-mini", "acc-2:gpt-5.4-mini"]
            ),
            Case(
                currentModel: "gpt-5.4 mini",
                expected: ["acc-1:gpt-5.4", "acc-1:gpt-5.4-mini", "acc-2:gpt-5.4-mini"]
            ),
            Case(
                currentModel: "GPT-5.4-MINI",
                currentProvider: "other",
                expected: ["acc-1:gpt-5.4"]
            )
        ]

        for entry in cases {
            let actual = preferences.filteringHiddenModels(
                in: catalog,
                selected: entry.selected,
                currentModel: entry.currentModel,
                currentProvider: entry.currentProvider,
                currentAccountId: entry.currentAccountId
            ).map { "\($0.accountId):\($0.model)" }
            XCTAssertEqual(actual, entry.expected)
        }

        let hostA = ProviderDirectoryScope(
            ConnectionState(
                profiles: [RemoteHostProfile(id: "host-a", label: "A", baseURL: URL(string: "https://a.example")!, environmentId: "env-a")],
                activeProfileId: "host-a"
            )
        )
        let hostB = ProviderDirectoryScope(
            ConnectionState(
                profiles: [RemoteHostProfile(id: "host-b", label: "B", baseURL: URL(string: "https://b.example")!, environmentId: "env-b")],
                activeProfileId: "host-b"
            )
        )
        var cache = ComposerModelPreferenceCache()
        cache.store(preferences, for: hostA)
        XCTAssertEqual(cache.preferences(for: hostA), preferences)
        XCTAssertEqual(cache.preferences(for: hostB), .empty)
        cache.clearIfDifferent(from: hostB)
        XCTAssertEqual(cache.preferences(for: hostA), .empty)
    }

    func testZeroCostAndUnpricedTurnsMatchBetweenBodyAndAccountBreakdown() throws {
        let reportJSON = """
        {
          "timezone": "Asia/Seoul",
          "days": ["2026-12-23", "2026-12-24"],
          "totals": {"costUsd": 0.0, "totalTokens": 3000, "costStatus": "partial", "unpricedTurns": 1, "turns": 2},
          "series": {
            "provider": [
              {
                "key": "claude",
                "label": "Claude",
                "costUsd": 0.0,
                "resolvedCostUsd": null,
                "costStatus": "partial",
                "unpricedTurns": 1,
                "tokens": 3000,
                "dailyCostUsd": [0.0, 0.0],
                "dailyResolvedCostUsd": [0.0, null],
                "dailyTokens": [1000, 2000]
              }
            ]
          },
          "billing": {},
          "dailyByAccount": [
            {"date":"2026-12-23","provider":"claude","accountId":"acc-zero","label":"무료","totals":{"totalTokens":1000,"resolvedCostUsd":0.0,"costStatus":"reported","turns":1}},
            {"date":"2026-12-24","provider":"claude","accountId":"acc-zero","label":"무료","totals":{"totalTokens":2000,"costStatus":"unknown","unpricedTurns":1,"turns":1}}
          ]
        }
        """.data(using: .utf8)!
        let overview = SurfaceMapper.usage(
            report: try JSONDecoder().decode(UsageReportDTO.self, from: reportJSON),
            limits: try JSONDecoder().decode(UsageLimitsDTO.self, from: Data(#"{"windows":[]}"#.utf8)),
            budgets: try JSONDecoder().decode(UsageBudgetsDTO.self, from: Data(#"{"budgets":[]}"#.utf8)),
            projectNames: [:]
        )
        let summary = NaraUsageSeriesSliceSummary.evaluate(series: try XCTUnwrap(overview.providerSeries.first), indices: [0, 1])
        XCTAssertTrue(summary.hasKnownCost)
        XCTAssertTrue(summary.isPartial)
        XCTAssertFalse(summary.isUnpriced)
        let costState = NaraUsageMetricsNotice.sliceCostState(
            isTokens: false,
            hasUnpricedActivity: summary.isUnpriced || summary.isPartial,
            hasKnownCost: summary.hasKnownCost
        )
        XCTAssertTrue(costState.isPartial)
        XCTAssertFalse(costState.isUnpriced)

        let accountResult = NaraUsageAccountBreakdown.compute(
            overview: overview,
            isTokens: false,
            selectedProvider: "claude",
            sliceLabels: ["2026-12-23", "2026-12-24"],
            hasAllDays: true,
            isFullRange: true
        )
        XCTAssertEqual(accountResult.rows, [.init(label: "무료", value: "$0.00 (일부)")])
        XCTAssertEqual(accountResult.totalLabel, "확인된 비용 $0.00")
        XCTAssertTrue(accountResult.hasPartialUnpriced)

        let unknownMissingUnpricedJSON = """
        {
          "timezone": "UTC",
          "days": ["2026-12-24"],
          "totals": {"costUsd": 0.0, "totalTokens": 2000, "costStatus": "unknown", "turns": 2},
          "series": {},
          "billing": {},
          "dailyByAccount": [
            {"date":"2026-12-24","provider":"claude","accountId":"acc-u","label":"미산정","totals":{"totalTokens":2000,"costUsd":0.0,"costStatus":"unknown","turns":2}}
          ]
        }
        """.data(using: .utf8)!
        let unknownOverview = SurfaceMapper.usage(
            report: try JSONDecoder().decode(UsageReportDTO.self, from: unknownMissingUnpricedJSON),
            limits: try JSONDecoder().decode(UsageLimitsDTO.self, from: Data(#"{"windows":[]}"#.utf8)),
            budgets: try JSONDecoder().decode(UsageBudgetsDTO.self, from: Data(#"{"budgets":[]}"#.utf8)),
            projectNames: [:]
        )
        let unknownAccount = NaraUsageAccountBreakdown.compute(
            overview: unknownOverview,
            isTokens: false,
            selectedProvider: "claude",
            sliceLabels: ["2026-12-24"],
            hasAllDays: true,
            isFullRange: true
        )
        XCTAssertEqual(unknownAccount.rows, [.init(label: "미산정", value: "가격 모름")])
        XCTAssertEqual(unknownAccount.totalLabel, "가격을 몰라요")
        XCTAssertFalse(unknownAccount.hasPartialUnpriced)

        let unknownPositiveJSON = """
        {
          "timezone": "UTC",
          "days": ["2026-12-24"],
          "totals": {"costUsd": 1.25, "totalTokens": 2000, "costStatus": "unknown", "turns": 2},
          "series": {},
          "billing": {},
          "dailyByAccount": [
            {"date":"2026-12-24","provider":"claude","accountId":"acc-u","label":"혼합","totals":{"totalTokens":2000,"costUsd":1.25,"costStatus":"unknown","unpricedTurns":1,"turns":2}}
          ]
        }
        """.data(using: .utf8)!
        let unknownPositiveOverview = SurfaceMapper.usage(
            report: try JSONDecoder().decode(UsageReportDTO.self, from: unknownPositiveJSON),
            limits: try JSONDecoder().decode(UsageLimitsDTO.self, from: Data(#"{"windows":[]}"#.utf8)),
            budgets: try JSONDecoder().decode(UsageBudgetsDTO.self, from: Data(#"{"budgets":[]}"#.utf8)),
            projectNames: [:]
        )
        let unknownPositiveAccount = NaraUsageAccountBreakdown.compute(
            overview: unknownPositiveOverview,
            isTokens: false,
            selectedProvider: "claude",
            sliceLabels: ["2026-12-24"],
            hasAllDays: true,
            isFullRange: true
        )
        XCTAssertEqual(unknownPositiveAccount.rows, [.init(label: "혼합", value: "$1.25 (일부)")])
        XCTAssertEqual(unknownPositiveAccount.totalLabel, "확인된 비용 $1.25")
        XCTAssertTrue(unknownPositiveAccount.hasPartialUnpriced)

        let directPartial = NaraUsageSeriesSliceSummary(costUsd: 0.0, tokens: 100, isUnpriced: false, isPartial: true)
        XCTAssertTrue(directPartial.hasKnownCost)

        let sameDayMixedJSON = """
        {
          "timezone": "Asia/Seoul",
          "days": ["2026-12-24"],
          "totals": {"costUsd": 0.0, "totalTokens": 2000, "costStatus": "partial", "unpricedTurns": 1, "turns": 2},
          "series": {
            "provider": [
              {
                "key": "claude",
                "label": "Claude",
                "costUsd": 0.0,
                "resolvedCostUsd": null,
                "costStatus": "partial",
                "unpricedTurns": 1,
                "tokens": 2000,
                "dailyCostUsd": [0.0],
                "dailyResolvedCostUsd": [null],
                "dailyTokens": [2000]
              }
            ]
          },
          "billing": {},
          "dailyByAccount": [
            {"date":"2026-12-24","provider":"claude","accountId":"acc-zero","label":"무료","totals":{"totalTokens":2000,"costUsd":0.0,"resolvedCostUsd":null,"costStatus":"partial","unpricedTurns":1,"turns":2}}
          ]
        }
        """.data(using: .utf8)!
        let sameDayOverview = SurfaceMapper.usage(
            report: try JSONDecoder().decode(UsageReportDTO.self, from: sameDayMixedJSON),
            limits: try JSONDecoder().decode(UsageLimitsDTO.self, from: Data(#"{"windows":[]}"#.utf8)),
            budgets: try JSONDecoder().decode(UsageBudgetsDTO.self, from: Data(#"{"budgets":[]}"#.utf8)),
            projectNames: [:]
        )
        let sameDayAccount = NaraUsageAccountBreakdown.compute(
            overview: sameDayOverview,
            isTokens: false,
            selectedProvider: "claude",
            sliceLabels: ["2026-12-24"],
            hasAllDays: true,
            isFullRange: true
        )
        let sameDaySeries = try XCTUnwrap(sameDayOverview.providerSeries.first)
        let sameDaySummary = NaraUsageSeriesSliceSummary.evaluate(
            series: sameDaySeries,
            indices: [0],
            accountHasKnownCost: sameDayAccount.knownCostProviders.contains("claude"),
            accountHasUnpriced: sameDayAccount.unpricedProviders.contains("claude")
        )
        XCTAssertTrue(sameDaySummary.hasKnownCost)
        XCTAssertTrue(sameDaySummary.isPartial)
        XCTAssertFalse(sameDaySummary.isUnpriced)
        let sameDayBodyState = NaraUsageMetricsNotice.evaluateSeriesSliceCostState(
            overview: sameDayOverview,
            matchingSeries: [sameDaySeries],
            seriesSummaries: [sameDaySeries.id: sameDaySummary],
            indices: [0],
            isTokens: false,
            accountResult: sameDayAccount
        )
        XCTAssertTrue(sameDayBodyState.isPartial)
        XCTAssertFalse(sameDayBodyState.isUnpriced)
        XCTAssertEqual(sameDayAccount.totalLabel, "확인된 비용 $0.00")
        XCTAssertEqual(sameDayAccount.rows, [.init(label: "무료", value: "$0.00 (일부)")])

        let earlyFallbackJSON = """
        {
          "timezone": "UTC",
          "days": [],
          "totals": {"costUsd": 0.0, "resolvedCostUsd": null, "totalTokens": 2000, "costStatus": "partial", "unpricedTurns": 1, "turns": 2},
          "series": {},
          "billing": {},
          "byAccount": [
            {"key":"claude:acc-z","provider":"claude","accountId":"acc-z","label":"무료","totals":{"totalTokens":2000,"costUsd":0.0,"resolvedCostUsd":null,"costStatus":"partial","unpricedTurns":1,"turns":2}}
          ]
        }
        """.data(using: .utf8)!
        let earlyFallbackOverview = SurfaceMapper.usage(
            report: try JSONDecoder().decode(UsageReportDTO.self, from: earlyFallbackJSON),
            limits: try JSONDecoder().decode(UsageLimitsDTO.self, from: Data(#"{"windows":[]}"#.utf8)),
            budgets: try JSONDecoder().decode(UsageBudgetsDTO.self, from: Data(#"{"budgets":[]}"#.utf8)),
            projectNames: [:]
        )
        let earlyAccount = NaraUsageAccountBreakdown.compute(
            overview: earlyFallbackOverview,
            isTokens: false,
            selectedProvider: nil,
            sliceLabels: [],
            hasAllDays: false,
            isFullRange: true
        )
        let fallbackState = NaraUsageMetricsNotice.evaluateFallbackCostState(
            overview: earlyFallbackOverview,
            isTokens: false,
            accountResult: earlyAccount
        )
        XCTAssertTrue(fallbackState.isPartial)
        XCTAssertFalse(fallbackState.isUnpriced)
        XCTAssertEqual(earlyAccount.totalLabel, "확인된 비용 $0.00")
        XCTAssertEqual(earlyAccount.rows, [.init(label: "claude · 무료", value: "$0.00 (일부)")])

        let legacyA = UsageSeriesBreakdown(
            id: "provider:p1",
            key: "p1",
            label: "P1",
            provider: "p1",
            costUsd: 0.0,
            resolvedCostUsd: 0.0,
            costStatus: "reported",
            tokens: 1000,
            dailyCostUsd: [0.0],
            dailyResolvedCostUsd: [],
            dailyTokens: [1000]
        )
        let legacyB = UsageSeriesBreakdown(
            id: "provider:p2",
            key: "p2",
            label: "P2",
            provider: "p2",
            costUsd: 0.0,
            resolvedCostUsd: nil,
            costStatus: "unknown",
            unpricedTurns: 1,
            tokens: 2000,
            dailyCostUsd: [0.0],
            dailyResolvedCostUsd: [],
            dailyTokens: [2000]
        )
        let evalA = NaraUsageSeriesSliceSummary.evaluate(series: legacyA, indices: [0])
        let evalB = NaraUsageSeriesSliceSummary.evaluate(series: legacyB, indices: [0])
        XCTAssertTrue(evalA.hasKnownCost)
        XCTAssertFalse(evalA.isUnpriced)
        XCTAssertFalse(evalB.hasKnownCost)
        XCTAssertTrue(evalB.isUnpriced)
        let legacyBodyState = NaraUsageMetricsNotice.evaluateSeriesSliceCostState(
            overview: earlyFallbackOverview,
            matchingSeries: [legacyA, legacyB],
            seriesSummaries: [legacyA.id: evalA, legacyB.id: evalB],
            indices: [0],
            isTokens: false,
            accountResult: .init(totalLabel: "", rows: [], emptyMessage: nil)
        )
        XCTAssertTrue(legacyBodyState.isPartial)
        XCTAssertFalse(legacyBodyState.isUnpriced)

        let earlyNoAccountJSON = """
        {
          "timezone": "UTC",
          "days": [],
          "totals": {"costUsd": 0.0, "resolvedCostUsd": null, "totalTokens": 2000, "costStatus": "partial", "unpricedTurns": 1, "turns": 2},
          "series": {},
          "billing": {}
        }
        """.data(using: .utf8)!
        let earlyNoAccountOverview = SurfaceMapper.usage(
            report: try JSONDecoder().decode(UsageReportDTO.self, from: earlyNoAccountJSON),
            limits: try JSONDecoder().decode(UsageLimitsDTO.self, from: Data(#"{"windows":[]}"#.utf8)),
            budgets: try JSONDecoder().decode(UsageBudgetsDTO.self, from: Data(#"{"budgets":[]}"#.utf8)),
            projectNames: [:]
        )
        let emptyAccount = NaraUsageAccountBreakdown.compute(
            overview: earlyNoAccountOverview,
            isTokens: false,
            selectedProvider: nil,
            sliceLabels: [],
            hasAllDays: false,
            isFullRange: true
        )
        let earlyNoAccountState = NaraUsageMetricsNotice.evaluateFallbackCostState(
            overview: earlyNoAccountOverview,
            isTokens: false,
            accountResult: emptyAccount
        )
        XCTAssertTrue(earlyNoAccountState.isPartial)
        XCTAssertFalse(earlyNoAccountState.isUnpriced)

        let oldReport = """
        {
          "days": ["2026-12-23", "2026-12-24"],
          "totals": {"costUsd": 5.0, "totalTokens": 2000},
          "byDay": [
            {"key": "2026-12-23", "totals": {"costUsd": 3.5, "turns": 1}},
            {"key": "2026-12-24", "totals": {"costUsd": 1.5, "turns": 1}}
          ]
        }
        """
        var legacy = SurfaceMapper.usage(
            report: try JSONDecoder().decode(UsageReportDTO.self, from: Data(oldReport.utf8)),
            limits: try JSONDecoder().decode(UsageLimitsDTO.self, from: Data(#"{"windows":[]}"#.utf8)),
            budgets: try JSONDecoder().decode(UsageBudgetsDTO.self, from: Data(#"{"budgets":[]}"#.utf8)),
            projectNames: [:]
        )
        let today = ["2026-12-24"]
        func periodCost(_ labels: [String]) -> (cost: Double, state: NaraUsageSliceCostState) {
            NaraUsageMetricsNotice.periodFallback(
                overview: legacy, labels: labels, accountResult: emptyAccount, isTokens: false
            )
        }
        XCTAssertEqual(periodCost(legacy.fullDailyLabels).cost, 5)
        XCTAssertEqual(periodCost(today).cost, 1.5)
        XCTAssertFalse(periodCost(today).state.isUnpriced)
        legacy.dailyTotals = [:]
        XCTAssertTrue(periodCost(today).state.isUnpriced)
        XCTAssertEqual(periodCost(legacy.fullDailyLabels).cost, 5)

        let positiveAccountFallback = NaraUsageAccountBreakdown.Result(
            totalLabel: "확인된 비용 $1.50",
            rows: [.init(label: "개인", value: "$1.50 (일부)")],
            emptyMessage: nil,
            hasPartialUnpriced: true,
            hasKnownCost: true,
            knownCostTotal: 1.50,
            knownCostProviders: ["claude"],
            unpricedProviders: ["claude"]
        )
        XCTAssertEqual(
            NaraUsageMetricsNotice.resolvedFallbackCost(overview: earlyNoAccountOverview, accountResult: positiveAccountFallback),
            1.50
        )

        for resolvedDaily: [Double?] in [[nil], []] {
            let fullRangePartial = UsageSeriesBreakdown(
                id: "provider:p-full",
                key: "p-full",
                label: "P Full",
                provider: "p-full",
                costUsd: 0.0,
                resolvedCostUsd: nil,
                costStatus: "partial",
                unpricedTurns: 1,
                tokens: 1000,
                dailyCostUsd: [0.0],
                dailyResolvedCostUsd: resolvedDaily,
                dailyTokens: [1000]
            )
            let fullEval = NaraUsageSeriesSliceSummary.evaluate(series: fullRangePartial, indices: [0], isFullRange: true)
            XCTAssertTrue(fullEval.hasKnownCost)
            XCTAssertTrue(fullEval.isPartial)
            XCTAssertFalse(fullEval.isUnpriced)
        }

        let legacyPartialZeroDay = UsageSeriesBreakdown(
            id: "provider:p-zero",
            key: "p-zero",
            label: "P Zero",
            provider: "p-zero",
            costUsd: 1.0,
            resolvedCostUsd: nil,
            costStatus: "partial",
            unpricedTurns: 1,
            tokens: 2000,
            dailyCostUsd: [1.0, 0.0],
            dailyResolvedCostUsd: [],
            dailyTokens: [2000, 0]
        )
        let zeroDayEval = NaraUsageSeriesSliceSummary.evaluate(series: legacyPartialZeroDay, indices: [1], isFullRange: false)
        XCTAssertFalse(zeroDayEval.hasKnownCost)
        XCTAssertFalse(zeroDayEval.isPartial)
        XCTAssertFalse(zeroDayEval.isUnpriced)

        let allUnknownZeroTokenJSON = """
        {
          "timezone": "UTC",
          "days": ["2026-12-24"],
          "totals": {"costUsd": 0.0, "totalTokens": 0, "costStatus": "unknown", "unpricedTurns": 1, "turns": 1},
          "series": {},
          "billing": {},
          "dailyByAccount": [
            {"date":"2026-12-24","provider":"claude","accountId":"acc-u","label":"미산정","totals":{"totalTokens":0,"costStatus":"unknown","unpricedTurns":1,"turns":1}}
          ]
        }
        """.data(using: .utf8)!
        let allUnknownOverview = SurfaceMapper.usage(
            report: try JSONDecoder().decode(UsageReportDTO.self, from: allUnknownZeroTokenJSON),
            limits: try JSONDecoder().decode(UsageLimitsDTO.self, from: Data(#"{"windows":[]}"#.utf8)),
            budgets: try JSONDecoder().decode(UsageBudgetsDTO.self, from: Data(#"{"budgets":[]}"#.utf8)),
            projectNames: [:]
        )
        let allUnknownAccount = NaraUsageAccountBreakdown.compute(
            overview: allUnknownOverview,
            isTokens: false,
            selectedProvider: nil,
            sliceLabels: ["2026-12-24"],
            hasAllDays: true,
            isFullRange: true
        )
        let allUnknownBodyState = NaraUsageMetricsNotice.evaluateSeriesSliceCostState(
            overview: allUnknownOverview,
            matchingSeries: [],
            seriesSummaries: [:],
            indices: [0],
            isTokens: false,
            accountResult: allUnknownAccount
        )
        XCTAssertTrue(allUnknownBodyState.isUnpriced)
        XCTAssertFalse(allUnknownBodyState.isPartial)
    }

    @MainActor
    func testComposerModelLoadStateClearsErrorAndIsolatesServerSwitches() async throws {
        final class FakeModelRepo: ComposerModelRepository, @unchecked Sendable {
            var nextModels: (ComposerModelTarget) async throws -> [ComposerModel]
            var nextPreferences: () async throws -> ModelPreferences = { .empty }

            init(nextModels: @escaping (ComposerModelTarget) async throws -> [ComposerModel]) {
                self.nextModels = nextModels
            }

            func fetchComposerModels(for target: ComposerModelTarget) async throws -> [ComposerModel] {
                try await nextModels(target)
            }

            func fetchModelPreferences() async throws -> ModelPreferences {
                try await nextPreferences()
            }
        }

        let hostA = ProviderDirectoryScope(
            ConnectionState(
                profiles: [RemoteHostProfile(id: "host-a", label: "A", baseURL: URL(string: "https://a.example")!, environmentId: "env-a")],
                activeProfileId: "host-a"
            )
        )
        let hostB = ProviderDirectoryScope(
            ConnectionState(
                profiles: [RemoteHostProfile(id: "host-b", label: "B", baseURL: URL(string: "https://b.example")!, environmentId: "env-b")],
                activeProfileId: "host-b"
            )
        )
        let target1 = ComposerModelTarget.session("s-1")
        let target2 = ComposerModelTarget.session("s-2")
        let modelA = ComposerModel(accountId: "acc-a", provider: "codex", model: "gpt-a", label: "GPT A")
        let modelB = ComposerModel(accountId: "acc-b", provider: "codex", model: "gpt-b", label: "GPT B")

        var activeScope = hostA
        var activeTarget = target1
        var state = ComposerModelLoadState()
        let repo = FakeModelRepo { _ in
            throw DomainError.serverRefused(code: "http_500", message: "서버 오류")
        }

        state.beginLoad(scope: hostA, target: target1)
        let failOutcome = await ComposerModelPicker.fetchOutcome(
            repository: repo,
            scope: hostA,
            target: target1,
            selection: nil,
            currentModel: nil,
            currentProvider: nil,
            currentAccountId: nil,
            cachedPreferences: .empty,
            isCurrent: { activeScope == hostA && activeTarget == target1 }
        )
        XCTAssertTrue(state.apply(failOutcome, scope: hostA, target: target1))
        XCTAssertNotNil(state.error)

        repo.nextModels = { _ in [modelA] }
        state.beginLoad(scope: hostA, target: target1)
        XCTAssertNil(state.error)
        let okOutcome = await ComposerModelPicker.fetchOutcome(
            repository: repo,
            scope: hostA,
            target: target1,
            selection: nil,
            currentModel: nil,
            currentProvider: nil,
            currentAccountId: nil,
            cachedPreferences: .empty,
            isCurrent: { activeScope == hostA && activeTarget == target1 }
        )
        XCTAssertTrue(state.apply(okOutcome, scope: hostA, target: target1))
        XCTAssertNil(state.error)
        XCTAssertEqual(state.models, [modelA])

        repo.nextModels = { _ in throw DomainError.serverRefused(code: "http_404", message: "없음") }
        let notFoundOutcome = await ComposerModelPicker.fetchOutcome(
            repository: repo,
            scope: hostA,
            target: target1,
            selection: nil,
            currentModel: nil,
            currentProvider: nil,
            currentAccountId: nil,
            cachedPreferences: .empty,
            isCurrent: { activeScope == hostA && activeTarget == target1 }
        )
        XCTAssertTrue(state.apply(notFoundOutcome, scope: hostA, target: target1))
        XCTAssertNil(state.error)
        XCTAssertEqual(state.models, [])

        var releaseStale: CheckedContinuation<[ComposerModel], Error>?
        let staleStarted = expectation(description: "stale started")
        repo.nextModels = { target in
            if target == target1 {
                staleStarted.fulfill()
                return try await withCheckedThrowingContinuation { continuation in
                    releaseStale = continuation
                }
            }
            return [modelB]
        }

        state.beginLoad(scope: hostA, target: target1)
        let staleTask = Task { @MainActor in
            await ComposerModelPicker.fetchOutcome(
                repository: repo,
                scope: hostA,
                target: target1,
                selection: nil,
                currentModel: nil,
                currentProvider: nil,
                currentAccountId: nil,
                cachedPreferences: .empty,
                isCurrent: { activeScope == hostA && activeTarget == target1 }
            )
        }
        await fulfillment(of: [staleStarted], timeout: 2.0)

        activeScope = hostB
        activeTarget = target2
        state.beginLoad(scope: hostB, target: target2)
        XCTAssertNil(state.models)
        XCTAssertNil(state.error)
        let bOutcome = await ComposerModelPicker.fetchOutcome(
            repository: repo,
            scope: hostB,
            target: target2,
            selection: nil,
            currentModel: nil,
            currentProvider: nil,
            currentAccountId: nil,
            cachedPreferences: .empty,
            isCurrent: { activeScope == hostB && activeTarget == target2 }
        )
        XCTAssertTrue(state.apply(bOutcome, scope: hostB, target: target2))
        XCTAssertEqual(state.models, [modelB])

        releaseStale?.resume(returning: [modelA])
        let staleResult = await staleTask.value
        XCTAssertEqual(staleResult, .ignored)
        XCTAssertFalse(state.apply(staleResult, scope: hostA, target: target1))
        XCTAssertEqual(state.models, [modelB])
        XCTAssertNil(state.error)

        state.beginLoad(scope: hostB, target: target1)
        XCTAssertNil(state.models)
        XCTAssertFalse(state.applyFailure(scope: hostB, target: target2, message: "이전 target 오류"))
        XCTAssertNil(state.error)

        let sessionWithoutAccountJSON = #"{"id":"s-no-acc","provider":"codex","model":"gpt-5.4-mini"}"#.data(using: .utf8)!
        let decodedSession = try JSONDecoder().decode(SnapshotResponseDTO.SessionDTO.self, from: sessionWithoutAccountJSON)
        XCTAssertNil(decodedSession.accountId)
    }
}
