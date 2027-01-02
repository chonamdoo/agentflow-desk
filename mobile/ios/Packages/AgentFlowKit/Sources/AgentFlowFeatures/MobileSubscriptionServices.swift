import AgentFlowData
import AgentFlowDesignSystem
import AgentFlowDomain
import Factory
import SwiftUI

struct MobileSubscriptionServices: View {
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.composerUsageSource) private var source
    var selected: String?
    var compact = false
    var singleLine = false
    var onReport: (() -> Void)?

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        if singleLine {
            if let profile = source?.profile {
                SubscriptionRail(profile: profile, selected: selected, compact: compact, singleLine: true, onReport: onReport)
                    .id(profile)
            } else {
                Button {
                    onReport?()
                } label: {
                    HStack(spacing: AgentFlowSpace.u2) {
                        Text("사용량")
                            .lineLimit(1)
                            .truncationMode(.tail)
                        Spacer(minLength: 0)
                    }
                    .font(AgentFlowFont.ui)
                    .foregroundStyle(palette.fg3)
                    .frame(maxWidth: .infinity, minHeight: AgentFlowComponentSize.controlLg, alignment: .leading)
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityIdentifier("home-drawer-usage")
            }
        } else if let profile = source?.profile {
            SubscriptionRail(profile: profile, selected: selected, compact: compact, singleLine: false, onReport: onReport)
                .id(profile)
        } else {
            Text("연결 필요").font(AgentFlowFont.xxs)
        }
    }
}

extension MobileSubscription.Amount {
    var isAtLimit: Bool { self == .remaining(0) }

    var label: String {
        switch self {
        case .remaining(let percent): "\(percent)% 남음"
        case .unknown: "미확인"
        case .expired: "만료"
        case .stale: "갱신 필요"
        case .unmetered: "한도 없음"
        }
    }
}

struct SubscriptionRailState {
    struct Request: Equatable {
        let profile: RemoteHostProfile
        let selected: String?
        let phase: ScenePhase
        let retry: Int
    }

    enum Reading {
        case loading, failed, unsupported
        case loaded([MobileSubscription], Date)
    }

    private var request: Request?
    private var reading: Reading = .loading

    func current(for key: Request) -> Reading {
        key.phase == .active && key == request ? reading : .loading
    }

    mutating func begin(_ key: Request, now: Date) {
        if case let .loaded(rows, _) = current(for: key) {
            reading = .loaded(rows, now)
        } else {
            reading = .loading
        }
        request = key
    }

    mutating func finish(_ result: Reading, for key: Request) {
        guard key.phase == .active, key == request else { return }
        reading = result
    }
}

private struct SubscriptionRail: View {
    let profile: RemoteHostProfile
    let selected: String?
    let compact: Bool
    var singleLine = false
    let onReport: (() -> Void)?
    @State private var reportPending = false
    @Environment(\.scenePhase) private var phase
    @Environment(\.colorScheme) private var colorScheme
    @State private var state = SubscriptionRailState()
    @State private var detail: Detail?
    @State private var retry = 0

    private var request: SubscriptionRailState.Request {
        SubscriptionRailState.Request(profile: profile, selected: selected, phase: phase, retry: retry)
    }

