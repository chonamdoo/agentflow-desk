import AgentFlowData
import AgentFlowDesignSystem
import AgentFlowDomain
import Factory
import SwiftUI

struct MobileSubscriptionServices: View {
    @Environment(\.composerUsageSource) private var source
    var selected: String?
    var compact = false
    var onReport: (() -> Void)?

    var body: some View {
        if let profile = source?.profile {
            SubscriptionRail(profile: profile, selected: selected, compact: compact, onReport: onReport)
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
        VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
            if !compact {
                Text("계정과 사용량").font(AgentFlowFont.ui.weight(.semibold))
            }
            content { services, now in
                ScrollView(.horizontal, showsIndicators: false) {
                    HStack(spacing: AgentFlowSpace.u2) {
                        ForEach(services) { service in
                            let multiple = services.contains { $0.provider == service.provider && $0.id != service.id }
                            quotaButton(service, now: now, showAccount: !compact || multiple, palette: palette)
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
            NavigationStack {
                content { services, now in
                    if let service = services.first(where: { $0.id == item.id }) {
                        List {
                            accountSection(service, now: now, palette: palette)
                            if onReport != nil {
                                Button("전체 사용량 리포트") {
                                    reportPending = true
                                    detail = nil
                                }
                            }
                        }
                    } else {
                        Text("표시할 구독 계정이 없습니다.")
                    }
                }
                .navigationTitle(item.title + " 구독 사용량")
                .toolbar {
                    ToolbarItem(placement: .cancellationAction) {
                        Button("닫기") { detail = nil }
                    }
                }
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

    private func accountSection(_ service: MobileSubscription, now: Date, palette: AgentFlowPalette) -> some View {
        Section(service.label) {
            LabeledContent("남은 한도") {
                Text(service.amount(at: now).label)
                    .foregroundStyle(service.amount(at: now).isAtLimit ? palette.failed : palette.fg2)
            }
            if let period = service.windowId {
                let periodLabel = switch period.lowercased() {
                case "5h", "5hour", "five_hour": "5시간"
                case "weekly", "week", "7d", "seven_day": "주간"
                default: period
                }
                LabeledContent("한도 기준", value: periodLabel)
            }
            if let reset = service.reset, reset > now {
                ResetCountdown(reset) { label, _ in
                    Text(label ?? "").foregroundStyle(palette.fg2)
                }
            }
            if let observed = service.observed,
               let label = UsageView.limitMeasuredLabel(observed, isStale: false, now: now) {
                LabeledContent("잰 시각", value: label)
            }
        }
    }

    private func quotaButton(_ service: MobileSubscription, now: Date, showAccount: Bool, palette: AgentFlowPalette) -> some View {
        let amount = service.amount(at: now)
        return Button {
            detail = Detail(id: service.id, title: service.title)
        } label: {
            VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
                Text(showAccount ? service.label : service.title)
                    .font(AgentFlowFont.xxs).lineLimit(1).foregroundStyle(palette.fg2)
                HStack(spacing: AgentFlowSpace.u1) {
                    if case .remaining(let percent) = amount {
                        ZStack {
                            Circle().stroke(amount.isAtLimit ? palette.failed : palette.line2, lineWidth: AgentFlowBorder.thick)
                            Circle()
                                .trim(from: 0, to: CGFloat(percent) / 100)
                                .stroke(palette.fg2, lineWidth: AgentFlowBorder.thick)
                                .rotationEffect(.degrees(-90))
                        }
                        .frame(width: AgentFlowComponentSize.iconSm, height: AgentFlowComponentSize.iconSm)
                        .accessibilityHidden(true)
                    }
                    Text(amount.label).font(AgentFlowFont.xxs.weight(.semibold)).monospacedDigit()
                        .foregroundStyle(amount.isAtLimit ? palette.failed : palette.fg)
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
