import AgentFlowAGUI
import AgentFlowDomain
import Foundation

package struct TranscriptPage: Decodable, Sendable {
    package struct Hit: Decodable, Sendable, Identifiable {
        package let sessionId: String
        package let itemId: String
        package let snippet: String
        package var id: [String] { [sessionId, itemId] }

        package init(sessionId: String, itemId: String, snippet: String) {
            self.sessionId = sessionId
            self.itemId = itemId
            self.snippet = snippet
        }
    }
    package let hits: [Hit]
    package let nextCursor: String?
}

package struct WorkspaceClient: Sendable {
    let api: AgentFlowAPIClient
    let profiles: RemoteProfileStore
    let host: RemoteHostProfile
    let realtime: LiveDeskRoomRealtimeClient?

    init(
        api: AgentFlowAPIClient,
        profiles: RemoteProfileStore,
        host: RemoteHostProfile,
        realtime: LiveDeskRoomRealtimeClient? = nil
    ) {
        self.api = api
        self.profiles = profiles
        self.host = host
        self.realtime = realtime
    }

    func execute<T: Sendable>(
        write: Bool = false,
        operation: (HostRequestContext) async throws -> T
    ) async throws -> T {
        let context = try await profiles.boundRequestContext(for: host, requireWrite: write)
        return try await profiles.executeIsolated(context: context, operation: operation)
    }

    func segment(_ id: String) throws -> String {
        guard let value = RemoteHostProfile.encodePathSegment(id) else { throw DomainError.invalidInput("대상을 확인하세요.") }
        return value
    }

    package func search(_ query: String, projectId: String?, cursor: String?, includeArchived: Bool = false) async throws -> TranscriptPage {
        try await execute { context in
            var parameters = [
                URLQueryItem(name: "q", value: query),
                URLQueryItem(name: "includeArchived", value: includeArchived ? "true" : "false")
            ]
            if let projectId { parameters.append(URLQueryItem(name: "projectId", value: projectId)) }
            if let cursor { parameters.append(URLQueryItem(name: "cursor", value: cursor)) }
            return try await api.get(baseURL: context.profile.baseURL, path: "/api/search/transcripts", queryItems: parameters, bearerToken: context.token)
        }
    }

    package func archivedSessions(projectId: String) async throws -> [ProjectSessionSummary] {
        try await execute { context in
            let rows: [SnapshotResponseDTO.SessionDTO] = try await api.get(
                baseURL: context.profile.baseURL, path: "/api/sessions",
                queryItems: [URLQueryItem(name: "projectId", value: projectId), URLQueryItem(name: "archived", value: "true")],
                bearerToken: context.token
            )
            return rows.compactMap { dto in
                guard dto.projectId == projectId else { return nil }
                let session = DtoMapper.mapProjectSession(dto)
                return session.isArchived ? session : nil
            }
        }
    }

    package func setArchivedOutcome(_ archived: Bool, session: ProjectSessionSummary) async throws -> SessionArchiveOutcome {
        try await execute(write: true) { context in
            let action = archived ? "archive" : "unarchive"
            let receipt: ArchiveReceiptDTO = try await api.post(
                baseURL: context.profile.baseURL, path: "/api/sessions/\(try segment(session.id))/\(action)",
                body: EmptyBody(), bearerToken: context.token
            )
            let outcome = Wave3ParityMapper.mapArchiveReceipt(receipt)
            guard outcome.session.id == session.id, outcome.session.projectId == session.projectId,
                  outcome.session.isArchived == archived else { throw Self.mismatch }
            return outcome
        }
    }

    package func setArchived(_ archived: Bool, session: ProjectSessionSummary) async throws {
        _ = try await setArchivedOutcome(archived, session: session)
    }

    package func rename(_ session: ProjectSessionSummary, title: String) async throws {
        try await execute(write: true) { context in
            let result: SnapshotResponseDTO.SessionDTO = try await api.patch(
                baseURL: context.profile.baseURL, path: "/api/sessions/\(try segment(session.id))",
                body: ["title": title], bearerToken: context.token
            )
            guard result.id == session.id, result.projectId == session.projectId, result.title == title else { throw Self.mismatch }
        }
    }

    package func setSessionPinned(sessionId: String, pinned: Bool) async throws -> ProjectSessionSummary {
        try await execute(write: true) { context in
            let result: SnapshotResponseDTO.SessionDTO = try await api.patch(
                baseURL: context.profile.baseURL, path: "/api/sessions/\(try segment(sessionId))",
                body: ["pinned": pinned], bearerToken: context.token
            )
            guard result.id == sessionId else { throw Self.mismatch }
            return DtoMapper.mapProjectSession(result)
        }
    }

    package func register(path: String) async throws -> String {
        try await execute(write: true) { context in
            struct Registration: Decodable {
                struct Project: Decodable { let id: String }
                struct Kit: Decodable { let action: String }
                let project: Project
                let kit: Kit
            }
            struct Receipt: Decodable { let registration: Registration? }
            let receipt: Receipt = try await api.post(baseURL: context.profile.baseURL, path: "/api/af/project-add", body: ["path": path], bearerToken: context.token)
            guard let registration = receipt.registration, !registration.project.id.isEmpty else { throw Self.mismatch }
            guard registration.kit.action != "blocked" else {
                throw DomainError.serverRefused(code: "kit_upgrade_blocked", message: "끝나지 않은 작업이 있어 프로젝트를 준비할 수 없습니다.")
            }
            return registration.project.id
        }
    }

    package struct CreatedEmptyProject: Sendable, Equatable {
        package let id: String
        package let path: String
        package let projectMode: ProjectMode?
        package let isGitRepo: Bool?

        package init(id: String, path: String, projectMode: ProjectMode? = nil, isGitRepo: Bool? = nil) {
            self.id = id
            self.path = path
            self.projectMode = projectMode
            self.isGitRepo = isGitRepo
        }
    }

    package static let emptyProjectFallbackMessage = "빈 프로젝트를 만들지 못했어요. 잠시 후 다시 시도해 주세요."

    package static func isProjectFolderExists(_ error: Error) -> Bool {
        guard case DomainError.serverRefused(let code, _) = error else { return false }
        return code.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() == "project_folder_exists"
    }

    package static func emptyProjectErrorMessage(for error: Error) -> String {
        switch error {
        case DomainError.serverRefused(let rawCode, let message):
            let code = rawCode.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
            switch code {
            case "invalid_request":
                return "입력한 요청 형식이 올바르지 않아요. 프로젝트 이름과 저장 위치를 다시 확인해 주세요."
            case "invalid_project_name":
                return "프로젝트 이름을 다시 정해 주세요. 비우거나 점(.)으로 시작하거나 /, \\, .., 줄바꿈을 넣을 수 없고 255바이트까지 쓸 수 있어요."
            case "project_folder_unavailable":
                return "이 자리에 폴더를 만들 수 없어요. 홈 폴더와 저장 위치를 확인하거나 다른 폴더를 정해 주세요."
            case "project_folder_exists":
                return "같은 이름의 폴더가 이미 있어요. 목록을 다시 읽어 이미 생겼는지 확인해 주세요."
            case "project_create_failed":
                return "일반 프로젝트를 저장하지 못했어요. 잠시 후 다시 시도해 주세요."
            case "git_not_found":
                return "Desk 컴퓨터에 Git이 없어 프로젝트를 만들 수 없어요. Git을 설치한 뒤 다시 시도해 주세요."
            case "git_init_failed":
                return "빈 폴더의 Git 저장소를 준비하지 못했어요. 저장 위치 권한과 Git 상태를 확인한 뒤 다시 시도해 주세요."
            case "project_add_restricted":
                return "이 기기는 정해진 프로젝트만 쓸 수 있어 새 프로젝트를 만들 수 없어요. 컴퓨터에서 추가해 주세요."
            case "mobile_readonly", "readonly_forbidden":
                return "보기 전용으로 연결된 기기에서는 빈 프로젝트를 만들 수 없어요. 권한이 있는 기기에서 다시 시도해 주세요."
            case "forbidden", "owner_approval_required":
                return "권한이 없어 빈 프로젝트를 만들 수 없어요. 읽기 전용이 아닌 연결인지 확인해 주세요."
            case "project_add_failed", "kit_upgrade_blocked":
                let trimmed = message.trimmingCharacters(in: .whitespacesAndNewlines)
                return trimmed.isEmpty ? emptyProjectFallbackMessage : trimmed
            default:
                return emptyProjectFallbackMessage
            }
        case DomainError.transportFailure:
            return "Desk와 연결이 끊어져 결과를 확인하지 못했어요. 이미 만들어졌을 수 있으니 목록을 확인하거나 다시 시도해 주세요."
        case DomainError.unauthorized:
            return "연결 인증이 만료되었어요. 다시 연결한 뒤 시도해 주세요."
        case DomainError.noActiveProfile:
            return "연결된 Desk가 없어요. 기기를 먼저 연결해 주세요."
        default:
            return emptyProjectFallbackMessage
        }
    }

    package func createEmpty(
        name: String,
        parentDir: String? = nil,
        projectMode: ProjectMode? = nil
    ) async throws -> CreatedEmptyProject {
        if projectMode == .mixed {
            throw DomainError.serverRefused(
                code: "invalid_request",
                message: "혼합 프로젝트는 만든 뒤 범위를 정해 변경할 수 있어요."
            )
        }
        return try await execute(write: true) { context in
            struct Body: Encodable, Sendable {
                let name: String
                let parentDir: String?
                let projectMode: String?
            }
            struct Receipt: Decodable, Sendable {
                struct GeneralProject: Decodable, Sendable {
                    let id: String
                    let path: String
                    let isGitRepo: Bool?
                    let projectMode: String?
                    let codeScopeGlobs: [String]?
                }
                struct Registration: Decodable, Sendable {
                    struct Project: Decodable, Sendable {
                        let id: String
                        let path: String
                    }
                    struct Kit: Decodable, Sendable {
                        let action: String
                    }
                    let project: Project
                    let kit: Kit?
                }
                let code: Int?
                let stdout: String?
                let stderr: String?
                let timedOut: Bool?
                let error: ApiErrorEnvelope.Detail?
                let registration: Registration?
                let project: GeneralProject?
                let created: Bool?
            }
            let trimmedParent = parentDir?.trimmingCharacters(in: .whitespacesAndNewlines)
            let normalizedParent = trimmedParent?.isEmpty == false ? trimmedParent : nil
            let receipt: Receipt = try await api.post(
                baseURL: context.profile.baseURL,
                path: "/api/projects/empty",
                body: Body(name: name, parentDir: normalizedParent, projectMode: projectMode?.rawValue),
                bearerToken: context.token
            )
            if projectMode == .general {
                if let error = receipt.error {
                    let rawCode = error.code?.trimmingCharacters(in: .whitespacesAndNewlines)
                    let code = (rawCode?.isEmpty == false ? rawCode : nil) ?? "project_create_failed"
                    let reason = error.message?.trimmingCharacters(in: .whitespacesAndNewlines)
                    throw DomainError.serverRefused(
                        code: code,
                        message: (reason?.isEmpty == false ? reason : nil) ?? Self.emptyProjectFallbackMessage
                    )
                }
                guard let project = receipt.project,
                      receipt.created == true,
                      ProjectMode.parse(project.projectMode) == .general,
                      !project.id.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty,
                      !project.path.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else {
                    throw Self.mismatch
                }
                return CreatedEmptyProject(
                    id: project.id,
                    path: project.path,
                    projectMode: .general,
                    isGitRepo: project.isGitRepo
                )
            }
            if receipt.timedOut == true {
                throw DomainError.serverRefused(
                    code: "project_add_failed",
                    message: "시간 안에 끝나지 않았어요. 목록을 다시 확인해 주세요."
                )
            }
            guard receipt.code == 0 else {
                let reason = [receipt.error?.message, receipt.stderr, receipt.stdout]
                    .compactMap { $0?.trimmingCharacters(in: .whitespacesAndNewlines) }
                    .first(where: { !$0.isEmpty })
                    ?? (receipt.code.map { "프로젝트를 등록하지 못했어요. (종료 코드 \($0))" }
                        ?? "프로젝트 등록 결과를 확인하지 못했어요.")
                let rawCode = receipt.error?.code?.trimmingCharacters(in: .whitespacesAndNewlines)
                let code = (rawCode?.isEmpty == false ? rawCode : nil) ?? "project_add_failed"
                throw DomainError.serverRefused(code: code, message: reason)
            }
            guard let registration = receipt.registration,
                  !registration.project.id.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty,
                  !registration.project.path.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else {
                throw Self.mismatch
            }
            guard registration.kit?.action != "blocked" else {
                throw DomainError.serverRefused(
                    code: "kit_upgrade_blocked",
                    message: "끝나지 않은 작업이 있어 프로젝트를 준비할 수 없어요."
                )
            }
            return CreatedEmptyProject(
                id: registration.project.id,
                path: registration.project.path,
                projectMode: projectMode,
                isGitRepo: projectMode == .coding ? true : nil
            )
        }
    }

    private static let mismatch = DomainError.invalidInput("변경 결과를 확인하지 못했습니다. 새로고침 후 다시 확인하세요.")

    package enum ProjectChange: Sendable {
        case name(String)
        case pinned(Bool)
        case defaults(provider: String?, model: String?, effort: String?)
    }

    package func update(_ projectId: String, change: ProjectChange) async throws {
        try await execute(write: true) { context in
            let patch: [String: JsonValue]
            switch change {
            case .name(let name): patch = ["name": .string(name)]
            case .pinned(let pinned): patch = ["pinned": .bool(pinned)]
            case .defaults(let provider, let model, let effort):
                patch = ["defaultProvider": provider.map(JsonValue.string) ?? .null, "defaultModel": model.map(JsonValue.string) ?? .null, "defaultEffort": effort.map(JsonValue.string) ?? .null]
            }
            let result: [String: JsonValue] = try await api.patch(baseURL: context.profile.baseURL, path: "/api/projects/\(try segment(projectId))", body: patch, bearerToken: context.token)
            guard result["id"] == .string(projectId), patch.allSatisfy({ result[$0.key] == $0.value }) else { throw Self.mismatch }
        }
    }

    package func refreshGit(_ projectId: String, disconnect: Bool) async throws {
        try await execute(write: true) { context in
            let action = disconnect ? "disconnect-github" : "refresh"
            let result: SnapshotResponseDTO.ProjectDTO = try await api.post(baseURL: context.profile.baseURL, path: "/api/projects/\(try segment(projectId))/\(action)", body: EmptyBody(), bearerToken: context.token)
            guard result.id == projectId else { throw Self.mismatch }
        }
    }

    package func ensurePM(_ projectId: String) async throws -> ProjectSessionSummary {
        try await execute(write: true) { context in
            let result: OrchestratorSessionResponseDTO = try await api.post(
                baseURL: context.profile.baseURL, path: "/api/orchestration/projects/\(try segment(projectId))/pm",
                body: EmptyBody(), bearerToken: context.token
            )
            guard let session = result.session, session.projectId == projectId, session.role == "pm" else { throw Self.mismatch }
            return DtoMapper.mapProjectSession(session)
        }
    }

    package func models(_ sessionId: String) async throws -> [ComposerModel] {
        try await execute { context in
            let catalog: ComposerCatalogDTO = try await api.get(
                baseURL: context.profile.baseURL, path: "/api/sessions/\(try segment(sessionId))/chat-models", bearerToken: context.token
            )
            return catalog.models
        }
    }

    private struct VisionDocument: Decodable {
        let projectId: String
        let vision: String
    }

    package func vision(_ projectId: String) async throws -> String {
        try await execute { context in
            let result: VisionDocument = try await api.get(
                baseURL: context.profile.baseURL, path: "/api/projects/\(try segment(projectId))/vision", bearerToken: context.token
            )
            guard result.projectId == projectId else { throw Self.mismatch }
            return result.vision
        }
    }

    package func saveVision(_ projectId: String, original: String, draft: String) async throws {
        try await execute(write: true) { context in
            let encoded = try segment(projectId)
            let current: VisionDocument = try await api.get(
                baseURL: context.profile.baseURL, path: "/api/projects/\(encoded)/vision", bearerToken: context.token
            )
            try await profiles.verifyContextActive(context)
            guard current.projectId == projectId else { throw Self.mismatch }
            guard current.vision == original else {
                throw DomainError.invalidInput("다른 곳에서 비전을 변경했습니다. 초안을 복사한 뒤 다시 불러오세요.")
            }
            let result: VisionDocument = try await api.put(
                baseURL: context.profile.baseURL, path: "/api/projects/\(encoded)/vision",
                body: ["vision": draft], bearerToken: context.token
            )
            guard result.projectId == projectId, result.vision == draft else { throw Self.mismatch }
        }
    }

    package struct ModelSettings: Decodable, Sendable {
        package struct ImageOptions: Decodable, Sendable {
            package let engine: String?
            package let defaultSize: String?
            package let quality: String?
            package let dailyCap: Int?
        }
        package struct UtilityOptions: Decodable, Sendable {
            package let provider: String?
            package let model: String?
        }
        package struct RoleDefaults: Decodable, Sendable {
            package let orchestrator: UtilityOptions?
            package let pm: UtilityOptions?
        }
        package let roles: RoleDefaults?
        package let imageGeneration: ImageOptions?
        package let utilityModelAvailable: Bool
        package let utilityModel: UtilityOptions?
        package let parallelReviewAvailable: Bool

        private enum Key: String, CodingKey {
            case settings, providers, imageGeneration, utilityModel, capabilities, schema, items, state
            case utilityFlag = "settings.utility_model"
            case parallelReviewFlag = "af.parallel_review"
        }

        package init(from decoder: Decoder) throws {
            let snapshot = try decoder.container(keyedBy: Key.self)
            let settings = try snapshot.nestedContainer(keyedBy: Key.self, forKey: .settings)
            roles = try? settings.decode(RoleDefaults.self, forKey: .providers)
            imageGeneration = try settings.decodeIfPresent(ImageOptions.self, forKey: .imageGeneration)
            if let capabilities = try? snapshot.nestedContainer(keyedBy: Key.self, forKey: .capabilities),
               (try? capabilities.decode(Int.self, forKey: .schema)) == 1,
               let items = try? capabilities.nestedContainer(keyedBy: Key.self, forKey: .items) {
                let utilityState = (try? items.nestedContainer(keyedBy: Key.self, forKey: .utilityFlag))
                    .flatMap { try? $0.decode(String.self, forKey: .state) }
                if utilityState == "available" {
                    utilityModelAvailable = true
                    utilityModel = try settings.decodeIfPresent(UtilityOptions.self, forKey: .utilityModel)
                } else {
                    utilityModelAvailable = false
                    utilityModel = nil
                }
                let reviewState = (try? items.nestedContainer(keyedBy: Key.self, forKey: .parallelReviewFlag))
                    .flatMap { try? $0.decode(String.self, forKey: .state) }
                parallelReviewAvailable = reviewState == "available"
            } else {
                utilityModelAvailable = false
                utilityModel = nil
                parallelReviewAvailable = false
            }
        }
    }

    package func modelSettings() async throws -> ModelSettings {
        try await execute { context in
            try await api.get(baseURL: context.profile.baseURL, path: "/api/snapshot", bearerToken: context.token)
        }
    }

    package func addAccount(_ provider: ProviderId, label: String) async throws {
        try await execute(write: true) { context in
            let validation = AccountNameRules.validate(label, existingNames: [])
            guard case .valid(let name) = validation else {
                throw DomainError.invalidInput(validation.message ?? AccountNameRules.emptyMessage)
            }
            let body: [String: JsonValue] = [
                "providerKind": .string(provider.wire),
                "label": .string(name),
                "displayAlias": .string(name),
                "authMode": .string("subscription_cli"),
                "profileIsolation": .string("isolated_dir"),
                "enabled": .bool(false),
            ]
            let receipt: ProviderAccountEnvelopeDTO = try await api.post(baseURL: context.profile.baseURL, path: "/api/provider-accounts", body: body, bearerToken: context.token)
            guard let account = receipt.account, account.providerKind == provider.wire, account.label == name, account.enabled == false else { throw Self.mismatch }
        }
    }

    package func workItemsRepository() -> LiveSessionWorkItemsRepository {
        LiveSessionWorkItemsRepository(api: api, profileStore: profiles, boundHost: host)
    }

    package func swarmBatchRepository() -> LiveSwarmBatchClient {
        LiveSwarmBatchClient(api: api, profileStore: profiles, boundHost: host)
    }

    package func pmWorkTasksRepository() -> LivePmWorkTasksClient {
        LivePmWorkTasksClient(api: api, profileStore: profiles, boundHost: host)
    }

    package func secretRequestClient() -> LiveSecretRequestClient {
        LiveSecretRequestClient(api: api, profileStore: profiles, boundHost: host)
    }

    package func liveSurfaceClient() -> LiveSurfaceClient {
        LiveSurfaceClient(api: api, profileStore: profiles, boundHost: host)
    }

    package func botDashboardMemoryClient() -> LiveBotDashboardMemoryClient {
        LiveBotDashboardMemoryClient(api: api, profileStore: profiles, boundHost: host, realtime: realtime)
    }

    package func starterIssuesRepository() -> LiveStarterIssuesRepository {
        LiveStarterIssuesRepository(api: api, profileStore: profiles)
    }

    private struct StarterCapabilitiesEnvelope: Decodable {
        struct Capabilities: Decodable {
            struct Item: Decodable {
                let state: String?
            }
            let schema: Int?
            let items: [String: Item]?
        }
        let capabilities: Capabilities?
    }

    package func starterIssuesSupported() async throws -> Bool {
        try await execute { context in
            let envelope: StarterCapabilitiesEnvelope = try await api.get(
                baseURL: context.profile.baseURL,
                path: "/api/snapshot",
                bearerToken: context.token
            )
            let state = envelope.capabilities?.items?[StarterIssuesContract.capabilityId]?.state
            return StarterIssuesDraftPolicy.isCapabilitySupported(
                schema: envelope.capabilities?.schema,
                capabilityState: state
            )
        }
    }

    package struct CreateGeneralSessionRequest: Encodable, Sendable {
        package let projectId: String
        package let role: String
        package let provider: String?
        package let accountId: String?
        package let input: SendSessionMessageRequestDTO.InputDTO
        package let clientMessageId: String
        package let requestId: String
        package let quoteRefs: [QuoteRef]?
        package let excludeMemoryIds: [String]?
        package let issue: SessionIssueLink?
        package let workKey: String?
    }

    private struct CreateGeneralSessionReceipt: Decodable {
        let session: SnapshotResponseDTO.SessionDTO
        let plannedMemoryIds: [String]?
    }

    package static func buildCreateGeneralSessionRequest(
        projectId: String,
        prompt: String,
        attachments: [ChatAttachmentDraft],
        requestId: String,
        quoteRefs: [QuoteRef] = [],
        excludeMemoryIds: [String] = [],
        provider: String? = nil,
        accountId: String? = nil,
        issue: SessionIssueLink? = nil,
        workKey: String? = nil
    ) throws -> (body: CreateGeneralSessionRequest, usesRecall: Bool) {
        let trimmedPrompt = prompt.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmedPrompt.isEmpty || !attachments.isEmpty else {
            throw DomainError.invalidInput("보낼 내용을 입력하거나 첨부 파일을 추가해 주세요.")
        }
        let encodedAttachments = attachments.isEmpty ? nil : attachments.map(ChatAttachmentUploadDTO.init)
        let canonicalQuotes = ConversationRecallPolicy.canonicalizeQuoteRefs(quoteRefs)
        let cleanExcludes = try ConversationRecallPolicy.validateExcludeMemoryIds(excludeMemoryIds)
        let usesRecall = !canonicalQuotes.isEmpty || !cleanExcludes.isEmpty
        let cleanProvider = provider?.trimmingCharacters(in: .whitespacesAndNewlines)
        let cleanAccountId = accountId?.trimmingCharacters(in: .whitespacesAndNewlines)
        let cleanIssue = issue.flatMap { ($0.number > 0 && !$0.repo.isEmpty) ? $0 : nil }
        let cleanWorkKey = workKey?.trimmingCharacters(in: .whitespacesAndNewlines)
        let body = CreateGeneralSessionRequest(
            projectId: projectId,
            role: "worker",
            provider: cleanProvider?.isEmpty == false ? cleanProvider : nil,
            accountId: cleanAccountId?.isEmpty == false ? cleanAccountId : nil,
            input: SendSessionMessageRequestDTO.InputDTO(
                text: trimmedPrompt,
                attachments: encodedAttachments
            ),
            clientMessageId: requestId,
            requestId: requestId,
            quoteRefs: canonicalQuotes.isEmpty ? nil : canonicalQuotes,
            excludeMemoryIds: cleanExcludes.isEmpty ? nil : cleanExcludes,
            issue: cleanIssue,
            workKey: cleanWorkKey?.isEmpty == false ? cleanWorkKey : nil
        )
        return (body, usesRecall)
    }

    package func createGeneralSession(
        projectId: String,
        prompt: String,
        attachments: [ChatAttachmentDraft],
        requestId: String,
        quoteRefs: [QuoteRef] = [],
        excludeMemoryIds: [String] = [],
        provider: String? = nil,
        accountId: String? = nil,
        issue: SessionIssueLink? = nil,
        workKey: String? = nil
    ) async throws -> ProjectSessionSummary {
        let built = try Self.buildCreateGeneralSessionRequest(
            projectId: projectId,
            prompt: prompt,
            attachments: attachments,
            requestId: requestId,
            quoteRefs: quoteRefs,
            excludeMemoryIds: excludeMemoryIds,
            provider: provider,
            accountId: accountId,
            issue: issue,
            workKey: workKey
        )
        return try await execute(write: true) { context in
            let receipt: CreateGeneralSessionReceipt = try await api.post(
                baseURL: context.profile.baseURL,
                path: "/api/sessions",
                body: built.body,
                bearerToken: context.token,
                classifyRecallSend: built.usesRecall
            )
            let mapped = DtoMapper.mapProjectSession(receipt.session)
            guard !mapped.id.isEmpty, mapped.projectId == projectId else {
                throw Self.mismatch
            }
            return mapped
        }
    }
}

