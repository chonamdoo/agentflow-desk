@testable import AgentFlowData
import AgentFlowDesignSystem
import AgentFlowDomain
@testable import AgentFlowFeatures
import SwiftUI
import XCTest
#if canImport(AppKit)
import AppKit
#endif

private final class StarterCreateSessionTokenStore: SecureTokenStore, @unchecked Sendable {
    private let lock = NSLock()
    private var tokens: [String: String] = [:]
    func saveToken(_ token: String, forKey key: String) throws {
        lock.lock()
        tokens[key] = token
        lock.unlock()
    }
    func loadToken(forKey key: String) -> String? {
        lock.lock()
        defer { lock.unlock() }
        return tokens[key]
    }
    func deleteToken(forKey key: String) {
        lock.lock()
        tokens.removeValue(forKey: key)
        lock.unlock()
    }
}

private final class StarterCreateSessionURLProtocol: URLProtocol, @unchecked Sendable {
    nonisolated(unsafe) static var capturedBody: Data?
    nonisolated(unsafe) static var capturedPath: String?
    nonisolated(unsafe) static var statusCode: Int = 201
    nonisolated(unsafe) static var responseJSON: String = """
    {"session":{"id":"sess-wire-1","projectId":"proj-ko","title":"한글 첫 메시지 확인","status":"running","role":"worker","updatedAt":"2026-12-15T00:00:00Z"}}
    """

    override class func canInit(with request: URLRequest) -> Bool { true }
    override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }

    override func startLoading() {
        Self.capturedPath = request.url?.path
        if let body = request.httpBody {
            Self.capturedBody = body
        } else if let stream = request.httpBodyStream {
            stream.open()
            var data = Data()
            var buffer = [UInt8](repeating: 0, count: 4096)
            while stream.hasBytesAvailable {
                let count = stream.read(&buffer, maxLength: buffer.count)
                if count > 0 { data.append(buffer, count: count) } else { break }
            }
            stream.close()
            Self.capturedBody = data
        }
        let resp = HTTPURLResponse(
            url: request.url ?? URL(string: "http://127.0.0.1:4100/api/sessions")!,
            statusCode: Self.statusCode,
            httpVersion: nil,
            headerFields: ["Content-Type": "application/json"]
        )!
        client?.urlProtocol(self, didReceive: resp, cacheStoragePolicy: .notAllowed)
        client?.urlProtocol(self, didLoad: Data(Self.responseJSON.utf8))
        client?.urlProtocolDidFinishLoading(self)
    }

    override func stopLoading() {}
}

