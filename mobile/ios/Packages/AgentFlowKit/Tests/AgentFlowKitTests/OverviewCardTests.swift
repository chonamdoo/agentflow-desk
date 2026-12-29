@testable import AgentFlowData
@testable import AgentFlowDesignSystem
@testable import AgentFlowDomain
@testable import AgentFlowFeatures
import Foundation
import XCTest

final class OverviewCardTests: XCTestCase {
    func testOverviewSummaryFormatting() {
        XCTAssertEqual(OverviewSummary.workItemsTrailing(done: 3, total: 4), "3/4")
        XCTAssertEqual(OverviewSummary.workItemsRowText(done: 3, total: 4), "할 일 3/4")
        XCTAssertEqual(OverviewSummary.diffTrailing(additions: 42, deletions: 17), "+42 −17")
        XCTAssertEqual(OverviewSummary.diffRowText(additions: 42, deletions: 17), "Diff +42 −17")
        XCTAssertEqual(OverviewSummary.artifactsTrailing(count: 5), "5")
        XCTAssertEqual(OverviewSummary.artifactsRowText(count: 5), "결과 5")
        XCTAssertEqual(OverviewSummary.artifactsRowText(count: -2), "결과 0")
        XCTAssertEqual(OverviewSummary.githubTrailing(count: 2), "2")
        XCTAssertEqual(OverviewSummary.githubRowText(count: 2), "이슈 · PR 2")
        XCTAssertEqual(OverviewSummary.liveSurfaceTrailing(deviceName: "Pixel 10"), "Pixel 10")
        XCTAssertEqual(OverviewSummary.liveSurfaceRowText(deviceName: "Pixel 10"), "실행 화면 Pixel 10")
        XCTAssertEqual(OverviewSummary.liveSurfaceTrailing(deviceName: "   "), "기기 보기")
        XCTAssertEqual(OverviewSummary.liveSurfaceRowText(deviceName: nil), "실행 화면")
    }

    func testWorkItemsCountsExcludeDroppedItems() {
        let items = [
            SessionWorkItem(id: "w1", sessionId: "s1", projectId: "p1", originTurnSeq: 1, title: "A", assignee: nil, dependsOn: [], verbatimConstraint: nil, status: .verifiedDone, evidenceRef: nil, revision: 1, createdAt: "", updatedAt: ""),
            SessionWorkItem(id: "w2", sessionId: "s1", projectId: "p1", originTurnSeq: 1, title: "B", assignee: nil, dependsOn: [], verbatimConstraint: nil, status: .verifiedDone, evidenceRef: nil, revision: 1, createdAt: "", updatedAt: ""),
            SessionWorkItem(id: "w3", sessionId: "s1", projectId: "p1", originTurnSeq: 1, title: "C", assignee: nil, dependsOn: [], verbatimConstraint: nil, status: .verifiedDone, evidenceRef: nil, revision: 1, createdAt: "", updatedAt: ""),
            SessionWorkItem(id: "w4", sessionId: "s1", projectId: "p1", originTurnSeq: 1, title: "D", assignee: nil, dependsOn: [], verbatimConstraint: nil, status: .inProgress, evidenceRef: nil, revision: 1, createdAt: "", updatedAt: ""),
            SessionWorkItem(id: "w5", sessionId: "s1", projectId: "p1", originTurnSeq: 1, title: "E", assignee: nil, dependsOn: [], verbatimConstraint: nil, status: .droppedByUser, evidenceRef: nil, revision: 1, createdAt: "", updatedAt: "")
        ]
        let counts = OverviewSummary.workItemsCounts(items)
        XCTAssertEqual(counts.done, 3)
        XCTAssertEqual(counts.total, 4)
        XCTAssertEqual(OverviewSummary.workItemsRowText(done: counts.done, total: counts.total), "할 일 3/4")
    }

    func testDiffTotalsSumAdditionsAndDeletions() {
        let files = [
            DiffFile(path: "a.swift", additions: 30, deletions: 10, lines: []),
            DiffFile(path: "b.swift", additions: 12, deletions: 7, lines: [])
        ]
        let totals = OverviewSummary.diffTotals(files)
        XCTAssertEqual(totals.additions, 42)
        XCTAssertEqual(totals.deletions, 17)
        XCTAssertEqual(OverviewSummary.diffRowText(additions: totals.additions, deletions: totals.deletions), "Diff +42 −17")
    }

