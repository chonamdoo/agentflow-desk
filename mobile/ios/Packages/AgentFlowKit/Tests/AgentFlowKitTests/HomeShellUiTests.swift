@testable import AgentFlowData
import AgentFlowDesignSystem
import AgentFlowDomain
import Foundation
import SwiftUI
import XCTest
@testable import AgentFlowFeatures

final class HomeShellUiTests: XCTestCase {
    func testHomeRecipientFollowsProjectSelectionAndLostAccessWithoutDroppingDraft() {
        let reducer = OrchestratorReducer()
        let home = OrchestratorState()
        XCTAssertEqual(HomeStartCopy.recipientTitle(home), "받는 곳 · 프로젝트 선택")
        for name in ["atlas-web", "atlas-api", String(repeating: "긴 프로젝트 이름 ", count: 12) + "서울"] {
            let pick = OrchestratorIntent.selectProjectTarget(id: "p", name: name)
            let selected = reducer.reduce(state: home, intent: pick).state
            XCTAssertEqual(HomeStartCopy.recipientTitle(selected), "받는 곳 · " + name)
            let edit = reducer.reduce(state: selected, intent: .updateComposer("초안")).state
            let missing = reducer.reduce(state: edit, intent: .syncAvailableProjects([])).state
            XCTAssertEqual(HomeStartCopy.recipientTitle(missing), "받는 곳 · 다시 선택")
            let clear = reducer.reduce(state: missing, intent: .selectProjectTarget(id: nil, name: nil)).state
            XCTAssertEqual(HomeStartCopy.recipientTitle(clear), HomeStartCopy.recipientTitle(home))
            let restored = reducer.reduce(state: clear, intent: pick).state
            XCTAssertEqual(HomeStartCopy.recipientTitle(restored), "받는 곳 · " + name)
            XCTAssertEqual(restored.composerText, "초안")
        }
    }

    func testBoardFiltersOnlyChangeVisibleCardsForEveryWaitingKindCombination() {
        let kinds = WaitingKind.filterOrder
        let reducer = BoardReducer()
        for mask in 0..<(1 << kinds.count) {
            let cards = kinds.enumerated().compactMap { index, kind -> BoardCard? in
                guard mask & (1 << index) != 0 else { return nil }
                let id = String(index)
                return BoardCard(
                    id: id, title: id, cardState: .needsYou, waitingKind: kind,
                    origin: .afRun(project: "example", run: id), characterSeed: id
                )
            }
            let state = BoardState(cards: cards)
            for filter in state.visibleFilters {
                let selected = reducer.reduce(state: state, intent: .select(filter))
                XCTAssertTrue(selected.effects.isEmpty)
                XCTAssertEqual(selected.state.filter, filter)
                XCTAssertEqual(selected.state.cards, cards)
                XCTAssertEqual(selected.state.titleCount, state.titleCount)
                let visible = selected.state.visibleAttention + selected.state.visibleNotFailure
                let expected = cards.filter { filter == .all || filter == .kind($0.waitingKind) }
                XCTAssertEqual(Set(visible.map(\.id)), Set(expected.map(\.id)))
            }
        }
    }

    private func homeMentionRoster() throws -> BotsState {
        let response = """
        {"bots":[
          {"botId":"qa","slug":"qa-review","displayName":"품질 검토","state":"active"},
          {"botId":"pm","slug":"PM","displayName":"기획자","state":"active"},
          {"botId":"pm2","slug":"planner","displayName":"P M","state":"active"},
          {"botId":"paused","slug":"paused","displayName":"QA Review","state":"paused"},
          {"botId":"unknown","slug":"unknown","displayName":"미확인"},
          {"botId":"stop","slug":"stop","displayName":"중지","state":"estopped"},
          {"botId":"same","slug":"dup","displayName":"중복 1","state":"active"},
          {"botId":"case","slug":"DUP","displayName":"중복 2","state":"active"}
        ]}
        """
        let list = try JSONDecoder().decode(BotsListResponseDTO.self, from: Data(response.utf8))
        return BotsState(bots: list.bots.map { DtoMapper.mapBot($0) })
    }

    func testHomeMentionFiltersByServerStateAndUniqueSlugBeforeSearching() throws {
        var roster = try homeMentionRoster()
        func slugs(_ text: String) -> [String] {
            HomeComposerStateHelper.botMentions(
                OrchestratorState(composerText: text), roster: roster, canSubmit: true
            ).map(\.slug)
        }
        XCTAssertEqual(slugs("@"), ["qa-review", "planner"])
        XCTAssertEqual(slugs("@기획자"), [])
        XCTAssertEqual(slugs("@품질검"), ["qa-review"])
        XCTAssertEqual(slugs("@QA"), ["qa-review"])
        for text in ["me@qa", "@planner 확인 @qa", "/pm 팀 @qa", "/project @qa", "확인 @qa "] {
            XCTAssertEqual(slugs(text), [], text)
        }
        roster.errorMessage = "연결 오류"
        XCTAssertEqual(slugs("@"), [])
    }

    func testHomeMentionFollowsSessionBoundariesAndPreservesPrefix() throws {
        let roster = try homeMentionRoster()
        func candidates(_ text: String) -> [RoomMentionParser.MentionCandidate] {
            HomeComposerStateHelper.botMentions(OrchestratorState(composerText: text), roster: roster, canSubmit: true)
        }
        for prefix in ["(@planner) ", "「@planner」 ", "`설명 ", "```\n함수\n", "https://test.invalid/("] {
            XCTAssertTrue(candidates(prefix + "@qa").isEmpty, prefix)
        }
        for prefix in ["\n", "「", "(", "> ", "`@planner` ", "연락 me@example.com\n", "```\n`\n```\n"] {
            let text = prefix + "@qa"
            let candidate = try XCTUnwrap(candidates(text).first, prefix)
            XCTAssertEqual(HomeComposerStateHelper.mentionDraft(candidate, in: text), prefix + "@qa-review ")
        }
    }