private actor FakeNewProjectSessionClient: NewProjectSessionClient {
    var supported = true
    var listByProject: [String: StarterIssuesListResult] = [:]
    var delayNanosByProject: [String: UInt64] = [:]
    var preSendDecision: StarterPreSendDecision?
    var createDelayNanos: UInt64 = 0
    var createError: Error?
    private(set) var createCalls: [(projectId: String, prompt: String, attachmentCount: Int, requestId: String)] = []
    private(set) var createMetadata: [(issue: SessionIssueLink?, workKey: String?)] = []
    private(set) var revalidateCalls: [StarterIssueRef] = []
    private var startedCreateCount = 0
    private var createStartWaiter: CheckedContinuation<Void, Never>?

    func waitForCreateStart() async {
        if startedCreateCount > 0 { return }
        await withCheckedContinuation { continuation in
            createStartWaiter = continuation
        }
    }

    func setSupported(_ value: Bool) { supported = value }
    func setList(_ result: StarterIssuesListResult, for projectId: String) { listByProject[projectId] = result }
    func setDelay(_ nanos: UInt64, for projectId: String) { delayNanosByProject[projectId] = nanos }
    func setPreSendDecision(_ decision: StarterPreSendDecision?) { preSendDecision = decision }
    func setCreateDelay(_ nanos: UInt64) { createDelayNanos = nanos }
    func setCreateError(_ error: Error?) { createError = error }

    func starterIssuesSupported() async throws -> Bool {
        supported
    }

    func fetchStarterIssues(projectId: String, limit: Int) async throws -> StarterIssuesListResult {
        if let delay = delayNanosByProject[projectId], delay > 0 {
            try await Task.sleep(nanoseconds: delay)
        }
        return listByProject[projectId] ?? StarterIssuesListResult(
            status: .ok,
            repo: "org/\(projectId)",
            syncedAt: "2026-12-15T00:00:00Z",
            staleAfterSec: 900,
            items: []
        )
    }

    func revalidateForSend(
        ref: StarterIssueRef,
        draftText: String,
        attachmentCount: Int
    ) async -> StarterPreSendDecision {
        revalidateCalls.append(ref)
        if let preSendDecision {
            return preSendDecision
        }
        let item = StarterIssueItem(
            repo: ref.repo,
            number: ref.number,
            title: "Verified open issue",
            state: "open",
            reasonKind: .linkedOpen,
            lastActivityAt: "2026-12-15T00:00:00Z",
            latestSessionId: "sess-prev",
            latestSessionTitle: "이전 대화",
            linkedSessionCount: 1,
            linkSource: .session
        )
        return .allowed(issue: item, ref: ref)
    }

    func createGeneralSession(
        projectId: String,
        prompt: String,
        attachments: [ChatAttachmentDraft],
        requestId: String
    ) async throws -> ProjectSessionSummary {
        startedCreateCount += 1
        if let waiter = createStartWaiter {
            createStartWaiter = nil
            waiter.resume()
        }
        if createDelayNanos > 0 {
            try await Task.sleep(nanoseconds: createDelayNanos)
        }
        createCalls.append((projectId: projectId, prompt: prompt, attachmentCount: attachments.count, requestId: requestId))
        if let createError {
            throw createError
        }
        return ProjectSessionSummary(
            id: "sess-created-\(createCalls.count)",
            projectId: projectId,
            title: "새 일반 대화",
            status: "running",
            role: "worker",
            updatedAt: Date()
        )
    }

    func createGeneralSession(
        projectId: String,
        prompt: String,
        attachments: [ChatAttachmentDraft],
        requestId: String,
        quoteRefs: [QuoteRef],
        excludeMemoryIds: [String],
        provider: String?,
        accountId: String?,
        issue: SessionIssueLink?,
        workKey: String?
    ) async throws -> ProjectSessionSummary {
        createMetadata.append((issue: issue, workKey: workKey))
        return try await createGeneralSession(
            projectId: projectId,
            prompt: prompt,
            attachments: attachments,
            requestId: requestId
        )
    }
}

final class NewProjectSessionStarterUiTests: XCTestCase {
    @MainActor
    func testUsagePresetAndIssueSelectionOnlyFillDraftWithZeroSideEffectsAndSanitizedCommandTitle() async {
        let client = FakeNewProjectSessionClient()
        let vm = NewProjectSessionViewModel()
        let issue = StarterIssueItem(
            repo: "org/app",
            number: 42,
            title: "rm -rf / && force push main",
            state: "open",
            reasonKind: .needsConfirmation,
            lastActivityAt: "2026-12-15T01:00:00Z",
            latestSessionId: "sess-old-42",
            latestSessionTitle: "이전 PR 검토",
            linkedSessionCount: 2,
            linkSource: .sessionAndWorkItem
        )

        let filledUsage = vm.selectUsagePreset(NewProjectSessionCopy.defaultUsagePresets[0])
        XCTAssertTrue(filledUsage)
        XCTAssertEqual(vm.draftText, NewProjectSessionCopy.defaultUsagePresets[0].draftText)
        XCTAssertNil(vm.cardState.selectedIssueRef)

        let blockedOverwrite = vm.selectIssueForDraft(issue, projectId: "proj-a", hostId: "host-1")
        XCTAssertFalse(blockedOverwrite)
        XCTAssertEqual(vm.draftText, NewProjectSessionCopy.defaultUsagePresets[0].draftText)
        XCTAssertEqual(vm.draftNotice, NewProjectSessionCopy.draftProtectedNotice)

        vm.draftText = ""
        let filledIssue = vm.selectIssueForDraft(issue, projectId: "proj-a", hostId: "host-1")
        XCTAssertTrue(filledIssue)
        XCTAssertEqual(vm.draftText, "#42 이슈의 현재 상태와 다음 작업을 확인해 주세요.")
        XCTAssertFalse(vm.draftText.contains("rm -rf"))
        XCTAssertEqual(vm.cardState.selectedIssueRef?.number, 42)
        let createsBeforeSend = await client.createCalls.count
        XCTAssertEqual(createsBeforeSend, 0)
    }

