import AgentFlowAGUI
import AgentFlowDesignSystem
import AgentFlowDomain
import SwiftUI
import XCTest

final class MobileDesignTests: XCTestCase {
    @MainActor
    func testSeparatedScheduleTabsRevealEightPointGapsWithoutChangingDefaultTabs() throws {
        let ranges = ScheduleCalendarRange.allCases
        for theme in [ColorScheme.light, .dark] {
            for selection in ranges {
                for separated in [false, true] {
                    let tabs = AgentFlowSegmentedTabs(
                        ranges, selected: selection, separated: separated,
                        label: { $0.label }, identifier: { $0.rawValue }, select: { _ in }
                    )
                    let renderer = ImageRenderer(content: tabs.frame(width: 240).environment(\.colorScheme, theme))
                    renderer.scale = 1
                    let image = try XCTUnwrap(renderer.cgImage)
                    XCTAssertEqual(image.width, 240)
                    XCTAssertGreaterThanOrEqual(image.height, 44)
                    let context = try XCTUnwrap(CGContext(
                        data: nil, width: image.width, height: 1, bitsPerComponent: 8,
                        bytesPerRow: 0, space: CGColorSpaceCreateDeviceRGB(),
                        bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue
                    ))
                    context.draw(image, in: CGRect(x: 0, y: -image.height / 2, width: image.width, height: image.height))
                    let bytes = try XCTUnwrap(context.data).assumingMemoryBound(to: UInt8.self)
                    let transparent = (4..<236).filter { bytes[$0 * 4 + 3] == 0 }
                    XCTAssertEqual(transparent, separated ? Array(76..<84) + Array(156..<164) : [])
                }
            }
        }
    }

    // MARK: - SVG glyphs

    @MainActor
    func testMainTabBarExposesThreeDestinationsAndKeepsBotsAsDrawerRoute() {
        XCTAssertEqual(AgentFlowTabBar.items, [.home, .confirmations, .projects])
        XCTAssertTrue(AppTab.allCases.contains(.bots))
    }

    @MainActor
    func testBotTabTracksTabletWindowWidthAndNeverAppearsOnPhone() {
        let phone: [AppTab] = [.home, .confirmations, .projects]
        let tablet = phone + [.bots]
        let landscape = AgentFlowTabLayout(isTablet: false, width: 844)
        let compact = AgentFlowTabLayout(isTablet: true, width: 599)
        let regular = AgentFlowTabLayout(isTablet: true, width: 600)
        let wide = AgentFlowTabLayout(isTablet: true, width: 1024)
        XCTAssertEqual(landscape.destinations, phone)
        XCTAssertEqual(compact.destinations, phone)
        XCTAssertEqual(regular.destinations, tablet)
        XCTAssertEqual(wide.destinations, tablet)
        XCTAssertEqual(regular.destinations.map(\.navigationTitle), ["홈", "확인", "프로젝트", "내 봇과 그룹"])
        let resizing = [regular, compact, wide]
        XCTAssertEqual(resizing.map { $0.selectedTab(for: .bots) }, [.bots, .home, .bots])
        XCTAssertEqual(landscape.selectedTab(for: .bots), .home)
        XCTAssertEqual(wide.selectedTab(for: .projects), .projects)
    }

    func testSvgPathParserHandlesLinesCurvesArcsAndClose() {
        let polygon = SvgPathParser.parse("M0 0L24 0 24 24H0V0Z")
        XCTAssertEqual(polygon.first, .move(.zero))
        XCTAssertEqual(polygon.last, .close)
        XCTAssertEqual(polygon.count, 6)

        let relative = SvgPathParser.parse("m2 2l4 0v4h-4z")
        XCTAssertEqual(relative[0], .move(CGPoint(x: 2, y: 2)))
        XCTAssertEqual(relative[1], .line(CGPoint(x: 6, y: 2)))
        XCTAssertEqual(relative[2], .line(CGPoint(x: 6, y: 6)))
        XCTAssertEqual(relative[3], .line(CGPoint(x: 2, y: 6)))

        let arc = SvgPathParser.parse("M12 2.8a9.2 9.2 0 1 0 9.2 9.2")
        XCTAssertEqual(arc.first, .move(CGPoint(x: 12, y: 2.8)))
        XCTAssertTrue(arc.dropFirst().allSatisfy { if case .cubic = $0 { return true } else { return false } })
        XCTAssertFalse(arc.dropFirst().isEmpty)
    }

    func testEveryStateKindAndTabHasADrawableGlyph() {
        for state in CardState.allCases {
            XCTAssertFalse(state.glyph.layers.isEmpty, "\(state)")
        }
        for kind in WaitingKind.allCases where kind != .none {
            XCTAssertFalse(kind.glyph.layers.isEmpty, "\(kind)")
        }
        for tab in AppTab.allCases {
            XCTAssertFalse(tab.glyph.layers.isEmpty, "\(tab)")
        }
        XCTAssertEqual(AppTab.allCases.map(\.title), ["홈", "확인", "프로젝트", "봇"])
    }

    // MARK: - Board

    private func card(
        _ id: String,
        state: CardState,
        kind: WaitingKind,
        retryAt: Date? = nil,
        since: Date? = nil
    ) -> BoardCard {
        BoardCard(
            id: id,
            title: id,
            cardState: state,
            waitingKind: kind,
            origin: .afRun(project: "p", run: id),
            characterSeed: id,
            waitingSince: since,
            retryAt: retryAt
        )
    }