extension WorkspaceClient {
    package struct ToolCatalog: Decodable, Sendable {
        package struct Entry: Decodable, Identifiable, Sendable {
            package struct Command: Decodable, Sendable {
                package let command: String
                package let args: [String]
            }

            package let id: String
            package let titleKo: String
            package let summaryKo: String
            package let publisher: String?
            package let transport: String
            package let riskTier: String
            package let commandTemplate: Command?
        }
        package let entries: [Entry]
    }

    package func toolCatalog() async throws -> ToolCatalog {
        try await execute { context in
            try await api.get(baseURL: context.profile.baseURL, path: "/api/mcp-marketplace/catalog", bearerToken: context.token)
        }
    }

    package func installedTools() async throws -> [McpInstallSummary] {
        try await execute { context in
            let dto: McpInstallsResponseDTO = try await api.get(baseURL: context.profile.baseURL, path: "/api/mcp-marketplace/installs", bearerToken: context.token)
            return dto.installs.map(DtoMapper.mapMcpInstall)
        }
    }

    package func channelAccounts() async throws -> [ConnectorHealthSummary] {
        try await execute { context in
            let dto: ConnectorsListResponseDTO = try await api.get(baseURL: context.profile.baseURL, path: "/api/connectors", bearerToken: context.token)
            return dto.connectors.map(DtoMapper.mapConnector)
        }
    }
}

