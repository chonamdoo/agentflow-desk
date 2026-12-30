@testable import AgentFlowData
@testable import AgentFlowDomain
@testable import AgentFlowFeatures
import Foundation
import XCTest

private final class PmWorkTasksMockTokenStore: SecureTokenStore, @unchecked Sendable {
    private let lock = NSLock()
    private var tokens: [String: String] = [:]

    func saveToken(_ token: String, forKey key: String) throws {
        lock.withLock { tokens[key] = token }
    }

    func loadToken(forKey key: String) -> String? {
        lock.withLock { tokens[key] }
    }

    func deleteToken(forKey key: String) {
        lock.withLock { _ = tokens.removeValue(forKey: key) }
    }
}

private final class PmWorkTasksStubURLProtocol: URLProtocol, @unchecked Sendable {
    typealias Handler = @Sendable (URLRequest, Data?) -> (Int, Data)
    private static let lock = NSLock()
    nonisolated(unsafe) private static var handler: Handler?
    nonisolated(unsafe) private static var recorded: [(method: String, path: String, body: String)] = []

    static func install(_ next: @escaping Handler) {
        lock.withLock {
            handler = next
            recorded = []
        }
    }

    static var requests: [(method: String, path: String, body: String)] {
        lock.withLock { recorded }
    }

    private static func readBody(of request: URLRequest) -> Data? {
        if let body = request.httpBody { return body }
        guard let stream = request.httpBodyStream else { return nil }
        stream.open()
        defer { stream.close() }
        var data = Data()
        var buffer = [UInt8](repeating: 0, count: 1024)
        while true {
            let count = stream.read(&buffer, maxLength: buffer.count)
            guard count > 0 else { break }
            data.append(contentsOf: buffer[0..<count])
        }
        return data
    }

