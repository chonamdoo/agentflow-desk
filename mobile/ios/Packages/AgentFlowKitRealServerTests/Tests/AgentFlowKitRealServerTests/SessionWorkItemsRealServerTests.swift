#if os(macOS)
@testable import AgentFlowData
import AgentFlowDomain
import Foundation
import XCTest

@MainActor
final class SessionWorkItemsRealServerTests: XCTestCase {
    func testWorkItemsLifecycleIdempotencyReopenConflictAndReadonlyRefusal() async throws {
        try await LiveDesk.run { desk in
            let projectDir = desk.homeDir.appendingPathComponent("work-items-proj", isDirectory: true)
            try FileManager.default.createDirectory(at: projectDir, withIntermediateDirectories: true)
            let createdProject = try await desk.call("POST", "/api/projects", [
                "name": "work-items-proj",
                "path": projectDir.path
            ])
            let projectId = try XCTUnwrap(
                (createdProject["project"] as? [String: Any])?["id"] as? String
                    ?? (createdProject["registration"] as? [String: Any])?["projectId"] as? String
                    ?? createdProject["id"] as? String
            )
            let createdSession = try await desk.call("POST", "/api/sessions", [
                "projectId": projectId,
                "provider": "claude",
                "title": "할 일 실서버 시험"
            ])
            let sessionId = try XCTUnwrap(
                (createdSession["session"] as? [String: Any])?["id"] as? String
                    ?? createdSession["sessionId"] as? String
                    ?? createdSession["id"] as? String
            )

            let standard = try await desk.pair(.standard)
            let readonly = try await desk.pair(.readonly)
            let standardRepo = LiveSessionWorkItemsRepository(
                api: standard.api,
                profileStore: standard.profiles,
                boundHost: standard.profile
            )
            let readonlyRepo = LiveSessionWorkItemsRepository(
                api: readonly.api,
                profileStore: readonly.profiles,
                boundHost: readonly.profile
            )

            let createKey = "ios-create-real-e2e-1"
            let created = try await standardRepo.createWorkItem(
                sessionId: sessionId,
                input: SessionWorkItemCreateInput(
                    title: "실서버 할 일 항목",
                    assignee: "담당자",
                    verbatimConstraint: "기존 동작 유지",
                    idempotencyKey: createKey
                )
            )
            XCTAssertEqual(created.workItems.count, 1)
            let item1 = created.workItem
            XCTAssertEqual(item1.status, .open)
            XCTAssertEqual(item1.revision, 1)

            let retried = try await standardRepo.createWorkItem(
                sessionId: sessionId,
                input: SessionWorkItemCreateInput(
                    title: "실서버 할 일 항목",
                    assignee: "담당자",
                    verbatimConstraint: "기존 동작 유지",
                    idempotencyKey: createKey
                )
            )
            XCTAssertEqual(retried.workItems.count, 1)
            XCTAssertEqual(retried.workItem.id, item1.id)

            let done = try await standardRepo.transitionWorkItem(
                sessionId: sessionId,
                workItemId: item1.id,
                input: SessionWorkItemTransitionInput(
                    status: .verifiedDone,
                    evidenceRef: "commit-abc-log",
                    expectedRevision: item1.revision,
                    idempotencyKey: SessionWorkItemsPolicy.transitionIdempotencyKey(
                        sessionId: sessionId,
                        workItemId: item1.id,
                        expectedRevision: item1.revision,
                        status: .verifiedDone,
                        evidenceRef: "commit-abc-log"
                    )
                )
            )
            XCTAssertEqual(done.workItem.status, .verifiedDone)
            XCTAssertEqual(done.workItem.evidenceRef, "commit-abc-log")

            let reopenedFromDone = try await standardRepo.transitionWorkItem(
                sessionId: sessionId,
                workItemId: item1.id,
                input: SessionWorkItemTransitionInput(
                    status: .open,
                    evidenceRef: nil,
                    expectedRevision: done.workItem.revision,
                    idempotencyKey: SessionWorkItemsPolicy.transitionIdempotencyKey(
                        sessionId: sessionId,
                        workItemId: item1.id,
                        expectedRevision: done.workItem.revision,
                        status: .open,
                        evidenceRef: nil
                    )
                )
            )
            XCTAssertEqual(reopenedFromDone.workItem.status, .open)
            XCTAssertNil(reopenedFromDone.workItem.evidenceRef)

            let dropped = try await standardRepo.transitionWorkItem(
                sessionId: sessionId,
                workItemId: item1.id,
                input: SessionWorkItemTransitionInput(
                    status: .droppedByUser,
                    evidenceRef: nil,
                    expectedRevision: reopenedFromDone.workItem.revision,
                    idempotencyKey: SessionWorkItemsPolicy.transitionIdempotencyKey(
                        sessionId: sessionId,
                        workItemId: item1.id,
                        expectedRevision: reopenedFromDone.workItem.revision,
                        status: .droppedByUser,
                        evidenceRef: nil
                    )
                )
            )
            XCTAssertEqual(dropped.workItem.status, .droppedByUser)

            let reopenedFromDrop = try await standardRepo.transitionWorkItem(
                sessionId: sessionId,
                workItemId: item1.id,
                input: SessionWorkItemTransitionInput(
                    status: .open,
                    evidenceRef: nil,
                    expectedRevision: dropped.workItem.revision,
                    idempotencyKey: SessionWorkItemsPolicy.transitionIdempotencyKey(
                        sessionId: sessionId,
                        workItemId: item1.id,
                        expectedRevision: dropped.workItem.revision,
                        status: .open,
                        evidenceRef: nil
                    )
                )
            )
            XCTAssertEqual(reopenedFromDrop.workItem.status, .open)

            do {
                _ = try await standardRepo.transitionWorkItem(
                    sessionId: sessionId,
                    workItemId: item1.id,
                    input: SessionWorkItemTransitionInput(
                        status: .inProgress,
                        evidenceRef: nil,
                        expectedRevision: 1,
                        idempotencyKey: "ios-stale-rev-e2e-1"
                    )
                )
                XCTFail("Expected stale revision conflict")
            } catch {
                XCTAssertTrue(SessionWorkItemsPolicy.isStaleRevisionConflict(error), "Unexpected error: \(error)")
            }

            do {
                _ = try await readonlyRepo.createWorkItem(
                    sessionId: sessionId,
                    input: SessionWorkItemCreateInput(
                        title: "읽기 전용 거부 확인",
                        assignee: nil,
                        verbatimConstraint: nil,
                        idempotencyKey: "ios-ro-e2e-1"
                    )
                )
                XCTFail("Expected readonly refusal")
            } catch {
                XCTAssertTrue(
                    SessionWorkItemsPolicy.userFacingError(error).contains("읽기 전용")
                        || SessionWorkItemsPolicy.userFacingError(error).contains("권한"),
                    "Unexpected error: \(error)"
                )
            }
        }
    }
}
#endif