extension WorkspaceClient {
    package struct WorkflowList: Decodable, Sendable {
        package struct Workflow: Decodable, Sendable, Identifiable {
            package struct Definition: Decodable, Sendable {
                package struct Step: Decodable, Sendable {
                    package let stepName: String
                    package let kind: String
                }
                package let steps: [Step]
            }

            package let workflowId: String
            package let botId: String
            package let name: String
            package let enabled: Bool
            package let skillIds: [String]
            package let definition: Definition
            package var id: String { workflowId }
        }

        package let botId: String
        package let workflows: [Workflow]
    }

    package func workflowList(for botId: String) async throws -> WorkflowList {
        try await execute { context in
            let data: WorkflowList = try await api.get(
                baseURL: context.profile.baseURL,
                path: "/api/bots/\(try segment(botId))/workflows",
                bearerToken: context.token
            )
            guard data.botId == botId, data.workflows.allSatisfy({ $0.botId == botId }),
                  Set(data.workflows.map(\.id)).count == data.workflows.count else { throw Self.mismatch }
            return data
        }
    }

    package func runHistory(for botId: String) async throws -> [WorkflowRunSummary] {
        try await execute { context in
            let data: WorkflowRunsResponseDTO = try await api.get(
                baseURL: context.profile.baseURL,
                path: "/api/bots/workflows",
                queryItems: [
                    URLQueryItem(name: "botId", value: botId),
                    URLQueryItem(name: "includeDelegation", value: "1")
                ],
                bearerToken: context.token
            )
            let rows = data.workflows.map(DtoMapper.mapWorkflowRun)
            guard rows.allSatisfy({ $0.botId == botId }), Set(rows.map(\.id)).count == rows.count else { throw Self.mismatch }
            return rows
        }
    }
}

