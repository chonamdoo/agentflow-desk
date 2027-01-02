import Foundation

public struct ProviderFailoverPolicyData: Sendable, Equatable {
    public static let proactivePercentRange = 1...50

    public let autoSwitchOnLimit: Bool
    public let backupAccountIds: [String]
    public let ownerAutoRotate: Bool
    public let proactiveSwitchRemainingPct: Int?

    public init(
        autoSwitchOnLimit: Bool = false,
        backupAccountIds: [String] = [],
        ownerAutoRotate: Bool = false,
        proactiveSwitchRemainingPct: Int? = nil
    ) {
        self.autoSwitchOnLimit = autoSwitchOnLimit
        self.backupAccountIds = backupAccountIds
        self.ownerAutoRotate = ownerAutoRotate
        self.proactiveSwitchRemainingPct = proactiveSwitchRemainingPct.flatMap {
            Self.proactivePercentRange.contains($0) ? $0 : nil
        }
    }
}

extension ProviderAccountItem {
    private static let signedOutAuthStates: Set<String> = ["needs_login", "missing_key", "not_connected", "error"]
    private static let blockingFailures: Set<String> = [
        "cli_auth_expired", "account_org_mismatch", "workspace_permission_denied", "subscription_limit_exhausted"
    ]

    public var isBillingInactive: Bool {
        failureClass?.caseInsensitiveCompare("billing_inactive") == .orderedSame
    }

    public var canStartConversation: Bool { isVerified && !isBillingInactive }

    public var isOutOfQuota: Bool { isLimited || remainingPercent == 0 }

    private var isConnectedAccount: Bool {
        enabled
            && verificationState != "needs_login"
            && !Self.signedOutAuthStates.contains(authState ?? "")
    }

    public var isConnectedSubscriptionAccount: Bool {
        enabled && isSubscriptionCli && verificationState != "needs_login"
            && (authState == "error" || !Self.signedOutAuthStates.contains(authState ?? ""))
            && failureClass != "account_org_mismatch"
    }

    public var isUsable: Bool {
        isConnectedAccount
            && !isBillingInactive && !isOutOfQuota
            && !Self.blockingFailures.contains(failureClass ?? "")
    }

    public var isRotatable: Bool {
        isUsable && isSubscriptionCli && isVerified && isolationStatus == "isolated_verified"
    }
}

extension ProviderFailoverSlice {
    public var ownerAutoRotate: Bool { rotationPolicy?.ownerAutoRotate ?? false }

    public var usableAccountCount: Int { allAccounts.count(where: \.isUsable) }

    public var rotatableSiblingCount: Int {
        let preferred = rotationPolicy?.backupAccountIds ?? []
        return allAccounts.count { $0.isRotatable && (preferred.isEmpty || preferred.contains($0.id)) }
    }

    public var hasNoUsableAccount: Bool {
        usableAccountCount == 0 && allAccounts.contains(where: \.enabled)
    }

    public func earliestReset(after now: Date) -> Date? {
        allAccounts
            .filter { $0.enabled && !$0.isBillingInactive && $0.isOutOfQuota }
            .compactMap { HostResourcesFormatter.parseSampledAt($0.resetsAt) }
            .filter { $0 > now }
            .min()
    }

    public func billingInactiveDetail(for account: ProviderAccountItem) -> String? {
        guard account.isBillingInactive else { return nil }
        guard ownerAutoRotate else { return "결제가 멈춰 쓸 수 없어요" }
        return rotatableSiblingCount > 0 ? "자동 전환에서 제외됨 · 남은 계정으로 실행" : "자동 전환에서 제외됨"
    }
}

extension AccountFailoverState {
    public func ownerAutoRotate(for wire: String) -> Bool? {
        guard hasLoadedSnapshot, let provider = snapshot.providers.id(for: wire) else { return nil }
        return settingsSlice.slices.first { $0.provider == provider }?.ownerAutoRotate ?? false
    }
}

public enum OwnerAutoRotateCopy {
    public static let title = "구독 한도 시 자동 전환"
    public static let summary = "한도가 차면 내 다른 계정으로 이어서 실행해요"
    public static let proactiveTitle = "미리 바꾸기"
    public static let proactiveSummary = "남은 사용량 기준"
    public static let terms = "구독 약관 허용 범위 내에서 소유자 본인 계정만 자동 전환합니다"
    public static let phoneNotice = "휴대폰에서 시작한 일은 자동으로 전환하지 않아요. 한도가 차면 멈춰요."
    public static let singleAccount = "계정이 하나뿐이에요. 같은 AI의 계정을 하나 더 넣으면 전환할 수 있어요."
    public static let sameProviderOnly = "다른 회사의 AI로는 바꾸지 않아요."
    public static let billingBadge = "결제 중단"

