import AgentFlowDomain
import Foundation
import SwiftUI
import XCTest
@testable import AgentFlowData
@testable import AgentFlowDesignSystem
@testable import AgentFlowFeatures
#if os(macOS)
import AppKit
#endif

private struct BotTestNoopSigner: BiometricSigner {
    var isHardwareSecureEnclaveAvailable: Bool { false }
    func existingPublicKey() -> String? { nil }
    func createKeyIfNeeded() throws -> String { "stub-key" }
    func sign(payload: String, reason: String) async -> Result<String, DomainError> { .success("stub-sig") }
}

private final class BotTestTokenStore: SecureTokenStore, @unchecked Sendable {
    private let lock = NSLock()
    private var tokens: [String: String] = [:]

    func saveToken(_ token: String, forKey key: String) throws {
        lock.lock()
        defer { lock.unlock() }
        tokens[key] = token
    }

    func loadToken(forKey key: String) -> String? {
        lock.lock()
        defer { lock.unlock() }
        return tokens[key]
    }

    func deleteToken(forKey key: String) {
        lock.lock()
        defer { lock.unlock() }
        tokens.removeValue(forKey: key)
    }
}

private struct RecordedBotHttpRequest: Sendable {
    let method: String
    let path: String
    let query: String?
    let bodyString: String?
    let cachePolicy: URLRequest.CachePolicy
}

private final class BotTestURLProtocol: URLProtocol, @unchecked Sendable {
    private static let lock = NSLock()
    nonisolated(unsafe) private static var handler: ((URLRequest) throws -> (HTTPURLResponse, Data))?

    static func configure(_ next: @escaping (URLRequest) throws -> (HTTPURLResponse, Data)) {
        lock.lock()
        defer { lock.unlock() }
        handler = next
    }

    static func reset() {
        lock.lock()
        defer { lock.unlock() }
        handler = nil
    }

    override class func canInit(with request: URLRequest) -> Bool { true }
    override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }

    override func startLoading() {
        Self.lock.lock()
        let active = Self.handler
        Self.lock.unlock()

        guard let active else {
            client?.urlProtocol(self, didFailWithError: DomainError.networkFailure("BotTestURLProtocol not configured"))
            return
        }
        do {
            let (response, data) = try active(request)
            client?.urlProtocol(self, didReceive: response, cacheStoragePolicy: .notAllowed)
            client?.urlProtocol(self, didLoad: data)
            client?.urlProtocolDidFinishLoading(self)
        } catch {
            client?.urlProtocol(self, didFailWithError: error)
        }
    }

    override func stopLoading() {}
}

private final class BotHttpStubRecorder: @unchecked Sendable {
    private let lock = NSLock()
    private var requests: [RecordedBotHttpRequest] = []
    private var routes: [String: (RecordedBotHttpRequest) -> (Int, Data)] = [:]

    func setRoute(method: String, path: String, status: Int, json: String) {
        let data = Data(json.utf8)
        lock.lock()
        defer { lock.unlock() }
        routes["\(method.uppercased()) \(path)"] = { _ in (status, data) }
    }

    func recordedRequests() -> [RecordedBotHttpRequest] {
        lock.lock()
        defer { lock.unlock() }
        return requests
    }

