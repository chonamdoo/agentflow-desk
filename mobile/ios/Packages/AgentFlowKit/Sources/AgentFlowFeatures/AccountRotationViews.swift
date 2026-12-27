import AgentFlowDesignSystem
import AgentFlowDomain
import SwiftUI

struct OwnerAutoRotateStatusView: View {
    @Environment(\.colorScheme) private var colorScheme
    let providerWire: String
    let policy: ProviderFailoverPolicyData

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
            row(
                title: OwnerAutoRotateCopy.title,
                summary: OwnerAutoRotateCopy.summary,
                value: OwnerAutoRotateCopy.status(isOn: policy.ownerAutoRotate),
                palette: palette
            )
            .accessibilityIdentifier("owner-auto-rotate-status-\(providerWire)")
            if policy.ownerAutoRotate {
                row(
                    title: OwnerAutoRotateCopy.proactiveTitle,
                    summary: OwnerAutoRotateCopy.proactiveSummary,
                    value: OwnerAutoRotateCopy.proactiveValue(policy.proactiveSwitchRemainingPct),
                    palette: palette
                )
                .accessibilityIdentifier("owner-auto-rotate-proactive-\(providerWire)")
            }
            ForEach(
                [OwnerAutoRotateCopy.terms, OwnerAutoRotateCopy.phoneNotice, OwnerAutoRotateCopy.readOnlyNotice],
                id: \.self
            ) { notice in
                AccountCaption(text: notice)
            }
        }
    }

    private func row(title: String, summary: String, value: String, palette: AgentFlowPalette) -> some View {
        HStack(spacing: AgentFlowSpace.u2) {
            VStack(alignment: .leading, spacing: AgentFlowSpace.u0_5) {
                Text(title).font(AgentFlowFont.ui).foregroundStyle(palette.fg)
                Text(summary).font(AgentFlowFont.xxs).foregroundStyle(palette.fg3)
            }
            .fixedSize(horizontal: false, vertical: true)
            Spacer(minLength: 0)
            HStack(spacing: AgentFlowSpace.u1) {
                Image(systemName: "lock")
                    .font(.system(size: AgentFlowComponentSize.iconSm, weight: .semibold))
                    .accessibilityHidden(true)
                Text(value).font(AgentFlowFont.ui)
            }
            .foregroundStyle(palette.fg3)
            .fixedSize()
            .layoutPriority(1)
        }
        .frame(minHeight: AgentFlowLayout.controlMinHeight)
        .fixedSize(horizontal: false, vertical: true)
        .accessibilityElement(children: .combine)
    }
}

struct AccountCaption: View {
    @Environment(\.colorScheme) private var colorScheme
    let text: String

    var body: some View {
        Text(text)
            .font(AgentFlowFont.xxs)
            .foregroundStyle(AgentFlowPalette.resolved(for: colorScheme).fg3)
            .fixedSize(horizontal: false, vertical: true)
    }
}

struct NoUsableAccountNote: View {
    let slice: ProviderFailoverSlice

    var body: some View {
        TimelineView(.everyMinute) { _ in
            let now = Date()
            NaraNote(
                message: OwnerAutoRotateCopy.noUsableTitle(providerName: slice.providerName),
                reason: OwnerAutoRotateCopy.noUsableReason(earliestReset: slice.earliestReset(after: now), now: now),
                tone: .failed
            )
        }
        .fixedSize(horizontal: false, vertical: true)
        .accessibilityIdentifier("accounts-none-usable-\(slice.provider.wire)")
    }
}

struct SessionFailoverLine: View {
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.dynamicTypeSize) private var dynamicTypeSize
    @Environment(\.providerDirectory) private var providers
    let event: ProviderFailoverNotification

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let line = FailoverTimelineLine(event, providers: providers)
        HStack(spacing: AgentFlowSpace.u2) {
            Image(systemName: "arrow.triangle.2.circlepath")
                .font(.system(size: AgentFlowComponentSize.iconSm, weight: .semibold))
                .frame(width: AgentFlowComponentSize.iconMd)
            if let to = line.to, !dynamicTypeSize.isAccessibilitySize {
                HStack(spacing: 0) {
                    Text(line.from).truncationMode(.tail)
                    Text(line.cause).layoutPriority(1)
                    Text(to).truncationMode(.tail)
                    Text(line.outcome).layoutPriority(1)
                }
                .lineLimit(1)
            } else {
                Text(line.text).fixedSize(horizontal: false, vertical: true)
            }
            Spacer(minLength: 0)
        }
        .font(AgentFlowFont.xxs)
        .foregroundStyle(palette.fg3)
        .frame(minHeight: AgentFlowSpace.u7)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(line.text)
        .accessibilityIdentifier("session-failover-line")
    }
}
