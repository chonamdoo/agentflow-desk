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
          "title": "   ",
          "steps": [
            {"id": "st-1", "title": "빌드", "owner": "AI", "state": "completed", "detail": "   "},
            {"id": "st-2", "label": "확인", "assignee": "사람", "status": "waiting_for_human"},
            {"title": "배포", "state": "running", "detail": "운영 환경"}
          ]
        }
        """
        let decoded = SessionFlowPayloadDecoder.decode(from: Data(objectJSON.utf8), fallbackSessionId: "fallback")
        XCTAssertEqual(decoded.sessionId, "sess-1")
        XCTAssertNil(decoded.title)
        XCTAssertTrue(decoded.shouldDisplay)
        XCTAssertEqual(decoded.steps.count, 3)
        XCTAssertEqual(decoded.steps[0].state, .done)
        XCTAssertNil(decoded.steps[0].detail)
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

    func testSessionFlowDecodesExactO1ServerFixture() {
        let o1JSON = """
        {
          "sessionId": "sess-o1",
          "editable": false,
          "steps": [
            {
              "id": "s1",
              "label": "코드 작성",
              "status": "done",
              "ownerKind": "agent",
              "ownerName": "Codex",
              "providerId": "codex"
            },
            {
              "id": "s2",
              "label": "사람 확인",
              "status": "waiting_human",
              "ownerKind": "human",
              "ownerName": "남두",
              "providerId": null
            },
            {
              "id": "s3",
              "label": "병합",
              "status": "waitinghuman",
              "ownerKind": "human",
              "ownerName": "우선 이름",
              "owner": "이전 이름",
              "assignee": "예비 이름",
              "providerId": null
            }
          ]
        }
        """
        let decoded = SessionFlowPayloadDecoder.decode(from: Data(o1JSON.utf8), fallbackSessionId: "fallback")
        XCTAssertEqual(decoded.sessionId, "sess-o1")
        XCTAssertTrue(decoded.shouldDisplay)
        XCTAssertEqual(decoded.steps.count, 3)
        XCTAssertEqual(decoded.steps[0].title, "코드 작성")
        XCTAssertEqual(decoded.steps[0].owner, "Codex")
        XCTAssertEqual(decoded.steps[0].state, .done)
        XCTAssertEqual(decoded.steps[1].title, "사람 확인")
        XCTAssertEqual(decoded.steps[1].owner, "남두")
        XCTAssertEqual(decoded.steps[1].state, .waitingForHuman)
        XCTAssertEqual(decoded.steps[2].owner, "우선 이름")
        XCTAssertEqual(decoded.steps[2].state, .waitingForHuman)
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

    func testLoopbackServerURLDetectionAndRemoteFiltering() {
        XCTAssertTrue(HostResourcesFormatter.isLoopbackHost("localhost"))
        XCTAssertTrue(HostResourcesFormatter.isLoopbackHost("LOCALHOST"))
        XCTAssertTrue(HostResourcesFormatter.isLoopbackHost("localhost."))
        XCTAssertTrue(HostResourcesFormatter.isLoopbackHost("app.localhost"))
        XCTAssertTrue(HostResourcesFormatter.isLoopbackHost("app.localhost."))
        XCTAssertTrue(HostResourcesFormatter.isLoopbackHost("127.0.0.1"))
        XCTAssertTrue(HostResourcesFormatter.isLoopbackHost("127.0.0.2"))
        XCTAssertTrue(HostResourcesFormatter.isLoopbackHost("127.10.20.30"))
        XCTAssertTrue(HostResourcesFormatter.isLoopbackHost("0.0.0.0"))
        XCTAssertTrue(HostResourcesFormatter.isLoopbackHost("::1"))
        XCTAssertTrue(HostResourcesFormatter.isLoopbackHost("[::1]"))
        XCTAssertTrue(HostResourcesFormatter.isLoopbackHost("0:0:0:0:0:0:0:0001"))
        XCTAssertTrue(HostResourcesFormatter.isLoopbackHost("::"))
        XCTAssertTrue(HostResourcesFormatter.isLoopbackHost("::ffff:127.0.0.1"))
        XCTAssertTrue(HostResourcesFormatter.isLoopbackHost("[::ffff:127.0.0.1]"))
        XCTAssertTrue(HostResourcesFormatter.isLoopbackHost("::ffff:7f00:1"))
        XCTAssertFalse(HostResourcesFormatter.isLoopbackHost("::ffff:100.64.0.10"))
        XCTAssertFalse(HostResourcesFormatter.isLoopbackHost("100.64.0.10"))
        XCTAssertFalse(HostResourcesFormatter.isLoopbackHost("preview.example.ts.net"))
        XCTAssertFalse(HostResourcesFormatter.isLoopbackHost("app.example.com"))
        XCTAssertFalse(HostResourcesFormatter.isLoopbackHost("localhost.example.com"))

        let localHost = HostLocalServer(port: 5173, host: "localhost", url: "http://localhost:5173", label: "vite", source: "project", projectId: "p1")
        let localTrailingDot = HostLocalServer(port: 5174, host: "localhost.", url: "http://localhost.:5174", label: "vite-dot", source: "project", projectId: "p1")
        let localIPv4 = HostLocalServer(port: 3000, host: "127.0.0.1", url: "http://127.0.0.1:3000", label: "web", source: "project", projectId: "p1")
        let localIPv4Two = HostLocalServer(port: 3001, host: "127.0.0.2", url: "http://127.0.0.2:3001", label: "web2", source: "project", projectId: "p1")
        let localZero = HostLocalServer(port: 3002, host: "0.0.0.0", url: "http://0.0.0.0:3002", label: "zero", source: "project", projectId: "p1")
        let localIPv6 = HostLocalServer(port: 8080, host: "::1", url: "", label: "api", source: "project", projectId: "p1")
        let localIPv6Bracket = HostLocalServer(port: 8081, host: "[::1]", url: "http://[::1]:8081", label: "api2", source: "project", projectId: "p1")
        let localIPv6Expanded = HostLocalServer(port: 8082, host: "0:0:0:0:0:0:0:0001", url: "", label: "api3", source: "project", projectId: "p1")
        let localIPv6Mapped = HostLocalServer(port: 8083, host: "[::ffff:127.0.0.1]", url: "http://[::ffff:127.0.0.1]:8083", label: "mapped", source: "project", projectId: "p1")
        let localIPv6MappedHex = HostLocalServer(port: 8084, host: "::ffff:7f00:1", url: "", label: "mapped-hex", source: "project", projectId: "p1")
        XCTAssertNil(HostResourcesFormatter.remoteOpenURL(localHost))
        XCTAssertNil(HostResourcesFormatter.remoteOpenURL(localTrailingDot))
        XCTAssertNil(HostResourcesFormatter.remoteOpenURL(localIPv4))
        XCTAssertNil(HostResourcesFormatter.remoteOpenURL(localIPv4Two))
        XCTAssertNil(HostResourcesFormatter.remoteOpenURL(localZero))
        XCTAssertNil(HostResourcesFormatter.remoteOpenURL(localIPv6))
        XCTAssertNil(HostResourcesFormatter.remoteOpenURL(localIPv6Bracket))
        XCTAssertNil(HostResourcesFormatter.remoteOpenURL(localIPv6Expanded))
        XCTAssertNil(HostResourcesFormatter.remoteOpenURL(localIPv6Mapped))
        XCTAssertNil(HostResourcesFormatter.remoteOpenURL(localIPv6MappedHex))

        let remoteTailnet = HostLocalServer(port: 443, host: "mac.example.ts.net", url: "https://mac.example.ts.net:8443/app", label: "preview", source: "project", projectId: "p1")
        let remoteExample = HostLocalServer(port: 3000, host: "app.example.com", url: "https://app.example.com:3000", label: "public", source: "project", projectId: "p1")
        let remoteIP = HostLocalServer(port: 3000, host: "100.64.0.10", url: "", label: "lan", source: "project", projectId: "p1")
        XCTAssertEqual(HostResourcesFormatter.remoteOpenURL(remoteTailnet)?.absoluteString, "https://mac.example.ts.net:8443/app")
        XCTAssertEqual(HostResourcesFormatter.remoteOpenURL(remoteExample)?.absoluteString, "https://app.example.com:3000")
        XCTAssertEqual(HostResourcesFormatter.remoteOpenURL(remoteIP)?.absoluteString, "http://100.64.0.10:3000")

        let unsafe = HostLocalServer(port: 0, host: "", url: "javascript:alert(1)", label: "bad", source: "project", projectId: "p1")
        XCTAssertNil(HostResourcesFormatter.remoteOpenURL(unsafe))
    }

    @MainActor
    func testOverviewPanelWorkItemsSyncIsScopedAndGuardsUnloadedViewModel() {
        let model = OverviewPanelModel()
        let itemA = SessionWorkItem(id: "w-a", sessionId: "s1", projectId: "p1", originTurnSeq: 1, title: "A", assignee: nil, dependsOn: [], verbatimConstraint: nil, status: .verifiedDone, evidenceRef: nil, revision: 1, createdAt: "", updatedAt: "")
        let itemB = SessionWorkItem(id: "w-b", sessionId: "s2", projectId: "p1", originTurnSeq: 1, title: "B", assignee: nil, dependsOn: [], verbatimConstraint: nil, status: .inProgress, evidenceRef: nil, revision: 1, createdAt: "", updatedAt: "")

        model.reset(sessionId: "s1", hostId: "h1")
        model.syncWorkItems([itemA], forSessionId: "s1", hostId: "h1")
        XCTAssertEqual(model.workItems, [itemA])

        model.syncWorkItems([itemB], forSessionId: "s2", hostId: "h1")
        XCTAssertEqual(model.workItems, [itemA])

        model.syncWorkItems([itemB], forSessionId: "s1", hostId: "h2")
        XCTAssertEqual(model.workItems, [itemA])

        let vm = SessionWorkItemsViewModel()
        vm.reset(sessionId: "s1", hostId: "h1")
        XCTAssertFalse(vm.matchesLoadedScope(sessionId: "s1", hostId: "h1"))
        if vm.matchesLoadedScope(sessionId: "s1", hostId: "h1") {
            model.syncWorkItems(vm.items, forSessionId: "s1", hostId: "h1")
        }
        XCTAssertEqual(model.workItems, [itemA])
    }

    @MainActor
    func testWorkItemsViewModelResetClearsStaleItemsAndScope() async {
        let itemA = SessionWorkItem(id: "w-a", sessionId: "s1", projectId: "p1", originTurnSeq: 1, title: "A", assignee: nil, dependsOn: [], verbatimConstraint: nil, status: .verifiedDone, evidenceRef: nil, revision: 1, createdAt: "", updatedAt: "")
        let repo = StubOverviewWorkItemsRepository(items: [itemA])
        let vm = SessionWorkItemsViewModel()

        await vm.load(sessionId: "s1", hostId: "h1", repository: repo)
        XCTAssertTrue(vm.matchesLoadedScope(sessionId: "s1", hostId: "h1"))
        XCTAssertFalse(vm.matchesLoadedScope(sessionId: "s2", hostId: "h1"))
        XCTAssertEqual(vm.items, [itemA])

        vm.reset(sessionId: "s2", hostId: "h1")
        XCTAssertTrue(vm.items.isEmpty)
        XCTAssertFalse(vm.matchesLoadedScope(sessionId: "s1", hostId: "h1"))
        XCTAssertFalse(vm.matchesLoadedScope(sessionId: "s2", hostId: "h1"))
    }

    @MainActor
    func testReportedLiveSurfaceCapabilitiesReturnsNilWhenUnreported() {
        let unreported = LiveSurfaceCapabilities()
        XCTAssertFalse(unreported.isReported)
        XCTAssertNil(OverviewPanelModel.reportedLiveSurfaceCapabilities(unreported))

        let reportedFalse = LiveSurfaceCapabilities(surface: false, isReported: true)
        XCTAssertEqual(OverviewPanelModel.reportedLiveSurfaceCapabilities(reportedFalse), reportedFalse)

        let reportedTrue = LiveSurfaceCapabilities(surface: true, android: true, isReported: true)
        XCTAssertEqual(OverviewPanelModel.reportedLiveSurfaceCapabilities(reportedTrue), reportedTrue)
    }

    func testArtifactPreviewDecoderHandlesTextTruncationKoreanBoundaryAndBinary() {
        let script = "#!/bin/sh\necho hello\n"
        XCTAssertEqual(
            SessionArtifactPreviewDecoder.decode(data: Data(script.utf8), mediaType: "text/x-shellscript"),
            .text(script, isTruncated: false)
        )

        XCTAssertEqual(
            SessionArtifactPreviewDecoder.decode(data: Data(), mediaType: "text/plain"),
            .text("", isTruncated: false)
        )

        let binaryWithNul = Data([0x23, 0x21, 0x00, 0x7f, 0x45])
        XCTAssertEqual(
            SessionArtifactPreviewDecoder.decode(data: binaryWithNul, mediaType: "application/octet-stream"),
            .binary(byteCount: binaryWithNul.count)
        )

        let imageBytes = Data("not-really-png".utf8)
        XCTAssertEqual(
            SessionArtifactPreviewDecoder.decode(data: imageBytes, mediaType: "image/png"),
            .binary(byteCount: imageBytes.count)
        )

        let invalidUtf8 = Data([0xff, 0xfe, 0xfd])
        XCTAssertEqual(
            SessionArtifactPreviewDecoder.decode(data: invalidUtf8, mediaType: "text/plain"),
            .binary(byteCount: invalidUtf8.count)
        )

        let prefixAscii = String(repeating: "a", count: SessionArtifactPreviewDecoder.maxPreviewBytes - 1)
        let boundaryText = prefixAscii + "가나다"
        let boundaryData = Data(boundaryText.utf8)
        let decodedBoundary = SessionArtifactPreviewDecoder.decode(data: boundaryData, mediaType: "text/plain")
        XCTAssertEqual(decodedBoundary, .text(prefixAscii, isTruncated: true))
    }
}

private enum StubOverviewError: Error {
    case unused
}

private struct StubOverviewWorkItemsRepository: SessionWorkItemsRepository {
    let items: [SessionWorkItem]

    func fetchWorkItems(sessionId: String) async throws -> SessionWorkItemsSnapshot {
        SessionWorkItemsSnapshot(
            sessionId: sessionId,
            workItems: items,
            completionAuthority: "run.done",
            isRunDoneTruth: false
        )
    }

    func fetchHistory(sessionId: String, workItemId: String?) async throws -> SessionWorkItemsHistorySnapshot {
        SessionWorkItemsHistorySnapshot(
            sessionId: sessionId,
            workItemId: workItemId,
            workItem: nil,
            history: [],
            completionAuthority: "run.done",
            isRunDoneTruth: false
        )
    }

    func createWorkItem(sessionId: String, input: SessionWorkItemCreateInput) async throws -> SessionWorkItemMutationResult {
        throw StubOverviewError.unused
    }

    func transitionWorkItem(sessionId: String, workItemId: String, input: SessionWorkItemTransitionInput) async throws -> SessionWorkItemMutationResult {
        throw StubOverviewError.unused
    }
}
