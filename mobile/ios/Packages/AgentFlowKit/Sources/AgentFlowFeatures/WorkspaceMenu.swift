import AgentFlowDesignSystem
import AgentFlowDomain
import SwiftUI

struct WorkspaceMenuTalk: Identifiable, Equatable {
    static let limit = 5

    let projectId: String
    let projectName: String
    let sessionId: String
    let title: String
    let state: String
    let tone: StatusTone?

    var id: String { sessionId }

    static func talks(
        _ projects: [ProjectSummary],
        notifications: [NotificationItem],
        now: Date = .now,
        calendar: Calendar = .current
    ) -> [WorkspaceMenuTalk] {
        var kinds: [String: ConversationGroup.Kind] = [:]
        for group in ConversationGroup.groups(projects, notifications: notifications) {
            for row in group.rows { kinds[row.id] = group.kind }
        }
        return WorkspaceMatches.recentConversations(projects).prefix(limit).map { conversation in
            let session = conversation.session
            let kind = kinds[session.id]
            return WorkspaceMenuTalk(
                projectId: conversation.project.id,
                projectName: conversation.project.name,
                sessionId: session.id,
                title: session.title,
                state: kind?.label ?? resting(session, now: now, calendar: calendar),
                tone: kind?.tone
            )
        }
    }

    private static func resting(_ session: ProjectSessionSummary, now: Date, calendar: Calendar) -> String {
        if ["오류", "중단"].contains(session.statusLabelKo) { return session.statusLabelKo }
        guard let date = session.updatedAt else { return "" }
        let korean = Locale(identifier: "ko_KR")
        let days = calendar.dateComponents(
            [.day], from: calendar.startOfDay(for: date), to: calendar.startOfDay(for: now)
        ).day ?? 0
        if days <= 0 { return date.formatted(.dateTime.hour().minute().locale(korean)) }
        if days == 1 { return "어제" }
        if days < 7 { return date.formatted(.dateTime.weekday(.wide).locale(korean)) }
        return date.formatted(.dateTime.month().day().locale(korean))
    }
}

struct WorkspaceMenuFeed: Equatable {
    var confirmationCount = 0
    var notifications: [NotificationItem] = []
}

private struct WorkspaceMenuFeedKey: EnvironmentKey {
    static let defaultValue = WorkspaceMenuFeed()
}

extension EnvironmentValues {
    var workspaceMenuFeed: WorkspaceMenuFeed {
        get { self[WorkspaceMenuFeedKey.self] }
        set { self[WorkspaceMenuFeedKey.self] = newValue }
    }
}

@MainActor @Observable
final class WorkspaceMenuPush {
    var isOpen = false

    static func width(in window: CGFloat) -> CGFloat {
        min(AgentFlowLayout.drawerPushMaxWidth, max(0, window - AgentFlowLayout.drawerPushGutter))
    }

    func offset(in window: CGFloat, layout: AgentFlowTabLayout) -> CGFloat {
        isOpen && !layout.destinations.contains(.bots) ? Self.width(in: window) : 0
    }
}

extension View {
    func sideDrawer<Menu: View>(
        isPresented: Binding<Bool>, onDismiss: @escaping () -> Void, @ViewBuilder menu: @escaping () -> Menu
    ) -> some View {
        modifier(SideDrawer(isPresented: isPresented, onDismiss: onDismiss, menu: menu))
    }
}

private struct SideDrawer<Menu: View>: ViewModifier {
    @Binding var isPresented: Bool
    let onDismiss: () -> Void
    @ViewBuilder let menu: () -> Menu
    @Environment(WorkspaceMenuPush.self) private var push: WorkspaceMenuPush?
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @State private var covering = false
    @State private var slid = false

    func body(content: Content) -> some View {
        #if os(iOS)
        content
            .onChange(of: isPresented, initial: true) { _, presented in
                if presented { open() } else { close() }
            }
            .fullScreenCover(isPresented: cover, onDismiss: onDismiss) {
                menu()
                    .offset(x: slid ? 0 : -AgentFlowLayout.drawerMaxWidth)
                    .presentationBackground(.clear)
                    .onAppear { slide(true) }
                    .onDisappear {
                        slid = false
                        push?.isOpen = false
                    }
            }
        #else
        content.sheet(isPresented: $isPresented, onDismiss: onDismiss, content: menu)
        #endif
    }

    private var cover: Binding<Bool> {
        Binding(get: { covering }, set: { shown in
            covering = shown
            if !shown { isPresented = false }
        })
    }

    private func open() {
        if covering { slide(true) } else { setCovering(true) }
    }

    private func close() {
        guard covering else { return }
        if reduceMotion {
            slide(false)
            setCovering(false)
        } else {
            withAnimation(AgentFlowMotion.spring) {
                slid = false
                push?.isOpen = false
            } completion: {
                if !isPresented { setCovering(false) }
            }
        }
    }

