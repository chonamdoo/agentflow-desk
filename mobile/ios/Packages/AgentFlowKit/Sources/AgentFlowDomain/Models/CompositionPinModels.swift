import Foundation

public enum TeamCompositionPin: Sendable, Equatable {
    case id(
        id: String,
        version: UInt64,
        selector: String?,
        label: String,
        routable: Bool,
        reason: String?,
        source: String
    )
    case path(
        path: String,
        blobDigest: String,
        label: String,
        routable: Bool,
        reason: String?,
        source: String
    )
    case invalid(
        label: String,
        routable: Bool,
        reason: String?,
        source: String
    )
    case unknown

    public static let conflictCode = "composition_conflicts_team_pin"
    public static let defaultSource = ".agent-flow/team.yaml"

    public var label: String? {
        switch self {
        case .id(_, _, _, let label, _, _, _),
             .path(_, _, let label, _, _, _),
             .invalid(let label, _, _, _):
            return label
        case .unknown:
            return nil
        }
    }

    public var selector: String? {
        switch self {
        case .id(_, _, let selector, _, _, _, _):
            return selector
        case .path, .invalid, .unknown:
            return nil
        }
    }

    public var reason: String? {
        switch self {
        case .id(_, _, _, _, _, let reason, _),
             .path(_, _, _, _, let reason, _),
             .invalid(_, _, let reason, _):
            return reason
        case .unknown:
            return nil
        }
    }

    public var source: String {
        switch self {
        case .id(_, _, _, _, _, _, let source),
             .path(_, _, _, _, _, let source),
             .invalid(_, _, _, let source):
            return source
        case .unknown:
            return Self.defaultSource
        }
    }

    public var isRoutable: Bool {
        switch self {
        case .id(_, _, _, _, let routable, _, _),
             .path(_, _, _, let routable, _, _),
             .invalid(_, let routable, _, _):
            return routable
        case .unknown:
            return false
        }
    }

    public var isManagedOnly: Bool {
        switch self {
        case .id(let id, let version, _, _, _, let reason, _):
            if (id == "parallel" || id == "orchestrate") && version == 1 {
                return true
            }
            if let reason, reason.localizedCaseInsensitiveContains("managed") {
                return true
            }
            return false
        case .path, .invalid, .unknown:
            return false
        }
    }
}

public struct TeamPinConflict: Sendable, Equatable {
    public let code: String
    public let message: String
    public let pinnedLabel: String
    public let routable: Bool

    public init(code: String, message: String, pinnedLabel: String, routable: Bool) {
        self.code = code
        self.message = message
        self.pinnedLabel = pinnedLabel
        self.routable = routable
    }

    public var isTeamPinConflict: Bool {
        code == TeamCompositionPin.conflictCode
    }
}

public struct AfCompositionItem: Identifiable, Sendable, Equatable {
    public let id: String
    public let selector: String?
    public let label: String?
    public let name: String?
    public let summary: String?
    public let source: String?
    public let readOnly: Bool?
    public let version: UInt64?
    public let valid: Bool
    public let yaml: String?
    public let sha256: String?
    public let relPath: String?
    public let path: String?
    public let hasActiveRun: Bool?
    public let pinned: Bool
    public let selectable: Bool?
    public let blockedReason: String?
    public let teamPinConflict: TeamPinConflict?

    public init(
        id: String,
        selector: String? = nil,
        label: String? = nil,
        name: String? = nil,
        summary: String? = nil,
        source: String? = nil,
        readOnly: Bool? = nil,
        version: UInt64? = nil,
        valid: Bool,
        yaml: String? = nil,
        sha256: String? = nil,
        relPath: String? = nil,
        path: String? = nil,
        hasActiveRun: Bool? = nil,
        pinned: Bool = false,
        selectable: Bool? = nil,
        blockedReason: String? = nil,
        teamPinConflict: TeamPinConflict? = nil
    ) {
        self.id = id
        self.selector = selector
        self.label = label
        self.name = name
        self.summary = summary
        self.source = source
        self.readOnly = readOnly
        self.version = version
        self.valid = valid
        self.yaml = yaml
        self.sha256 = sha256
        self.relPath = relPath
        self.path = path
        self.hasActiveRun = hasActiveRun
        self.pinned = pinned
        self.selectable = selectable
        self.blockedReason = blockedReason
        self.teamPinConflict = teamPinConflict
    }

