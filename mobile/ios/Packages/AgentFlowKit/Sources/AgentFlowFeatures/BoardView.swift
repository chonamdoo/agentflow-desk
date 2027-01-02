import AgentFlowDesignSystem
import AgentFlowDomain
import SwiftUI

public enum BoardCategoryFilter: String, CaseIterable, Identifiable, Sendable {
    case all = "모두"
    case approval = "승인"
    case question = "질문"
    case batch = "모아 정하기"
    case merge = "머지"

    public var id: Self { self }

    public func matches(_ card: BoardCard, pullRequests: [RunPullRequest] = []) -> Bool {
        let kind = (card.kindTag ?? "").trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        switch self {
        case .all:
            return true
        case .approval:
            if kind == "approval" || kind == "spec_approval" { return true }
            if kind.isEmpty, case .approval = card.origin { return true }
            return false
        case .question:
            if kind == "question" { return true }
            if case .afRun = card.origin, card.cardState == .needsYou, card.waitingKind == .human {
                return true
            }
            return false
        case .batch:
            if [
                "conflict",
                "triage",
                "run_failed",
                "attach_failed",
                "attach_stalled",
                "cleanup_failed",
                "setup_change",
                "handover",
                "escalated"
            ].contains(kind) {
                return true
            }
            return card.cardState == .blocked || card.waitingKind == .controller
        case .merge:
            if card.cardState == .readyToMerge { return true }
            if kind == "pr_review" || kind == "pr" || kind == "ready_to_merge" || kind.contains("merge") { return true }
            if case .afRun(_, let run) = card.origin {
                return pullRequests.contains { $0.run == run }
            }
            return false
        }
    }
}

public struct BoardView: View {
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Environment(\.naraLayoutTier) private var layoutTier
    private let board: BoardStore
    private let bots: BotsStore?
    private let connection: ConnectionStore
    private let unreadCount: Int
    private let estopActive: Bool
    private let hasShellConnectionBanner: Bool
    private let onOpenCard: (BoardCard) -> Void
    private let onOpenNotifications: () -> Void
    private let onOpenHalt: () -> Void
    private let onOpenSettings: () -> Void
    private let onPair: () -> Void
    private let onOpenDrawer: (() -> Void)?
    @State private var selectedCategory: BoardCategoryFilter = .all
    @State private var showingFilterSheet = false
    @State private var dismissedToastCardId: String?

