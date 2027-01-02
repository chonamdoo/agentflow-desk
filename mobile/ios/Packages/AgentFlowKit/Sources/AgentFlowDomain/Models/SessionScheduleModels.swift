import Foundation

public struct SessionScheduleQuestion: Sendable, Equatable, Codable {
    public let field: String
    public let reason: String

    public init(field: String, reason: String) {
        self.field = field
        self.reason = reason
    }
}

public struct SessionScheduleTiming: Sendable, Equatable {
    public let timezone: String?
    public let summaryKo: String

    public init(timezone: String?, summaryKo: String) {
        self.timezone = timezone
        self.summaryKo = summaryKo
    }

    public var resolvedTimeZone: TimeZone {
        guard let timezone = timezone?.trimmingCharacters(in: .whitespacesAndNewlines),
              !timezone.isEmpty,
              let resolved = TimeZone(identifier: timezone) else {
            return .current
        }
        return resolved
    }
}

public enum SessionScheduleReasonCopy {
    public static func shortLabelKo(for raw: String?) -> String? {
        guard let code = raw?.trimmingCharacters(in: .whitespacesAndNewlines), !code.isEmpty else {
            return nil
        }
        switch code {
        case "missed": return "예정 시각 놓침"
        case "turn_running": return "응답 진행 중"
        case "waiting_for_user": return "사용자 확인 대기"
        case "limit_resume_waiting": return "한도 재개 대기"
        case "messages_waiting": return "대기 메시지 있음"
        case "workspace_busy": return "작업 폴더 사용 중"
        case "automations_paused": return "자동화 일시중지"
        case "unavailable": return "서버 실행 불가"
        case "pm_conversation": return "PM 대화 제한"
        case "work_conversation": return "작업 대화 제한"
        case "automated_conversation": return "자동화 대화 제한"
        case "read_only_conversation": return "읽기 전용 대화"
        case "user": return "사용자 일시정지"
        case "session_archived": return "보관된 대화"
        case "project_archived": return "보관된 프로젝트"
        case "host_restored": return "백업 복원 후 정지"
        case "host_boot_hold": return "부팅 보호 중"
        case "estop_active": return "전체 정지 상태"
        case "scope_paused": return "범위 일시중지"
        case "project_paused": return "프로젝트 일시중지"
        case "provider_disabled": return "프로바이더 꺼짐"
        case "model_not_allowed": return "허용되지 않은 모델"
        case "account_unavailable": return "사용할 계정 없음"
        case "protected_path": return "보호 경로 차단"
        case "capability_unavailable": return "필요 기능 미지원"
        case "owner_autonomy_cap_read_only": return "읽기 전용 상한"
        case "permission_escalation_denied": return "권한 범위 초과"
        case "provider_contract_unsupported": return "프로바이더 미지원"
        case "credential_forwarding_forbidden": return "자격증명 전달 차단"
        case "completion_spoofing_forbidden": return "완료 정책 차단"
        default: return code
        }
    }

