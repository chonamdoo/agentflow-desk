import AgentFlowDesignSystem
import AgentFlowDomain
import SwiftUI

struct HomeTopChrome: View {
    @Environment(\.colorScheme) private var colorScheme
    let pillState: HomeConnectionPillState
    let hasAttentionDot: Bool
    let estopActive: Bool
    let onOpenDrawer: () -> Void
    let onTapPill: () -> Void

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let isDark = colorScheme == .dark
        let pillTint = palette.color(for: pillState.tone)
        let pillTextColor = pillState.tone == .idle
            ? palette.fg2
            : palette.badgeTextColor(for: pillState.tone, isDark: isDark)

        HStack(spacing: AgentFlowSpace.u2) {
            Button(action: onOpenDrawer) {
                ZStack(alignment: .topTrailing) {
                    Circle()
                        .fill(palette.s2.opacity(isDark ? 0.92 : 0.96))
                        .overlay(TopHighlightOverlay(cornerRadius: AgentFlowRadius.pill, color: palette.hl))
                        .overlay(Circle().strokeBorder(palette.line2, lineWidth: 1))
                        .frame(width: 40, height: 40)
                        .overlay {
                            VStack(alignment: .leading, spacing: 4.5) {
                                Capsule(style: .continuous)
                                    .fill(palette.fg)
                                    .frame(width: 15, height: 1.8)
                                Capsule(style: .continuous)
                                    .fill(palette.fg)
                                    .frame(width: 11, height: 1.8)
                            }
                        }
                    if hasAttentionDot || estopActive {
                        Circle()
                            .fill(estopActive ? palette.failed : palette.needs)
                            .frame(width: 8, height: 8)
                            .overlay(Circle().strokeBorder(palette.bg, lineWidth: 1.5))
                            .offset(x: -1, y: 1)
                    }
                }
                .frame(minWidth: 44, minHeight: 44)
                .contentShape(Circle())
            }
            .buttonStyle(TactilePillButtonStyle())
            .accessibilityLabel("빠른 메뉴 열기")
            .accessibilityIdentifier("home-drawer-button")

            Spacer(minLength: 0)

            Button(action: onTapPill) {
                HStack(spacing: 6) {
                    Circle()
                        .fill(estopActive ? palette.failed : pillTint)
                        .frame(width: 7, height: 7)
                    Text(pillState.title)
                        .font(AgentFlowFont.xxs.weight(.semibold))
                        .foregroundStyle(pillTextColor)
                        .lineLimit(1)
                        .fixedSize(horizontal: true, vertical: true)
                }
                .padding(.horizontal, 13)
                .frame(minHeight: 36)
                .background(
                    Capsule(style: .continuous)
                        .fill(
                            pillState.tone == .needs
                                ? pillTint.opacity(0.14)
                                : palette.s2.opacity(isDark ? 0.92 : 0.96)
                        )
                )
                .overlay(TopHighlightOverlay(cornerRadius: AgentFlowRadius.pill, color: palette.hl))
                .overlay(
                    Capsule(style: .continuous)
                        .strokeBorder(
                            pillState.tone == .needs ? pillTint.opacity(0.34) : palette.line2,
                            lineWidth: 1
                        )
                )
                .frame(minHeight: 44)
                .contentShape(Capsule(style: .continuous))
            }
            .buttonStyle(TactilePillButtonStyle())
            .accessibilityLabel(pillState.accessibilityLabel)
            .accessibilityIdentifier("home-status-pill")
        }
        .padding(.horizontal, AgentFlowSpace.u4)
        .padding(.top, AgentFlowSpace.u1)
        .padding(.bottom, AgentFlowSpace.u1)
        .background(
            LinearGradient(
                colors: [palette.bg.opacity(0.92), palette.bg.opacity(0)],
                startPoint: .top,
                endPoint: .bottom
            )
            .ignoresSafeArea(edges: .top)
        )
    }
}

