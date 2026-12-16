import AgentFlowDomain
import Foundation
import XCTest
@testable import AgentFlowData
@testable import AgentFlowFeatures

final class WorkspaceNavigationTests: XCTestCase {
    private func project(_ index: Int, name: String? = nil) -> ProjectSummary {
        ProjectSummary(id: "p\(index)", name: name ?? "workspace-\(index)", path: "/project/\(index)", activeSessions: 0, needsYouCount: 0, cardState: .idle)
    }

    @MainActor
    func testDelayedWorkspaceReplyCannotExpireSameHostAfterPairingAgain() throws {
        let url = try XCTUnwrap(URL(string: "http://127.0.0.1:4317"))
        let host = RemoteHostProfile(id: url.absoluteString, label: "Desk", baseURL: url)
        let connection = ConnectionStore(initialState: ConnectionState(), reducer: ConnectionReducer()) { _, _ in }
        connection.send(.pairingSucceeded(host, attemptId: 0))
        let old = WorkspaceRequest(connection.state)
        connection.send(.sessionUnauthorized)
        connection.send(.pairingSucceeded(host, attemptId: connection.state.pairingAttemptId))
        XCTAssertFalse(old.accepts(connection))
        XCTAssertFalse(old.accepts(connection, error: DomainError.unauthorized))
        XCTAssertFalse(connection.state.requiresRepair)
        let current = WorkspaceRequest(connection.state)
        XCTAssertTrue(current.accepts(connection))
        XCTAssertTrue(current.accepts(connection, error: DomainError.unauthorized))
        XCTAssertTrue(connection.state.requiresRepair)
    }

    func testLastProjectAndLongKoreanNamesRemainDistinctAfterSearchAndClear() {
        let common = "atlas-commerce-결제시스템-모바일-프로덕션-작업공간"
        var projects = (1...98).map { project($0) }
        projects.append(project(99, name: common + "-web"))
        projects.append(project(100, name: common + "-api"))
        XCTAssertEqual(ProjectDirectory.matches(projects, query: "  결제시스템  ").map(\.id), ["p99", "p100"])
        XCTAssertEqual(ProjectDirectory.matches(projects, query: "API").first?.id, "p100")
        XCTAssertTrue(ProjectDirectory.matches(projects, query: "없는 대상").isEmpty)
        XCTAssertEqual(ProjectDirectory.matches(projects, query: "").last?.id, "p100")
    }