    func testBoardReducerOrdersCardsCountsHumanAttentionAndHidesEmptyChips() {
        let reducer = BoardReducer()
        let backoff = card("bo", state: .working, kind: .providerBackoff, retryAt: Date(timeIntervalSince1970: 0))
        let snapshot = BoardSnapshot(cards: [
            card("blocked", state: .blocked, kind: .controller),
            backoff,
            card("ready", state: .readyToMerge, kind: .human),
            card("needs", state: .needsYou, kind: .human)
        ])
        let loaded = reducer.reduce(state: BoardState(), intent: .loaded(snapshot))

        XCTAssertEqual(loaded.state.cards.map(\.id), ["needs", "ready", "blocked", "bo"])
        XCTAssertEqual(loaded.state.titleCount, 3, "provider backoff is not failure and is not counted")
        XCTAssertEqual(loaded.state.notFailureCards.map(\.id), ["bo"])
        XCTAssertEqual(loaded.state.visibleFilters, [.all, .kind(.human), .kind(.providerBackoff), .kind(.controller)])
        XCTAssertFalse(loaded.state.visibleFilters.contains(.kind(.ci)))

        let human = reducer.reduce(state: loaded.state, intent: .select(.kind(.human)))
        XCTAssertEqual(human.state.visibleAttention.map(\.id), ["needs", "ready"])
        XCTAssertTrue(human.state.visibleNotFailure.isEmpty)

        let backoffOnly = reducer.reduce(state: loaded.state, intent: .select(.kind(.providerBackoff)))
        XCTAssertEqual(backoffOnly.state.visibleNotFailure.map(\.id), ["bo"])

        // A chip that disappears on refresh resets the filter to 전체.
        let refreshed = reducer.reduce(
            state: human.state,
            intent: .loaded(BoardSnapshot(cards: [card("blocked", state: .blocked, kind: .controller)]))
        )
        XCTAssertEqual(refreshed.state.filter, .all)
        XCTAssertEqual(reducer.reduce(state: BoardState(), intent: .load).effects, [.fetchBoard(generation: 1)])

        let approval = BoardCard(
            id: "approval:a", title: "Edit (medium)", cardState: .needsYou, waitingKind: .human,
            kindTag: "approval", origin: .approval(approvalId: "a"), characterSeed: "bot",
            waitingSince: Date(timeIntervalSince1970: 0)
        )
        let withApproval = reducer.reduce(
            state: BoardState(),
            intent: .loaded(BoardSnapshot(cards: [approval, card("blocked", state: .blocked, kind: .controller)]))
        )
        let humanOnly = reducer.reduce(state: withApproval.state, intent: .select(.kind(.human)))
        let revoked = reducer.reduce(state: humanOnly.state, intent: .approvalAccessLost("mobile_scope_denied"))
        XCTAssertEqual(revoked.state.cards.map(\.id), ["blocked"])
        XCTAssertEqual(revoked.state.errorMessage, "mobile_scope_denied")
        XCTAssertEqual(revoked.state.filter, .all)
        let restored = reducer.reduce(state: revoked.state, intent: .loaded(BoardSnapshot(cards: [approval])))
        XCTAssertNil(restored.state.errorMessage)
        let switchedHost = reducer.reduce(state: withApproval.state, intent: .approvalAccessLost(nil))
        XCTAssertEqual(switchedHost.state.cards.map(\.id), ["blocked"])
        XCTAssertNil(switchedHost.state.errorMessage)
        let firstRead = reducer.reduce(state: withApproval.state, intent: .load)
        let firstGeneration = firstRead.state.loadGeneration
        let queued = reducer.reduce(state: firstRead.state, intent: .load)
        XCTAssertTrue(queued.effects.isEmpty)
        XCTAssertEqual(queued.state.loadGeneration, firstGeneration)
        let afterFirst = reducer.reduce(
            state: queued.state,
            intent: .loaded(BoardSnapshot(cards: [card("blocked", state: .blocked, kind: .controller)]), generation: firstGeneration)
        )
        XCTAssertEqual(afterFirst.effects, [.fetchBoard(generation: firstGeneration + 1)])
        XCTAssertTrue(afterFirst.state.isLoading)
        XCTAssertEqual(afterFirst.state.cards.map(\.id), ["blocked"])
        let lateSnapshot = reducer.reduce(
            state: afterFirst.state,
            intent: .loaded(BoardSnapshot(cards: [approval]), generation: firstGeneration)
        )
        XCTAssertEqual(lateSnapshot.state.cards.map(\.id), ["blocked"])
        let lateFailure = reducer.reduce(state: afterFirst.state, intent: .loadFailed("forbidden", generation: firstGeneration))
        XCTAssertNil(lateFailure.state.errorMessage)
        XCTAssertTrue(reducer.reduce(state: afterFirst.state, intent: .loadDiscarded(generation: firstGeneration)).state.isLoading)
        XCTAssertFalse(reducer.reduce(state: afterFirst.state, intent: .loadDiscarded(generation: firstGeneration + 1)).state.isLoading)
        let revokedWhileLoading = reducer.reduce(state: afterFirst.state, intent: .approvalAccessLost("forbidden"))
        let staleAfterRevocation = reducer.reduce(
            state: revokedWhileLoading.state,
            intent: .loaded(BoardSnapshot(cards: [approval]), generation: firstGeneration + 1)
        )
        XCTAssertFalse(staleAfterRevocation.state.cards.contains { $0.id == approval.id })
    }