    @MainActor
    func testComposerCandidatePanelBoundsInBothThemes() throws {
        for scheme in [ColorScheme.dark, .light] {
            for count in [1, 8] {
                let items = (0..<count).map { index in
                    ComposerCandidate(id: "\(index)", prefix: "@", title: "검토 담당", detail: "@qa-review-\(index)") {}
                }
                for title in [nil, UserFacingCopy.botsTitle] {
                    let view = ComposerCandidateList(title: title, items: items).frame(width: 288).environment(\.colorScheme, scheme)
                    let image = try XCTUnwrap(ImageRenderer(content: view).cgImage)
                    let rows = min(count, 3) * Int(AgentFlowComponentSize.controlLg)
                    let header = title == nil ? 0 : Int(AgentFlowComponentSize.controlSm)
                    XCTAssertEqual(image.width, 288)
                    XCTAssertEqual(image.height, rows + header)
                }
                XCTAssertGreaterThanOrEqual(AgentFlowComponentSize.controlLg, 44)
            }
        }
    }

    func testLateBotRepliesRequireTheSameConnection() throws {
        let url = try XCTUnwrap(URL(string: "https://desk.invalid"))
        let profile = RemoteHostProfile(id: "one", label: "데스크", baseURL: url, environmentId: "a")
        let pending = BotConnectionScope(profile: profile, generation: 1)
        XCTAssertEqual(pending, BotConnectionScope(profile: profile, generation: 1))
        XCTAssertNotEqual(pending, BotConnectionScope(profile: profile, generation: 2))
        XCTAssertNotEqual(pending, BotConnectionScope(profile: nil, generation: 1))
        for other in [
            RemoteHostProfile(id: "two", label: "데스크", baseURL: url, environmentId: "a"),
            RemoteHostProfile(id: "one", label: "데스크", baseURL: url, environmentId: "b"),
            RemoteHostProfile(id: "one", label: "데스크", baseURL: url.appendingPathComponent("other"), environmentId: "a")
        ] {
            XCTAssertNotEqual(pending, BotConnectionScope(profile: other, generation: 1))
        }
    }

    func testHomeMentionRechecksIdentityBeforeSendAcrossDraftEditsAndProjectChanges() throws {
        let reducer = OrchestratorReducer()
        let roster = try homeMentionRoster()
        let home = OrchestratorState(composerText: "@qa")
        let candidate = try XCTUnwrap(HomeComposerStateHelper.botMentions(home, roster: roster, canSubmit: true).first)
        let draft = reducer.reduce(state: home, intent: .updateComposer("@qa-review ", pickedBot: candidate)).state
        let replacement = RoomMentionParser.MentionCandidate(botId: "replaced", slug: candidate.slug, displayName: candidate.displayName)
        let replaced = reducer.reduce(state: draft, intent: .updateComposer(draft.composerText, pickedBot: replacement)).state
        for suffix in [", 확인", "에게 확인", "님께", "\n기록", "。"] {
            let edited = reducer.reduce(state: replaced, intent: .updateComposer("@qa-review" + suffix)).state
            XCTAssertTrue(HomeComposerStateHelper.pickedBotUnavailable(edited, roster: roster, hostMode: nil))
        }
        XCTAssertFalse(HomeComposerStateHelper.pickedBotUnavailable(draft, roster: roster, hostMode: nil))
        XCTAssertTrue(HomeComposerStateHelper.pickedBotUnavailable(draft, roster: nil, hostMode: nil))
        XCTAssertTrue(HomeComposerStateHelper.pickedBotUnavailable(draft, roster: roster, hostMode: .quarantine))
        let project = reducer.reduce(state: replaced, intent: .selectProjectTarget(id: "p", name: "팀")).state
        XCTAssertFalse(HomeComposerStateHelper.pickedBotUnavailable(project, roster: roster, hostMode: nil))
        let back = reducer.reduce(state: project, intent: .selectProjectTarget(id: nil, name: nil)).state
        XCTAssertTrue(HomeComposerStateHelper.pickedBotUnavailable(back, roster: roster, hostMode: nil))
        XCTAssertNil(reducer.reduce(state: back, intent: .updateComposer("초안")).state.pickedHomeBot)
        XCTAssertNil(reducer.reduce(state: back, intent: .resetForConnectionChange).state.pickedHomeBot)
    }

    func testEditingToALongerSlugDropsTheStalePickedBot() throws {
        let reducer = OrchestratorReducer()
        let roster = try homeMentionRoster()
        let gone = RoomMentionParser.MentionCandidate(botId: "gone", slug: "qa", displayName: "QA")
        let picked = reducer.reduce(state: OrchestratorState(), intent: .updateComposer("@qa ", pickedBot: gone)).state
        XCTAssertTrue(HomeComposerStateHelper.pickedBotUnavailable(picked, roster: roster, hostMode: nil))
        for kept in ["@qa에게 확인", "(@QA) 확인", "@qa. 확인", "확인 @qa"] {
            let edited = reducer.reduce(state: picked, intent: .updateComposer(kept)).state
            XCTAssertEqual(edited.pickedHomeBot, gone, kept)
            XCTAssertTrue(HomeComposerStateHelper.pickedBotUnavailable(edited, roster: roster, hostMode: nil), kept)
        }
        for replaced in ["@qa-review 확인", "@qa_x", "@qab", "메일 a@qa"] {
            let edited = reducer.reduce(state: picked, intent: .updateComposer(replaced)).state
            XCTAssertNil(edited.pickedHomeBot, replaced)
            XCTAssertFalse(HomeComposerStateHelper.pickedBotUnavailable(edited, roster: roster, hostMode: nil), replaced)
        }
    }