extension WorkspaceClient {
    package enum ComposerDestination: Hashable, Sendable {
        case home
        case bot(String)
        case project(String)
        case session(String)

        package var hasFiles: Bool {
            switch self {
            case .project, .session: true
            case .home, .bot: false
            }
        }
    }

    package func composerEntries(
        for destination: ComposerDestination,
        slash: Bool,
        provider: String? = nil
    ) async throws -> [ComposerDirectoryEntry] {
        let path: String
        switch destination {
        case .home: path = "/api"
        case .project(let id): path = "/api/projects/\(try segment(id))"
        case .session(let id): path = "/api/sessions/\(try segment(id))"
        case .bot(let id): path = "/api/bots/\(try segment(id))"
        }
        return try await execute { context in
            func load<T: Decodable & Sendable>(_ suffix: String, query: [URLQueryItem] = []) async throws -> T {
                try await api.get(baseURL: context.profile.baseURL, path: path + suffix, queryItems: query, bearerToken: context.token)
            }
            if !slash {
                guard destination.hasFiles else { return [] }
                struct Entry: Decodable {
                    let path: String
                    let kind: String
                }
                struct Folder: Decodable { let entries: [Entry] }
                let folder: Folder = try await load("/files")
                return folder.entries.filter { $0.kind == "file" }.map { ComposerDirectoryEntry(name: $0.path, kind: .file) }
            }
            if case .bot(let id) = destination {
                struct Withdrawn: Decodable {
                    let reason: String?
                    let replacement: String?
                }
                struct Pin: Decodable {
                    let skillId: String
                    let name: String?
                    let withdrawn: Withdrawn?
                }
                struct Pinned: Decodable {
                    let botId: String
                    let skills: [Pin]
                }
                let pinned: Pinned = try await load("/skills")
                guard pinned.botId == id else { throw Self.mismatch }
                return pinned.skills.map { pin in
                    let name = pin.name.flatMap { $0.isEmpty ? nil : $0 } ?? pin.skillId
                    let withdrawnInfo: ComposerDirectoryWithdrawnInfo? = pin.withdrawn.map { info in
                        let reason = info.reason?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
                        let rawReplacement = info.replacement?.trimmingCharacters(in: .whitespacesAndNewlines)
                        let replacement = (rawReplacement?.isEmpty == false) ? rawReplacement : nil
                        return ComposerDirectoryWithdrawnInfo(
                            reason: reason.isEmpty ? "철회된 스킬이에요." : reason,
                            replacement: replacement
                        )
                    }
                    return ComposerDirectoryEntry(name: name, kind: .skill, withdrawn: withdrawnInfo)
                }
            }
            let requested = provider.flatMap { $0.isEmpty ? nil : $0 }
            let commands: [SlashDirectoryWireEntry] = try await load(
                "/commands",
                query: requested.map { [URLQueryItem(name: "provider", value: $0)] } ?? []
            )
            return SlashDirectoryCompat.entries(from: commands, provider: requested)
        }
    }
}

