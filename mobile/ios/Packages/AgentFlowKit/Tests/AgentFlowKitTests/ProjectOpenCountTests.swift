import AgentFlowDomain
import Foundation
import XCTest
@testable import AgentFlowData
@testable import AgentFlowFeatures

final class ProjectOpenCountTests: XCTestCase {
    private func list(_ json: String) throws -> ProjectOpenList {
        try JSONDecoder().decode(ProjectOpenList.self, from: Data(json.utf8))
    }

    private func synced(_ states: [String]) -> ProjectOpenCount {
        ProjectOpenCount.resolve(states: states, connected: true, lastSyncAt: "2026-12-23T00:00:00Z", lastError: nil)
    }

    func testServerListsBecomeOpenCountsIncludingDraftPullRequests() throws {
        let issues = try list(#"{"connection":{"connected":true},"sync":{"lastSyncAt":"2026-12-23T00:00:00Z","lastError":null},"issues":[{"state":"open"},{"state":"closed"},{"state":"open"}]}"#)
        let prs = try list(#"{"connection":{"connected":true},"sync":{"lastSyncAt":"2026-12-23T00:00:00Z"},"prs":[{"state":"open"},{"state":"draft"},{"state":"merged"},{"state":"closed"}]}"#)

        XCTAssertEqual(try issues.count(.issues).valueText, "2")
        XCTAssertEqual(try prs.count(.prs).valueText, "2")
        XCTAssertThrowsError(try issues.count(.prs))
    }

    func testListThatReachedTheServerSyncLimitIsShownAsAtLeast() {
        let below = Array(repeating: "open", count: 99)
        let full = Array(repeating: "open", count: 50) + Array(repeating: "closed", count: 50)

        XCTAssertEqual(synced(below).valueText, "99")
        XCTAssertEqual(synced(full).valueText, "50개 이상")
        XCTAssertEqual(synced(full).spokenText, "50개 이상")
        let hidden = synced(Array(repeating: "closed", count: 100))
        XCTAssertEqual(hidden.valueText, "—")
        XCTAssertEqual(hidden.spokenText, "일부만 읽어 알 수 없음")
    }

    func testUnreadStatesDifferFromEachOtherAndFromZero() {
        let unread: [ProjectOpenCount] = [.loading, .failed, .noGitHub, .notFetched]

        XCTAssertEqual(unread.map(\.valueText), ["—", "—", "—", "—"])
        XCTAssertEqual(unread.map(\.spokenText), ["읽는 중", "읽지 못함", "GitHub 연결 없음", "GitHub에서 가져오기 전"])
        XCTAssertEqual(synced([]).valueText, "0")
        XCTAssertEqual(synced([]).spokenText, "0개")
        XCTAssertNil(synced([]).noteText)
    }

    func testMissingSyncIsNeverReportedAsZero() {
        func resolve(_ states: [String], connected: Bool = true, at: String? = nil, error: String? = nil) -> ProjectOpenCount {
            ProjectOpenCount.resolve(states: states, connected: connected, lastSyncAt: at, lastError: error)
        }

        XCTAssertEqual(resolve([]), .notFetched)
        XCTAssertEqual(resolve([], connected: false), .noGitHub)
        XCTAssertEqual(resolve([], error: "boom"), .failed)
        XCTAssertEqual(resolve(["open"]).valueText, "1개 이상")
        XCTAssertEqual(resolve(["open"], connected: false, at: "t").spokenText, "1개, 이전에 가져온 수")
        XCTAssertEqual(resolve(["open"], at: "t", error: "boom").noteText, "이전에 가져온 수")
    }

    func testAFetchedCountSaysHowLongAgoItWasFetched() throws {
        let now = try XCTUnwrap(ISO8601DateFormatter().date(from: "2026-12-23T00:00:00Z"))
        let issues = try list(#"{"connection":{"connected":true},"sync":{"lastSyncAt":"2026-12-20T00:00:00.123456789+00:00"},"issues":[]}"#)

        XCTAssertEqual(try issues.count(.issues).age(now: now), "3일 전 확인")
        XCTAssertEqual(try issues.count(.issues).valueText, "0")
        XCTAssertNil(ProjectOpenCount.notFetched.age(now: now))
        XCTAssertNil(ProjectOpenCount.loading.age(now: now))
    }

    func testPullingToRefreshReadsTheCountsAgain() {
        func request(_ refresh: Int) -> ProjectOpenCountsRequest {
            ProjectOpenCountsRequest(
                scope: DirectoryScope(ConnectionState()), projectID: "p1", hasRepository: true, active: true, refresh: refresh
            )
        }
        XCTAssertNotEqual(request(0), request(1))
    }

    func testAnotherProjectOrComputerNeverShowsThePreviousNumber() {
        func scope(_ environment: String) -> DirectoryScope {
            let host = RemoteHostProfile(id: "p", label: "Desk", baseURL: URL(fileURLWithPath: "/host"), environmentId: environment)
            return DirectoryScope(ConnectionState(profiles: [host], activeProfileId: host.id))
        }
        func request(_ environment: String, _ project: String, active: Bool = true) -> ProjectOpenCountsRequest {
            ProjectOpenCountsRequest(scope: scope(environment), projectID: project, hasRepository: true, active: active)
        }
        let first = request("alpha", "p1")
        let three = ProjectOpenCount.count(3, atLeast: false, stale: false)
        var state = ProjectOpenCountsState()

        state.begin(first)
        state.finish(three, of: .issues, for: first)
        XCTAssertEqual(state.visible(.issues, for: first), three)
        XCTAssertEqual(state.visible(.prs, for: first), .loading)
        XCTAssertEqual(state.visible(.issues, for: request("alpha", "p2")), .loading)
        XCTAssertEqual(state.visible(.issues, for: request("beta", "p1")), .loading)
        XCTAssertEqual(state.visible(.issues, for: request("alpha", "p1", active: false)), .failed)

        state.begin(request("alpha", "p2"))
        state.finish(three, of: .issues, for: first)
        XCTAssertEqual(state.visible(.issues, for: request("alpha", "p2")), .loading)
    }

    func testProjectWithoutRepositoryDiffersFromAnUnreadableOne() async {
        func request(hasRepository: Bool) -> ProjectOpenCountsRequest {
            ProjectOpenCountsRequest(scope: DirectoryScope(ConnectionState()), projectID: "p1", hasRepository: hasRepository, active: true)
        }

        let unlinked = await ProjectOpenCountReader.read(.issues, request: request(hasRepository: false), client: nil)
        let unreadable = await ProjectOpenCountReader.read(.issues, request: request(hasRepository: true), client: nil)

        XCTAssertEqual(unlinked.count, .noGitHub)
        XCTAssertEqual(unreadable.count, .failed)
    }
}
