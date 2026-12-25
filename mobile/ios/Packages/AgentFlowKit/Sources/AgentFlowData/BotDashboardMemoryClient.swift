import AgentFlowAGUI
import AgentFlowDomain
import Foundation

public final class LiveBotDashboardMemoryClient: BotDashboardMemoryClientProtocol, Sendable {
    private let api: AgentFlowAPIClient
    private let profileStore: RemoteProfileStore
    let boundHost: RemoteHostProfile?
    let realtime: LiveDeskRoomRealtimeClient
    private static let pageSignalSession = URLSessionAgUiStreamClient.makeStreamSession()

    public init(
        api: AgentFlowAPIClient,
        profileStore: RemoteProfileStore,
        boundHost: RemoteHostProfile? = nil,
        realtime: LiveDeskRoomRealtimeClient? = nil
    ) {
        self.realtime = realtime ?? LiveDeskRoomRealtimeClient(profileStore: profileStore, session: Self.pageSignalSession)
        self.api = api
        self.profileStore = profileStore
        self.boundHost = boundHost
    }

    public func fetchDashboard(botId: String) async throws -> BotDashboardSnapshot {
        let encodedBot = try segment(botId, field: "botId")
        return try await execute(requireWrite: false) { context in
            try await api.get(
                baseURL: context.profile.baseURL,
                path: "/api/bots/\(encodedBot)/dashboard",
                bearerToken: context.token,
                cachePolicy: .reloadIgnoringLocalCacheData
            )
        }
    }

    public func applyStarterDraft(
        botId: String,
        questionId: String?,
        prompt: String?,
        currentDraft: String,
        mode: BotDashboardDraftMode,
        explicitReplace: Bool
    ) async throws -> BotDashboardStarterDraftResult {
        struct RequestBody: Encodable, Sendable {
            let questionId: String?
            let prompt: String?
            let currentDraft: String
            let mode: String
            let explicitReplace: Bool
        }
        let encodedBot = try segment(botId, field: "botId")
        let body = RequestBody(
            questionId: questionId,
            prompt: prompt,
            currentDraft: currentDraft,
            mode: mode.rawValue,
            explicitReplace: explicitReplace
        )
        return try await execute(requireWrite: true) { context in
            try await api.post(
                baseURL: context.profile.baseURL,
                path: "/api/bots/\(encodedBot)/dashboard/starter-draft",
                body: body,
                bearerToken: context.token
            )
        }
    }

    public func previewDashboard(
        botId: String,
        goal: String,
        milestones: [BotDashboardMilestone]
    ) async throws -> BotDashboardPreview {
        struct MilestoneInput: Encodable, Sendable {
            let milestoneId: String
            let title: String
            let status: String
            let evidenceLinks: [BotDashboardEvidenceLink]
        }
        struct RequestBody: Encodable, Sendable {
            let goal: String
            let milestones: [MilestoneInput]
        }
        struct ResponseBody: Decodable, Sendable {
            let preview: BotDashboardPreview
        }
        let trimmedGoal = goal.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmedGoal.isEmpty else {
            throw DomainError.invalidInput("대시보드 목표를 입력해 주세요.")
        }
        let encodedBot = try segment(botId, field: "botId")
        let body = RequestBody(
            goal: trimmedGoal,
            milestones: milestones.map {
                MilestoneInput(
                    milestoneId: $0.milestoneId,
                    title: $0.title,
                    status: $0.status == .completed ? BotDashboardMilestoneStatus.inProgress.rawValue : $0.status.rawValue,
                    evidenceLinks: $0.evidenceLinks
                )
            }
        )
        return try await execute(requireWrite: true) { context in
            let response: ResponseBody = try await api.post(
                baseURL: context.profile.baseURL,
                path: "/api/bots/\(encodedBot)/dashboard/preview",
                body: body,
                bearerToken: context.token
            )
            return response.preview
        }
    }