    func handle(_ request: URLRequest) throws -> (HTTPURLResponse, Data) {
        let method = (request.httpMethod ?? "GET").uppercased()
        let url = request.url ?? URL(string: "http://127.0.0.1:8787/")!
        let path = url.path
        let query = url.query
        let bodyData = Self.readBody(from: request)
        let bodyString = bodyData.flatMap { String(data: $0, encoding: .utf8) }
        let recorded = RecordedBotHttpRequest(
            method: method,
            path: path,
            query: query,
            bodyString: bodyString,
            cachePolicy: request.cachePolicy
        )

        lock.lock()
        requests.append(recorded)
        let route = routes["\(method) \(path)"]
        lock.unlock()

        let (status, data) = route?(recorded) ?? (404, Data(#"{"error":{"code":"not_found","message":"unmatched route"}}"#.utf8))
        let response = HTTPURLResponse(
            url: url,
            statusCode: status,
            httpVersion: "HTTP/1.1",
            headerFields: ["Content-Type": "application/json"]
        )!
        return (response, data)
    }

    private static func readBody(from request: URLRequest) -> Data? {
        if let body = request.httpBody {
            return body
        }
        guard let stream = request.httpBodyStream else { return nil }
        stream.open()
        defer { stream.close() }
        var out = Data()
        let bufferSize = 4096
        let buffer = UnsafeMutablePointer<UInt8>.allocate(capacity: bufferSize)
        defer { buffer.deallocate() }
        while stream.hasBytesAvailable {
            let count = stream.read(buffer, maxLength: bufferSize)
            if count <= 0 { break }
            out.append(buffer, count: count)
        }
        return out
    }
}

private actor UnauthorizedRecallClientStub: ConversationRecallClientProtocol {
    func loadCapabilities() async throws -> ConversationRecallCapabilities { throw DomainError.unauthorized }
    func searchOwnerTranscripts(
        query: String,
        projectId: String?,
        sessionId: String?,
        role: String?,
        includeArchived: Bool,
        limit: Int,
        cursor: String?
    ) async throws -> OwnerTranscriptSearchResponse { throw DomainError.unauthorized }
    func fetchItemSource(sessionId: String, itemId: String) async throws -> OwnerItemSource { throw DomainError.unauthorized }
    func listMemories(projectId: String?, excludeMemoryIds: [String]) async throws -> RecallMemoryListResponse { throw DomainError.unauthorized }
    func getMemory(memoryId: String) async throws -> RecallMemoryResponse { throw DomainError.unauthorized }
    func approveMemory(_ request: ApproveRecallMemoryRequest) async throws -> ApproveRecallMemoryResponse { throw DomainError.unauthorized }
    func revokeMemory(memoryId: String) async throws -> RevokeRecallMemoryResponse { throw DomainError.unauthorized }
    func listAudit(limit: Int) async throws -> RecallAuditListResponse { throw DomainError.unauthorized }
}

private actor FakeBotDashboardMemoryClient: BotDashboardMemoryClientProtocol {
    var dashboardResult: Result<BotDashboardSnapshot, Error> = .success(BotDashboardSnapshot(botId: "bot-1"))
    var toneResult: Result<BotToneFile?, Error> = .success(nil)
    var pagesResult: Result<[BotPageSummary], Error> = .success([])
    var pageBundleResult: Result<BotPageBundleResponse, Error> = .failure(
        DomainError.serverRefused(code: "page_revoked", message: "revoked")
    )
    var notesResult: Result<[BotMemoryNote], Error> = .success([])
    var packResult: Result<BotMemoryPackSnapshot, Error> = .success(BotMemoryPackSnapshot(botId: "bot-1"))
    var starterDraftResult: Result<BotDashboardStarterDraftResult, Error> = .success(
        BotDashboardStarterDraftResult(draft: "초안", mode: "insert", preservedExistingDraft: false)
    )
    var confirmResult: Result<BotDashboardConfirmOutcome, Error> = .success(
        BotDashboardConfirmOutcome(botId: "bot-1", confirmedVersion: 1)
    )
    var delayNanos: UInt64 = 0
    var memoryDelayNanos: UInt64 = 0
    private(set) var confirmRequestIds: [String] = []
    private(set) var previewMilestones: [[BotDashboardMilestone]] = []
    private(set) var deletedBotIds: [String] = []
    private(set) var revokedBotIds: [String] = []
    private(set) var revokedPageIds: [String] = []
    private(set) var writeCallCount = 0
    private(set) var sentDecisions: [[BotDashboardDecisionItem]] = []
    private(set) var sentVersions: [String?] = []
    private var decisionsRefusal: Error?
    private var afterRefusal: Result<BotDashboardSnapshot, Error>?
    private var onRead: (@Sendable () async -> Void)?

    func refuseDecisions(_ error: Error?, then next: Result<BotDashboardSnapshot, Error>? = nil) {
        decisionsRefusal = error
        afterRefusal = next
    }

    func setOnRead(_ next: (@Sendable () async -> Void)?) { onRead = next }
    func setDelay(_ nanos: UInt64) { delayNanos = nanos }
    func setMemoryDelay(_ nanos: UInt64) { memoryDelayNanos = nanos }
    func setDashboard(_ next: Result<BotDashboardSnapshot, Error>) { dashboardResult = next }
    func setTone(_ next: Result<BotToneFile?, Error>) { toneResult = next }
    func setPages(_ next: Result<[BotPageSummary], Error>) { pagesResult = next }
    func setPageBundle(_ next: Result<BotPageBundleResponse, Error>) { pageBundleResult = next }
    func setNotes(_ next: Result<[BotMemoryNote], Error>) { notesResult = next }
    func setPack(_ next: Result<BotMemoryPackSnapshot, Error>) { packResult = next }
    func setConfirmResult(_ next: Result<BotDashboardConfirmOutcome, Error>) { confirmResult = next }

    func fetchDashboard(botId: String) async throws -> BotDashboardSnapshot {
        if delayNanos > 0 { try await Task.sleep(nanoseconds: delayNanos) }
        await onRead?()
        return try dashboardResult.get()
    }

    func applyStarterDraft(
        botId: String,
        questionId: String?,
        prompt: String?,
        currentDraft: String,
        mode: BotDashboardDraftMode,
        explicitReplace: Bool
    ) async throws -> BotDashboardStarterDraftResult {
        writeCallCount += 1
        return try starterDraftResult.get()
    }

    func previewDashboard(botId: String, goal: String, milestones: [BotDashboardMilestone]) async throws -> BotDashboardPreview {
        writeCallCount += 1
        previewMilestones.append(milestones)
        return BotDashboardPreview(previewSha256: "sha-preview-1", goal: goal, milestones: milestones)
    }

    func confirmDashboard(botId: String, input: BotDashboardConfirmInput) async throws -> BotDashboardConfirmOutcome {
        writeCallCount += 1
        confirmRequestIds.append(input.requestId)
        return try confirmResult.get()
    }

    func updateDecisions(
        botId: String, items: [BotDashboardDecisionItem], expectedVersion: String?
    ) async throws -> [BotDashboardDecisionItem] {
        writeCallCount += 1
        sentDecisions.append(items)
        sentVersions.append(expectedVersion)
        if let decisionsRefusal {
            if let afterRefusal { dashboardResult = afterRefusal }
            throw decisionsRefusal
        }
        if let current = try? dashboardResult.get() {
            dashboardResult = .success(BotDashboardSnapshot(
                botId: botId, state: current.state, confirmedVersion: current.confirmedVersion, decisionItems: items
            ))
        }
        return items
    }

    func deleteDashboard(botId: String) async throws -> BotDashboardSnapshot {
        writeCallCount += 1
        deletedBotIds.append(botId)
        return BotDashboardSnapshot(botId: botId, state: .deleted, confirmedVersion: 1, canRestore: true)
    }

    func restoreDashboard(botId: String) async throws -> BotDashboardSnapshot {
        writeCallCount += 1
        return BotDashboardSnapshot(botId: botId, state: .confirmed, confirmedVersion: 1, canRestore: false)
    }

    func revokeDashboard(botId: String) async throws {
        writeCallCount += 1
        revokedBotIds.append(botId)
    }

    func fetchTone(botId: String) async throws -> BotToneFile? {
        try toneResult.get()
    }

    func listPages(botId: String) async throws -> [BotPageSummary] {
        try pagesResult.get()
    }

    func fetchPageBundle(botId: String, pageId: String) async throws -> BotPageBundleResponse {
        try pageBundleResult.get()
    }

    func revokePage(botId: String, pageId: String) async throws {
        writeCallCount += 1
        revokedPageIds.append(pageId)
    }

    func listMemoryNotes(botId: String, includeInactive: Bool) async throws -> [BotMemoryNote] {
        if memoryDelayNanos > 0 { try await Task.sleep(nanoseconds: memoryDelayNanos) }
        return try notesResult.get()
    }

    func fetchMemoryPack(botId: String, scopeRef: String?) async throws -> BotMemoryPackSnapshot {
        try packResult.get()
    }

    func createMemoryNote(botId: String, input: BotMemoryCreateInput) async throws -> BotMemoryNote {
        writeCallCount += 1
        return BotMemoryNote(botId: botId, noteId: "note-new", title: input.title, body: input.body, scopeRef: input.scopeRef)
    }

    func updateMemoryNote(botId: String, noteId: String, input: BotMemoryUpdateInput) async throws -> BotMemoryNote {
        writeCallCount += 1
        return BotMemoryNote(botId: botId, noteId: noteId, rev: input.expectedRev + 1, title: input.title, body: input.body)
    }

    func approveMemoryProposal(botId: String, noteId: String, input: BotMemoryApproveInput) async throws -> BotMemoryNote {
        writeCallCount += 1
        return BotMemoryNote(botId: botId, noteId: noteId, rev: input.expectedRev + 1, title: "Approved", body: "Body", provenance: .verified, status: .active)
    }

    func forgetMemoryNote(botId: String, noteId: String, expectedRev: Int) async throws {
        writeCallCount += 1
    }
}

private actor FakeCompactionRepository: SessionCompactionPolicyRepository {
    private(set) var policyCalls: [(String, SessionCompactionUpdateMode, Int?)] = []
    private(set) var compactCalls: [String] = []
    var forcedError: Error?

    func setForcedError(_ error: Error?) { forcedError = error }

    func updateCompactionPolicy(
        for scope: ComposerUsageScope,
        mode: SessionCompactionUpdateMode,
        thresholdPercent: Int?
    ) async throws {
        policyCalls.append((scope.sessionID, mode, thresholdPercent))
        if let forcedError { throw forcedError }
    }

    func compactSessionNow(for scope: ComposerUsageScope) async throws {
        compactCalls.append(scope.sessionID)
        if let forcedError { throw forcedError }
    }
}

#if os(macOS)
@MainActor
private func decisionDashboardTexts(_ view: some View) -> [String] {
    let setter = NSSelectorFromString("accessibilitySetValue:forAttribute:")
    let tree = "AXEnhancedUserInterface" as NSString
    NSApplication.shared.perform(setter, with: NSNumber(value: true), with: tree)
    let window = NSWindow(
        contentRect: NSRect(x: 0, y: 0, width: 390, height: 1600), styleMask: [.titled], backing: .buffered, defer: false
    )
    window.isReleasedWhenClosed = false
    window.contentView = NSHostingView(rootView: view)
    defer {
        window.close()
        NSApplication.shared.perform(setter, with: NSNumber(value: false), with: tree)
    }
    window.contentView?.layoutSubtreeIfNeeded()
    RunLoop.main.run(until: Date().addingTimeInterval(0.1))
    var texts: [String] = []
    var queue: [Any] = [window]
    while !queue.isEmpty {
        let next = queue.removeFirst()
        if let object = next as? NSObject {
            texts += ["accessibilityLabel", "accessibilityValue"].compactMap { key in
                object.responds(to: NSSelectorFromString(key)) ? object.value(forKey: key) as? String : nil
            }
        }
        queue += (next as AnyObject).accessibilityChildren?() ?? []
    }
    return texts
}
#endif

final class BotDashboardMemoryAndContextTests: XCTestCase {
    override func tearDown() {
        BotTestURLProtocol.reset()
        super.tearDown()
    }

    private func makeProfile(
        id: String = "host-a",
        baseURL: String = "http://127.0.0.1:8787",
        scope: MobileScope = .standard,
        envId: String = "env-a"
    ) -> RemoteHostProfile {
        RemoteHostProfile(
            id: id,
            label: id,
            baseURL: URL(string: baseURL)!,
            environmentId: envId,
            scope: scope
        )
    }

    private func makeSessionAndClient(
        recorder: BotHttpStubRecorder
    ) -> (AgentFlowAPIClient, RemoteProfileStore) {
        BotTestURLProtocol.configure { try recorder.handle($0) }
        let config = URLSessionConfiguration.ephemeral
        config.protocolClasses = [BotTestURLProtocol.self]
        let session = URLSession(configuration: config)
        let api = AgentFlowAPIClient(session: session)
        let store = RemoteProfileStore(
            tokenStore: BotTestTokenStore(),
            apiClient: api
        )
        return (api, store)
    }

    @MainActor
    private func decisionScreen(
        _ items: [BotDashboardDecisionItem]
    ) async -> (vm: BotDashboardMemoryViewModel, client: FakeBotDashboardMemoryClient) {
        let client = FakeBotDashboardMemoryClient()
        await client.setDashboard(.success(decisionBoard(items)))
        let vm = BotDashboardMemoryViewModel()
        await vm.loadAll(
            botId: "bot-1", hostId: "desk", authContextKey: "desk:rw",
            canMutate: true, mutationDisabledReason: nil, client: client
        )
        return (vm, client)
    }

    private func decisionBoard(_ items: [BotDashboardDecisionItem], version: String? = nil) -> BotDashboardSnapshot {
        BotDashboardSnapshot(
            botId: "bot-1", state: .confirmed, confirmedVersion: 1, decisionItems: items, decisionsVersion: version
        )
    }

    private var decisionsConflict: DomainError {
        .serverRefused(code: "dashboard_decisions_conflict", message: "Dashboard decisions changed since they were read")
    }

    @MainActor
    func testDecidingSendsTheVersionReadJustBefore() async {
        let shown = BotDashboardDecisionItem(itemId: "d1", title: "배포 여부")
        let (vm, client) = await decisionScreen([shown])
        await client.setDashboard(.success(decisionBoard([shown], version: "v-latest")))

        let saved = await vm.updateDecisionStatus(item: shown, to: .resolved, client: client)

        XCTAssertTrue(saved)
        let versions = await client.sentVersions
        XCTAssertEqual(versions, ["v-latest"])
    }

    @MainActor
    func testTheVersionDecodedFromTheReadIsSentAndAConflictIsShown() async throws {
        for provider in ["claude", "codex", "agy", "local-llm"] {
            let json = #"""
            {"botId":"bot-1","state":"confirmed","provider":"\#(provider)","confirmedVersion":1,"decisionsVersion":"v-\#(provider)",
             "decisionItems":[{"itemId":"d1","title":"배포 여부","status":"open","evidenceLinks":[]}]}
            """#
            let read = try JSONDecoder().decode(BotDashboardSnapshot.self, from: Data(json.utf8))
            let shown = try XCTUnwrap(read.decisionItems.first)
            let (vm, client) = await decisionScreen([shown])
            await client.setDashboard(.success(read))
            await client.refuseDecisions(decisionsConflict)

            let saved = await vm.updateDecisionStatus(item: shown, to: .resolved, client: client)

            XCTAssertFalse(saved, provider)
            XCTAssertEqual(vm.mutationError, BotDecisionConflict.shownAgain, provider)
            let versions = await client.sentVersions
            XCTAssertEqual(versions, ["v-\(provider)"])
        }
    }

    @MainActor
    func testAListChangedBetweenReadingAndSavingIsShownAgainAndNotSentTwice() async {
        let shown = BotDashboardDecisionItem(itemId: "d1", title: "배포 여부")
        let added = BotDashboardDecisionItem(itemId: "d2", title: "그 순간 더해진 항목")
        let (vm, client) = await decisionScreen([shown])
        await client.setDashboard(.success(decisionBoard([shown], version: "v1")))
        await client.refuseDecisions(decisionsConflict, then: .success(decisionBoard([shown, added], version: "v2")))

        let saved = await vm.updateDecisionStatus(item: shown, to: .resolved, client: client)

        XCTAssertFalse(saved)
        XCTAssertFalse(vm.isMutating)
        XCTAssertNil(vm.actionNotice)
        XCTAssertEqual(vm.mutationError, "그 사이 다른 곳에서 목록이 바뀌어 저장하지 않았어요. 새 목록을 보고 다시 눌러 주세요.")
        XCTAssertEqual(vm.dashboard?.decisionItems, [shown, added])
        await client.refuseDecisions(nil)
        let again = await vm.updateDecisionStatus(item: shown, to: .resolved, client: client)
        XCTAssertTrue(again)
        let versions = await client.sentVersions
        XCTAssertEqual(versions, ["v1", "v2"])
        XCTAssertEqual(vm.dashboard?.decisionItems.map(\.status), [.resolved, .open])
    }

    @MainActor
    func testAConflictWhoseNewListCannotBeReadKeepsTheShownList() async {
        let shown = BotDashboardDecisionItem(itemId: "d1", title: "배포 여부")
        let (vm, client) = await decisionScreen([shown])
        await client.refuseDecisions(decisionsConflict, then: .failure(DomainError.networkFailure("offline")))

        let saved = await vm.updateDecisionStatus(item: shown, to: .resolved, client: client)

        XCTAssertFalse(saved)
        XCTAssertEqual(
            vm.mutationError,
            "그 사이 다른 곳에서 목록이 바뀌어 저장하지 않았어요. 새 목록을 불러오지 못했으니 새로 고친 뒤 다시 눌러 주세요."
        )
        XCTAssertEqual(vm.dashboard?.decisionItems, [shown])
    }

    @MainActor
    func testAConflictWhoseNewListIsRefusedKeepsWhy() async {
        let shown = BotDashboardDecisionItem(itemId: "d1", title: "배포 여부")
        let expired = "기기 권한이 철회되었거나 만료되었습니다. 다시 연결한 뒤 확인하세요."
        let refused = "보기 전용 연결 또는 권한 부족으로 변경이 거절되었습니다."
        let cases: [(DomainError, String, Int)] = [
            (.unauthorized, expired, 1),
            (.serverRefused(code: "forbidden", message: "Forbidden"), refused, 0),
            (.serverRefused(code: "mobile_readonly", message: "Read-only"), refused, 0)
        ]
        for (failure, reason, expectedLoginChecks) in cases {
            let (vm, client) = await decisionScreen([shown])
            await client.refuseDecisions(decisionsConflict, then: .failure(failure))
            var loginChecks = 0

            let saved = await vm.updateDecisionStatus(
                item: shown, to: .resolved, client: client, onUnauthorized: { loginChecks += 1 }
            )

            XCTAssertFalse(saved)
            XCTAssertEqual(vm.mutationError, reason)
            XCTAssertEqual(loginChecks, expectedLoginChecks)
            XCTAssertEqual(vm.dashboard?.decisionItems, [shown])
        }
    }

    @MainActor
    func testAConflictWhoseNewListIsLostOnTheWayAsksToRefresh() async {
        let shown = BotDashboardDecisionItem(itemId: "d1", title: "배포 여부")
        let failures: [DomainError] = [
            .transportFailure(.timedOut, "timeout"),
            .networkFailure("HTTP 502"),
            .serverRefused(code: "database_error", message: "database is locked"),
            .serverRefused(code: "internal_error", message: "internal"),
            .serverRefused(code: "http_503", message: "unavailable")
        ]
        for failure in failures {
            let (vm, client) = await decisionScreen([shown])
            await client.refuseDecisions(decisionsConflict, then: .failure(failure))

            let saved = await vm.updateDecisionStatus(item: shown, to: .resolved, client: client)

            XCTAssertFalse(saved)
            XCTAssertEqual(vm.mutationError, BotDecisionConflict.notReadAgain, "\(failure)")
        }
    }

    #if os(macOS)
    @MainActor
    func testBothConflictNoticesAreOnTheDashboardWithTheList() async {
        let shown = BotDashboardDecisionItem(itemId: "d1", title: "배포 여부")
        let added = BotDashboardDecisionItem(itemId: "d2", title: "그 순간 더해진 항목")
        let cases: [(Result<BotDashboardSnapshot, Error>, String, String)] = [
            (.success(decisionBoard([shown, added])),
             "그 사이 다른 곳에서 목록이 바뀌어 저장하지 않았어요. 새 목록을 보고 다시 눌러 주세요.", added.title),
            (.failure(DomainError.networkFailure("offline")),
             "그 사이 다른 곳에서 목록이 바뀌어 저장하지 않았어요. 새 목록을 불러오지 못했으니 새로 고친 뒤 다시 눌러 주세요.", shown.title)
        ]
        for (next, notice, listed) in cases {
            let (vm, client) = await decisionScreen([shown])
            await client.refuseDecisions(decisionsConflict, then: next)
            await vm.updateDecisionStatus(item: shown, to: .resolved, client: client)

            let texts = decisionDashboardTexts(BotDashboardSectionView(
                botId: "bot-1", botName: "결정 봇", hostId: "desk", authContextKey: "desk:rw",
                canMutate: true, mutationDisabledReason: nil, currentDraft: "", viewModel: vm, client: client,
                onApplyDraft: { _ in }, onNavigateEvidence: { _ in }, onOpenWorkspaceTab: { _, _ in }
            ))

            XCTAssertTrue(texts.contains(notice), "\(texts)")
            XCTAssertTrue(texts.contains(listed), "\(texts)")
        }
    }
    #endif

    @MainActor
    func testDecidingKeepsItemsAddedWhileTheScreenWasOpen() async {
        let shown = BotDashboardDecisionItem(itemId: "d1", title: "배포 여부", reason: "소유자 확인")
        let added = BotDashboardDecisionItem(itemId: "d2", title: "그 사이 더해진 항목")
        let (vm, client) = await decisionScreen([shown])
        await client.setDashboard(.success(decisionBoard([shown, added])))

        let saved = await vm.updateDecisionStatus(item: shown, to: .resolved, client: client)

        XCTAssertTrue(saved)
        let expected = [BotDashboardDecisionItem(itemId: "d1", title: "배포 여부", reason: "소유자 확인", status: .resolved), added]
        let sent = await client.sentDecisions
        XCTAssertEqual(sent, [expected])
        XCTAssertEqual(vm.dashboard?.decisionItems, expected)
    }

    @MainActor
    func testDecidingAnItemThatChangedMeanwhileOnlyShowsTheNewList() async {
        let shown = BotDashboardDecisionItem(itemId: "d1", title: "배포 여부", reason: "소유자 확인")
        let cases = [
            (BotDashboardDecisionItem(itemId: "d1", title: "배포 여부", reason: "소유자 확인", status: .dismissed),
             "그 사이 정해졌거나 상태가 바뀐 항목이에요. 목록을 새로 불러왔어요."),
            (BotDashboardDecisionItem(itemId: "d1", title: "배포 시각", reason: "소유자 확인"),
             "그 사이 내용이 바뀐 항목이에요. 새 내용을 보고 다시 눌러 주세요."),
            (BotDashboardDecisionItem(
                itemId: "d1", title: "배포 여부", reason: "소유자 확인",
                evidenceLinks: [BotDashboardEvidenceLink(kind: .botPage, targetId: "pg-1", label: "리포트", verified: true)]
            ), "그 사이 내용이 바뀐 항목이에요. 새 내용을 보고 다시 눌러 주세요.")
        ]
        for (latest, message) in cases {
            let (vm, client) = await decisionScreen([shown])
            await client.setDashboard(.success(decisionBoard([latest])))

            let saved = await vm.updateDecisionStatus(item: shown, to: .resolved, client: client)

            XCTAssertFalse(saved)
            XCTAssertEqual(vm.mutationError, message)
            XCTAssertEqual(vm.dashboard?.decisionItems, [latest])
            let writes = await client.writeCallCount
            XCTAssertEqual(writes, 0)
        }
    }

    @MainActor
    func testDecidingStopsWhenWritingIsTurnedOffWhileTheLatestListIsRead() async {
        let shown = BotDashboardDecisionItem(itemId: "d1", title: "배포 여부")
        let (vm, client) = await decisionScreen([shown])
        await client.setOnRead { await vm.updateMutationEligibility(canMutate: false, mutationDisabledReason: "전체 정지 중이에요.") }

        let saved = await vm.updateDecisionStatus(item: shown, to: .resolved, client: client)

        XCTAssertFalse(saved)
        XCTAssertEqual(vm.mutationError, "전체 정지 중이에요.")
        XCTAssertFalse(vm.isMutating)
        let writes = await client.writeCallCount
        XCTAssertEqual(writes, 0)
    }

    @MainActor
    func testOnlyTheShownItemIsChangedWhenAnotherHasTheSameNumber() async {
        let link = BotDashboardEvidenceLink(kind: .botPage, targetId: "pg-1", label: "리포트")
        let shown = BotDashboardDecisionItem(itemId: "d1", title: "배포 여부", reason: "소유자 확인", evidenceLinks: [link])
        let others = [
            BotDashboardDecisionItem(itemId: "d1", title: "못 본 항목", reason: "소유자 확인", evidenceLinks: [link]),
            BotDashboardDecisionItem(itemId: "d1", title: "배포 여부", reason: "다른 이유", evidenceLinks: [link]),
            BotDashboardDecisionItem(itemId: "d1", title: "배포 여부", reason: "소유자 확인"),
            BotDashboardDecisionItem(
                itemId: "d1", title: "배포 여부", reason: "소유자 확인", status: .dismissed, evidenceLinks: [link]
            )
        ]
        for other in others {
            for shownFirst in [true, false] {
                let (vm, client) = await decisionScreen([shown])
                await client.setDashboard(.success(decisionBoard(shownFirst ? [shown, other] : [other, shown])))

                let saved = await vm.updateDecisionStatus(item: shown, to: .resolved, client: client)

                XCTAssertTrue(saved, vm.mutationError ?? "")
                let done = BotDashboardDecisionItem(
                    itemId: "d1", title: "배포 여부", reason: "소유자 확인", status: .resolved, evidenceLinks: [link]
                )
                let sent = await client.sentDecisions
                XCTAssertEqual(sent, [shownFirst ? [done, other] : [other, done]])
            }
        }
    }

    @MainActor
    func testItemsThatLookExactlyTheSameAreNotChangedAndSayWhatToDo() async {
        let shown = BotDashboardDecisionItem(itemId: "d1", title: "배포 여부")
        let (vm, client) = await decisionScreen([shown, shown])

        let saved = await vm.updateDecisionStatus(item: shown, to: .resolved, client: client)

        XCTAssertFalse(saved)
        XCTAssertEqual(
            vm.mutationError,
            "내용까지 똑같은 항목이 둘 이상이라 어느 것인지 알 수 없어 바꾸지 않았어요. 컴퓨터에서 제목을 다르게 적어 새로 더하면 그 항목은 정할 수 있어요."
        )
        XCTAssertEqual(vm.dashboard?.decisionItems, [shown, shown])
        let writes = await client.writeCallCount
        XCTAssertEqual(writes, 0)
    }

    @MainActor
    func testAChangedItemIsNotMistakenForAnotherWithTheSameNumber() async {
        let shown = BotDashboardDecisionItem(itemId: "d1", title: "배포 여부")
        let other = BotDashboardDecisionItem(itemId: "d1", title: "다른 항목")
        let cases = [
            (BotDashboardDecisionItem(itemId: "d1", title: "배포 여부", status: .resolved),
             "그 사이 정해졌거나 상태가 바뀐 항목이에요. 목록을 새로 불러왔어요."),
            (BotDashboardDecisionItem(itemId: "d1", title: "배포 시각"),
             "그 사이 내용이 바뀐 항목이에요. 새 내용을 보고 다시 눌러 주세요.")
        ]
        for (latest, message) in cases {
            let (vm, client) = await decisionScreen([shown, other])
            await client.setDashboard(.success(decisionBoard([latest, other])))

            let saved = await vm.updateDecisionStatus(item: shown, to: .resolved, client: client)

            XCTAssertFalse(saved)
            XCTAssertEqual(vm.mutationError, message)
            XCTAssertEqual(vm.dashboard?.decisionItems, [latest, other])
            let writes = await client.writeCallCount
            XCTAssertEqual(writes, 0)
        }
    }

    @MainActor
    func testDecidingSendsNothingWhenTheLatestListCannotBeRead() async {
        let shown = BotDashboardDecisionItem(itemId: "d1", title: "배포 여부")
        let (vm, client) = await decisionScreen([shown])
        await client.setDashboard(.failure(DomainError.networkFailure("offline")))

        let saved = await vm.updateDecisionStatus(item: shown, to: .resolved, client: client)

        XCTAssertFalse(saved)
        XCTAssertNotNil(vm.mutationError)
        XCTAssertEqual(vm.dashboard?.decisionItems, [shown])
        let writes = await client.writeCallCount
        XCTAssertEqual(writes, 0)
    }

    @MainActor
    func testDecidingARemovedItemOnlyRefreshesTheList() async {
        let shown = BotDashboardDecisionItem(itemId: "d1", title: "배포 여부")
        let other = BotDashboardDecisionItem(itemId: "d2", title: "다른 항목")
        let (vm, client) = await decisionScreen([shown, other])
        await client.setDashboard(.success(decisionBoard([other])))

        let saved = await vm.updateDecisionStatus(item: shown, to: .resolved, client: client)

        XCTAssertFalse(saved)
        XCTAssertEqual(vm.dashboard?.decisionItems, [other])
        XCTAssertEqual(vm.mutationError, "그 사이 없어진 항목이에요. 목록을 새로 불러왔어요.")
        let writes = await client.writeCallCount
        XCTAssertEqual(writes, 0)
    }

    func testDashboardAndCompactionAndSessionProgressDecodingBoundaries() throws {
        let dashboardJson = """
        {
          "botId": "bot-alpha",
          "state": "confirmed",
          "starterQuestions": [
            {"questionId": "q1", "label": "목표 정리", "prompt": "목표 알려줘", "autoSend": true}
          ],
          "goal": "주간 보고 자동화",
          "milestones": [
            {
              "milestoneId": "ms-1",
              "title": "초안 작성",
              "status": "completed",
              "codingComplete": true,
              "completionTruth": "bot_milestone",
              "evidenceLinks": [
                {"kind": "bot_page", "targetId": "pg-1", "label": "주간 리포트", "verified": true}
              ]
            }
          ],
          "preview": {
            "previewSha256": "sha-1",
            "goal": "새 목표",
            "milestones": [],
            "previewOnly": true,
            "confirmed": false,
            "countsAsApproval": true
          },
          "confirmedVersion": 2,
          "metrics": [
            {"metricId": "m-zero", "label": "미처리 오류", "value": 0, "valueState": "known", "isZero": true, "unit": "건", "freshness": "fresh", "stale": false},
            {"metricId": "m-unknown", "label": "지연 시간", "value": null, "valueState": "unknown", "isZero": false, "unit": "ms", "freshness": "unknown", "stale": false},
            {"metricId": "m-stale", "label": "전환율", "value": 12.5, "valueState": "known", "isZero": false, "unit": "%", "freshness": "stale", "stale": true, "diagnostic": "20분 경과"}
          ],
          "decisionItems": [
            {"itemId": "d-1", "title": "외부 공유 여부", "reason": "승인 필요", "status": "open", "evidenceLinks": []}
          ],
          "decisionsVersion": "v-1",
          "freshness": "stale",
          "stale": true,
          "codingComplete": true
        }
        """
        let dashboard = try JSONDecoder().decode(BotDashboardSnapshot.self, from: Data(dashboardJson.utf8))
        XCTAssertEqual(dashboard.state, .confirmed)
        XCTAssertEqual(dashboard.decisionsVersion, "v-1")
        XCTAssertFalse(dashboard.codingComplete)
        XCTAssertEqual(dashboard.starterQuestions.first?.autoSend, false)
        XCTAssertEqual(dashboard.preview?.countsAsApproval, false)
        XCTAssertEqual(dashboard.milestones.first?.codingComplete, false)
        XCTAssertEqual(dashboard.metrics[0].formattedValueKo, "0 건")
        XCTAssertTrue(dashboard.metrics[0].isZero)
        XCTAssertEqual(dashboard.metrics[1].formattedValueKo, "미측정")
        XCTAssertEqual(dashboard.metrics[1].valueState, .unknown)
        XCTAssertEqual(dashboard.metrics[2].freshness, .stale)
        XCTAssertTrue(dashboard.metrics[2].stale)

        let usageJson = """
        {
          "model": "gpt-5.4",
          "usageStatus": "observed",
          "usedTokens": 0,
          "remainingTokens": 200000,
          "contextWindowTokens": 200000,
          "usedPercent": 0,
          "compaction": {
            "owner": "session",
            "source": "session_override",
            "inheritedFrom": "global_setting",
            "thresholdPercent": 65,
            "thresholdTokens": 130000,
            "wouldTrigger": false,
            "autoCompactCount": 2,
            "manualCompactCount": 1,
            "totalCompactCount": 3
          }
        }
        """
        let observedZeroUsage = try JSONDecoder().decode(ComposerUsage.self, from: Data(usageJson.utf8))
        XCTAssertEqual(observedZeroUsage.model, "gpt-5.4")
        XCTAssertTrue(observedZeroUsage.isObserved)
        XCTAssertTrue(observedZeroUsage.isObservedZero)
        XCTAssertEqual(observedZeroUsage.percent, 0)
        XCTAssertEqual(observedZeroUsage.compaction?.ownerLabelKo, "이 세션")
        XCTAssertEqual(observedZeroUsage.compaction?.sourceLabelKo, "세션 설정")
        XCTAssertEqual(observedZeroUsage.compaction?.totalCompactCount, 3)

        let botDeskJson = """
        {
          "model": "claude-sonnet-4-6",
          "usageStatus": "observed",
          "usedTokens": 12000,
          "remainingTokens": 188000,
          "contextWindowTokens": 200000,
          "usedPercent": 6,
          "compaction": {
            "owner": "desk",
            "source": "desk_bot_window",
            "inheritedFrom": null,
            "thresholdPercent": null,
            "thresholdTokens": null,
            "wouldTrigger": null,
            "recentMessagesWindow": 20,
            "scope": "conversation",
            "conversationId": "conv-bot-1",
            "autoCompactCount": 3,
            "manualCompactCount": 0,
            "totalCompactCount": 3,
            "deskCompactCount": 2,
            "providerCompactCount": 1,
            "countStatus": "exact"
          }
        }
        """
        let botDeskUsage = try JSONDecoder().decode(ComposerUsage.self, from: Data(botDeskJson.utf8))
        XCTAssertEqual(botDeskUsage.compaction?.ownerLabelKo, "Nara 직접 관리")
        XCTAssertEqual(botDeskUsage.compaction?.sourceLabelKo, "Nara 직접 요약 (최근 20개)")
        XCTAssertEqual(botDeskUsage.compaction?.deskCompactCount, 2)
        XCTAssertEqual(botDeskUsage.compaction?.providerCompactCount, 1)
        XCTAssertEqual(botDeskUsage.compaction?.countStatus, "exact")
        XCTAssertEqual(botDeskUsage.compaction?.conversationId, "conv-bot-1")

        let unknownUsage = try JSONDecoder().decode(
            ComposerUsage.self,
            from: Data(#"{"usageStatus":"unknown","model":"sonnet-4"}"#.utf8)
        )
        XCTAssertFalse(unknownUsage.isObserved)
        XCTAssertFalse(unknownUsage.isObservedZero)
        XCTAssertNil(unknownUsage.percent)

        let sessionDetailJson = """
        {
          "session": {"id": "sess-1", "projectId": "proj-1", "title": "작업", "status": "running", "role": "worker"},
          "items": [
            {
              "turnId": "t-1",
              "position": 1,
              "item": {
                "id": "todo-1",
                "kind": "todo_list",
                "status": "in_progress",
                "todos": [
                  {"id": "1", "text": "항목 1", "status": "completed"},
                  {"id": "2", "text": "항목 2", "status": "completed"},
                  {"id": "3", "text": "항목 3", "status": "in_progress"},
                  {"id": "4", "text": "항목 4", "status": "pending"}
                ]
              }
            },
            {
              "turnId": "t-1",
              "position": 2,
              "item": {
                "id": "sub-1",
                "kind": "subagent",
                "status": "completed",
                "childThreadId": "child-1",
                "agentType": "research",
                "description": "첫 번째 자식",
                "summary": "완료됨",
                "stats": {"totalTokens": 1200, "toolUses": 3, "durationMs": 4500}
              }
            },
            {
              "turnId": "t-1",
              "position": 3,
              "item": {
                "id": "sub-2",
                "kind": "subagent",
                "status": "disconnected",
                "childThreadId": "child-2",
                "agentType": "verifier",
                "description": "두 번째 자식"
              }
            }
          ]
        }
        """
        let dto = try JSONDecoder().decode(SessionDetailResponseDTO.self, from: Data(sessionDetailJson.utf8))
        let detail = DtoMapper.mapSessionDetail(dto, fallbackSessionId: "sess-1")
        XCTAssertEqual(detail.messages.count, 0)
        XCTAssertEqual(detail.reportedTodoLists.count, 1)
        XCTAssertEqual(detail.reportedTodoLists[0].completedCount, 2)
        XCTAssertEqual(detail.reportedTodoLists[0].totalCount, 4)
        XCTAssertEqual(detail.observedSubagents.count, 2)
        XCTAssertEqual(detail.observedSubagents[0].status, .completed)
        XCTAssertEqual(detail.observedSubagents[0].stats?.totalTokens, 1200)
        XCTAssertEqual(detail.observedSubagents[1].status, .disconnected)
    }

    func testLiveBotDashboardMemoryClientAndCompactionRoutes() async throws {
        let recorder = BotHttpStubRecorder()
        let (api, store) = makeSessionAndClient(recorder: recorder)
        let host = makeProfile(id: "desk-live", scope: .standard)
        try await store.saveProfile(host, bearerToken: "tok-live")
        _ = try await store.selectProfile(id: host.id)

        recorder.setRoute(
            method: "GET",
            path: "/api/bots/bot-1/dashboard",
            status: 200,
            json: #"{"botId":"bot-1","state":"empty","starterQuestions":[{"questionId":"q1","label":"시작","prompt":"질문"}]}"#
        )
        recorder.setRoute(
            method: "POST",
            path: "/api/bots/bot-1/dashboard/starter-draft",
            status: 200,
            json: #"{"draft":"기존\n\n질문","mode":"append","preservedExistingDraft":true,"autoSend":false,"sent":false,"runCreated":false,"sideEffects":0}"#
        )
        recorder.setRoute(
            method: "POST",
            path: "/api/bots/bot-1/dashboard/confirm",
            status: 200,
            json: #"{"botId":"bot-1","confirmedVersion":1,"requestId":"req-1","idempotentReplay":false,"codingComplete":false}"#
        )
        recorder.setRoute(
            method: "PATCH",
            path: "/api/bots/bot-1/memory/n1",
            status: 200,
            json: #"{"note":{"botId":"bot-1","noteId":"n1","rev":3,"title":"새 규칙","body":"간결하게","bodySha256":"s2","provenance":"owner","status":"active","pinned":true,"priority":4,"expiresAt":9000,"createdAt":1,"updatedAt":3,"expiryNoticeEmitted":false}}"#
        )
        recorder.setRoute(
            method: "GET",
            path: "/api/bots/bot-1/pages/pg-1/bundle",
            status: 410,
            json: #"{"error":{"code":"page_revoked","message":"Page has been revoked"}}"#
        )
        recorder.setRoute(
            method: "GET",
            path: "/api/bots/bot-1/memory",
            status: 200,
            json: #"{"botId":"bot-1","notes":[{"botId":"bot-1","noteId":"n1","rev":2,"title":"규칙","body":"내용","bodySha256":"s1","provenance":"owner","status":"active","scopeRef":"team-a","pinned":true,"priority":1,"createdAt":1,"updatedAt":2,"expiryNoticeEmitted":false}]}"#
        )
        recorder.setRoute(
            method: "GET",
            path: "/api/bots/bot-1/memory/pack",
            status: 200,
            json: #"{"botId":"bot-1","generatedAt":10,"memoryGeneration":4,"notes":[],"renderedText":"","totalBytes":0,"estimatedTokens":0,"memoryTokenCap":2000,"memoryPackSha256":"p1","renderedSha256":"r1","skippedNoteIds":["n2"]}"#
        )
        recorder.setRoute(
            method: "DELETE",
            path: "/api/bots/bot-1/memory/n1",
            status: 200,
            json: #"{"noteId":"n1","status":"forgotten"}"#
        )
        recorder.setRoute(
            method: "PATCH",
            path: "/api/sessions/sess-9",
            status: 200,
            json: #"{"id":"sess-9","projectId":"proj-1","title":"세션","status":"idle","role":"worker"}"#
        )
        recorder.setRoute(
            method: "POST",
            path: "/api/sessions/sess-9/compact",
            status: 200,
            json: #"{"ok":true}"#
        )

        recorder.setRoute(
            method: "POST",
            path: "/api/bots/bot-1/dashboard/decisions",
            status: 409,
            json: #"{"error":{"code":"dashboard_decisions_conflict","message":"Dashboard decisions changed since they were read"}}"#
        )

        let client = LiveBotDashboardMemoryClient(api: api, profileStore: store, boundHost: host)
        let fetched = try await client.fetchDashboard(botId: "bot-1")
        XCTAssertEqual(fetched.state, .empty)

        let draft = try await client.applyStarterDraft(
            botId: "bot-1",
            questionId: "q1",
            prompt: "질문",
            currentDraft: "기존",
            mode: .append,
            explicitReplace: false
        )
        XCTAssertTrue(draft.preservedExistingDraft)
        XCTAssertFalse(draft.autoSend)

        let confirmed = try await client.confirmDashboard(
            botId: "bot-1",
            input: BotDashboardConfirmInput(previewSha256: "sha-1", requestId: "req-1")
        )
        XCTAssertEqual(confirmed.confirmedVersion, 1)

        let original = BotMemoryNote(
            botId: "bot-1", noteId: "n1", rev: 2, title: "규칙", body: "내용",
            sourceRef: "session:s-1", scopeRef: "team-a", pinned: true, priority: 4, expiresAt: 9000
        )
        var edit = BotMemoryNoteEdit(note: original)
        edit.title = "새 규칙"
        edit.body = "간결하게"
        let updated = try await client.updateMemoryNote(botId: "bot-1", noteId: "n1", input: edit.input)
        XCTAssertEqual(updated.rev, 3)

        do {
            _ = try await client.fetchPageBundle(botId: "bot-1", pageId: "pg-1")
            XCTFail("Expected 410 page_revoked error")
        } catch let error as DomainError {
            XCTAssertTrue(BotDashboardMemoryPolicy.isRevokedError(error))
            XCTAssertTrue(BotDashboardMemoryPolicy.userFacingError(error).contains("철회"))
        }

        for version in ["v1", nil] {
            do {
                _ = try await client.updateDecisions(
                    botId: "bot-1", items: [BotDashboardDecisionItem(itemId: "d1", title: "배포 여부")], expectedVersion: version
                )
                XCTFail("Expected 409 dashboard_decisions_conflict")
            } catch {
                XCTAssertTrue(BotDecisionConflict.matches(error))
            }
        }

        let notes = try await client.listMemoryNotes(botId: "bot-1", includeInactive: true)
        XCTAssertEqual(notes.count, 1)
        let pack = try await client.fetchMemoryPack(botId: "bot-1", scopeRef: "team-a")
        XCTAssertEqual(pack.memoryGeneration, 4)
        XCTAssertEqual(pack.skippedNoteIds, ["n2"])

        try await client.forgetMemoryNote(botId: "bot-1", noteId: "n1", expectedRev: 2)

        let liveRepo = LiveAgentFlowRepository(apiClient: api, profileStore: store, signer: BotTestNoopSigner())
        let scope = ComposerUsageScope(profile: host, sessionID: "sess-9")
        try await liveRepo.updateCompactionPolicy(for: scope, mode: .custom, thresholdPercent: 60)
        try await liveRepo.updateCompactionPolicy(for: scope, mode: .provider, thresholdPercent: nil)
        try await liveRepo.updateCompactionPolicy(for: scope, mode: .inherit, thresholdPercent: nil)
        try await liveRepo.compactSessionNow(for: scope)

        let requests = recorder.recordedRequests()
        let decisionBodies = requests.filter { $0.path == "/api/bots/bot-1/dashboard/decisions" }.compactMap(\.bodyString)
        XCTAssertEqual(decisionBodies.map { $0.contains("\"expectedDecisionsVersion\":\"v1\"") }, [true, false])
        XCTAssertEqual(decisionBodies.map { $0.contains("expectedDecisionsVersion") }, [true, false])
        XCTAssertTrue(requests.contains { $0.method == "GET" && $0.path == "/api/bots/bot-1/dashboard" && $0.cachePolicy == .reloadIgnoringLocalCacheData })
        XCTAssertTrue(requests.contains { $0.method == "GET" && $0.path == "/api/bots/bot-1/pages/pg-1/bundle" && $0.cachePolicy == .reloadIgnoringLocalCacheData })
        XCTAssertTrue(requests.contains { $0.method == "GET" && $0.path == "/api/bots/bot-1/memory" && $0.cachePolicy == .reloadIgnoringLocalCacheData })
        XCTAssertTrue(requests.contains { $0.method == "GET" && $0.path == "/api/bots/bot-1/memory/pack" && $0.query == "scopeRef=team-a" && $0.cachePolicy == .reloadIgnoringLocalCacheData })
        XCTAssertTrue(requests.contains { $0.method == "DELETE" && $0.path == "/api/bots/bot-1/memory/n1" && $0.query == "expectedRev=2" })
        let updates = requests.filter { $0.method == "PATCH" && $0.path == "/api/bots/bot-1/memory/n1" }
        XCTAssertEqual(updates.count, 1)
        let sent = try XCTUnwrap(
            JSONSerialization.jsonObject(with: Data(XCTUnwrap(updates.first?.bodyString).utf8)) as? NSDictionary
        )
        XCTAssertEqual(sent, [
            "expectedRev": 2, "title": "새 규칙", "body": "간결하게", "pinned": true, "priority": 4,
            "sourceRef": "session:s-1", "scopeRef": "team-a", "expiresAt": 9000
        ])
        XCTAssertTrue(requests.contains { $0.method == "PATCH" && $0.path == "/api/sessions/sess-9" && ($0.bodyString?.contains("\"autoCompactThresholdPercent\":60") == true) })
        XCTAssertTrue(requests.contains { $0.method == "PATCH" && $0.path == "/api/sessions/sess-9" && ($0.bodyString?.contains("\"autoCompactMode\":\"provider\"") == true) && ($0.bodyString?.contains("autoCompactThresholdPercent") == false) })
        XCTAssertTrue(requests.contains { $0.method == "POST" && $0.path == "/api/sessions/sess-9/compact" })
    }

    @MainActor
    func testReadOnlyGuardsAndHostSwitchIsolationAndIdempotentConfirm() async throws {
        let recorder = BotHttpStubRecorder()
        let (api, store) = makeSessionAndClient(recorder: recorder)
        let readonlyHost = makeProfile(id: "desk-ro", scope: .readonly)
        try await store.saveProfile(readonlyHost, bearerToken: "tok-ro")
        _ = try await store.selectProfile(id: readonlyHost.id)

        let liveClient = LiveBotDashboardMemoryClient(api: api, profileStore: store, boundHost: readonlyHost)
        do {
            _ = try await liveClient.updateMemoryNote(
                botId: "bot-1",
                noteId: "n1",
                input: BotMemoryUpdateInput(expectedRev: 1, title: "차단", body: "차단")
            )
            XCTFail("Expected readonly rejection")
        } catch {
            XCTAssertTrue(BotDashboardMemoryPolicy.userFacingError(error).contains("보기 전용"))
        }
        XCTAssertEqual(recorder.recordedRequests().count, 0)

        let fakeClient = FakeBotDashboardMemoryClient()
        let vm = BotDashboardMemoryViewModel()
        await vm.loadAll(
            botId: "bot-1",
            hostId: "desk-ro",
            authContextKey: "desk-ro:ro",
            canMutate: false,
            mutationDisabledReason: "보기 전용 연결에서는 변경할 수 없습니다.",
            client: fakeClient
        )
        let note = BotMemoryNote(botId: "bot-1", noteId: "n1", title: "규칙", body: "내용")
        let saved = await vm.updateMemoryNote(BotMemoryNoteEdit(note: note), client: fakeClient)
        XCTAssertFalse(saved)
        XCTAssertEqual(vm.memoryError, "보기 전용 연결에서는 변경할 수 없습니다.")
        let writesAfterReadonly = await fakeClient.writeCallCount
        XCTAssertEqual(writesAfterReadonly, 0)

        let preview = BotDashboardPreview(previewSha256: "sha-idem-1", goal: "목표")
        await vm.loadAll(
            botId: "bot-1",
            hostId: "desk-rw",
            authContextKey: "desk-rw:rw",
            canMutate: true,
            mutationDisabledReason: nil,
            client: fakeClient
        )
        let reqId1 = vm.confirmRequestId(for: preview.previewSha256)
        let reqId2 = vm.confirmRequestId(for: preview.previewSha256)
        XCTAssertEqual(reqId1, reqId2)

        await fakeClient.setDelay(120_000_000)
        await fakeClient.setDashboard(.success(BotDashboardSnapshot(botId: "bot-1", state: .confirmed, goal: "이전 호스트 목표")))
        let staleTask = Task {
            await vm.loadAll(
                botId: "bot-1",
                hostId: "desk-old",
                authContextKey: "desk-old:rw",
                canMutate: true,
                mutationDisabledReason: nil,
                client: fakeClient
            )
        }
        try await Task.sleep(nanoseconds: 25_000_000)
        vm.resetForConnectionChange(hostId: "desk-new", canMutate: false, mutationDisabledReason: "보기 전용")
        await staleTask.value
        XCTAssertNil(vm.dashboard)
        XCTAssertFalse(vm.canMutate)

        let compactionRepo = FakeCompactionRepository()
        let compactionController = ComposerCompactionActionController()
        let scopeA = ComposerUsageScope(profile: makeProfile(id: "host-a"), sessionID: "sess-1")
        let blockedRo = await compactionController.compactNow(
            scope: scopeA,
            canMutate: false,
            busy: false,
            disabledReason: "보기 전용",
            repository: compactionRepo
        )
        XCTAssertFalse(blockedRo)
        let blockedBusy = await compactionController.compactNow(
            scope: scopeA,
            canMutate: true,
            busy: true,
            disabledReason: nil,
            repository: compactionRepo
        )
        XCTAssertFalse(blockedBusy)
        let compactCount = await compactionRepo.compactCalls.count
        XCTAssertEqual(compactCount, 0)

        var usageState = ComposerUsageState()
        _ = usageState.begin(scopeA)
        usageState.resetForConnectionChange()
        XCTAssertNil(usageState.current(for: scopeA))

        let sessionReducer = ProjectSessionReducer()
        let loadedDetail = ProjectSessionDetail(
            session: ProjectSessionSummary(id: "s-1", projectId: "p-1", title: "T", status: "running"),
            reportedTodoLists: [SessionReportedTodoList(id: "td-1", todos: [SessionReportedTodoEntry(id: "1", text: "A", status: .completed)])],
            observedSubagents: [SessionObservedSubagent(id: "sa-1", childThreadId: "c-1", status: .running)]
        )
        var psState = ProjectSessionState(sessionId: "s-1", loadGeneration: 1)
        psState = sessionReducer.reduce(state: psState, intent: .loaded(loadedDetail, generation: 1)).state
        XCTAssertEqual(psState.reportedTodoLists.count, 1)
        XCTAssertEqual(psState.observedSubagents.count, 1)
        let resetState = sessionReducer.reduce(state: psState, intent: .resetForConnectionChange).state
        XCTAssertTrue(resetState.reportedTodoLists.isEmpty)
        XCTAssertTrue(resetState.observedSubagents.isEmpty)
    }

    @MainActor
    func testIdempotentConfirmReusesRequestIdAcrossFailureAndClearsOnSuccess() async {
        let fakeClient = FakeBotDashboardMemoryClient()
        let preview = BotDashboardPreview(previewSha256: "sha-retry-1", goal: "확정 목표")
        await fakeClient.setDashboard(
            .success(BotDashboardSnapshot(botId: "bot-1", state: .preview, preview: preview))
        )
        await fakeClient.setConfirmResult(.failure(DomainError.networkFailure("timeout")))

        let vm = BotDashboardMemoryViewModel()
        await vm.loadAll(
            botId: "bot-1",
            hostId: "desk-rw",
            authContextKey: "desk-rw:rw",
            canMutate: true,
            mutationDisabledReason: nil,
            client: fakeClient
        )

        let firstAttempt = await vm.confirmDashboardPreview(preview, client: fakeClient)
        XCTAssertFalse(firstAttempt)
        XCTAssertNotNil(vm.mutationError)

        await fakeClient.setConfirmResult(.success(BotDashboardConfirmOutcome(botId: "bot-1", confirmedVersion: 1)))
        await fakeClient.setDashboard(.success(BotDashboardSnapshot(botId: "bot-1", state: .confirmed, goal: "확정 목표", confirmedVersion: 1)))

        let secondAttempt = await vm.confirmDashboardPreview(preview, client: fakeClient)
        XCTAssertTrue(secondAttempt)
        let sentIds = await fakeClient.confirmRequestIds
        XCTAssertEqual(sentIds.count, 2)
        XCTAssertEqual(sentIds[0], sentIds[1])

        let nextIdAfterSuccess = vm.confirmRequestId(for: preview.previewSha256)
        XCTAssertNotEqual(nextIdAfterSuccess, sentIds[0])
    }

    @MainActor
    func testRevokePageFailsClosedWhenListPagesFailsAnd410BundleRefusal() async {
        let fakeClient = FakeBotDashboardMemoryClient()
        let samplePage = BotPageSummary(pageId: "pg-1", botId: "bot-1", title: "리포트", sourceKind: "markdown")
        let sampleBundle = BotPageBundleResponse(
            page: samplePage,
            bundle: BotPageBundleContent(pageId: "pg-1", title: "리포트", sourceKind: "markdown", bodyText: "내용")
        )
        await fakeClient.setPages(.success([samplePage]))
        await fakeClient.setPageBundle(.success(sampleBundle))

        let vm = BotDashboardMemoryViewModel()
        await vm.loadAll(
            botId: "bot-1",
            hostId: "desk-rw",
            authContextKey: "desk-rw:rw",
            canMutate: true,
            mutationDisabledReason: nil,
            client: fakeClient
        )
        let opened = await vm.openPageBundle(pageId: "pg-1", client: fakeClient)
        XCTAssertTrue(opened)
        XCTAssertEqual(vm.selectedPageBundle?.page.pageId, "pg-1")

        await fakeClient.setPages(.failure(DomainError.networkFailure("refresh failed")))
        let revoked = await vm.revokePage(pageId: "pg-1", client: fakeClient)
        XCTAssertTrue(revoked)
        XCTAssertNil(vm.selectedPageBundle)
        XCTAssertEqual(vm.pageBundleError?.contains("철회"), true)
        XCTAssertNotNil(vm.pagesError)
        XCTAssertEqual(vm.pages.first(where: { $0.pageId == "pg-1" })?.isRevoked, true)

        await fakeClient.setPageBundle(.failure(DomainError.serverRefused(code: "page_revoked", message: "revoked")))
        let reopened = await vm.openPageBundle(pageId: "pg-1", client: fakeClient)
        XCTAssertFalse(reopened)
        XCTAssertNil(vm.selectedPageBundle)
        XCTAssertEqual(vm.pageBundleError?.contains("철회"), true)
    }

    @MainActor
    func testConcurrentReloadMemoryDoesNotStickIsLoadingOrAbortLoadAll() async throws {
        let fakeClient = FakeBotDashboardMemoryClient()
        await fakeClient.setDelay(90_000_000)
        await fakeClient.setDashboard(.success(BotDashboardSnapshot(botId: "bot-1", state: .confirmed, goal: "정상 로드")))
        await fakeClient.setNotes(.success([
            BotMemoryNote(botId: "bot-1", noteId: "n-1", title: "메모", body: "본문", status: .active)
        ]))

        let vm = BotDashboardMemoryViewModel()
        let loadTask = Task {
            await vm.loadAll(
                botId: "bot-1",
                hostId: "desk-rw",
                authContextKey: "desk-rw:rw",
                canMutate: true,
                mutationDisabledReason: nil,
                client: fakeClient
            )
        }
        try await Task.sleep(nanoseconds: 25_000_000)
        await vm.reloadMemory(client: fakeClient)
        await loadTask.value

        XCTAssertFalse(vm.isLoading)
        XCTAssertEqual(vm.dashboard?.goal, "정상 로드")
        XCTAssertEqual(vm.memoryNotes.count, 1)
    }

    @MainActor
    func testDeleteAndRevokeDashboardRejectMismatchedCapturedBotId() async {
        let fakeClient = FakeBotDashboardMemoryClient()
        await fakeClient.setDashboard(.success(BotDashboardSnapshot(botId: "bot-1", state: .confirmed, goal: "목표")))

        let vm = BotDashboardMemoryViewModel()
        await vm.loadAll(
            botId: "bot-1",
            hostId: "desk-rw",
            authContextKey: "desk-rw:rw",
            canMutate: true,
            mutationDisabledReason: nil,
            client: fakeClient
        )

        let deleted = await vm.deleteDashboard(expectedBotId: "bot-other", client: fakeClient)
        let revoked = await vm.revokeDashboard(expectedBotId: "bot-other", client: fakeClient)
        XCTAssertFalse(deleted)
        XCTAssertFalse(revoked)
        let deletedIds = await fakeClient.deletedBotIds
        let revokedIds = await fakeClient.revokedBotIds
        XCTAssertTrue(deletedIds.isEmpty)
        XCTAssertTrue(revokedIds.isEmpty)
        XCTAssertEqual(vm.dashboard?.botId, "bot-1")
    }

    @MainActor
    func testCreateDashboardPreviewPreservesExistingMilestonesAndEvidenceLinks() async {
        let fakeClient = FakeBotDashboardMemoryClient()
        let link1 = BotDashboardEvidenceLink(kind: .botPage, targetId: "pg-1", label: "리포트 1", verified: true)
        let link2 = BotDashboardEvidenceLink(kind: .workItem, targetId: "wi-2", label: "작업 2", verified: true)
        let existingDashboard = BotDashboardSnapshot(
            botId: "bot-1",
            state: .confirmed,
            goal: "기존 목표",
            milestones: [
                BotDashboardMilestone(milestoneId: "ms-1", title: "기존 1", status: .inProgress, evidenceLinks: [link1]),
                BotDashboardMilestone(milestoneId: "ms-2", title: "기존 2", status: .completed, evidenceLinks: [link2])
            ]
        )
        await fakeClient.setDashboard(.success(existingDashboard))

        let vm = BotDashboardMemoryViewModel()
        await vm.loadAll(
            botId: "bot-1",
            hostId: "desk-rw",
            authContextKey: "desk-rw:rw",
            canMutate: true,
            mutationDisabledReason: nil,
            client: fakeClient
        )

        let ok = await vm.createDashboardPreview(goal: "수정 목표", milestoneTitle: "수정 1", client: fakeClient)
        XCTAssertTrue(ok)
        let sentMilestones = await fakeClient.previewMilestones.last
        XCTAssertEqual(sentMilestones?.count, 2)
        XCTAssertEqual(sentMilestones?[0].milestoneId, "ms-1")
        XCTAssertEqual(sentMilestones?[0].title, "수정 1")
        XCTAssertEqual(sentMilestones?[0].evidenceLinks, [link1])
        XCTAssertEqual(sentMilestones?[1].milestoneId, "ms-2")
        XCTAssertEqual(sentMilestones?[1].title, "기존 2")
        XCTAssertEqual(sentMilestones?[1].status, .inProgress)
        XCTAssertEqual(sentMilestones?[1].evidenceLinks, [link2])
    }

    @MainActor
    func testLiveMutationEligibilityUpdateBlocksWritesWithoutReload() async {
        let fakeClient = FakeBotDashboardMemoryClient()
        let vm = BotDashboardMemoryViewModel()
        await vm.loadAll(
            botId: "bot-1",
            hostId: "desk-rw",
            authContextKey: "desk-rw:rw",
            canMutate: true,
            mutationDisabledReason: nil,
            client: fakeClient
        )
        XCTAssertTrue(vm.canMutate)

        vm.updateMutationEligibility(
            canMutate: false,
            mutationDisabledReason: "전체 정지(E-STOP) 상태에서는 변경할 수 없습니다."
        )
        XCTAssertFalse(vm.canMutate)
        let note = BotMemoryNote(botId: "bot-1", noteId: "n1", title: "규칙", body: "내용")
        let saved = await vm.updateMemoryNote(BotMemoryNoteEdit(note: note), client: fakeClient)
        XCTAssertFalse(saved)
        XCTAssertEqual(vm.memoryError, "전체 정지(E-STOP) 상태에서는 변경할 수 없습니다.")
        let writes = await fakeClient.writeCallCount
        XCTAssertEqual(writes, 0)
    }

    func testMemoryGraphSeparatesScopesAndRevokedNotes() {
        let botNotes = [
            BotMemoryNote(botId: "bot-a", noteId: "n-active", title: "봇 A 지침", body: "본문", status: .active, sourceRef: "session:s-1", scopeRef: "scope-a", pinned: true),
            BotMemoryNote(botId: "bot-a", noteId: "n-revoked", title: "철회된 지침", body: "금지", status: .forgotten, scopeRef: "scope-a"),
            BotMemoryNote(botId: "bot-a", noteId: "n-proposed", title: "제안 대기", body: "검토", status: .proposed)
        ]
        let pack = BotMemoryPackSnapshot(
            botId: "bot-a",
            memoryGeneration: 3,
            notes: [BotMemoryPackNote(noteId: "n-active", title: "봇 A 지침", body: "본문", scopeRef: "scope-a")],
            skippedNoteIds: ["n-other"]
        )
        let globalMemories = [
            RecallMemory(
                memoryId: "gm-1",
                approvedBy: "owner",
                sourceSessionId: "s-global",
                sourceItemId: "i-1",
                contentRevision: 1,
                contentSha256: "sha",
                projectId: nil,
                targetKind: "all",
                visibilityScope: "global",
                pinned: true,
                approvedAt: "2026-12-16T00:00:00Z",
                status: .active,
                supersedesId: nil,
                statusReason: nil,
                updatedAt: "2026-12-16T00:00:00Z"
            )
        ]
        let graph = BotMemoryGraphSummary.build(
            botId: "bot-a",
            notes: botNotes,
            pack: pack,
            globalMemories: globalMemories,
            auditEntries: []
        )
        XCTAssertEqual(graph.activeBotNoteCount, 1)
        XCTAssertEqual(graph.proposedBotNoteCount, 1)
        XCTAssertEqual(graph.inactiveBotNoteCount, 1)
        XCTAssertEqual(graph.injectedPackNoteCount, 1)
        XCTAssertEqual(graph.globalApprovedCount, 1)
        XCTAssertTrue(graph.edges.contains { $0.id == "bot:n-revoked" && $0.injectionStateLabel.contains("차단") })
        XCTAssertTrue(graph.edges.contains { $0.id == "bot:n-active" && $0.scopeLabel == "범위 · scope-a" })
    }

    @MainActor
    func testDashboardMemoryContextAndProgressViewsRenderInLightDarkAndAccessibilityDynamicType() async {
        let fakeClient = FakeBotDashboardMemoryClient()
        let sampleDashboard = BotDashboardSnapshot(
            botId: "bot-1",
            state: .confirmed,
            starterQuestions: [
                BotDashboardStarterQuestion(questionId: "q1", label: "목표 정리", prompt: "목표 정리해 줘")
            ],
            goal: "릴리스 점검 자동화",
            milestones: [
                BotDashboardMilestone(
                    milestoneId: "ms-1",
                    title: "단계 1",
                    status: .completed,
                    evidenceLinks: [
                        BotDashboardEvidenceLink(kind: .botPage, targetId: "pg-1", label: "리포트", verified: true)
                    ]
                )
            ],
            preview: BotDashboardPreview(previewSha256: "sha-p1", goal: "개선 목표"),
            confirmedVersion: 2,
            metrics: [
                BotDashboardMetric(metricId: "m1", label: "실패 수", value: 0, unit: "건", freshness: .fresh),
                BotDashboardMetric(metricId: "m2", label: "응답 지연", value: nil, unit: "ms", freshness: .unknown)
            ],
            decisionItems: [
                BotDashboardDecisionItem(itemId: "d1", title: "배포 여부", reason: "소유자 확인", status: .open)
            ],
            freshness: .fresh
        )
        let samplePage = BotPageSummary(pageId: "pg-1", botId: "bot-1", title: "주간 리포트", sourceKind: "markdown")
        let sampleBundle = BotPageBundleResponse(
            page: samplePage,
            bundle: BotPageBundleContent(
                pageId: "pg-1",
                title: "주간 리포트",
                sourceKind: "markdown",
                summary: "요약",
                bodyText: "본문 내용",
                sections: [BotPageBundleSection(heading: "항목", body: "세부 내용")]
            )
        )
        await fakeClient.setDashboard(.success(sampleDashboard))
        await fakeClient.setTone(.success(BotToneFile(fileName: "tone.md", content: "간결하게 답합니다.", sha256: "1234567890", bytes: 24, updatedAt: 1)))
        await fakeClient.setPages(.success([samplePage]))
        await fakeClient.setPageBundle(.success(sampleBundle))
        await fakeClient.setNotes(.success([
            BotMemoryNote(botId: "bot-1", noteId: "n1", title: "핵심 규칙", body: "원문 유지", status: .active, scopeRef: "proj-1", pinned: true)
        ]))
        let vm = BotDashboardMemoryViewModel()
        await vm.loadAll(
            botId: "bot-1",
            hostId: "host-a",
            authContextKey: "host-a:ro",
            canMutate: false,
            mutationDisabledReason: "보기 전용 연결에서는 변경할 수 없습니다.",
            client: fakeClient
        )
        _ = await vm.openPageBundle(pageId: "pg-1", client: fakeClient)

        let usageScope = ComposerUsageScope(profile: makeProfile(id: "host-a", scope: .readonly), sessionID: "sess-1")
        let usage = ComposerUsage(
            model: "gpt-5.4",
            usageStatus: "observed",
            usedTokens: 0,
            remainingTokens: 200000,
            contextWindowTokens: 200000,
            usedPercent: 0,
            compaction: SessionCompactionPolicy(
                owner: "session",
                source: "session_override",
                thresholdPercent: 70,
                thresholdTokens: 140000,
                wouldTrigger: false,
                autoCompactCount: 1,
                manualCompactCount: 0,
                totalCompactCount: 1
            )
        )

        #if os(macOS)
        for scheme in [ColorScheme.light, ColorScheme.dark] {
            for size in [DynamicTypeSize.medium, DynamicTypeSize.accessibility3] {
                let dashboardView = BotDashboardSectionView(
                    botId: "bot-1",
                    botName: "리서치 봇",
                    hostId: "host-a",
                    canMutate: false,
                    mutationDisabledReason: "보기 전용 연결에서는 변경할 수 없습니다.",
                    currentDraft: "",
                    viewModel: vm,
                    client: fakeClient,
                    onApplyDraft: { _ in },
                    onNavigateEvidence: { _ in },
                    onOpenWorkspaceTab: { _, _ in }
                )
                .environment(\.colorScheme, scheme)
                .environment(\.dynamicTypeSize, size)
                .frame(width: 390)
                let dashHost = NSHostingController(rootView: dashboardView)
                let dashSize = dashHost.sizeThatFits(in: CGSize(width: 390, height: 2400))
                XCTAssertGreaterThan(dashSize.height, 80)
                XCTAssertLessThanOrEqual(dashSize.width, 390.5)

                let workspaceView = BotDetailWorkspaceSheet(
                    botId: "bot-1",
                    botName: "리서치 봇",
                    initialTab: .memory,
                    canMutate: false,
                    mutationDisabledReason: "보기 전용 연결에서는 변경할 수 없습니다.",
                    viewModel: vm,
                    client: fakeClient
                )
                .environment(\.colorScheme, scheme)
                .environment(\.dynamicTypeSize, size)
                .frame(width: 390, height: 700)
                let wsHost = NSHostingController(rootView: workspaceView)
                let wsSize = wsHost.sizeThatFits(in: CGSize(width: 390, height: 700))
                XCTAssertGreaterThan(wsSize.height, 100)
                XCTAssertLessThanOrEqual(wsSize.width, 390.5)

                let contextView = ContextUsageDetailPanel(
                    scope: usageScope,
                    usage: usage,
                    isStale: false,
                    busy: false,
                    canMutate: false,
                    mutationDisabledReason: "보기 전용 연결에서는 압축 설정과 수동 압축을 실행할 수 없습니다."
                )
                .environment(\.colorScheme, scheme)
                .environment(\.dynamicTypeSize, size)
                .frame(width: 390, height: 600)
                let ctxHost = NSHostingController(rootView: contextView)
                let ctxSize = ctxHost.sizeThatFits(in: CGSize(width: 390, height: 600))
                XCTAssertGreaterThan(ctxSize.height, 100)
                XCTAssertLessThanOrEqual(ctxSize.width, 390.5)

                let progressView = SessionProgressObservationCard(
                    reportedTodoLists: [
                        SessionReportedTodoList(
                            id: "td-1",
                            todos: [
                                SessionReportedTodoEntry(id: "1", text: "단계 1", status: .completed),
                                SessionReportedTodoEntry(id: "2", text: "단계 2", status: .inProgress)
                            ]
                        )
                    ],
                    observedSubagents: [
                        SessionObservedSubagent(
                            id: "sa-1",
                            childThreadId: "child-1",
                            status: .completed,
                            agentType: "research",
                            description: "자식 작업 1",
                            summary: "정상 종료",
                            stats: SessionSubagentStats(totalTokens: 500, toolUses: 2, durationMs: 1200)
                        ),
                        SessionObservedSubagent(
                            id: "sa-2",
                            childThreadId: "child-2",
                            status: .disconnected,
                            agentType: "verifier",
                            description: "자식 작업 2"
                        )
                    ]
                )
                .environment(\.colorScheme, scheme)
                .environment(\.dynamicTypeSize, size)
                .frame(width: 390)
                let progHost = NSHostingController(rootView: progressView)
                let progSize = progHost.sizeThatFits(in: CGSize(width: 390, height: 1800))
                XCTAssertGreaterThan(progSize.height, 80)
                XCTAssertLessThanOrEqual(progSize.width, 390.5)
            }
        }
        #endif
    }

    @MainActor
    func testParallelLoadAllKeepsOtherResultsWhenDashboardFails() async {
        let fakeClient = FakeBotDashboardMemoryClient()
        let sampleTone = BotToneFile(fileName: "tone.md", content: "간결하게 답합니다.", sha256: "1234567890", bytes: 24, updatedAt: 1)
        let samplePage = BotPageSummary(pageId: "pg-1", botId: "bot-1", title: "리포트", sourceKind: "markdown")
        let sampleNote = BotMemoryNote(botId: "bot-1", noteId: "n-1", title: "메모", body: "본문", status: .active)
        let samplePack = BotMemoryPackSnapshot(botId: "bot-1", memoryGeneration: 3)

        await fakeClient.setDashboard(.failure(DomainError.networkFailure("dashboard failed")))
        await fakeClient.setTone(.success(sampleTone))
        await fakeClient.setPages(.success([samplePage]))
        await fakeClient.setNotes(.success([sampleNote]))
        await fakeClient.setPack(.success(samplePack))

        let vm = BotDashboardMemoryViewModel()
        await vm.loadAll(
            botId: "bot-1",
            hostId: "desk-rw",
            authContextKey: "desk-rw:rw",
            canMutate: true,
            mutationDisabledReason: nil,
            client: fakeClient
        )

        XCTAssertFalse(vm.isLoading)
        XCTAssertNotNil(vm.dashboardError)
        XCTAssertNil(vm.dashboard)
        XCTAssertEqual(vm.tone, sampleTone)
        XCTAssertNil(vm.toneError)
        XCTAssertEqual(vm.pages, [samplePage])
        XCTAssertNil(vm.pagesError)
        XCTAssertEqual(vm.memoryNotes, [sampleNote])
        XCTAssertNil(vm.memoryError)
        XCTAssertEqual(vm.memoryPack, samplePack)
    }

    @MainActor
    func testParallelLoadAllCallsUnauthorizedOnceAndPreservesClearedState() async {
        @MainActor final class UnauthorizedCounter {
            var count = 0
        }

        let fakeClient = FakeBotDashboardMemoryClient()
        let sampleTone = BotToneFile(fileName: "tone.md", content: "간결하게 답합니다.", sha256: "1234567890", bytes: 24, updatedAt: 1)
        let samplePage = BotPageSummary(pageId: "pg-1", botId: "bot-1", title: "리포트", sourceKind: "markdown")
        let sampleNote = BotMemoryNote(botId: "bot-1", noteId: "n-1", title: "메모", body: "본문", status: .active)
        let samplePack = BotMemoryPackSnapshot(botId: "bot-1", memoryGeneration: 3)

        await fakeClient.setDashboard(.success(BotDashboardSnapshot(botId: "bot-1", state: .confirmed, goal: "기존 목표")))
        await fakeClient.setTone(.success(sampleTone))
        await fakeClient.setPages(.success([samplePage]))
        await fakeClient.setNotes(.success([sampleNote]))
        await fakeClient.setPack(.success(samplePack))

        let vm = BotDashboardMemoryViewModel()
        await vm.loadAll(
            botId: "bot-1",
            hostId: "desk-rw",
            authContextKey: "desk-rw:rw",
            canMutate: true,
            mutationDisabledReason: nil,
            client: fakeClient
        )
        XCTAssertEqual(vm.dashboard?.goal, "기존 목표")

        await fakeClient.setDashboard(.failure(DomainError.unauthorized))
        await fakeClient.setTone(.failure(DomainError.unauthorized))
        await fakeClient.setPages(.failure(DomainError.unauthorized))
        await fakeClient.setNotes(.failure(DomainError.unauthorized))
        await fakeClient.setPack(.failure(DomainError.unauthorized))

        let unauthorized = UnauthorizedCounter()
        await vm.loadAll(
            botId: "bot-1",
            hostId: "desk-rw",
            authContextKey: "desk-rw:rw",
            canMutate: true,
            mutationDisabledReason: nil,
            client: fakeClient,
            recallClient: UnauthorizedRecallClientStub(),
            onUnauthorized: {
                unauthorized.count += 1
                vm.resetForConnectionChange(hostId: nil, canMutate: false)
            }
        )

        XCTAssertEqual(unauthorized.count, 1)
        XCTAssertFalse(vm.isLoading)
        XCTAssertNil(vm.dashboard)
        XCTAssertNil(vm.dashboardError)
        XCTAssertFalse(vm.dashboardRevoked)
        XCTAssertNil(vm.tone)
        XCTAssertNil(vm.toneError)
        XCTAssertTrue(vm.pages.isEmpty)
        XCTAssertNil(vm.pagesError)
        XCTAssertTrue(vm.memoryNotes.isEmpty)
        XCTAssertNil(vm.memoryPack)
        XCTAssertNil(vm.memoryError)
        XCTAssertTrue(vm.globalApprovedMemories.isEmpty)
        XCTAssertTrue(vm.recallAuditEntries.isEmpty)
        XCTAssertNil(vm.globalRecallNotice)
    }

    @MainActor
    func testRestrictedAllowedProjectsPreservesPartialErrorAndPrioritizesUnauthorized() async {
        actor PerProjectRecallStub: ConversationRecallClientProtocol {
            var responses: [String: Result<[RecallMemory], Error>]

            init(responses: [String: Result<[RecallMemory], Error>]) {
                self.responses = responses
            }

            func loadCapabilities() async throws -> ConversationRecallCapabilities {
                ConversationRecallCapabilities()
            }

            func searchOwnerTranscripts(
                query: String,
                projectId: String?,
                sessionId: String?,
                role: String?,
                includeArchived: Bool,
                limit: Int,
                cursor: String?
            ) async throws -> OwnerTranscriptSearchResponse {
                OwnerTranscriptSearchResponse(query: query, hits: [], nextCursor: nil)
            }

            func fetchItemSource(sessionId: String, itemId: String) async throws -> OwnerItemSource {
                throw DomainError.serverRefused(code: "http_404", message: "item")
            }

            func listMemories(projectId: String?, excludeMemoryIds: [String]) async throws -> RecallMemoryListResponse {
                guard let projectId, let outcome = responses[projectId] else {
                    return RecallMemoryListResponse(items: [], nextSession: nil)
                }
                return RecallMemoryListResponse(items: try outcome.get(), nextSession: nil)
            }

            func getMemory(memoryId: String) async throws -> RecallMemoryResponse {
                throw DomainError.serverRefused(code: "http_404", message: memoryId)
            }

            func approveMemory(_ request: ApproveRecallMemoryRequest) async throws -> ApproveRecallMemoryResponse {
                throw DomainError.serverRefused(code: "forbidden", message: "readonly")
            }

            func revokeMemory(memoryId: String) async throws -> RevokeRecallMemoryResponse {
                throw DomainError.serverRefused(code: "forbidden", message: "readonly")
            }

            func listAudit(limit: Int) async throws -> RecallAuditListResponse {
                RecallAuditListResponse(items: [])
            }
        }

        @MainActor final class UnauthorizedCounter {
            var count = 0
        }

        let allowedItem = RecallMemory(
            memoryId: "mem-1",
            approvedBy: "owner",
            sourceSessionId: "sess-1",
            sourceItemId: "item-1",
            contentRevision: 1,
            contentSha256: "sha-1",
            projectId: "proj-a",
            targetKind: "project",
            visibilityScope: "project",
            pinned: false,
            approvedAt: "2026-12-27T00:00:00Z",
            status: .active,
            supersedesId: nil,
            statusReason: nil,
            updatedAt: "2026-12-27T00:00:00Z"
        )
        let fakeClient = FakeBotDashboardMemoryClient()
        let partialStub = PerProjectRecallStub(responses: [
            "proj-a": .success([allowedItem]),
            "proj-b": .failure(DomainError.networkFailure("부분 조회 실패"))
        ])
        let vm = BotDashboardMemoryViewModel()
        await vm.loadAll(
            botId: "bot-1",
            hostId: "desk-ro",
            authContextKey: "desk-ro:ro",
            canMutate: false,
            mutationDisabledReason: nil,
            client: fakeClient,
            recallClient: partialStub,
            allowedProjectIds: ["proj-a", "proj-b"]
        )

        XCTAssertEqual(vm.globalApprovedMemories.map(\.id), ["mem-1"])
        XCTAssertNotNil(vm.globalRecallNotice)

        let unauthStub = PerProjectRecallStub(responses: [
            "proj-a": .success([allowedItem]),
            "proj-b": .failure(DomainError.unauthorized)
        ])
        let counter = UnauthorizedCounter()
        await vm.loadAll(
            botId: "bot-1",
            hostId: "desk-ro",
            authContextKey: "desk-ro:ro",
            canMutate: false,
            mutationDisabledReason: nil,
            client: fakeClient,
            recallClient: unauthStub,
            allowedProjectIds: ["proj-a", "proj-b"],
            onUnauthorized: {
                counter.count += 1
            }
        )

        XCTAssertEqual(counter.count, 1)
    }
}