struct HomeIdleHero: View {
    @Environment(\.colorScheme) private var colorScheme
    let greeting: String
    let idlePill: HomeConnectionPillState?
    let onTapPill: (HomeConnectionPillAction) -> Void

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let isDark = colorScheme == .dark

        VStack(spacing: AgentFlowSpace.u4) {
            BrandLogoView(size: 38, showTile: false)
            Text(greeting)
                .font(AgentFlowFont.display)
                .foregroundStyle(palette.fg)
                .multilineTextAlignment(.center)
                .accessibilityAddTraits(.isHeader)

            if let idlePill {
                let tint = palette.color(for: idlePill.tone)
                let textColor = idlePill.tone == .idle
                    ? palette.fg2
                    : palette.badgeTextColor(for: idlePill.tone, isDark: isDark)
                Button {
                    onTapPill(idlePill.action)
                } label: {
                    HStack(spacing: 6) {
                        Circle()
                            .fill(tint)
                            .frame(width: 7, height: 7)
                        Text(idlePill.title)
                            .font(AgentFlowFont.xxs.weight(.semibold))
                            .foregroundStyle(textColor)
                            .lineLimit(1)
                        Image(systemName: "chevron.right")
                            .font(.system(size: 10, weight: .semibold))
                            .foregroundStyle(palette.fg3)
                    }
                    .padding(.horizontal, 14)
                    .frame(minHeight: 36)
                    .background(
                        Capsule(style: .continuous)
                            .fill(idlePill.tone == .needs ? tint.opacity(0.14) : palette.s2)
                    )
                    .overlay(TopHighlightOverlay(cornerRadius: AgentFlowRadius.pill, color: palette.hl))
                    .overlay(
                        Capsule(style: .continuous)
                            .strokeBorder(idlePill.tone == .needs ? tint.opacity(0.32) : palette.line2, lineWidth: 1)
                    )
                    .frame(minHeight: 44)
                    .contentShape(Capsule(style: .continuous))
                }
                .buttonStyle(TactilePillButtonStyle())
                .accessibilityLabel(idlePill.accessibilityLabel)
            }
        }
        .frame(maxWidth: .infinity)
        .padding(.horizontal, AgentFlowSpace.u4)
    }
}

struct HomeUserBubble: View {
    @Environment(\.colorScheme) private var colorScheme
    let text: String

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let shape = RoundedRectangle(cornerRadius: AgentFlowRadius.xl, style: .continuous)

        HStack {
            Spacer(minLength: AgentFlowSpace.u8)
            Text(verbatim: text)
                .font(AgentFlowFont.body)
                .lineSpacing(4)
                .foregroundStyle(palette.fg)
                .textSelection(.enabled)
                .padding(.horizontal, 14)
                .padding(.vertical, 10)
                .background(shape.fill(palette.s2))
                .overlay(TopHighlightOverlay(cornerRadius: AgentFlowRadius.xl, color: palette.hl))
                .overlay(shape.strokeBorder(palette.line2, lineWidth: 1))
        }
        .frame(maxWidth: .infinity, alignment: .trailing)
    }
}

struct HomeAssistantProse: View {
    @Environment(\.colorScheme) private var colorScheme
    let text: String

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
            HStack(spacing: 6) {
                BrandLogoView(size: 14, showTile: false)
                Text(UserFacingCopy.homeAssistantName)
                    .font(AgentFlowFont.xxs.weight(.semibold))
                    .foregroundStyle(palette.fg3)
            }
            MarkdownText(
                text,
                font: AgentFlowFont.body,
                color: palette.fg,
                lineSpacing: 5
            )
            .textSelection(.enabled)
        }
        .padding(.vertical, AgentFlowSpace.u1)
    }
}