    func testPinnedRecentAndArchivedFromServerDoNotOverlap() throws {
        let data = Data(#"""
        {"projects":[{"id":"x","name":"보관","path":"/x","archivedAt":"2026-12-12"},{"id":"a","name":"고정","path":"/a","pinned":true},{"id":"b","name":"일반","path":"/b"},{"id":"c","name":"최근","path":"/c"}],"sessions":[{"id":"s0","projectId":"b","title":"삭제됨","archivedAt":"2026-12-12"},{"id":"s1","projectId":"c","title":"결제","updatedAt":"2026-12-12T00:00:00Z"}]}
        """#.utf8)
        let projects = DtoMapper.mapRegisteredProjects(try JSONDecoder().decode(SnapshotResponseDTO.self, from: data))
        let groups = ProjectDirectory(projects)
        XCTAssertEqual(groups.pinned.map(\.id), ["a"])
        XCTAssertEqual(groups.recent.map(\.id), ["c"])
        XCTAssertEqual(groups.other.map(\.id), ["b"])
        XCTAssertNil(groups.activeSessions["s0"])
        XCTAssertEqual(groups.activeSessions["s1"]?.projectId, "c")
    }

    func testSwitchingTargetDuringSendCannotRedirectOrDuplicateFirstTurn() {
        let reducer = OrchestratorReducer()
        var state = OrchestratorState()
        for (attempt, index) in [1, 100, 1].enumerated() {
            let target = project(index)
            let token = attempt + 1
            let selected = reducer.reduce(state: state, intent: .selectProjectTarget(id: target.id, name: target.name))
            let draft = reducer.reduce(state: selected.state, intent: .updateComposer("첫 요청"))
            let first = reducer.reduce(state: draft.state, intent: .submitPrompt)
            XCTAssertEqual(first.effects, [.sendHomeProjectRequest(input: HomeProjectRequestInput(content: "첫 요청", targetProjectId: target.id), rawInput: "첫 요청", fallbackTargetName: target.name, sendToken: token)])
            let switched = reducer.reduce(state: first.state, intent: .selectProjectTarget(id: "other", name: "다른 프로젝트"))
            XCTAssertEqual(switched.state.selectedProjectId, target.id)
            let duplicate = reducer.reduce(state: switched.state, intent: .updateComposer("중복"))
            XCTAssertTrue(reducer.reduce(state: duplicate.state, intent: .submitPrompt).effects.isEmpty)
            let receipt = HomeProjectRequestResult.delivered(bindingId: "b\(token)", homeMessageId: "m\(token)", projectId: target.id, sessionId: "s\(index)")
            state = reducer.reduce(state: first.state, intent: .projectRequestResolved(receipt, content: "첫 요청", fallbackTargetName: target.name, sendToken: token)).state
            XCTAssertFalse(state.isSending)
        }
    }

    func testRemovedSelectionAndLateIssuesCannotLeakAcrossProjects() {
        let projects = [project(1), project(2)]
        let reducer = ProjectsReducer()
        let initial = reducer.reduce(state: ProjectsState(), intent: .loaded(projects)).state
        let issue = IssueSummary(id: "p1#4", projectId: "p1", number: 4, title: "늦은 응답", cardState: .idle, assignee: nil)
        let loaded = reducer.reduce(state: initial, intent: .issuesLoaded([issue])).state
        XCTAssertEqual(loaded.issues.map(\.id), ["p1#4"])
        let switched = reducer.reduce(state: loaded, intent: .selectProject("p2")).state
        XCTAssertTrue(switched.issues.isEmpty)
        XCTAssertTrue(reducer.reduce(state: switched, intent: .issuesLoaded([issue])).state.issues.isEmpty)
        let removed = reducer.reduce(state: switched, intent: .loaded([projects[0]]))
        XCTAssertEqual(removed.state.selectedProjectId, "p1")
        XCTAssertEqual(removed.effects, [.fetchIssues(projectId: "p1")])
        XCTAssertNil(reducer.reduce(state: removed.state, intent: .loaded([])).state.selectedProjectId)
    }

    func testSettingsSearchIncludesActionAliasesAndClears() {
        XCTAssertEqual(DeskPreference.matches(" 색상 "), [.bots])
        XCTAssertEqual(DeskPreference.matches("조용한 시간"), [.notifications])
        XCTAssertEqual(DeskPreference.matches(""), DeskPreference.allCases.filter { $0 != .codeReview })
        XCTAssertEqual(DeskPreference.matches("", parallelReviewAvailable: true), DeskPreference.allCases)
    }

    func testUtilityModelSearchAndTitleRequireExplicitSnapshotSupport() throws {
        let cases: [(String, Bool)] = [
            ("", false),
            (#""capabilities":{"schema":1,"items":{}},"#, false),
            (#""capabilities":{"schema":2,"items":{"settings.utility_model":{"state":"available"}}},"#, false),
            (#""capabilities":{"schema":1,"items":{"settings.utility_model":{"state":"unavailable","reason":"disabled"}}},"#, false),
            (#""capabilities":{"schema":1,"items":{"settings.utility_model":{"state":"available"}}},"#, true)
        ]
        for (capabilities, expected) in cases {
            let body = #"{\#(capabilities)"settings":{"imageGeneration":{"engine":"auto"},"utilityModel":{"provider":"auto","model":"configured"}}}"#
            let settings = try JSONDecoder().decode(WorkspaceClient.ModelSettings.self, from: Data(body.utf8))
            let available = settings.utilityModelAvailable
            XCTAssertEqual(settings.imageGeneration?.engine, "auto")
            XCTAssertEqual(settings.utilityModel?.provider, expected ? "auto" : nil)
            XCTAssertEqual(DeskPreference.matches("보조 모델", utilityModelAvailable: available), expected ? [.images] : [])
            XCTAssertEqual(DeskPreference.matches("이미지", utilityModelAvailable: available), [.images])
            XCTAssertEqual(DeskPreference.images.title(utilityModelAvailable: available).contains("보조 모델"), expected)
        }
    }

    func testUnpricedTurnsAreNotZeroCost() throws {
        func overview(_ unpriced: Int) throws -> UsageOverview {
            let decoder = JSONDecoder()
            return try SurfaceMapper.usage(
                report: decoder.decode(UsageReportDTO.self, from: Data("{\"days\":[],\"totals\":{\"costUsd\":0,\"unpricedTurns\":\(unpriced)}}".utf8)),
                limits: decoder.decode(UsageLimitsDTO.self, from: Data(#"{"windows":[]}"#.utf8)),
                budgets: decoder.decode(UsageBudgetsDTO.self, from: Data(#"{"budgets":[]}"#.utf8)),
                projectNames: [:]
            )
        }
        XCTAssertEqual(try overview(0).costLabel, UsageFormat.usd(0))
        XCTAssertEqual(try overview(2).costLabel, "비용 미상 · 미산정 2턴")
    }
}