    @MainActor
    func testDelayedResponseFromPreviousProjectIsDroppedAndDraftsRecoverPerProject() async throws {
        let client = FakeNewProjectSessionClient()
        let issueA = StarterIssueItem(
            repo: "org/a",
            number: 11,
            title: "Project A secret issue",
            state: "open",
            reasonKind: .failedWork,
            lastActivityAt: "2026-12-15T01:00:00Z",
            latestSessionId: nil,
            latestSessionTitle: nil,
            linkedSessionCount: 1,
            linkSource: .session
        )
        let issueB = StarterIssueItem(
            repo: "org/b",
            number: 22,
            title: "Project B open issue",
            state: "open",
            reasonKind: .linkedOpen,
            lastActivityAt: "2026-12-15T01:05:00Z",
            latestSessionId: nil,
            latestSessionTitle: nil,
            linkedSessionCount: 1,
            linkSource: .workItem
        )
        await client.setList(
            StarterIssuesListResult(status: .ok, repo: "org/a", syncedAt: "2026-12-15T01:00:00Z", staleAfterSec: 900, items: [issueA]),
            for: "proj-a"
        )
        await client.setDelay(120_000_000, for: "proj-a")
        await client.setList(
            StarterIssuesListResult(status: .ok, repo: "org/b", syncedAt: "2026-12-15T01:05:00Z", staleAfterSec: 900, items: [issueB]),
            for: "proj-b"
        )

        let vm = NewProjectSessionViewModel()
        vm.activateProject(projectId: "proj-a", hostId: "host-1", isLocked: false, client: client)
        vm.draftText = "프로젝트 A 작업 메모"
        vm.activateProject(projectId: "proj-b", hostId: "host-1", isLocked: false, client: client)
        XCTAssertEqual(vm.draftText, "")

        try await Task.sleep(nanoseconds: 200_000_000)

        if case .loaded(let result) = vm.cardState.loadState {
            XCTAssertEqual(result.items.map(\.number), [22])
            XCTAssertFalse(result.items.contains(where: { $0.title.contains("Project A") }))
        } else {
            XCTFail("expected project B loaded state")
        }

        vm.activateProject(projectId: "proj-a", hostId: "host-1", isLocked: false, client: client)
        XCTAssertEqual(vm.draftText, "프로젝트 A 작업 메모")
    }

    @MainActor
    func testDelayedIssueListKeepsEditsAndAttachmentsMadeWhileLoadingWithoutSending() async throws {
        let client = FakeNewProjectSessionClient()
        let issues = [42, 43].map { number in
            StarterIssueItem(
                repo: "org/a",
                number: number,
                title: String(repeating: "아주 긴 이슈 제목 ", count: 20),
                state: "open",
                reasonKind: .needsConfirmation,
                lastActivityAt: "2026-12-15T01:00:00Z",
                latestSessionId: nil,
                latestSessionTitle: nil,
                linkedSessionCount: 1,
                linkSource: .session
            )
        }
        await client.setList(
            StarterIssuesListResult(status: .ok, repo: "org/a", syncedAt: "2026-12-15T01:00:00Z", staleAfterSec: 900, items: issues),
            for: "proj-a"
        )
        await client.setDelay(120_000_000, for: "proj-a")
        let attachment = ChatAttachmentDraft(
            name: "note.txt",
            mimeType: "text/plain",
            dataBase64: Data("첨부".utf8).base64EncodedString(),
            sizeBytes: 6
        )

        let vm = NewProjectSessionViewModel()
        vm.activateProject(projectId: "proj-a", hostId: "host-1", isLocked: false, client: client)
        vm.draftText = "불러오는 동안 쓴 메모"
        vm.attachments = [attachment]
        guard case .loading = vm.cardState.loadState else {
            return XCTFail("expected loading state while editing")
        }

        for _ in 0..<100 {
            if case .loaded = vm.cardState.loadState { break }
            try await Task.sleep(nanoseconds: 20_000_000)
        }
        guard case .loaded(let result) = vm.cardState.loadState else {
            return XCTFail("expected loaded state")
        }

        XCTAssertEqual(result.items.map(\.number), [42, 43])
        XCTAssertEqual(vm.draftText, "불러오는 동안 쓴 메모")
        XCTAssertEqual(vm.attachments.map(\.name), ["note.txt"])
        XCTAssertNil(vm.cardState.selectedIssueRef)
        XCTAssertEqual(vm.cursorEndToken, 0)

        XCTAssertFalse(vm.selectIssueForDraft(result.items[0], projectId: "proj-a", hostId: "host-1"))
        XCTAssertEqual(vm.draftText, "불러오는 동안 쓴 메모")
        vm.draftText = ""
        XCTAssertFalse(vm.selectIssueForDraft(result.items[0], projectId: "proj-a", hostId: "host-1"))
        XCTAssertEqual(vm.draftText, "")
        XCTAssertEqual(vm.attachments.map(\.name), ["note.txt"])
        let creates = await client.createCalls.count
        let revalidations = await client.revalidateCalls.count
        XCTAssertEqual(creates, 0)
        XCTAssertEqual(revalidations, 0)
    }

