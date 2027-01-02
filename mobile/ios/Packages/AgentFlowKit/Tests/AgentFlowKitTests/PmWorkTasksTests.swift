@testable import AgentFlowData
@testable import AgentFlowDomain
import Foundation
import XCTest

final class PmWorkTasksTests: XCTestCase {
    private func fixtureRoot() throws -> [String: Any] {
        var url = URL(fileURLWithPath: #filePath)
        for _ in 0..<7 {
            url.deleteLastPathComponent()
        }
        let fixtureURL = url.appendingPathComponent("design/fixtures/pm-work-tasks/responses.json")
        let data = try Data(contentsOf: fixtureURL)
        return try XCTUnwrap(JSONSerialization.jsonObject(with: data) as? [String: Any])
    }

    private func fixtureData(_ object: Any?) throws -> Data {
        try JSONSerialization.data(withJSONObject: try XCTUnwrap(object))
    }

    func testSharedFixtureListDetailsAndEventDecode() throws {
        let root = try fixtureRoot()

        let list = try JSONDecoder().decode(PmWorkTasksView.self, from: try fixtureData(root["list"]))
        XCTAssertEqual(list.schema, PmWorkTasksContract.schema)
        XCTAssertEqual(list.sessionId, "session-pm")
        XCTAssertEqual(list.projectId, "project-1")
        XCTAssertEqual(list.revision, "0123456789abcdef")
        XCTAssertEqual(list.pm?.answerCount, 0)
        XCTAssertEqual(list.tasks.count, 6)
        XCTAssertEqual(list.tasks.first?.id, "slice-poster")
        XCTAssertEqual(list.tasks.first?.status, .needsReview)
        XCTAssertEqual(list.tasks.first?.completion, .humanChoice)
        XCTAssertEqual(list.tasks.first?.request?.id, "wreq-poster")
        XCTAssertEqual(list.tasks.last?.waitingFor.map(\.ref), ["poster", "copy"])

        let details = try XCTUnwrap(root["details"] as? [String: Any])
        for key in [
            "approvalDone",
            "approvalOpen",
            "choiceDone",
            "choiceOpen",
            "questionOpen",
            "retriedDone",
            "sendCheckDone",
            "sendCheckOpen",
            "sendDone",
            "sendOpen",
        ] {
            let detail = try JSONDecoder().decode(PmWorkTaskDetail.self, from: try fixtureData(details[key]))
            XCTAssertTrue(detail.hasAttemptsField, key)
            XCTAssertFalse(detail.task.id.isEmpty, key)
        }

        let retried = try JSONDecoder().decode(PmWorkTaskDetail.self, from: try fixtureData(details["retriedDone"]))
        XCTAssertEqual(retried.attempts.count, 2)
        XCTAssertEqual(retried.attempts[0].sessionId, "session-copy-1")
        XCTAssertNil(retried.attempts[1].sessionId)
        XCTAssertEqual(retried.attempts[1].status, .failed)
        XCTAssertFalse(retried.task.isUnfinished)

        let eventData = try fixtureData(root["event"])
        let events = DeskRealtimeFrameParser.parseWorkTasksEvents(from: eventData)
        XCTAssertEqual(events.count, 1)
        XCTAssertEqual(events[0].sessionId, "session-pm")
        XCTAssertEqual(events[0].projectId, "project-1")
        XCTAssertEqual(events[0].revision, "0123456789abcdef")

        let invalidEvent = Data(#"{"type":"work_tasks","action":"deleted","projectId":"p","sessionId":"s","revision":"r","at":"2026-12-23T05:00:00Z"}"#.utf8)
        XCTAssertTrue(DeskRealtimeFrameParser.parseWorkTasksEvents(from: invalidEvent).isEmpty)
    }

    func testCapabilitiesAndLegacyServerCompatibility() throws {
        let offCaps = DtoMapper.mapPhaseBCapabilities(
            try JSONDecoder().decode(
                SnapshotResponseDTO.CapabilitiesEnvelopeDTO.self,
                from: Data(#"{"schema":1,"items":{"sessions.pm_work_tasks":{"state":"unavailable","reason":"disabled"}}}"#.utf8)
            )
        )
        XCTAssertFalse(offCaps.supportsPmWorkTasks)

        let missingCaps = PhaseBServerCapabilities.resolve(schema: 1, items: [:])
        XCTAssertFalse(missingCaps.supportsPmWorkTasks)

        let onCaps = PhaseBServerCapabilities.resolve(
            schema: 1,
            items: [PhaseBCapabilityContract.sessionsPmWorkTasks: .available]
        )
        XCTAssertTrue(onCaps.supportsPmWorkTasks)

        let oldDetailJSON = Data(#"{"session":{"id":"s-pm","projectId":"p-1","title":"PM","status":"idle","role":"pm"},"items":[]}"#.utf8)
        let oldDetailDto = try JSONDecoder().decode(SessionDetailResponseDTO.self, from: oldDetailJSON)
        XCTAssertNil(DtoMapper.mapSessionDetail(oldDetailDto, fallbackSessionId: "s-pm").workTasks)

        let malformedDetailJSON = Data(#"{"session":{"id":"s-pm","projectId":"p-1","title":"PM","status":"idle","role":"pm"},"items":[],"workTasks":{"schema":"future/99","sessionId":"s-pm","projectId":"p-1","revision":"r","tasks":[]}}"#.utf8)
        let malformedDetailDto = try JSONDecoder().decode(SessionDetailResponseDTO.self, from: malformedDetailJSON)
        XCTAssertNil(DtoMapper.mapSessionDetail(malformedDetailDto, fallbackSessionId: "s-pm").workTasks)

        let list = try XCTUnwrap(try fixtureRoot()["list"])
        let detailJSON = try JSONSerialization.data(withJSONObject: [
            "session": ["id": "session-pm", "projectId": "project-1", "title": "PM", "status": "idle", "role": "pm"],
            "items": [],
            "workTasks": list,
        ])
        let decodedDetail = try JSONDecoder().decode(SessionDetailResponseDTO.self, from: detailJSON)
        XCTAssertEqual(DtoMapper.mapSessionDetail(decodedDetail, fallbackSessionId: "session-pm").workTasks?.tasks.count, 6)

        let details = try XCTUnwrap(try fixtureRoot()["details"] as? [String: Any])
        var legacyTaskDetail = try XCTUnwrap(details["approvalDone"] as? [String: Any])
        legacyTaskDetail.removeValue(forKey: "attempts")
        let legacyDecoded = try JSONDecoder().decode(PmWorkTaskDetail.self, from: try fixtureData(legacyTaskDetail))
        XCTAssertFalse(legacyDecoded.hasAttemptsField)
        XCTAssertTrue(legacyDecoded.attempts.isEmpty)

        let unknownStatus = PmWorkTaskStatus(rawValue: "future_state")
        XCTAssertEqual(unknownStatus.labelKo, "확인 필요")
    }

    func testWorkTaskSessionsExcludedFromListsAndPreserveParentForReturn() throws {
        let snapshotJSON = Data("""
        {
          "projects": [{"id": "p-1", "name": "Demo", "path": "/tmp/demo"}],
          "sessions": [
            {"id": "s-pm", "projectId": "p-1", "title": "PM", "status": "idle", "role": "pm"},
            {"id": "s-work", "projectId": "p-1", "title": "포스터 시안", "purpose": "work_task", "parentSessionId": "s-pm", "status": "idle", "role": "worker"},
            {"id": "s-free-work", "projectId": null, "title": "일반 업무", "purpose": "work_task", "parentSessionId": "s-pm", "status": "idle", "role": "worker", "sessionMode": "general"},
            {"id": "s-everyday", "projectId": null, "title": "일반", "status": "idle", "role": "agent", "sessionMode": "general"}
          ]
        }
        """.utf8)
        let snapshot = try JSONDecoder().decode(SnapshotResponseDTO.self, from: snapshotJSON)
        let projects = DtoMapper.mapRegisteredProjects(snapshot)
        XCTAssertEqual(projects.first?.sessions.map(\.id), ["s-pm"])
        XCTAssertEqual(DtoMapper.mapProjectlessSessions(snapshot).map(\.id), ["s-everyday"])
        XCTAssertEqual(DtoMapper.mapEverydaySessions(snapshot).map(\.id), ["s-everyday"])

        let detailJSON = Data("""
        {
          "session": {"id": "s-work", "projectId": "p-1", "title": "포스터 시안", "purpose": "work_task", "parentSessionId": "s-pm", "status": "idle", "role": "worker"},
          "items": []
        }
        """.utf8)
        let dto = try JSONDecoder().decode(SessionDetailResponseDTO.self, from: detailJSON)
        let detail = DtoMapper.mapSessionDetail(dto, fallbackSessionId: "s-work")
        XCTAssertTrue(detail.session.isWorkTask)
        XCTAssertEqual(detail.session.parentSessionId, "s-pm")
        XCTAssertEqual(detail.session.withLinkedCardState(.working).parentSessionId, "s-pm")
        XCTAssertTrue(detail.session.withPinnedAt("2026-12-23T05:00:00Z").isWorkTask)
    }

    func testExistingResponseBridgesPreserveRecipientSubjectAndBody() throws {
        let details = try XCTUnwrap(try fixtureRoot()["details"] as? [String: Any])

        let choice = try JSONDecoder().decode(PmWorkTaskDetail.self, from: try fixtureData(details["choiceOpen"]))
        let choiceReq = try XCTUnwrap(choice.request)
        XCTAssertNil(choiceReq.toApprovalRequest(projectId: "project-1"))
        XCTAssertEqual(choiceReq.choiceAnswerResponse(optionId: "option-2"), .answer(["choice": ["option-2"]]))
        XCTAssertNil(choiceReq.choiceAnswerResponse(optionId: "option-99"))
        XCTAssertEqual(choiceReq.feedbackAnswerResponse(text: "밝게 해 주세요"), .answer(["feedback": ["밝게 해 주세요"]]))
        XCTAssertNil(choiceReq.feedbackAnswerResponse(text: "   "))

        let question = try JSONDecoder().decode(PmWorkTaskDetail.self, from: try fixtureData(details["questionOpen"]))
        let questionReq = try XCTUnwrap(question.request)
        XCTAssertNil(questionReq.toApprovalRequest(projectId: "project-1"))
        XCTAssertEqual(questionReq.questionAnswerResponse(text: "서울"), .answer(["answer": ["서울"]]))

        let sendCheck = try JSONDecoder().decode(PmWorkTaskDetail.self, from: try fixtureData(details["sendCheckOpen"]))
        let sendCheckReq = try XCTUnwrap(sendCheck.request)
        XCTAssertEqual(sendCheckReq.sendCheckAnswerResponse(sent: true), .answer(["choice": ["sent"]]))
        XCTAssertEqual(sendCheckReq.sendCheckAnswerResponse(sent: false), .answer(["choice": ["not_sent"]]))

        let approval = try JSONDecoder().decode(PmWorkTaskDetail.self, from: try fixtureData(details["approvalOpen"]))
        let approvalCard = try XCTUnwrap(approval.request?.toApprovalRequest(projectId: "project-1"))
        XCTAssertEqual(approvalCard.source, .decisionInbox)
        XCTAssertEqual(approvalCard.inboxSessionId, "session-copy")
        XCTAssertEqual(approvalCard.inboxRequestId, "wreq-copy")
        XCTAssertEqual(approvalCard.inboxKind, "approval")

        let send = try JSONDecoder().decode(PmWorkTaskDetail.self, from: try fixtureData(details["sendOpen"]))
        let sendCard = try XCTUnwrap(send.request?.toApprovalRequest(projectId: "project-1"))
        XCTAssertEqual(sendCard.inboxSessionId, "session-mail")
        XCTAssertEqual(sendCard.inboxRequestId, "wreq-mail")
        XCTAssertEqual(sendCard.sendPreview?.connectorId, "team-mail")
        XCTAssertEqual(sendCard.sendPreview?.kind, "gmail")
        XCTAssertEqual(sendCard.sendPreview?.accountLabel, "홍보 메일")
        XCTAssertEqual(sendCard.sendPreview?.recipientsOrTarget, ["press@example.com", "partner@example.com"])
        XCTAssertEqual(sendCard.sendPreview?.subject, "신청 안내")
        XCTAssertEqual(sendCard.sendPreview?.bodyPreview, "내일 10시에 신청을 엽니다.")
        XCTAssertEqual(sendCard.sendPreview?.threadId, "thread-1")
        XCTAssertFalse(sendCard.requiresBiometric)

        let missingSessionSend = PmWorkTaskRequestDetail(
            id: "wreq-mail",
            type: .send,
            sessionId: nil,
            title: send.request?.title ?? "",
            options: [],
            createdAt: "2026-12-23T05:00:00Z",
            content: send.request?.content ?? .unknown
        )
        XCTAssertNil(missingSessionSend.toApprovalRequest(projectId: "project-1"))
    }
}
