import AgentFlowAGUI
import AgentFlowDesignSystem
import AgentFlowDomain
import SwiftUI

struct WorkspaceMenuButton: View {
    @Environment(\.colorScheme) private var colorScheme
    let hasAttentionDot: Bool
    let estopActive: Bool
    let onOpenDrawer: () -> Void

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        Button(action: onOpenDrawer) {
            ZStack(alignment: .topTrailing) {
                ShellActionSymbol("line.3.horizontal", size: AgentFlowComponentSize.iconMd)
                    .foregroundStyle(palette.fg)
                    .frame(width: AgentFlowComponentSize.composerButton, height: AgentFlowComponentSize.composerButton)
                    .contentShape(Rectangle())
                if hasAttentionDot || estopActive {
                    Circle()
                        .fill(estopActive ? palette.failed : palette.needs)
                        .frame(width: AgentFlowSpace.u2, height: AgentFlowSpace.u2)
                        .overlay(Circle().strokeBorder(palette.bg, lineWidth: AgentFlowBorder.thick))
                        .offset(x: -AgentFlowBorder.hairline, y: AgentFlowBorder.hairline)
                }
            }
            .frame(minWidth: AgentFlowComponentSize.composerButton, minHeight: AgentFlowComponentSize.composerButton)
            .contentShape(Circle())
        }
        .buttonStyle(TactilePillButtonStyle())
        .accessibilityLabel("빠른 메뉴 열기")
        .accessibilityIdentifier("home-drawer-button")
    }
}

struct ConversationTitle: View {
    @Environment(\.colorScheme) private var colorScheme
    let title: String
    let subtitle: String?
    var focus: AccessibilityFocusState<Bool>.Binding?
    let onSwitchProject: () -> Void

    var body: some View {
        if let focus {
            button.accessibilityFocused(focus)
        } else {
            button
        }
    }

    private var button: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        return Button(action: onSwitchProject) {
            VStack(alignment: .leading, spacing: 0) {
                HStack(spacing: AgentFlowSpace.u1) {
                    Text(title)
                        .font(AgentFlowFont.ui.weight(.bold))
                        .foregroundStyle(palette.fg)
                        .lineLimit(1)
                        .truncationMode(.middle)
                    Image(systemName: "chevron.down")
                        .font(AgentFlowFont.xxs)
                        .foregroundStyle(palette.fg2)
                        .fixedSize()
                        .accessibilityHidden(true)
                }
                if let subtitle, !subtitle.isEmpty {
                    Text(subtitle)
                        .font(AgentFlowFont.xxs)
                        .foregroundStyle(palette.fg2)
                        .lineLimit(1)
                }
            }
            .frame(maxWidth: .infinity, minHeight: AgentFlowComponentSize.composerButton, alignment: .leading)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel([title, subtitle ?? ""].filter { !$0.isEmpty }.joined(separator: ", "))
        .accessibilityHint("프로젝트를 바꿉니다.")
        .accessibilityAddTraits([.isButton, .isHeader])
        .accessibilityIdentifier("home-project-target")
    }
}

struct ConversationStatusButton: View {
    @Environment(\.colorScheme) private var colorScheme
    let pillState: HomeConnectionPillState
    let estopActive: Bool
    let action: () -> Void

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        Button(action: action) {
            ShellActionSymbol(estopActive ? "stop.circle" : pillState.tone == .needs ? "exclamationmark.circle" : "laptopcomputer")
                .foregroundStyle(palette.fg)
                .frame(width: AgentFlowComponentSize.composerButton, height: AgentFlowComponentSize.composerButton)
                .background(palette.s2, in: Circle())
                .overlay(Circle().strokeBorder(palette.line, lineWidth: AgentFlowBorder.hairline))
                .overlay {
                    Circle()
                        .fill(estopActive ? palette.failed : palette.color(for: pillState.tone))
                        .frame(width: AgentFlowLayout.statusDotDiameter, height: AgentFlowLayout.statusDotDiameter)
                        .overlay(Circle().strokeBorder(palette.s2, lineWidth: AgentFlowLayout.statusDotBorder))
                        .offset(x: AgentFlowSpace.u2, y: AgentFlowSpace.u2)
                }
                .contentShape(Circle())
        }
        .buttonStyle(TactilePillButtonStyle())
        .accessibilityLabel(pillState.accessibilityLabel)
        .accessibilityIdentifier("home-status-pill")
    }
}