    func testBoardCardMetaLineShowsTtlBiometricWaitAndRetryTime() {
        let now = Date(timeIntervalSince1970: 1_000_000)
        let approval = BoardCard(
            id: "a",
            title: "pay.invoice → Vendor A",
            cardState: .needsYou,
            waitingKind: .human,
            kindTag: "approval",
            origin: .approval(approvalId: "a"),
            characterSeed: "bot",
            waitingSince: now.addingTimeInterval(-11 * 60),
            expiresAt: now.addingTimeInterval(5 * 60),
            requiresBiometric: true
        )
        XCTAssertEqual(approval.metaLine(now: now), "5분 남음 · Face ID 필요 · 11분 대기")

        let utc = TimeZone(identifier: "UTC")!
        let retry = card("bo", state: .working, kind: .providerBackoff, retryAt: Date(timeIntervalSince1970: 52_320))
        let withRetries = BoardCard(
            id: retry.id,
            title: retry.title,
            cardState: retry.cardState,
            waitingKind: retry.waitingKind,
            origin: retry.origin,
            characterSeed: retry.characterSeed,
            retryAt: retry.retryAt,
            retries: 2
        )
        XCTAssertEqual(withRetries.metaLine(now: now, timeZone: utc), "14:32 재시도 · 2회")
        XCTAssertEqual(approval.botCharacterState, .needsYou)
    }

    // MARK: - Notifications

    func testNotificationsReducerTracksReadStateLocallyAndHidesEmptyFilters() {
        let reducer = NotificationsReducer()
        let old = Date(timeIntervalSince1970: 100)
        let items = [
            NotificationItem(id: "n1", title: "승인 필요", kind: .needsYou, isError: false, createdAt: old),
            NotificationItem(id: "n2", title: "막힘", kind: .blocked, isError: true, createdAt: old.addingTimeInterval(10))
        ]
        let loaded = reducer.reduce(state: NotificationsState(), intent: .loaded(items))
        XCTAssertEqual(loaded.state.items.map(\.id), ["n2", "n1"])
        XCTAssertEqual(loaded.state.visibleFilters, [.all, .unread, .error])
        XCTAssertEqual(loaded.state.unreadCount, 2)

        let read = reducer.reduce(state: loaded.state, intent: .markRead("n1"))
        XCTAssertEqual(read.state.unreadCount, 1)
        XCTAssertEqual(read.effects, [.persistReadIds(["n1"])])

        let allRead = reducer.reduce(state: read.state, intent: .markAllRead)
        XCTAssertEqual(allRead.state.visibleFilters, [.all, .error], "안 읽음 filter disappears when empty")

        let errorFilter = reducer.reduce(state: loaded.state, intent: .select(.error))
        XCTAssertEqual(errorFilter.state.visibleItems.map(\.id), ["n2"])
        XCTAssertEqual(NotificationFilter.unread.label, "안 읽음")
    }

    // MARK: - Usage, evidence, pairing

    func testUsageFormatGroupsThousandsAndRoundsCents() {
        XCTAssertEqual(UsageFormat.usd(341.2), "$341.20")
        XCTAssertEqual(UsageFormat.usd(1041), "$1,041.00")
        XCTAssertEqual(UsageFormat.usd(0), "$0.00")
    }