    public var isBuiltin: Bool {
        if let readOnly { return readOnly }
        return source?.lowercased() != "custom" && relPath == nil && path == nil
    }

    public var effectiveSelector: String {
        if let selector, !selector.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
            return selector
        }
        if let relPath, !relPath.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
            return relPath
        }
        if let path, !path.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
            return path
        }
        return isBuiltin ? id : ".agent-flow/compositions/\(id).yaml"
    }

    public var displayTitle: String {
        for candidate in [label, name] {
            if let value = candidate?.trimmingCharacters(in: .whitespacesAndNewlines), !value.isEmpty {
                return value
            }
        }
        return id
    }

    public var isSelectable: Bool {
        selectable ?? valid
    }

    public var isBlockedByTeamPin: Bool {
        teamPinConflict?.isTeamPinConflict == true
    }

    public var requiresManagedRun: Bool {
        if (id == "parallel" || id == "orchestrate") && (version ?? 1) == 1 {
            return true
        }
        if let reason = blockedReason, reason.localizedCaseInsensitiveContains("managed") {
            return true
        }
        if let message = teamPinConflict?.message, message.localizedCaseInsensitiveContains("managed") {
            return true
        }
        return false
    }
}

public struct AfCompositionList: Sendable, Equatable {
    public let project: String
    public let hasLiveRuns: Bool
    public let activeRunCount: Int
    public let pinnedComposition: TeamCompositionPin?
    public let builtins: [AfCompositionItem]
    public let customs: [AfCompositionItem]

    public init(
        project: String,
        hasLiveRuns: Bool = false,
        activeRunCount: Int = 0,
        pinnedComposition: TeamCompositionPin? = nil,
        builtins: [AfCompositionItem] = [],
        customs: [AfCompositionItem] = []
    ) {
        self.project = project
        self.hasLiveRuns = hasLiveRuns
        self.activeRunCount = activeRunCount
        self.pinnedComposition = pinnedComposition
        self.builtins = builtins
        self.customs = customs
    }

    public var allItems: [AfCompositionItem] {
        builtins + customs
    }
}

public struct AfCompositionCheckResult: Sendable, Equatable {
    public let valid: Bool
    public let errors: [String]
    public let digest: String?

    public init(valid: Bool, errors: [String] = [], digest: String? = nil) {
        self.valid = valid
        self.errors = errors
        self.digest = digest
    }
}

public struct AfCompositionSaveOutcome: Sendable, Equatable {
    public let id: String
    public let selector: String
    public let relPath: String
    public let sha256: String
    public let check: AfCompositionCheckResult?

    public init(
        id: String,
        selector: String,
        relPath: String,
        sha256: String,
        check: AfCompositionCheckResult? = nil
    ) {
        self.id = id
        self.selector = selector
        self.relPath = relPath
        self.sha256 = sha256
        self.check = check
    }
}

public struct AfStartOutcome: Sendable, Equatable {
    public let ok: Bool
    public let runId: String?
    public let message: String?

    public init(ok: Bool, runId: String? = nil, message: String? = nil) {
        self.ok = ok
        self.runId = runId
        self.message = message
    }
}

public enum AfCompositionStartGate {
    public enum Decision: Sendable, Equatable {
        case allowed
        case blocked(reasonKo: String)

        public var isAllowed: Bool {
            if case .allowed = self { return true }
            return false
        }

        public var reasonKo: String? {
            if case .blocked(let reason) = self { return reason }
            return nil
        }
    }