struct HomeTopChrome: View {
    @Environment(\.colorScheme) private var colorScheme
    var title: String = "AgentFlow"
    var subtitle: String?
    let pillState: HomeConnectionPillState
    let hasAttentionDot: Bool
    let estopActive: Bool
    let onOpenDrawer: () -> Void
    let onTapPill: () -> Void
    var onChooseProject: (() -> Void)?
    var projectFocus: AccessibilityFocusState<Bool>.Binding?
    var targetDisabled = false

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        HStack(spacing: AgentFlowSpace.u2) {
            WorkspaceMenuButton(hasAttentionDot: hasAttentionDot, estopActive: estopActive, onOpenDrawer: onOpenDrawer)

            if let onChooseProject {
                ConversationTitle(title: title, subtitle: subtitle, focus: projectFocus, onSwitchProject: onChooseProject)
                    .disabled(targetDisabled)
            } else {
                Text(title)
                    .font(AgentFlowFont.title.weight(.bold))
                    .foregroundStyle(palette.fg)
                    .lineLimit(1)
                    .frame(maxWidth: .infinity)
                    .accessibilityAddTraits(.isHeader)
                    .accessibilityIdentifier("home-header-title")
            }

            ConversationStatusButton(pillState: pillState, estopActive: estopActive, action: onTapPill)
        }
        .padding(.horizontal, AgentFlowSpace.u3)
        .padding(.top, AgentFlowSpace.u1)
        .padding(.bottom, AgentFlowSpace.u1)
    }
}

struct StarterSuggestionCard: View {
    @Environment(\.colorScheme) private var colorScheme
    let title: String
    let systemImage: String
    let trailingSystemImage: String
    let tone: HomeStarterItem.IconTone
    var compactHeight = false
    var supportingText: String?
    let action: () -> Void

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let tile = tone.colors(in: palette)
        let supportingText = self.supportingText.flatMap {
            $0.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty ? nil : $0
        }
        let minHeight = compactHeight ? AgentFlowComponentSize.controlLg : AgentFlowLayout.starterHeight
        let containerShape = RoundedRectangle(cornerRadius: AgentFlowRadius.lg, style: .continuous)
        Button(action: action) {
            HStack(spacing: AgentFlowSpace.u3) {
                RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous)
                    .fill(tile.background)
                    .frame(width: AgentFlowComponentSize.avatarMd, height: AgentFlowComponentSize.avatarMd)
                    .overlay {
                        Image(systemName: systemImage)
                            .font(.system(size: AgentFlowComponentSize.iconMd, weight: .semibold))
                            .foregroundStyle(tile.foreground)
                    }
                    .accessibilityHidden(true)
                VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
                    Text(title)
                        .font(AgentFlowFont.ui.weight(.semibold))
                        .foregroundStyle(palette.fg)
                        .fixedSize(horizontal: false, vertical: true)
                    if let supportingText {
                        Text(supportingText)
                            .font(AgentFlowFont.xxs)
                            .foregroundStyle(palette.fg3)
                            .lineLimit(2)
                    }
                }
                .multilineTextAlignment(.leading)
                Spacer(minLength: AgentFlowSpace.u2)
                Image(systemName: trailingSystemImage)
                    .font(.system(size: supportingText == nil ? AgentFlowComponentSize.iconLg : AgentFlowComponentSize.iconSm, weight: .medium))
                    .foregroundStyle(palette.fg3)
                    .accessibilityHidden(true)
            }
            .padding(.horizontal, AgentFlowSpace.u4)
            .padding(.vertical, compactHeight ? AgentFlowSpace.u2 : AgentFlowSpace.u3)
            .frame(maxWidth: .infinity, minHeight: supportingText == nil ? minHeight : max(AgentFlowSpace.u9, AgentFlowComponentSize.controlLg), alignment: .leading)
            .background(containerShape.fill(supportingText == nil ? palette.s1 : palette.s2))
            .overlay(containerShape.strokeBorder(palette.line, lineWidth: AgentFlowBorder.hairline))
            .contentShape(containerShape)
        }
        .buttonStyle(TactileCardButtonStyle())
    }
}

struct HomeStartSection: View {
    @ScaledMetric(relativeTo: .title) private var scaledTitle = AgentFlowTypeSize.title
    @Environment(\.colorScheme) private var colorScheme
    let items: [HomeStarterItem]
    let showStarters: Bool
    let idlePill: HomeConnectionPillState?
    let onTapPill: (HomeConnectionPillAction) -> Void
    let onSelectStarter: (HomeStarterItem) -> Void
    var width: CGFloat = 0
    var compactHeight = false
    var onOpenBots: (() -> Void)?

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let isDark = colorScheme == .dark

