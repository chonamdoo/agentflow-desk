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

private struct HeaderIconPressStyle: ButtonStyle {
    let highlight: Color
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .background(Circle().fill(configuration.isPressed ? highlight : Color.clear))
            .scaleEffect(configuration.isPressed && !reduceMotion ? AgentFlowMotion.pillPressScale : 1.0)
            .animation(reduceMotion ? nil : AgentFlowMotion.spring, value: configuration.isPressed)
    }
}

struct HomeTopChrome: View {
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.naraLayoutTier) private var layoutTier
    var title: String = "Nara"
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
        let pillTint = palette.color(for: pillState.tone)
        HStack(spacing: AgentFlowSpace.u2) {
            if layoutTier == .phone {
                WorkspaceMenuButton(hasAttentionDot: hasAttentionDot, estopActive: estopActive, onOpenDrawer: onOpenDrawer)
            }

            if let onChooseProject, let projectFocus {
                Button(action: onChooseProject) {
                    HStack(spacing: AgentFlowSpace.u1) {
                        Text(title)
                            .font(AgentFlowFont.ui.weight(.semibold))
                            .lineLimit(1)
                            .truncationMode(.middle)
                        Image(systemName: "chevron.down")
                            .font(AgentFlowFont.xxs)
                            .fixedSize()
                            .accessibilityHidden(true)
                    }
                    .foregroundStyle(palette.fg)
                    .frame(maxWidth: .infinity, minHeight: AgentFlowComponentSize.composerButton)
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .disabled(targetDisabled)
                .accessibilityFocused(projectFocus)
                .accessibilityLabel(Text(title))
                .accessibilityHint("프로젝트 선택 목록을 엽니다.")
                .accessibilityIdentifier("home-project-target")
            } else {
                Text(title)
                    .font(AgentFlowFont.title.weight(.bold))
                    .foregroundStyle(palette.fg)
                    .lineLimit(1)
                    .frame(maxWidth: .infinity)
                    .accessibilityAddTraits(.isHeader)
                    .accessibilityIdentifier("home-header-title")
            }

            Button(action: onTapPill) {
                ShellActionSymbol(estopActive ? "stop.circle" : pillState.tone == .needs ? "exclamationmark.circle" : "laptopcomputer")
                    .foregroundStyle(palette.fg)
                    .frame(width: AgentFlowComponentSize.composerButton, height: AgentFlowComponentSize.composerButton)
                    .overlay {
                        Circle()
                            .fill(estopActive ? palette.failed : pillTint)
                            .frame(width: AgentFlowLayout.statusDotDiameter, height: AgentFlowLayout.statusDotDiameter)
                            .overlay(Circle().strokeBorder(palette.homeCanvas, lineWidth: AgentFlowLayout.statusDotBorder))
                            .offset(x: AgentFlowSpace.u2, y: AgentFlowSpace.u2)
                    }
                    .contentShape(Circle())
            }
            .buttonStyle(HeaderIconPressStyle(highlight: palette.hov))
            .accessibilityLabel(pillState.accessibilityLabel)
            .accessibilityIdentifier("home-status-pill")
        }
        .padding(.horizontal, AgentFlowSpace.u3)
        .padding(.top, AgentFlowSpace.u1)
        .padding(.bottom, AgentFlowSpace.u1)
        .background(
            LinearGradient(
                colors: [palette.homeCanvas.opacity(0.92), palette.homeCanvas.opacity(0)],
                startPoint: .top,
                endPoint: .bottom
            )
            .ignoresSafeArea(edges: .top)
        )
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
            .background(containerShape.fill(palette.hov))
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
                            .fill(palette.s2)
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
        .background(shape.fill(palette.hov))
        .padding(.horizontal, AgentFlowSpace.u4)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("starter-draft-undo-strip")
    }
}

struct HomeUserBubble: View {
    @Environment(\.colorScheme) private var colorScheme
    let text: String
    var turnState: SessionMessageTurnState = .sent
    var caption: String? = nil
    var restorableUnsentText: String? = nil
    var onRestoreUnsent: ((String) -> Void)? = nil

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let shape = RoundedRectangle(cornerRadius: AgentFlowRadius.xl, style: .continuous)
        let isQueued = turnState == .queued
        let isCancelled = turnState == .cancelled
        let isMuted = isQueued || isCancelled

