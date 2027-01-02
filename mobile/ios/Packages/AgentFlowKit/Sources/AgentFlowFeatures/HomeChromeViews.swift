import AgentFlowAGUI
import AgentFlowDesignSystem
import AgentFlowDomain
import SwiftUI

struct WorkspaceMenuButton: View {
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.naraLayoutTier) private var layoutTier
    let hasAttentionDot: Bool
    let estopActive: Bool
    let onOpenDrawer: () -> Void

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let isPhone = layoutTier == .phone
        let barWidth: CGFloat = isPhone ? AgentFlowComponentSize.iconLg : 18
        Button(action: onOpenDrawer) {
            ZStack(alignment: .topTrailing) {
                VStack(spacing: AgentFlowSpace.u1_5) {
                    Capsule(style: .continuous)
                        .fill(palette.fg)
                        .frame(width: barWidth, height: 1.75)
                    Capsule(style: .continuous)
                        .fill(palette.fg)
                        .frame(width: barWidth, height: 1.75)
                }
                .frame(
                    width: isPhone ? AgentFlowComponentSize.iconLg : nil,
                    height: isPhone ? AgentFlowComponentSize.iconLg : nil
                )
                .accessibilityHidden(true)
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
    var title: String = "새 대화"
    var subtitle: String? = nil
    let pillState: HomeConnectionPillState
    let hasAttentionDot: Bool
    let estopActive: Bool
    let onOpenDrawer: () -> Void
    let onTapPill: () -> Void
    var onChooseProject: (() -> Void)?
    var projectFocus: AccessibilityFocusState<Bool>.Binding?
    var targetDisabled = false
    var suppressConnectionStatusButton = false

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let pillTint = palette.color(for: pillState.tone)
        let isConnectionStatusPill = pillState.tone == .failed
            || (pillState.tone == .needs && pillState.action == .openSettings)
        let showsStatusButton = estopActive
            || (pillState.tone == .needs && pillState.action == .openConfirmations)
            || (!suppressConnectionStatusButton && isConnectionStatusPill)
        let cleanSubtitle = subtitle?.trimmingCharacters(in: .whitespacesAndNewlines)
        HStack(spacing: AgentFlowSpace.u1) {
            if layoutTier == .phone {
                WorkspaceMenuButton(hasAttentionDot: hasAttentionDot, estopActive: estopActive, onOpenDrawer: onOpenDrawer)
            } else {
                Color.clear.frame(width: AgentFlowComponentSize.composerButton, height: AgentFlowComponentSize.composerButton)
            }

            if let onChooseProject, let projectFocus {
                Button(action: onChooseProject) {
                    VStack(spacing: 0) {
                        Text(title)
                            .font(AgentFlowFont.title.weight(.semibold))
                            .foregroundStyle(palette.fg)
                            .lineLimit(1)
                            .truncationMode(.tail)
                        if let cleanSubtitle, !cleanSubtitle.isEmpty {
                            HStack(spacing: AgentFlowSpace.u0_5) {
                                Text(cleanSubtitle)
                                    .font(AgentFlowFont.xxxs)
                                    .foregroundStyle(palette.fg3)
                                    .lineLimit(1)
                                    .truncationMode(.tail)
                                Image(systemName: "chevron.right")
                                    .font(.system(size: AgentFlowLegacyTypeSize.v9, weight: .semibold))
                                    .foregroundStyle(palette.fg3)
                                    .accessibilityHidden(true)
                            }
                        }
                    }
                    .frame(maxWidth: .infinity, minHeight: AgentFlowComponentSize.composerButton)
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .disabled(targetDisabled)
                .accessibilityFocused(projectFocus)
                .accessibilityLabel(cleanSubtitle.flatMap { $0.isEmpty ? nil : "\(title), \($0)" } ?? title)
                .accessibilityHint("프로젝트 선택 목록을 엽니다.")
                .accessibilityIdentifier("home-project-target")
            } else {
                VStack(spacing: 0) {
                    Text(title)
                        .font(AgentFlowFont.title.weight(.semibold))
                        .foregroundStyle(palette.fg)
                        .lineLimit(1)
                        .truncationMode(.tail)
                    if let cleanSubtitle, !cleanSubtitle.isEmpty {
                        Text(cleanSubtitle)
                            .font(AgentFlowFont.xxxs)
                            .foregroundStyle(palette.fg3)
                            .lineLimit(1)
                    }
                }
                .frame(maxWidth: .infinity, minHeight: AgentFlowComponentSize.composerButton)
                .accessibilityAddTraits(.isHeader)
                .accessibilityIdentifier("home-header-title")
            }

            if showsStatusButton {
                Button(action: onTapPill) {
                    ShellActionSymbol(estopActive ? "stop.circle" : "exclamationmark.circle", size: AgentFlowComponentSize.iconLg)
                        .foregroundStyle(estopActive ? palette.failed : pillTint)
                        .frame(width: AgentFlowComponentSize.composerButton, height: AgentFlowComponentSize.composerButton)
                        .contentShape(Circle())
                }
                .buttonStyle(HeaderIconPressStyle(highlight: palette.hov))
                .accessibilityLabel(pillState.accessibilityLabel)
                .accessibilityIdentifier("home-status-pill")
            } else {
                Color.clear
                    .frame(width: AgentFlowComponentSize.composerButton, height: AgentFlowComponentSize.composerButton)
                    .accessibilityHidden(true)
            }
        }
        .padding(.horizontal, AgentFlowSpace.u2)
        .frame(minHeight: AgentFlowLayout.phoneHeaderHeight)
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
        let emblem = compactHeight ? AgentFlowComponentSize.avatarMd : AgentFlowComponentSize.controlLg

        VStack(spacing: compactHeight ? AgentFlowSpace.u3 : AgentFlowSpace.u6) {
            VStack(spacing: AgentFlowSpace.u3) {
                BrandLogoView(size: emblem)
                    .padding(.bottom, AgentFlowSpace.u1)
                    .accessibilityIdentifier("home-start-emblem")
                Text(HomeStartCopy.title)
                    .font(.system(size: AgentFlowLegacyTypeSize.v18, weight: .semibold))
                    .foregroundStyle(palette.fg)
                    .multilineTextAlignment(.center)
                    .fixedSize(horizontal: false, vertical: true)
                    .accessibilityAddTraits(.isHeader)
                    .accessibilityIdentifier("home-start-title")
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
                AgentFlowWrapLayout(spacing: AgentFlowSpace.u2) {
                    ForEach(items) { item in
                        Button {
                            onSelectStarter(item)
                        } label: {
                            Text(item.title)
                                .font(AgentFlowFont.xxs.weight(.medium))
                                .foregroundStyle(palette.fg2)
                                .lineLimit(1)
                                .padding(.horizontal, AgentFlowSpace.u3)
                                .padding(.vertical, AgentFlowSpace.u1_5)
                                .frame(minHeight: 28)
                                .background(
                                    RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous)
                                        .fill(palette.s2)
                                )
                                .frame(minHeight: AgentFlowComponentSize.composerButton)
                                .contentShape(Rectangle())
                        }
                        .buttonStyle(TactilePillButtonStyle())
                        .accessibilityIdentifier("home-starter-\(item.id)")
                    }
                }
                .frame(maxWidth: .infinity, alignment: .center)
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
        let shape = RoundedRectangle(cornerRadius: AgentFlowRadius.lg, style: .continuous)
        let isQueued = turnState == .queued
        let isCancelled = turnState == .cancelled
        let isMuted = isQueued || isCancelled

        HStack {
            Spacer(minLength: AgentFlowSpace.u8)
            VStack(alignment: .trailing, spacing: AgentFlowSpace.u1) {
                Text(verbatim: text)
                    .font(AgentFlowFont.body)
                    .lineSpacing(4)
                    .foregroundStyle(isMuted ? palette.fg2 : palette.userBubbleFg)
                    .textSelection(.enabled)
                    .padding(.horizontal, AgentFlowSpace.u4)
                    .padding(.vertical, AgentFlowSpace.u2_5)
                    .background(shape.fill(isMuted ? palette.hov : palette.userBubbleBg))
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
    var bots: BotsStore? = nil
    @Binding var isExpanded: Bool
    let onOpenCard: (BoardCard) -> Void
    let onOpenConfirmations: () -> Void

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let previewCards = Array(cards.prefix(3))
        let botsById = Dictionary((bots?.state.bots ?? []).map { ($0.id, $0) }, uniquingKeysWith: { first, _ in first })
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
                                    preset: botsById[card.characterSeed]?.resolvedAvatarPreset,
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

struct HomeDrawerGroupingKey: Equatable, Sendable {
    let projects: [ProjectSummary]
    let projectlessSessions: [ProjectSessionSummary]
    let workspaceContext: ProjectWorkspaceContext
    let query: String
    let filter: ProjectConversationFilter
}

struct HomeDrawerSessionGroups: Equatable, Sendable {
    let projection: ProjectSessionProjection
    let allPinned: [ConversationPinOrdering.PinnedEntry]
    let allPinnedIds: Set<String>
    let pinned: [ConversationPinOrdering.PinnedEntry]
    let generalSessions: [ProjectSessionSummary]
    let matchedProjects: [ProjectSummary]
    let visibleProjects: [ProjectSummary]
    let sessionsByProjectId: [String: [PrioritizedProjectSession]]

    static func build(for key: HomeDrawerGroupingKey) -> HomeDrawerSessionGroups {
        let trimmed = key.query.trimmingCharacters(in: .whitespacesAndNewlines)
        let projection = ProjectSessionProjection.build(
            projects: key.projects,
            projectlessSessions: key.projectlessSessions,
            notifications: key.workspaceContext.notifications,
            approvals: key.workspaceContext.approvals,
            query: key.query,
            filter: key.filter,
            readNotificationIds: key.workspaceContext.readNotificationIds,
            lastReadAt: key.workspaceContext.lastReadAt
        )
        let projectedIds = Set(projection.items.map(\.session.id))
        let allPinned = ConversationPinOrdering.collectPinned(
            projects: key.projects,
            projectlessSessions: key.projectlessSessions,
            includeProjectless: true
        )
        let allPinnedIds = Set(allPinned.map(\.id))
        let pinned = allPinned.filter { entry in
            let matchesQuery = trimmed.isEmpty
                || entry.session.title.localizedStandardContains(trimmed)
                || (entry.project?.name.localizedStandardContains(trimmed) == true)
            guard matchesQuery else { return false }
            return key.filter == .all || projectedIds.contains(entry.id)
        }
        let pinnedIds = Set(pinned.map(\.id))
        let generalSessions = key.projectlessSessions.filter { session in
            guard !session.isArchived, !pinnedIds.contains(session.id) else { return false }
            let matchesQuery = trimmed.isEmpty || session.title.localizedStandardContains(trimmed)
            guard matchesQuery else { return false }
            return key.filter == .all || projectedIds.contains(session.id)
        }
        let sessionsByProjectId = Dictionary(
            grouping: projection.items.filter { !pinnedIds.contains($0.session.id) },
            by: { $0.session.projectId }
        )
        let matchedProjects = ProjectDirectory.matches(key.projects, query: key.query)
        let visibleProjects: [ProjectSummary]
        if key.filter == .all {
            visibleProjects = matchedProjects
        } else {
            visibleProjects = matchedProjects.filter { sessionsByProjectId[$0.id]?.isEmpty == false }
        }
        return HomeDrawerSessionGroups(
            projection: projection,
            allPinned: allPinned,
            allPinnedIds: allPinnedIds,
            pinned: pinned,
            generalSessions: generalSessions,
            matchedProjects: matchedProjects,
            visibleProjects: visibleProjects,
            sessionsByProjectId: sessionsByProjectId
        )
    }
}

private struct CachedHomeDrawerGroups: Equatable {
    let key: HomeDrawerGroupingKey
    let value: HomeDrawerSessionGroups
}

final class HomeDrawerGroupsCacheBox {
    private var cached: CachedHomeDrawerGroups?
    private let builder: (HomeDrawerGroupingKey) -> HomeDrawerSessionGroups

    init(builder: @escaping (HomeDrawerGroupingKey) -> HomeDrawerSessionGroups = HomeDrawerSessionGroups.build(for:)) {
        self.builder = builder
    }

    func groups(for key: HomeDrawerGroupingKey) -> HomeDrawerSessionGroups {
        if let cached, cached.key == key {
            return cached.value
        }
        let built = builder(key)
        cached = CachedHomeDrawerGroups(key: key, value: built)
        return built
    }
}

final class DrawerScrollMetricsBox {
    var viewportHeight: CGFloat = 0
    var contentFrame: CGRect = .zero

    @MainActor
    func nextEdgeFades() -> (showsTop: Bool, showsBottom: Bool) {
        HomeQuickAccessSheet.scrollEdgeFadeState(
            viewportHeight: viewportHeight,
            contentFrame: contentFrame
        )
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
    var hasUpdateNotice: Bool?
    var hasCliUpdateNotice: Bool = false
    var onOpenAppUpdates: (() -> Void)?
    var selectedAccount: String?
    var workspaceAvailable = false
    var presentation: Presentation = .modalDrawer
    var bots: [BotSummary] = []
    var unreadCount = 0
    var confirmationsCount = 0
    var estopActive = false
    var onOpenBot: ((BotSummary) -> Void)?
    var onCreateBot: (() -> Void)?
    var onCreateGroup: (() -> Void)?
    var onAddProject: (() -> Void)?
    @State private var query = ""
    @State private var toolsExpanded = false
    @State private var conversationFilter: ProjectConversationFilter = .all
    @State private var pinnedExpanded = true
    @State private var seenPinnedIds: Set<String> = []
    @State private var groupsCache = HomeDrawerGroupsCacheBox()
    @State private var scrollMetrics = DrawerScrollMetricsBox()
    @State private var showsDrawerTopFade = false
    @State private var showsDrawerBottomFade = false
    @Environment(\.projectWorkspaceContext) private var workspaceContext

    private func updateDrawerEdgeFades() {
        let next = scrollMetrics.nextEdgeFades()
        if showsDrawerTopFade != next.showsTop {
            showsDrawerTopFade = next.showsTop
        }
        if showsDrawerBottomFade != next.showsBottom {
            showsDrawerBottomFade = next.showsBottom
        }
    }

    static func scrollEdgeFadeState(viewportHeight: CGFloat, contentFrame: CGRect) -> (showsTop: Bool, showsBottom: Bool) {
        guard viewportHeight > 0, contentFrame.height > 0 else {
            return (false, false)
        }
        return (
            showsTop: contentFrame.minY < -1,
            showsBottom: contentFrame.maxY > viewportHeight + 1
        )
    }

    private var matchingItems: [HomeQuickAccessItem] {
        items.filter { query.isEmpty || $0.title.localizedStandardContains(query) || $0.subtitle.localizedStandardContains(query) }
    }

    private var showsUpdates: Bool {
        onOpenAppUpdates != nil && (query.isEmpty || "앱 업데이트 버전".localizedStandardContains(query))
    }

    private var groupingKey: HomeDrawerGroupingKey {
        HomeDrawerGroupingKey(
            projects: projects,
            projectlessSessions: projectlessSessions,
            workspaceContext: workspaceContext,
            query: query,
            filter: conversationFilter
        )
    }

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let groups = groupsCache.groups(for: groupingKey)
        Group {
            switch presentation {
            case .rail:
                panelContent(palette: palette, groups: groups, showsClose: false)
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
                    .background(palette.s1)
            case .overlayDrawer:
                panelContent(palette: palette, groups: groups, showsClose: true)
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
                    .background(
                        palette.drawerSurface
                            .shadow(color: AgentFlowLayout.drawerShadow, radius: AgentFlowLayout.drawerShadowRadius, x: AgentFlowLayout.drawerShadowOffsetX)
                            .ignoresSafeArea(edges: [.top, .bottom, .leading])
                    )
                    .accessibilityAction(.escape, onClose)
            case .modalDrawer:
                GeometryReader { bounds in
                    let drawerWidth = min(AgentFlowLayout.drawerMaxWidth, max(0, bounds.size.width - AgentFlowLayout.drawerBackdropWidth))
                    ZStack(alignment: .leading) {
                        palette.scrim
                            .contentShape(Rectangle())
                            .ignoresSafeArea()
                            .onTapGesture(perform: onClose)
                            .accessibilityElement(children: .ignore)
                            .accessibilityLabel("빠른 메뉴 닫기")
                            .accessibilityAddTraits(.isButton)
                            .accessibilityAction { onClose() }
                            .padding(.leading, drawerWidth)
                        panelContent(palette: palette, groups: groups, showsClose: true)
                            .frame(width: drawerWidth)
                            .frame(maxHeight: .infinity)
                            .background(
                                palette.drawerSurface
                                    .shadow(color: AgentFlowLayout.drawerShadow, radius: AgentFlowLayout.drawerShadowRadius, x: AgentFlowLayout.drawerShadowOffsetX)
                                    .ignoresSafeArea(edges: [.top, .bottom, .leading])
                            )
                            .accessibilityAction(.escape, onClose)
                    }
                    .accessibilityAddTraits(.isModal)
                }
            }
        }
    }

    private func panelContent(
        palette: AgentFlowPalette,
        groups: HomeDrawerSessionGroups,
        showsClose: Bool
    ) -> some View {
        let drawerSurface = presentation == .rail ? palette.s1 : palette.drawerSurface
        let pendingCount = confirmationsCount > 0 ? confirmationsCount : workspaceContext.approvals.count
        return VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
            HStack(spacing: AgentFlowSpace.u2) {
                BrandLogoView(size: 24, showTile: true)
                Text("Nara")
                    .font(.system(size: AgentFlowLegacySpace.v15, weight: .semibold))
                    .foregroundStyle(palette.fg)
                    .lineLimit(1)
                Spacer()
                if showsClose {
                    Button {
                        onSelect(.notifications)
                    } label: {
                        Image(systemName: unreadCount > 0 ? "bell.badge" : "bell")
                            .font(.system(size: AgentFlowComponentSize.iconMd, weight: .medium))
                            .foregroundStyle(palette.fg3)
                            .frame(width: AgentFlowComponentSize.composerButton, height: AgentFlowComponentSize.composerButton)
                            .contentShape(Rectangle())
                    }
                    .accessibilityLabel(unreadCount > 0 ? "알림함, 안 읽음 \(unreadCount)" : "알림함")
                    .accessibilityIdentifier("home-drawer-notifications")
                }
            }
            .padding(.leading, AgentFlowSpace.u2)
            .frame(minHeight: AgentFlowLayout.phoneHeaderHeight)
            .fixedSize(horizontal: false, vertical: true)
            .accessibilityElement(children: .contain)
            .accessibilityIdentifier("home-drawer-header")
            ScrollView {
                VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
                    if workspaceAvailable {
                        VStack(alignment: .leading, spacing: 0) {
                            Button { onSelect(.compose) } label: {
                                HStack(spacing: AgentFlowSpace.u2) {
                                    Text("새 대화")
                                        .foregroundStyle(palette.fg)
                                        .lineLimit(1)
                                        .truncationMode(.tail)
                                    Spacer(minLength: 0)
                                }
                                .frame(maxWidth: .infinity, minHeight: AgentFlowComponentSize.controlLg, alignment: .leading)
                                .contentShape(Rectangle())
                            }
                            .accessibilityIdentifier("home-drawer-compose")
                            Button { onSelect(.approvals) } label: {
                                HStack(spacing: AgentFlowSpace.u2) {
                                    Text("확인")
                                        .foregroundStyle(palette.fg)
                                        .lineLimit(1)
                                        .truncationMode(.tail)
                                    Spacer(minLength: 0)
                                    if pendingCount > 0 {
                                        Text("\(pendingCount)")
                                            .font(AgentFlowFont.xxs.weight(.semibold))
                                            .monospacedDigit()
                                            .foregroundStyle(palette.radioSelected)
                                    }
                                }
                                .frame(maxWidth: .infinity, minHeight: AgentFlowComponentSize.controlLg, alignment: .leading)
                                .contentShape(Rectangle())
                            }
                            .accessibilityIdentifier("home-drawer-approvals")
                        }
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
                    if !groups.pinned.isEmpty {
                        NaraPinnedConversationsSection(
                            entries: groups.pinned,
                            allPinnedIds: groups.allPinnedIds,
                            isFiltering: conversationFilter != .all || !query.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty,
                            isExpanded: $pinnedExpanded,
                            seenIds: $seenPinnedIds,
                            onOpen: { session, project in
                                onOpenSession?(session, project)
                            },
                            onTogglePin: canEditWorkspace ? onTogglePin : nil
                        )
                        .padding(.vertical, AgentFlowSpace.u1)
                    }
                    drawerBotsSection(palette: palette)
                    if !groups.generalSessions.isEmpty {
                        Text("일반 대화")
                            .font(AgentFlowFont.xxxs.weight(.bold))
                            .tracking(0.8)
                            .foregroundStyle(palette.fg4)
                            .padding(.top, AgentFlowSpace.u2)
                            .padding(.bottom, AgentFlowSpace.u0_5)
                            .accessibilityAddTraits(.isHeader)
                            .accessibilityIdentifier("home-drawer-general-header")
                        ForEach(groups.generalSessions) { session in
                            Button {
                                onOpenSession?(session, nil)
                            } label: {
                                HStack(spacing: AgentFlowSpace.u2) {
                                    Text(ProjectSessionProjection.displayTitle(for: session))
                                        .lineLimit(1)
                                        .truncationMode(.tail)
                                    Spacer(minLength: 0)
                                }
                                .frame(maxWidth: .infinity, minHeight: AgentFlowComponentSize.composerButton, alignment: .leading)
                                .contentShape(Rectangle())
                            }
                            .accessibilityIdentifier("home-drawer-general-session-\(session.id)")
                            .contextMenu {
                                if canEditWorkspace, !session.isArchived, let onTogglePin {
                                    Button(session.isPinned ? "고정 해제" : "고정") {
                                        onTogglePin(session)
                                    }
                                    .accessibilityIdentifier("conversation-pin-toggle-\(session.id)")
                                }
                            }
                        }
                    }
                    if workspaceAvailable && groups.visibleProjects.isEmpty && query.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty && conversationFilter == .all {
                        HStack(spacing: AgentFlowSpace.u2) {
                            Button {
                                onSelect(.projects)
                            } label: {
                                Text("프로젝트")
                                    .font(AgentFlowFont.xxs.weight(.semibold))
                                    .foregroundStyle(palette.fg3)
                                    .frame(maxWidth: .infinity, minHeight: AgentFlowComponentSize.composerButton, alignment: .leading)
                                    .contentShape(Rectangle())
                            }
                            .buttonStyle(.plain)
                            .accessibilityAddTraits(.isHeader)
                            .accessibilityIdentifier("home-drawer-projects-header")
                            if canEditWorkspace, let onAddProject {
                                Button(action: onAddProject) {
                                    Image(systemName: "plus")
                                        .font(.system(size: AgentFlowComponentSize.iconSm, weight: .medium))
                                        .foregroundStyle(palette.fg3)
                                        .frame(width: AgentFlowComponentSize.composerButton, height: AgentFlowComponentSize.composerButton)
                                        .contentShape(Rectangle())
                                }
                                .buttonStyle(.plain)
                                .accessibilityLabel("프로젝트 추가")
                                .accessibilityIdentifier("home-drawer-add-project-btn")
                            }
                        }
                        .padding(.top, AgentFlowSpace.u1)
                    }
                    if !groups.visibleProjects.isEmpty {
                        HStack(spacing: AgentFlowSpace.u2) {
                            Text("프로젝트 · \(groups.visibleProjects.count)개")
                                .font(AgentFlowFont.xxs.weight(.semibold))
                                .foregroundStyle(palette.fg3)
                                .frame(maxWidth: .infinity, minHeight: AgentFlowComponentSize.composerButton, alignment: .leading)
                                .accessibilityAddTraits(.isHeader)
                            if canEditWorkspace, let onAddProject {
                                Button(action: onAddProject) {
                                    Image(systemName: "plus")
                                        .font(.system(size: AgentFlowComponentSize.iconSm, weight: .medium))
                                        .foregroundStyle(palette.fg3)
                                        .frame(width: AgentFlowComponentSize.composerButton, height: AgentFlowComponentSize.composerButton)
                                        .contentShape(Rectangle())
                                }
                                .buttonStyle(.plain)
                                .accessibilityLabel("프로젝트 추가")
                                .accessibilityIdentifier("home-drawer-add-project-btn")
                            }
                        }
                        .padding(.top, AgentFlowSpace.u1)
                        ForEach(groups.visibleProjects) { project in
                            let projectSessions = groups.sessionsByProjectId[project.id] ?? []
                            VStack(alignment: .leading, spacing: 0) {
                                if let onTarget {
                                    Button { onTarget(project) } label: {
                                        Text(project.name)
                                            .lineLimit(1)
                                            .truncationMode(.tail)
                                            .frame(maxWidth: .infinity, minHeight: AgentFlowComponentSize.composerButton, alignment: .leading)
                                            .contentShape(Rectangle())
                                    }
                                    .accessibilityIdentifier("home-drawer-project-\(project.id)")
                                } else {
                                    Text(project.name)
                                        .lineLimit(1)
                                        .truncationMode(.tail)
                                        .foregroundStyle(palette.fg2)
                                        .frame(maxWidth: .infinity, minHeight: AgentFlowComponentSize.composerButton, alignment: .leading)
                                }
                                ForEach(projectSessions) { entry in
                                    Button {
                                        onOpenSession?(entry.session, project)
                                    } label: {
                                        HStack(spacing: AgentFlowSpace.u2) {
                                            Text(ProjectSessionProjection.displayTitle(for: entry.session))
                                                .font(AgentFlowFont.ui)
                                                .foregroundStyle(palette.fg2)
                                                .lineLimit(1)
                                                .truncationMode(.tail)
                                            Spacer(minLength: 0)
                                        }
                                        .padding(.leading, AgentFlowSpace.u3)
                                        .frame(maxWidth: .infinity, minHeight: AgentFlowComponentSize.composerButton, alignment: .leading)
                                        .contentShape(Rectangle())
                                    }
                                    .accessibilityIdentifier("home-drawer-project-session-\(entry.session.id)")
                                    .contextMenu {
                                        if canEditWorkspace, !entry.session.isArchived, let onTogglePin {
                                            Button(entry.session.isPinned ? "고정 해제" : "고정") {
                                                onTogglePin(entry.session)
                                            }
                                            .accessibilityIdentifier("conversation-pin-toggle-\(entry.session.id)")
                                        }
                                    }
                                }
                            }
                        }
                    }
                    Rectangle()
                        .fill(palette.line)
                        .frame(height: AgentFlowBorder.hairline)
                        .padding(.vertical, AgentFlowSpace.u2)
                    VStack(alignment: .leading, spacing: 0) {
                        Button {
                            toolsExpanded.toggle()
                        } label: {
                            HStack(spacing: AgentFlowSpace.u2) {
                                Text("작업 도구")
                                    .foregroundStyle(palette.fg3)
                                    .lineLimit(1)
                                    .truncationMode(.tail)
                                Spacer(minLength: 0)
                            }
                            .frame(maxWidth: .infinity, minHeight: AgentFlowComponentSize.controlLg, alignment: .leading)
                            .contentShape(Rectangle())
                        }
                        .accessibilityIdentifier("home-drawer-tools-toggle")
                        if toolsExpanded {
                            VStack(alignment: .leading, spacing: 0) {
                                ForEach(matchingItems.filter { HomeQuickAccessItem.tools.contains($0.id) }) { item in
                                    entry(item, palette: palette, muted: true)
                                }
                                if let onOpenAppUpdates, showsUpdates {
                                    Button(action: onOpenAppUpdates) {
                                        HStack(spacing: AgentFlowSpace.u2) {
                                            Text("앱 업데이트")
                                                .foregroundStyle(palette.fg3)
                                                .lineLimit(1)
                                            Spacer()
                                            Text("v\(installedVersion)")
                                                .font(AgentFlowFont.xxs)
                                                .foregroundStyle(palette.fg3)
                                                .lineLimit(1)
                                        }
                                        .frame(minHeight: AgentFlowComponentSize.controlLg)
                                        .contentShape(Rectangle())
                                    }
                                    .accessibilityIdentifier("quick-access-app-updates")
                                }
                            }
                        }
                        Button { onSelect(.search) } label: {
                            HStack(spacing: AgentFlowSpace.u2) {
                                Text("검색")
                                    .foregroundStyle(palette.fg3)
                                    .lineLimit(1)
                                    .truncationMode(.tail)
                                Spacer(minLength: 0)
                            }
                            .frame(maxWidth: .infinity, minHeight: AgentFlowComponentSize.controlLg, alignment: .leading)
                            .contentShape(Rectangle())
                        }
                        .accessibilityLabel("전체 검색")
                        .keyboardShortcut("k")
                        .accessibilityIdentifier("home-drawer-search")
                    }
                }
                .padding(.bottom, AgentFlowSpace.u4)
                .onGeometryChange(for: CGRect.self) { proxy in
                    proxy.frame(in: .named("home-drawer-scroll-space"))
                } action: { frame in
                    scrollMetrics.contentFrame = frame
                    updateDrawerEdgeFades()
                }
            }
            .coordinateSpace(name: "home-drawer-scroll-space")
            .onGeometryChange(for: CGFloat.self) { proxy in
                proxy.size.height
            } action: { height in
                scrollMetrics.viewportHeight = height
                updateDrawerEdgeFades()
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
            .scrollDismissesKeyboard(.interactively)
            .naraScrollEdgeFade(
                surface: drawerSurface,
                showsTop: showsDrawerTopFade,
                showsBottom: showsDrawerBottomFade,
                bottomHeight: AgentFlowSpace.u4
            )
            .accessibilityElement(children: .contain)
            .accessibilityIdentifier("home-drawer-scroll")
            Rectangle()
                .fill(palette.line)
                .frame(height: AgentFlowBorder.hairline)
            MobileSubscriptionServices(
                selected: selectedAccount,
                compact: true,
                singleLine: true,
                onReport: { onSelect(.usage) }
            )
            .fixedSize(horizontal: false, vertical: true)
            Button { onSelect(.settings) } label: {
                HStack(spacing: AgentFlowSpace.u2) {
                    Text("설정")
                        .foregroundStyle(palette.fg3)
                        .lineLimit(1)
                        .truncationMode(.tail)
                    Spacer(minLength: 0)
                    if hasCliUpdateNotice {
                        HStack(spacing: AgentFlowSpace.u1) {
                            Text("CLI")
                                .font(AgentFlowFont.xxxs.weight(.semibold))
                                .foregroundStyle(palette.fg2)
                            NaraUpdateNoticeDot(
                                label: "CLI 업데이트 있음",
                                identifier: "home-drawer-settings-cli-update"
                            )
                        }
                    } else if (hasUpdateNotice ?? (availableUpdateVersion != nil)) {
                        NaraUpdateNoticeDot(
                            label: "확인된 새 버전 업데이트 있음",
                            identifier: "home-drawer-settings-update-dot"
                        )
                    }
                }
                .padding(.trailing, AgentFlowSpace.u2)
                .frame(maxWidth: .infinity, minHeight: AgentFlowComponentSize.controlLg, alignment: .leading)
                .contentShape(Rectangle())
            }
            .fixedSize(horizontal: false, vertical: true)
            .accessibilityIdentifier("home-drawer-settings")
        }
        .font(AgentFlowFont.ui)
        .buttonStyle(.plain)
        .foregroundStyle(palette.fg)
        .padding(.horizontal, AgentFlowSpace.u3)
        .padding(.top, AgentFlowSpace.u1)
        .padding(.bottom, AgentFlowSpace.u1)
    }

    @ViewBuilder
    private func drawerBotsSection(palette: AgentFlowPalette) -> some View {
        VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
            Text("봇")
                .font(AgentFlowFont.xxs)
                .foregroundStyle(palette.fg3)
                .padding(.top, AgentFlowSpace.u2)
                .accessibilityAddTraits(.isHeader)
            let columns = Array(repeating: GridItem(.flexible(), spacing: AgentFlowSpace.u1), count: 3)
            LazyVGrid(columns: columns, spacing: AgentFlowSpace.u2) {
                ForEach(bots.prefix(5)) { bot in
                    Button {
                        if let onOpenBot {
                            onOpenBot(bot)
                        } else {
                            onSelect(.bots)
                        }
                    } label: {
                        VStack(spacing: AgentFlowSpace.u1) {
                            ZStack(alignment: .topTrailing) {
                                BotCharacterView(
                                    identity: bot.visualIdentity,
                                    preset: bot.resolvedAvatarPreset,
                                    state: estopActive ? .estopped : bot.state,
                                    size: 36,
                                    groundColor: palette.drawerSurface
                                )
                                if bot.pendingApprovals > 0 {
                                    Circle()
                                        .fill(palette.fg2)
                                        .frame(width: 8, height: 8)
                                        .offset(x: 2, y: -2)
                                }
                            }
                            Text(bot.displayName)
                                .font(AgentFlowFont.xxxs)
                                .foregroundStyle(palette.fg2)
                                .lineLimit(1)
                                .truncationMode(.tail)
                        }
                        .frame(maxWidth: .infinity, minHeight: 56)
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .accessibilityIdentifier("home-drawer-bot-\(bot.id)")
                }
                Button {
                    if let onCreateBot {
                        onCreateBot()
                    } else {
                        onSelect(.bots)
                    }
                } label: {
                    VStack(spacing: AgentFlowSpace.u1) {
                        Image(systemName: "plus")
                            .font(.system(size: AgentFlowComponentSize.iconMd, weight: .medium))
                            .foregroundStyle(palette.fg2)
                            .frame(width: 36, height: 36)
                            .background(Circle().fill(palette.s2))
                        Text("새 봇")
                            .font(AgentFlowFont.xxxs)
                            .foregroundStyle(palette.fg3)
                    }
                    .frame(maxWidth: .infinity, minHeight: 56)
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityIdentifier("home-drawer-new-bot")
            }
            HStack {
                Text("그룹 대화")
                    .font(AgentFlowFont.xxs)
                    .foregroundStyle(palette.fg3)
                Spacer(minLength: 0)
                Button {
                    if let onCreateGroup {
                        onCreateGroup()
                    } else {
                        onSelect(.bots)
                    }
                } label: {
                    Image(systemName: "plus")
                        .font(.system(size: AgentFlowComponentSize.iconSm, weight: .medium))
                        .foregroundStyle(palette.fg3)
                        .frame(width: AgentFlowComponentSize.composerButton, height: AgentFlowComponentSize.composerButton)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel("그룹 대화 만들기")
                .accessibilityIdentifier("home-drawer-new-group")
            }
            .padding(.top, AgentFlowSpace.u1)
        }
    }

    private func entry(_ item: HomeQuickAccessItem, palette: AgentFlowPalette, muted: Bool = false) -> some View {
        Button { onSelect(item.id) } label: {
            HStack(spacing: AgentFlowSpace.u2) {
                Text(item.title)
                    .foregroundStyle(muted ? palette.fg3 : palette.fg)
                    .lineLimit(1)
                    .truncationMode(.tail)
                Spacer(minLength: 0)
                if let badge = item.badgeText {
                    Text(badge)
                        .font(AgentFlowFont.xxs.weight(.semibold))
                        .foregroundStyle(palette.badgeTextColor(for: item.badgeTone ?? .idle, isDark: colorScheme == .dark))
                } else if item.id == .pair, let activeHostLabel {
                    Text(activeHostLabel).lineLimit(1).foregroundStyle(palette.fg2)
                }
            }
            .frame(maxWidth: .infinity, minHeight: AgentFlowComponentSize.controlLg, alignment: .leading)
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
