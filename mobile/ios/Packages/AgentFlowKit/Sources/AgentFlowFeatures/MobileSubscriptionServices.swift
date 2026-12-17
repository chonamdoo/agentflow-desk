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

private struct SubscriptionRail: View {
    let profile: RemoteHostProfile
    let selected: String?
    let compact: Bool
    let onReport: (() -> Void)?
    @State private var reportPending = false
    @Environment(\.scenePhase) private var phase
    @Environment(\.colorScheme) private var colorScheme
    @State private var reading: Reading = .loading
    @State private var detail: Detail?
    @State private var retry = 0

    private enum Reading {
        case loading, failed, unsupported
        case loaded([MobileSubscription])
    }

    private struct Detail: Identifiable {
        let id: MobileSubscription.ID
        let title: String
    }

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
            if !compact {
                Text("계정과 사용량").font(AgentFlowFont.ui.weight(.semibold))
            }
            content { services in
                ScrollView(.horizontal, showsIndicators: false) {
                    HStack(spacing: AgentFlowSpace.u2) {
                        ForEach(services) { service in
                            let multiple = services.contains { $0.provider == service.provider && $0.id != service.id }
                            quotaButton(service, showAccount: !compact || multiple, palette: palette)
                        }
                    }
                }
            }
        }
        .foregroundStyle(palette.fg)
        .onChange(of: phase) { _, newPhase in
            if newPhase != .active { reading = .loading }
        }
        .task(id: phase == .active ? retry : nil) {
            guard phase == .active else { return }
            await refresh()
        }
        .sheet(item: $detail, onDismiss: {
            if reportPending {
                reportPending = false
                onReport?()
            }
        }) { item in
            NavigationStack {
                content { services in
                    if let service = services.first(where: { $0.id == item.id }) {
                        List {
                            accountSection(service)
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
    private func content<Content: View>(@ViewBuilder loaded: ([MobileSubscription]) -> Content) -> some View {
        switch reading {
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
        case .loaded(let services):
            if services.isEmpty {
                Text("등록된 계정 없음").font(AgentFlowFont.xxs)
            } else {
                loaded(services)
            }
        }
    }

    private func refresh() async {
        let repository = LiveAccountFailoverRepository(
            apiClient: Container.shared.apiClient(), profileStore: Container.shared.remoteProfileStore()
        )
        do {
            while !Task.isCancelled {
                reading = .loading
                let page = try await repository.subscriptions(for: profile)
                try Task.checkCancellation()
                let now = Date()
                guard let snapshot = try page.readings(selected: selected, now: now) else {
                    reading = .unsupported
                    return
                }
                reading = .loaded(snapshot.rows)
                try await Task.sleep(for: .seconds(snapshot.refreshAfter))
            }
        } catch {
            if !Task.isCancelled { reading = .failed }
        }
    }

    private func accountSection(_ service: MobileSubscription) -> some View {
        Section(service.label) {
            LabeledContent("잔량", value: service.amount(at: Date()).label)
            if let period = service.windowId {
                let periodLabel = switch period.lowercased() {
                case "5h", "5hour", "five_hour": "5시간"
                case "weekly", "week", "7d", "seven_day": "주간"
                default: period
                }
                LabeledContent("한도 기준", value: periodLabel)
            }
            if let reset = service.reset, reset > Date() {
                LabeledContent("초기화", value: reset.formatted(date: .abbreviated, time: .shortened))
            }
            if let observed = service.observed {
                LabeledContent("확인 시각", value: observed.formatted(date: .abbreviated, time: .shortened))
            }
        }
    }

    private func quotaButton(_ service: MobileSubscription, showAccount: Bool, palette: AgentFlowPalette) -> some View {
        let amount = service.amount(at: Date())
        return Button {
            detail = Detail(id: service.id, title: service.title)
        } label: {
            VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
                Text(showAccount ? service.label : service.title)
                    .font(AgentFlowFont.xxs).lineLimit(1).foregroundStyle(palette.fg2)
                HStack(spacing: AgentFlowSpace.u1) {
                    if case .remaining(let percent) = amount {
                        ZStack {
                            Circle().stroke(palette.line2, lineWidth: AgentFlowBorder.thick)
                            Circle()
                                .trim(from: 0, to: CGFloat(percent) / 100)
                                .stroke(palette.ring, lineWidth: AgentFlowBorder.thick)
                                .rotationEffect(.degrees(-90))
                        }
                        .frame(width: AgentFlowComponentSize.iconSm, height: AgentFlowComponentSize.iconSm)
                        .accessibilityHidden(true)
                    }
                    Text(amount.label).font(AgentFlowFont.xxs.weight(.semibold)).monospacedDigit()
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
        .accessibilityIdentifier("subscription-" + service.provider)
    }
}
