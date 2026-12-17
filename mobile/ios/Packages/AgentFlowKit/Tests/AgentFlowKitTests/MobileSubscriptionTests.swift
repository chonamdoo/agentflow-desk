import AgentFlowData
@testable import AgentFlowFeatures
import Foundation
import XCTest

final class MobileSubscriptionTests: XCTestCase {
    private let now = Date(timeIntervalSince1970: 0)

    private func page(_ json: String) throws -> MobileSubscriptionPage {
        try JSONDecoder().decode(MobileSubscriptionPage.self, from: Data(json.utf8))
    }

    func testServerSummaryKeepsHostAndSelectedAccountSeparateAndIgnoresUnlinkedWindows() throws {
        let response = try page("""
        {"summary":{"refreshAfterSeconds":60,"entries":[
          {"provider":"next","accountId":"default:next","displayName":"Next","source":"host","state":"available","remainingPercent":0},
          {"provider":"next","accountId":"two","displayName":"Next","source":"account","accountLabel":"작업","state":"available","remainingPercent":56,"windowId":"5h"},
          {"provider":"other","accountId":"three","displayName":"Other","source":"account","state":"unknown"}
        ]},"windows":[
          {"provider":"next","accountId":"default:next","windowId":"5h","label":"5h","status":"limited","usedPercent":100},
          {"provider":"next","accountId":"two","windowId":"weekly","label":"7d","status":"ok","usedPercent":12},
          {"provider":"next","accountId":"two","windowId":"5h","label":"5h","status":"ok","usedPercent":44},
          {"provider":"next","accountId":"three","windowId":"weekly","label":"7d","status":"ok","usedPercent":99},
          {"provider":"other","accountId":"three","windowId":"weekly","label":"7d","status":"expired","usedPercent":5},
          {"provider":"other","accountId":"three","windowId":"5h","label":"5h","status":"ok","stale":true,"usedPercent":5}
        ]}
        """)
        let snapshot = try XCTUnwrap(response.readings(selected: "two", now: now))
        XCTAssertEqual(snapshot.rows.map(\.label), ["Next · 작업", "Next · 기본", "Other"])
        XCTAssertEqual(snapshot.rows.map(\.accountId), ["two", "default:next", "three"])
        XCTAssertEqual(snapshot.rows.map { $0.amount(at: now).label }, ["56% 남음", "0% 남음", "미확인"])
        XCTAssertEqual(snapshot.refreshAfter, 60)
    }

    func testResetCutsShortServerTTLAndInvalidatesOldValue() throws {
        let response = try page("""
        {"summary":{"refreshAfterSeconds":75,"entries":[
          {"provider":"next","accountId":"one","displayName":"Next","source":"account","state":"available","remainingPercent":89,"resetsAt":"1970-01-01T00:00:15Z"}
        ]}}
        """)
        XCTAssertEqual(try response.readings(selected: nil, now: now)?.refreshAfter, 15)
        let after = now.addingTimeInterval(15)
        XCTAssertEqual(try response.readings(selected: nil, now: after)?.rows.first?.amount(at: after), .expired)
        XCTAssertEqual(try response.readings(selected: nil, now: after)?.refreshAfter, 75)
    }

    func testUnavailableStatesNeverShowAReportedPercentage() throws {
        let response = try page("""
        {"summary":{"refreshAfterSeconds":60,"entries":[
          {"provider":"next","accountId":"a","displayName":"Next","source":"account","state":"stale","remainingPercent":23},
          {"provider":"next","accountId":"b","displayName":"Next","source":"account","state":"expired","remainingPercent":0},
          {"provider":"next","accountId":"c","displayName":"Next","source":"account","state":"unmetered"},
          {"provider":"next","accountId":"d","displayName":"Next","source":"account","state":"available","remainingPercent":101},
          {"provider":"next","accountId":"e","displayName":"Next","source":"account","state":"available"}
        ]}}
        """)
        let values = try response.readings(selected: nil, now: now)?.rows.map { $0.amount(at: now) }
        XCTAssertEqual(values, [.stale, .expired, .unmetered, .unknown, .unknown])
    }

    func testMissingSummaryIsDifferentFromEmptyAndZero() throws {
        XCTAssertNil(try page(#"{"windows":[]}"#).readings(selected: nil, now: now))
        let empty = try page(#"{"summary":{"refreshAfterSeconds":20,"entries":[]}}"#)
        XCTAssertEqual(try empty.readings(selected: nil, now: now)?.rows.count, 0)
        XCTAssertEqual(try empty.readings(selected: nil, now: now)?.refreshAfter, 20)
    }
}