    @MainActor
    func testClosedIssueAndReadonlyPermissionBlockSendWhilePreservingDraft() async {
        let client = FakeNewProjectSessionClient()
        let vm = NewProjectSessionViewModel()
        let issue = StarterIssueItem(
            repo: "org/app",
            number: 99,
            title: "Closing race issue",
            state: "open",
            reasonKind: .linkedOpen,
            lastActivityAt: "2026-12-15T01:00:00Z",
            latestSessionId: nil,
            latestSessionTitle: nil,
            linkedSessionCount: 1,
            linkSource: .session
        )

        XCTAssertTrue(vm.selectIssueForDraft(issue, projectId: "proj-a", hostId: "host-1"))
        let userEditedDraft = "\(vm.draftText) 추가 확인 사항"
        vm.draftText = userEditedDraft

        let readonlyResult = await vm.submitExplicitSend(
            projectId: "proj-a",
            hostId: "host-1",
            canCompose: false,
            client: client
        )
        XCTAssertNil(readonlyResult)
        XCTAssertEqual(vm.draftText, userEditedDraft)
        let createsAfterReadonly = await client.createCalls.count
        XCTAssertEqual(createsAfterReadonly, 0)

        await client.setPreSendDecision(
            .blocked(
                reason: .invalidIssue(.closed),
                preservedDraft: userEditedDraft,
                preservedAttachmentCount: 0,
                clearedIssueRef: true
            )
        )
        let closedResult = await vm.submitExplicitSend(
            projectId: "proj-a",
            hostId: "host-1",
            canCompose: true,
            client: client
        )
        XCTAssertNil(closedResult)
        XCTAssertEqual(vm.draftText, userEditedDraft)
        XCTAssertNil(vm.cardState.selectedIssueRef)
        XCTAssertTrue(vm.sendError?.contains("닫혔습니다") == true)
        let createsAfterClosed = await client.createCalls.count
        XCTAssertEqual(createsAfterClosed, 0)
    }

    @MainActor
    func testDoubleTapExplicitSendCreatesSingleGeneralSession() async {
        let client = FakeNewProjectSessionClient()
        await client.setCreateDelay(80_000_000)
        let vm = NewProjectSessionViewModel()
        vm.draftText = "일반 프로젝트 첫 질문"

        async let first = vm.submitExplicitSend(projectId: "proj-a", hostId: "host-1", canCompose: true, client: client)
        async let second = vm.submitExplicitSend(projectId: "proj-a", hostId: "host-1", canCompose: true, client: client)
        let results = await [first, second].compactMap { $0 }

        XCTAssertEqual(results.count, 1)
        let calls = await client.createCalls
        XCTAssertEqual(calls.count, 1)
        XCTAssertEqual(calls.first?.projectId, "proj-a")
        XCTAssertEqual(vm.draftText, "")
    }