    func testHomeMentionOnlyUpdatesDraftUntilExplicitSendAndPreservesProject() throws {
        let reducer = OrchestratorReducer()
        let roster = try homeMentionRoster()
        let home = OrchestratorState(composerText: "확인해 줘 @품질")
        XCTAssertTrue(HomeComposerStateHelper.botMentions(home, roster: roster, canSubmit: false).isEmpty)
        let candidate = try XCTUnwrap(HomeComposerStateHelper.botMentions(home, roster: roster, canSubmit: true).first)
        let text = HomeComposerStateHelper.mentionDraft(candidate, in: home.composerText)
        let draft = reducer.reduce(state: home, intent: .updateComposer(text, pickedBot: candidate))
        XCTAssertTrue(draft.effects.isEmpty)
        XCTAssertEqual(draft.state.composerText, "확인해 줘 @qa-review ")
        XCTAssertEqual(reducer.reduce(state: draft.state, intent: .submitPrompt).effects,
                       [.sendPrompt(text: "확인해 줘 @qa-review", attachments: [], model: nil, sendToken: 1)])
        let project = reducer.reduce(state: home, intent: .selectProjectTarget(id: "p1", name: "팀")).state
        let targeted = reducer.reduce(state: project, intent: .updateComposer("@qa")).state
        XCTAssertTrue(HomeComposerStateHelper.botMentions(targeted, roster: roster, canSubmit: true).isEmpty)
        XCTAssertEqual(reducer.reduce(state: targeted, intent: .submitPrompt).effects, [
            .sendHomeProjectRequest(input: HomeProjectRequestInput(content: "@qa", targetProjectId: "p1"),
                                    rawInput: "@qa", fallbackTargetName: "팀", sendToken: 1)
        ])
    }

    func testHomeTargetShowsOnlySelectedProjectOrReselectionAndPreservesMentionDraft() {
        let reducer = OrchestratorReducer()
        let text = "@qa-review 이번 변경을 확인해 줘"
        let home = reducer.reduce(state: OrchestratorState(), intent: .updateComposer(text)).state
        XCTAssertNil(HomeComposerStateHelper.targetTitle(home))
        let selected = reducer.reduce(state: home, intent: .selectProjectTarget(id: "p1", name: "여름도서관")).state
        XCTAssertEqual(HomeComposerStateHelper.targetTitle(selected), "여름도서관")
        let draft = reducer.reduce(state: selected, intent: .updateComposer("프로젝트 초안")).state
        let missing = reducer.reduce(state: draft, intent: .syncAvailableProjects([])).state
        XCTAssertEqual(HomeComposerStateHelper.targetTitle(missing), "받는 곳 다시 선택")
        let restored = reducer.reduce(state: missing, intent: .selectProjectTarget(id: nil, name: nil)).state
        XCTAssertNil(HomeComposerStateHelper.targetTitle(restored))
        XCTAssertEqual(restored.composerText, text)
        XCTAssertEqual(
            reducer.reduce(state: restored, intent: .submitPrompt).effects,
            [.sendPrompt(text: text, attachments: [], model: nil, sendToken: 1)]
        )
    }

    func testHomeGreetingCoversAllHoursInKorean() throws {
        var calendar = Calendar(identifier: .gregorian)
        calendar.timeZone = try XCTUnwrap(TimeZone(secondsFromGMT: 0))

        func date(hour: Int) throws -> Date {
            try XCTUnwrap(
                calendar.date(from: DateComponents(year: 2026, month: 11, day: 29, hour: hour, minute: 15))
            )
        }

        XCTAssertEqual(HomeGreeting.greeting(for: try date(hour: 0), calendar: calendar), "즐거운 저녁이에요")
        XCTAssertEqual(HomeGreeting.greeting(for: try date(hour: 4), calendar: calendar), "즐거운 저녁이에요")
        XCTAssertEqual(HomeGreeting.greeting(for: try date(hour: 5), calendar: calendar), "좋은 아침이에요")
        XCTAssertEqual(HomeGreeting.greeting(for: try date(hour: 11), calendar: calendar), "좋은 아침이에요")
        XCTAssertEqual(HomeGreeting.greeting(for: try date(hour: 12), calendar: calendar), "좋은 오후예요")
        XCTAssertEqual(HomeGreeting.greeting(for: try date(hour: 17), calendar: calendar), "좋은 오후예요")
        XCTAssertEqual(HomeGreeting.greeting(for: try date(hour: 18), calendar: calendar), "즐거운 저녁이에요")
        XCTAssertEqual(HomeGreeting.greeting(for: try date(hour: 23), calendar: calendar), "즐거운 저녁이에요")
    }

    func testConnectionPillStatesAndIdleBannerVisibility() {
        let unpairedTop = HomeConnectionPillState.resolve(isConnected: false, pendingConfirmations: 4)
        XCTAssertEqual(unpairedTop.title, "기기 연결")
        XCTAssertEqual(unpairedTop.action, .pair)
        XCTAssertEqual(unpairedTop.tone, .idle)

        let connectedCalmTop = HomeConnectionPillState.resolve(isConnected: true, pendingConfirmations: 0)
        XCTAssertEqual(connectedCalmTop.title, "Nara 연결됨")
        XCTAssertEqual(connectedCalmTop.action, .openSettings)
        XCTAssertEqual(connectedCalmTop.tone, .done)

        let connectedNeedsTop = HomeConnectionPillState.resolve(isConnected: true, pendingConfirmations: 3)
        XCTAssertEqual(connectedNeedsTop.title, "확인 3")
        XCTAssertEqual(connectedNeedsTop.action, .openConfirmations)
        XCTAssertEqual(connectedNeedsTop.tone, .needs)

        XCTAssertNil(HomeConnectionPillState.resolveIdleBanner(isConnected: true, pendingConfirmations: 0))
        XCTAssertEqual(
            HomeConnectionPillState.resolveIdleBanner(isConnected: true, pendingConfirmations: 2)?.title,
            "확인 필요 2건"
        )
        XCTAssertEqual(
            HomeConnectionPillState.resolveIdleBanner(isConnected: false, pendingConfirmations: 0)?.action,
            .pair
        )
    }

    func testComposerStateHelperAndQuickActions() {
        XCTAssertEqual(HomeComposerStateHelper.placeholder, "메시지나 작업을 입력하세요")
        XCTAssertFalse(HomeComposerStateHelper.canSend(text: "", isConnected: true, isSending: false))
        XCTAssertFalse(HomeComposerStateHelper.canSend(text: "   \n\t ", isConnected: true, isSending: false))
        XCTAssertFalse(HomeComposerStateHelper.canSend(text: "작업 상태 확인", isConnected: true, isSending: true))
        XCTAssertFalse(HomeComposerStateHelper.canSend(text: "작업 상태 확인", isConnected: false, isSending: false))
        XCTAssertTrue(HomeComposerStateHelper.canSend(text: "  작업 상태 확인  ", isConnected: true, isSending: false))
        XCTAssertEqual(HomeComposerStateHelper.trimmedPrompt("  안녕  \n"), "안녕")

        let connectedActions = HomeComposerStateHelper.quickActions(isConnected: true)
        XCTAssertEqual(connectedActions.prefix(2).map(\.destination), [.openBots, .chooseProject])
        XCTAssertTrue(connectedActions.contains { $0.destination == .openConfirmations })
        XCTAssertTrue(connectedActions.contains { $0.destination == .openProjects })

        let disconnectedActions = HomeComposerStateHelper.quickActions(isConnected: false)
        XCTAssertEqual(disconnectedActions.map(\.destination), [.openPair, .openProjects])
    }