    public func confirmDashboard(
        botId: String,
        input: BotDashboardConfirmInput
    ) async throws -> BotDashboardConfirmOutcome {
        let encodedBot = try segment(botId, field: "botId")
        return try await execute(requireWrite: true) { context in
            try await api.post(
                baseURL: context.profile.baseURL,
                path: "/api/bots/\(encodedBot)/dashboard/confirm",
                body: input,
                bearerToken: context.token
            )
        }
    }

    public func updateDecisions(
        botId: String,
        items: [BotDashboardDecisionItem],
        expectedVersion: String?
    ) async throws -> [BotDashboardDecisionItem] {
        struct DecisionInput: Encodable, Sendable {
            let itemId: String
            let title: String
            let reason: String
            let status: String
            let evidenceLinks: [BotDashboardEvidenceLink]
        }
        struct RequestBody: Encodable, Sendable {
            let expectedDecisionsVersion: String?
            let decisionItems: [DecisionInput]
        }
        struct ResponseBody: Decodable, Sendable {
            let decisionItems: [BotDashboardDecisionItem]
        }
        let encodedBot = try segment(botId, field: "botId")
        let body = RequestBody(
            expectedDecisionsVersion: expectedVersion,
            decisionItems: items.map {
                DecisionInput(
                    itemId: $0.itemId,
                    title: $0.title,
                    reason: $0.reason,
                    status: $0.status.rawValue,
                    evidenceLinks: $0.evidenceLinks
                )
            }
        )
        return try await execute(requireWrite: true) { context in
            let response: ResponseBody = try await api.post(
                baseURL: context.profile.baseURL,
                path: "/api/bots/\(encodedBot)/dashboard/decisions",
                body: body,
                bearerToken: context.token
            )
            return response.decisionItems
        }
    }

    public func deleteDashboard(botId: String) async throws -> BotDashboardSnapshot {
        let encodedBot = try segment(botId, field: "botId")
        return try await execute(requireWrite: true) { context in
            let _: BotDashboardSnapshot = try await api.post(
                baseURL: context.profile.baseURL,
                path: "/api/bots/\(encodedBot)/dashboard/delete",
                body: EmptyBody(),
                bearerToken: context.token
            )
            return try await api.get(
                baseURL: context.profile.baseURL,
                path: "/api/bots/\(encodedBot)/dashboard",
                bearerToken: context.token
            )
        }
    }

    public func restoreDashboard(botId: String) async throws -> BotDashboardSnapshot {
        struct RestoreReceipt: Decodable, Sendable {
            let ok: Bool?
        }
        let encodedBot = try segment(botId, field: "botId")
        return try await execute(requireWrite: true) { context in
            let _: RestoreReceipt = try await api.post(
                baseURL: context.profile.baseURL,
                path: "/api/bots/\(encodedBot)/dashboard/restore",
                body: EmptyBody(),
                bearerToken: context.token
            )
            return try await api.get(
                baseURL: context.profile.baseURL,
                path: "/api/bots/\(encodedBot)/dashboard",
                bearerToken: context.token
            )
        }
    }

    public func revokeDashboard(botId: String) async throws {
        struct RevokeReceipt: Decodable, Sendable {
            let ok: Bool?
        }
        let encodedBot = try segment(botId, field: "botId")
        try await execute(requireWrite: true) { context in
            let _: RevokeReceipt = try await api.post(
                baseURL: context.profile.baseURL,
                path: "/api/bots/\(encodedBot)/dashboard/revoke",
                body: EmptyBody(),
                bearerToken: context.token
            )
        }
    }

    public func fetchTone(botId: String) async throws -> BotToneFile? {
        struct ResponseBody: Decodable, Sendable {
            let tone: BotToneFile?
        }
        let encodedBot = try segment(botId, field: "botId")
        return try await execute(requireWrite: false) { context in
            let response: ResponseBody = try await api.get(
                baseURL: context.profile.baseURL,
                path: "/api/bots/\(encodedBot)/tone",
                bearerToken: context.token
            )
            return response.tone
        }
    }