        let heading = AgentFlowFont.startHeading(width: width, scaledTitle: scaledTitle)
        let emblem = compactHeight ? AgentFlowComponentSize.avatarMd : AgentFlowComponentSize.controlLg
        VStack(spacing: compactHeight ? AgentFlowSpace.u2 : AgentFlowSpace.u4) {
            VStack(spacing: compactHeight ? AgentFlowSpace.u1 : AgentFlowSpace.u2) {
                BrandLogoView(size: emblem)
                    .padding(.bottom, AgentFlowSpace.u1)
                    .accessibilityIdentifier("home-start-emblem")
                Text(HomeStartCopy.title)
                    .font(heading.font)
                    .lineSpacing(heading.lineSpacing)
                    .frame(minHeight: heading.lineHeight)
                    .foregroundStyle(palette.fg)
                    .multilineTextAlignment(.center)
                    .fixedSize(horizontal: false, vertical: true)
                    .accessibilityAddTraits(.isHeader)
                    .accessibilityIdentifier("home-start-title")
                if let onOpenBots {
                    Button(action: onOpenBots) {
                        HStack(spacing: AgentFlowSpace.u1_5) {
                            Label(AppTab.bots.navigationTitle, systemImage: "bubble.left.and.bubble.right")
                            Image(systemName: "chevron.right").accessibilityHidden(true)
                        }
                        .font(AgentFlowFont.ui)
                        .foregroundStyle(palette.accentTintInk)
                        .frame(minHeight: AgentFlowComponentSize.composerButton)
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .accessibilityIdentifier("home-bots-directory")
                }
            }
            .frame(maxWidth: .infinity)

            if let idlePill {
                let tint = palette.color(for: idlePill.tone)
                let textColor = idlePill.tone == .idle
                    ? palette.fg2
                    : palette.badgeTextColor(for: idlePill.tone, isDark: isDark)
                Button {
                    onTapPill(idlePill.action)
                } label: {
                    HStack(spacing: AgentFlowSpace.u1_5) {
                        Circle()
                            .fill(tint)
                            .frame(width: 7, height: 7)
                        Text(idlePill.title)
                            .font(AgentFlowFont.xxs.weight(.semibold))
                            .foregroundStyle(textColor)
                            .lineLimit(2)
                            .multilineTextAlignment(.center)
                            .fixedSize(horizontal: false, vertical: true)
                        Image(systemName: "chevron.right")
                            .font(.system(size: AgentFlowLegacyTypeSize.v10, weight: .semibold))
                            .foregroundStyle(palette.fg3)
                    }
                    .padding(.horizontal, AgentFlowSpace.u3_5)
                    .padding(.vertical, AgentFlowSpace.u1_5)
                    .frame(minHeight: 36)
                    .background(
                        Capsule(style: .continuous)
                            .fill(idlePill.tone == .needs ? tint.opacity(0.14) : palette.s2)
                    )
                    .overlay(TopHighlightOverlay(cornerRadius: AgentFlowRadius.pill, color: palette.hl))
                    .overlay(
                        Capsule(style: .continuous)
                            .strokeBorder(idlePill.tone == .needs ? tint.opacity(0.32) : palette.line2, lineWidth: AgentFlowBorder.hairline)
                    )
                    .frame(minHeight: 44)
                    .contentShape(Capsule(style: .continuous))
                }
                .buttonStyle(TactilePillButtonStyle())
                .accessibilityLabel(idlePill.accessibilityLabel)
                .accessibilityIdentifier("home-idle-pill")
            }

            if showStarters {
                VStack(spacing: AgentFlowSpace.u2) {
                    ForEach(items) { item in
                        StarterSuggestionCard(
                            title: item.title,
                            systemImage: item.systemImage,
                            trailingSystemImage: item.trailingSystemImage,
                            tone: item.iconTone,
                            compactHeight: compactHeight
                        ) {
                            onSelectStarter(item)
                        }
                        .accessibilityIdentifier("home-starter-\(item.id)")
                    }
                }
                .frame(maxWidth: .infinity)
                .accessibilityElement(children: .contain)
                .accessibilityIdentifier("home-starter-list")
            }
        }
        .frame(maxWidth: .infinity)
    }
}