    func testQuickAccessItemsCoverAllDestinationsAndBadges() {
        let items = HomeQuickAccessItem.items(
            unreadCount: 5,
            qaPendingCount: 2,
            estopActive: true,
            activeHostLabel: "Mac Studio"
        )
        let navigation = items.filter { HomeQuickAccessItem.navigation.contains($0.id) }
        let tools = items.filter { HomeQuickAccessItem.tools.contains($0.id) }
        XCTAssertEqual(navigation.map(\.title), ["최근 대화", "프로젝트", "내 봇과 그룹", "확인함"])
        XCTAssertEqual(tools.map(\.title), ["작업 흐름", "일정", "연결 · 채널", "Diff · PR", "운영 점검", "새 작업"])
        XCTAssertEqual(Set(items.map(\.id)).count, items.count)
        XCTAssertEqual(Set(items.map(\.id)), Set(HomeQuickAccessAction.allCases).subtracting([.compose, .search]))

        let qa = items.first { $0.id == .qa }
        XCTAssertEqual(qa?.title, "모바일 QA")
        XCTAssertEqual(qa?.badgeText, "2")
        XCTAssertEqual(qa?.badgeTone, .needs)

        let notifications = items.first { $0.id == .notifications }
        XCTAssertEqual(notifications?.badgeText, "5")
        XCTAssertEqual(notifications?.badgeTone, .running)

        let halt = items.first { $0.id == .halt }
        XCTAssertEqual(halt?.title, UserFacingCopy.globalHaltLabel)
        XCTAssertEqual(halt?.badgeText, "멈춤 중")
        XCTAssertEqual(halt?.badgeTone, .failed)

        let pair = items.first { $0.id == .pair }
        XCTAssertTrue(pair?.subtitle.contains("Mac Studio") == true)

        let calmItems = HomeQuickAccessItem.items(
            unreadCount: 0,
            qaPendingCount: 0,
            estopActive: false,
            activeHostLabel: nil
        )
        XCTAssertNil(calmItems.first { $0.id == .qa }?.badgeText)
        XCTAssertNil(calmItems.first { $0.id == .notifications }?.badgeText)
        XCTAssertNil(calmItems.first { $0.id == .halt }?.badgeText)
    }

    @MainActor
    func testOnlyActiveTabRootShowsTabsAndKeyboardHidesThem() {
        let layout = AgentFlowTabLayout(isTablet: true, width: 600)
        let routes: [AppRoute] = [
            .schedules, .settings, .workflowSettings, .connectionSettings, .notifications,
            .usage, .healthStudio, .botCatalog, .approval(approvalId: "a"), .qaList,
            .botThread(botId: "b", botName: "봇", runId: nil), .roomDetail(roomId: "r", roomName: "방"),
            .projectSession(projectId: "p", sessionId: "s", projectName: "프로젝트", initialTitle: "작업")
        ]
        for tab in AppTab.allCases {
            let router = AppRouter()
            router.selectedTab = tab == .home ? .projects : .home
            router.push(.notifications)
            router.selectedTab = tab
            XCTAssertEqual(router.shellVisibility(layout: layout, keyboardVisible: false), .tabs)
            XCTAssertEqual(router.shellVisibility(layout: layout, keyboardVisible: true), .hidden)
            for route in routes {
                router.push(route)
                XCTAssertEqual(router.shellVisibility(layout: layout, keyboardVisible: false), .hidden, "\(tab) / \(route)")
                router.push(.appUpdates)
                router.pop()
                XCTAssertEqual(router.shellVisibility(layout: layout, keyboardVisible: false), .hidden)
                router.pop()
                XCTAssertEqual(router.shellVisibility(layout: layout, keyboardVisible: false), .tabs)
                XCTAssertEqual(router.selectedTab, tab)
            }
        }
    }

    @MainActor
    func testFirstDelayedDismissDoesNotCloseAReopenedDestination() {
        for tab in [AppTab.bots, .home, .projects, .confirmations] {
            for route in [AppRoute.appUpdates, .hostModeResume] {
                let router = AppRouter()
                router.selectedTab = tab
                router.push(route)
                let previous = router.dismissal(for: route)
                router.pop()
                router.push(route)
                let current = router.dismissal(for: route)
                previous()
                XCTAssertEqual(router.shellDepth, .task)
                XCTAssertEqual(router.selectedTab, tab)
                current()
                XCTAssertEqual(router.shellDepth, tab == .bots ? .botDirectory : .root)
            }
        }
    }

    @MainActor
    func testNativeBackReopeningAndOtherTabChangesKeepCurrentDismissal() {
        let router = AppRouter()
        router.selectedTab = .bots
        router.botsPath = [.settings, .appUpdates]
        let previous = router.dismissal(for: .appUpdates)
        router.botsPath.removeLast()
        router.botsPath.append(.appUpdates)
        previous()
        XCTAssertEqual(router.botsPath, [.settings, .appUpdates])
        let current = router.dismissal(for: .appUpdates)
        router.homePath = [.usage]
        router.botsPath = [.settings, .appUpdates]
        current()
        XCTAssertEqual(router.botsPath, [.settings])
    }

