import AgentFlowDomain
import Foundation
import SwiftUI
import XCTest
@testable import AgentFlowData
@testable import AgentFlowFeatures
#if os(macOS)
import AppKit
#endif

final class ProjectOpenCountTests: XCTestCase {
    private let now = Date(timeIntervalSince1970: 1_798_243_200)
    private let offline = "연결이 끊겼습니다. 다시 불러오세요."

    private func list(_ json: String) throws -> ProjectOpenList {
        try JSONDecoder().decode(ProjectOpenList.self, from: Data(json.utf8))
    }

    private func resolve(
        _ states: [String], connected: Bool = true, message: String? = nil,
        at: String? = nil, error: String? = nil, known: Bool = true
    ) -> ProjectOpenCount {
        ProjectOpenCount.resolve(
            states: states, connected: connected, connectionMessage: message,
            lastSyncAt: at, lastError: error, repositoryKnown: known
        )
    }

    private func synced(_ states: [String]) -> ProjectOpenCount {
        resolve(states, at: "2026-12-23T00:00:00Z")
    }

    func testServerListsBecomeOpenCountsIncludingDraftPullRequests() throws {
        let issues = try list(#"{"connection":{"connected":true},"sync":{"lastSyncAt":"2026-12-23T00:00:00Z","lastError":null},"issues":[{"state":"open"},{"state":"closed"},{"state":"open"}]}"#)
        let prs = try list(#"{"connection":{"connected":true},"sync":{"lastSyncAt":"2026-12-23T00:00:00Z"},"prs":[{"state":"open"},{"state":"draft"},{"state":"merged"},{"state":"closed"}]}"#)

        XCTAssertEqual(try issues.count(.issues, repositoryKnown: true).valueText, "2개")
        XCTAssertEqual(try prs.count(.prs, repositoryKnown: true).valueText, "2개")
        XCTAssertThrowsError(try issues.count(.prs, repositoryKnown: true))
    }

    func testListThatReachedTheServerSyncLimitIsShownAsAtLeast() {
        let below = Array(repeating: "open", count: 99)
        let full = Array(repeating: "open", count: 50) + Array(repeating: "closed", count: 50)

        XCTAssertEqual(synced(below).valueText, "99개")
        XCTAssertEqual(synced(full).valueText, "50개 이상")
        XCTAssertEqual(synced(full).noteText(now: now), "일부만 가져온 목록입니다. 3일 전 확인")
        let hidden = synced(Array(repeating: "closed", count: 100))
        XCTAssertEqual(hidden.valueText, "알 수 없음")
        XCTAssertEqual(hidden.spokenText(now: now), "알 수 없음, 일부만 가져온 목록입니다. 3일 전 확인")
    }

    func testEveryUnknownStateSaysTheSameWordsAsAndroidWithItsReason() {
        let unknown: [ProjectOpenCount] = [
            .loading, .failed(offline), .noGitHub("로그인이 필요합니다"), .notFetched, .syncFailed("rate limited")
        ]

        XCTAssertEqual(unknown.map(\.valueText), ["읽는 중", "읽지 못함", "GitHub 연결 없음", "가져온 적 없음", "가져오지 못함"])
        XCTAssertEqual(unknown.map { $0.noteText(now: now) }, [
            nil, offline, "로그인이 필요합니다", "연결된 컴퓨터가 아직 GitHub에서 가져오지 않았습니다.", "rate limited"
        ])
        XCTAssertEqual(synced([]).valueText, "0개")
        XCTAssertNil(resolve([], at: "not a time").noteText(now: now))
    }

    func testMissingSyncIsNeverReportedAsZero() {
        XCTAssertEqual(resolve([]), .notFetched)
        XCTAssertEqual(resolve([], known: false), .noGitHub(nil))
        XCTAssertEqual(resolve([], error: "boom"), .syncFailed("boom"))
        XCTAssertEqual(resolve([], connected: false, message: "로그인이 필요합니다"), .noGitHub("로그인이 필요합니다"))
        XCTAssertEqual(resolve(["open"], connected: false, at: "2026-12-23T00:00:00Z"), .noGitHub(nil))
        XCTAssertEqual(resolve(["open"]).valueText, "1개 이상")
        XCTAssertEqual(
            resolve(["open"], at: "2026-12-23T00:00:00Z", error: "boom").noteText(now: now),
            "마지막 가져오기 실패 3일 전 확인"
        )
        XCTAssertEqual(resolve(["open"], at: "2026-12-23T00:00:00Z", error: " ").noteText(now: now), "3일 전 확인")
    }

    func testAFetchedCountSaysHowLongAgoItWasFetched() throws {
        let issues = try list(#"{"connection":{"connected":true},"sync":{"lastSyncAt":"2026-12-23T00:00:00.123456789+00:00"},"issues":[]}"#)

        XCTAssertEqual(try issues.count(.issues, repositoryKnown: true).noteText(now: now), "3일 전 확인")
        XCTAssertEqual(try issues.count(.issues, repositoryKnown: true).valueText, "0개")
    }

    func testAFailedReadSaysWhy() {
        func reason(_ error: DomainError, _ kind: ProjectOpenKind = .issues) -> String {
            ProjectOpenCountReader.reason(error, kind)
        }

        XCTAssertEqual(reason(.transportFailure(.timedOut, "timeout")), offline)
        XCTAssertEqual(reason(.networkFailure("HTTP 500")), "이슈를 읽지 못했습니다 (HTTP 500)")
        XCTAssertEqual(reason(.networkFailure("HTTP 502"), .prs), "PR을 읽지 못했습니다 (HTTP 502)")
        XCTAssertEqual(reason(.networkFailure("응답을 읽지 못했습니다: x")), "서버 응답 형식을 확인할 수 없습니다. 다시 불러오세요.")
        XCTAssertEqual(reason(.serverRefused(code: "never_seen", message: "서버가 준 까닭")), "서버가 준 까닭")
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
        let three = ProjectOpenCount.count(3, atLeast: false, syncFailed: false)
        var state = ProjectOpenCountsState()

        state.begin(first)
        state.finish(three, of: .issues, for: first)
        XCTAssertEqual(state.visible(.issues, for: first), three)
        XCTAssertEqual(state.visible(.prs, for: first), .loading)
        XCTAssertEqual(state.visible(.issues, for: request("alpha", "p2")), .loading)
        XCTAssertEqual(state.visible(.issues, for: request("beta", "p1")), .loading)
        XCTAssertEqual(state.visible(.issues, for: request("alpha", "p1", active: false)), .failed(offline))

        state.begin(request("alpha", "p2"))
        state.finish(three, of: .issues, for: first)
        XCTAssertEqual(state.visible(.issues, for: request("alpha", "p2")), .loading)
    }

    func testAComputerThatCannotBeReachedIsAFailedReadNotZero() async {
        let request = ProjectOpenCountsRequest(
            scope: DirectoryScope(ConnectionState()), projectID: "p1", hasRepository: true, active: true
        )

        let unreadable = await ProjectOpenCountReader.read(.issues, request: request, client: nil)

        XCTAssertEqual(unreadable.count, .failed(offline))
    }

    #if os(macOS)
    @MainActor
    func testOnlyTheIssueCardOpensTheList() throws {
        let host = try ScreenActionDesk.host("desk")
        let connection = ConnectionStore(initialState: ConnectionState(), reducer: ConnectionReducer()) { _, _ in }
        connection.send(.pairingSucceeded(host, attemptId: 0))
        connection.send(.sessionUnauthorized)
        let project = ProjectSummary(
            id: "p1", name: "Atlas", path: "/work/atlas", activeSessions: 0, needsYouCount: 0, cardState: .idle
        )
        var opened = 0
        let screen = HostedScreen(ProjectOpenCounts(project: project, connection: connection, openList: { opened += 1 }))
        defer { screen.close() }
        func role(_ id: String) -> NSAccessibility.Role? {
            (screen.element(id) as AnyObject?)?.accessibilityRole?()
        }

        XCTAssertNotNil(screen.element("project-open-prs"))
        XCTAssertEqual(role("project-open-issues"), .button)
        XCTAssertNotEqual(role("project-open-prs"), .button)
        screen.press("project-open-prs")
        XCTAssertEqual(opened, 0)
        XCTAssertTrue(screen.press("project-open-issues"))
        XCTAssertEqual(opened, 1)
    }
    #endif
}