    private func slide(_ open: Bool) {
        withAnimation(reduceMotion ? nil : AgentFlowMotion.spring) {
            slid = open
            push?.isOpen = open
        }
    }

    private func setCovering(_ value: Bool) {
        var transaction = Transaction()
        transaction.disablesAnimations = true
        withTransaction(transaction) { covering = value }
    }
}

struct HomeQuickAccessSheet: View {
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.dynamicTypeSize) private var typeSize
    let items: [HomeQuickAccessItem]
    let activeHostLabel: String?
    let onSelect: (HomeQuickAccessAction) -> Void
    let onClose: () -> Void
    var projects: [ProjectSummary] = []
    var onTarget: ((ProjectSummary) -> Void)?
    var installedVersion: String = InstalledAppIdentity.current().version
    var availableUpdateVersion: String?
    var onOpenAppUpdates: (() -> Void)?
    var selectedAccount: String?
    var workspaceAvailable = false
    var talks: [WorkspaceMenuTalk] = []
    var onOpenTalk: ((WorkspaceMenuTalk) -> Void)?
    @State private var query = ""

    @State private var expanded = false

    private var matchingItems: [HomeQuickAccessItem] {
        items.filter { query.isEmpty || $0.title.localizedStandardContains(query) || $0.subtitle.localizedStandardContains(query) }
    }

    private var showsUpdates: Bool {
        onOpenAppUpdates != nil && (query.isEmpty || "앱 업데이트 버전".localizedStandardContains(query))
    }

    private func rows(_ ids: [HomeQuickAccessAction]) -> [HomeQuickAccessItem] {
        ids.compactMap { id in matchingItems.first { $0.id == id } }
    }

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let matches = ProjectDirectory.matches(projects, query: query)
        GeometryReader { bounds in
            let tablet = AgentFlowTabLayout(windowWidth: bounds.size.width).destinations.contains(.bots)
            let width = tablet
                ? min(AgentFlowLayout.drawerMaxWidth, max(0, bounds.size.width - AgentFlowLayout.drawerBackdropWidth))
                : WorkspaceMenuPush.width(in: bounds.size.width)
            ZStack(alignment: .leading) {
                Color.clear
                    .contentShape(Rectangle())
                    .ignoresSafeArea()
                    .onTapGesture(perform: onClose)
                    .accessibilityHidden(true)
                VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                    header
                    ScrollView {
                        VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
                            ForEach(rows(HomeQuickAccessItem.navigation)) { item in
                                entry(item, palette: palette)
                            }
                            ForEach(rows([.recent])) { item in
                                recent(item, palette: palette)
                            }
                            Divider().padding(.vertical, AgentFlowSpace.u2)
                            SectionHeading(text: "작업 도구")
                            LazyVGrid(
                                columns: Array(repeating: GridItem(.flexible(), alignment: .leading), count: typeSize.isAccessibilitySize ? 1 : 2),
                                alignment: .leading,
                                spacing: AgentFlowSpace.u1
                            ) {
                                ForEach(rows(HomeQuickAccessItem.tools)) { item in
                                    entry(item, palette: palette)
                                }
                            }
                            fold(palette: palette)
                            if expanded {
                                ForEach(rows(HomeQuickAccessItem.more)) { item in
                                    entry(item, palette: palette)
                                }
                                WorkspaceSearchField(text: $query, prompt: "메뉴와 프로젝트 검색") {
                                    if matches.count == 1, let match = matches.first { onTarget?(match) }
                                }
                            }
                            if let onOpenAppUpdates, showsUpdates, expanded || availableUpdateVersion != nil {
                                update(onOpenAppUpdates, palette: palette)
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
                    }
                    .scrollDismissesKeyboard(.interactively)
                    if workspaceAvailable {
                        Divider()
                        dock(palette: palette)
                    }
                    Divider()
                    if let settings = items.first(where: { $0.id == .settings }) {
                        entry(settings, palette: palette)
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
                        .accessibilityIdentifier("home-drawer-usage")
                    }
                }
                .font(AgentFlowFont.ui)
                .buttonStyle(.plain)
                .foregroundStyle(palette.fg)
                .padding(.horizontal, AgentFlowSpace.u3)
                .frame(width: width)
                .frame(maxHeight: .infinity)
                .background(
                    palette.drawerSurface.clipShape(UnevenRoundedRectangle(bottomTrailingRadius: tablet ? AgentFlowLayout.drawerRadius : 0, topTrailingRadius: tablet ? AgentFlowLayout.drawerRadius : 0))
                        .shadow(color: AgentFlowLayout.drawerShadow, radius: AgentFlowLayout.drawerShadowRadius, x: AgentFlowLayout.drawerShadowOffsetX)
                        .ignoresSafeArea()
                )
                .accessibilityAction(.escape, onClose)
            }
        }
    }

    private var header: some View {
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
    }

    @ViewBuilder private func recent(_ item: HomeQuickAccessItem, palette: AgentFlowPalette) -> some View {
        HStack {
            SectionHeading(text: item.title)
            Spacer()
            Button { onSelect(item.id) } label: {
                Text("모두 보기")
                    .font(AgentFlowFont.xxs.weight(.semibold))
                    .foregroundStyle(palette.accentTintInk)
                    .frame(minWidth: AgentFlowComponentSize.composerButton, minHeight: AgentFlowComponentSize.composerButton)
                    .contentShape(Rectangle())
            }
            .accessibilityLabel("최근 대화 모두 보기")
            .accessibilityIdentifier("home-drawer-\(item.id.rawValue)")
        }
        ForEach(talks) { talk in
            Button { onOpenTalk?(talk) } label: { talkRow(talk, palette: palette) }
                .accessibilityLabel([talk.title, talk.projectName, talk.state].filter { !$0.isEmpty }.joined(separator: " · "))
                .accessibilityIdentifier("home-drawer-talk-\(talk.id)")
        }
    }

    private func talkRow(_ talk: WorkspaceMenuTalk, palette: AgentFlowPalette) -> some View {
        let layout = typeSize.isAccessibilitySize
            ? AnyLayout(VStackLayout(alignment: .leading, spacing: AgentFlowSpace.u1))
            : AnyLayout(HStackLayout(spacing: AgentFlowSpace.u2))
        return layout {
            VStack(alignment: .leading, spacing: AgentFlowSpace.u0_5) {
                Text(talk.title).lineLimit(2)
                Text(talk.projectName).font(AgentFlowFont.xxs).foregroundStyle(palette.fg3).lineLimit(1)
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            HStack(spacing: AgentFlowSpace.u1) {
                if let tone = talk.tone {
                    Circle()
                        .fill(tone == .needs ? palette.needs : palette.accent)
                        .frame(width: AgentFlowSpace.u2, height: AgentFlowSpace.u2)
                        .accessibilityHidden(true)
                }
                Text(talk.state).font(AgentFlowFont.xxs).foregroundStyle(palette.fg3)
            }
        }
        .frame(minHeight: AgentFlowComponentSize.composerButton)
        .contentShape(Rectangle())
    }

    private func fold(palette: AgentFlowPalette) -> some View {
        Button {
            expanded.toggle()
            if !expanded { query = "" }
        } label: {
            HStack(spacing: AgentFlowSpace.u3) {
                Image(systemName: "ellipsis")
                    .frame(width: AgentFlowComponentSize.iconLg)
                Text("추가 작업")
                Spacer(minLength: 0)
                Image(systemName: expanded ? "chevron.down" : "chevron.right")
                    .foregroundStyle(palette.fg2)
            }
            .frame(minHeight: AgentFlowComponentSize.composerButton)
            .contentShape(Rectangle())
        }
        .accessibilityIdentifier("home-drawer-more")
        .accessibilityValue(expanded ? "펼침" : "접힘")
    }

    private func dock(palette: AgentFlowPalette) -> some View {
        let layout = typeSize.isAccessibilitySize
            ? AnyLayout(VStackLayout(spacing: AgentFlowSpace.u2))
            : AnyLayout(HStackLayout(spacing: AgentFlowSpace.u2))
        return layout {
            Button { onSelect(.search) } label: {
                Label("대화, 파일, 작업 검색", systemImage: "magnifyingglass")
                    .multilineTextAlignment(.leading)
                    .padding(.horizontal, AgentFlowSpace.u2)
                    .frame(maxWidth: .infinity, minHeight: AgentFlowComponentSize.composerButton, alignment: .leading)
                    .foregroundStyle(palette.fg2)
                    .background(palette.s2, in: RoundedRectangle(cornerRadius: AgentFlowRadius.md))
            }
            .accessibilityLabel("전체 검색")
            .accessibilityIdentifier("home-drawer-search")
            .keyboardShortcut("k")
            Button { onSelect(.compose) } label: {
                Label("새 대화", systemImage: "square.and.pencil")
                    .padding(.horizontal, AgentFlowSpace.u3)
                    .frame(minHeight: AgentFlowComponentSize.composerButton)
                    .foregroundStyle(palette.accentTintInk)
                    .background(palette.accentTint, in: RoundedRectangle(cornerRadius: AgentFlowRadius.md))
            }
            .accessibilityIdentifier("home-drawer-compose")
        }
    }

    private func update(_ open: @escaping () -> Void, palette: AgentFlowPalette) -> some View {
        Button(action: open) {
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

    private func entry(_ item: HomeQuickAccessItem, palette: AgentFlowPalette) -> some View {
        Button { onSelect(item.id) } label: {
            HStack(spacing: AgentFlowSpace.u3) {
                Image(systemName: item.systemImage)
                    .frame(width: AgentFlowComponentSize.iconLg)
                Text(item.title)
                    .multilineTextAlignment(.leading)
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