    @MainActor
    func testDelayedDismissalCannotLeaveBotsOrCloseAnotherScreen() {
        for route in [AppRoute.hostModeResume, .appUpdates] {
            let router = AppRouter()
            router.selectedTab = .bots
            router.push(route)
            let dismiss = router.dismissal(for: route)
            router.leaveCompactBots()
            XCTAssertEqual(router.botsPath, [route])
            dismiss()
            dismiss()
            router.pop()
            XCTAssertEqual(router.selectedTab, .bots)
            XCTAssertTrue(router.botsPath.isEmpty)
            router.push(route)
            dismiss()
            XCTAssertEqual(router.botsPath, [route])
            let delayed = router.dismissal(for: route)
            router.pop()
            router.push(.usage)
            delayed()
            XCTAssertEqual(router.botsPath, [.usage])
            router.pop()
            router.push(route)
            let changedTab = router.dismissal(for: route)
            router.selectedTab = .home
            router.push(route)
            changedTab()
            XCTAssertEqual(router.homePath, [route])
        }
    }

    @MainActor
    func testCompactBotsReturnToPresentingPathAfterChatAndResize() {
        let tablet = AgentFlowTabLayout(isTablet: true, width: 600)
        let compact = AgentFlowTabLayout(isTablet: true, width: 599)
        let landscape = AgentFlowTabLayout(isTablet: false, width: 844)
        for origin in AgentFlowTabLayout.phone.destinations {
            let router = AppRouter()
            router.selectedTab = origin
            router.push(.settings)
            router.selectedTab = .bots
            router.selectedTab = .bots
            XCTAssertEqual(router.shellVisibility(layout: tablet, keyboardVisible: false), .tabs)
            router.push(.botThread(botId: "b", botName: "봇", runId: nil))
            XCTAssertEqual(router.shellVisibility(layout: compact, keyboardVisible: false), .hidden)
            router.pop()
            for layout in [compact, landscape, .phone] {
                XCTAssertEqual(router.shellVisibility(layout: layout, keyboardVisible: false), .botsBack)
                XCTAssertEqual(router.shellVisibility(layout: layout, keyboardVisible: true), .botsBack)
            }
            router.leaveCompactBots()
            XCTAssertEqual(router.selectedTab, origin)
            XCTAssertTrue(router.isShowingSettings)
            XCTAssertEqual(router.shellVisibility(layout: .phone, keyboardVisible: false), .hidden)
            router.closeSettings()
            XCTAssertEqual(router.shellVisibility(layout: .phone, keyboardVisible: false), .tabs)
        }
    }

    @MainActor
    func testSessionCreationReplacesOnlyVisibleFormAndCancelReturnsToOrigin() {
        let form = AppRoute.newProjectSession(projectId: "p", projectName: "프로젝트")
        let chat = AppRoute.projectSession(projectId: "p", sessionId: "s", projectName: "프로젝트", initialTitle: "작업")
        for tab in [AppTab.home, .projects] {
            let router = AppRouter()
            router.selectedTab = tab
            router.push(form)
            XCTAssertEqual(router.shellVisibility(layout: .phone, keyboardVisible: false), .hidden)
            router.pop()
            router.replace(form, with: chat)
            XCTAssertEqual(router.shellVisibility(layout: .phone, keyboardVisible: false), .tabs)
            router.push(form)
            router.replace(form, with: chat)
            XCTAssertEqual(router.homePath, tab == .home ? [chat] : [])
            XCTAssertEqual(router.projectsPath, tab == .projects ? [chat] : [])
            router.pop()
            XCTAssertEqual(router.selectedTab, tab)
            XCTAssertEqual(router.shellVisibility(layout: .phone, keyboardVisible: false), .tabs)
        }
    }

    @MainActor
    func testSingleProjectHidesTabsOnPhoneAndTabletAndSurvivesNestedBack() {
        let router = AppRouter()
        router.selectedTab = .projects
        let tablet = AgentFlowTabLayout(isTablet: true, width: 719)
        for layout in [AgentFlowTabLayout.phone, AgentFlowTabLayout(isTablet: false, width: 844), tablet] {
            XCTAssertNil(layout.projectListWidth)
            XCTAssertEqual(router.shellDepth, .root)
            XCTAssertEqual(router.shellVisibility(layout: layout, keyboardVisible: false), .tabs)
            router.projectDetailId = "one"
            XCTAssertEqual(router.shellDepth, .projectDetail)
            XCTAssertEqual(router.shellVisibility(layout: layout, keyboardVisible: false), .hidden)
            router.push(.newProjectSession(projectId: "one", projectName: "프로젝트"))
            XCTAssertEqual(router.shellDepth, .task)
            router.pop()
            XCTAssertEqual(router.projectDetailId, "one")
            XCTAssertEqual(router.shellDepth, .projectDetail)
            router.projectDetailId = "two"
            XCTAssertTrue(router.projectsPath.isEmpty)
            router.projectDetailId = nil
            XCTAssertEqual(router.shellVisibility(layout: layout, keyboardVisible: true), .hidden)
            XCTAssertEqual(router.shellVisibility(layout: layout, keyboardVisible: false), .tabs)
        }
    }

    @MainActor
    func testFloatingWindowReservesOnlyMissingControlSpace() {
        let screen = CGSize(width: 820, height: 1180)
        let window = CGSize(width: 648, height: 980)
        XCTAssertEqual(AgentFlowLayout.windowControlsInset(window: screen, screen: screen, top: 0), 0)
        XCTAssertEqual(AgentFlowLayout.windowControlsInset(window: window, screen: screen, top: 0), AgentFlowLayout.controlMinHeight)
        XCTAssertEqual(AgentFlowLayout.windowControlsInset(window: window, screen: screen, top: 16), AgentFlowLayout.controlMinHeight - 16)
        XCTAssertEqual(AgentFlowLayout.windowControlsInset(window: window, screen: screen, top: 56), 0)
    }

    @MainActor
    func testProjectSplitUsesAvailableTabletWidthAndKeepsSelectionThroughResize() {
        let router = AppRouter()
        router.selectedTab = .projects
        router.projectDetailId = "one"
        for width: CGFloat in [600, 719, 720, 1024, 719, 600, 720] {
            let layout = AgentFlowTabLayout(isTablet: true, width: width)
            XCTAssertEqual(layout.destinations.count, 4)
            XCTAssertEqual(layout.projectListWidth, width >= 720 ? 320 : nil)
            XCTAssertEqual(router.shellVisibility(layout: layout, keyboardVisible: false), width >= 720 ? .tabs : .hidden)
            XCTAssertEqual(router.shellVisibility(layout: layout, keyboardVisible: true), .hidden)
            router.push(.newProjectSession(projectId: "one", projectName: "프로젝트"))
            XCTAssertEqual(router.shellVisibility(layout: layout, keyboardVisible: false), .hidden)
            router.pop()
            XCTAssertEqual(router.projectDetailId, "one")
        }
        router.selectedTab = .home
        router.push(.projectWork(projectId: "two"))
        XCTAssertEqual(router.shellVisibility(layout: .init(isTablet: true, width: 1024), keyboardVisible: false), .hidden)
    }

