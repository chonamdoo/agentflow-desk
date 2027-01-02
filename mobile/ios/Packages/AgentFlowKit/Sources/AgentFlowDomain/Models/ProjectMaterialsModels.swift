import Foundation

public enum PhaseBCapabilityContract {
    public static let schemaVersion = 1
    public static let projectsModes = "projects.modes"
    public static let projectsMaterials = "projects.materials"
    public static let sessionsMaterialRefGuard = "sessions.material_ref_guard"
    public static let botsResultChecklists = "bots.result_checklists"
    public static let sessionsInlineReports = "sessions.inline_reports"
    public static let sessionsCompletionChecks = "sessions.completion_checks"
    public static let sessionsSideChat = "sessions.side_chat"
    public static let sessionsPromote = "sessions.promote"
    public static let sessionsCheckpoints = "sessions.checkpoints"
    public static let sessionsPmWorkTasks = "sessions.pm_work_tasks"
    public static let sessionsSchedules = "sessions.schedules"
    public static let sessionsHandoff = "sessions.handoff"
    public static let sessionsAgents = "sessions.agents"
    public static let providersMultiAccountLogin = "providers.multi_account_login"
    public static let remoteEncrypted = "remote.encrypted"
    public static let botsWorkflowTrials = "bots.workflow_trials"
}

public enum ServerCapabilityAvailability: Sendable, Equatable, Hashable {
    case available
    case unavailable(reason: String?)

    public var isAvailable: Bool {
        self == .available
    }
}

public struct PhaseBServerCapabilities: Sendable, Equatable, Hashable {
    public let schema: Int?
    public let projectsModes: ServerCapabilityAvailability
    public let projectsMaterials: ServerCapabilityAvailability
    public let sessionsMaterialRefGuard: ServerCapabilityAvailability
    public let botsResultChecklists: ServerCapabilityAvailability
    public let sessionsInlineReports: ServerCapabilityAvailability
    public let sessionsCompletionChecks: ServerCapabilityAvailability
    public let sessionsSideChat: ServerCapabilityAvailability
    public let sessionsPromote: ServerCapabilityAvailability
    public let sessionsCheckpoints: ServerCapabilityAvailability
    public let sessionsPmWorkTasks: ServerCapabilityAvailability
    public let sessionsSchedules: ServerCapabilityAvailability
    public let sessionsHandoff: ServerCapabilityAvailability
    public let sessionsAgents: ServerCapabilityAvailability
    public let providersMultiAccountLogin: ServerCapabilityAvailability
    public let remoteEncrypted: ServerCapabilityAvailability
    public let botsWorkflowTrials: ServerCapabilityAvailability
    public let liveSurface: LiveSurfaceCapabilities

    public init(
        schema: Int? = nil,
        projectsModes: ServerCapabilityAvailability = .unavailable(reason: nil),
        projectsMaterials: ServerCapabilityAvailability = .unavailable(reason: nil),
        sessionsMaterialRefGuard: ServerCapabilityAvailability = .unavailable(reason: nil),
        botsResultChecklists: ServerCapabilityAvailability = .unavailable(reason: nil),
        sessionsInlineReports: ServerCapabilityAvailability = .unavailable(reason: nil),
        sessionsCompletionChecks: ServerCapabilityAvailability = .unavailable(reason: nil),
        sessionsSideChat: ServerCapabilityAvailability = .unavailable(reason: nil),
        sessionsPromote: ServerCapabilityAvailability = .unavailable(reason: nil),
        sessionsCheckpoints: ServerCapabilityAvailability = .unavailable(reason: nil),
        sessionsPmWorkTasks: ServerCapabilityAvailability = .unavailable(reason: nil),
        sessionsSchedules: ServerCapabilityAvailability = .unavailable(reason: nil),
        sessionsHandoff: ServerCapabilityAvailability = .unavailable(reason: nil),
        sessionsAgents: ServerCapabilityAvailability = .unavailable(reason: nil),
        providersMultiAccountLogin: ServerCapabilityAvailability = .unavailable(reason: nil),
        remoteEncrypted: ServerCapabilityAvailability = .unavailable(reason: nil),
        botsWorkflowTrials: ServerCapabilityAvailability = .unavailable(reason: nil),
        liveSurface: LiveSurfaceCapabilities = LiveSurfaceCapabilities()
    ) {
        self.schema = schema
        self.projectsModes = projectsModes
        self.projectsMaterials = projectsMaterials
        self.sessionsMaterialRefGuard = sessionsMaterialRefGuard
        self.botsResultChecklists = botsResultChecklists
        self.sessionsInlineReports = sessionsInlineReports
        self.sessionsCompletionChecks = sessionsCompletionChecks
        self.sessionsSideChat = sessionsSideChat
        self.sessionsPromote = sessionsPromote
        self.sessionsCheckpoints = sessionsCheckpoints
        self.sessionsPmWorkTasks = sessionsPmWorkTasks
        self.sessionsSchedules = sessionsSchedules
        self.sessionsHandoff = sessionsHandoff
        self.sessionsAgents = sessionsAgents
        self.providersMultiAccountLogin = providersMultiAccountLogin
        self.remoteEncrypted = remoteEncrypted
        self.botsWorkflowTrials = botsWorkflowTrials
        self.liveSurface = liveSurface
    }