    func testEvidenceReducerLoadsOnlyForAfRunsAndNeverMarksVerifiedEarly() {
        let reducer = EvidenceReducer()
        let run = card("run_1", state: .readyToMerge, kind: .human)
        let opened = reducer.reduce(state: EvidenceState(), intent: .open(run))
        XCTAssertEqual(opened.state.requestGeneration, 1)
        XCTAssertEqual(
            opened.effects,
            [.fetchEvidence(project: "p", run: "run_1", state: .readyToMerge, title: "run_1", generation: 1)]
        )

        let approval = BoardCard(
            id: "ap", title: "ap", cardState: .needsYou, waitingKind: .human,
            origin: .approval(approvalId: "ap"), characterSeed: "b"
        )
        XCTAssertTrue(reducer.reduce(state: EvidenceState(), intent: .open(approval)).effects.isEmpty)

        func evidence(_ state: CardState, runId: String = "run_1") -> RunEvidence {
            RunEvidence(runId: runId, projectId: "p", title: "t", cardState: state, diffFiles: [], visualItems: [], pullRequest: nil, actions: [])
        }
        XCTAssertTrue(evidence(.readyToMerge).isRunDoneVerified)
        XCTAssertTrue(evidence(.merged).isRunDoneVerified)
        XCTAssertFalse(evidence(.working).isRunDoneVerified)
        XCTAssertFalse(evidence(.needsYou).isRunDoneVerified)

        let runTwo = card("run_2", state: .working, kind: .human)
        let switched = reducer.reduce(state: opened.state, intent: .open(runTwo))
        XCTAssertEqual(switched.state.requestGeneration, 2)
        let staleLoaded = reducer.reduce(state: switched.state, intent: .loaded(evidence(.readyToMerge, runId: "run_1"), generation: 1))
        XCTAssertEqual(staleLoaded.state, switched.state)
        let wrongRun = reducer.reduce(state: switched.state, intent: .loaded(evidence(.readyToMerge, runId: "run_1"), generation: 2))
        XCTAssertEqual(wrongRun.state, switched.state)
        let staleFailure = reducer.reduce(state: switched.state, intent: .loadFailed("stale", generation: 1))
        XCTAssertEqual(staleFailure.state, switched.state)

        let action = RunAction(index: 0, op: "approve", label: "병합 승인", actionKey: "")
        let loaded = reducer.reduce(state: opened.state, intent: .loaded(evidence(.readyToMerge), generation: 1))
        let performing = reducer.reduce(state: loaded.state, intent: .perform(action))
        XCTAssertEqual(performing.state.pendingActionIndex, 0)
        XCTAssertEqual(performing.effects, [.runAction(project: "p", run: "run_1", action: action, generation: 1)])
        let again = reducer.reduce(state: performing.state, intent: .perform(action))
        XCTAssertTrue(again.effects.isEmpty, "a second tap while pending is ignored")
        let stalePerformed = reducer.reduce(state: performing.state, intent: .performed(ActionResult(exitCode: 0, stderr: ""), generation: 0))
        XCTAssertEqual(stalePerformed.state, performing.state)
        let done = reducer.reduce(state: performing.state, intent: .performed(ActionResult(exitCode: 3, stderr: ""), generation: 1))
        XCTAssertNil(done.state.pendingActionIndex)
        XCTAssertEqual(done.state.lastResult?.afExit, .busy)

        let reset = reducer.reduce(state: done.state, intent: .resetForConnectionChange)
        XCTAssertNil(reset.state.card)
        XCTAssertNil(reset.state.evidence)
        XCTAssertEqual(reset.state.requestGeneration, 2)
        XCTAssertEqual(reducer.reduce(state: reset.state, intent: .loadFailed("late", generation: 1)).state, reset.state)
    }

    func testPairingComparisonCodeComesFromDesktopSasFormula() throws {
        let codePayload = try PairingUriParser.parse(
            "agentflow://pair?host=https://macbookpro.tail64535c.ts.net&code=afp_test_0123456789abcdef&env=env-test-1"
        )
        XCTAssertEqual(PairingVerification.comparison(for: codePayload), "9ED — CA4")
        let tokenPayload = try PairingUriParser.parse("agentflow://pair?host=https://desk.tail.ts.net&token=cds_tok")
        XCTAssertNil(PairingVerification.comparison(for: tokenPayload), "token-only URIs have no code to compare")
        XCTAssertEqual(PairingVerification.tailnetName(host: "m5-studio.tail8f2.ts.net"), "tail8f2")
        XCTAssertNil(PairingVerification.tailnetName(host: "192.168.0.4"))
    }

    func testPairingFailureReasonsMapToDesignCopy() {
        XCTAssertEqual(PairingFailureReason.hostNotFound.titleKo, "Mac의 Tailscale 주소를 찾을 수 없어요")
        XCTAssertTrue(PairingFailureReason.hostNotFound.detailKo.contains("MagicDNS"))
        XCTAssertEqual(PairingFailureReason.codeRejected.titleKo, "연결 코드가 만료됐거나 이미 사용됐어요")
        XCTAssertEqual(PairingFailureReason.ticketExpired.titleKo, "QR 유효 시간이 지났어요")
        XCTAssertEqual(PairingFailureReason.codeMismatch.titleKo, "코드가 달라 연결을 중단했어요")
        XCTAssertEqual(PairingFailureReason.responseLost.titleKo, "Mac의 응답을 받지 못했어요")
        XCTAssertEqual(
            PairingFailureReason.serverRejected(code: "mobile_scope_denied", message: "Requested scope exceeds pairing grant.").detailKo,
            "Requested scope exceeds pairing grant. (mobile_scope_denied)"
        )
        XCTAssertFalse(PairingFailureReason.hostNotFound.detailKo.contains("30초"))
    }

    func testResultCodeLegendCoversEveryAfExitCode() {
        XCTAssertEqual(AfExitCode.allCases.map(\.rawValue), [0, 1, 2, 3, 4, 75, 78])
        for code in AfExitCode.allCases {
            XCTAssertFalse(code.summaryKo.isEmpty)
        }
    }

    // MARK: - GenUI from AG-UI activities

    func testGenUiActivityMapsToBlockAndOtherActivitiesAreIgnored() {
        let item = AgUiActivityItem(
            id: "act-1",
            activityType: "genui",
            content: [
                "kind": .string("form"),
                "title": .string("가게 정보"),
                "submitLabel": .string("보내기"),
                "fields": .array([
                    .object(["id": .string("name"), "label": .string("상호"), "value": .string("카페"), "placeholder": .string("상호")])
                ]),
                "progress": .array([
                    .object(["id": .string("p1"), "label": .string("수집"), "fraction": .double(0.4)])
                ])
            ],
            timestamp: 0
        )
        let block = GenUiActivityMapper.block(from: item, agentName: "마케팅")
        XCTAssertEqual(block?.rawKind, "form")
        XCTAssertEqual(block?.fields.first?.value, "카페")
        XCTAssertEqual(block?.progressItems.first?.fraction, 0.4)
        XCTAssertEqual(block?.agentName, "마케팅")

        let other = AgUiActivityItem(id: "x", activityType: "plan", content: ["kind": .string("form")], timestamp: 0)
        XCTAssertNil(GenUiActivityMapper.block(from: other, agentName: "마케팅"))
    }