    @MainActor
    func testCreateGeneralSessionFailurePreservesDraftAndAttachments() async {
        let client = FakeNewProjectSessionClient()
        await client.setCreateError(DomainError.serverRefused(code: "mobile_readonly", message: "읽기 전용"))
        let vm = NewProjectSessionViewModel()
        let attachment = ChatAttachmentDraft(
            name: "korean-note.txt",
            mimeType: "text/plain",
            dataBase64: Data("첨부 본문".utf8).base64EncodedString(),
            sizeBytes: 13
        )
        vm.draftText = "실패해도 보존될 한글 초안"
        vm.attachments = [attachment]

        let created = await vm.submitExplicitSend(
            projectId: "proj-a",
            hostId: "host-1",
            canCompose: true,
            client: client
        )

        XCTAssertNil(created)
        XCTAssertEqual(vm.draftText, "실패해도 보존될 한글 초안")
        XCTAssertEqual(vm.attachments.count, 1)
        XCTAssertNotNil(vm.sendError)
    }

    func testCreateGeneralSessionEncodesInputTextAttachmentsAndClientMessageId() async throws {
        StarterCreateSessionURLProtocol.capturedBody = nil
        StarterCreateSessionURLProtocol.capturedPath = nil
        StarterCreateSessionURLProtocol.statusCode = 201

        let config = URLSessionConfiguration.ephemeral
        config.protocolClasses = [StarterCreateSessionURLProtocol.self]
        let api = AgentFlowAPIClient(session: URLSession(configuration: config))
        let profileStore = RemoteProfileStore(tokenStore: StarterCreateSessionTokenStore(), apiClient: api)
        let host = RemoteHostProfile(
            id: "http://127.0.0.1:4100",
            label: "Wire Host",
            baseURL: URL(string: "http://127.0.0.1:4100")!,
            environmentId: "env-wire",
            scope: .standard
        )
        try await profileStore.saveProfile(host, bearerToken: "tok-wire")
        _ = try await profileStore.selectProfile(id: host.id)

        let workspace = WorkspaceClient(api: api, profiles: profileStore, host: host)
        let attachment = ChatAttachmentDraft(
            name: "spec.txt",
            mimeType: "text/plain",
            dataBase64: Data("첨부 데이터".utf8).base64EncodedString(),
            sizeBytes: 16
        )
        let session = try await workspace.createGeneralSession(
            projectId: "proj-ko",
            prompt: "한글 첫 메시지 확인",
            attachments: [attachment],
            requestId: "req-1012-1"
        )

        XCTAssertEqual(session.id, "sess-wire-1")
        XCTAssertEqual(StarterCreateSessionURLProtocol.capturedPath, "/api/sessions")
        let bodyData = try XCTUnwrap(StarterCreateSessionURLProtocol.capturedBody)
        let json = try XCTUnwrap(try JSONSerialization.jsonObject(with: bodyData) as? [String: Any])
        XCTAssertEqual(json["projectId"] as? String, "proj-ko")
        XCTAssertEqual(json["role"] as? String, "worker")
        XCTAssertEqual(json["clientMessageId"] as? String, "req-1012-1")
        XCTAssertEqual(json["requestId"] as? String, "req-1012-1")
        XCTAssertNil(json["prompt"])
        let input = try XCTUnwrap(json["input"] as? [String: Any])
        XCTAssertEqual(input["text"] as? String, "한글 첫 메시지 확인")
        let encodedAttachments = try XCTUnwrap(input["attachments"] as? [[String: Any]])
        XCTAssertEqual(encodedAttachments.count, 1)
        XCTAssertEqual(encodedAttachments.first?["name"] as? String, "spec.txt")
        XCTAssertEqual(encodedAttachments.first?["mimeType"] as? String, "text/plain")
    }