    public static let unavailable = PhaseBServerCapabilities()

    public static let allAvailable = PhaseBServerCapabilities(
        schema: PhaseBCapabilityContract.schemaVersion,
        projectsModes: .available,
        projectsMaterials: .available,
        sessionsMaterialRefGuard: .available,
        botsResultChecklists: .available,
        sessionsInlineReports: .available,
        sessionsCompletionChecks: .available,
        sessionsSideChat: .available,
        sessionsPromote: .available,
        sessionsCheckpoints: .available,
        sessionsPmWorkTasks: .available,
        sessionsSchedules: .available,
        sessionsHandoff: .available,
        sessionsAgents: .available,
        providersMultiAccountLogin: .available
    )

    public var supportsProjectsModes: Bool {
        schema == PhaseBCapabilityContract.schemaVersion && projectsModes.isAvailable
    }

    public var supportsProjectsMaterials: Bool {
        schema == PhaseBCapabilityContract.schemaVersion && projectsMaterials.isAvailable
    }

    public var supportsMaterialRefGuard: Bool {
        schema == PhaseBCapabilityContract.schemaVersion && sessionsMaterialRefGuard.isAvailable
    }

    public var supportsBotsResultChecklists: Bool {
        schema == PhaseBCapabilityContract.schemaVersion && botsResultChecklists.isAvailable
    }

    public var supportsInlineReports: Bool {
        schema == PhaseBCapabilityContract.schemaVersion && sessionsInlineReports.isAvailable
    }

    public var supportsCompletionChecks: Bool {
        schema == PhaseBCapabilityContract.schemaVersion && sessionsCompletionChecks.isAvailable
    }

    public var supportsSideChat: Bool {
        schema == PhaseBCapabilityContract.schemaVersion && sessionsSideChat.isAvailable
    }

    public var supportsPromote: Bool {
        schema == PhaseBCapabilityContract.schemaVersion && sessionsPromote.isAvailable
    }

    public var supportsCheckpoints: Bool {
        schema == PhaseBCapabilityContract.schemaVersion && sessionsCheckpoints.isAvailable
    }

    public var supportsPmWorkTasks: Bool {
        schema == PhaseBCapabilityContract.schemaVersion && sessionsPmWorkTasks.isAvailable
    }

    public var supportsSessionSchedules: Bool {
        schema == PhaseBCapabilityContract.schemaVersion && sessionsSchedules.isAvailable
    }

    public var supportsSessionHandoff: Bool {
        schema == PhaseBCapabilityContract.schemaVersion && sessionsHandoff.isAvailable
    }

    public var supportsSessionAgents: Bool {
        schema == PhaseBCapabilityContract.schemaVersion && sessionsAgents.isAvailable
    }

    public var supportsMultiAccountLogin: Bool {
        schema == PhaseBCapabilityContract.schemaVersion && providersMultiAccountLogin.isAvailable
    }