extension WorkspaceClient {
    package struct ProjectInspection: Sendable {
        package let branch: String?
        package let ahead: UInt64
        package let behind: UInt64
        package enum Changes: Sendable, Equatable {
            case clean, modified, partial, partialWithChanges

            package init(clean: Bool, truncated: Bool, hasFiles: Bool) {
                if truncated {
                    self = hasFiles ? .partialWithChanges : .partial
                } else {
                    self = clean && !hasFiles ? .clean : .modified
                }
            }
        }

        package let changes: Changes
        package let commandCount: Int
    }

    private struct WorkingTree: Decodable {
        let branch: String?
        let ahead: UInt64
        let behind: UInt64
        let clean: Bool
        let truncated: Bool
        let files: [JsonValue]?
    }

    package func projectInspection(projectID: String, session: ProjectSessionSummary) async throws -> ProjectInspection {
        guard session.projectId == projectID, !session.isArchived else { throw Self.mismatch }
        return try await execute { context in
            try Task.checkCancellation()
            let path = "/api/sessions/\(try segment(session.id))"
            let body = try await api.getData(
                baseURL: context.profile.baseURL, path: path, bearerToken: context.token, accept: "application/json"
            ).data
            let detail = try SessionDetailResponseDTO.isolatingGenuiBlocks(in: body) {
                try api.decode(SessionDetailResponseDTO.self, from: $0)
            }
            guard detail.session?.id == session.id, detail.session?.projectId == projectID,
                  let items = detail.items, items.allSatisfy({ $0.sessionId == nil || $0.sessionId == session.id }) else {
                throw Self.mismatch
            }
            try await profiles.verifyContextActive(context)
            try Task.checkCancellation()
            let git: WorkingTree = try await api.get(
                baseURL: context.profile.baseURL, path: path + "/git/status", bearerToken: context.token
            )
            try Task.checkCancellation()
            let commands = items.filter { item in
                let type = item.item?.objectValue?["type"]?.stringValue
                return type == "command_execution" || type == "commandExecution"
            }
            return ProjectInspection(
                branch: git.branch, ahead: git.ahead, behind: git.behind,
                changes: .init(clean: git.clean, truncated: git.truncated, hasFiles: git.files?.isEmpty == false),
                commandCount: commands.count
            )
        }
    }