    // MARK: - 조용한 시간

    func testQuietHoursWrapsPastMidnightAndRespectsToggle() {
        var calendar = Calendar(identifier: .gregorian)
        calendar.timeZone = TimeZone(secondsFromGMT: 0)!
        func at(_ hour: Int, _ minute: Int) -> Date {
            calendar.date(from: DateComponents(year: 2026, month: 1, day: 5, hour: hour, minute: minute))!
        }
        let quiet = QuietHours()
        XCTAssertEqual(quiet.summary, "22:00 ~ 07:00")
        XCTAssertTrue(quiet.contains(at(23, 30), calendar: calendar))
        XCTAssertTrue(quiet.contains(at(6, 59), calendar: calendar))
        XCTAssertFalse(quiet.contains(at(7, 0), calendar: calendar))
        XCTAssertFalse(quiet.contains(at(12, 0), calendar: calendar))
        XCTAssertFalse(QuietHours(isEnabled: false).contains(at(23, 30), calendar: calendar))
        XCTAssertTrue(QuietHours(startMinute: 13 * 60, endMinute: 14 * 60).contains(at(13, 10), calendar: calendar))
    }

    // MARK: - GenUI submit

    func testGenUiSubmissionIsAcceptedOnlyWhenServerReturnsApproval() {
        let reducer = BotsReducer()
        let sent = reducer.reduce(state: BotsState(), intent: .submitGenUi(botId: "b", blockId: "gen_1", values: ["name": "카페"]))
        XCTAssertTrue(sent.state.pendingSubmissions.contains("gen_1"))
        XCTAssertEqual(sent.effects, [.submitGenUi(botId: "b", blockId: "gen_1", values: ["name": "카페"])])
        XCTAssertNil(sent.state.acceptedSubmissions["gen_1"])

        // A second tap while the request is out sends nothing.
        XCTAssertTrue(reducer.reduce(state: sent.state, intent: .submitGenUi(botId: "b", blockId: "gen_1", values: [:])).effects.isEmpty)

        var state = reducer.reduce(state: sent.state, intent: .genUiFailed(blockId: "gen_1", message: "[invalid_values] required")).state
        XCTAssertEqual(state.failedSubmissions["gen_1"], "[invalid_values] required")
        XCTAssertFalse(state.pendingSubmissions.contains("gen_1"))

        state = reducer.reduce(state: state, intent: .submitGenUi(botId: "b", blockId: "gen_1", values: [:])).state
        XCTAssertNil(state.failedSubmissions["gen_1"])
        state = reducer.reduce(
            state: state,
            intent: .genUiSubmitted(GenUiSubmission(blockId: "gen_1", approvalId: "apr_9", cardId: "apr:apr_9"))
        ).state
        XCTAssertEqual(state.acceptedSubmissions["gen_1"], "apr_9")
        XCTAssertTrue(reducer.reduce(state: state, intent: .submitGenUi(botId: "b", blockId: "gen_1", values: [:])).effects.isEmpty)
    }

    func testServerGenUiSnapshotMapsBlockIdStatusAndRequiredFields() {
        let item = AgUiActivityItem(
            id: "genui:gen_ab12",
            activityType: "GENUI",
            content: [
                "blockId": .string("gen_ab12"),
                "status": .string("submitted"),
                "kind": .string("form"),
                "componentType": .string("form"),
                "title": .string("가게 정보"),
                "fields": .array([
                    .object(["id": .string("name"), "label": .string("상호"), "value": .string(""), "placeholder": .string("상호"), "required": .bool(true)])
                ]),
                "fallback": .string("가게 정보 입력")
            ],
            timestamp: 0
        )
        let block = GenUiActivityMapper.block(from: item, agentName: "마케팅")
        XCTAssertEqual(block?.id, "gen_ab12")
        XCTAssertEqual(block?.isSubmitted, true)
        XCTAssertEqual(block?.fields.first?.isRequired, true)
        XCTAssertEqual(block?.plainTextFallback, "가게 정보 입력")

        let withoutBlockId = AgUiActivityItem(id: "genui:gen_zz", activityType: "genui", content: ["kind": .string("form")], timestamp: 0)
        XCTAssertEqual(GenUiActivityMapper.block(from: withoutBlockId, agentName: "x")?.id, "gen_zz")
        XCTAssertEqual(GenUiActivityMapper.block(from: withoutBlockId, agentName: "x")?.isSubmitted, false)
    }

    // MARK: - Pairing host check, device list