    public var supportsRemoteEncrypted: Bool {
        schema == PhaseBCapabilityContract.schemaVersion && remoteEncrypted.isAvailable
    }

    public var remoteEncryptedUnavailableReason: String? {
        guard !supportsRemoteEncrypted else { return nil }
        if case .unavailable(let reason) = remoteEncrypted, let reason, !reason.isEmpty {
            return reason
        }
        return "disabled"
    }

    public var supportsWorkflowTrials: Bool {
        schema == PhaseBCapabilityContract.schemaVersion && botsWorkflowTrials.isAvailable
    }

    public static func resolve(
        schema: Int?,
        items: [String: ServerCapabilityAvailability]
    ) -> PhaseBServerCapabilities {
        guard schema == PhaseBCapabilityContract.schemaVersion else {
            return .unavailable
        }
        return PhaseBServerCapabilities(
            schema: schema,
            projectsModes: items[PhaseBCapabilityContract.projectsModes] ?? .unavailable(reason: nil),
            projectsMaterials: items[PhaseBCapabilityContract.projectsMaterials] ?? .unavailable(reason: nil),
            sessionsMaterialRefGuard: items[PhaseBCapabilityContract.sessionsMaterialRefGuard] ?? .unavailable(reason: nil),
            botsResultChecklists: items[PhaseBCapabilityContract.botsResultChecklists] ?? .unavailable(reason: nil),
            sessionsInlineReports: items[PhaseBCapabilityContract.sessionsInlineReports] ?? .unavailable(reason: nil),
            sessionsCompletionChecks: items[PhaseBCapabilityContract.sessionsCompletionChecks] ?? .unavailable(reason: nil),
            sessionsSideChat: items[PhaseBCapabilityContract.sessionsSideChat] ?? .unavailable(reason: nil),
            sessionsPromote: items[PhaseBCapabilityContract.sessionsPromote] ?? .unavailable(reason: nil),
            sessionsCheckpoints: items[PhaseBCapabilityContract.sessionsCheckpoints] ?? .unavailable(reason: nil),
            sessionsPmWorkTasks: items[PhaseBCapabilityContract.sessionsPmWorkTasks] ?? .unavailable(reason: nil),
            sessionsSchedules: items[PhaseBCapabilityContract.sessionsSchedules] ?? .unavailable(reason: nil),
            sessionsHandoff: items[PhaseBCapabilityContract.sessionsHandoff] ?? .unavailable(reason: nil),
            sessionsAgents: items[PhaseBCapabilityContract.sessionsAgents] ?? .unavailable(reason: nil),
            providersMultiAccountLogin: items[PhaseBCapabilityContract.providersMultiAccountLogin] ?? .unavailable(reason: nil),
            remoteEncrypted: items[PhaseBCapabilityContract.remoteEncrypted] ?? .unavailable(reason: "disabled"),
            botsWorkflowTrials: items[PhaseBCapabilityContract.botsWorkflowTrials] ?? .unavailable(reason: nil),
            liveSurface: LiveSurfaceCapabilities.from(schema: schema, items: items)
        )
    }
}

public enum ProjectMaterialKind: String, CaseIterable, Codable, Sendable, Equatable, Hashable {
    case document
    case notes
    case code
    case data
    case other

    public var labelKo: String {
        switch self {
        case .document:
            return "문서"
        case .notes:
            return "메모"
        case .code:
            return "코드"
        case .data:
            return "데이터"
        case .other:
            return "기타"
        }
    }
}

public struct MaterialRef: Codable, Sendable, Equatable, Hashable {
    public let id: String
    public let projectId: String
    public let sha256: String
    public let kind: ProjectMaterialKind

    public init(
        id: String,
        projectId: String,
        sha256: String,
        kind: ProjectMaterialKind
    ) {
        self.id = id
        self.projectId = projectId
        self.sha256 = sha256
        self.kind = kind
    }
}

public struct ProjectMaterialItem: Identifiable, Codable, Sendable, Equatable, Hashable {
    public let materialId: String
    public let projectId: String
    public let relPath: String
    public let title: String
    public let kind: ProjectMaterialKind
    public let sizeBytes: Int64
    public let mtime: String
    public let sha256: String
    public let excerpt: String
    public let truncated: Bool