    package struct IdleCompactionSettings: Sendable, Equatable {
        package static let defaultMinUsedPercent = 50
        package static let minUsedPercentRange = 40...90

        package let enabled: Bool
        package let minUsedPercent: Int

        package init(enabled: Bool, minUsedPercent: Int) {
            self.enabled = enabled
            self.minUsedPercent = minUsedPercent
        }
    }

    package struct PermissionLimitsSettings: Sendable, Equatable {
        package let ownerCap: String?
        package let unattendedCap: String?
        package let defaultAutonomy: String?

        package init(
            ownerCap: String? = nil,
            unattendedCap: String? = nil,
            defaultAutonomy: String? = nil
        ) {
            let cleanOwner = ownerCap?.trimmingCharacters(in: .whitespacesAndNewlines)
            let cleanUnattended = unattendedCap?.trimmingCharacters(in: .whitespacesAndNewlines)
            let cleanDefault = defaultAutonomy?.trimmingCharacters(in: .whitespacesAndNewlines)
            self.ownerCap = (cleanOwner?.isEmpty == false) ? cleanOwner : nil
            self.unattendedCap = (cleanUnattended?.isEmpty == false) ? cleanUnattended : nil
            self.defaultAutonomy = (cleanDefault?.isEmpty == false) ? cleanDefault : nil
        }
    }