    func testHostCheckFetchesEnvironmentAndDeviceListCarriesScopeAndPush() throws {
        let reducer = ConnectionReducer()
        let payload = try PairingUriParser.parse("agentflow://pair?host=https://desk.tail.ts.net&token=cds_tok1&env=env-1")
        var state = ConnectionState(
            pendingConfirmation: PendingPairingConfirmation(rawURI: "agentflow://pair?host=https://desk.tail.ts.net&token=cds_tok1&env=env-1", payload: payload, existingProfile: nil),
            stage: .scanned
        )
        let confirmed = reducer.reduce(state: state, intent: .confirmPendingPairing)
        XCTAssertEqual(confirmed.state.stage, .hostCheck)
        XCTAssertEqual(confirmed.state.hostEnvironment, .loading)
        XCTAssertEqual(confirmed.effects, [.fetchHostEnvironment(payload.primaryURL, attemptId: confirmed.state.pairingAttemptId)])

        let env = HostEnvironment(environmentId: "env-1", serverVersion: "0.7.10", afVersion: "1.97.0")
        state = reducer.reduce(state: confirmed.state, intent: .hostEnvironmentLoaded(env, attemptId: confirmed.state.pairingAttemptId)).state
        XCTAssertEqual(state.hostEnvironment, .loaded(env))

        let directory = DeviceDirectory(
            devices: [PairedDevice(id: "d1", label: "iPhone 16 Pro", lastSeenAt: nil, isCurrent: true, scope: "mobile:standard")],
            push: ServerPushStatus(apns: false, fcm: false)
        )
        state = reducer.reduce(state: state, intent: .devicesLoaded(directory)).state
        XCTAssertEqual(state.devices.first?.scopeLabel, "승인·검토")
        XCTAssertEqual(state.serverPush, ServerPushStatus(apns: false, fcm: false))
        state = reducer.reduce(state: state, intent: .pushRegistration(.registered)).state
        XCTAssertEqual(state.pushRegistration, .registered)
    }

    func testFaceIdReasonNamesTheAmountWhenTheServerRecordedOne() {
        let summary = ApprovalSummary(
            tool: "pay.invoice", target: "Vendor A",
            amount: ApprovalAmount(minor: 420000, currency: "KRW", display: "₩420,000"),
            actionClass: .financial, sha256: "sha", epoch: 7, botName: "Finance Recon",
            createdAt: Date(timeIntervalSince1970: 0)
        )
        func approval(summary: ApprovalSummary?) -> ApprovalRequest {
            ApprovalRequest(
                id: "a", botId: "b", botName: "Finance Recon", runId: "r", actionId: "x", actionClass: .financial,
                title: "t", authorityTool: "pay.invoice", authorityTarget: "Vendor A", payloadSha256: "sha",
                botExplanation: "", reversible: false, tainted: false, policyEpoch: 7,
                createdAt: Date(timeIntervalSince1970: 0), expiresAt: Date(timeIntervalSince1970: 300), summary: summary
            )
        }
        XCTAssertEqual(approval(summary: summary).biometricReason(for: .approve), "₩420,000 결제를 승인합니다")
        XCTAssertEqual(approval(summary: nil).biometricReason(for: .approve), "pay.invoice → Vendor A 승인")
    }

    func testHaltStatusIsUnknownUntilServerAnswers() {
        let reducer = GlobalHaltReducer()
        var state = reducer.reduce(state: GlobalHaltState(), intent: .failed("offline")).state
        XCTAssertFalse(state.statusKnown)
        XCTAssertEqual(state.errorMessage, "offline")
        state = reducer.reduce(state: state, intent: .updated(.inactive)).state
        XCTAssertTrue(state.statusKnown)
    }

    // MARK: - Design v2 tokens & shapes