    public static func evaluate(
        pin: TeamCompositionPin?,
        item: AfCompositionItem?,
        managed: Bool = false,
        scope: MobileScope?
    ) -> Decision {
        guard scope == .standard else {
            return .blocked(reasonKo: scope == .readonly
                ? "보기 전용 연결에서는 작업 흐름을 시작할 수 없습니다."
                : "연결 권한을 확인한 뒤 작업 흐름을 시작하세요.")
        }
        guard let item else {
            guard let pin else { return .allowed }
            switch pin {
            case .id(_, _, _, let label, let routable, let reason, _):
                if !routable {
                    if pin.isManagedOnly {
                        return .blocked(reasonKo: "팀 고정 흐름(\(label))은 Linux 관리형 실행이 필요해 모바일에서 기본 시작할 수 없습니다.")
                    }
                    return .blocked(reasonKo: reason ?? "팀 고정 흐름(\(label))은 기본으로 시작할 수 없습니다.")
                }
                return .allowed
            case .path(_, _, let label, _, let reason, _):
                return .blocked(reasonKo: reason ?? "팀 고정 경로 흐름(\(label))은 모바일에서 시작할 수 없습니다.")
            case .invalid(_, _, let reason, _):
                return .blocked(reasonKo: reason ?? "팀 고정 파일(.agent-flow/team.yaml)을 확인할 수 없어 시작할 수 없습니다.")
            case .unknown:
                return .blocked(reasonKo: "알 수 없는 팀 고정 형식이어서 시작할 수 없습니다.")
            }
        }
        if item.isBlockedByTeamPin {
            return .blocked(
                reasonKo: item.blockedReason
                    ?? item.teamPinConflict?.message
                    ?? "팀 고정 흐름과 충돌하여 시작할 수 없습니다."
            )
        }
        if item.requiresManagedRun && !managed {
            return .blocked(reasonKo: "'\(item.displayTitle)' 흐름은 관리형 실행(--managed, Linux)이 필요해 모바일에서 시작할 수 없습니다.")
        }
        if let pin {
            switch pin {
            case .path(_, _, let label, _, let reason, _):
                return .blocked(reasonKo: reason ?? "팀 고정 경로 흐름(\(label))이 설정되어 다른 흐름을 시작할 수 없습니다.")
            case .invalid(_, _, let reason, _):
                return .blocked(reasonKo: reason ?? "팀 고정 파일(.agent-flow/team.yaml) 오류로 시작할 수 없습니다.")
            case .unknown:
                return .blocked(reasonKo: "알 수 없는 팀 고정 형식이어서 시작할 수 없습니다.")
            case .id(let pinnedId, let pinnedVersion, _, let label, let routable, let reason, _):
                if pin.isManagedOnly && !managed {
                    return .blocked(reasonKo: "팀 고정 흐름(\(label))은 Linux 관리형 실행이 필요해 모바일에서 시작할 수 없습니다.")
                }
                let matchesPin = item.pinned || (item.id == pinnedId && (item.version ?? pinnedVersion) == pinnedVersion)
                if !matchesPin {
                    return .blocked(reasonKo: item.blockedReason ?? "팀 고정 흐름(\(label))과 다른 흐름은 시작할 수 없습니다.")
                }
                if !routable && !(pinnedId == "doc-stage1" && pinnedVersion == 1 && matchesPin) {
                    return .blocked(reasonKo: reason ?? "팀 고정 흐름(\(label))은 현재 시작할 수 없습니다.")
                }
            }
        }
        if !item.valid {
            return .blocked(reasonKo: item.blockedReason ?? "유효하지 않은 작업 흐름입니다.")
        }
        if !item.isSelectable {
            return .blocked(reasonKo: item.blockedReason ?? "현재 선택할 수 없는 작업 흐름입니다.")
        }
        return .allowed
    }