    public func saveTone(botId: String, fileName: String, content: String) async throws -> BotToneFile {
        struct RequestBody: Encodable, Sendable {
            let fileName: String
            let content: String
        }
        struct ResponseBody: Decodable, Sendable {
            let tone: BotToneFile
        }
        let trimmedContent = content.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmedContent.isEmpty else {
            throw DomainError.invalidInput("말투 지침 내용을 입력해 주세요.")
        }
        let cleanName = fileName.trimmingCharacters(in: .whitespacesAndNewlines)
        let resolvedName = cleanName.isEmpty ? "tone.md" : cleanName
        let encodedBot = try segment(botId, field: "botId")
        return try await execute(requireWrite: true) { context in
            let response: ResponseBody = try await api.put(
                baseURL: context.profile.baseURL,
                path: "/api/bots/\(encodedBot)/tone",
                body: RequestBody(fileName: resolvedName, content: content),
                bearerToken: context.token
            )
            return response.tone
        }
    }

    public func deleteTone(botId: String) async throws -> Bool {
        struct ResponseBody: Decodable, Sendable {
            let removed: Bool?
        }
        let encodedBot = try segment(botId, field: "botId")
        return try await execute(requireWrite: true) { context in
            let response: ResponseBody = try await api.delete(
                baseURL: context.profile.baseURL,
                path: "/api/bots/\(encodedBot)/tone",
                bearerToken: context.token
            )
            return response.removed ?? true
        }
    }

    public func listPages(botId: String) async throws -> [BotPageSummary] {
        struct ResponseBody: Decodable, Sendable {
            let pages: [BotPageSummary]?
            let items: [BotPageSummary]?
        }
        let encodedBot = try segment(botId, field: "botId")
        return try await execute(requireWrite: false) { context in
            let response: ResponseBody = try await api.get(
                baseURL: context.profile.baseURL,
                path: "/api/bots/\(encodedBot)/pages",
                bearerToken: context.token,
                cachePolicy: .reloadIgnoringLocalCacheData
            )
            return response.pages ?? response.items ?? []
        }
    }

    public func fetchPageBundle(botId: String, pageId: String) async throws -> BotPageBundleResponse {
        let encodedBot = try segment(botId, field: "botId")
        let encodedPage = try segment(pageId, field: "pageId")
        return try await execute(requireWrite: false) { context in
            let requestedAt = Date()
            let requestedInstant = ContinuousClock.now
            let reply = try await api.getData(
                baseURL: context.profile.baseURL,
                path: "/api/bots/\(encodedBot)/pages/\(encodedPage)/bundle",
                bearerToken: context.token,
                accept: "application/json",
                cachePolicy: .reloadIgnoringLocalCacheData
            )
            var bundle = try api.decode(BotPageBundleResponse.self, from: reply.data)
            bundle.deadline = BotPageDeadline(
                expiresAt: bundle.page.expiresAt,
                serverDate: reply.response.value(forHTTPHeaderField: "Date").flatMap(BotPageDeadline.serverDate),
                requestedAt: requestedAt,
                requestedInstant: requestedInstant
            )
            return bundle
        }
    }

    public func revokePage(botId: String, pageId: String) async throws {
        struct RevokeReceipt: Decodable, Sendable {
            let pageId: String?
            let revokedAt: Int64?
        }
        let encodedBot = try segment(botId, field: "botId")
        let encodedPage = try segment(pageId, field: "pageId")
        try await execute(requireWrite: true) { context in
            let _: RevokeReceipt = try await api.post(
                baseURL: context.profile.baseURL,
                path: "/api/bots/\(encodedBot)/pages/\(encodedPage)/revoke",
                body: EmptyBody(),
                bearerToken: context.token
            )
        }
    }