    func testFlowHidingRuleRequiresAtLeastTwoSteps() {
        XCTAssertFalse(OverviewSummary.shouldShowFlow(stepsCount: 0))
        XCTAssertFalse(OverviewSummary.shouldShowFlow(stepsCount: 1))
        XCTAssertTrue(OverviewSummary.shouldShowFlow(stepsCount: 2))
        XCTAssertTrue(OverviewSummary.shouldShowFlow(stepsCount: 3))

        let emptyFlow = SessionFlowSnapshot(sessionId: "s1", steps: [])
        XCTAssertFalse(emptyFlow.shouldDisplay)

        let singleStepFlow = SessionFlowSnapshot(
            sessionId: "s1",
            steps: [SessionFlowStep(id: "1", title: "구현", owner: "AI", state: .active)]
        )
        XCTAssertFalse(singleStepFlow.shouldDisplay)

        let twoStepFlow = SessionFlowSnapshot(
            sessionId: "s1",
            steps: [
                SessionFlowStep(id: "1", title: "설계", owner: "AI", state: .done),
                SessionFlowStep(id: "2", title: "검증", owner: "사람", state: .waitingForHuman)
            ]
        )
        XCTAssertTrue(twoStepFlow.shouldDisplay)
    }

    func testSessionFlowDTODecodingAndFallback() {
        let objectJSON = """
        {
          "sessionId": "sess-1",
          "title": "배포 흐름",
          "steps": [
            {"id": "st-1", "title": "빌드", "owner": "AI", "state": "completed"},
            {"id": "st-2", "label": "확인", "assignee": "사람", "status": "waiting_for_human"},
            {"title": "배포", "state": "running", "detail": "운영 환경"}
          ]
        }
        """
        let decoded = SessionFlowPayloadDecoder.decode(from: Data(objectJSON.utf8), fallbackSessionId: "fallback")
        XCTAssertEqual(decoded.sessionId, "sess-1")
        XCTAssertEqual(decoded.title, "배포 흐름")
        XCTAssertTrue(decoded.shouldDisplay)
        XCTAssertEqual(decoded.steps.count, 3)
        XCTAssertEqual(decoded.steps[0].state, .done)
        XCTAssertEqual(decoded.steps[1].title, "확인")
        XCTAssertEqual(decoded.steps[1].owner, "사람")
        XCTAssertEqual(decoded.steps[1].state, .waitingForHuman)
        XCTAssertEqual(decoded.steps[2].id, "step-2")
        XCTAssertEqual(decoded.steps[2].state, .active)
        XCTAssertEqual(decoded.steps[2].detail, "운영 환경")

        let arrayJSON = """
        [
          {"id": "a", "title": "단계 1", "owner": "bot", "state": "failed"}
        ]
        """
        let arrayDecoded = SessionFlowPayloadDecoder.decode(from: Data(arrayJSON.utf8), fallbackSessionId: "sess-arr")
        XCTAssertEqual(arrayDecoded.sessionId, "sess-arr")
        XCTAssertFalse(arrayDecoded.shouldDisplay)
        XCTAssertEqual(arrayDecoded.steps.first?.state, .failed)

        let emptyDecoded = SessionFlowPayloadDecoder.decode(from: Data(), fallbackSessionId: "sess-empty")
        XCTAssertEqual(emptyDecoded, .empty(sessionId: "sess-empty"))
        XCTAssertFalse(emptyDecoded.shouldDisplay)

        let invalidDecoded = SessionFlowPayloadDecoder.decode(from: Data("not-json".utf8), fallbackSessionId: "sess-bad")
        XCTAssertEqual(invalidDecoded, .empty(sessionId: "sess-bad"))
    }