    package func fetchPermissionLimitsSettings() async throws -> PermissionLimitsSettings {
        try await execute { context in
            let dto: DeskSettingsDTO = try await api.get(
                baseURL: context.profile.baseURL,
                path: "/api/settings",
                bearerToken: context.token
            )
            guard let autonomy = dto.autonomy else {
                return PermissionLimitsSettings()
            }
            let cleanOwner = autonomy.ownerCap?.trimmingCharacters(in: .whitespacesAndNewlines)
            let cleanUnattended = autonomy.unattendedCap?.trimmingCharacters(in: .whitespacesAndNewlines)
            return PermissionLimitsSettings(
                ownerCap: (cleanOwner?.isEmpty == false) ? cleanOwner : "full",
                unattendedCap: (cleanUnattended?.isEmpty == false) ? cleanUnattended : "full",
                defaultAutonomy: autonomy.default
            )
        }
    }

    package func fetchFollowupsSettings() async throws -> FollowupsSettings {
        try await execute { context in
            let dto: DeskSettingsDTO = try await api.get(
                baseURL: context.profile.baseURL,
                path: "/api/settings",
                bearerToken: context.token
            )
            return dto.followups?.domain ?? FollowupsSettings()
        }
    }

    package func fetchIdleCompactionSettings() async throws -> IdleCompactionSettings? {
        try await execute { context in
            let dto: DeskSettingsDTO = try await api.get(
                baseURL: context.profile.baseURL,
                path: "/api/settings",
                bearerToken: context.token
            )
            guard let compaction = dto.compaction,
                  let enabled = compaction.idleCompactEnabled,
                  let minUsed = compaction.idleCompactMinUsedPercent else {
                return nil
            }
            return IdleCompactionSettings(enabled: enabled, minUsedPercent: minUsed)
        }
    }

