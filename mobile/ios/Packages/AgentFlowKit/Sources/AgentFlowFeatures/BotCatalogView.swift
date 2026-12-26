import AgentFlowDesignSystem
import AgentFlowDomain
import SwiftUI

public struct BotCatalogView: View {
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.naraSheetCoordinator) private var sheetCoordinator
    private let bots: BotsStore
    private let sessionScope: MobileScope?
    private let estopActive: Bool
    private let onDeleteBot: ((String) -> Void)?
    @State private var selectedCategory: String = "all"
    @State private var selectedTemplate: BotTemplateSummary?
    @State private var activeTemplateSheetId: String?
    @State private var pendingDeleteBot: BotSummary?

    public init(
        bots: BotsStore,
        sessionScope: MobileScope? = .standard,
        estopActive: Bool = false,
        onDeleteBot: ((String) -> Void)? = nil
    ) {
        self.bots = bots
        self.sessionScope = sessionScope
        self.estopActive = estopActive
        self.onDeleteBot = onDeleteBot
    }

    private static let fallbackCategories: [BotTemplateCategoryInfo] = [
        BotTemplateCategoryInfo(id: "all", labelKo: "전체"),
        BotTemplateCategoryInfo(id: "coding", labelKo: "개발·코드"),
        BotTemplateCategoryInfo(id: "releases_ci", labelKo: "릴리스·CI"),
        BotTemplateCategoryInfo(id: "support_triage", labelKo: "지원·분류"),
        BotTemplateCategoryInfo(id: "planning_docs", labelKo: "기획·문서"),
        BotTemplateCategoryInfo(id: "ops", labelKo: "운영·장애"),
        BotTemplateCategoryInfo(id: "personal_assistant", labelKo: "개인 비서·채널")
    ]

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let catalog = bots.state.templatesCatalog
        let categories = (catalog?.categories.isEmpty == false ? catalog?.categories : nil) ?? Self.fallbackCategories
        let allTemplates = catalog?.templates ?? []
        let filteredTemplates = selectedCategory == "all"
            ? allTemplates
            : allTemplates.filter { $0.galleryCategory == selectedCategory }

        ZStack {
            ScrollView {
                VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
                    NaraNote(
                        message: UserFacingCopy.botCatalogDesktopOnlyNotice,
                        reason: "모바일에서는 봇 구성과 필요한 연결을 미리 볼 수 있어요.",
                        tone: .neutral
                    )
                    .accessibilityIdentifier("bot-catalog-desktop-only-banner")

                    if estopActive {
                        NaraNote(
                            message: "\(UserFacingCopy.globalHaltLabel) 적용 중",
                            reason: "전체 정지 중에는 봇을 삭제할 수 없어요.",
                            tone: .failed
                        )
                        .accessibilityIdentifier("bot-catalog-estop-note")
                    }

                    if let error = bots.state.templatesError {
                        NaraNote(message: "카탈로그를 불러오지 못했어요", reason: error, tone: .failed)
                    }

                    if let deleteError = bots.state.botDeleteError {
                        NaraNote(message: "봇을 삭제하지 못했어요", reason: deleteError, tone: .failed)
                    }

                    if !bots.state.bots.isEmpty {
                        let canDelete = MobileBotActionGate.canDeleteBot(scope: sessionScope, estopActive: estopActive) && onDeleteBot != nil
                        Text("설치된 봇")
                            .font(AgentFlowFont.xxs.weight(.semibold))
                            .foregroundStyle(palette.fg3)
                            .accessibilityAddTraits(.isHeader)
                        VStack(spacing: AgentFlowSpace.u1) {
                            ForEach(bots.state.bots) { bot in
                                let isDeleting = bots.state.deletingBotIds.contains(bot.id)
                                HStack(spacing: AgentFlowSpace.u2) {
                                    NaraRow(
                                        title: bot.displayName,
                                        subtitle: UserFacingCopy.botRoleLabelKo(bot.role),
                                        state: bot.state == .estopped ? .failed : .normal
                                    ) {
                                        NaraRemoteBotFace(
                                            url: bot.avatarURL,
                                            seed: NaraBotFaceMapper.canonicalSeed(slug: bot.slug, id: bot.id),
                                            preset: bot.avatarPreset,
                                            state: bot.state,
                                            size: AgentFlowComponentSize.avatarMd,
                                            groundColor: palette.s1
                                        )
                                    }
                                    if canDelete {
                                        Button {
                                            let alert = NaraAlertModel(
                                                id: "catalog-delete-\(bot.id)",
                                                title: UserFacingCopy.deleteBotConfirmTitle,
                                                message: UserFacingCopy.deleteBotConfirmMessage(botName: bot.displayName),
                                                primaryLabel: "삭제",
                                                secondaryLabel: NaraCopy.cancelFallback,
                                                isDestructive: true
                                            )
                                            guard sheetCoordinator?.presentAlert(alert) ?? true else { return }
                                            pendingDeleteBot = bot
                                        } label: {
                                            Text(isDeleting ? "삭제 중…" : UserFacingCopy.deleteBotLabel)
                                                .font(AgentFlowFont.xxs.weight(.semibold))
                                                .foregroundStyle(palette.failed)
                                                .padding(.horizontal, AgentFlowSpace.u2_5)
                                                .frame(minHeight: AgentFlowComponentSize.controlMd)
                                                .background(
                                                    RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous)
                                                        .fill(palette.s2)
                                                )
                                        }
                                        .buttonStyle(.plain)
                                        .disabled(isDeleting || estopActive)
                                        .accessibilityIdentifier("catalog-delete-bot-\(bot.id)")
                                    }
                                }
                            }
                        }
                    }

                    ScrollView(.horizontal, showsIndicators: false) {
                        HStack(spacing: AgentFlowSpace.u2) {
                            ForEach(categories) { category in
                                let count = category.id == "all"
                                    ? allTemplates.count
                                    : allTemplates.filter { $0.galleryCategory == category.id }.count
                                let isSelected = selectedCategory == category.id
                                Button {
                                    selectedCategory = category.id
                                } label: {
                                    HStack(spacing: AgentFlowSpace.u1) {
                                        Text(category.labelKo)
                                            .font(AgentFlowFont.xxs.weight(isSelected ? .semibold : .medium))
                                            .foregroundStyle(isSelected ? palette.fg : palette.fg2)
                                        if count > 0 {
                                            Text("\(count)")
                                                .font(AgentFlowFont.xxxs)
                                                .foregroundStyle(isSelected ? palette.fg2 : palette.fg3)
                                        }
                                    }
                                    .padding(.horizontal, AgentFlowSpace.u3)
                                    .frame(minHeight: AgentFlowComponentSize.controlMd)
                                    .background(
                                        Capsule(style: .continuous)
                                            .fill(isSelected ? palette.sel : palette.s1)
                                    )
                                    .overlay(
                                        Capsule(style: .continuous)
                                            .strokeBorder(palette.line, lineWidth: isSelected ? 0 : AgentFlowBorder.hairline)
                                    )
                                }
                                .buttonStyle(.plain)
                                .accessibilityAddTraits(isSelected ? .isSelected : [])
                            }
                        }
                    }

                    if bots.state.templatesLoading && allTemplates.isEmpty {
                        ProgressView()
                            .frame(maxWidth: .infinity)
                            .padding(.vertical, AgentFlowSpace.u6)
                    } else if filteredTemplates.isEmpty {
                        NaraNote(
                            message: "표시할 템플릿이 없어요",
                            reason: "다른 분류를 선택하거나 잠시 후 다시 새로고침해 주세요.",
                            tone: .neutral
                        )
                    } else {
                        VStack(spacing: AgentFlowSpace.u2) {
                            ForEach(filteredTemplates) { template in
                                Button {
                                    let sheetId = "bot-template-\(template.id)"
                                    guard sheetCoordinator?.presentSheet(id: sheetId) ?? true else { return }
                                    activeTemplateSheetId = sheetId
                                    selectedTemplate = template
                                } label: {
                                    templateCard(template, palette: palette)
                                }
                                .buttonStyle(TactileCardButtonStyle())
                            }
                        }
                    }
                }
                .padding(.horizontal, AgentFlowSpace.u4)
                .padding(.top, AgentFlowSpace.u4)
                .padding(.bottom, AgentFlowLayout.scrollBottomClearance)
            }
            .refreshable {
                bots.send(.loadTemplates(botId: nil))
            }

            if let bot = pendingDeleteBot {
                palette.scrim
                    .ignoresSafeArea()
                    .onTapGesture {
                        sheetCoordinator?.dismissAlert()
                        pendingDeleteBot = nil
                    }
                NaraAlert(
                    model: NaraAlertModel(
                        id: "catalog-delete-\(bot.id)",
                        title: UserFacingCopy.deleteBotConfirmTitle,
                        message: UserFacingCopy.deleteBotConfirmMessage(botName: bot.displayName),
                        primaryLabel: "삭제",
                        secondaryLabel: NaraCopy.cancelFallback,
                        isDestructive: true
                    ),
                    onPrimary: {
                        if !estopActive {
                            onDeleteBot?(bot.id)
                        }
                        sheetCoordinator?.dismissAlert()
                        pendingDeleteBot = nil
                    },
                    onSecondary: {
                        sheetCoordinator?.dismissAlert()
                        pendingDeleteBot = nil
                    }
                )
                .padding(.horizontal, AgentFlowSpace.u4)
            }
        }
        .onAppear {
            if bots.state.templatesCatalog == nil && !bots.state.templatesLoading {
                bots.send(.loadTemplates(botId: nil))
            }
        }
        .onDisappear {
            if pendingDeleteBot != nil {
                sheetCoordinator?.dismissAlert()
                pendingDeleteBot = nil
            }
            if let id = activeTemplateSheetId {
                sheetCoordinator?.dismissSheet(id: id)
                activeTemplateSheetId = nil
            }
        }
        .sheet(
            item: $selectedTemplate,
            onDismiss: {
                if let id = activeTemplateSheetId {
                    sheetCoordinator?.dismissSheet(id: id)
                    activeTemplateSheetId = nil
                }
            }
        ) { template in
            templateDetailSheet(template, palette: palette)
                .onDisappear {
                    sheetCoordinator?.dismissSheet(id: "bot-template-\(template.id)")
                    if activeTemplateSheetId == "bot-template-\(template.id)" {
                        activeTemplateSheetId = nil
                    }
                }
        }
        .screenBackground(palette)
        .navigationTitle(UserFacingCopy.botCatalogTitle)
        #if os(iOS)
        .navigationBarTitleDisplayMode(.inline)
        #endif
    }

    private func templateCard(_ template: BotTemplateSummary, palette: AgentFlowPalette) -> some View {
        VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
            HStack(alignment: .top, spacing: AgentFlowSpace.u2) {
                VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
                    Text(template.titleKo)
                        .font(AgentFlowFont.ui.weight(.semibold))
                        .foregroundStyle(palette.fg)
                        .multilineTextAlignment(.leading)
                    Text(template.summaryKo)
                        .font(AgentFlowFont.xxs)
                        .foregroundStyle(palette.fg2)
                        .lineLimit(2)
                        .multilineTextAlignment(.leading)
                }
                Spacer(minLength: 0)
                KindTag(template.categoryLabelKo)
            }

            AgentFlowWrapLayout(spacing: AgentFlowSpace.u1_5) {
                if let trigger = template.defaultTriggerWhenKo, !trigger.isEmpty {
                    KindTag(trigger)
                }
                if !template.bundledSkillNamesKo.isEmpty {
                    KindTag("스킬 \(template.bundledSkillNamesKo.count)")
                }
                if template.needsSetup {
                    KindTag("연결 준비 필요")
                }
            }
        }
        .padding(AgentFlowSpace.u3)
        .frame(maxWidth: .infinity, alignment: .leading)
        .agentFlowCard(cornerRadius: AgentFlowRadius.xl, elevation: .lift1)
    }

    private func templateDetailSheet(_ template: BotTemplateSummary, palette: AgentFlowPalette) -> some View {
        NaraSheet(
            title: template.titleKo,
            onClose: { selectedTemplate = nil },
            footerTitle: NaraCopy.closeAction,
            onFooterAction: { selectedTemplate = nil }
        ) {
            VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
                HStack {
                    KindTag(template.categoryLabelKo)
                    Spacer(minLength: 0)
                    KindTag("v\(template.packVersion)")
                }
                Text(template.summaryKo)
                    .font(AgentFlowFont.body)
                    .foregroundStyle(palette.fg2)

                NaraNote(
                    message: UserFacingCopy.botCatalogDesktopOnlyNotice,
                    reason: "기본 권한은 매번 확인, 예약 작업은 멈춤 상태로 안전하게 설치돼요.",
                    tone: .neutral
                )

                if !template.firstStepsKo.isEmpty {
                    Text("시작 안내")
                        .font(AgentFlowFont.xxs.weight(.semibold))
                        .foregroundStyle(palette.fg3)
                        .accessibilityAddTraits(.isHeader)
                    VStack(alignment: .leading, spacing: AgentFlowSpace.u1_5) {
                        ForEach(Array(template.firstStepsKo.enumerated()), id: \.offset) { idx, step in
                            Text("\(idx + 1). \(step)")
                                .font(AgentFlowFont.xxs)
                                .foregroundStyle(palette.fg2)
                        }
                    }
                    .padding(AgentFlowSpace.u3)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .agentFlowCard()
                }

                if !template.bundledSkillNamesKo.isEmpty {
                    Text("포함된 스킬")
                        .font(AgentFlowFont.xxs.weight(.semibold))
                        .foregroundStyle(palette.fg3)
                        .accessibilityAddTraits(.isHeader)
                    VStack(alignment: .leading, spacing: AgentFlowSpace.u1_5) {
                        ForEach(template.bundledSkillNamesKo, id: \.self) { name in
                            Text("• \(name)")
                                .font(AgentFlowFont.xxs)
                                .foregroundStyle(palette.fg)
                        }
                    }
                    .padding(AgentFlowSpace.u3)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .agentFlowCard()
                }

                if !template.integrations.isEmpty {
                    Text("필요한 연결")
                        .font(AgentFlowFont.xxs.weight(.semibold))
                        .foregroundStyle(palette.fg3)
                        .accessibilityAddTraits(.isHeader)
                    VStack(spacing: AgentFlowSpace.u1) {
                        ForEach(template.integrations) { item in
                            NaraRow(
                                title: item.displayName,
                                trailingText: item.isConnected ? "연결됨" : "미연결",
                                state: item.isConnected ? .done : .normal
                            ) {
                                Image(systemName: item.isConnected ? "checkmark.circle" : "circle")
                                    .foregroundStyle(item.isConnected ? palette.fg2 : palette.fg4)
                            }
                        }
                    }
                }
            }
            .padding(.bottom, AgentFlowSpace.u2)
        }
    }
}