    func testDesignV2PaletteTokensAndWcagBadgeTextFallback() {
        func srgb(_ color: Color) -> (Double, Double, Double) {
            let resolved = color.resolve(in: EnvironmentValues())
            return (Double(resolved.red), Double(resolved.green), Double(resolved.blue))
        }
        func luminance(_ c: (Double, Double, Double)) -> Double {
            func linear(_ v: Double) -> Double {
                v <= 0.04045 ? v / 12.92 : pow((v + 0.055) / 1.055, 2.4)
            }
            return 0.2126 * linear(c.0) + 0.7152 * linear(c.1) + 0.0722 * linear(c.2)
        }
        func wcag(_ a: (Double, Double, Double), _ b: (Double, Double, Double)) -> Double {
            let l1 = luminance(a)
            let l2 = luminance(b)
            return (max(l1, l2) + 0.05) / (min(l1, l2) + 0.05)
        }
        func blend(_ fg: (Double, Double, Double), over bg: (Double, Double, Double), alpha: Double) -> (Double, Double, Double) {
            (alpha * fg.0 + (1 - alpha) * bg.0, alpha * fg.1 + (1 - alpha) * bg.1, alpha * fg.2 + (1 - alpha) * bg.2)
        }

        for (isDark, palette) in [(true, AgentFlowPalette.dark), (false, AgentFlowPalette.light)] {
            XCTAssertEqual(Set(palette.agents).count, palette.agents.count)
            let s1 = srgb(palette.s1)
            for tone in StatusTone.allCases {
                let pillBg = blend(srgb(palette.color(for: tone)), over: s1, alpha: 0.15)
                let text = srgb(palette.badgeTextColor(for: tone, isDark: isDark))
                let ratio = wcag(text, pillBg)
                XCTAssertGreaterThanOrEqual(ratio, 4.5, "Tone \(tone) in dark=\(isDark) contrast \(ratio) < 4.5")
            }
        }
        XCTAssertEqual(AgentFlowPalette.dark.agents.count, 7)
        XCTAssertEqual(AgentFlowPalette.light.agents.count, 7)
        XCTAssertEqual(AgentFlowPalette.dark.badgeTextColor(for: .idle, isDark: true), AgentFlowPalette.dark.fg2)
        XCTAssertEqual(AgentFlowPalette.light.badgeTextColor(for: .idle, isDark: false), AgentFlowPalette.light.fg2)
        XCTAssertEqual(AgentFlowPalette.light.badgeTextColor(for: .needs, isDark: false), AgentFlowPalette.light.fg2)
        XCTAssertEqual(AgentFlowPalette.light.badgeTextColor(for: .done, isDark: false), AgentFlowPalette.light.fg2)
        XCTAssertEqual(AgentFlowPalette.dark.badgeTextColor(for: .needs, isDark: true), AgentFlowPalette.dark.needs)
        XCTAssertEqual(AgentFlowPalette.dark.badgeTextColor(for: .done, isDark: true), AgentFlowPalette.dark.done)
        XCTAssertFalse(BrandMonogramShape().path(in: CGRect(x: 0, y: 0, width: 100, height: 100)).isEmpty)
        XCTAssertFalse(BrandMonogramShape(opticalSmall: true).path(in: CGRect(x: 0, y: 0, width: 20, height: 20)).isEmpty)
        XCTAssertEqual(AgentFlowRadius.xs, 8)
        XCTAssertEqual(AgentFlowRadius.sm, 10)
        XCTAssertEqual(AgentFlowRadius.md, 15)
        XCTAssertEqual(AgentFlowRadius.lg, 18)
        XCTAssertEqual(AgentFlowRadius.xl, 20)
        XCTAssertEqual(AgentFlowRadius.xl2, 28)
        XCTAssertEqual(AgentFlowDuration.d1, 0.12)
        XCTAssertEqual(AgentFlowDuration.d2, 0.18)
        XCTAssertEqual(AgentFlowDuration.d3, 0.26)
        XCTAssertEqual(AgentFlowDuration.d4, 0.42)
        XCTAssertGreaterThanOrEqual(AgentFlowLayout.scrollBottomClearance, 36)
        XCTAssertGreaterThanOrEqual(AgentFlowLayout.sheetBottomClearance, 32)
        XCTAssertGreaterThanOrEqual(AgentFlowLayout.tabBarBottomPadding, 8)
        XCTAssertEqual(AgentFlowLayout.controlMinHeight, 48)
        XCTAssertEqual(AgentFlowLayout.headerMinHeight, 74)
        XCTAssertEqual(AgentFlowLayout.screenHorizontalPadding, 20)
        XCTAssertEqual(AgentFlowMotion.pressScale, 0.985)

        func hex(_ color: Color) -> String {
            let c = srgb(color)
            return String(format: "#%02x%02x%02x", Int((c.0 * 255).rounded()), Int((c.1 * 255).rounded()), Int((c.2 * 255).rounded()))
        }
        XCTAssertEqual(hex(AgentFlowPalette.dark.bg), "#10141c")
        XCTAssertEqual(hex(AgentFlowPalette.dark.sunk), "#05060a")
        XCTAssertEqual(hex(AgentFlowPalette.dark.s1), "#19212d")
        XCTAssertEqual(hex(AgentFlowPalette.dark.s2), "#202938")
        XCTAssertEqual(hex(AgentFlowPalette.dark.s3), "#23272e")
        XCTAssertEqual(hex(AgentFlowPalette.dark.accent), "#95bcff")
        XCTAssertEqual(hex(AgentFlowPalette.dark.action), "#eceef2")
        XCTAssertEqual(hex(AgentFlowPalette.dark.actionInk), "#12151a")
        XCTAssertEqual(hex(AgentFlowPalette.dark.accentTint), "#21385d")
        XCTAssertEqual(hex(AgentFlowPalette.dark.accentTintInk), "#a4c8ff")
        XCTAssertEqual(hex(AgentFlowPalette.dark.userBubbleBg), "#202938")
        XCTAssertEqual(hex(AgentFlowPalette.dark.ember), "#e2e5ea")
        XCTAssertGreaterThanOrEqual(
            wcag(srgb(AgentFlowPalette.dark.ember), srgb(AgentFlowPalette.dark.emberInk)),
            4.5
        )
        XCTAssertGreaterThanOrEqual(
            wcag(srgb(AgentFlowPalette.dark.action), srgb(AgentFlowPalette.dark.actionInk)),
            4.5
        )
        XCTAssertGreaterThanOrEqual(
            wcag(srgb(AgentFlowPalette.dark.accentTint), srgb(AgentFlowPalette.dark.accentTintInk)),
            4.5
        )
        XCTAssertEqual(hex(AgentFlowPalette.dark.needs), "#efbc86")
        XCTAssertEqual(hex(AgentFlowPalette.dark.running), "#70cfe8")
        XCTAssertEqual(hex(AgentFlowPalette.dark.done), "#6dd4a0")
        XCTAssertEqual(hex(AgentFlowPalette.dark.failed), "#ff8b90")
        XCTAssertEqual(hex(AgentFlowPalette.dark.idle), "#9aa2ae")
        XCTAssertEqual(hex(AgentFlowPalette.dark.refusal), "#a6cafd")
        XCTAssertEqual(hex(AgentFlowPalette.dark.sealed), "#9dbaff")
        XCTAssertEqual(hex(AgentFlowPalette.dark.human), "#65ccdf")
        XCTAssertEqual(hex(AgentFlowPalette.dark.merged), "#73e2c8")
        XCTAssertEqual(hex(AgentFlowPalette.dark.taint), "#f290a6")
        XCTAssertEqual(hex(AgentFlowPalette.light.bg), "#f6f8fb")
        XCTAssertEqual(hex(AgentFlowPalette.light.sunk), "#edeff3")
        XCTAssertEqual(hex(AgentFlowPalette.light.s1), "#ffffff")
        XCTAssertEqual(hex(AgentFlowPalette.light.s2), "#eef2f7")
        XCTAssertEqual(hex(AgentFlowPalette.light.s3), "#f3f4f7")
        XCTAssertEqual(hex(AgentFlowPalette.light.accent), "#2a58ae")
        XCTAssertEqual(hex(AgentFlowPalette.light.action), "#21252b")
        XCTAssertEqual(hex(AgentFlowPalette.light.actionInk), "#ffffff")
        XCTAssertEqual(hex(AgentFlowPalette.light.accentTint), "#e3ecff")
        XCTAssertEqual(hex(AgentFlowPalette.light.accentTintInk), "#224b9b")
        XCTAssertEqual(hex(AgentFlowPalette.light.userBubbleBg), "#eef2f7")
        XCTAssertEqual(hex(AgentFlowPalette.light.ember), "#292e36")
        XCTAssertGreaterThanOrEqual(
            wcag(srgb(AgentFlowPalette.light.action), srgb(AgentFlowPalette.light.actionInk)),
            4.5
        )
        XCTAssertGreaterThanOrEqual(
            wcag(srgb(AgentFlowPalette.light.accentTint), srgb(AgentFlowPalette.light.accentTintInk)),
            4.5
        )
        XCTAssertEqual(hex(AgentFlowPalette.light.needs), "#814712")
        XCTAssertEqual(hex(AgentFlowPalette.light.running), "#0062a8")
        XCTAssertEqual(hex(AgentFlowPalette.light.done), "#0d6e3b")
        XCTAssertEqual(hex(AgentFlowPalette.light.failed), "#b91c22")
        XCTAssertEqual(hex(AgentFlowPalette.light.refusal), "#3d526b")
        XCTAssertEqual(hex(AgentFlowPalette.light.sealed), "#2c4f9c")
        XCTAssertEqual(hex(AgentFlowPalette.light.human), "#006885")
        XCTAssertEqual(hex(AgentFlowPalette.light.merged), "#006b68")
        XCTAssertEqual(hex(AgentFlowPalette.light.taint), "#a3214b")
        XCTAssertEqual(hex(AgentFlowPalette.light.fg4), "#606876")
        XCTAssertEqual(hex(AgentFlowPalette.light.stopBg), "#f6e2e4")
        XCTAssertEqual(hex(AgentFlowPalette.light.hl2), "#ffffff")
        let darkHl2 = AgentFlowPalette.dark.hl2.resolve(in: EnvironmentValues())
        XCTAssertEqual(Double(darkHl2.red), 1.0, accuracy: 0.01)
        XCTAssertEqual(Double(darkHl2.green), 1.0, accuracy: 0.01)
        XCTAssertEqual(Double(darkHl2.blue), 1.0, accuracy: 0.01)
        XCTAssertEqual(Double(darkHl2.opacity), 0.09, accuracy: 0.01)

        XCTAssertGreaterThanOrEqual(
            wcag(srgb(AgentFlowPalette.light.fg4), srgb(AgentFlowPalette.light.bg)),
            4.5
        )
        XCTAssertGreaterThanOrEqual(
            wcag(srgb(AgentFlowPalette.dark.stopFg), srgb(AgentFlowPalette.dark.stopBg)),
            4.5
        )
        XCTAssertGreaterThanOrEqual(
            wcag(srgb(AgentFlowPalette.light.stopFg), srgb(AgentFlowPalette.light.stopBg)),
            4.5
        )
        for (index, color) in AgentFlowPalette.dark.agents.enumerated() {
            let onS1 = wcag(srgb(color), srgb(AgentFlowPalette.dark.s1))
            let onBg = wcag(srgb(color), srgb(AgentFlowPalette.dark.bg))
            XCTAssertGreaterThanOrEqual(onS1, 3.0, "dark.agents[\(index)] on s1 contrast \(onS1) < 3.0")
            XCTAssertGreaterThanOrEqual(onBg, 3.0, "dark.agents[\(index)] on bg contrast \(onBg) < 3.0")
        }
        for (index, color) in AgentFlowPalette.light.agents.enumerated() {
            let onS1 = wcag(srgb(color), srgb(AgentFlowPalette.light.s1))
            let onBg = wcag(srgb(color), srgb(AgentFlowPalette.light.bg))
            XCTAssertGreaterThanOrEqual(onS1, 4.5, "light.agents[\(index)] on s1 contrast \(onS1) < 4.5")
            XCTAssertGreaterThanOrEqual(onBg, 3.0, "light.agents[\(index)] on bg contrast \(onBg) < 3.0")
        }
    }
}