    package func updateIdleCompactionSettings(
        enabled: Bool,
        minUsedPercent: Int
    ) async throws -> IdleCompactionSettings {
        guard IdleCompactionSettings.minUsedPercentRange.contains(minUsedPercent) else {
            throw DomainError.invalidInput("기준 사용량은 40%에서 90% 사이 정수여야 합니다.")
        }
        return try await execute(write: true) { context in
            let body = IdleCompactionPatchRequestDTO(enabled: enabled, minUsedPercent: minUsedPercent)
            let dto: DeskSettingsDTO = try await api.patch(
                baseURL: context.profile.baseURL,
                path: "/api/settings",
                body: body,
                bearerToken: context.token
            )
            guard let compaction = dto.compaction,
                  let savedEnabled = compaction.idleCompactEnabled,
                  let savedMinUsed = compaction.idleCompactMinUsedPercent else {
                throw Self.mismatch
            }
            return IdleCompactionSettings(enabled: savedEnabled, minUsedPercent: savedMinUsed)
        }
    }

    package func workflowRunReplay(runId: String) async throws -> WorkflowRunReplayDetail {
        let encodedRun = try segment(runId)
        return try await execute { context in
            let dto: WorkflowRunStepsResponseDTO = try await api.get(
                baseURL: context.profile.baseURL,
                path: "/api/bots/workflows/\(encodedRun)/steps",
                queryItems: [URLQueryItem(name: "includeDelegation", value: "1")],
                bearerToken: context.token
            )
            return DtoMapper.mapWorkflowRunReplay(dto)
        }
    }

    package func workflowTrialDetail(botId: String, trialId: String) async throws -> WorkflowTrialDetail {
        let encodedBot = try segment(botId)
        let encodedTrial = try segment(trialId)
        return try await execute { context in
            let dto: WorkflowTrialResponseDTO = try await api.get(
                baseURL: context.profile.baseURL,
                path: "/api/bots/\(encodedBot)/workflow-trials/\(encodedTrial)",
                bearerToken: context.token
            )
            return DtoMapper.mapWorkflowTrial(dto.trial)
        }
    }

    package func projectSkillTrust(projectId: String) async throws -> ProjectSkillTrustSnapshot? {
        try await execute { context in
            let dto: ProjectSkillListResponseDTO = try await api.get(
                baseURL: context.profile.baseURL,
                path: "/api/agent-config/skills",
                queryItems: [URLQueryItem(name: "projectId", value: projectId)],
                bearerToken: context.token
            )
            return DtoMapper.mapProjectSkillTrust(dto)
        }
    }

    package func saveProjectSkillApprovals(
        projectId: String,
        approvals: [ProjectSkillApprovalEntry],
        expectedVersion: Int
    ) async throws {
        struct ProjectPatch: Encodable {
            let approvedSkills: [ProjectSkillApprovalEntry]
            let approvedSkillsVersion: Int
        }
        struct SettingsPatch: Encodable {
            let projects: [String: ProjectPatch]
        }
        try await execute(write: true) { context in
            let _: DeskSettingsDTO = try await api.patch(
                baseURL: context.profile.baseURL,
                path: "/api/settings",
                body: SettingsPatch(
                    projects: [
                        projectId: ProjectPatch(
                            approvedSkills: approvals,
                            approvedSkillsVersion: expectedVersion
                        )
                    ]
                ),
                bearerToken: context.token
            )
        }
    }

    package func providerModelsDiscovery() async throws -> [String: ProviderModelDiscoveryStatus] {
        try await execute { context in
            let dto: ProviderModelsListResponseDTO = try await api.get(
                baseURL: context.profile.baseURL,
                path: "/api/providers/models",
                bearerToken: context.token
            )
            var result: [String: ProviderModelDiscoveryStatus] = [:]
            for entry in dto.providers ?? [] {
                guard let id = entry.id?.trimmingCharacters(in: .whitespacesAndNewlines),
                      !id.isEmpty,
                      let status = entry.capabilities?.modelDiscoveryStatus else {
                    continue
                }
                result[id.lowercased()] = status
            }
            return result
        }
    }
}