    public func listMemoryNotes(botId: String, includeInactive: Bool) async throws -> [BotMemoryNote] {
        struct ResponseBody: Decodable, Sendable {
            let notes: [BotMemoryNote]?
            let items: [BotMemoryNote]?
        }
        let encodedBot = try segment(botId, field: "botId")
        return try await execute(requireWrite: false) { context in
            let response: ResponseBody = try await api.get(
                baseURL: context.profile.baseURL,
                path: "/api/bots/\(encodedBot)/memory",
                queryItems: [URLQueryItem(name: "includeInactive", value: includeInactive ? "true" : "false")],
                bearerToken: context.token,
                cachePolicy: .reloadIgnoringLocalCacheData
            )
            return response.notes ?? response.items ?? []
        }
    }

    public func fetchMemoryPack(botId: String, scopeRef: String?) async throws -> BotMemoryPackSnapshot {
        let encodedBot = try segment(botId, field: "botId")
        var queryItems: [URLQueryItem] = []
        if let cleanScope = scopeRef?.trimmingCharacters(in: .whitespacesAndNewlines), !cleanScope.isEmpty {
            queryItems.append(URLQueryItem(name: "scopeRef", value: cleanScope))
        }
        return try await execute(requireWrite: false) { context in
            try await api.get(
                baseURL: context.profile.baseURL,
                path: "/api/bots/\(encodedBot)/memory/pack",
                queryItems: queryItems,
                bearerToken: context.token,
                cachePolicy: .reloadIgnoringLocalCacheData
            )
        }
    }

    public func createMemoryNote(botId: String, input: BotMemoryCreateInput) async throws -> BotMemoryNote {
        struct RequestBody: Encodable, Sendable {
            let title: String
            let body: String
            let pinned: Bool
            let priority: Int
            let sourceRef: String?
            let scopeRef: String?
        }
        let cleanTitle = input.title.trimmingCharacters(in: .whitespacesAndNewlines)
        let cleanBody = input.body.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !cleanTitle.isEmpty, !cleanBody.isEmpty else {
            throw DomainError.invalidInput("기억 제목과 내용을 모두 입력해 주세요.")
        }
        let encodedBot = try segment(botId, field: "botId")
        let response: MemoryNoteEnvelope = try await execute(requireWrite: true) { context in
            try await api.post(
                baseURL: context.profile.baseURL,
                path: "/api/bots/\(encodedBot)/memory",
                body: RequestBody(
                    title: cleanTitle,
                    body: cleanBody,
                    pinned: input.pinned,
                    priority: input.priority,
                    sourceRef: Self.normalizedOptional(input.sourceRef),
                    scopeRef: Self.normalizedOptional(input.scopeRef)
                ),
                bearerToken: context.token
            )
        }
        return response.resolved
    }

    public func updateMemoryNote(
        botId: String,
        noteId: String,
        input: BotMemoryUpdateInput
    ) async throws -> BotMemoryNote {
        struct RequestBody: Encodable, Sendable {
            let expectedRev: Int
            let title: String
            let body: String
            let pinned: Bool
            let priority: Int
            let sourceRef: String?
            let scopeRef: String?
        }
        let cleanTitle = input.title.trimmingCharacters(in: .whitespacesAndNewlines)
        let cleanBody = input.body.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !cleanTitle.isEmpty, !cleanBody.isEmpty else {
            throw DomainError.invalidInput("기억 제목과 내용을 모두 입력해 주세요.")
        }
        let encodedBot = try segment(botId, field: "botId")
        let encodedNote = try segment(noteId, field: "noteId")
        let response: MemoryNoteEnvelope = try await execute(requireWrite: true) { context in
            try await api.patch(
                baseURL: context.profile.baseURL,
                path: "/api/bots/\(encodedBot)/memory/\(encodedNote)",
                body: RequestBody(
                    expectedRev: input.expectedRev,
                    title: cleanTitle,
                    body: cleanBody,
                    pinned: input.pinned,
                    priority: input.priority,
                    sourceRef: Self.normalizedOptional(input.sourceRef),
                    scopeRef: Self.normalizedOptional(input.scopeRef)
                ),
                bearerToken: context.token
            )
        }
        return response.resolved
    }

