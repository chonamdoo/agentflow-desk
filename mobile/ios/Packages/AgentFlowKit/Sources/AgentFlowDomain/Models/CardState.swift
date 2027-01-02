import Foundation

public enum CardState: String, CaseIterable, Codable, Sendable, Equatable, Hashable {
    case queued = "QUEUED"
    case working = "WORKING"
    case needsYou = "NEEDS_YOU"
    case blocked = "BLOCKED"
    case paused = "PAUSED"
    case readyToMerge = "READY_TO_MERGE"
    case prOpen = "PR_OPEN"
    case merged = "MERGED"
    case aborting = "ABORTING"
    case cancelled = "CANCELLED"
    case idle = "IDLE"

    public var label: String {
        switch self {
        case .queued: return "Queued"
        case .working: return "Working"
        case .needsYou: return "Needs You"
        case .blocked: return "Blocked"
        case .paused: return "Paused"
        case .readyToMerge: return "Ready to Merge"
        case .prOpen: return "PR Open"
        case .merged: return "Merged"
        case .aborting: return "Aborting"
        case .cancelled: return "Cancelled"
        case .idle: return "Idle"
        }
    }

    public var localizedLabelKo: String {
        switch self {
        case .queued: return "대기 중"
        case .working: return "실행 중"
        case .needsYou: return "사람 승인"
        case .blocked: return "막힘"
        case .paused: return "일시정지"
        case .readyToMerge: return "머지 준비"
        case .prOpen: return "PR 열림"
        case .merged: return "머지됨"
        case .aborting: return "중단 처리 중"
        case .cancelled: return "취소됨"
        case .idle: return "쉬는 중"
        }
    }

    public var symbolName: String {
        switch self {
        case .queued: return "square.stack"
        case .working: return "circle.dashed"
        case .needsYou: return "exclamationmark.circle.fill"
        case .blocked: return "minus.circle.fill"
        case .paused: return "pause.circle"
        case .readyToMerge: return "checkmark.circle.fill"
        case .prOpen: return "arrow.triangle.branch"
        case .merged: return "arrow.triangle.merge"
        case .aborting: return "circle.dotted"
        case .cancelled: return "xmark.circle"
        case .idle: return "circle.fill"
        }
    }

    public var tone: StatusTone {
        switch self {
        case .queued, .cancelled: return .idle
        case .working: return .running
        case .needsYou: return .needs
        case .blocked, .paused: return .failed
        case .readyToMerge, .idle: return .done
        case .prOpen: return .human
        case .merged: return .merged
        case .aborting: return .refusal
        }
    }
}

public enum StatusTone: String, CaseIterable, Codable, Sendable, Equatable, Hashable {
    case running
    case needs
    case done
    case failed
    case idle
    case refusal
    case sealed
    case human
    case merged
    case taint
}

public enum AfExitCode: Int, CaseIterable, Codable, Sendable, Equatable {
    case completed = 0
    case error = 1
    case refused = 2
    case busy = 3
    case cleanupPending = 4
    case remoteUnreachable = 75
    case configError = 78

    public var isRefusal: Bool {
        self == .refused || self == .busy
    }

    public var tone: StatusTone {
        switch self {
        case .completed: return .done
        case .error, .configError: return .failed
        case .refused, .busy: return .refusal
        case .cleanupPending, .remoteUnreachable: return .needs
        }
    }

    public var summary: String {
        switch self {
        case .completed: return "Completed"
        case .error: return "I/O or corruption error"
        case .refused: return "Refused — action not taken"
        case .busy: return "Busy — lock not acquired in time"
        case .cleanupPending: return "Accepted — cleanup pending"
        case .remoteUnreachable: return "Remote unreachable — acceptance unknown"
        case .configError: return "Configuration error"
        }
    }
}

public enum BotCharacterState: String, CaseIterable, Codable, Sendable, Equatable, Hashable {
    case working = "WORKING"
    case needsYou = "NEEDS_YOU"
    case blocked = "BLOCKED"
    case humanControl = "HUMAN_CONTROL"
    case paused = "PAUSED"
    case readyToMerge = "READY_TO_MERGE"
    case cancelled = "CANCELLED"
    case estopped = "ESTOPPED"
    case idle = "IDLE"

    public var tone: StatusTone {
        switch self {
        case .working: return .running
        case .needsYou: return .needs
        case .blocked, .paused, .estopped: return .failed
        case .humanControl: return .human
        case .cancelled: return .idle
        case .readyToMerge, .idle: return .done
        }
    }

    public var localizedLabelKo: String {
        switch self {
        case .working: return "실행 중"
        case .needsYou: return "사람 승인"
        case .blocked: return "막힘"
        case .humanControl: return "직접 조작 중"
        case .paused: return "일시정지"
        case .readyToMerge: return "머지 준비"
        case .cancelled: return "취소됨"
        case .estopped: return "전체 정지"
        case .idle: return "쉬는 중"
        }
    }
}

public enum BotSilhouette: String, CaseIterable, Codable, Sendable, Equatable, Hashable {
    case circle
    case hex
    case drop
    case tri
    case cloud
    case shield
    case egg
}

public struct BotVisualIdentity: Sendable, Equatable, Hashable {
    public let silhouette: BotSilhouette
    public let hueIndex: Int

    public init(silhouette: BotSilhouette, hueIndex: Int) {
        self.silhouette = silhouette
        self.hueIndex = min(max(hueIndex, 1), 7)
    }

    public var profilePreset: BotProfilePreset {
        let index = BotSilhouette.allCases.firstIndex(of: silhouette) ?? 0
        return BotProfilePreset(rawValue: index) ?? .circle
    }

    public static func derived(from seed: String) -> BotVisualIdentity {
        let all = BotSilhouette.allCases
        let index = BotProfilePreset.resolve(avatarSeed: seed, fallbackKey: seed, paletteLength: all.count).rawValue % all.count
        return BotVisualIdentity(silhouette: all[index], hueIndex: index + 1)
    }
}

public enum ActionClass: String, CaseIterable, Codable, Sendable, Equatable, Hashable {
    case readLocal = "read_local"
    case writeLocal = "write_local"
    case readExternal = "read_external"
    case writeExternal = "write_external"
    case send = "send"
    case browse = "browse"
    case shell = "shell"
    case financial = "financial"
    case destructive = "destructive"
    case publish = "publish"
    case credential = "credential"
    case afDelegate = "af_delegate"

    public var requiresBiometricOnMobile: Bool {
        self == .financial || self == .destructive
    }

    public var riskRank: Int {
        switch self {
        case .financial: return 0
        case .destructive: return 1
        case .credential: return 2
        case .publish: return 3
        case .send: return 4
        case .writeExternal: return 5
        case .shell: return 6
        case .afDelegate: return 7
        case .writeLocal: return 8
        case .browse: return 9
        case .readExternal: return 10
        case .readLocal: return 11
        }
    }

    public var localizedLabelKo: String {
        switch self {
        case .readLocal: return "로컬 읽기"
        case .writeLocal: return "파일 수정"
        case .readExternal: return "외부 읽기"
        case .writeExternal: return "외부 쓰기"
        case .send: return "외부 전송"
        case .browse: return "웹 조회"
        case .shell: return "명령 실행"
        case .financial: return "결제"
        case .destructive: return "영구 삭제"
        case .publish: return "게시"
        case .credential: return "인증 정보"
        case .afDelegate: return "작업 맡기기"
        }
    }
}