    @MainActor
    func testHomeWorkSwitchReplacesSelectionAndBackReturnsToHomeInOneStep() {
        let router = AppRouter()
        router.push(.projectWork(projectId: "one"))
        router.changeWorkProject(from: "one", to: "two")
        XCTAssertEqual(router.homePath, [.projectWork(projectId: "two")])
        XCTAssertEqual(router.shellDepth, .task)
        XCTAssertEqual(router.shellVisibility(layout: .phone, keyboardVisible: false), .hidden)
        router.push(.runEvidence(cardId: "entry"))
        router.changeWorkProject(from: "two", to: nil)
        XCTAssertEqual(router.homePath.last, .runEvidence(cardId: "entry"))
        router.pop()
        router.changeWorkProject(from: "one", to: nil)
        XCTAssertEqual(router.homePath, [.projectWork(projectId: "two")])
        router.changeWorkProject(from: "two", to: nil)
        XCTAssertEqual(router.selectedTab, .home)
        XCTAssertTrue(router.homePath.isEmpty)
        XCTAssertTrue(router.projectsPath.isEmpty)
        XCTAssertEqual(router.shellVisibility(layout: .phone, keyboardVisible: false), .tabs)
    }

    @MainActor
    func testRemovingProjectWorkKeepsGlobalSearchSessionFromAnotherProject() {
        let router = AppRouter()
        let work = AppRoute.projectWork(projectId: "a")
        let a = AppRoute.projectSession(projectId: "a", sessionId: "a-one", projectName: "동일", initialTitle: "대화")
        let b = AppRoute.projectSession(projectId: "b", sessionId: "b-one", projectName: "동일", initialTitle: "대화")
        router.homePath = [work, b]
        router.reconcileProjects(["b"])
        XCTAssertEqual(router.homePath, [b])
        XCTAssertEqual(router.shellDepth, .task)
        router.pop()
        XCTAssertEqual(router.shellDepth, .root)
        router.homePath = [work, a]
        router.reconcileProjects(["b"])
        XCTAssertTrue(router.homePath.isEmpty)
        router.homePath = [work, b]
        router.reconcileProjects(["a"])
        XCTAssertEqual(router.homePath, [work])
        router.homePath = [work, .newProjectSession(projectId: "a", projectName: "동일"), b, .settings]
        router.projectsPath = [a, .runEvidence(cardId: "deleted"), b]
        router.reconcileProjects(["b"])
        XCTAssertEqual(router.homePath, [b, .settings])
        XCTAssertEqual(router.projectsPath, [b])
        router.reconcileProjects([])
        XCTAssertTrue(router.homePath.isEmpty)
        XCTAssertTrue(router.projectsPath.isEmpty)
    }

    @MainActor
    func testProjectRemovalAndConnectionChangeClearObsoleteSelections() {
        let router = AppRouter()
        router.projectDetailId = "first"
        router.homePath = [.projectWork(projectId: "second"), .runEvidence(cardId: "child")]
        router.confirmationsPath = [.settings]
        router.reconcileProjects(["second"])
        XCTAssertNil(router.projectDetailId)
        XCTAssertEqual(router.homePath.count, 2)
        router.reconcileProjects([])
        XCTAssertTrue(router.homePath.isEmpty)
        XCTAssertEqual(router.confirmationsPath, [.settings])
    }

    @MainActor
    func testHomeShellViewsConstructCleanly() {
        let boardStore = BoardStore(initialState: BoardState(), reducer: BoardReducer()) { _, _ in }
        let orchestratorStore = OrchestratorStore(
            initialState: OrchestratorState(
                messages: [
                    OrchestratorMessage(id: "u1", role: .user, text: "오늘 작업 요약해 줘", timestamp: Date()),
                    OrchestratorMessage(id: "a1", role: .orchestrator, text: "진행 중인 작업은 1건입니다.", timestamp: Date())
                ]
            ),
            reducer: OrchestratorReducer()
        ) { _, _ in }
        let connectionStore = ConnectionStore(initialState: ConnectionState(), reducer: ConnectionReducer()) { _, _ in }

        let briefingView = BriefingView(
            board: boardStore,
            orchestrator: orchestratorStore,
            connection: connectionStore,
            unreadCount: 2,
            qaPendingCount: 1,
            estopActive: false
        )
        let tabBar = AgentFlowTabBar(selection: .home, confirmationsBadgeCount: 12) { _ in }
        let tabReference = TabNavigationReferenceView()
        let quickAccess = HomeQuickAccessSheet(
            items: HomeQuickAccessItem.items(
                unreadCount: 1,
                qaPendingCount: 2,
                estopActive: false,
                activeHostLabel: "Desk"
            ),
            activeHostLabel: "Desk",
            onSelect: { _ in },
            onClose: {}
        )
        let topChrome = HomeTopChrome(
            pillState: .resolve(isConnected: true, pendingConfirmations: 2),
            hasAttentionDot: true,
            estopActive: false,
            onOpenDrawer: {},
            onTapPill: {}
        )
        let idleHero = HomeIdleHero(
            greeting: "좋은 아침이에요",
            idlePill: .resolveIdleBanner(isConnected: false, pendingConfirmations: 0),
            onTapPill: { _ in }
        )
        let userBubble = HomeUserBubble(text: "안녕")
        let assistantProse = HomeAssistantProse(text: "안녕하세요")

        XCTAssertNotNil(briefingView.body)
        XCTAssertNotNil(tabBar.body)
        XCTAssertNotNil(tabReference.body)
        XCTAssertNotNil(quickAccess.body)
        XCTAssertNotNil(topChrome.body)
        XCTAssertNotNil(idleHero.body)
        XCTAssertNotNil(userBubble.body)
        XCTAssertNotNil(assistantProse.body)
    }