    public static func status(isOn: Bool) -> String { isOn ? "켜짐" : "꺼짐" }

    public static func accountsTitle(isOn: Bool) -> String { isOn ? "이어 쓸 계정" : "계정" }

    public static func proactiveValue(_ percent: Int?) -> String {
        percent.map { "잔여 \($0)%" } ?? "0% 도달 시"
    }

    public static func noUsableTitle(providerName: String) -> String {
        "쓸 수 있는 \(providerName) 계정이 없어요"
    }

    public static func noUsableReason(earliestReset: Date?, now: Date) -> String {
        let kept = "하던 일은 멈췄고 그대로 남아 있어요."
        guard let earliestReset, earliestReset > now else { return kept }
        return "\(kept) 가장 먼저 풀리는 계정은 \(DurationCopy.untilReset(earliestReset, now: now))돼요."
    }
}

public struct FailoverTimelineLine: Sendable, Equatable {
    public let from: String
    public let cause: String
    public let to: String?
    public let outcome: String

    public var text: String { from + cause + (to ?? "") + outcome }

    public init(
        _ event: ProviderFailoverNotification,
        providers: ProviderDirectory,
        now: Date = Date(),
        timeZone: TimeZone = .current
    ) {
        let name = Self.name(label: event.fromAccountLabel, provider: event.fromProvider, providers: providers)
        let knownCause = Self.cause(for: event.reason)
        from = name
        if event.reason == "all_exhausted" {
            let reset = Self.localTime(event.resetsAt, now: now, timeZone: timeZone).map { " · \($0) 초기화" } ?? ""
            cause = " 한도 도달 · 전환할 계정 없음\(reset)"
            to = nil
            outcome = ""
        } else if event.hasDestination {
            let target = Self.name(label: event.toAccountLabel, provider: event.toProvider, providers: providers)
            cause = "\(knownCause.map { " \($0)" } ?? "") → "
            to = target
            outcome = Self.directionParticle(after: target) + (knownCause == nil ? " 계정 전환" : " 이어서 실행")
        } else {
            cause = " \(knownCause ?? "계정 상태 바뀜")"
            to = nil
            outcome = ""
        }
    }

    public static func localTime(_ raw: String?, now: Date = Date(), timeZone: TimeZone = .current) -> String? {
        guard let date = HostResourcesFormatter.parseSampledAt(raw) else { return nil }
        var calendar = Calendar(identifier: .gregorian)
        calendar.timeZone = timeZone
        let clock = BoardCard.clock(date, timeZone: timeZone)
        if calendar.isDate(date, inSameDayAs: now) { return clock }
        let day = calendar.dateComponents([.month, .day], from: date)
        return "\(day.month ?? 0)월 \(day.day ?? 0)일 \(clock)"
    }

    private static func cause(for reason: String) -> String? {
        switch reason {
        case "usage_limit_reached", "usage_limit_reached_next_turn_reseed": return "한도 도달"
        case "proactive_threshold": return "한도 임박"
        case "account_unavailable_fallback": return "사용 불가"
        case "reseed_target_revalidated": return "재확인"
        default: return nil
        }
    }

    private static func name(label: String?, provider: String?, providers: ProviderDirectory) -> String {
        if let label = nonBlank(label) { return label }
        return nonBlank(provider).map { providers.name(for: $0) } ?? "계정"
    }

    private static func nonBlank(_ raw: String?) -> String? {
        let trimmed = raw?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        return trimmed.isEmpty ? nil : trimmed
    }

    private static func directionParticle(after word: String) -> String {
        guard let scalar = word.unicodeScalars.last else { return "로" }
        if "036".unicodeScalars.contains(scalar) { return "으로" }
        guard (0xAC00...0xD7A3).contains(scalar.value) else { return "로" }
        let finalConsonant = (scalar.value - 0xAC00) % 28
        return finalConsonant == 0 || finalConsonant == 8 ? "로" : "으로"
    }
}

public struct ModelHandoffStep: Identifiable, Sendable, Equatable {
    public let id: String
    public let provider: String?
    public let accountBadge: String?
    public let label: String