    public static func refusalMessageKo(code: String, fallback: String) -> String {
        switch code.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() {
        case TeamCompositionPin.conflictCode:
            return "팀 고정 흐름(.agent-flow/team.yaml)과 충돌하여 시작할 수 없습니다."
        case "composition_invalid":
            let trimmed = fallback.trimmingCharacters(in: .whitespacesAndNewlines)
            return trimmed.isEmpty
                ? "작업 흐름 정의가 올바르지 않습니다. 검사 결과와 YAML을 확인하세요."
                : "작업 흐름 정의가 올바르지 않습니다: \(trimmed)"
        case "kit_too_old":
            return "프로젝트의 af kit 버전이 낮아 이 흐름을 시작할 수 없습니다. 데스크톱에서 kit을 업데이트하세요."
        case "kit_upgrade_blocked":
            return "진행 중인 작업이 있어 kit 업그레이드와 작업 흐름 시작이 보류되었습니다."
        case "owner_approval_required", "owner_required":
            return "소유자 승인이 필요한 작업입니다. 데스크톱에서 승인하거나 직접 시작하세요."
        case "mobile_readonly", "readonly_forbidden", "forbidden":
            return "보기 전용 연결에서는 작업 흐름을 시작하거나 수정할 수 없습니다."
        case "builtin_composition_readonly":
            return "기본 내장 작업 흐름은 수정할 수 없습니다."
        case "composition_conflict":
            return "다른 곳에서 작업 흐름이 수정되었거나 같은 이름의 파일이 이미 있습니다. 새로고침 후 다시 시도하세요."
        case "composition_too_large":
            return "작업 흐름 YAML 크기가 제한을 넘었습니다."
        case "invalid_composition_yaml", "invalid_composition_id":
            return "작업 흐름 형식이나 이름을 다시 확인하세요."
        case "host_boot_hold":
            return "호스트가 대기 중이라 새 작업 흐름을 시작할 수 없습니다."
        default:
            let trimmed = fallback.trimmingCharacters(in: .whitespacesAndNewlines)
            return trimmed.isEmpty ? "작업 흐름 요청을 처리하지 못했습니다." : trimmed
        }
    }
}

public struct AfStartRequestKey: Sendable, Equatable {
    public let projectId: String
    public let composition: String?
    public let title: String
    public let task: String

    public init(projectId: String, composition: String?, title: String, task: String) {
        let trimmedComp = composition?.trimmingCharacters(in: .whitespacesAndNewlines)
        self.projectId = projectId.trimmingCharacters(in: .whitespacesAndNewlines)
        self.composition = (trimmedComp?.isEmpty == false) ? trimmedComp : nil
        self.title = title.trimmingCharacters(in: .whitespacesAndNewlines)
        self.task = task.trimmingCharacters(in: .whitespacesAndNewlines)
    }
}

public struct AfStartRequestIdTracker: Sendable, Equatable {
    private static let transientRefusalCodes: Set<String> = [
        "busy",
        "on_hold",
        "at_capacity",
        "gateway_timeout",
        "timeout",
        "504"
    ]

    private var currentKey: AfStartRequestKey?
    private var currentRequestId: String?

    public init() {}

    public mutating func requestId(for key: AfStartRequestKey, makeId: () -> String = { UUID().uuidString.lowercased() }) -> String {
        if currentKey == key, let existing = currentRequestId {
            return existing
        }
        let next = makeId()
        currentKey = key
        currentRequestId = next
        return next
    }

    public mutating func finishSuccess() {
        currentKey = nil
        currentRequestId = nil
    }

    public mutating func finishFailure(_ error: Error) {
        if !Self.shouldPreserveRequestId(after: error) {
            currentKey = nil
            currentRequestId = nil
        }
    }

    public static func shouldPreserveRequestId(after error: Error) -> Bool {
        switch error {
        case DomainError.transportFailure, DomainError.networkFailure:
            return true
        case DomainError.serverRefused(let code, _):
            let normalized = code.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
            return transientRefusalCodes.contains(normalized)
        case is URLError:
            return true
        default:
            return false
        }
    }
}