extension HomeStarterItem.IconTone {
    func colors(in palette: AgentFlowPalette) -> (background: Color, foreground: Color) {
        switch self {
        case .accent:
            return (palette.tileBg, palette.tileFg)
        case .done:
            return (palette.mintSoft, palette.mintInk)
        case .neutral:
            return (palette.s2, palette.quietInk)
        case .running:
            return (palette.s2, palette.running)
        case .ember:
            return (palette.s2, palette.ember)
        }
    }
}

struct HomeConversationLoadingView: View {
    @Environment(\.colorScheme) private var colorScheme

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        VStack(spacing: AgentFlowSpace.u3) {
            ProgressView()
                .controlSize(.regular)
            Text(HomeStartCopy.loadingTitle)
                .font(AgentFlowFont.ui)
                .foregroundStyle(palette.fg2)
                .multilineTextAlignment(.center)
                .fixedSize(horizontal: false, vertical: true)
        }
        .frame(maxWidth: .infinity)
        .padding(.vertical, AgentFlowSpace.u8)
        .accessibilityElement(children: .combine)
        .accessibilityIdentifier("home-loading-state")
    }
}

struct HomeStarterDraftProtectionSheet: View {
    @Environment(\.colorScheme) private var colorScheme
    let confirmation: StarterDraftConfirmation
    let onAppend: () -> Void
    let onReplace: () -> Void
    let onCancel: () -> Void

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        NavigationStack {
            ScrollView {
                VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
                    Text(
                        confirmation.hasText
                            ? "입력창에 작성 중인 글이 있어요. 기존 초안과 첨부를 지키면서 예시를 넣을 수 있어요."
                            : "첨부 파일이 있어요. 기존 첨부를 유지한 채 예시를 입력창에 채울까요?"
                    )
                    .font(AgentFlowFont.ui)
                    .foregroundStyle(palette.fg2)
                    .fixedSize(horizontal: false, vertical: true)

                    if !confirmation.previewText.isEmpty || confirmation.attachmentCount > 0 {
                        VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                            if !confirmation.previewText.isEmpty {
                                Text(verbatim: confirmation.previewText)
                                    .font(AgentFlowFont.body)
                                    .foregroundStyle(palette.fg)
                                    .fixedSize(horizontal: false, vertical: true)
                                    .frame(maxWidth: .infinity, alignment: .leading)
                                    .accessibilityIdentifier("starter-draft-preview")
                            }
                            if confirmation.attachmentCount > 0 {
                                Text("기존 첨부 파일 \(confirmation.attachmentCount)개는 그대로 유지돼요.")
                                    .font(AgentFlowFont.xxs.weight(.semibold))
                                    .foregroundStyle(palette.fg3)
                                    .fixedSize(horizontal: false, vertical: true)
                                    .accessibilityIdentifier("starter-draft-attachment-count")
                            }
                        }
                        .padding(AgentFlowSpace.u3)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .background(
                            RoundedRectangle(cornerRadius: AgentFlowRadius.lg, style: .continuous)
                                .fill(palette.s2)
                        )
                        .overlay(
                            RoundedRectangle(cornerRadius: AgentFlowRadius.lg, style: .continuous)
                                .strokeBorder(palette.line, lineWidth: AgentFlowBorder.hairline)
                        )
                    }

                    VStack(spacing: AgentFlowSpace.u2) {
                        if confirmation.hasText {
                            Button(action: onAppend) {
                                Text("이어 붙이기")
                                    .font(AgentFlowFont.ui.weight(.semibold))
                                    .foregroundStyle(palette.actionInk)
                                    .frame(maxWidth: .infinity, minHeight: 44)
                                    .background(
                                        RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous)
                                            .fill(palette.action)
                                    )
                                    .contentShape(Rectangle())
                            }
                            .buttonStyle(TactilePillButtonStyle())
                            .accessibilityIdentifier("starter-draft-append")
                        }

                        Button(action: onReplace) {
                            Text("덮어쓰기")
                                .font(AgentFlowFont.ui.weight(.semibold))
                                .foregroundStyle(confirmation.hasText ? palette.fg : palette.actionInk)
                                .frame(maxWidth: .infinity, minHeight: 44)
                                .background(
                                    RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous)
                                        .fill(confirmation.hasText ? palette.s2 : palette.action)
                                )
                                .overlay(
                                    RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous)
                                        .strokeBorder(confirmation.hasText ? palette.line2 : Color.clear, lineWidth: AgentFlowBorder.hairline)
                                )
                                .contentShape(Rectangle())
                        }
                        .buttonStyle(TactilePillButtonStyle())
                        .accessibilityIdentifier("starter-draft-replace")

                        Button(action: onCancel) {
                            Text("취소")
                                .font(AgentFlowFont.ui.weight(.medium))
                                .foregroundStyle(palette.fg2)
                                .frame(maxWidth: .infinity, minHeight: 44)
                                .contentShape(Rectangle())
                        }
                        .buttonStyle(.plain)
                        .accessibilityIdentifier("starter-draft-cancel")
                    }
                    .padding(.top, AgentFlowSpace.u1)
                }
                .padding(.horizontal, AgentFlowSpace.u4)
                .padding(.top, AgentFlowSpace.u3)
                .padding(.bottom, AgentFlowSpace.u6)
            }
            .scrollBounceBehavior(.basedOnSize)
            .screenBackground(palette)
            .navigationTitle("작성 중인 내용을 어떻게 할까요?")
            #if os(iOS)
            .navigationBarTitleDisplayMode(.inline)
            #endif
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("닫기", action: onCancel)
                }
            }
        }
        .presentationDetents([.medium, .large])
        .presentationDragIndicator(.visible)
        .presentationCornerRadius(AgentFlowRadius.xl2)
    }
}