    public func approveMemoryProposal(
        botId: String,
        noteId: String,
        input: BotMemoryApproveInput
    ) async throws -> BotMemoryNote {
        struct RequestBody: Encodable, Sendable {
            let expectedRev: Int
            let expectedBodySha256: String
            let editedTitle: String?
            let editedBody: String?
            let pinned: Bool
            let priority: Int
            let scopeRef: String?
        }
        let encodedBot = try segment(botId, field: "botId")
        let encodedNote = try segment(noteId, field: "noteId")
        let response: MemoryNoteEnvelope = try await execute(requireWrite: true) { context in
            try await api.post(
                baseURL: context.profile.baseURL,
                path: "/api/bots/\(encodedBot)/memory/\(encodedNote)/approve",
                body: RequestBody(
                    expectedRev: input.expectedRev,
                    expectedBodySha256: input.expectedBodySha256,
                    editedTitle: Self.normalizedOptional(input.editedTitle),
                    editedBody: Self.normalizedOptional(input.editedBody),
                    pinned: input.pinned,
                    priority: input.priority,
                    scopeRef: Self.normalizedOptional(input.scopeRef)
                ),
                bearerToken: context.token
            )
        }
        return response.resolved
    }

    private struct MemoryNoteEnvelope: Decodable, Sendable {
        let resolved: BotMemoryNote

        private enum CodingKeys: String, CodingKey {
            case note
        }

        init(from decoder: Decoder) throws {
            let container = try decoder.container(keyedBy: CodingKeys.self)
            if let nested = try container.decodeIfPresent(BotMemoryNote.self, forKey: .note) {
                self.resolved = nested
            } else {
                self.resolved = try BotMemoryNote(from: decoder)
            }
        }
    }

    public func forgetMemoryNote(botId: String, noteId: String, expectedRev: Int) async throws {
        struct ForgetReceipt: Decodable, Sendable {
            let noteId: String?
            let status: String?
        }
        let encodedBot = try segment(botId, field: "botId")
        let encodedNote = try segment(noteId, field: "noteId")
        try await execute(requireWrite: true) { context in
            let _: ForgetReceipt = try await api.delete(
                baseURL: context.profile.baseURL,
                path: "/api/bots/\(encodedBot)/memory/\(encodedNote)",
                queryItems: [URLQueryItem(name: "expectedRev", value: String(expectedRev))],
                bearerToken: context.token
            )
        }
    }

    private func execute<T: Sendable>(
        requireWrite: Bool,
        operation: (HostRequestContext) async throws -> T
    ) async throws -> T {
        let context: HostRequestContext
        if let boundHost {
            context = try await profileStore.boundRequestContext(for: boundHost, requireWrite: requireWrite)
        } else {
            let active = try await profileStore.activeRequestContext()
            if requireWrite && active.profile.scope != .standard {
                throw DomainError.serverRefused(code: "mobile_readonly", message: "읽기 전용 연결에서는 변경할 수 없습니다.")
            }
            context = active
        }
        return try await profileStore.executeIsolated(context: context, operation: operation)
    }

    private func segment(_ raw: String, field: String) throws -> String {
        guard let encoded = RemoteHostProfile.encodePathSegment(raw) else {
            throw DomainError.invalidInput("잘못된 \(field) 값입니다.")
        }
        return encoded
    }

    private static func normalizedOptional(_ value: String?) -> String? {
        guard let trimmed = value?.trimmingCharacters(in: .whitespacesAndNewlines), !trimmed.isEmpty else {
            return nil
        }
        return trimmed
    }
}