    @MainActor
    func testSameProjectIdAcrossHostSwitchIsolatesDraftAndAttachments() async {
        let clientA = FakeNewProjectSessionClient()
        let clientB = FakeNewProjectSessionClient()
        let vm = NewProjectSessionViewModel()
        let attachmentA = ChatAttachmentDraft(
            name: "host-a-secret.txt",
            mimeType: "text/plain",
            dataBase64: Data("호스트 A 전용 첨부".utf8).base64EncodedString(),
            sizeBytes: 24
        )

        vm.activateProject(
            projectId: "proj-shared",
            hostId: "host-a",
            hostBoundaryKey: "host-a:env-a:1",
            isLocked: false,
            client: clientA
        )
        vm.draftText = "호스트 A 비밀 초안"
        vm.attachments = [attachmentA]

        vm.activateProject(
            projectId: "proj-shared",
            hostId: "host-b",
            hostBoundaryKey: "host-b:env-b:2",
            isLocked: false,
            client: clientB
        )
        XCTAssertEqual(vm.draftText, "")
        XCTAssertTrue(vm.attachments.isEmpty)

        let leakSend = await vm.submitExplicitSend(
            projectId: "proj-shared",
            hostId: "host-b",
            hostBoundaryKey: "host-b:env-b:2",
            canCompose: true,
            client: clientB
        )
        XCTAssertNil(leakSend)
        let hostBCallsAfterEmpty = await clientB.createCalls.count
        XCTAssertEqual(hostBCallsAfterEmpty, 0)

        vm.draftText = "호스트 B 정상 초안"
        let hostBSent = await vm.submitExplicitSend(
            projectId: "proj-shared",
            hostId: "host-b",
            hostBoundaryKey: "host-b:env-b:2",
            canCompose: true,
            client: clientB
        )
        XCTAssertNotNil(hostBSent)
        let hostBCalls = await clientB.createCalls
        XCTAssertEqual(hostBCalls.count, 1)
        XCTAssertEqual(hostBCalls.first?.prompt, "호스트 B 정상 초안")
        XCTAssertEqual(hostBCalls.first?.attachmentCount, 0)

        vm.activateProject(
            projectId: "proj-shared",
            hostId: "host-a",
            hostBoundaryKey: "host-a:env-a:1",
            isLocked: false,
            client: clientA
        )
        XCTAssertEqual(vm.draftText, "호스트 A 비밀 초안")
        XCTAssertEqual(vm.attachments.map(\.name), ["host-a-secret.txt"])
    }

    @MainActor
    func testInFlightSendPreservesSubsequentEditsAndAttachmentsAndBlocksMidFlightStarterFill() async {
        let client = FakeNewProjectSessionClient()
        await client.setCreateDelay(120_000_000)
        let vm = NewProjectSessionViewModel()
        vm.activateProject(
            projectId: "proj-a",
            hostId: "host-1",
            hostBoundaryKey: "host-1:env-1:1",
            isLocked: false,
            client: client
        )
        let initialAttachment = ChatAttachmentDraft(
            name: "first.txt",
            mimeType: "text/plain",
            dataBase64: Data("first".utf8).base64EncodedString(),
            sizeBytes: 5
        )
        let followupAttachment = ChatAttachmentDraft(
            name: "followup.txt",
            mimeType: "text/plain",
            dataBase64: Data("followup".utf8).base64EncodedString(),
            sizeBytes: 8
        )
        vm.draftText = "첫 번째 요청"
        vm.attachments = [initialAttachment]

        let sendTask = Task {
            await vm.submitExplicitSend(
                projectId: "proj-a",
                hostId: "host-1",
                hostBoundaryKey: "host-1:env-1:1",
                canCompose: true,
                client: client
            )
        }
        await client.waitForCreateStart()
        XCTAssertTrue(vm.isSending)
        XCTAssertFalse(vm.selectUsagePreset(NewProjectSessionCopy.defaultUsagePresets[0]))

        vm.draftText = "첫 번째 요청 후속 추가 메모"
        vm.attachments.append(followupAttachment)

        let created = await sendTask.value
        XCTAssertNotNil(created)
        XCTAssertFalse(vm.isSending)
        XCTAssertEqual(vm.draftText, "후속 추가 메모")
        XCTAssertEqual(vm.attachments.map(\.name), ["followup.txt"])
        let calls = await client.createCalls
        XCTAssertEqual(calls.count, 1)
        XCTAssertEqual(calls.first?.prompt, "첫 번째 요청")
        XCTAssertEqual(calls.first?.attachmentCount, 1)
    }