struct HomeStarterUndoStrip: View {
    @Environment(\.colorScheme) private var colorScheme
    let attachmentCount: Int
    let onUndo: () -> Void

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let shape = RoundedRectangle(cornerRadius: AgentFlowRadius.lg, style: .continuous)

        HStack(spacing: AgentFlowSpace.u2) {
            Text(
                attachmentCount > 0
                    ? "예시를 채웠어요. 첨부 \(attachmentCount)개는 그대로 유지돼요."
                    : "예시를 입력창에 채웠어요."
            )
            .font(AgentFlowFont.xxs)
            .foregroundStyle(palette.fg2)
            .fixedSize(horizontal: false, vertical: true)
            Spacer(minLength: AgentFlowSpace.u2)
            Button(action: onUndo) {
                Text("되돌리기")
                    .font(AgentFlowFont.xxs.weight(.semibold))
                    .foregroundStyle(palette.fg)
                    .padding(.horizontal, AgentFlowSpace.u2)
                    .frame(minWidth: 44, minHeight: 44)
                    .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityIdentifier("starter-draft-undo")
        }
        .padding(.horizontal, AgentFlowSpace.u3)
        .background(shape.fill(palette.s1))
        .overlay(shape.strokeBorder(palette.line, lineWidth: AgentFlowBorder.hairline))
        .padding(.horizontal, AgentFlowSpace.u4)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("starter-draft-undo-strip")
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
                    HStack(spacing: AgentFlowSpace.u1_5) {
                        Circle()
                            .fill(tint)
                            .frame(width: 7, height: 7)
                        Text(idlePill.title)
                            .font(AgentFlowFont.xxs.weight(.semibold))
                            .foregroundStyle(textColor)
                            .lineLimit(1)
                        Image(systemName: "chevron.right")
                            .font(.system(size: AgentFlowLegacyTypeSize.v10, weight: .semibold))
                            .foregroundStyle(palette.fg3)
                    }
                    .padding(.horizontal, AgentFlowSpace.u3_5)
                    .frame(minHeight: 36)
                    .background(
                        Capsule(style: .continuous)
                            .fill(idlePill.tone == .needs ? tint.opacity(0.14) : palette.s2)
                    )
                    .overlay(TopHighlightOverlay(cornerRadius: AgentFlowRadius.pill, color: palette.hl))
                    .overlay(
                        Capsule(style: .continuous)
                            .strokeBorder(idlePill.tone == .needs ? tint.opacity(0.32) : palette.line2, lineWidth: AgentFlowBorder.hairline)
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
                .padding(.horizontal, AgentFlowSpace.u3_5)
                .padding(.vertical, AgentFlowSpace.u2_5)
                .background(shape.fill(palette.s2))
                .overlay(TopHighlightOverlay(cornerRadius: AgentFlowRadius.xl, color: palette.hl))
                .overlay(shape.strokeBorder(palette.line2, lineWidth: AgentFlowBorder.hairline))
        }
        .frame(maxWidth: .infinity, alignment: .trailing)
    }
}

