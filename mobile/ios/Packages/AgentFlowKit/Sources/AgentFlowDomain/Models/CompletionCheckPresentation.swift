import Foundation

public struct CompletionCheckRow: Sendable, Equatable {
    public let title: String
    public let note: String?
    public let value: String

    public init(_ title: String, note: String? = nil, value: String) {
        self.title = title
        self.note = note
        self.value = value
    }

    fileprivate var spoken: String {
        [title, note, value].compactMap { $0 }.joined(separator: ", ")
    }
}

public struct CompletionCheckPresentation: Sendable, Equatable {
    public let title: String
    public let detail: String?
    public let badge: String
    public let tone: StatusTone
    public let failures: [CompletionCheckRow]
    public let cost: [CompletionCheckRow]

    private static let notRunTitle = "실행하지 못함"
    private static let unknown = "모름"
    private static let loading = "불러오는 중…"

    private init(
        title: String,
        detail: String? = nil,
        badge: String = "안 함",
        tone: StatusTone = .idle,
        failures: [CompletionCheckRow] = [],
        cost: [CompletionCheckRow] = []
    ) {
        self.title = title
        self.detail = detail
        self.badge = badge
        self.tone = tone
        self.failures = failures
        self.cost = cost
    }

    public init(_ check: CompletionCheck) {
        guard !Self.hasUnknownReason(check) else {
            self = Self(title: Self.notRunTitle)
            return
        }
        switch check.state {
        case "check_pending":
            self = Self.running(
                check,
                check.stopDetail == "check_group_unverified" ? "앞선 검사가 끝나기를 기다리고 있어요" : "검사를 기다리고 있어요",
                detail: nil,
                badge: "대기"
            )
        case "check_running":
            self = Self.running(
                check,
                "검사하는 중이에요",
                detail: (check.returnedCount ?? 0) >= 1 ? "봇이 고친 뒤 정해 둔 명령을 다시 실행해요." : "답변이 끝나서 정해 둔 명령을 실행해요."
            )
        case "retry_queued":
            self = Self.running(check, "실패한 검사를 봇에게 돌려주고 있어요", detail: Self.fixingText(check))
        case "retry_running":
            self = Self.running(check, "실패한 검사를 고치고 있어요", detail: Self.fixingText(check))
        case "reported":
            self = Self.reported(check)
        default:
            self = Self(title: Self.notRunTitle)
        }
    }

    public var spoken: String {
        ([title, detail].compactMap { $0 } + failures.map(\.spoken) + cost.map(\.spoken)).joined(separator: "\n")
    }

    private static func running(
        _ check: CompletionCheck,
        _ title: String,
        detail: String?,
        badge: String = "진행 중"
    ) -> Self {
        let wasReturned = check.state?.hasPrefix("retry_") == true || (check.returnedCount ?? 0) >= 1
        return Self(
            title: title,
            detail: detail,
            badge: badge,
            tone: .running,
            failures: failureRows(check, when: "지난번 결과"),
            cost: wasReturned ? costRows(check, withLimit: true) : []
        )
    }

    private static func fixingText(_ check: CompletionCheck) -> String {
        check.failures.isEmpty ? "고친 뒤 다시 검사해요." : "지난번에 \(check.failures.count)개가 실패했어요. 고친 뒤 다시 검사해요."
    }

    private static func reported(_ check: CompletionCheck) -> Self {
        switch check.status {
        case "passed":
            return Self(
                title: "검사 통과",
                detail: timesText(check).map { "\($0) 고친 뒤 통과했어요." },
                badge: "통과",
                tone: .done,
                cost: costRows(check, withLimit: false)
            )
        case "failed":
            return Self(
                title: "검사 실패",
                detail: reasonText(check),
                badge: "실패",
                tone: check.stopDetail == "unattended_write_unavailable" ? .idle : .failed,
                failures: failureRows(check, when: "마지막 결과"),
                cost: costRows(check, withLimit: false)
            )
        case "not_run":
            return Self(
                title: notRunTitle,
                detail: reasonText(check),
                cost: (check.returnedCount ?? 0) >= 1 ? costRows(check, withLimit: false) : []
            )
        default:
            return Self(title: notRunTitle)
        }
    }

    private static func failureRows(_ check: CompletionCheck, when: String) -> [CompletionCheckRow] {
        check.failures.map { failure in
            CompletionCheckRow(
                failure.command,
                note: [when, exitText(failure)].compactMap { $0 }.joined(separator: " · "),
                value: "실패"
            )
        }
    }