    public static func detailMessageKo(for raw: String?) -> String? {
        guard let code = raw?.trimmingCharacters(in: .whitespacesAndNewlines), !code.isEmpty else {
            return nil
        }
        switch code {
        case "missed": return "컴퓨터가 꺼져 있거나 잠들어 있어 예정 시각을 놓쳤어요."
        case "turn_running": return "이미 대화 응답이 진행 중이라 지금 실행할 수 없어요."
        case "waiting_for_user": return "승인이나 답변을 기다리는 요청이 있어 실행하지 못했어요."
        case "limit_resume_waiting": return "한도 재개 예약이 먼저 대기 중이라 실행하지 못했어요."
        case "messages_waiting": return "대기 중인 메시지가 있어 실행하지 못했어요."
        case "workspace_busy": return "같은 작업 폴더에서 다른 작업이 실행 중이에요."
        case "automations_paused": return "자동화가 일시중지되어 있어 실행할 수 없어요."
        case "unavailable": return "지금은 서버 상태 때문에 실행할 수 없어요."
        case "pm_conversation": return "PM 대화에서는 대화 예약을 실행할 수 없어요."
        case "work_conversation": return "작업에 묶인 대화에서는 대화 예약을 실행할 수 없어요."
        case "automated_conversation": return "자동화나 봇이 연 대화에서는 대화 예약을 실행할 수 없어요."
        case "read_only_conversation": return "읽기 전용 대화에서는 대화 예약을 실행할 수 없어요."
        case "user": return "일시정지된 예약이라 실행하지 못했어요."
        case "session_archived": return "보관된 대화라 실행할 수 없어요."
        case "project_archived": return "보관된 프로젝트라 실행할 수 없어요."
        case "host_restored": return "백업 복원 후 일시정지된 예약이에요. 다시 켠 뒤 실행해 주세요."
        case "host_boot_hold": return "컴퓨터 부팅 보호 중이라 실행하지 못했어요."
        case "estop_active": return "전체 정지 상태라 실행할 수 없어요."
        case "scope_paused": return "이 범위의 실행이 일시중지되어 있어요."
        case "project_paused": return "프로젝트 실행이 일시중지되어 있어요."
        case "provider_disabled": return "프로바이더가 꺼져 있어 실행할 수 없어요."
        case "model_not_allowed": return "이 대화의 모델 정책에서는 실행할 수 없어요."
        case "account_unavailable": return "사용할 수 있는 계정이 없어 실행하지 못했어요."
        case "protected_path": return "보호 경로 정책으로 실행이 차단됐어요."
        case "capability_unavailable": return "필요한 권한이나 기능을 사용할 수 없어요."
        case "owner_autonomy_cap_read_only": return "읽기 전용 상한으로 실행이 차단됐어요."
        case "permission_escalation_denied": return "허용된 권한 범위를 넘어 실행이 거절됐어요."
        case "provider_contract_unsupported": return "현재 프로바이더가 이 실행을 지원하지 않아요."
        case "credential_forwarding_forbidden": return "자격증명 전달이 차단돼 실행할 수 없어요."
        case "completion_spoofing_forbidden": return "완료 정책 위반으로 실행이 차단됐어요."
        default: return "실행 조건이 맞지 않아 실행하지 못했어요 (\(code))."
        }
    }

    public static func rejectedMessageKo(reason: String?) -> String {
        detailMessageKo(for: reason) ?? "지금은 예약을 실행할 수 없어요."
    }

    public static func skippedMessageKo(reason: String?) -> String {
        detailMessageKo(for: reason) ?? "이번 회차는 건너뛰었어요."
    }
}

public struct SessionScheduleRunInfo: Sendable, Equatable, Identifiable {
    public let id: String
    public let status: String
    public let decision: String?
    public let reason: String?
    public let createdAtMs: Int64

    public init(
        id: String,
        status: String,
        decision: String? = nil,
        reason: String?,
        createdAtMs: Int64
    ) {
        self.id = id
        self.status = status
        self.decision = decision
        self.reason = reason
        self.createdAtMs = createdAtMs
    }

    public var isSkipped: Bool {
        status == "skipped" || decision == "skipped"
    }

    public var isRejectedOrHeld: Bool {
        status == "rejected" || status == "held" || decision == "rejected" || decision == "held"
    }

    public var isFailure: Bool {
        status == "failed" || status == "rejected" || status == "denied" || decision == "rejected"
    }
}

public struct SessionScheduleRunResult: Sendable, Equatable {
    public let idempotentReplay: Bool
    public let run: SessionScheduleRunInfo?

    public init(idempotentReplay: Bool = false, run: SessionScheduleRunInfo?) {
        self.idempotentReplay = idempotentReplay
        self.run = run
    }
}

public struct SessionScheduleDraft: Sendable, Equatable, Identifiable {
    public let id: String
    public let sessionId: String
    public let revision: String
    public let state: String
    public let title: String
    public let promptMd: String
    public let timing: SessionScheduleTiming?
    public let nextRunsMs: [Int64]
    public let autonomy: String?
    public let questions: [SessionScheduleQuestion]

    public init(
        id: String,
        sessionId: String,
        revision: String,
        state: String,
        title: String,
        promptMd: String,
        timing: SessionScheduleTiming?,
        nextRunsMs: [Int64],
        autonomy: String?,
        questions: [SessionScheduleQuestion]
    ) {
        self.id = id
        self.sessionId = sessionId
        self.revision = revision
        self.state = state
        self.title = title
        self.promptMd = promptMd
        self.timing = timing
        self.nextRunsMs = nextRunsMs
        self.autonomy = autonomy
        self.questions = questions
    }

    public static let requiredPreviewRunCount = 3