        HStack {
            Spacer(minLength: AgentFlowSpace.u8)
            VStack(alignment: .trailing, spacing: AgentFlowSpace.u1) {
                Text(verbatim: text)
                    .font(AgentFlowFont.body)
                    .lineSpacing(4)
                    .foregroundStyle(isMuted ? palette.fg2 : palette.fg)
                    .textSelection(.enabled)
                    .padding(.horizontal, AgentFlowSpace.u3_5)
                    .padding(.vertical, AgentFlowSpace.u2_5)
                    .background(shape.fill(isMuted ? palette.hov : palette.s2))
                if let caption {
                    Text(caption)
                        .font(AgentFlowFont.xxs)
                        .foregroundStyle(palette.fg3)
                        .multilineTextAlignment(.trailing)
                        .accessibilityIdentifier(
                            isQueued ? "home-msg-queued-caption" : "home-msg-cancelled-caption"
                        )
                }
                if isCancelled,
                   let onRestoreUnsent,
                   let restorableUnsentText {
                    Button("입력창에 넣기") {
                        onRestoreUnsent(restorableUnsentText)
                    }
                    .buttonStyle(SurfaceSecondaryButtonStyle(fillsWidth: false))
                    .accessibilityIdentifier("home-msg-restore-button")
                }
            }
        }
        .frame(maxWidth: .infinity, alignment: .trailing)
    }
}

struct HomeAssistantProse: View {
    @Environment(\.colorScheme) private var colorScheme
    let text: String
    var messageId: String? = nil
    var genuiBlocksJson: String? = nil
    var canChoose: Bool = false
    var submittedBlockIds: Set<String> = []
    var isSendingChoice: Bool = false
    var onSelectChoice: ((GenUiBlock, String) -> Void)? = nil
    var onCardReply: ((GenUiBlock, String) -> Void)? = nil

    func cardReply(for core: CoreGenUiBlock) -> ((String) -> Void)? {
        guard let onCardReply, canChoose, core.canSubmitCard, !submittedBlockIds.contains(core.block.id) else { return nil }
        return { onCardReply(core.block, $0) }
    }

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let coreBlocks = GenUiActivityMapper.blocks(
            fromCoreGenuiBlocksJson: genuiBlocksJson,
            agentName: UserFacingCopy.homeAssistantName
        )
        let partitioned = NaraInlineReportParser.partition(coreBlocks)
        let segments = MarkdownBlockParser.splitting(
            text,
            replacingA2UiFences: Set(partitioned.others.map(\.fenceIndex))
        )
        let matchedFenceIndices = Set(
            segments.compactMap { segment -> Int? in
                if case .fence(let fenceIndex) = segment { return fenceIndex }
                return nil
            }
        )
        let trailingBlocks = partitioned.others.filter { !matchedFenceIndices.contains($0.fenceIndex) }

        VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
            HStack(spacing: AgentFlowSpace.u1_5) {
                BrandLogoView(size: 14, showTile: true)
                Text(UserFacingCopy.homeAssistantName)
                    .font(AgentFlowFont.xxs.weight(.semibold))
                    .foregroundStyle(palette.fg3)
            }
            if !partitioned.reports.isEmpty {
                NaraInlineReportGroupView(blocks: partitioned.reports.map(\.block))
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
                    if let core = partitioned.others.first(where: { $0.fenceIndex == fenceIndex }) {
                        genUiCard(for: core)
                            .padding(.vertical, AgentFlowLayout.decisionCardGap - AgentFlowSpace.u2)
                    }
                }
            }
            ForEach(trailingBlocks) { core in
                genUiCard(for: core)
                    .padding(.vertical, AgentFlowLayout.decisionCardGap - AgentFlowSpace.u2)
            }
        }
        .padding(.vertical, AgentFlowSpace.u1)
    }

    @ViewBuilder
    private func genUiCard(for core: CoreGenUiBlock) -> some View {
        let isAnswerable = core.isSelectable || core.canSubmitCard
        let isSubmitted = submittedBlockIds.contains(core.block.id) || !isAnswerable
        let isPending = isAnswerable && canChoose && !isSubmitted && !isSendingChoice
        let decisionId = messageId.map { "home-\($0)-\(core.block.id)" } ?? "home-\(core.block.id)"
        GenUiFrameView(
            block: core.block,
            isSubmitted: isSubmitted,
            isSending: isSendingChoice,
            onSelectChoice: core.isSelectable && canChoose && onSelectChoice != nil ? { optionId in
                guard core.selectableOption(id: optionId) != nil else { return }
                onSelectChoice?(core.block, optionId)
            } : nil,
            onCardReply: cardReply(for: core)
        )
        .hidesScrollToEndPill(id: decisionId, while: isPending)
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
                                .fill(palette.s2)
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
    enum Presentation: Equatable, Sendable {
        case modalDrawer
        case rail
        case overlayDrawer
    }

    @Environment(\.colorScheme) private var colorScheme
    let items: [HomeQuickAccessItem]
    let activeHostLabel: String?
    let onSelect: (HomeQuickAccessAction) -> Void
    let onClose: () -> Void
    var projects: [ProjectSummary] = []
    var projectlessSessions: [ProjectSessionSummary] = []
    var onTarget: ((ProjectSummary) -> Void)?
    var onOpenSession: ((ProjectSessionSummary, ProjectSummary?) -> Void)?
    var onTogglePin: ((ProjectSessionSummary) -> Void)?
    var canEditWorkspace = false
    var pinErrorMessage: String?
    var onDismissPinError: (() -> Void)?
    var installedVersion: String = InstalledAppIdentity.current().version
    var availableUpdateVersion: String?
    var onOpenAppUpdates: (() -> Void)?
    var selectedAccount: String?
    var workspaceAvailable = false
    var presentation: Presentation = .modalDrawer
    @State private var query = ""
    @State private var expanded = false
    @State private var pinnedExpanded = true
    @State private var seenPinnedIds: Set<String> = []

    private var matchingItems: [HomeQuickAccessItem] {
        items.filter { query.isEmpty || $0.title.localizedStandardContains(query) || $0.subtitle.localizedStandardContains(query) }
    }

    private var showsUpdates: Bool {
        onOpenAppUpdates != nil && (query.isEmpty || "앱 업데이트 버전".localizedStandardContains(query))
    }

    private var allPinnedEntries: [ConversationPinOrdering.PinnedEntry] {
        ConversationPinOrdering.collectPinned(
            projects: projects,
            projectlessSessions: projectlessSessions,
            includeProjectless: true
        )
    }

    private func filteredPinnedEntries(from all: [ConversationPinOrdering.PinnedEntry]) -> [ConversationPinOrdering.PinnedEntry] {
        let trimmed = query.trimmingCharacters(in: .whitespacesAndNewlines)
        return all.filter { entry in
            guard !trimmed.isEmpty else { return true }
            if entry.session.title.localizedStandardContains(trimmed) { return true }
            if let name = entry.project?.name, name.localizedStandardContains(trimmed) { return true }
            return false
        }
    }

    private func visibleGeneralSessions(excluding pinnedIds: Set<String>) -> [ProjectSessionSummary] {
        let trimmed = query.trimmingCharacters(in: .whitespacesAndNewlines)
        return projectlessSessions.filter { session in
            guard !session.isArchived, !pinnedIds.contains(session.id) else { return false }
            return trimmed.isEmpty || session.title.localizedStandardContains(trimmed)
        }
    }

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let matches = ProjectDirectory.matches(projects, query: query)
        switch presentation {
        case .rail:
            panelContent(palette: palette, matches: matches, showsClose: false)
                .frame(maxWidth: .infinity, maxHeight: .infinity)
                .background(palette.s1)
        case .overlayDrawer:
            panelContent(palette: palette, matches: matches, showsClose: true)
                .frame(maxWidth: .infinity, maxHeight: .infinity)
                .background(
                    palette.drawerSurface.clipShape(UnevenRoundedRectangle(bottomTrailingRadius: AgentFlowLayout.drawerRadius, topTrailingRadius: AgentFlowLayout.drawerRadius))
                        .shadow(color: AgentFlowLayout.drawerShadow, radius: AgentFlowLayout.drawerShadowRadius, x: AgentFlowLayout.drawerShadowOffsetX)
                        .ignoresSafeArea(edges: [.top, .bottom, .leading])
                )
                .accessibilityAction(.escape, onClose)
        case .modalDrawer:
            GeometryReader { bounds in
                ZStack(alignment: .leading) {
                    palette.scrim
                        .contentShape(Rectangle())
                        .ignoresSafeArea()
                        .onTapGesture(perform: onClose)
                        .accessibilityHidden(true)
                    panelContent(palette: palette, matches: matches, showsClose: true)
                        .frame(width: min(AgentFlowLayout.drawerMaxWidth, max(0, bounds.size.width - AgentFlowLayout.drawerBackdropWidth)))
                        .frame(maxHeight: .infinity)
                        .background(
                            palette.drawerSurface.clipShape(UnevenRoundedRectangle(bottomTrailingRadius: AgentFlowLayout.drawerRadius, topTrailingRadius: AgentFlowLayout.drawerRadius))
                                .shadow(color: AgentFlowLayout.drawerShadow, radius: AgentFlowLayout.drawerShadowRadius, x: AgentFlowLayout.drawerShadowOffsetX)
                                .ignoresSafeArea(edges: [.top, .bottom, .leading])
                        )
                        .accessibilityAction(.escape, onClose)
                }
            }
        }
    }

    private func panelContent(
        palette: AgentFlowPalette,
        matches: [ProjectSummary],
        showsClose: Bool
    ) -> some View {
        VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
            HStack(spacing: AgentFlowSpace.u2) {
                BrandLogoView(size: AgentFlowComponentSize.avatarSm, showTile: true)
                Text("Nara")
                    .font(AgentFlowFont.title)
                Spacer()
                if showsClose {
                    Button(action: onClose) {
                        Image(systemName: "xmark")
                            .frame(width: AgentFlowComponentSize.composerButton, height: AgentFlowComponentSize.composerButton)
                            .contentShape(Rectangle())
                    }
                    .accessibilityLabel("메뉴 닫기")
                    .accessibilityIdentifier("home-drawer-close")
                }
            }
            ScrollView {
                VStack(alignment: .leading, spacing: 0) {
                    if workspaceAvailable {
                        VStack(alignment: .leading, spacing: 0) {
                            Button { onSelect(.compose) } label: {
                                HStack(spacing: AgentFlowSpace.u3) {
                                    Image(systemName: "square.and.pencil")
                                        .frame(width: AgentFlowComponentSize.iconLg)
                                        .foregroundStyle(palette.fg3)
                                    Text("새 대화")
                                        .foregroundStyle(palette.fg)
                                    Spacer(minLength: 0)
                                }
                                .frame(maxWidth: .infinity, minHeight: AgentFlowComponentSize.composerButton, alignment: .leading)
                                .contentShape(Rectangle())
                            }
                            Button { onSelect(.search) } label: {
                                HStack(spacing: AgentFlowSpace.u3) {
                                    Image(systemName: "magnifyingglass")
                                        .frame(width: AgentFlowComponentSize.iconLg)
                                        .foregroundStyle(palette.fg3)
                                    Text("검색")
                                        .foregroundStyle(palette.fg)
                                    Spacer(minLength: 0)
                                }
                                .frame(maxWidth: .infinity, minHeight: AgentFlowComponentSize.composerButton, alignment: .leading)
                                .contentShape(Rectangle())
                            }
                            .accessibilityLabel("전체 검색")
                            .keyboardShortcut("k")
                        }
                        .padding(.bottom, AgentFlowSpace.u1)
                    }
                    if let pinErrorMessage {
                        NaraNote(
                            message: "고정 상태를 바꾸지 못했어요",
                            reason: pinErrorMessage,
                            tone: .failed,
                            actionTitle: onDismissPinError == nil ? nil : "닫기",
                            onAction: onDismissPinError
                        )
                        .padding(.bottom, AgentFlowSpace.u1)
                        .accessibilityIdentifier("home-drawer-pin-error")
                    }
                    let allPinned = allPinnedEntries
                    let allPinnedIds = Set(allPinned.map(\.id))
                    let pinned = filteredPinnedEntries(from: allPinned)
                    let pinnedIds = Set(pinned.map(\.id))
                    let generalSessions = visibleGeneralSessions(excluding: pinnedIds)
                    if !pinned.isEmpty {
                        NaraPinnedConversationsSection(
                            entries: pinned,
                            allPinnedIds: allPinnedIds,
                            isFiltering: !query.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty,
                            isExpanded: $pinnedExpanded,
                            seenIds: $seenPinnedIds,
                            onOpen: { session, project in
                                onOpenSession?(session, project)
                            },
                            onTogglePin: canEditWorkspace ? onTogglePin : nil
                        )
                        .padding(.bottom, AgentFlowSpace.u1)
                        Divider().padding(.vertical, AgentFlowSpace.u1)
                    }
                    ForEach(matchingItems.filter { HomeQuickAccessItem.navigation.contains($0.id) }) { item in
                        entry(item, palette: palette)
                    }
                    if !generalSessions.isEmpty {
                        Divider().padding(.vertical, AgentFlowSpace.u1_5)
                        Text("일반 대화")
                            .font(AgentFlowFont.xxxs.weight(.bold))
                            .tracking(0.8)
                            .foregroundStyle(palette.fg4)
                            .padding(.bottom, AgentFlowSpace.u0_5)
                            .accessibilityAddTraits(.isHeader)
                            .accessibilityIdentifier("home-drawer-general-header")
                        ForEach(generalSessions) { session in
                            HStack(spacing: 0) {
                                Button {
                                    onOpenSession?(session, nil)
                                } label: {
                                    HStack(spacing: AgentFlowSpace.u3) {
                                        Image(systemName: "bubble.left")
                                            .frame(width: AgentFlowComponentSize.iconLg)
                                            .foregroundStyle(palette.fg3)
                                        Text(session.title)
                                            .lineLimit(1)
                                            .truncationMode(.tail)
                                        Spacer(minLength: 0)
                                    }
                                    .frame(maxWidth: .infinity, minHeight: AgentFlowComponentSize.composerButton, alignment: .leading)
                                    .contentShape(Rectangle())
                                }
                                .accessibilityIdentifier("home-drawer-general-session-\(session.id)")
                                if canEditWorkspace, let onTogglePin {
                                    NaraConversationPinButton(session: session) {
                                        onTogglePin(session)
                                    }
                                }
                            }
                        }
                    }
                    Divider().padding(.vertical, AgentFlowSpace.u1_5)
                    Text("작업 도구")
                        .font(AgentFlowFont.xxxs.weight(.bold))
                        .tracking(0.8)
                        .foregroundStyle(palette.fg4)
                        .padding(.bottom, AgentFlowSpace.u0_5)
                        .accessibilityAddTraits(.isHeader)
                    ForEach(matchingItems.filter { HomeQuickAccessItem.tools.contains($0.id) }) { item in
                        entry(item, palette: palette)
                    }
                    Button {
                        expanded.toggle()
                        if !expanded { query = "" }
                    } label: {
                        HStack(spacing: AgentFlowSpace.u3) {
                            Image(systemName: expanded ? "chevron.up" : "chevron.down")
                                .frame(width: AgentFlowComponentSize.iconLg)
                                .foregroundStyle(palette.fg3)
                            Text(expanded ? "추가 메뉴 접기" : "더 보기 · 프로젝트 검색")
                                .foregroundStyle(palette.fg2)
                            Spacer(minLength: 0)
                        }
                        .frame(maxWidth: .infinity, minHeight: AgentFlowComponentSize.composerButton, alignment: .leading)
                        .contentShape(Rectangle())
                    }
                    .accessibilityIdentifier("home-drawer-more-toggle")
                    if expanded {
                        WorkspaceSearchField(text: $query, prompt: "메뉴와 프로젝트 검색") {
                            if matches.count == 1, let match = matches.first { onTarget?(match) }
                        }
                        ForEach(matchingItems.filter { ![.settings, .usage, .halt].contains($0.id) && !HomeQuickAccessItem.navigation.contains($0.id) && !HomeQuickAccessItem.tools.contains($0.id) }) { item in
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
                        ForEach(matches) { project in
                            Button { onTarget(project) } label: {
                                Label(project.name, systemImage: project.pinned == true ? "pin" : "folder")
                                    .multilineTextAlignment(.leading)
                                    .frame(maxWidth: .infinity, minHeight: AgentFlowComponentSize.composerButton, alignment: .leading)
                                    .contentShape(Rectangle())
                            }
                        }
                    } else if expanded && !query.isEmpty && matchingItems.isEmpty && !showsUpdates {
                        Text("검색 결과가 없습니다.")
                    }
                }
                .padding(.bottom, AgentFlowSpace.u4)
            }
            .scrollDismissesKeyboard(.interactively)
            .overlay(alignment: .bottom) {
                LinearGradient(
                    colors: [
                        (presentation == .rail ? palette.s1 : palette.drawerSurface).opacity(0),
                        presentation == .rail ? palette.s1 : palette.drawerSurface
                    ],
                    startPoint: .top,
                    endPoint: .bottom
                )
                .frame(height: AgentFlowSpace.u4)
                .allowsHitTesting(false)
            }
            Divider()
            if let halt = items.first(where: { $0.id == .halt }) {
                entry(halt, palette: palette)
            }
            if let settings = items.first(where: { $0.id == .settings }) {
                entry(settings, palette: palette)
            }
            HStack(spacing: AgentFlowSpace.u2) {
                MobileSubscriptionServices(selected: selectedAccount, compact: true, onReport: { onSelect(.usage) })
                    .frame(maxWidth: .infinity, alignment: .leading)
                Button { onSelect(.usage) } label: {
                    HStack(spacing: AgentFlowSpace.u1) {
                        Text("사용량")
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
        .padding(.top, AgentFlowSpace.u1)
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
                } else if item.id == .usage || item.id == .settings {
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
