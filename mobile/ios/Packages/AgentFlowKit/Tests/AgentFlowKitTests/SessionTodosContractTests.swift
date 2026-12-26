@testable import AgentFlowData
@testable import AgentFlowDomain
@testable import AgentFlowFeatures
import Foundation
import XCTest

final class SessionTodosContractTests: XCTestCase {
    private func fixturesDir() -> URL {
        var url = URL(fileURLWithPath: #filePath)
        for _ in 0..<7 {
            url.deleteLastPathComponent()
        }
        return url.appendingPathComponent("design/fixtures/session-todos/v1", isDirectory: true)
    }

    private func loadObject(_ filename: String) throws -> [String: Any] {
        let data = try Data(contentsOf: fixturesDir().appendingPathComponent(filename))
        return try XCTUnwrap(try JSONSerialization.jsonObject(with: data) as? [String: Any])
    }

    func testFixture02PlanSnapshotsDecodeAndDeduplicateDuplicateEntryIds() throws {
        let root = try loadObject("02-plan-change-and-lifecycle.json")
        let snapshots = try XCTUnwrap(root["snapshots"] as? [String: Any])

        XCTAssertTrue(snapshots["neverEmitted"] is NSNull)
        XCTAssertEqual(ActiveTodoPlanState(nil), .neverEmitted)

        let clearData = try JSONSerialization.data(withJSONObject: try XCTUnwrap(snapshots["explicitClear"]))
        let clearPlan = try JSONDecoder().decode(ActiveTodoPlan.self, from: clearData)
        XCTAssertTrue(clearPlan.isExplicitlyCleared)
        XCTAssertEqual(ActiveTodoPlanState(clearPlan), .cleared(clearPlan))

        let activeData = try JSONSerialization.data(withJSONObject: try XCTUnwrap(snapshots["activePlan"]))
        let activePlan = try JSONDecoder().decode(ActiveTodoPlan.self, from: activeData)
        XCTAssertFalse(activePlan.isExplicitlyCleared)
        XCTAssertEqual(activePlan.completedCount, 1)
        XCTAssertEqual(activePlan.totalCount, 2)
        XCTAssertEqual(ActiveTodoPlanState(activePlan), .active(activePlan))

        let duplicatedJSON = """
        {
          "planId": "p-dup",
          "rootThreadId": "thr-1",
          "generation": 1,
          "planRevision": 3,
          "active": true,
          "source": "native_tool",
          "turnId": "t-1",
          "lastSeq": 9,
          "entries": [
            {"entryId": "e1", "position": 0, "entryRevision": 1, "text": "첫 항목", "status": "completed", "source": "native_tool"},
            {"entryId": "e1", "position": 1, "entryRevision": 2, "text": "중복 항목", "status": "pending", "source": "native_tool"},
            {"entryId": "e2", "position": 2, "entryRevision": 1, "text": "둘째 항목", "status": "in_progress", "source": "native_tool"}
          ]
        }
        """
        let deduped = try JSONDecoder().decode(ActiveTodoPlan.self, from: Data(duplicatedJSON.utf8))
        XCTAssertEqual(deduped.entries.map(\.entryId), ["e1", "e2"])
        XCTAssertEqual(deduped.entries.first?.text, "첫 항목")
        XCTAssertEqual(deduped.entries.first?.status, .completed)
    }

    func testSessionDetailIsolatesMalformedActiveTodoPlanAndPreservesNullAndClear() throws {
        let clearJSON = """
        {
          "session": {"id": "s-1", "projectId": "p-1", "title": "t", "status": "idle", "role": "agent", "provider": "provider-alpha"},
          "items": [],
          "activeTodoPlan": {
            "planId": "p-clear",
            "rootThreadId": "thr-1",
            "generation": 1,
            "planRevision": 2,
            "active": false,
            "source": "fallback_mcp",
            "turnId": "t-1",
            "lastSeq": 7,
            "entries": []
          }
        }
        """
        let clearDto = try JSONDecoder().decode(SessionDetailResponseDTO.self, from: Data(clearJSON.utf8))
        let clearDetail = DtoMapper.mapSessionDetail(clearDto, fallbackSessionId: "s-1")
        XCTAssertEqual(clearDetail.activeTodoPlan?.isExplicitlyCleared, true)

        let nullJSON = """
        {
          "session": {"id": "s-1", "projectId": "p-1", "title": "t", "status": "idle", "role": "agent", "provider": "provider-alpha"},
          "items": [],
          "activeTodoPlan": null
        }
        """
        let nullDto = try JSONDecoder().decode(SessionDetailResponseDTO.self, from: Data(nullJSON.utf8))
        let nullDetail = DtoMapper.mapSessionDetail(nullDto, fallbackSessionId: "s-1")
        XCTAssertNil(nullDetail.activeTodoPlan)

        let malformedJSON = """
        {
          "session": {"id": "s-1", "projectId": "p-1", "title": "t", "status": "idle", "role": "agent", "provider": "provider-alpha"},
          "items": [],
          "activeTodoPlan": {
            "planId": "p-bad",
            "rootThreadId": "thr-1",
            "generation": 1,
            "planRevision": 1,
            "active": true,
            "source": "native_tool",
            "turnId": "t-1",
            "lastSeq": 3,
            "entries": [
              {"entryId": "e-missing-pos", "text": "missing position", "status": "pending"}
            ]
          }
        }
        """
        let malformedDto = try JSONDecoder().decode(SessionDetailResponseDTO.self, from: Data(malformedJSON.utf8))
        let malformedDetail = DtoMapper.mapSessionDetail(malformedDto, fallbackSessionId: "s-1")
        XCTAssertEqual(malformedDetail.session.id, "s-1")
        XCTAssertNil(malformedDetail.activeTodoPlan)
    }

    func testWorkItemConflictCodesAndEditorDtoDecoding() throws {
        let root = try loadObject("03-work-item-protection-conflicts.json")
        let codes = try XCTUnwrap(root["conflictCodes"] as? [String])
        XCTAssertEqual(Set(codes), Set(WorkItemConflictCode.allCases.map(\.rawValue)))

        for code in WorkItemConflictCode.allCases {
            let err = DomainError.serverRefused(code: code.rawValue, message: "raw")
            XCTAssertEqual(SessionWorkItemsPolicy.conflictCode(from: err), code)
            XCTAssertEqual(SessionWorkItemsPolicy.userFacingError(err), code.messageKo)
        }

        let humanJSON = """
        {
          "id": "wi-1",
          "sessionId": "s-1",
          "originTurnSeq": 3,
          "title": "Check contract",
          "status": "open",
          "revision": 2,
          "pinned": true,
          "humanProtected": true,
          "lastEditor": "human",
          "createdAt": "2026-12-26T00:00:00Z",
          "updatedAt": "2026-12-26T00:00:00Z"
        }
        """
        let humanItem = try JSONDecoder().decode(SessionWorkItemDTO.self, from: Data(humanJSON.utf8)).toDomain()
        XCTAssertTrue(humanItem.pinned)
        XCTAssertTrue(humanItem.humanProtected)
        XCTAssertEqual(humanItem.lastEditor, .human)

        let unknownJSON = """
        {
          "id": "wi-2",
          "sessionId": "s-1",
          "originTurnSeq": 1,
          "title": "Unknown editor",
          "status": "open",
          "revision": 1,
          "lastEditor": "future_actor",
          "createdAt": "2026-12-26T00:00:00Z",
          "updatedAt": "2026-12-26T00:00:00Z"
        }
        """
        let unknownItem = try JSONDecoder().decode(SessionWorkItemDTO.self, from: Data(unknownJSON.utf8)).toDomain()
        XCTAssertEqual(unknownItem.lastEditor, .unknown)

        let nullEditorJSON = """
        {
          "id": "wi-3",
          "sessionId": "s-1",
          "originTurnSeq": 1,
          "title": "Null editor",
          "status": "open",
          "revision": 1,
          "lastEditor": null,
          "createdAt": "2026-12-26T00:00:00Z",
          "updatedAt": "2026-12-26T00:00:00Z"
        }
        """
        let nullEditorItem = try JSONDecoder().decode(SessionWorkItemDTO.self, from: Data(nullEditorJSON.utf8)).toDomain()
        XCTAssertNil(nullEditorItem.lastEditor)
    }

    @MainActor
    func testCardDeckUsesActiveTodoPlanStateAndHidesLegacyFallbackOnActiveAndCleared() {
        let legacyList = SessionReportedTodoList(
            id: "legacy-1",
            turnId: "t-old",
            status: "in_progress",
            todos: [
                SessionReportedTodoEntry(id: "old-1", text: "예전 보고 항목", status: .inProgress)
            ]
        )

        let neverEmittedState = ProjectSessionState(
            sessionId: "s-1",
            reportedTodoLists: [legacyList],
            activeTodoPlan: nil
        )
        let neverEmittedTodo = ProjectSessionView.deckEntries(state: neverEmittedState, isTurnInFlight: false)
            .first { $0.id == "todo" }
        XCTAssertEqual(neverEmittedTodo?.title, "할 일 0/1")
        XCTAssertEqual(neverEmittedTodo?.detail, "예전 보고 항목")

        let activePlan = ActiveTodoPlan(
            planId: "p-active",
            rootThreadId: "thr-1",
            generation: 1,
            planRevision: 4,
            active: true,
            source: .nativeTool,
            turnId: "t-2",
            lastSeq: 12,
            entries: [
                ActiveTodoPlanEntry(entryId: "e-1", position: 0, text: "계약 정리", status: .completed),
                ActiveTodoPlanEntry(entryId: "e-2", position: 1, text: "시뮬레이터 캡처", status: .inProgress)
            ]
        )
        let activeState = ProjectSessionState(
            sessionId: "s-1",
            reportedTodoLists: [legacyList],
            activeTodoPlan: activePlan
        )
        let activeTodo = ProjectSessionView.deckEntries(state: activeState, isTurnInFlight: false)
            .first { $0.id == "todo" }
        XCTAssertEqual(activeTodo?.title, "할 일 1/2")
        XCTAssertEqual(activeTodo?.detail, "시뮬레이터 캡처")

        let clearedPlan = ActiveTodoPlan(
            planId: "p-cleared",
            rootThreadId: "thr-1",
            generation: 1,
            planRevision: 5,
            active: false,
            source: .fallbackMcp,
            turnId: "t-3",
            lastSeq: 15,
            entries: []
        )
        let clearedState = ProjectSessionState(
            sessionId: "s-1",
            reportedTodoLists: [legacyList],
            activeTodoPlan: clearedPlan
        )
        XCTAssertFalse(
            ProjectSessionView.deckEntries(state: clearedState, isTurnInFlight: false)
                .contains { $0.id == "todo" }
        )
    }
}
