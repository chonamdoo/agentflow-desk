import AgentFlowData
import AgentFlowDesignSystem
import AgentFlowDomain
import Factory
import SwiftUI

struct MobileSubscriptionServices: View {
    @Environment(\.composerUsageSource) private var source
    var selected: String?
    var compact = false

    var body: some View {
        if let profile = source?.profile {
            SubscriptionRail(profile: profile, selected: selected, compact: compact)
                .id(profile)
        }
    }
}

private struct SubscriptionRail: View {
    let profile: RemoteHostProfile
    let selected: String?
    let compact: Bool
    @State private var services: [MobileSubscription]?
    @State private var detail: MobileSubscription?
    @State private var failed = false
    @Environment(\.colorScheme) private var colorScheme

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
            if !compact {
                Text("계정과 사용량").font(AgentFlowFont.ui.weight(.semibold))
            }
            if let services {
                if services.isEmpty {
                    if !compact {
                        Text("표시할 구독 계정이 없습니다.").font(AgentFlowFont.xxs)
                    }
                } else {
                    ScrollView(.horizontal, showsIndicators: false) {
                        HStack(spacing: AgentFlowSpace.u2) {
                            ForEach(services) { service in
                                quotaButton(service, palette: palette)
                            }
                        }
                    }
                }
            } else if failed {
                Text(compact ? "잔량 미확인" : "구독 잔량을 확인할 수 없습니다.").font(AgentFlowFont.xxs)
            } else {
                ProgressView()
            }
        }
        .foregroundStyle(palette.fg)
        .task(id: selected) {
            services = nil
            failed = false
            detail = nil
            let repository = LiveAccountFailoverRepository(
                apiClient: Container.shared.apiClient(), profileStore: Container.shared.remoteProfileStore()
            )
            do {
                let result = try await repository.subscriptions(for: profile, selected: selected)
                try Task.checkCancellation()
                services = result
            } catch {
                if !Task.isCancelled { failed = true }
            }
        }
        .sheet(item: $detail) { service in
            NavigationStack {
                List {
                    ForEach(service.accounts) { account in
                        Section(account.label) {
                            if account.periods.isEmpty {
                                Text("남은 한도 미확인")
                            }
                            ForEach(account.periods) { period in
                                VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
                                    LabeledContent(period.label, value: period.remaining.map { "\($0)% 남음" } ?? "미확인")
                                    if let remaining = period.remaining {
                                        ProgressView(value: Double(remaining), total: 100)
                                            .tint(palette.ring)
                                    }
                                    if let reset = period.reset {
                                        Text("초기화 \(reset.formatted(date: .abbreviated, time: .shortened))")
                                            .font(AgentFlowFont.xxs)
                                            .foregroundStyle(palette.fg2)
                                    }
                                }
                            }
                        }
                    }
                }
                .navigationTitle(service.title + " 구독 사용량")
                .toolbar {
                    ToolbarItem(placement: .cancellationAction) {
                        Button("닫기") { detail = nil }
                    }
                }
            }
            .presentationDetents([.medium, .large])
        }
    }

    private func quotaButton(_ service: MobileSubscription, palette: AgentFlowPalette) -> some View {
        let primary = service.accounts.first?.primary
        let amount = (primary?.remaining).map { String($0) + "%" } ?? "—"
        let accessibilityValue = primary.map { $0.label + " 잔량 " + amount } ?? "미확인"
        return Button {
            detail = service
        } label: {
            HStack(spacing: AgentFlowSpace.u1) {
                ZStack {
                    Circle().stroke(palette.line2, lineWidth: AgentFlowBorder.thick)
                    if let remaining = primary?.remaining {
                        Circle()
                            .trim(from: 0, to: CGFloat(remaining) / 100)
                            .stroke(palette.ring, lineWidth: AgentFlowBorder.thick)
                            .rotationEffect(.degrees(-90))
                    }
                    Text(String(service.title.prefix(1))).font(AgentFlowFont.xxs.weight(.bold))
                }
                .frame(width: AgentFlowComponentSize.avatarMd, height: AgentFlowComponentSize.avatarMd)
                .accessibilityHidden(true)
                if !compact {
                    Text(amount).monospacedDigit()
                }
            }
            .font(AgentFlowFont.ui.weight(.medium))
            .padding(.horizontal, compact ? 0 : AgentFlowSpace.u2)
            .frame(minWidth: AgentFlowComponentSize.composerButton, minHeight: AgentFlowComponentSize.composerButton)
            .contentShape(Rectangle())
            .background(compact ? Color.clear : palette.s2, in: RoundedRectangle(cornerRadius: AgentFlowRadius.md))
        }
        .buttonStyle(.plain)
        .accessibilityLabel(service.title + " 구독 사용량 보기")
        .accessibilityValue(accessibilityValue)
    }
}