    private struct Detail: Identifiable {
        let id: MobileSubscription.ID
        let title: String
    }

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let key = request
        Group {
            if singleLine {
                singleLineUsageRow(palette: palette)
            } else {
                VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
                    if !compact {
                        Text("계정과 사용량").font(AgentFlowFont.ui.weight(.semibold))
                    }
                    content { services, now in
                        ScrollView(.horizontal, showsIndicators: false) {
                            HStack(spacing: compact ? AgentFlowSpace.u4 : AgentFlowSpace.u2) {
                                ForEach(services) { service in
                                    let multiple = services.contains { $0.provider == service.provider && $0.id != service.id }
                                    quotaButton(service, now: now, showAccount: !compact || multiple, palette: palette)
                                }
                            }
                        }
                    }
                }
            }
        }
        .foregroundStyle(palette.fg)
        .onChange(of: key) { old, new in
            if new.phase != .active { state = SubscriptionRailState() }
            if old.profile != new.profile || old.selected != new.selected {
                reportPending = false
                detail = nil
            }
        }
        .task(id: key) {
            guard key.phase == .active else { return }
            await refresh(key)
        }
        .sheet(item: $detail, onDismiss: {
            if reportPending {
                reportPending = false
                onReport?()
            }
        }) { item in
            NaraSheet(
                title: item.title + " 구독 사용량",
                onClose: { detail = nil },
                backgroundColor: palette.bg
            ) {
                content { services, now in
                    if let service = services.first(where: { $0.id == item.id }) {
                        VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
                            accountDetailRows(service, now: now, palette: palette)
                            if onReport != nil {
                                Button {
                                    reportPending = true
                                    detail = nil
                                } label: {
                                    HStack {
                                        Text("전체 사용량 리포트")
                                            .font(AgentFlowFont.ui.weight(.medium))
                                            .foregroundStyle(palette.fg)
                                        Spacer(minLength: AgentFlowSpace.u2)
                                        Image(systemName: "chevron.right")
                                            .font(.system(size: AgentFlowComponentSize.iconSm, weight: .semibold))
                                            .foregroundStyle(palette.fg4)
                                    }
                                    .frame(maxWidth: .infinity, minHeight: AgentFlowComponentSize.controlMd)
                                    .contentShape(Rectangle())
                                }
                                .buttonStyle(.plain)
                            }
                        }
                    } else {
                        NaraNote(message: "표시할 구독 계정이 없습니다.", tone: .neutral)
                    }
                }
                .padding(.top, AgentFlowSpace.u2)
            }
            .presentationDetents([.medium, .large])
        }
    }

    @ViewBuilder
    private func content<Content: View>(@ViewBuilder loaded: @escaping ([MobileSubscription], Date) -> Content) -> some View {
        switch state.current(for: request) {
        case .loading:
            ProgressView().accessibilityLabel("구독 잔량 확인 중")
        case .failed:
            Button { retry &+= 1 } label: {
                Label("한도 조회 실패 · 재시도", systemImage: "arrow.clockwise")
                    .font(AgentFlowFont.xxs)
                    .frame(minHeight: AgentFlowComponentSize.composerButton)
            }
        case .unsupported:
            Text("구독 요약 미지원").font(AgentFlowFont.xxs)
        case .loaded(let services, let now):
            if services.isEmpty {
                Text("등록된 계정 없음").font(AgentFlowFont.xxs)
            } else {
                let resets = services.compactMap(\.reset).filter { $0 > now }.sorted()
                TimelineView(.explicit([now] + resets)) { tick in
                    loaded(services, max(tick.date, Date()))
                }
            }
        }
    }

    static func representativeRemainingLabel(
        services: [MobileSubscription],
        selectedAccount: String?,
        now: Date
    ) -> String? {
        if let selectedAccount,
           let matched = services.first(where: { $0.accountId == selectedAccount }),
           case .remaining(let percent) = matched.amount(at: now) {
            return "\(percent)% 남음"
        }
        let valid = services.compactMap { service -> Int? in
            if case .remaining(let percent) = service.amount(at: now) { return percent }
            return nil
        }
        guard valid.count == 1, let single = valid.first else { return nil }
        return "\(single)% 남음"
    }

    static func usageFooterAlertSummary(
        services: [MobileSubscription],
        now: Date
    ) -> (label: String, isExhausted: Bool)? {
        var exhaustedCount = 0
        var imminentCount = 0
        for service in services {
            switch service.amount(at: now) {
            case .remaining(let percent):
                if percent == 0 {
                    exhaustedCount += 1
                } else if percent <= 10 {
                    imminentCount += 1
                }
            case .expired:
                exhaustedCount += 1
            case .unknown, .stale, .unmetered:
                break
            }
        }
        if exhaustedCount > 0 && imminentCount > 0 {
            return ("\(exhaustedCount)개 소진 · \(imminentCount)개 임박", true)
        }
        if exhaustedCount > 0 {
            return ("사용량 소진", true)
        }
        if imminentCount > 0 {
            return ("\(imminentCount)개 임박", false)
        }
        return nil
    }

    private func singleLineUsageRow(palette: AgentFlowPalette) -> some View {
        Button {
            onReport?()
        } label: {
            HStack(spacing: AgentFlowSpace.u2) {
                Text("사용량")
                    .font(AgentFlowFont.ui)
                    .foregroundStyle(palette.fg3)
                    .lineLimit(1)
                    .truncationMode(.tail)
                Spacer(minLength: AgentFlowSpace.u2)
                if case .loaded(let services, let now) = state.current(for: request) {
                    let currentNow = max(now, Date())
                    if let alert = Self.usageFooterAlertSummary(services: services, now: currentNow) {
                        Text(alert.label)
                            .font(AgentFlowFont.xxs.weight(.semibold))
                            .monospacedDigit()
                            .foregroundStyle(alert.isExhausted ? palette.failed : palette.amb)
                            .lineLimit(1)
                            .accessibilityIdentifier("home-drawer-usage-exhausted")
                    } else if let summary = Self.representativeRemainingLabel(
                        services: services,
                        selectedAccount: selected,
                        now: currentNow
                    ) {
                        Text(summary)
                            .font(AgentFlowFont.xxs)
                            .monospacedDigit()
                            .foregroundStyle(palette.fg3)
                            .lineLimit(1)
                    }
                }
            }
            .padding(.trailing, AgentFlowSpace.u2)
            .frame(maxWidth: .infinity, minHeight: AgentFlowComponentSize.controlLg, alignment: .leading)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityIdentifier("home-drawer-usage")
    }

    private func refresh(_ key: SubscriptionRailState.Request) async {
        let repository = LiveAccountFailoverRepository(
            apiClient: Container.shared.apiClient(), profileStore: Container.shared.remoteProfileStore()
        )
        do {
            while !Task.isCancelled {
                state.begin(key, now: Date())
                let page = try await repository.subscriptions(for: key.profile)
                try Task.checkCancellation()
                let now = Date()
                guard let snapshot = try page.readings(selected: key.selected, now: now) else {
                    state.finish(.unsupported, for: key)
                    return
                }
                state.finish(.loaded(snapshot.rows, now), for: key)
                try await Task.sleep(for: .seconds(snapshot.refreshAfter))
            }
        } catch {
            if !Task.isCancelled { state.finish(.failed, for: key) }
        }
    }

    private func accountDetailRows(_ service: MobileSubscription, now: Date, palette: AgentFlowPalette) -> some View {
        let amount = service.amount(at: now)
        return VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
            Text(service.label)
                .font(AgentFlowFont.xxs.weight(.semibold))
                .foregroundStyle(palette.fg3)
            VStack(spacing: AgentFlowSpace.u2_5) {
                HStack {
                    Text("남은 한도")
                        .font(AgentFlowFont.ui)
                        .foregroundStyle(palette.fg2)
                    Spacer(minLength: AgentFlowSpace.u2)
                    Text(amount.label)
                        .font(AgentFlowFont.ui.weight(.medium))
                        .monospacedDigit()
                        .foregroundStyle(amount.isAtLimit ? palette.failed : palette.fg)
                }
                if let period = service.windowId {
                    let periodLabel = switch period.lowercased() {
                    case "5h", "5hour", "five_hour": "5시간"
                    case "weekly", "week", "7d", "seven_day": "주간"
                    default: period
                    }
                    HStack {
                        Text("한도 기준")
                            .font(AgentFlowFont.ui)
                            .foregroundStyle(palette.fg2)
                        Spacer(minLength: AgentFlowSpace.u2)
                        Text(periodLabel)
                            .font(AgentFlowFont.ui)
                            .foregroundStyle(palette.fg)
                    }
                }
                if let reset = service.reset, reset > now {
                    HStack {
                        Text("초기화")
                            .font(AgentFlowFont.ui)
                            .foregroundStyle(palette.fg2)
                        Spacer(minLength: AgentFlowSpace.u2)
                        ResetCountdown(reset) { label, _ in
                            Text(label ?? "")
                                .font(AgentFlowFont.ui)
                                .foregroundStyle(palette.fg)
                        }
                    }
                }
                if let observed = service.observed,
                   let label = UsageView.limitMeasuredLabel(observed, isStale: false, now: now) {
                    HStack {
                        Text("잰 시각")
                            .font(AgentFlowFont.ui)
                            .foregroundStyle(palette.fg2)
                        Spacer(minLength: AgentFlowSpace.u2)
                        Text(label)
                            .font(AgentFlowFont.ui)
                            .foregroundStyle(palette.fg3)
                    }
                }
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    private func quotaButton(_ service: MobileSubscription, now: Date, showAccount: Bool, palette: AgentFlowPalette) -> some View {
        let amount = service.amount(at: now)
        return Button {
            detail = Detail(id: service.id, title: service.title)
        } label: {
            VStack(alignment: .leading, spacing: AgentFlowSpace.u0_5) {
                Text(showAccount ? service.label : service.title)
                    .font(AgentFlowFont.xxxs)
                    .lineLimit(1)
                    .foregroundStyle(palette.fg3)
                HStack(spacing: AgentFlowSpace.u1) {
                    if case .remaining(let percent) = amount {
                        ZStack {
                            Circle().stroke(amount.isAtLimit ? palette.failed : palette.line2, lineWidth: AgentFlowBorder.focus)
                            Circle()
                                .trim(from: 0, to: CGFloat(percent) / 100)
                                .stroke(palette.fg2, lineWidth: AgentFlowBorder.focus)
                                .rotationEffect(.degrees(-90))
                        }
                        .frame(width: AgentFlowComponentSize.iconSm, height: AgentFlowComponentSize.iconSm)
                        .accessibilityHidden(true)
                    }
                    Text(amount.label)
                        .font(AgentFlowFont.xxs.weight(compact ? .medium : .semibold))
                        .monospacedDigit()
                        .foregroundStyle(amount.isAtLimit ? palette.failed : (compact ? palette.fg2 : palette.fg))
                }
            }
            .frame(maxWidth: AgentFlowComponentSize.controlMd * 3, alignment: .leading)
            .padding(.horizontal, compact ? 0 : AgentFlowSpace.u2)
            .frame(minWidth: AgentFlowComponentSize.composerButton, minHeight: AgentFlowComponentSize.controlMd)
            .contentShape(Rectangle())
            .background(compact ? Color.clear : palette.s2, in: RoundedRectangle(cornerRadius: AgentFlowRadius.md))
        }
        .buttonStyle(.plain)
        .accessibilityLabel(service.label + " 구독 사용량 보기")
        .accessibilityValue(amount.label)
        .accessibilityIdentifier("subscription-" + service.provider + ":" + service.accountId)
    }
}