    func testOrchestratorReducerLoadsRealSessionReconcilesPendingAndNeverFakesReply() {
        let reducer = OrchestratorReducer()
        let initial = reducer.reduce(state: OrchestratorState(), intent: .load)
        XCTAssertTrue(initial.state.isFetching)
        XCTAssertTrue(initial.state.isLoading)
        XCTAssertEqual(initial.effects, [.fetchSession(knownSessionId: nil, resolveSession: true, generation: 1)])

        let idleSession = ProjectSessionSummary(
            id: "orch-1",
            projectId: "",
            title: "홈 대화",
            status: "idle",
            role: "orchestrator",
            provider: "claude",
            model: "claude-sonnet"
        )
        let loaded = reducer.reduce(
            state: initial.state,
            intent: .sessionLoaded(ProjectSessionDetail(session: idleSession, messages: []), generation: 1)
        )
        XCTAssertEqual(loaded.state.sessionId, "orch-1")
        XCTAssertEqual(loaded.state.currentModel, "claude-sonnet")
        XCTAssertFalse(loaded.state.showsThinkingIndicator)
        XCTAssertTrue(loaded.state.messages.isEmpty)

        let model = ComposerModel(accountId: "acc-1", provider: "codex", model: "gpt-5", label: "GPT-5")
        let selected = reducer.reduce(state: loaded.state, intent: .selectModel(model))
        XCTAssertEqual(selected.state.selectedModel, model)

        let drafted = reducer.reduce(state: selected.state, intent: .updateComposer("  오늘 진행 상황 알려 줘  "))
        let submitted = reducer.reduce(state: drafted.state, intent: .submitPrompt)
        XCTAssertEqual(submitted.state.composerText, "")
        XCTAssertTrue(submitted.state.isSending)
        XCTAssertTrue(submitted.state.showsThinkingIndicator)
        XCTAssertEqual(submitted.state.messages.map(\.text), ["오늘 진행 상황 알려 줘"])
        XCTAssertEqual(submitted.effects, [.sendPrompt(text: "오늘 진행 상황 알려 줘", model: model, sendToken: 1)])

        let accepted = reducer.reduce(
            state: submitted.state,
            intent: .promptAccepted(sessionId: "orch-1", status: "running", sentText: "오늘 진행 상황 알려 줘", sendToken: 1)
        )
        XCTAssertFalse(accepted.state.isSending)
        XCTAssertTrue(accepted.state.isAwaitingReply)
        XCTAssertTrue(accepted.state.showsThinkingIndicator)
        XCTAssertEqual(accepted.state.messages.map(\.text), ["오늘 진행 상황 알려 줘"])
        XCTAssertFalse(accepted.state.messages.contains { $0.text.contains("접수했습니다") })
        XCTAssertEqual(accepted.effects, [.fetchSession(knownSessionId: "orch-1", resolveSession: false, generation: 2)])

        let runningWithUser = ProjectSessionDetail(
            session: ProjectSessionSummary(id: "orch-1", projectId: "", title: "홈 대화", status: "running", model: "gpt-5"),
            messages: [ProjectSessionMessage(id: "m-u1", role: .user, content: "오늘 진행 상황 알려 줘")]
        )
        let runningLoaded = reducer.reduce(
            state: accepted.state,
            intent: .sessionLoaded(runningWithUser, generation: 2)
        )
        XCTAssertEqual(runningLoaded.state.messages.count, 1)
        XCTAssertTrue(runningLoaded.state.pendingMessages.isEmpty)
        XCTAssertTrue(runningLoaded.state.showsThinkingIndicator)

        let refreshed = reducer.reduce(state: runningLoaded.state, intent: .refresh)
        XCTAssertEqual(refreshed.effects, [.fetchSession(knownSessionId: "orch-1", resolveSession: false, generation: 3)])

        let completedDetail = ProjectSessionDetail(
            session: ProjectSessionSummary(id: "orch-1", projectId: "", title: "홈 대화", status: "idle", model: "gpt-5"),
            messages: [
                ProjectSessionMessage(id: "m-u1", role: .user, content: "오늘 진행 상황 알려 줘"),
                ProjectSessionMessage(id: "m-a1", role: .assistant, content: "현재 진행 중인 작업은 2건입니다.")
            ]
        )
        let completed = reducer.reduce(state: refreshed.state, intent: .sessionLoaded(completedDetail, generation: 3))
        XCTAssertFalse(completed.state.showsThinkingIndicator)
        XCTAssertEqual(completed.state.messages.map(\.role), [.user, .orchestrator])
        XCTAssertEqual(completed.state.messages.map(\.text), ["오늘 진행 상황 알려 줘", "현재 진행 중인 작업은 2건입니다."])
    }

    @MainActor
    func testBriefingSyncLoopPollsFastWhileAwaitingAndSlowWhenIdle() async {
        final class Probe: @unchecked Sendable {
            var sleeps: [TimeInterval] = []
            var fetchCount = 0
        }
        let probe = Probe()
        let activeDetail = ProjectSessionDetail(
            session: ProjectSessionSummary(id: "orch-1", projectId: "", title: "홈", status: "running"),
            messages: [ProjectSessionMessage(id: "u1", role: .user, content: "안녕")]
        )
        let idleDetail = ProjectSessionDetail(
            session: ProjectSessionSummary(id: "orch-1", projectId: "", title: "홈", status: "idle"),
            messages: [
                ProjectSessionMessage(id: "u1", role: .user, content: "안녕"),
                ProjectSessionMessage(id: "a1", role: .assistant, content: "안녕하세요!")
            ]
        )
        let store = OrchestratorStore(
            initialState: OrchestratorState(sessionId: "orch-1", sessionStatus: "running", isAwaitingReply: true),
            reducer: OrchestratorReducer()
        ) { effect, dispatch in
            if case .fetchSession(_, _, let generation) = effect {
                probe.fetchCount += 1
                let detail = probe.fetchCount < 2 ? activeDetail : idleDetail
                dispatch(.sessionLoaded(detail, generation: generation))
            }
        }

        let task = Task { @MainActor in
            await BriefingView.runSyncLoop(
                sessionId: "orch-1",
                store: store,
                sleep: { seconds in
                    probe.sleeps.append(seconds)
                    try await Task.sleep(for: .milliseconds(5))
                    if probe.sleeps.count >= 3 {
                        throw CancellationError()
                    }
                }
            )
        }
        await task.value

        XCTAssertEqual(probe.sleeps, [2, 2, 5])
        XCTAssertEqual(store.state.messages.last?.text, "안녕하세요!")
        XCTAssertFalse(store.state.showsThinkingIndicator)
    }