struct HomeAssistantThinkingRow: View {
    @Environment(\.colorScheme) private var colorScheme

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        HStack(spacing: AgentFlowSpace.u2) {
            ProgressView()
                .controlSize(.small)
            Text("응답을 준비하고 있어요")
                .font(AgentFlowFont.xxs)
                .foregroundStyle(palette.fg3)
        }
        .padding(.vertical, AgentFlowSpace.u1)
        .frame(maxWidth: .infinity, alignment: .leading)
    }
}

struct HomeAttentionCardsSection: View {
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    let cards: [BoardCard]
    let totalAttentionCount: Int
    let estopActive: Bool
    @Binding var isExpanded: Bool
    let onOpenCard: (BoardCard) -> Void
    let onOpenConfirmations: () -> Void

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let previewCards = Array(cards.prefix(3))
        let hasNeedsYou = previewCards.contains { $0.cardState == .needsYou }

        VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
            Button {
                withAnimation(reduceMotion ? nil : AgentFlowMotion.quickSpring) {
                    isExpanded.toggle()
                }
            } label: {
                HStack(spacing: AgentFlowSpace.u2) {
                    Circle()
                        .fill(hasNeedsYou ? palette.needs : palette.running)
                        .frame(width: 7, height: 7)
                    Text("진행 · 확인 카드")
                        .font(AgentFlowFont.ui.weight(.semibold))
                        .foregroundStyle(palette.fg)
                    Text("\(totalAttentionCount)")
                        .font(AgentFlowFont.xxs.weight(.bold))
                        .foregroundStyle(hasNeedsYou ? palette.badgeTextColor(for: .needs, isDark: colorScheme == .dark) : palette.fg2)
                        .padding(.horizontal, 7)
                        .padding(.vertical, 2)
                        .background(
                            Capsule(style: .continuous)
                                .fill(hasNeedsYou ? palette.needs.opacity(0.15) : palette.s2)
                        )
                    Spacer(minLength: 0)
                    Image(systemName: isExpanded ? "chevron.up" : "chevron.down")
                        .font(.system(size: 12, weight: .semibold))
                        .foregroundStyle(palette.fg3)
                }
                .padding(.horizontal, AgentFlowSpace.u3)
                .frame(minHeight: 44)
                .agentFlowCard(cornerRadius: AgentFlowRadius.lg)
            }
            .buttonStyle(TactileCardButtonStyle())
            .accessibilityIdentifier("home-attention-toggle")

            if isExpanded {
                VStack(spacing: AgentFlowSpace.u2) {
                    ForEach(previewCards) { card in
                        Button {
                            onOpenCard(card)
                        } label: {
                            HStack(spacing: AgentFlowSpace.u3) {
                                BotCharacterView(
                                    seed: card.characterSeed,
                                    state: estopActive ? .estopped : card.botCharacterState,
                                    size: 28,
                                    groundColor: palette.s1
                                )
                                VStack(alignment: .leading, spacing: 2) {
                                    Text(card.title)
                                        .font(AgentFlowFont.ui.weight(.semibold))
                                        .foregroundStyle(palette.fg)
                                        .lineLimit(1)
                                    let meta = card.metaLine(now: Date())
                                    if !meta.isEmpty {
                                        Text(meta)
                                            .font(AgentFlowFont.xxs)
                                            .foregroundStyle(palette.fg3)
                                            .lineLimit(1)
                                    }
                                }
                                Spacer(minLength: 0)
                                CardStateBadge(state: card.cardState, rawLabel: card.rawState)
                            }
                            .padding(AgentFlowSpace.u3)
                            .frame(maxWidth: .infinity, minHeight: 52, alignment: .leading)
                            .agentFlowCard(cornerRadius: AgentFlowRadius.lg)
                        }
                        .buttonStyle(TactileCardButtonStyle())
                    }

                    if totalAttentionCount > 3 {
                        Button(action: onOpenConfirmations) {
                            HStack {
                                Text("전체 확인 보기 (\(totalAttentionCount)건)")
                                    .font(AgentFlowFont.xxs.weight(.semibold))
                                    .foregroundStyle(palette.fg2)
                                Spacer(minLength: 0)
                                Image(systemName: "chevron.right")
                                    .font(.system(size: 11, weight: .semibold))
                                    .foregroundStyle(palette.fg4)
                            }
                            .padding(.horizontal, AgentFlowSpace.u3)
                            .frame(minHeight: 40)
                        }
                        .buttonStyle(.plain)
                    }
                }
            }
        }
    }
}