struct HomeAssistantProse: View {
    @Environment(\.colorScheme) private var colorScheme
    let text: String
    var genuiBlocksJson: String? = nil
    var canChoose: Bool = false
    var submittedBlockIds: Set<String> = []
    var isSendingChoice: Bool = false
    var onSelectChoice: ((GenUiBlock, String) -> Void)? = nil

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let coreBlocks = GenUiActivityMapper.blocks(
            fromCoreGenuiBlocksJson: genuiBlocksJson,
            agentName: UserFacingCopy.homeAssistantName
        )
        let segments = MarkdownBlockParser.splitting(
            text,
            replacingA2UiFences: Set(coreBlocks.map(\.fenceIndex))
        )
        let matchedFenceIndices = Set(
            segments.compactMap { segment -> Int? in
                if case .fence(let fenceIndex) = segment { return fenceIndex }
                return nil
            }
        )
        let trailingBlocks = coreBlocks.filter { !matchedFenceIndices.contains($0.fenceIndex) }

        VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
            HStack(spacing: AgentFlowSpace.u1_5) {
                BrandLogoView(size: 14, showTile: false)
                Text(UserFacingCopy.homeAssistantName)
                    .font(AgentFlowFont.xxs.weight(.semibold))
                    .foregroundStyle(palette.fg3)
            }
            ForEach(Array(segments.enumerated()), id: \.offset) { _, segment in
                switch segment {
                case .text(let chunk):
                    if !chunk.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                        MarkdownText(
                            chunk,
                            font: AgentFlowFont.body,
                            color: palette.fg,
                            lineSpacing: 5
                        )
                        .textSelection(.enabled)
                    }
                case .fence(let fenceIndex):
                    if let core = coreBlocks.first(where: { $0.fenceIndex == fenceIndex }) {
                        genUiCard(for: core)
                    }
                }
            }
            ForEach(trailingBlocks) { core in
                genUiCard(for: core)
            }
        }
        .padding(.vertical, AgentFlowSpace.u1)
    }

    @ViewBuilder
    private func genUiCard(for core: CoreGenUiBlock) -> some View {
        let isSubmitted = submittedBlockIds.contains(core.block.id) || !core.isSelectable
        GenUiFrameView(
            block: core.block,
            isSubmitted: isSubmitted,
            isSending: isSendingChoice,
            onSelectChoice: core.isSelectable && canChoose && onSelectChoice != nil ? { optionId in
                guard core.selectableOption(id: optionId) != nil else { return }
                onSelectChoice?(core.block, optionId)
            } : nil
        )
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
                        .padding(.horizontal, AgentFlowLegacySpace.v7)
                        .padding(.vertical, AgentFlowSpace.u0_5)
                        .background(
                            Capsule(style: .continuous)
                                .fill(hasNeedsYou ? palette.needs.opacity(0.15) : palette.s2)
                        )
                    Spacer(minLength: 0)
                    Image(systemName: isExpanded ? "chevron.up" : "chevron.down")
                        .font(.system(size: AgentFlowTypeSize.xxxs, weight: .semibold))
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
                                VStack(alignment: .leading, spacing: AgentFlowSpace.u0_5) {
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
                                    .font(.system(size: AgentFlowLegacyTypeSize.v11, weight: .semibold))
                                    .foregroundStyle(palette.fg4)
                            }
                            .padding(.horizontal, AgentFlowSpace.u3)
                            .frame(minHeight: 44)
                            .contentShape(Rectangle())
                        }
                        .buttonStyle(.plain)
                        .accessibilityIdentifier("home-attention-open-all")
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
    var waits: (ProjectSummary) -> Bool = { _ in false }
    var installedVersion: String = InstalledAppIdentity.current().version
    var availableUpdateVersion: String?
    var onOpenAppUpdates: (() -> Void)?
    var selectedAccount: String?
    var workspaceAvailable = false
    @State private var query = ""

    @State private var expanded = false

    private var matchingItems: [HomeQuickAccessItem] {
        items.filter { query.isEmpty || $0.title.localizedStandardContains(query) || $0.subtitle.localizedStandardContains(query) }
    }

    private var showsUpdates: Bool {
        onOpenAppUpdates != nil && (query.isEmpty || "앱 업데이트 버전".localizedStandardContains(query))
    }

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let matches = ProjectDirectory.matches(projects, query: query)
        GeometryReader { bounds in
            ZStack(alignment: .leading) {
                Color.clear
                    .contentShape(Rectangle())
                    .ignoresSafeArea()
                    .onTapGesture(perform: onClose)
                    .accessibilityHidden(true)
                VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                    HStack(spacing: AgentFlowSpace.u2) {
                        BrandLogoView(size: AgentFlowComponentSize.avatarSm, showTile: true)
                        Text("AgentFlow")
                            .font(AgentFlowFont.title)
                        Spacer()
                        Button(action: onClose) {
                            Image(systemName: "xmark")
                                .frame(width: AgentFlowComponentSize.composerButton, height: AgentFlowComponentSize.composerButton)
                                .contentShape(Rectangle())
                        }
                        .accessibilityLabel("메뉴 닫기")
                        .accessibilityIdentifier("home-drawer-close")
                    }
                    ScrollView {
                        VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
                            if workspaceAvailable {
                                HStack(spacing: AgentFlowSpace.u2) {
                                    Button { onSelect(.compose) } label: {
                                        Label("새 대화", systemImage: "square.and.pencil")
                                            .frame(maxWidth: .infinity, minHeight: AgentFlowComponentSize.composerButton)
                                            .foregroundStyle(palette.accentTintInk)
                                            .background(palette.accentTint, in: RoundedRectangle(cornerRadius: AgentFlowRadius.md))
                                    }
                                    Button { onSelect(.search) } label: {
                                        Image(systemName: "magnifyingglass")
                                            .frame(width: AgentFlowComponentSize.composerButton, height: AgentFlowComponentSize.composerButton)
                                            .foregroundStyle(palette.accentTintInk)
                                            .background(palette.accentTint, in: RoundedRectangle(cornerRadius: AgentFlowRadius.md))
                                    }
                                    .accessibilityLabel("전체 검색")
                                    .keyboardShortcut("k")
                                }
                            }
                            ForEach(matchingItems.filter { HomeQuickAccessItem.navigation.contains($0.id) }) { item in
                                entry(item, palette: palette)
                            }
                            Divider().padding(.vertical, AgentFlowSpace.u2)
                            SectionHeading(text: "작업 도구")
                            ForEach(matchingItems.filter { HomeQuickAccessItem.tools.contains($0.id) }) { item in
                                entry(item, palette: palette)
                            }
                            if expanded {
                                WorkspaceSearchField(text: $query, prompt: "메뉴와 프로젝트 검색") {
                                    if matches.count == 1, let match = matches.first, !waits(match) { onTarget?(match) }
                                }
                                ForEach(matchingItems.filter { ![.settings, .usage].contains($0.id) && !HomeQuickAccessItem.navigation.contains($0.id) && !HomeQuickAccessItem.tools.contains($0.id) }) { item in
                                    entry(item, palette: palette)
                                }
                            }
                            if let onOpenAppUpdates, showsUpdates, expanded || availableUpdateVersion != nil {
                                Button(action: onOpenAppUpdates) {
                                    HStack {
                                        Label("앱 업데이트", systemImage: "arrow.down.to.line")
                                        Spacer()
                                        if let availableUpdateVersion {
                                            VStack(alignment: .trailing, spacing: AgentFlowSpace.u1) {
                                                Text("새 버전 " + availableUpdateVersion)
                                                    .font(AgentFlowFont.xxs.weight(.semibold))
                                                    .foregroundStyle(palette.tileFg)
                                                    .padding(.horizontal, AgentFlowSpace.u2)
                                                    .padding(.vertical, AgentFlowSpace.u1)
                                                    .background(palette.tileBg, in: Capsule())
                                                Text("현재 v" + installedVersion)
                                                    .font(AgentFlowFont.xxs)
                                                    .foregroundStyle(palette.fg2)
                                            }
                                        } else {
                                            Text("현재 v" + installedVersion)
                                                .font(AgentFlowFont.xxs)
                                                .foregroundStyle(palette.fg2)
                                        }
                                    }
                                    .frame(minHeight: AgentFlowComponentSize.composerButton)
                                    .contentShape(Rectangle())
                                }
                                .accessibilityIdentifier("quick-access-app-updates")
                            }
                            if let onTarget, expanded, !matches.isEmpty {
                                SectionHeading(text: "프로젝트로 전환 · \(matches.count)개")
                                if matches.contains(where: waits) {
                                    Text(HomeStartCopy.waitsForSend)
                                        .font(.footnote).foregroundStyle(palette.fg2)
                                        .fixedSize(horizontal: false, vertical: true)
                                }
                                ForEach(matches) { project in
                                    Button { onTarget(project) } label: {
                                        Label(project.name, systemImage: project.pinned == true ? "pin" : "folder")
                                            .multilineTextAlignment(.leading)
                                            .frame(maxWidth: .infinity, minHeight: AgentFlowComponentSize.composerButton, alignment: .leading)
                                            .contentShape(Rectangle())
                                    }
                                    .disabled(waits(project))
                                    .accessibilityIdentifier("drawer-project-\(project.id)")
                                }
                            } else if expanded && !query.isEmpty && matchingItems.isEmpty && !showsUpdates {
                                Text("검색 결과가 없습니다.")
                            }
                        }
                    }
                    .scrollDismissesKeyboard(.interactively)
                    Divider()
                    if let settings = items.first(where: { $0.id == .settings }) {
                        HStack(spacing: AgentFlowSpace.u1) {
                            entry(settings, palette: palette)
                            Button {
                                expanded.toggle()
                                if !expanded { query = "" }
                            } label: {
                                Image(systemName: expanded ? "chevron.up" : "chevron.right")
                                    .frame(width: AgentFlowComponentSize.composerButton, height: AgentFlowComponentSize.composerButton)
                                    .contentShape(Rectangle())
                            }
                            .accessibilityLabel(expanded ? "추가 메뉴 접기" : "추가 메뉴와 프로젝트 검색")
                            .accessibilityIdentifier("home-drawer-more")
                        }
                    }
                    HStack(spacing: AgentFlowSpace.u2) {
                        MobileSubscriptionServices(selected: selectedAccount, compact: true, onReport: { onSelect(.usage) })
                            .frame(maxWidth: .infinity, alignment: .leading)
                        Button { onSelect(.usage) } label: {
                            HStack(spacing: AgentFlowSpace.u1) {
                                Text("내 사용량")
                                Image(systemName: "chevron.right")
                            }
                            .frame(minHeight: AgentFlowComponentSize.composerButton)
                            .contentShape(Rectangle())
                        }
                        .layoutPriority(1)
                    }
                }
                .font(AgentFlowFont.ui)
                .buttonStyle(.plain)
                .foregroundStyle(palette.fg)
                .padding(.horizontal, AgentFlowSpace.u3)
                .frame(width: min(AgentFlowLayout.drawerMaxWidth, max(0, bounds.size.width - AgentFlowLayout.drawerBackdropWidth)))
                .frame(maxHeight: .infinity)
                .background(
                    palette.drawerSurface.clipShape(UnevenRoundedRectangle(bottomTrailingRadius: AgentFlowLayout.drawerRadius, topTrailingRadius: AgentFlowLayout.drawerRadius))
                        .shadow(color: AgentFlowLayout.drawerShadow, radius: AgentFlowLayout.drawerShadowRadius, x: AgentFlowLayout.drawerShadowOffsetX)
                        .ignoresSafeArea()
                )
                .accessibilityAction(.escape, onClose)
            }
        }
    }

    private func entry(_ item: HomeQuickAccessItem, palette: AgentFlowPalette) -> some View {
        Button { onSelect(item.id) } label: {
            HStack(spacing: AgentFlowSpace.u3) {
                Image(systemName: item.systemImage)
                    .frame(width: AgentFlowComponentSize.iconLg)
                Text(item.title)
                Spacer(minLength: 0)
                if let badge = item.badgeText {
                    Text(badge)
                        .font(AgentFlowFont.xxs.weight(.semibold))
                        .foregroundStyle(palette.badgeTextColor(for: item.badgeTone ?? .idle, isDark: colorScheme == .dark))
                } else if item.id == .pair, let activeHostLabel {
                    Text(activeHostLabel).lineLimit(1).foregroundStyle(palette.fg2)
                } else if item.id == .usage {
                    Image(systemName: "chevron.right").foregroundStyle(palette.fg2)
                }
            }
            .frame(minHeight: AgentFlowComponentSize.composerButton)
            .contentShape(Rectangle())
        }
        .accessibilityIdentifier("home-drawer-\(item.id.rawValue)")
        .accessibilityHint(item.subtitle)
    }
}

extension View {
    func mobileDrawer<Content: View>(
        isPresented: Binding<Bool>, onDismiss: @escaping () -> Void, @ViewBuilder content: @escaping () -> Content
    ) -> some View {
        #if os(iOS)
        fullScreenCover(isPresented: isPresented, onDismiss: onDismiss) {
            content().presentationBackground(.clear)
        }
        #else
        sheet(isPresented: isPresented, onDismiss: onDismiss, content: content)
        #endif
    }
}