    func testHomeProjectDirectiveParserMatchesWebRules() {
        XCTAssertEqual(
            parseHomeProjectDirective("/pm alpha Ship fix"),
            ParsedHomeProjectDirective(projectName: "alpha", content: "Ship fix")
        )
        XCTAssertEqual(
            parseHomeProjectDirective("  /project \"My App\" Run suite  "),
            ParsedHomeProjectDirective(projectName: "My App", content: "Run suite")
        )
        XCTAssertEqual(
            parseHomeProjectDirective("/pm 'Another App' Check CI"),
            ParsedHomeProjectDirective(projectName: "Another App", content: "Check CI")
        )
        XCTAssertNil(parseHomeProjectDirective("/pm alpha"))
        XCTAssertNil(parseHomeProjectDirective("/pm \"unclosed App\""))
        XCTAssertNil(parseHomeProjectDirective("/pm \"unclosed body"))
        XCTAssertNil(parseHomeProjectDirective("hello /pm alpha test"))
    }

    func testOrchestratorReducerHomeProjectTargetAndConfirmSingleFlight() {
        let reducer = OrchestratorReducer()
        let selected = reducer.reduce(
            state: OrchestratorState(),
            intent: .selectProjectTarget(id: "p1", name: "Alpha")
        )
        XCTAssertEqual(selected.state.selectedProjectId, "p1")
        XCTAssertEqual(selected.state.selectedProjectName, "Alpha")

        var state = selected.state
        state.composerText = "/pm Beta Build release"
        let submitted = reducer.reduce(state: state, intent: .submitPrompt)
        XCTAssertTrue(submitted.state.isSending)
        XCTAssertEqual(submitted.state.composerText, "")
        XCTAssertEqual(
            submitted.effects,
            [
                .sendHomeProjectRequest(
                    input: HomeProjectRequestInput(content: "/pm Beta Build release", targetProjectId: "p1"),
                    rawInput: "/pm Beta Build release",
                    fallbackTargetName: "Alpha",
                    sendToken: 1
                )
            ]
        )

        var unpinned = OrchestratorState()
        unpinned.composerText = "/pm Alpha Fix CI"
        let directiveSubmit = reducer.reduce(state: unpinned, intent: .submitPrompt)
        XCTAssertEqual(
            directiveSubmit.effects,
            [
                .sendHomeProjectRequest(
                    input: HomeProjectRequestInput(content: "Fix CI", projectName: "Alpha"),
                    rawInput: "/pm Alpha Fix CI",
                    fallbackTargetName: "Alpha",
                    sendToken: 1
                )
            ]
        )
        let failedDirective = reducer.reduce(
            state: directiveSubmit.state,
            intent: .projectRequestFailed(
                targetLabel: "Alpha",
                rawInput: "/pm Alpha Fix CI",
                content: "Fix CI",
                message: "요청을 처리하지 못했어요.",
                sendToken: 1
            )
        )
        XCTAssertEqual(failedDirective.state.composerText, "/pm Alpha Fix CI")

        var plain = OrchestratorState()
        plain.composerText = "일반 질문입니다"
        let normalSubmit = reducer.reduce(state: plain, intent: .submitPrompt)
        XCTAssertEqual(normalSubmit.effects, [.sendPrompt(text: "일반 질문입니다", model: nil, sendToken: 1)])

        let clearedSelected = reducer.reduce(state: selected.state, intent: .syncAvailableProjects([]))
        XCTAssertNil(clearedSelected.state.selectedProjectId)

        let candA = HomeProjectCandidate(projectId: "p-a", projectName: "Alpha A", targetEpoch: "10")
        let candB = HomeProjectCandidate(projectId: "p-b", projectName: "Alpha B", targetEpoch: "20")
        let ambiguous = reducer.reduce(
            state: submitted.state,
            intent: .projectRequestResolved(
                .ambiguous(bindingId: "bind-1", homeMessageId: "hm-1", reason: "multiple_matches", candidates: [candA, candB], wakes: 0),
                content: "/pm Beta Build release",
                fallbackTargetName: "Alpha",
                sendToken: 1
            )
        )
        XCTAssertFalse(ambiguous.state.isSending)
        if case .ambiguous(let bindingId, let reason, _, let candidates, let confirming, let err) = ambiguous.state.projectRequestState {
            XCTAssertEqual(bindingId, "bind-1")
            XCTAssertEqual(reason, "multiple_matches")
            XCTAssertEqual(candidates.count, 2)
            XCTAssertNil(confirming)
            XCTAssertNil(err)
        } else {
            XCTFail("Expected ambiguous card state")
        }

        let confirmFirst = reducer.reduce(state: ambiguous.state, intent: .confirmProjectCandidate(candA))
        XCTAssertEqual(confirmFirst.effects.count, 1)
        let duplicateTap = reducer.reduce(state: confirmFirst.state, intent: .confirmProjectCandidate(candB))
        XCTAssertTrue(duplicateTap.effects.isEmpty)

        let delivered = reducer.reduce(
            state: confirmFirst.state,
            intent: .projectCandidateConfirmed(
                .delivered(bindingId: "bind-1", homeMessageId: "hm-1", projectId: "p-a", sessionId: "sess-a"),
                chosenProjectName: "Alpha A",
                bindingId: "bind-1"
            )
        )
        if case .delivered(_, let pid, let pname, let sid, let content) = delivered.state.projectRequestState {
            XCTAssertEqual(pid, "p-a")
            XCTAssertEqual(pname, "Alpha A")
            XCTAssertEqual(sid, "sess-a")
            XCTAssertEqual(content, "/pm Beta Build release")
        } else {
            XCTFail("Expected delivered card state")
        }
    }
}