    override class func canInit(with request: URLRequest) -> Bool { true }
    override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }
    override func stopLoading() {}

    override func startLoading() {
        let bodyData = Self.readBody(of: request)
        let bodyText = bodyData.map { String(decoding: $0, as: UTF8.self) } ?? ""
        let entry = (
            method: request.httpMethod ?? "GET",
            path: request.url?.path ?? "",
            body: bodyText
        )
        let currentHandler: Handler? = Self.lock.withLock {
            Self.recorded.append(entry)
            return Self.handler
        }
        let (status, data) = currentHandler?(request, bodyData) ?? (404, Data("{}".utf8))
        guard let url = request.url,
              let response = HTTPURLResponse(
                url: url,
                statusCode: status,
                httpVersion: "HTTP/1.1",
                headerFields: ["Content-Type": "application/json"]
              ) else {
            client?.urlProtocol(self, didFailWithError: URLError(.badServerResponse))
            return
        }
        client?.urlProtocol(self, didReceive: response, cacheStoragePolicy: .notAllowed)
        client?.urlProtocol(self, didLoad: data)
        client?.urlProtocolDidFinishLoading(self)
    }
}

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

    private static func makeClientFixture(
        scope: MobileScope = .standard,
        hostId: String = "desk-pm-work",
        baseURLString: String = "https://desk.tail.ts.net"
    ) async throws -> (api: AgentFlowAPIClient, store: RemoteProfileStore, host: RemoteHostProfile, client: LivePmWorkTasksClient) {
        let config = URLSessionConfiguration.ephemeral
        config.protocolClasses = [PmWorkTasksStubURLProtocol.self]
        let session = URLSession(configuration: config)
        let api = AgentFlowAPIClient(session: session)
        let store = RemoteProfileStore(tokenStore: PmWorkTasksMockTokenStore(), apiClient: api)
        let host = RemoteHostProfile(
            id: hostId,
            label: "Desk",
            baseURL: try XCTUnwrap(URL(string: baseURLString)),
            scope: scope
        )
        try await store.saveProfile(host, bearerToken: "tok_pm_work")
        _ = try await store.selectProfile(id: host.id)
        let activeProfile = await store.activeProfile()
        let active = try XCTUnwrap(activeProfile)
        let client = LivePmWorkTasksClient(api: api, profileStore: store, boundHost: active)
        return (api, store, active, client)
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

    func testClientRoutesReadonlyHostSwitchAndSendApprovalGuard() async throws {
        let root = try fixtureRoot()
        let listData = try fixtureData(root["list"])
        let details = try XCTUnwrap(root["details"] as? [String: Any])
        let detailData = try fixtureData(details["sendOpen"])
        let pausedTaskData = try JSONSerialization.data(withJSONObject: ["task": try XCTUnwrap((details["approvalOpen"] as? [String: Any])?["task"])])

        let standard = try await Self.makeClientFixture(scope: .standard)
        PmWorkTasksStubURLProtocol.install { request, _ in
            switch (request.httpMethod, request.url?.path) {
            case ("GET", "/api/sessions/session-pm/work-tasks"):
                return (200, listData)
            case ("GET", "/api/sessions/session-pm/work-tasks/slice-mail"):
                return (200, detailData)
            case ("POST", "/api/sessions/session-pm/work-tasks/slice-copy/pause"),
                 ("POST", "/api/sessions/session-pm/work-tasks/slice-copy/resume"):
                return (200, pausedTaskData)
            case ("POST", "/api/sessions/session-mail/respond"):
                return (200, Data(#"{"ok":true,"status":"resolved","idempotentReplay":true}"#.utf8))
            default:
                return (404, Data(#"{"error":{"code":"session_not_found","message":"missing"}}"#.utf8))
            }
        }

        let fetchedList = try await standard.client.fetchWorkTasks(sessionId: "session-pm")
        XCTAssertEqual(fetchedList.tasks.count, 6)
        let fetchedDetail = try await standard.client.fetchWorkTaskDetail(sessionId: "session-pm", taskId: "slice-mail")
        XCTAssertEqual(fetchedDetail.request?.id, "wreq-mail")
        let paused = try await standard.client.pauseWorkTask(sessionId: "session-pm", taskId: "slice-copy")
        XCTAssertEqual(paused.id, "slice-copy")
        let resumed = try await standard.client.resumeWorkTask(sessionId: "session-pm", taskId: "slice-copy")
        XCTAssertEqual(resumed.id, "slice-copy")

        let sendCard = try XCTUnwrap(fetchedDetail.request?.toApprovalRequest(projectId: fetchedList.projectId))
        let inboxRepo = LiveAgentFlowRepository(
            apiClient: standard.api,
            profileStore: standard.store,
            signer: StubSigner()
        )
        let approved = try await inboxRepo.submitApprovalDecision(
            approval: sendCard,
            decision: .approve,
            biometricAttested: false,
            denialReason: nil
        )
        XCTAssertTrue(approved.acceptedByServer)
        XCTAssertEqual(PmWorkTasksStubURLProtocol.requests.last?.path, "/api/sessions/session-mail/respond")

        let brokenWreq = ApprovalRequest(
            id: "wreq-broken",
            source: .decisionInbox,
            botId: "p-1",
            botName: "Inbox",
            runId: "r",
            actionId: "wreq-broken",
            actionClass: .writeLocal,
            title: "Missing session",
            authorityTool: "work_task.send",
            authorityTarget: "p-1",
            payloadSha256: "wreq-broken",
            botExplanation: "body",
            reversible: true,
            tainted: false,
            policyEpoch: 1,
            createdAt: Date(),
            expiresAt: Date().addingTimeInterval(60)
        )
        let countBeforeBroken = PmWorkTasksStubURLProtocol.requests.count
        let refusedBroken = try await inboxRepo.submitApprovalDecision(
            approval: brokenWreq,
            decision: .approve,
            biometricAttested: false,
            denialReason: nil
        )
        XCTAssertFalse(refusedBroken.acceptedByServer)
        XCTAssertEqual(refusedBroken.refusalCode, "invalid_request")
        XCTAssertEqual(PmWorkTasksStubURLProtocol.requests.count, countBeforeBroken)

        do {
            _ = try await standard.client.fetchWorkTasks(sessionId: "../other")
            XCTFail("Expected invalidInput")
        } catch let error as DomainError {
            guard case .invalidInput = error else {
                return XCTFail("Unexpected error: \(error)")
            }
        }

        XCTAssertEqual(PmWorkTasksStubURLProtocol.requests.count, countBeforeBroken)
        let readonly = try await Self.makeClientFixture(scope: .readonly, hostId: "desk-ro")
        PmWorkTasksStubURLProtocol.install { _, _ in
            (500, Data(#"{"error":{"code":"unexpected","message":"must not call"}}"#.utf8))
        }
        do {
            _ = try await readonly.client.pauseWorkTask(sessionId: "session-pm", taskId: "slice-copy")
            XCTFail("Expected mobile_readonly")
        } catch let error as DomainError {
            guard case .serverRefused(let code, _) = error else {
                return XCTFail("Unexpected error: \(error)")
            }
            XCTAssertEqual(code, "mobile_readonly")
        }
        XCTAssertTrue(PmWorkTasksStubURLProtocol.requests.isEmpty)

        PmWorkTasksStubURLProtocol.install { _, _ in
            (503, Data(#"{"error":{"code":"capability_unavailable","message":"disabled"}}"#.utf8))
        }
        do {
            _ = try await readonly.client.fetchWorkTasks(sessionId: "session-pm")
            XCTFail("Expected capability_unavailable")
        } catch let error as DomainError {
            guard case .serverRefused(let code, _) = error else {
                return XCTFail("Unexpected error: \(error)")
            }
            XCTAssertEqual(code, "capability_unavailable")
        }

        let otherHost = RemoteHostProfile(
            id: "desk-other",
            label: "Other",
            baseURL: try XCTUnwrap(URL(string: "https://other.tail.ts.net")),
            scope: .standard
        )
        try await standard.store.saveProfile(otherHost, bearerToken: "tok_other")
        _ = try await standard.store.selectProfile(id: otherHost.id)
        do {
            _ = try await standard.client.fetchWorkTasks(sessionId: "session-pm")
            XCTFail("Expected noActiveProfile")
        } catch let error as DomainError {
            XCTAssertEqual(error, .noActiveProfile)
        }
    }

    @MainActor
    func testViewModelSafetyGuardsRealtimeDedupAndUnreadCount() async throws {
        let root = try fixtureRoot()
        let baseList = try JSONDecoder().decode(PmWorkTasksView.self, from: try fixtureData(root["list"]))
        let details = try XCTUnwrap(root["details"] as? [String: Any])
        let sendDetail = try JSONDecoder().decode(PmWorkTaskDetail.self, from: try fixtureData(details["sendOpen"]))
        let retriedDetail = try JSONDecoder().decode(PmWorkTaskDetail.self, from: try fixtureData(details["retriedDone"]))

        let disabledCaps = PhaseBServerCapabilities.resolve(
            schema: 1,
            items: [PhaseBCapabilityContract.sessionsPmWorkTasks: .unavailable(reason: "disabled")]
        )
        let enabledCaps = PhaseBServerCapabilities.resolve(
            schema: 1,
            items: [PhaseBCapabilityContract.sessionsPmWorkTasks: .available]
        )
        let legacyCaps = PhaseBServerCapabilities.resolve(schema: 1, items: [:])
        XCTAssertFalse(PmWorkTasksViewModel.shouldLoad(capabilities: disabledCaps, isPmSession: true, isWorkTaskWithParent: false, initialWorkTasks: baseList))
        XCTAssertTrue(PmWorkTasksViewModel.shouldLoad(capabilities: enabledCaps, isPmSession: true, isWorkTaskWithParent: false, initialWorkTasks: nil))
        XCTAssertFalse(PmWorkTasksViewModel.shouldLoad(capabilities: legacyCaps, isPmSession: true, isWorkTaskWithParent: false, initialWorkTasks: nil))
        XCTAssertTrue(PmWorkTasksViewModel.shouldLoad(capabilities: legacyCaps, isPmSession: true, isWorkTaskWithParent: false, initialWorkTasks: baseList))

        XCTAssertFalse(PmWorkTasksViewModel.canMutate(scope: .readonly, estopActive: false, hostMode: .normal, isOffline: false, isArchived: false, isPastAttempt: false, isAccessUnavailable: false, isMismatchedOwner: false))
        XCTAssertFalse(PmWorkTasksViewModel.canMutate(scope: .standard, estopActive: true, hostMode: .normal, isOffline: false, isArchived: false, isPastAttempt: false, isAccessUnavailable: false, isMismatchedOwner: false))
        XCTAssertFalse(PmWorkTasksViewModel.canMutate(scope: .standard, estopActive: false, hostMode: .quarantine, isOffline: false, isArchived: false, isPastAttempt: false, isAccessUnavailable: false, isMismatchedOwner: false))
        XCTAssertFalse(PmWorkTasksViewModel.canMutate(scope: .standard, estopActive: false, hostMode: .normal, isOffline: true, isArchived: false, isPastAttempt: false, isAccessUnavailable: false, isMismatchedOwner: false))
        XCTAssertFalse(PmWorkTasksViewModel.canMutate(scope: .standard, estopActive: false, hostMode: .normal, isOffline: false, isArchived: true, isPastAttempt: false, isAccessUnavailable: false, isMismatchedOwner: false))
        XCTAssertFalse(PmWorkTasksViewModel.canMutate(scope: .standard, estopActive: false, hostMode: .normal, isOffline: false, isArchived: false, isPastAttempt: true, isAccessUnavailable: false, isMismatchedOwner: false))
        XCTAssertFalse(PmWorkTasksViewModel.canMutate(scope: .standard, estopActive: false, hostMode: .normal, isOffline: false, isArchived: false, isPastAttempt: false, isAccessUnavailable: false, isMismatchedOwner: true))
        XCTAssertFalse(PmWorkTasksViewModel.canMutate(scope: .standard, estopActive: false, hostMode: .normal, isOffline: false, isArchived: false, isPastAttempt: false, isAccessUnavailable: false, isMismatchedOwner: false, isUnlinkedWorkSession: true))
        XCTAssertTrue(PmWorkTasksViewModel.canMutate(scope: .standard, estopActive: false, hostMode: .normal, isOffline: false, isArchived: false, isPastAttempt: false, isAccessUnavailable: false, isMismatchedOwner: false))

        let seenStore = PmWorkTasksAnswerSeenStore()
        let model = PmWorkTasksViewModel(seenStore: seenStore)
        let fakeRepo = FakePmWorkTasksRepository(listResult: .success(baseList), detailResult: .success(sendDetail))

        await model.load(
            hostId: "h1",
            authContextKey: "auth-1",
            expectedProjectId: "other-project",
            pmSessionId: "session-pm",
            currentSessionId: "session-pm",
            isWorkTaskSession: false,
            repository: fakeRepo,
            allowLoad: true
        )
        XCTAssertTrue(model.isMismatchedOwner)
        XCTAssertNil(model.view)

        await model.load(
            hostId: "h1",
            authContextKey: "auth-1",
            expectedProjectId: "project-1",
            pmSessionId: "session-pm",
            currentSessionId: "session-pm",
            isWorkTaskSession: false,
            repository: fakeRepo,
            allowLoad: true
        )
        XCTAssertFalse(model.isMismatchedOwner)
        XCTAssertEqual(model.tasks.count, 6)
        let callsAfterInitialLoad = await fakeRepo.fetchListCount

        await model.handleRealtimeEvent(
            .updated(PmWorkTasksRealtimeEvent(action: "updated", projectId: "project-1", sessionId: "session-pm", revision: baseList.revision, at: "2026-12-23T05:00:00Z")),
            expectedProjectId: "project-1",
            repository: fakeRepo,
            allowLoad: true
        )
        let callsAfterSameRev = await fakeRepo.fetchListCount
        XCTAssertEqual(callsAfterSameRev, callsAfterInitialLoad)

        await model.handleRealtimeEvent(
            .updated(PmWorkTasksRealtimeEvent(action: "updated", projectId: "other-project", sessionId: "session-pm", revision: "fedcba9876543210", at: "2026-12-23T05:00:01Z")),
            expectedProjectId: "project-1",
            repository: fakeRepo,
            allowLoad: true
        )
        let callsAfterWrongProject = await fakeRepo.fetchListCount
        XCTAssertEqual(callsAfterWrongProject, callsAfterInitialLoad)

        let updatedList = PmWorkTasksView(
            schema: baseList.schema,
            sessionId: baseList.sessionId,
            projectId: baseList.projectId,
            revision: "fedcba9876543210",
            pm: PmWorkTaskPmSummary(answerCount: 3, latestAnswerAt: "2026-12-23T05:02:00Z"),
            tasks: baseList.tasks
        )
        await fakeRepo.setListResult(.success(updatedList))
        await model.load(
            hostId: "h1",
            authContextKey: "auth-1",
            expectedProjectId: "project-1",
            pmSessionId: "session-pm",
            currentSessionId: "session-copy-1",
            isWorkTaskSession: true,
            repository: fakeRepo,
            allowLoad: true
        )
        XCTAssertTrue(model.isUnlinkedWorkSession)
        XCTAssertEqual(model.unreadPmAnswerCount, 3)

        await fakeRepo.setDetailResult(.success(retriedDetail))
        await model.load(
            hostId: "h1",
            authContextKey: "auth-1",
            expectedProjectId: "project-1",
            pmSessionId: "session-pm",
            currentSessionId: "session-mail",
            isWorkTaskSession: true,
            repository: fakeRepo,
            allowLoad: true
        )
        XCTAssertFalse(model.isUnlinkedWorkSession)
        await model.setPaused(true, task: sendDetail.task, canMutate: false, repository: fakeRepo)
        let pauseCalls = await fakeRepo.pauseCount
        XCTAssertEqual(pauseCalls, 0)

        await fakeRepo.setListResult(.failure(DomainError.serverRefused(code: "capability_unavailable", message: "disabled")))
        await model.load(
            hostId: "h1",
            authContextKey: "auth-1",
            expectedProjectId: "project-1",
            pmSessionId: "session-pm",
            currentSessionId: "session-pm",
            isWorkTaskSession: false,
            repository: fakeRepo,
            allowLoad: true
        )
        XCTAssertTrue(model.isFeatureDisabled)
        XCTAssertNil(model.view)
        XCTAssertNil(model.loadError)
    }

    @MainActor
    func testViewModelApprovalRoutesThroughInboxRepositoryAndBlocksWithoutPermission() async throws {
        let root = try fixtureRoot()
        let baseList = try JSONDecoder().decode(PmWorkTasksView.self, from: try fixtureData(root["list"]))
        let details = try XCTUnwrap(root["details"] as? [String: Any])
        let sendDetail = try JSONDecoder().decode(PmWorkTaskDetail.self, from: try fixtureData(details["sendOpen"]))
        let fakeRepo = FakePmWorkTasksRepository(listResult: .success(baseList), detailResult: .success(sendDetail))
        let standard = try await Self.makeClientFixture(scope: .standard)
        PmWorkTasksStubURLProtocol.install { request, _ in
            if request.httpMethod == "POST" && request.url?.path == "/api/sessions/session-mail/respond" {
                return (200, Data(#"{"ok":true,"status":"resolved","idempotentReplay":true}"#.utf8))
            }
            return (404, Data(#"{"error":{"code":"not_found","message":"missing"}}"#.utf8))
        }
        let inboxRepo = LiveAgentFlowRepository(
            apiClient: standard.api,
            profileStore: standard.store,
            signer: StubSigner()
        )
        let model = PmWorkTasksViewModel()
        await model.load(
            hostId: "h1",
            authContextKey: "auth-1",
            expectedProjectId: "project-1",
            pmSessionId: "session-pm",
            currentSessionId: "session-mail",
            isWorkTaskSession: true,
            repository: fakeRepo,
            allowLoad: true
        )
        let req = try XCTUnwrap(model.activeTaskDetail?.request)
        await model.respondApproval(
            request: req,
            decision: .approve,
            denialReason: nil,
            canMutate: false,
            inboxRepository: inboxRepo,
            workTasksRepository: fakeRepo
        )
        XCTAssertTrue(PmWorkTasksStubURLProtocol.requests.isEmpty)

        await model.respondApproval(
            request: req,
            decision: .approve,
            denialReason: nil,
            canMutate: true,
            inboxRepository: inboxRepo,
            workTasksRepository: fakeRepo
        )
        XCTAssertEqual(PmWorkTasksStubURLProtocol.requests.count, 1)
        XCTAssertEqual(PmWorkTasksStubURLProtocol.requests.first?.path, "/api/sessions/session-mail/respond")
        XCTAssertNil(model.actionError)
    }

    @MainActor
    func testEmptyListFailureStatesAndContentConfirmationGuards() async throws {
        let root = try fixtureRoot()
        let baseList = try JSONDecoder().decode(PmWorkTasksView.self, from: try fixtureData(root["list"]))
        let emptyList = PmWorkTasksView(
            schema: baseList.schema,
            sessionId: baseList.sessionId,
            projectId: baseList.projectId,
            revision: "empty00000000000",
            pm: baseList.pm,
            tasks: []
        )
        let details = try XCTUnwrap(root["details"] as? [String: Any])
        let choiceDetail = try JSONDecoder().decode(PmWorkTaskDetail.self, from: try fixtureData(details["choiceOpen"]))
        let approvalDetail = try JSONDecoder().decode(PmWorkTaskDetail.self, from: try fixtureData(details["approvalOpen"]))

        let fakeRepo = FakePmWorkTasksRepository(
            listResult: .failure(DomainError.networkFailure("timeout")),
            detailResult: .success(choiceDetail)
        )
        let model = PmWorkTasksViewModel()

        await model.load(
            hostId: "h1",
            authContextKey: "auth-1",
            expectedProjectId: "project-1",
            pmSessionId: "session-pm",
            currentSessionId: "session-pm",
            isWorkTaskSession: false,
            repository: fakeRepo,
            allowLoad: true
        )
        XCTAssertFalse(model.shouldShowTaskList)
        XCTAssertTrue(model.shouldShowEmptyListError)
        XCTAssertTrue(model.canRetryLoad)
        XCTAssertEqual(model.loadFailureKind, .failed)
        XCTAssertFalse(model.isFeatureDisabled)
        XCTAssertFalse(model.isScopeDenied)

        await fakeRepo.setListResult(.success(baseList))
        await model.load(
            hostId: "h1",
            authContextKey: "auth-1",
            expectedProjectId: "project-1",
            pmSessionId: "session-pm",
            currentSessionId: "session-pm",
            isWorkTaskSession: false,
            repository: fakeRepo,
            allowLoad: true
        )
        XCTAssertTrue(model.shouldShowTaskList)
        XCTAssertFalse(model.shouldShowEmptyListError)
        XCTAssertNil(model.loadError)
        XCTAssertNil(model.loadFailureKind)

        await model.load(
            hostId: "h1",
            authContextKey: "auth-1",
            expectedProjectId: "project-1",
            pmSessionId: "session-pm",
            currentSessionId: "session-pm",
            isWorkTaskSession: false,
            repository: fakeRepo,
            allowLoad: false,
            isOffline: true
        )
        XCTAssertEqual(model.loadFailureKind, .offline)
        XCTAssertTrue(model.canRetryLoad)
        XCTAssertEqual(model.tasks.count, 6)

        await fakeRepo.setListResult(.success(emptyList))
        await model.load(
            hostId: "h1",
            authContextKey: "auth-1",
            expectedProjectId: "project-1",
            pmSessionId: "session-pm",
            currentSessionId: "session-pm",
            isWorkTaskSession: false,
            repository: fakeRepo,
            allowLoad: true
        )
        XCTAssertFalse(model.shouldShowTaskList)
        XCTAssertFalse(model.shouldShowEmptyListError)
        XCTAssertFalse(model.shouldShowScopeDeniedNotice)
        XCTAssertNil(model.loadError)
        XCTAssertNil(model.loadFailureKind)

        await fakeRepo.setListResult(.failure(DomainError.serverRefused(code: "project_forbidden", message: "forbidden")))
        await model.load(
            hostId: "h1",
            authContextKey: "auth-1",
            expectedProjectId: "project-1",
            pmSessionId: "session-pm",
            currentSessionId: "session-pm",
            isWorkTaskSession: false,
            repository: fakeRepo,
            allowLoad: true
        )
        XCTAssertTrue(model.isScopeDenied)
        XCTAssertEqual(model.loadFailureKind, .scopeChanged)
        XCTAssertFalse(model.shouldShowEmptyListError)
        XCTAssertTrue(model.shouldShowScopeDeniedNotice)
        XCTAssertFalse(model.canRetryLoad)
        XCTAssertFalse(PmWorkTasksViewModel.canMutate(scope: .standard, estopActive: false, hostMode: .normal, isOffline: false, isArchived: false, isPastAttempt: false, isAccessUnavailable: false, isMismatchedOwner: false, isScopeDenied: true))

        await fakeRepo.setListResult(.failure(DomainError.serverRefused(code: "session_not_found", message: "missing")))
        await model.load(
            hostId: "h1",
            authContextKey: "auth-1",
            expectedProjectId: "project-1",
            pmSessionId: "session-pm",
            currentSessionId: "session-pm",
            isWorkTaskSession: false,
            repository: fakeRepo,
            allowLoad: true
        )
        XCTAssertTrue(model.isScopeDenied)
        XCTAssertEqual(model.loadFailureKind, .scopeChanged)
        XCTAssertFalse(model.shouldShowEmptyListError)
        XCTAssertFalse(model.canRetryLoad)

        await model.load(
            hostId: "h1",
            authContextKey: "auth-1",
            expectedProjectId: "project-1",
            pmSessionId: "session-pm",
            currentSessionId: "session-pm",
            isWorkTaskSession: false,
            repository: fakeRepo,
            allowLoad: false,
            isFeatureDisabled: true
        )
        XCTAssertTrue(model.isFeatureDisabled)
        XCTAssertFalse(model.shouldShowEmptyListError)
        XCTAssertFalse(model.shouldShowScopeDeniedNotice)
        XCTAssertFalse(model.canRetryLoad)
        XCTAssertNil(model.loadError)

        guard case .choice(_, let options) = choiceDetail.request?.content else {
            return XCTFail("Expected choice content")
        }
        XCTAssertEqual(options.map(\.format), ["svg", "html"])
        XCTAssertTrue(PmWorkTaskRequestCard.canConfirmChoice(option: options.first))
        XCTAssertFalse(PmWorkTaskRequestCard.canConfirmChoice(option: PmWorkTaskChoiceOption(id: "option-empty", title: "빈 시안", format: "html", content: "   ")))
        XCTAssertFalse(PmWorkTaskRequestCard.canConfirmChoice(option: nil))

        guard case .approval(_, let approvalFormat, let approvalContent) = approvalDetail.request?.content else {
            return XCTFail("Expected approval content")
        }
        XCTAssertEqual(approvalFormat, "markdown")
        XCTAssertTrue(PmWorkTaskRequestCard.canConfirmApproval(content: approvalContent))
        XCTAssertFalse(PmWorkTaskRequestCard.canConfirmApproval(content: "\n  "))
    }

    @MainActor
    func testDetailErrorFailClosedUnknownFilterAndAnswerSeenStoreScope() async throws {
        let root = try fixtureRoot()
        let baseList = try JSONDecoder().decode(PmWorkTasksView.self, from: try fixtureData(root["list"]))
        let details = try XCTUnwrap(root["details"] as? [String: Any])
        let sendDetail = try JSONDecoder().decode(PmWorkTaskDetail.self, from: try fixtureData(details["sendOpen"]))

        let unknownTask = PmWorkTask(
            id: "slice-unknown",
            title: "미확인 작업",
            status: .unknown("future_state"),
            sessionId: "session-unknown"
        )
        let listWithUnknown = PmWorkTasksView(
            schema: baseList.schema,
            sessionId: baseList.sessionId,
            projectId: baseList.projectId,
            revision: "unknown000000001",
            pm: PmWorkTaskPmSummary(answerCount: 5, latestAnswerAt: "2026-12-23T05:05:00Z"),
            tasks: baseList.tasks + [unknownTask]
        )
        XCTAssertTrue(PmWorkTaskFilter.needsReview.matches(unknownTask))

        let seenStore = PmWorkTasksAnswerSeenStore()
        seenStore.recordSeen(hostId: "h1", authContextKey: "auth-a", pmSessionId: "session-pm", answerCount: 5)
        XCTAssertEqual(seenStore.unreadCount(hostId: "h1", authContextKey: "auth-b", pmSessionId: "session-pm", currentAnswerCount: 7), 0)
        seenStore.recordSeen(hostId: "h1", authContextKey: "auth-a", pmSessionId: "session-pm", answerCount: 2)
        XCTAssertEqual(seenStore.unreadCount(hostId: "h1", authContextKey: "auth-a", pmSessionId: "session-pm", currentAnswerCount: 4), 2)
        seenStore.reset()
        XCTAssertEqual(seenStore.unreadCount(hostId: "h1", authContextKey: "auth-a", pmSessionId: "session-pm", currentAnswerCount: 4), 0)

        let model = PmWorkTasksViewModel(seenStore: seenStore)
        let fakeRepo = FakePmWorkTasksRepository(
            listResult: .success(listWithUnknown),
            detailResult: .failure(DomainError.networkFailure("detail timeout"))
        )
        await model.load(
            hostId: "h1",
            authContextKey: "auth-a",
            expectedProjectId: "project-1",
            pmSessionId: "session-pm",
            currentSessionId: "session-pm",
            isWorkTaskSession: false,
            repository: fakeRepo,
            allowLoad: true
        )
        XCTAssertEqual(model.needsReviewCount, baseList.tasks.filter { $0.status == .needsReview }.count + 1)

        func refresh(offline: Bool = false) async {
            await model.load(
                hostId: "h1",
                authContextKey: "auth-a",
                expectedProjectId: "project-1",
                pmSessionId: "session-pm",
                currentSessionId: "session-mail",
                isWorkTaskSession: true,
                repository: fakeRepo,
                allowLoad: !offline,
                isOffline: offline
            )
        }
        await refresh()
        XCTAssertNotNil(model.detailError)
        XCTAssertTrue(model.isWorkSessionWriteLocked)

        await fakeRepo.setDetailResult(.success(sendDetail))
        await model.loadDetail(taskId: "slice-mail", repository: fakeRepo)
        XCTAssertNil(model.detailError)
        XCTAssertFalse(model.isWorkSessionWriteLocked)
        XCTAssertTrue(model.matchesActiveWorkTaskSession("session-mail"))
        XCTAssertFalse(model.matchesActiveWorkTaskSession("session-other"))

        var locks: [Bool] = []
        await fakeRepo.inspectFetch {
            locks.append(model.isWorkSessionWriteLocked)
            XCTAssertEqual(model.activeTaskDetail?.request?.id, "wreq-mail")
        }
        await refresh()
        XCTAssertEqual(locks, [false, false])
        await fakeRepo.setDetailResult(.failure(DomainError.networkFailure("detail timeout")))
        await refresh()
        XCTAssertTrue(model.isWorkSessionWriteLocked)
        await fakeRepo.setDetailResult(.success(sendDetail))
        locks.removeAll()
        await refresh()
        XCTAssertEqual(locks, [true, true])
        XCTAssertFalse(model.isWorkSessionWriteLocked)

        await refresh(offline: true)
        XCTAssertTrue(model.isWorkSessionWriteLocked)
        locks.removeAll()
        await refresh()
        XCTAssertEqual(locks, [true, true])
        XCTAssertEqual(model.activeTaskDetail?.request?.id, "wreq-mail")
        XCTAssertFalse(model.isWorkSessionWriteLocked)
    }
}

private actor FakePmWorkTasksRepository: PmWorkTasksRepository {
    private var listResult: Result<PmWorkTasksView, Error>
    private var detailResult: Result<PmWorkTaskDetail, Error>
    private var duringFetch: (@MainActor @Sendable () -> Void)?
    private(set) var fetchListCount = 0

    func inspectFetch(_ check: @escaping @MainActor @Sendable () -> Void) {
        duringFetch = check
    }
    private(set) var pauseCount = 0
    private(set) var resumeCount = 0

    init(
        listResult: Result<PmWorkTasksView, Error>,
        detailResult: Result<PmWorkTaskDetail, Error>
    ) {
        self.listResult = listResult
        self.detailResult = detailResult
    }

    func setListResult(_ next: Result<PmWorkTasksView, Error>) {
        listResult = next
    }

    func setDetailResult(_ next: Result<PmWorkTaskDetail, Error>) {
        detailResult = next
    }

    func fetchWorkTasks(sessionId: String) async throws -> PmWorkTasksView {
        await duringFetch?()
        fetchListCount += 1
        return try listResult.get()
    }

    func fetchWorkTaskDetail(sessionId: String, taskId: String) async throws -> PmWorkTaskDetail {
        await duringFetch?()
        return try detailResult.get()
    }

    func pauseWorkTask(sessionId: String, taskId: String) async throws -> PmWorkTask {
        pauseCount += 1
        return try detailResult.get().task
    }

    func resumeWorkTask(sessionId: String, taskId: String) async throws -> PmWorkTask {
        resumeCount += 1
        return try detailResult.get().task
    }
}