    public var id: String { materialId }

    public var materialRef: MaterialRef {
        MaterialRef(
            id: materialId,
            projectId: projectId,
            sha256: sha256,
            kind: kind
        )
    }

    public init(
        materialId: String,
        projectId: String,
        relPath: String,
        title: String,
        kind: ProjectMaterialKind,
        sizeBytes: Int64,
        mtime: String,
        sha256: String,
        excerpt: String = "",
        truncated: Bool = false
    ) {
        self.materialId = materialId
        self.projectId = projectId
        self.relPath = relPath
        self.title = title
        self.kind = kind
        self.sizeBytes = max(0, sizeBytes)
        self.mtime = mtime
        self.sha256 = sha256
        self.excerpt = excerpt
        self.truncated = truncated
    }
}

public struct AttachedMaterialDraft: Codable, Sendable, Equatable, Hashable {
    public let ref: MaterialRef
    public let title: String
    public let relPath: String

    public init(ref: MaterialRef, title: String, relPath: String) {
        self.ref = ref
        self.title = title
        self.relPath = relPath
    }

    public init(item: ProjectMaterialItem) {
        self.ref = item.materialRef
        self.title = item.title
        self.relPath = item.relPath
    }
}

public struct ProjectMaterialListResult: Sendable, Equatable, Hashable {
    public let projectId: String
    public let items: [ProjectMaterialItem]
    public let truncated: Bool

    public init(
        projectId: String,
        items: [ProjectMaterialItem],
        truncated: Bool = false
    ) {
        self.projectId = projectId
        self.items = items
        self.truncated = truncated
    }
}

public struct ProjectMaterialPreview: Sendable, Equatable, Hashable {
    public let item: ProjectMaterialItem
    public let content: String?
    public let previewAvailable: Bool
    public let truncated: Bool

    public init(
        item: ProjectMaterialItem,
        content: String?,
        previewAvailable: Bool,
        truncated: Bool
    ) {
        self.item = item
        self.content = content
        self.previewAvailable = previewAvailable
        self.truncated = truncated
    }
}

public struct SessionIssueLink: Encodable, Sendable, Equatable, Hashable {
    public let number: Int
    public let repo: String
    public let title: String?

    public init(number: Int, repo: String, title: String? = nil) {
        self.number = number
        self.repo = repo.trimmingCharacters(in: .whitespacesAndNewlines)
        let trimmedTitle = title?.trimmingCharacters(in: .whitespacesAndNewlines)
        self.title = trimmedTitle?.isEmpty == false ? trimmedTitle : nil
    }
}

public struct CreateSessionInput: Sendable, Equatable, Hashable {
    public let projectId: String?
    public let text: String?
    public let title: String?
    public let role: String?
    public let model: ComposerModel?
    public let attachments: [ChatAttachmentDraft]
    public let materialRef: MaterialRef?
    public let issue: SessionIssueLink?
    public let workKey: String?

    public init(
        projectId: String? = nil,
        text: String? = nil,
        title: String? = nil,
        role: String? = nil,
        model: ComposerModel? = nil,
        attachments: [ChatAttachmentDraft] = [],
        materialRef: MaterialRef? = nil,
        issue: SessionIssueLink? = nil,
        workKey: String? = nil
    ) {
        self.projectId = projectId
        self.text = text
        self.title = title
        self.role = role
        self.model = model
        self.attachments = attachments
        self.materialRef = materialRef
        self.issue = issue
        self.workKey = workKey
    }
}

public enum MaterialSendRefusalKind: String, Sendable, Equatable, Hashable {
    case permissionDenied = "material_permission_denied"
    case projectForbidden = "project_forbidden"
    case readonlyForbidden = "readonly_forbidden"
    case unavailable = "material_unavailable"
    case versionMismatch = "material_version_mismatch"
    case recipientMismatch = "material_recipient_mismatch"
    case requestMismatch = "material_request_mismatch"
    case capabilityUnavailable = "capability_unavailable"