    public var isReadyToConfirm: Bool {
        state == "ready"
            && nextRunsMs.count == Self.requiredPreviewRunCount
            && (autonomy?.isEmpty == false)
    }
}

public struct SessionScheduleItem: Sendable, Equatable, Identifiable {
    public let id: String
    public let sessionId: String
    public let revision: String
    public let state: String
    public let pauseReason: String?
    public let title: String
    public let promptMd: String
    public let timing: SessionScheduleTiming?
    public let autonomy: String?
    public let nextRunsMs: [Int64]
    public let lastRun: SessionScheduleRunInfo?
    public let activeRun: SessionScheduleRunInfo?
    public let allowedActions: Set<String>

    public init(
        id: String,
        sessionId: String,
        revision: String,
        state: String,
        pauseReason: String?,
        title: String,
        promptMd: String,
        timing: SessionScheduleTiming?,
        autonomy: String?,
        nextRunsMs: [Int64],
        lastRun: SessionScheduleRunInfo?,
        activeRun: SessionScheduleRunInfo?,
        allowedActions: Set<String>
    ) {
        self.id = id
        self.sessionId = sessionId
        self.revision = revision
        self.state = state
        self.pauseReason = pauseReason
        self.title = title
        self.promptMd = promptMd
        self.timing = timing
        self.autonomy = autonomy
        self.nextRunsMs = nextRunsMs
        self.lastRun = lastRun
        self.activeRun = activeRun
        self.allowedActions = allowedActions
    }

    public var isActive: Bool { state == "active" }
    public var canRunNow: Bool { allowedActions.contains("run") }
    public var canPause: Bool { allowedActions.contains("pause") }
    public var canResume: Bool { allowedActions.contains("resume") }
}

public struct SessionSchedulesSnapshot: Sendable, Equatable {
    public let sessionId: String
    public let revision: String
    public let automationsEnabled: Bool
    public let canManage: Bool
    public let accessReason: String?
    public let drafts: [SessionScheduleDraft]
    public let schedules: [SessionScheduleItem]
    public let isSupported: Bool

    public init(
        sessionId: String,
        revision: String,
        automationsEnabled: Bool,
        canManage: Bool,
        accessReason: String?,
        drafts: [SessionScheduleDraft],
        schedules: [SessionScheduleItem],
        isSupported: Bool = true
    ) {
        self.sessionId = sessionId
        self.revision = revision
        self.automationsEnabled = automationsEnabled
        self.canManage = canManage
        self.accessReason = accessReason
        self.drafts = drafts
        self.schedules = schedules
        self.isSupported = isSupported
    }

    public static func empty(sessionId: String, isSupported: Bool = true) -> SessionSchedulesSnapshot {
        SessionSchedulesSnapshot(
            sessionId: sessionId,
            revision: "",
            automationsEnabled: true,
            canManage: false,
            accessReason: nil,
            drafts: [],
            schedules: [],
            isSupported: isSupported
        )
    }

    public var activeCount: Int {
        schedules.count(where: \.isActive)
    }

    public var openDraftCount: Int {
        drafts.count { $0.state == "ready" || $0.state == "needs_input" }
    }

    public var trailingSummaryKo: String {
        if !isSupported { return "미지원" }
        var parts: [String] = []
        if activeCount > 0 {
            parts.append("\(activeCount)개 활성")
        } else if !schedules.isEmpty {
            parts.append("일시정지 \(schedules.count)")
        }
        if openDraftCount > 0 {
            parts.append("초안 \(openDraftCount)")
        }
        return parts.isEmpty ? "없음" : parts.joined(separator: " · ")
    }

    public static func formatRunTimeMs(_ ms: Int64, now: Date = Date(), timeZone: TimeZone = .current) -> String {
        let date = Date(timeIntervalSince1970: Double(ms) / 1000.0)
        var calendar = Calendar(identifier: .gregorian)
        calendar.timeZone = timeZone
        let formatter = DateFormatter()
        formatter.calendar = calendar
        formatter.timeZone = timeZone
        formatter.locale = Locale(identifier: "ko_KR")
        if calendar.isDate(date, inSameDayAs: now) {
            formatter.dateFormat = "HH:mm"
        } else {
            formatter.dateFormat = "M월 d일 HH:mm"
        }
        return formatter.string(from: date)
    }
}
