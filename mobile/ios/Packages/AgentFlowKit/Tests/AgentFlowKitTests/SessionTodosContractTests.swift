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

    private func loadData(_ filename: String) throws -> Data {
        try Data(contentsOf: fixturesDir().appendingPathComponent(filename))
    }

    private func loadObject(_ filename: String) throws -> [String: Any] {
        let data = try loadData(filename)
        return try XCTUnwrap(try JSONSerialization.jsonObject(with: data) as? [String: Any])
    }

    func testFixture01TodoTrackingModesAndFailClosed() throws {
        struct Fixture: Decodable {
            struct Case: Decodable {
                let name: String
                let providerId: String
                let capability: TodoTrackingCapability
                let context: TodoTrackingContext
                let expected: TodoTrackingDecision
            }
            struct Fallback: Decodable {
                let emptyObject: TodoTrackingCapability
                let futureUnknown: TodoTrackingCapability
            }
            let schema: Int
            let cases: [Case]
            let missingAndFutureFallback: Fallback
        }

        let fixture = try JSONDecoder().decode(Fixture.self, from: loadData("01-todo-tracking-modes.json"))
        XCTAssertEqual(fixture.schema, 1)
        XCTAssertEqual(fixture.cases.count, 17)

        for testCase in fixture.cases {
            let actual = TodoTrackingPolicy.resolve(capability: testCase.capability, context: testCase.context)
            XCTAssertEqual(actual, testCase.expected, "case=\(testCase.name) provider=\(testCase.providerId)")
        }

        let emptyCap = fixture.missingAndFutureFallback.emptyObject
        XCTAssertEqual(emptyCap.nativeAvailability, .unknown)
        XCTAssertEqual(emptyCap.captureKind, .none)
        XCTAssertFalse(emptyCap.canDisableNative)
        XCTAssertFalse(emptyCap.scopedMcp)

        let futureCap = fixture.missingAndFutureFallback.futureUnknown
        XCTAssertEqual(futureCap.nativeAvailability, .unknown)
        XCTAssertEqual(futureCap.captureKind, .none)

        let standardContext = TodoTrackingContext(permissionAllowsMutation: true, sessionScope: .standard)
        XCTAssertEqual(TodoTrackingPolicy.resolve(capability: emptyCap, context: standardContext).mode, .observeOnly)
        XCTAssertEqual(TodoTrackingPolicy.resolve(capability: futureCap, context: standardContext).mode, .observeOnly)
    }

    func testFixture02PlanSnapshotsValidationAndTurnCloseBoundary() throws {
        let root = try loadObject("02-plan-change-and-lifecycle.json")
        XCTAssertEqual(root["schema"] as? Int, 1)

        let snapshots = try XCTUnwrap(root["snapshots"] as? [String: Any])
        XCTAssertTrue(snapshots["neverEmitted"] is NSNull)
        XCTAssertEqual(ActiveTodoPlanState(nil), .neverEmitted)

        let clearData = try JSONSerialization.data(withJSONObject: try XCTUnwrap(snapshots["explicitClear"]))
        let clearPlan = try JSONDecoder().decode(ActiveTodoPlan.self, from: clearData)
        XCTAssertTrue(clearPlan.isExplicitlyCleared)
        XCTAssertTrue(clearPlan.entries.isEmpty)
        XCTAssertEqual(ActiveTodoPlanState(clearPlan), .cleared(clearPlan))

        let activeData = try JSONSerialization.data(withJSONObject: try XCTUnwrap(snapshots["activePlan"]))
        let activePlan = try JSONDecoder().decode(ActiveTodoPlan.self, from: activeData)
        XCTAssertFalse(activePlan.isExplicitlyCleared)
        XCTAssertEqual(activePlan.completedCount, 1)
        XCTAssertEqual(activePlan.totalCount, 2)
        XCTAssertEqual(ActiveTodoPlanState(activePlan), .active(activePlan))

        let validEnvelopes = try XCTUnwrap(root["validEnvelopes"] as? [[String: Any]])
        XCTAssertEqual(validEnvelopes.count, 4)
        for item in validEnvelopes {
            let name = try XCTUnwrap(item["name"] as? String)
            let env = try XCTUnwrap(item["envelope"] as? [String: Any])
            if case .failure(let error) = TodoPlanChangeValidator.validateEnvelope(jsonObject: env) {
                XCTFail("expected success for \(name): \(error.rawValue)")
            }
        }

        let rejectedEnvelopes = try XCTUnwrap(root["rejectedEnvelopes"] as? [[String: Any]])
        XCTAssertEqual(rejectedEnvelopes.count, 8)
        for item in rejectedEnvelopes {
            let name = try XCTUnwrap(item["name"] as? String)
            let expected = try XCTUnwrap(item["expectedError"] as? String)
            let env = try XCTUnwrap(item["envelope"] as? [String: Any])
            guard case .failure(let error) = TodoPlanChangeValidator.validateEnvelope(jsonObject: env) else {
                return XCTFail("expected rejection for \(name)")
            }
            XCTAssertEqual(error.rawValue, expected, name)
        }

        let turnClose = try XCTUnwrap(root["turnCloseSemantics"] as? [String: Any])
        XCTAssertEqual(turnClose["outerCardClosesWithoutCompletingInnerSteps"] as? Bool, true)
        XCTAssertEqual(turnClose["synthesizesRunDone"] as? Bool, false)

        let reported = SessionReportedTodoList(
            id: "todo-1",
            turnId: "t-1",
            status: "in_progress",
            todos: [
                SessionReportedTodoEntry(id: "e1", text: "first", status: .completed),
                SessionReportedTodoEntry(id: "e2", text: "second", status: .inProgress)
            ]
        )
        let closed = reported.closingOuterTurn(to: "interrupted")
        XCTAssertEqual(closed.status, "interrupted")
        XCTAssertEqual(closed.todos.map(\.status), [.completed, .inProgress])
    }

    func testFixture03WorkItemProtectionAndConflictCodes() throws {
        let root = try loadObject("03-work-item-protection-conflicts.json")
        XCTAssertEqual(root["maxRows"] as? Int, SessionTodoBudgets.workItemsMaxRows)
        XCTAssertEqual(root["autoCopyAiPlanToWorkItems"] as? Bool, false)

        let codes = try XCTUnwrap(root["conflictCodes"] as? [String])
        XCTAssertEqual(Set(codes), Set(WorkItemConflictCode.allCases.map(\.rawValue)))
        for code in WorkItemConflictCode.allCases {
            let err = DomainError.serverRefused(code: code.rawValue, message: "raw")
            XCTAssertEqual(SessionWorkItemsPolicy.conflictCode(from: err), code)
            XCTAssertEqual(SessionWorkItemsPolicy.userFacingError(err), code.messageKo)
        }

        let mutationCases = try XCTUnwrap(root["mutationCases"] as? [[String: Any]])
        XCTAssertEqual(mutationCases.count, 13)
        for item in mutationCases {
            let name = try XCTUnwrap(item["name"] as? String)
            let policyObj = try XCTUnwrap(item["policy"] as? [String: Any])
            let policy = SessionWorkItemProtectionPolicy(
                pinned: policyObj["pinned"] as? Bool ?? false,
                humanProtected: policyObj["humanProtected"] as? Bool ?? false,
                lastEditor: WorkItemEditor(rawOptional: policyObj["lastEditor"] as? String),
                revision: policyObj["revision"] as? Int ?? 0,
                terminalLocked: policyObj["terminalLocked"] as? Bool ?? false
            )
            let actor = WorkItemEditor(rawOptional: item["actor"] as? String)
            let expectedRevision = item["expectedRevision"] as? Int
            let isCallerChosenCreate = item["isCallerChosenCreate"] as? Bool ?? false
            let targetStatus = SessionWorkItemStatus(rawValue: item["targetStatus"] as? String ?? "") ?? .open
            let forgeUserConfirmed = item["forgeUserConfirmed"] as? Bool ?? false
            let actual = policy.validateMutation(
                actor: actor,
                expectedRevision: expectedRevision,
                isCallerChosenCreate: isCallerChosenCreate,
                targetStatus: targetStatus,
                forgeUserConfirmed: forgeUserConfirmed
            )
            let expected = item["expectedError"] as? String
            XCTAssertEqual(actual?.rawValue, expected, name)
        }
    }

    func testFixture04FallbackMcpBudgetsAndValidation() throws {
        let root = try loadObject("04-fallback-mcp-and-compaction-budget.json")
        let budgets = try XCTUnwrap(root["budgets"] as? [String: Any])
        XCTAssertEqual(budgets["maxEntries"] as? Int, SessionTodoBudgets.maxEntries)
        XCTAssertEqual(budgets["maxTextChars"] as? Int, SessionTodoBudgets.maxTextChars)
        XCTAssertEqual(budgets["maxEntryIdChars"] as? Int, SessionTodoBudgets.maxEntryIdChars)
        XCTAssertEqual(budgets["compactionSummaryMaxBytes"] as? Int, SessionTodoBudgets.compactionSummaryMaxBytes)
        XCTAssertEqual(budgets["stallReminderMaxBytes"] as? Int, SessionTodoBudgets.stallReminderMaxBytes)
        XCTAssertEqual(budgets["maxStallRemindersPerTurn"] as? Int, SessionTodoBudgets.maxStallRemindersPerTurn)

        let validRequests = try XCTUnwrap(root["validRequests"] as? [[String: Any]])
        for item in validRequests {
            let name = try XCTUnwrap(item["name"] as? String)
            let request = try XCTUnwrap(item["request"] as? [String: Any])
            if case .failure(let error) = TodoPlanChangeValidator.validateFallbackMcpRequest(jsonObject: request) {
                XCTFail("expected success for \(name): \(error.rawValue)")
            }
        }

        let rejectedRequests = try XCTUnwrap(root["rejectedRequests"] as? [[String: Any]])
        for item in rejectedRequests {
            let name = try XCTUnwrap(item["name"] as? String)
            let expected = try XCTUnwrap(item["expectedError"] as? String)
            let request = try XCTUnwrap(item["request"] as? [String: Any])
            guard case .failure(let error) = TodoPlanChangeValidator.validateFallbackMcpRequest(jsonObject: request) else {
                return XCTFail("expected rejection for \(name)")
            }
            XCTAssertEqual(error.rawValue, expected, name)
        }
    }

    func testFixture05AccessControlAndCompletionBoundary() throws {
        let root = try loadObject("05-access-control-and-completion-boundary.json")
        let callers = try XCTUnwrap(root["callerMatrix"] as? [[String: Any]])
        XCTAssertEqual(callers.count, 9)

        let fallbackCap = TodoTrackingCapability(
            nativeAvailability: .unavailable,
            captureKind: .none,
            canDisableNative: false,
            scopedMcp: true
        )
        for row in callers {
            let caller = try XCTUnwrap(row["caller"] as? String)
            let canMutate = try XCTUnwrap(row["canMutateTodo"] as? Bool)
            let canRead = try XCTUnwrap(row["canReceiveReadUpdates"] as? Bool)
            let scope: TodoSessionScope
            switch caller {
            case "mobile_readonly": scope = .mobileReadonly
            case "work_task_closed": scope = .workTaskClosed
            case "read_only_explorer": scope = .readOnlyExplorer
            case "unattended_reject": scope = .unattendedReject
            case "archived_or_deleted": scope = .archivedOrDeleted
            default: scope = .standard
            }
            let decision = TodoTrackingPolicy.resolve(
                capability: fallbackCap,
                context: TodoTrackingContext(permissionAllowsMutation: canMutate, sessionScope: scope)
            )
            XCTAssertEqual(decision.allowsReadUpdates, canRead, caller)
            if !canMutate {
                XCTAssertFalse(decision.exposeFallbackMcp, caller)
                XCTAssertTrue(decision.rejectDirectFallbackCall, caller)
            }
        }

        let isolation = try XCTUnwrap(root["hostHarnessIsolation"] as? [String: Any])
        let isolatedDecision = TodoTrackingPolicy.resolve(
            capability: fallbackCap,
            context: TodoTrackingContext(permissionAllowsMutation: true, hostHarnessDisabled: true)
        )
        XCTAssertEqual(isolatedDecision.reason.rawValue, isolation["wireReasonWhenDisabled"] as? String)
        XCTAssertEqual(isolatedDecision.exposeFallbackMcp, isolation["fallbackToolExposed"] as? Bool)

        let boundary = try XCTUnwrap(root["completionBoundary"] as? [String: Any])
        XCTAssertEqual(boundary["aiPlanCompletedSynthesizesRunDone"] as? Bool, false)
        XCTAssertEqual(boundary["turnEndAutoCompletesSteps"] as? Bool, false)
        XCTAssertEqual(boundary["autoCopyToWorkItems"] as? Bool, false)
        XCTAssertEqual(boundary["liveTodoStreamWhenOnlyFallbackMcpAvailable"] as? Bool, false)
        XCTAssertEqual(boundary["capabilityIdRegisteredInS0"] as? Bool, false)
    }

    func testSessionDetailAndWorkItemDtoDecodeNewOptionalFields() throws {
        let workItemJSON = """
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
        let decodedItem = try JSONDecoder().decode(SessionWorkItemDTO.self, from: Data(workItemJSON.utf8)).toDomain()
        XCTAssertTrue(decodedItem.pinned)
        XCTAssertTrue(decodedItem.humanProtected)
        XCTAssertEqual(decodedItem.lastEditor, .human)

        let detailClearJSON = """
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
        let dto = try JSONDecoder().decode(SessionDetailResponseDTO.self, from: Data(detailClearJSON.utf8))
        let detail = DtoMapper.mapSessionDetail(dto, fallbackSessionId: "s-1")
        XCTAssertEqual(detail.activeTodoPlan?.isExplicitlyCleared, true)

        let detailNullJSON = """
        {
          "session": {"id": "s-1", "projectId": "p-1", "title": "t", "status": "idle", "role": "agent", "provider": "provider-alpha"},
          "items": [],
          "activeTodoPlan": null
        }
        """
        let nullDto = try JSONDecoder().decode(SessionDetailResponseDTO.self, from: Data(detailNullJSON.utf8))
        let nullDetail = DtoMapper.mapSessionDetail(nullDto, fallbackSessionId: "s-1")
        XCTAssertNil(nullDetail.activeTodoPlan)
    }
}