struct HomeQuickAccessSheet: View {
    @Environment(\.colorScheme) private var colorScheme
    let items: [HomeQuickAccessItem]
    let activeHostLabel: String?
    let onSelect: (HomeQuickAccessAction) -> Void
    let onClose: () -> Void
    var projects: [ProjectSummary] = []
    var onTarget: ((ProjectSummary) -> Void)?
    var installedVersion: String = InstalledAppIdentity.current().version
    var availableUpdateVersion: String?
    var onOpenAppUpdates: (() -> Void)?
    @State private var query = ""

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let isDark = colorScheme == .dark

        NavigationStack {
            ScrollView {
                VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
                    HStack(spacing: AgentFlowSpace.u3) {
                        BrandLogoView(size: 28, showTile: true)
                        VStack(alignment: .leading, spacing: 2) {
                            Text("AgentFlow")
                                .font(AgentFlowFont.title)
                                .foregroundStyle(palette.fg)
                            Text(activeHostLabel ?? "연결된 Desk 없음")
                                .font(AgentFlowFont.xxs)
                                .foregroundStyle(palette.fg3)
                        }
                        Spacer(minLength: 0)
                    }
                    .padding(.bottom, AgentFlowSpace.u1)

                    let filtered = items.filter { query.isEmpty || $0.title.localizedStandardContains(query) || $0.subtitle.localizedStandardContains(query) }
                    let matches = ProjectDirectory.matches(projects, query: query)
                    WorkspaceSearchField(text: $query, prompt: "메뉴와 프로젝트 검색") {
                        if matches.count == 1, let match = matches.first { onTarget?(match) }
                    }
                    VStack(spacing: 0) {
                        ForEach(Array(filtered.enumerated()), id: \.element.id) { index, item in
                            Button {
                                onSelect(item.id)
                            } label: {
                                HStack(spacing: AgentFlowSpace.u3) {
                                    RoundedRectangle(cornerRadius: AgentFlowRadius.sm, style: .continuous)
                                        .fill(palette.s2)
                                        .frame(width: 34, height: 34)
                                        .overlay {
                                            Image(systemName: item.systemImage)
                                                .font(.system(size: 14, weight: .semibold))
                                                .foregroundStyle(item.badgeTone == .failed ? palette.failed : palette.fg2)
                                        }
                                    VStack(alignment: .leading, spacing: 2) {
                                        Text(item.title)
                                            .font(AgentFlowFont.ui.weight(.semibold))
                                            .foregroundStyle(palette.fg)
                                        Text(item.subtitle)
                                            .font(AgentFlowFont.xxs)
                                            .foregroundStyle(palette.fg3)
                                            .lineLimit(1)
                                    }
                                    Spacer(minLength: 0)
                                    if let badgeText = item.badgeText {
                                        let tone = item.badgeTone ?? .idle
                                        let tint = palette.color(for: tone)
                                        Text(badgeText)
                                            .font(AgentFlowFont.xxs.weight(.bold))
                                            .foregroundStyle(palette.badgeTextColor(for: tone, isDark: isDark))
                                            .padding(.horizontal, 8)
                                            .padding(.vertical, 3)
                                            .background(Capsule(style: .continuous).fill(tint.opacity(0.15)))
                                    }
                                    Image(systemName: "chevron.right")
                                        .font(.system(size: 12, weight: .semibold))
                                        .foregroundStyle(palette.fg4)
                                }
                                .padding(.horizontal, AgentFlowSpace.u3)
                                .padding(.vertical, 10)
                                .frame(minHeight: 56)
                                .contentShape(Rectangle())
                            }
                            .buttonStyle(TactileCardButtonStyle())

                            if index < filtered.count - 1 {
                                Rectangle()
                                    .fill(palette.line)
                                    .frame(height: 1)
                                    .padding(.leading, 58)
                            }
                        }
                    }
                    .agentFlowCard(cornerRadius: AgentFlowRadius.xl)
                    if let onOpenAppUpdates,
                       query.isEmpty
                        || "앱 업데이트".localizedStandardContains(query)
                        || "버전".localizedStandardContains(query) {
                        Button(action: onOpenAppUpdates) {
                            HStack(spacing: AgentFlowSpace.u3) {
                                RoundedRectangle(cornerRadius: AgentFlowRadius.sm, style: .continuous)
                                    .fill(palette.merged.opacity(0.15))
                                    .frame(width: 34, height: 34)
                                    .overlay {
                                        Image(systemName: "arrow.down.to.line")
                                            .font(.system(size: 14, weight: .semibold))
                                            .foregroundStyle(palette.merged)
                                    }
                                VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
                                    Text("앱 업데이트")
                                        .font(AgentFlowFont.ui.weight(.semibold))
                                        .foregroundStyle(palette.fg)
                                    Text(
                                        availableUpdateVersion.map { "새 버전 \($0) · 현재 v\(installedVersion)" }
                                            ?? "이 휴대폰에 설치한 버전 확인 · v\(installedVersion)"
                                    )
                                    .font(AgentFlowFont.xxs)
                                    .foregroundStyle(palette.fg3)
                                    .lineLimit(1)
                                }
                                Spacer(minLength: 0)
                                if let availableUpdateVersion {
                                    Text(availableUpdateVersion)
                                        .font(AgentFlowFont.xxs.weight(.bold))
                                        .foregroundStyle(palette.merged)
                                        .padding(.horizontal, AgentFlowSpace.u2)
                                        .padding(.vertical, AgentFlowSpace.u1)
                                        .background(Capsule(style: .continuous).fill(palette.merged.opacity(0.15)))
                                }
                                Image(systemName: "chevron.right")
                                    .font(.system(size: 12, weight: .semibold))
                                    .foregroundStyle(palette.fg4)
                            }
                            .padding(.horizontal, AgentFlowSpace.u3)
                            .padding(.vertical, AgentFlowSpace.u3)
                            .frame(minHeight: 56)
                            .contentShape(Rectangle())
                        }
                        .buttonStyle(TactileCardButtonStyle())
                        .agentFlowCard(cornerRadius: AgentFlowRadius.xl)
                        .accessibilityIdentifier("quick-access-app-updates")
                    }
                    if let onTarget, !matches.isEmpty {
                        SectionHeading(text: "프로젝트로 전환 · \(matches.count)개")
                        LazyVStack(alignment: .leading) {
                            ForEach(matches) { project in
                                Button { onTarget(project) } label: {
                                    Label(project.name, systemImage: project.pinned == true ? "pin" : "folder")
                                        .multilineTextAlignment(.leading)
                                        .frame(maxWidth: .infinity, minHeight: 44, alignment: .leading)
                                        .contentShape(Rectangle())
                                }
                            }
                        }
                    } else if filtered.isEmpty {
                        Text("검색 결과가 없습니다.")
                    }
                }
                .padding(.horizontal, AgentFlowSpace.u4)
                .padding(.top, AgentFlowSpace.u3)
                .padding(.bottom, AgentFlowLayout.sheetBottomClearance)
            }
            .scrollBounceBehavior(.basedOnSize)
            .screenBackground(palette)
            .navigationTitle("빠른 이동")
            #if os(iOS)
            .navigationBarTitleDisplayMode(.inline)
            #endif
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("닫기", action: onClose)
                }
            }
        }
    }
}
