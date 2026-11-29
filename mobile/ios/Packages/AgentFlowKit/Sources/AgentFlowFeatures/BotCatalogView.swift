import AgentFlowDesignSystem
import AgentFlowDomain
import SwiftUI

/// Read-only Bot Catalog gallery (`BP-5`).
/// Templates can be browsed and inspected on mobile; installing/importing stays desktop-only.
public struct BotCatalogView: View {
    @Environment(\.colorScheme) private var colorScheme
    private let bots: BotsStore
    private let sessionScope: MobileScope?
    private let estopActive: Bool
    private let onDeleteBot: ((String) -> Void)?
    @State private var selectedCategory: String = "all"
    @State private var selectedTemplate: BotTemplateSummary?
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

        ScrollView {
            VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
                InlineNotice(
                    tone: .idle,
                    icon: "desktopcomputer",
                    title: UserFacingCopy.botCatalogDesktopOnlyNotice,
                    detail: "모바일에서는 봇 구성과 필요한 연결을 미리 볼 수 있습니다."
                )
                .accessibilityIdentifier("bot-catalog-desktop-only-banner")

                if let error = bots.state.templatesError {
                    RefusalNoticeBanner(title: "카탈로그를 불러오지 못했습니다", detail: error)
                }

                if let deleteError = bots.state.botDeleteError {
                    RefusalNoticeBanner(title: "봇을 삭제하지 못했습니다", detail: deleteError)
                }

                if !bots.state.bots.isEmpty {
                    let canDelete = MobileBotActionGate.canDeleteBot(scope: sessionScope, estopActive: estopActive) && onDeleteBot != nil
                    SectionHeading(text: "설치된 봇")
                    VStack(spacing: AgentFlowSpace.u2) {
                        ForEach(bots.state.bots) { bot in
                            let isDeleting = bots.state.deletingBotIds.contains(bot.id)
                            HStack(spacing: AgentFlowSpace.u3) {
                                RemoteAvatarView(
                                    url: bot.avatarURL,
                                    seed: bot.slug,
                                    state: bot.state,
                                    size: 32,
                                    groundColor: palette.s1
                                )
                                VStack(alignment: .leading, spacing: 3) {
                                    Text(bot.displayName)
                                        .font(AgentFlowFont.ui.weight(.semibold))
                                        .foregroundStyle(palette.fg)
                                    AgentFlowWrapLayout(spacing: 6) {
                                        KindTag(UserFacingCopy.botRoleLabelKo(bot.role))
                                        if let modeBadge = bot.executionMode.badgeLabelKo {
                                            KindTag(modeBadge)
                                                .accessibilityIdentifier("catalog-bot-exec-mode-\(bot.id)")
                                        }
                                    }
                                }
                                Spacer(minLength: 0)
                                if canDelete {
                                    Button {
                                        pendingDeleteBot = bot
                                    } label: {
                                        Text(isDeleting ? "삭제 중…" : UserFacingCopy.deleteBotLabel)
                                            .font(AgentFlowFont.xxs.weight(.semibold))
                                            .foregroundStyle(palette.failed)
                                            .padding(.horizontal, 10)
                                            .frame(minHeight: 36)
                                            .background(RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous).fill(palette.failed.opacity(0.14)))
                                            .overlay(RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous).strokeBorder(palette.failed.opacity(0.38), lineWidth: 1))
                                    }
                                    .buttonStyle(.plain)
                                    .disabled(isDeleting)
                                    .accessibilityIdentifier("catalog-delete-bot-\(bot.id)")
                                }
                            }
                            .padding(AgentFlowSpace.u3)
                            .agentFlowCard()
                        }
                    }
                }

                ScrollView(.horizontal, showsIndicators: false) {
                    HStack(spacing: AgentFlowSpace.u2) {
                        ForEach(categories) { category in
                            let count = category.id == "all"
                                ? allTemplates.count
                                : allTemplates.filter { $0.galleryCategory == category.id }.count
                            FilterChip(
                                title: category.labelKo,
                                count: count > 0 ? count : nil,
                                isSelected: selectedCategory == category.id
                            ) {
                                selectedCategory = category.id
                            }
                        }
                    }
                }

                if bots.state.templatesLoading && allTemplates.isEmpty {
                    ProgressView()
                        .frame(maxWidth: .infinity)
                        .padding(.vertical, AgentFlowSpace.u6)
                } else if filteredTemplates.isEmpty {
                    EmptyStateCard(
                        title: "표시할 템플릿이 없습니다",
                        detail: "다른 분류를 선택하거나 잠시 후 다시 새로고침해 주세요."
                    )
                } else {
                    ForEach(filteredTemplates) { template in
                        Button {
                            selectedTemplate = template
                        } label: {
                            templateCard(template, palette: palette)
                        }
                        .buttonStyle(TactileCardButtonStyle())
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
        .onAppear {
            if bots.state.templatesCatalog == nil && !bots.state.templatesLoading {
                bots.send(.loadTemplates(botId: nil))
            }
        }
        .sheet(item: $selectedTemplate) { template in
            templateDetailSheet(template, palette: palette)
        }
        .alert(
            UserFacingCopy.deleteBotConfirmTitle,
            isPresented: Binding(
                get: { pendingDeleteBot != nil },
                set: { if !$0 { pendingDeleteBot = nil } }
            ),
            presenting: pendingDeleteBot
        ) { bot in
            Button("삭제", role: .destructive) {
                onDeleteBot?(bot.id)
                pendingDeleteBot = nil
            }
            Button("취소", role: .cancel) {
                pendingDeleteBot = nil
            }
        } message: { bot in
            Text("\(bot.displayName) 봇을 삭제합니다. 이 작업은 되돌릴 수 없습니다.")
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
                VStack(alignment: .leading, spacing: 3) {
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

            AgentFlowWrapLayout(spacing: 7) {
                if let modeBadge = template.executionMode.badgeLabelKo {
                    KindTag(modeBadge)
                }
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
        .padding(13)
        .frame(maxWidth: .infinity, alignment: .leading)
        .agentFlowCard(cornerRadius: AgentFlowRadius.xl, elevation: .lift1)
    }

    private func templateDetailSheet(_ template: BotTemplateSummary, palette: AgentFlowPalette) -> some View {
        NavigationStack {
            ScrollView {
                VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
                    HStack {
                        KindTag(template.categoryLabelKo)
                        if let modeBadge = template.executionMode.badgeLabelKo {
                            KindTag(modeBadge)
                        }
                        Spacer(minLength: 0)
                        KindTag("v\(template.packVersion)")
                    }
                    Text(template.summaryKo)
                        .font(AgentFlowFont.body)
                        .foregroundStyle(palette.fg2)

                    InlineNotice(
                        tone: .idle,
                        icon: "desktopcomputer",
                        title: UserFacingCopy.botCatalogDesktopOnlyNotice,
                        detail: "기본 권한은 매번 확인, 예약 작업은 멈춤 상태로 안전하게 설치됩니다."
                    )

                    if !template.firstStepsKo.isEmpty {
                        SectionHeading(text: "시작 안내")
                        VStack(alignment: .leading, spacing: 6) {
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
                        SectionHeading(text: "포함된 스킬")
                        VStack(alignment: .leading, spacing: 6) {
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
                        SectionHeading(text: "필요한 연결")
                        VStack(spacing: 0) {
                            ForEach(Array(template.integrations.enumerated()), id: \.element.id) { index, item in
                                HStack {
                                    Text(item.displayName)
                                        .font(AgentFlowFont.ui)
                                        .foregroundStyle(palette.fg)
                                    Spacer(minLength: 0)
                                    KindTag(item.isConnected ? "연결됨" : "미연결")
                                }
                                .padding(.horizontal, AgentFlowSpace.u3)
                                .frame(minHeight: 44)
                                if index < template.integrations.count - 1 {
                                    Rectangle().fill(palette.line).frame(height: 1)
                                }
                            }
                        }
                        .agentFlowCard()
                    }
                }
                .padding(.horizontal, AgentFlowSpace.u4)
                .padding(.top, AgentFlowSpace.u4)
                .padding(.bottom, AgentFlowLayout.sheetBottomClearance)
            }
            .screenBackground(palette)
            .navigationTitle(template.titleKo)
            #if os(iOS)
            .navigationBarTitleDisplayMode(.inline)
            #endif
            .toolbar {
                ToolbarItem(placement: .confirmationAction) {
                    Button("닫기") { selectedTemplate = nil }
                }
            }
        }
        .presentationCornerRadius(AgentFlowRadius.xl2)
    }
}