    public init(
        id: String? = nil,
        provider: String? = nil,
        accountBadge: String? = nil,
        label: String
    ) {
        self.provider = provider
        self.accountBadge = accountBadge
        self.label = label
        self.id = id ?? "\(provider ?? "")|\(accountBadge ?? "")|\(label)"
    }

    public static func badgeText(accountLabel: String?, provider: String?) -> String? {
        let source = [accountLabel, provider]
            .compactMap { $0?.trimmingCharacters(in: .whitespacesAndNewlines) }
            .first { !$0.isEmpty }
        guard let source else { return nil }
        let scalars = source.unicodeScalars.filter { CharacterSet.alphanumerics.contains($0) }
        guard !scalars.isEmpty else { return nil }
        let prefix = String(String.UnicodeScalarView(scalars.prefix(2))).uppercased()
        return prefix.isEmpty ? nil : prefix
    }
}

public struct ModelHandoffChain: Sendable, Equatable {
    public static let noAvailableTargetLabel = "전환할 계정 없음"

    public let steps: [ModelHandoffStep]
    public let failedTarget: String?
    public let detailText: String?

    public init(
        steps: [ModelHandoffStep],
        failedTarget: String? = nil,
        detailText: String? = nil
    ) {
        self.steps = steps
        self.failedTarget = failedTarget
        self.detailText = detailText
    }

    public var isFailure: Bool {
        guard let failedTarget else { return false }
        return !failedTarget.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
    }

    public static func from(
        events: [ProviderFailoverNotification],
        providers: ProviderDirectory,
        now: Date = Date(),
        timeZone: TimeZone = .current
    ) -> ModelHandoffChain {
        var collected: [ModelHandoffStep] = []
        var failureTarget: String?
        var detail: String?

        func appendIfDistinct(_ step: ModelHandoffStep) {
            if let last = collected.last,
               last.label == step.label,
               last.provider == step.provider,
               last.accountBadge == step.accountBadge {
                return
            }
            let indexedId = "\(collected.count)-\(step.provider ?? "")-\(step.label)"
            collected.append(
                ModelHandoffStep(
                    id: indexedId,
                    provider: step.provider,
                    accountBadge: step.accountBadge,
                    label: step.label
                )
            )
        }

        for event in events {
            let line = FailoverTimelineLine(event, providers: providers, now: now, timeZone: timeZone)
            let fromStep = ModelHandoffStep(
                provider: event.fromProvider,
                accountBadge: ModelHandoffStep.badgeText(
                    accountLabel: event.fromAccountLabel,
                    provider: event.fromProvider
                ),
                label: line.from
            )
            appendIfDistinct(fromStep)
            if event.reason == "all_exhausted" {
                failureTarget = Self.noAvailableTargetLabel
                detail = line.text
            } else if event.hasDestination, let toName = line.to {
                let toStep = ModelHandoffStep(
                    provider: event.toProvider ?? event.fromProvider,
                    accountBadge: ModelHandoffStep.badgeText(
                        accountLabel: event.toAccountLabel,
                        provider: event.toProvider ?? event.fromProvider
                    ),
                    label: toName
                )
                appendIfDistinct(toStep)
                failureTarget = nil
                detail = nil
            } else {
                failureTarget = Self.noAvailableTargetLabel
                detail = line.text
            }
        }
        return ModelHandoffChain(
            steps: collected,
            failedTarget: failureTarget,
            detailText: detail
        )
    }
}

public struct SessionFailoverNotice: Sendable, Equatable {
    public let events: [ProviderFailoverNotification]
    public let anchorMessageId: String?

    public var event: ProviderFailoverNotification {
        events[events.count - 1]
    }

    public init(event: ProviderFailoverNotification, anchorMessageId: String?) {
        self.events = [event]
        self.anchorMessageId = anchorMessageId
    }

    public init(events: [ProviderFailoverNotification], anchorMessageId: String?) {
        precondition(!events.isEmpty)
        self.events = events
        self.anchorMessageId = anchorMessageId
    }

    public func appending(_ nextEvent: ProviderFailoverNotification, anchorMessageId: String?) -> SessionFailoverNotice {
        var next = events
        if next.last != nextEvent {
            next.append(nextEvent)
        }
        return SessionFailoverNotice(events: next, anchorMessageId: anchorMessageId)
    }
}