    private static func exitText(_ failure: CompletionCheckFailure) -> String? {
        failure.timedOut ? "시간이 넘었어요" : failure.exitCode.map { "종료 코드 \($0)" }
    }

    private static func costRows(_ check: CompletionCheck, withLimit: Bool) -> [CompletionCheckRow] {
        let limit = withLimit ? check.maxReturns.map { " / 최대 \($0)번" } ?? "" : ""
        return [
            CompletionCheckRow("저절로 이어 한 횟수", value: check.returnedCount.map { "\($0)번" + limit } ?? unknown),
            usageRow(check)
        ]
    }

    private static func usageRow(_ check: CompletionCheck) -> CompletionCheckRow {
        let title = "그동안 쓴 양"
        guard check.returnedCount != 0 else { return CompletionCheckRow(title, value: "없음") }
        guard !check.isUsageLoading else { return CompletionCheckRow(title, value: loading) }
        if let reason = check.usageFailure { return CompletionCheckRow(title, note: reason, value: unknown) }
        guard let usage = check.usage else {
            return CompletionCheckRow(title, note: "이 대화의 합계만 알 수 있어요.", value: unknown)
        }
        guard let tokens = usage.totalTokens else {
            return CompletionCheckRow(title, note: "아직 받지 못한 기록이 있어요.", value: unknown)
        }
        let amount = "토큰 " + tokens.formatted(.number.locale(Locale(identifier: "en_US")))
        return CompletionCheckRow(
            title,
            note: usage.unknownTurns > 0 ? "\(usage.unknownTurns)개 턴은 모름" : nil,
            value: [amount, usage.costUsd.map(costText)].compactMap { $0 }.joined(separator: " · ")
        )
    }

    private static func costText(_ costUsd: Double) -> String {
        costUsd > 0 && costUsd < 0.01 ? "$0.01 미만" : "약 \(UsageFormat.usd(costUsd))"
    }

    private static func timesText(_ check: CompletionCheck) -> String? {
        switch check.returnedCount ?? 0 {
        case 0: return nil
        case 1: return "한 번"
        case 2: return "두 번"
        case 3: return "세 번"
        case let returned: return "\(returned)번"
        }
    }

    private static let reasonTexts: [String: String] = [
        "no_progress": "바뀐 것이 없어 멈췄어요. 어떻게 할지 말해 주세요.",
        "retry_unavailable": "자동으로 고치지 않았어요. 이어서 말하면 고칠 수 있어요.",
        "interrupted": "중간에 끊겼어요.",
        "approval_required": "검사 명령이 바뀌어서 멈췄어요. 웹의 프로젝트 설정에서 새 명령을 보고 다시 승인해 주세요.",
        "remote_host": "원격 프로젝트에서는 아직 검사하지 않아요.",
        "check_error": "검사를 시작하지 못했어요."
    ]

    private static let stoppedTexts: [String: String] = [
        "user_message": "새 메시지를 보내서 멈췄어요.",
        "cancel": "취소해서 멈췄어요.",
        "estop": "비상 정지로 멈췄어요.",
        "project_paused": "프로젝트를 멈춰서 검사도 멈췄어요.",
        "provider_disabled": "프로바이더를 꺼서 멈췄어요.",
        "usage_limit": "사용량 한도에 닿아 멈췄어요.",
        "policy_denied": "권한 규칙 때문에 멈췄어요.",
        "approval_changed": "검사 명령이나 승인이 바뀌어서 멈췄어요. 웹의 프로젝트 설정에서 명령을 보고 다시 승인해 주세요.",
        "feature_disabled": "기능이 꺼져서 멈췄어요."
    ]

    private static func hasUnknownReason(_ check: CompletionCheck) -> Bool {
        if let reason = check.reason, !["stopped", "limit_reached"].contains(reason), reasonTexts[reason] == nil { return true }
        if let stoppedBy = check.stoppedBy, stoppedTexts[stoppedBy] == nil { return true }
        return false
    }

    private static func reasonText(_ check: CompletionCheck) -> String? {
        switch check.reason {
        case nil: return nil
        case "stopped"?: return check.stoppedBy.flatMap { stoppedTexts[$0] }
        case "limit_reached"?:
            return [timesText(check), "고쳤지만 통과하지 못해서 멈췄어요. 어떻게 할지 말해 주세요."].compactMap { $0 }.joined(separator: " ")
        case let reason?: return reasonTexts[reason]
        }
    }
}