    public static func parse(code: String?) -> MaterialSendRefusalKind? {
        guard let raw = code?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased(),
              !raw.isEmpty else {
            return nil
        }
        switch raw {
        case "material_permission_denied":
            return .permissionDenied
        case "project_forbidden":
            return .projectForbidden
        case "readonly_forbidden", "mobile_readonly", "readonly_scope", "mobile_scope_denied", "mobile_forbidden":
            return .readonlyForbidden
        case "material_unavailable", "http_410":
            return .unavailable
        case "material_version_mismatch":
            return .versionMismatch
        case "material_recipient_mismatch":
            return .recipientMismatch
        case "material_request_mismatch":
            return .requestMismatch
        case "capability_unavailable":
            return .capabilityUnavailable
        default:
            return nil
        }
    }

    public static func parse(error: Error) -> MaterialSendRefusalKind? {
        guard let domainError = error as? DomainError else {
            return nil
        }
        switch domainError {
        case .serverRefused(let code, _):
            return parse(code: code)
        case .networkFailure(let message):
            let trimmed = message.trimmingCharacters(in: .whitespacesAndNewlines)
            if trimmed == "HTTP 410" {
                return .unavailable
            }
            return nil
        default:
            return nil
        }
    }

    public var userFacingMessageKo: String {
        switch self {
        case .permissionDenied:
            return "이 자료에는 접근하거나 전송할 권한이 없어요. 작성 중인 글과 첨부는 그대로 유지됩니다."
        case .projectForbidden:
            return "이 프로젝트에 접근할 권한이 없어요. 작성 중인 글과 첨부는 그대로 유지됩니다."
        case .readonlyForbidden:
            return "보기 전용 연결에서는 자료를 첨부해 보낼 수 없어요. 작성 중인 글과 첨부는 그대로 유지됩니다."
        case .unavailable:
            return "연결한 자료가 삭제되었거나 이동되어 찾을 수 없어요. 자료를 새로고침하거나 연결을 해제해 주세요."
        case .versionMismatch:
            return "선택한 뒤 자료 내용이 바뀌었어요. 자료를 새로고침해 최신 내용으로 다시 확인해 주세요."
        case .recipientMismatch:
            return "연결한 자료의 프로젝트와 보내려는 대상이 일치하지 않아요. 대상을 전환하거나 자료 연결을 해제해 주세요."
        case .requestMismatch:
            return "선택한 자료 종류와 요청 작업이 맞지 않아요. 요청 내용을 수정하거나 자료 연결을 해제해 주세요."
        case .capabilityUnavailable:
            return "현재 연결된 서버에서는 자료 참조 전송 검증을 지원하지 않아요. 자료 연결을 해제하면 일반 메시지로 보낼 수 있어요."
        }
    }

    public var suggestsRefreshMaterial: Bool {
        self == .versionMismatch || self == .unavailable
    }

    public var suggestsSwitchTarget: Bool {
        self == .recipientMismatch
    }

    public var suggestsUnlinkMaterial: Bool {
        true
    }
}

public struct BotResultChecklistItemState: Identifiable, Codable, Sendable, Equatable, Hashable {
    public let itemId: String
    public let checked: Bool
    public let updatedAt: String

    public var id: String { itemId }

    public init(itemId: String, checked: Bool, updatedAt: String) {
        self.itemId = itemId
        self.checked = checked
        self.updatedAt = updatedAt
    }
}

public struct BotResultChecklistSnapshot: Codable, Sendable, Equatable, Hashable {
    public let botId: String
    public let blockId: String
    public let conversationId: String?
    public let items: [BotResultChecklistItemState]
    public let isRunDoneTruth: Bool
    public let createsApproval: Bool

    public init(
        botId: String,
        blockId: String,
        conversationId: String?,
        items: [BotResultChecklistItemState],
        isRunDoneTruth: Bool = false,
        createsApproval: Bool = false
    ) {
        self.botId = botId
        self.blockId = blockId
        self.conversationId = conversationId
        self.items = items
        self.isRunDoneTruth = isRunDoneTruth
        self.createsApproval = createsApproval
    }