    public init(
        board: BoardStore,
        bots: BotsStore? = nil,
        connection: ConnectionStore,
        unreadCount: Int,
        estopActive: Bool,
        hasShellConnectionBanner: Bool = false,
        onOpenCard: @escaping (BoardCard) -> Void,
        onOpenNotifications: @escaping () -> Void,
        onOpenHalt: @escaping () -> Void,
        onOpenSettings: @escaping () -> Void,
        onPair: @escaping () -> Void,
        onOpenDrawer: (() -> Void)? = nil
    ) {
        self.board = board
        self.bots = bots
        self.connection = connection
        self.unreadCount = unreadCount
        self.estopActive = estopActive
        self.hasShellConnectionBanner = hasShellConnectionBanner
        self.onOpenCard = onOpenCard
        self.onOpenNotifications = onOpenNotifications
        self.onOpenHalt = onOpenHalt
        self.onOpenSettings = onOpenSettings
        self.onPair = onPair
        self.onOpenDrawer = onOpenDrawer
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let state = board.state
        let filteredAttention = state.visibleAttention.filter { selectedCategory.matches($0, pullRequests: state.pullRequests) }
        let filteredNotFailure = state.visibleNotFailure.filter { selectedCategory.matches($0, pullRequests: state.pullRequests) }
        let hasActiveFilter = selectedCategory != .all || state.filter != .all
        VStack(spacing: 0) {
            HStack(spacing: AgentFlowSpace.u1) {
                if layoutTier == .phone, let onOpenDrawer {
                    WorkspaceMenuButton(
                        hasAttentionDot: unreadCount > 0,
                        estopActive: estopActive,
                        onOpenDrawer: onOpenDrawer
                    )
                } else {
                    Color.clear
                        .frame(width: AgentFlowComponentSize.composerButton, height: AgentFlowComponentSize.composerButton)
                        .accessibilityHidden(true)
                }
                Text("확인")
                    .font(AgentFlowFont.title.weight(.semibold))
                    .foregroundStyle(palette.fg)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .accessibilityAddTraits(.isHeader)
                    .accessibilityIdentifier("board-header-title")
                if estopActive {
                    haltButton(palette: palette)
                }
                Button {
                    showingFilterSheet = true
                } label: {
                    ZStack(alignment: .topTrailing) {
                        Image(systemName: "line.3.horizontal.decrease")
                            .font(.system(size: AgentFlowComponentSize.iconLg, weight: .medium))
                            .foregroundStyle(hasActiveFilter ? palette.fg : palette.fg3)
                            .frame(width: AgentFlowComponentSize.composerButton, height: AgentFlowComponentSize.composerButton)
                        if hasActiveFilter {
                            Circle()
                                .fill(palette.radioSelected)
                                .frame(width: 6, height: 6)
                                .offset(x: -10, y: 10)
                                .accessibilityHidden(true)
                        }
                    }
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel(hasActiveFilter ? "필터, \(selectedCategory.rawValue) 적용 중" : "필터")
                .accessibilityIdentifier("board-filter-button")
            }
            .padding(.horizontal, AgentFlowSpace.u2)
            .frame(minHeight: AgentFlowLayout.phoneHeaderHeight)
            .background(palette.bg)

            let urgentWarningCard = filteredAttention.first {
                $0.securityWarning != nil && $0.id != dismissedToastCardId
            }
            if let urgentWarningCard {
                let hiddenCount = NaraInvisibleCharacterScanner.totalHiddenCount(in: [urgentWarningCard.title, urgentWarningCard.securityWarning])
                NaraAttentionToastView(
                    model: NaraAttentionToastModel(
                        targetId: urgentWarningCard.id,
                        title: urgentWarningCard.title,
                        summary: urgentWarningCard.metaLine(now: Date()),
                        hasSecurityWarning: true,
                        hiddenCharacterCount: hiddenCount,
                        accessibilityIdentifier: "board-urgent-attention-toast"
                    ),
                    onOpen: { onOpenCard(urgentWarningCard) },
                    onDismiss: { dismissedToastCardId = urgentWarningCard.id }
                )
                .padding(.horizontal, AgentFlowSpace.u4)
                .padding(.vertical, AgentFlowSpace.u1_5)
                .background(palette.bg)
            }

            ScrollView {
                VStack(alignment: .leading, spacing: AgentFlowSpace.u6) {
                    if let warning = state.toolApprovalsWarning {
                        RefusalNoticeBanner(title: "도구 승인 요청을 불러오지 못했습니다", detail: warning)
                    }

                    if connection.state.activeProfile == nil {
                        NaraNote(
                            message: "연결된 Nara가 없습니다",
                            reason: "같은 Tailnet의 Nara 데스크톱과 기기를 연결하면 확인 항목이 표시됩니다.",
                            tone: .neutral,
                            actionTitle: "기기 연결",
                            actionIdentifier: "board-pair-button",
                            onAction: onPair
                        )
                    } else if let error = state.errorMessage, !hasShellConnectionBanner {
                        NaraNote(
                            message: "확인 목록을 불러오지 못했습니다",
                            reason: error,
                            tone: .failed,
                            actionTitle: NaraCopy.retryAction,
                            actionIdentifier: "board-retry-button",
                            onAction: { board.send(.load) }
                        )
                    } else if state.hasLoaded && state.errorMessage == nil && filteredAttention.isEmpty && filteredNotFailure.isEmpty {
                        if hasActiveFilter {
                            NaraNote(
                                message: "이 분류에 해당하는 항목이 없어요.",
                                tone: .neutral,
                                actionTitle: "필터 초기화",
                                actionIdentifier: "board-filter-reset",
                                onAction: {
                                    selectedCategory = .all
                                    if board.state.filter != .all {
                                        board.send(.select(.all))
                                    }
                                }
                            )
                            .accessibilityIdentifier("board-empty-message")
                        } else {
                            Text("지금 확인할 항목이 없어요.")
                                .font(AgentFlowFont.ui)
                                .foregroundStyle(palette.fg3)
                                .frame(maxWidth: .infinity, alignment: .leading)
                                .padding(.vertical, AgentFlowSpace.u2)
                                .accessibilityIdentifier("board-empty-message")
                        }
                    }

                    if !filteredAttention.isEmpty {
                        VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
                            Text("지금 정할 것 \(filteredAttention.count)")
                                .font(AgentFlowFont.xxs.weight(.medium))
                                .foregroundStyle(palette.fg3)
                                .accessibilityAddTraits(.isHeader)
                            VStack(spacing: 0) {
                                ForEach(filteredAttention) { card in
                                    cardRow(card, palette: palette)
                                }
                            }
                        }
                    }

                    if !filteredNotFailure.isEmpty {
                        VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
                            Text("살펴볼 것 \(filteredNotFailure.count)")
                                .font(AgentFlowFont.xxs.weight(.medium))
                                .foregroundStyle(palette.fg3)
                                .accessibilityAddTraits(.isHeader)
                            VStack(spacing: 0) {
                                ForEach(filteredNotFailure) { card in
                                    cardRow(card, palette: palette)
                                }
                            }
                        }
                    }
                }
                .padding(.horizontal, AgentFlowSpace.u4)
                .padding(.top, AgentFlowSpace.u2)
                .padding(.bottom, AgentFlowLayout.scrollBottomClearance)
                .animation(reduceMotion ? nil : AgentFlowMotion.spring, value: selectedCategory)
            }
            .refreshable { board.send(.load) }
        }
        .screenBackground(palette)
        #if os(iOS)
        .toolbar(.hidden, for: .navigationBar)
        #endif
        .sheet(isPresented: $showingFilterSheet) {
            filterSheet(palette: palette)
                .presentationDetents([.height(340), .medium])
                .presentationCornerRadius(AgentFlowRadius.xl)
                .presentationDragIndicator(.hidden)
        }
    }

    private func filterSheet(palette: AgentFlowPalette) -> some View {
        VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
            HStack {
                Spacer(minLength: 0)
                Capsule(style: .continuous)
                    .fill(palette.line2)
                    .frame(width: AgentFlowSpace.u9, height: AgentFlowSpace.u1)
                Spacer(minLength: 0)
            }
            .padding(.top, AgentFlowSpace.u2)
            .accessibilityHidden(true)

            HStack {
                Text("필터")
                    .font(AgentFlowFont.title.weight(.semibold))
                    .foregroundStyle(palette.fg)
                    .accessibilityAddTraits(.isHeader)
                Spacer(minLength: 0)
                Button {
                    showingFilterSheet = false
                } label: {
                    Image(systemName: "xmark")
                        .font(.system(size: AgentFlowComponentSize.iconMd, weight: .medium))
                        .foregroundStyle(palette.fg3)
                        .frame(width: AgentFlowComponentSize.composerButton, height: AgentFlowComponentSize.composerButton)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel(NaraCopy.closeAction)
                .accessibilityIdentifier("board-filter-close")
            }
            .padding(.horizontal, AgentFlowSpace.u4)

            VStack(spacing: 0) {
                ForEach(BoardCategoryFilter.allCases) { category in
                    let isSelected = selectedCategory == category
                    Button {
                        selectedCategory = category
                        if category == .all && board.state.filter != .all {
                            board.send(.select(.all))
                        }
                        showingFilterSheet = false
                    } label: {
                        HStack(spacing: AgentFlowSpace.u3) {
                            NaraRadioMark(isSelected: isSelected)
                            Text(category.rawValue)
                                .font(.system(size: AgentFlowLegacySpace.v15, weight: isSelected ? .semibold : .regular))
                                .foregroundStyle(palette.fg)
                            Spacer(minLength: 0)
                        }
                        .padding(.horizontal, AgentFlowSpace.u3)
                        .frame(maxWidth: .infinity, minHeight: AgentFlowComponentSize.composerButton, alignment: .leading)
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .accessibilityAddTraits(isSelected ? .isSelected : [])
                    .accessibilityIdentifier("board-filter-option-\(category.rawValue)")
                }
            }
            .padding(.horizontal, AgentFlowSpace.u2)
            Spacer(minLength: 0)
        }
        .padding(.bottom, AgentFlowSpace.u4)
        .background(palette.lift.ignoresSafeArea())
    }

    private func haltButton(palette: AgentFlowPalette) -> some View {
        Button(action: onOpenHalt) {
            HStack(spacing: AgentFlowSpace.u1) {
                Image(systemName: "stop.fill")
                    .font(.system(size: AgentFlowTypeSize.xxxs))
                    .foregroundStyle(estopActive ? palette.failed : palette.fg)
                Text(estopActive ? "전체 정지 중" : "전체 정지")
                    .font(AgentFlowFont.xxs.weight(.bold))
                    .lineLimit(1)
                    .minimumScaleFactor(0.85)
            }
            .foregroundStyle(palette.fg)
            .padding(.horizontal, estopActive ? AgentFlowSpace.u2 : AgentFlowSpace.u3)
            .frame(minHeight: AgentFlowComponentSize.controlMd)
            .background(Capsule(style: .continuous).fill(palette.stopBg))
            .overlay(Capsule(style: .continuous).strokeBorder(palette.line, lineWidth: AgentFlowBorder.hairline))
            .contentShape(Rectangle())
        }
        .buttonStyle(TactilePillButtonStyle())
        .accessibilityLabel(estopActive ? "전체 정지 중" : "전체 정지")
        .accessibilityHint("봇과 외부 채널의 정지 상태와 적용 범위를 확인합니다. 코딩 작업은 계속됩니다.")
        .accessibilityIdentifier("board-global-halt")
    }

    private func cardRow(_ card: BoardCard, palette: AgentFlowPalette) -> some View {
        let meta = card.metaLine(now: Date())
        let hiddenCount = NaraInvisibleCharacterScanner.totalHiddenCount(in: [card.title, card.securityWarning])
        let warningSummary: String? = {
            if card.securityWarning != nil && hiddenCount > 0 {
                return "보안 경고 · 숨은 문자 \(hiddenCount)개"
            }
            if card.securityWarning != nil {
                return "보안 경고"
            }
            if hiddenCount > 0 {
                return "숨은 문자 \(hiddenCount)개"
            }
            return nil
        }()
        let subtitleParts: [String] = [
            warningSummary,
            card.summary?.amount?.display,
            meta.isEmpty ? nil : meta,
            card.waitingKind == .providerBackoff ? card.retryAt.map { "재시도 \(BoardCard.clock($0))" } : nil
        ].compactMap { $0 }
        let subtitle = subtitleParts.joined(separator: " · ")
        let botsById = Dictionary((bots?.state.bots ?? []).map { ($0.id, $0) }, uniquingKeysWith: { first, _ in first })
        return VStack(spacing: 0) {
            Button {
                onOpenCard(card)
            } label: {
                HStack(alignment: .center, spacing: AgentFlowSpace.u3) {
                    BotCharacterView(
                        seed: card.characterSeed,
                        preset: botsById[card.characterSeed]?.resolvedAvatarPreset,
                        state: estopActive ? .estopped : card.botCharacterState,
                        size: AgentFlowComponentSize.iconLg,
                        groundColor: palette.bg
                    )
                    VStack(alignment: .leading, spacing: AgentFlowSpace.u0_5) {
                        Text(card.title)
                            .font(AgentFlowFont.ui.weight(.medium))
                            .foregroundStyle(palette.fg)
                            .multilineTextAlignment(.leading)
                            .lineLimit(1)
                            .truncationMode(.tail)
                        if !subtitle.isEmpty {
                            Text(subtitle)
                                .font(AgentFlowFont.xxs)
                                .foregroundStyle(warningSummary != nil ? palette.amb : palette.fg3)
                                .lineLimit(1)
                                .truncationMode(.tail)
                        }
                    }
                    Spacer(minLength: AgentFlowSpace.u2)
                    if card.waitingKind == .human {
                        Text("1")
                            .font(AgentFlowFont.xxs.weight(.medium))
                            .monospacedDigit()
                            .foregroundStyle(palette.radioSelected)
                    }
                }
                .padding(.horizontal, AgentFlowSpace.u2)
                .padding(.vertical, AgentFlowSpace.u2)
                .frame(maxWidth: .infinity, minHeight: 56, alignment: .leading)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityElement(children: .combine)
            Rectangle()
                .fill(palette.line)
                .frame(height: AgentFlowBorder.hairline)
        }
    }
}
