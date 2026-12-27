import AgentFlowDomain
@testable import AgentFlowFeatures
import Foundation
import XCTest

final class ScheduleCalendarWindowTests: XCTestCase {
    private var seoul: Calendar {
        var calendar = Calendar(identifier: .gregorian)
        calendar.timeZone = TimeZone(identifier: "Asia/Seoul")!
        return calendar
    }

    private func date(_ year: Int, _ month: Int, _ day: Int, _ hour: Int = 0, _ minute: Int = 0) -> Date {
        seoul.date(from: DateComponents(year: year, month: month, day: day, hour: hour, minute: minute))!
    }

    func testRoutineActionsKeepTheirScopeAndHostRestrictions() {
        for scope: MobileScope? in [nil, .readonly, .standard] {
            for mode: HostMode? in [nil, .normal, .bootHold, .quarantine, .adopting] {
                for stopped in [true, false] {
                    let allowed = scope == .standard && !stopped
                    XCTAssertEqual(
                        MobileBotActionGate.canManageBotRoutines(scope: scope, estopActive: stopped, hostMode: mode),
                        allowed && (mode == nil || mode == .normal || mode == .bootHold)
                    )
                    XCTAssertEqual(
                        MobileBotActionGate.canRunBotRoutineNow(scope: scope, estopActive: stopped, hostMode: mode),
                        allowed && (mode == nil || mode == .normal)
                    )
                }
            }
        }
    }

    func testARunWaitingForThePersonIsNotShownAsAnUnknownState() {
        let occurrence = ScheduleCalendarOccurrence(
            id: "o1", routineId: "r1", botId: "b1", botName: "점검 봇", title: "점검",
            scheduledAtMs: 0, status: "needs_you"
        )
        XCTAssertEqual(occurrence.statusLabel, "확인 필요")
        XCTAssertEqual(occurrence.statusTone, .needs)
    }
}