    func testSessionArtifactDTODecodingMatchesRustArtifactResponse() throws {
        let json = """
        [
          {
            "id": "art-1",
            "kind": "screenshot",
            "name": "home.png",
            "mediaType": "image/png",
            "path": "sessions/s1/artifacts/home.png",
            "sizeBytes": 2048,
            "sha256": "abc123",
            "projectId": "p1",
            "sessionId": "s1",
            "threadId": "t1",
            "itemId": "i1",
            "createdAt": "2026-12-29T00:00:00Z",
            "isExecutable": false
          },
          {
            "id": "art-2",
            "kind": "script",
            "name": "run.sh",
            "mediaType": "text/x-shellscript",
            "path": "sessions/s1/artifacts/run.sh",
            "sizeBytes": 512,
            "createdAt": "2026-12-29T00:01:00Z",
            "isExecutable": true
          }
        ]
        """
        let artifacts = try SessionArtifactsPayloadDecoder.decode(from: Data(json.utf8))
        XCTAssertEqual(artifacts.count, 2)
        XCTAssertEqual(artifacts[0].id, "art-1")
        XCTAssertEqual(artifacts[0].name, "home.png")
        XCTAssertEqual(artifacts[0].sizeLabel, "2.0 KB")
        XCTAssertEqual(artifacts[0].kindIcon, "photo")
        XCTAssertFalse(artifacts[0].isExecutable)
        XCTAssertEqual(artifacts[1].id, "art-2")
        XCTAssertEqual(artifacts[1].sizeLabel, "512 B")
        XCTAssertEqual(artifacts[1].kindIcon, "terminal")
        XCTAssertTrue(artifacts[1].isExecutable)

        let emptyList = try SessionArtifactsPayloadDecoder.decode(from: Data())
        XCTAssertEqual(emptyList, [])
    }

    func testSessionGitHubLinksEnvelopeDecodingCountsIssueAndPr() throws {
        let bothJSON = """
        {
          "connection": {"connected": true},
          "issue": {"number": 101, "title": "개요 카드", "url": "https://github.com/org/repo/issues/101"},
          "pr": {"projectId": "p1", "number": 202, "title": "기능 연결", "state": "open", "url": "https://github.com/org/repo/pull/202", "headBranch": "feat", "baseBranch": "main"}
        }
        """
        let bothDTO = try JSONDecoder().decode(SessionGitHubLinksEnvelopeDTO.self, from: Data(bothJSON.utf8))
        let both = bothDTO.domain(fallbackProjectId: "p1")
        XCTAssertEqual(both.linkedCount, 2)
        XCTAssertEqual(both.linkedIssue?.number, 101)
        XCTAssertEqual(both.linkedPr?.number, 202)

        let prOnlyJSON = """
        {
          "issue": null,
          "pr": {"number": 203, "title": "PR만", "state": "open"}
        }
        """
        let prOnly = try JSONDecoder().decode(SessionGitHubLinksEnvelopeDTO.self, from: Data(prOnlyJSON.utf8)).domain(fallbackProjectId: "p1")
        XCTAssertEqual(prOnly.linkedCount, 1)
        XCTAssertNil(prOnly.linkedIssue)
        XCTAssertEqual(prOnly.linkedPr?.number, 203)

        let noneJSON = """
        {"issue": null, "pr": null}
        """
        let none = try JSONDecoder().decode(SessionGitHubLinksEnvelopeDTO.self, from: Data(noneJSON.utf8)).domain(fallbackProjectId: "p1")
        XCTAssertEqual(none.linkedCount, 0)
    }

    func testServerOpenURLAllowsOnlyHttpAndHttps() {
        let valid = HostLocalServer(port: 5173, host: "localhost", url: "http://localhost:5173", label: "vite", source: "project", projectId: "p1")
        XCTAssertEqual(HostResourcesFormatter.serverOpenURL(valid)?.absoluteString, "http://localhost:5173")

        let fallback = HostLocalServer(port: 3000, host: "127.0.0.1", url: "", label: "web", source: "project", projectId: "p1")
        XCTAssertEqual(HostResourcesFormatter.serverOpenURL(fallback)?.absoluteString, "http://127.0.0.1:3000")

        let ipv6 = HostLocalServer(port: 8080, host: "::1", url: "", label: "api", source: "project", projectId: "p1")
        XCTAssertEqual(HostResourcesFormatter.serverOpenURL(ipv6)?.absoluteString, "http://[::1]:8080")

        let unsafe = HostLocalServer(port: 0, host: "", url: "javascript:alert(1)", label: "bad", source: "project", projectId: "p1")
        XCTAssertNil(HostResourcesFormatter.serverOpenURL(unsafe))
    }
}