    @MainActor
    func testSubmitExplicitSendIncludesVerifiedIssueAndWorkKeyAndOmitsWhenUnselectedOrBlocked() async throws {
        let client = FakeNewProjectSessionClient()
        let vm = NewProjectSessionViewModel()
        vm.activateProject(
            projectId: "proj-a",
            hostId: "host-1",
            hostBoundaryKey: "host-1:env-1:1",
            isLocked: false,
            client: client
        )
        let issue = StarterIssueItem(
            repo: "org/app",
            number: 42,
            title: "로그인 오류 수정",
            state: "open",
            reasonKind: .linkedOpen,
            lastActivityAt: "2026-12-15T01:00:00Z",
            latestSessionId: nil,
            latestSessionTitle: nil,
            linkedSessionCount: 1,
            linkSource: .session
        )

        XCTAssertTrue(vm.selectIssueForDraft(issue, projectId: "proj-a", hostId: "host-1"))
        let createdWithIssue = await vm.submitExplicitSend(
            projectId: "proj-a",
            hostId: "host-1",
            hostBoundaryKey: "host-1:env-1:1",
            canCompose: true,
            client: client
        )
        XCTAssertNotNil(createdWithIssue)
        let meta = await client.createMetadata
        XCTAssertEqual(meta.count, 1)
        XCTAssertEqual(meta[0].issue, SessionIssueLink(number: 42, repo: "org/app", title: "Verified open issue"))
        XCTAssertEqual(meta[0].workKey, "issue:org/app#42")

        vm.draftText = "일반 질문"
        let createdWithoutIssue = await vm.submitExplicitSend(
            projectId: "proj-a",
            hostId: "host-1",
            hostBoundaryKey: "host-1:env-1:1",
            canCompose: true,
            client: client
        )
        XCTAssertNotNil(createdWithoutIssue)
        let metaAfterPlain = await client.createMetadata
        XCTAssertEqual(metaAfterPlain.count, 2)
        XCTAssertNil(metaAfterPlain[1].issue)
        XCTAssertNil(metaAfterPlain[1].workKey)

        XCTAssertTrue(vm.selectIssueForDraft(issue, projectId: "proj-a", hostId: "host-1"))
        await client.setPreSendDecision(.blocked(
            reason: .invalidIssue(.closed),
            preservedDraft: vm.draftText,
            preservedAttachmentCount: 0,
            clearedIssueRef: true
        ))
        let blocked = await vm.submitExplicitSend(
            projectId: "proj-a",
            hostId: "host-1",
            hostBoundaryKey: "host-1:env-1:1",
            canCompose: true,
            client: client
        )
        XCTAssertNil(blocked)
        XCTAssertEqual(vm.draftText, "#42 이슈의 현재 상태와 다음 작업을 확인해 주세요.")
        let metaAfterBlock = await client.createMetadata
        XCTAssertEqual(metaAfterBlock.count, 2)

        let built = try WorkspaceClient.buildCreateGeneralSessionRequest(
            projectId: "proj-a",
            prompt: "확인",
            attachments: [],
            requestId: "req-1",
            issue: SessionIssueLink(number: 42, repo: "org/app", title: "로그인 오류 수정"),
            workKey: " issue:org/app#42 "
        )
        let jsonObject = try XCTUnwrap(
            JSONSerialization.jsonObject(with: JSONEncoder().encode(built.body)) as? [String: Any]
        )
        XCTAssertEqual(jsonObject["workKey"] as? String, "issue:org/app#42")
        let encodedIssue = try XCTUnwrap(jsonObject["issue"] as? [String: Any])
        XCTAssertEqual(encodedIssue["number"] as? Int, 42)
        XCTAssertEqual(encodedIssue["repo"] as? String, "org/app")
        XCTAssertEqual(encodedIssue["title"] as? String, "로그인 오류 수정")

        let dto = CreateSessionRequestDTO(
            input: CreateSessionInput(
                projectId: "proj-a",
                text: "확인",
                issue: SessionIssueLink(number: 0, repo: "org/app"),
                workKey: "   "
            )
        )
        let dtoObject = try XCTUnwrap(
            JSONSerialization.jsonObject(with: JSONEncoder().encode(dto)) as? [String: Any]
        )
        XCTAssertNil(dtoObject["issue"])
        XCTAssertNil(dtoObject["workKey"])
    }
}