    public var checkedByItemId: [String: Bool] {
        Dictionary(items.map { ($0.itemId, $0.checked) }, uniquingKeysWith: { _, latest in latest })
    }

    public func isItemChecked(_ itemId: String, fallback: Bool = false) -> Bool {
        checkedByItemId[itemId] ?? fallback
    }

    public static func storageKey(botId: String, blockId: String) -> String {
        "\(botId)::\(blockId)"
    }
}

public enum BotResultChecklistValidator {
    public static let maxItemsPerBlock = 100
    public static let maxIdentifierLength = 128

    public static func isValidIdentifier(_ raw: String) -> Bool {
        guard !raw.isEmpty, raw.count <= maxIdentifierLength else {
            return false
        }
        return raw.unicodeScalars.allSatisfy { scalar in
            let v = scalar.value
            let isUpper = v >= 0x41 && v <= 0x5A
            let isLower = v >= 0x61 && v <= 0x7A
            let isDigit = v >= 0x30 && v <= 0x39
            let isAllowedPunct = scalar == "." || scalar == "_" || scalar == ":" || scalar == "-"
            return isUpper || isLower || isDigit || isAllowedPunct
        }
    }
}

public enum BotResultChecklistRefusalKind: String, Sendable, Equatable, Hashable {
    case invalidInput = "invalid_checklist_input"
    case readonlyForbidden = "readonly_forbidden"
    case projectForbidden = "project_forbidden"
    case conversationMismatch = "checklist_conversation_mismatch"
    case approvalBlockConflict = "checklist_approval_block_conflict"
    case capabilityUnavailable = "capability_unavailable"

    public static func parse(code: String?) -> BotResultChecklistRefusalKind? {
        guard let raw = code?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased(),
              !raw.isEmpty else {
            return nil
        }
        switch raw {
        case "invalid_checklist_input":
            return .invalidInput
        case "readonly_forbidden", "mobile_readonly", "readonly_scope", "mobile_scope_denied", "mobile_forbidden":
            return .readonlyForbidden
        case "project_forbidden", "forbidden":
            return .projectForbidden
        case "checklist_conversation_mismatch":
            return .conversationMismatch
        case "checklist_approval_block_conflict":
            return .approvalBlockConflict
        case "capability_unavailable":
            return .capabilityUnavailable
        default:
            return nil
        }
    }

    public var userFacingMessageKo: String {
        switch self {
        case .invalidInput:
            return "체크리스트 항목 형식이나 저장 개수 제한(최대 100개)을 확인해 주세요."
        case .readonlyForbidden:
            return "보기 전용 연결에서는 체크리스트 상태를 바꿀 수 없어요."
        case .projectForbidden:
            return "이 봇의 체크리스트를 변경할 권한이 없어요."
        case .conversationMismatch:
            return "다른 대화에 연결된 체크리스트여서 상태를 바꿀 수 없어요."
        case .approvalBlockConflict:
            return "승인 요청 카드에는 체크리스트를 저장할 수 없어요."
        case .capabilityUnavailable:
            return "현재 서버에서는 체크리스트 저장을 지원하지 않아요."
        }
    }
}

public struct ConnectionBoundaryTracker: Sendable, Equatable {
    public private(set) var lastProfileId: String?
    public private(set) var lastEnvironmentId: String?
    public private(set) var lastRequiresRepair: Bool

    public init(
        lastProfileId: String? = nil,
        lastEnvironmentId: String? = nil,
        lastRequiresRepair: Bool = false
    ) {
        self.lastProfileId = lastProfileId
        self.lastEnvironmentId = lastEnvironmentId
        self.lastRequiresRepair = lastRequiresRepair
    }

    public mutating func observe(
        profileId: String?,
        environmentId: String?,
        requiresRepair: Bool
    ) -> Bool {
        let switchedHost = profileId != lastProfileId || environmentId != lastEnvironmentId
        let repairedSession = lastRequiresRepair && !requiresRepair
        lastProfileId = profileId
        lastEnvironmentId = environmentId
        lastRequiresRepair = requiresRepair
        return switchedHost || repairedSession
    }
}
