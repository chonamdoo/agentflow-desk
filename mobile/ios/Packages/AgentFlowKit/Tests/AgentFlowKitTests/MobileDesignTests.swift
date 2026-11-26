import AgentFlowAGUI
import AgentFlowDesignSystem
import AgentFlowDomain
import XCTest

final class MobileDesignTests: XCTestCase {
    // MARK: - SVG glyphs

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
        XCTAssertEqual(AppTab.allCases.map(\.title), ["보드", "브리핑", "스레드", "증거"])
    }

    // MARK: - Labels follow the copy ADR

    func testCardStateAndWaitingLabelsFollowCopyGuide() {
        XCTAssertEqual(CardState.needsYou.localizedLabelKo, "사람 승인")
        XCTAssertEqual(CardState.readyToMerge.localizedLabelKo, "머지 준비")
        XCTAssertEqual(CardState.aborting.localizedLabelKo, "중단 처리 중")
        XCTAssertEqual(WaitingKind.providerBackoff.labelKo, "프로바이더 한도")
        XCTAssertEqual(WaitingKind.providerBackoff.filterLabelKo, "프로바이더")
        XCTAssertEqual(WaitingKind.controller.labelKo, "컨트롤러")
        XCTAssertEqual(MobileScope.standard.designLabel, "mobile:rw")
        XCTAssertEqual(MobileScope.standard.rawValue, "mobile:standard")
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
        XCTAssertEqual(reducer.reduce(state: BoardState(), intent: .load).effects, [.fetchBoard])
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
        XCTAssertEqual(approval.metaLine(now: now), "TTL 5분 · 생체 필수 · 11분 대기")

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
        XCTAssertEqual(withRetries.metaLine(now: now, timeZone: utc), "retry_at 14:32 · retries 2")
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
        XCTAssertEqual(
            opened.effects,
            [.fetchEvidence(project: "p", run: "run_1", state: .readyToMerge, title: "run_1")]
        )

        let approval = BoardCard(
            id: "ap", title: "ap", cardState: .needsYou, waitingKind: .human,
            origin: .approval(approvalId: "ap"), characterSeed: "b"
        )
        XCTAssertTrue(reducer.reduce(state: EvidenceState(), intent: .open(approval)).effects.isEmpty)

        func evidence(_ state: CardState) -> RunEvidence {
            RunEvidence(runId: "run_1", projectId: "p", title: "t", cardState: state, diffFiles: [], visualItems: [], pullRequest: nil, actions: [])
        }
        XCTAssertTrue(evidence(.readyToMerge).isRunDoneVerified)
        XCTAssertTrue(evidence(.merged).isRunDoneVerified)
        XCTAssertFalse(evidence(.working).isRunDoneVerified)
        XCTAssertFalse(evidence(.needsYou).isRunDoneVerified)

        let action = RunAction(index: 0, op: "approve", label: "병합 승인", actionKey: "")
        let loaded = reducer.reduce(state: opened.state, intent: .loaded(evidence(.readyToMerge)))
        let performing = reducer.reduce(state: loaded.state, intent: .perform(action))
        XCTAssertEqual(performing.state.pendingActionIndex, 0)
        XCTAssertEqual(performing.effects, [.runAction(project: "p", run: "run_1", action: action)])
        let again = reducer.reduce(state: performing.state, intent: .perform(action))
        XCTAssertTrue(again.effects.isEmpty, "a second tap while pending is ignored")
        let done = reducer.reduce(state: performing.state, intent: .performed(ActionResult(exitCode: 3, stderr: "")))
        XCTAssertNil(done.state.pendingActionIndex)
        XCTAssertEqual(done.state.lastResult?.afExit, .busy)
    }

    func testPairingComparisonCodeComesFromDesktopExchangeCode() {
        XCTAssertEqual(PairingVerification.comparison(code: "7k29qd-xyz"), "7K2 — 9QD")
        XCTAssertNil(PairingVerification.comparison(code: "abc"))
        XCTAssertNil(PairingVerification.comparison(code: nil), "token-only URIs have no code to compare")
        XCTAssertEqual(PairingVerification.tailnetName(host: "m5-studio.tail8f2.ts.net"), "tail8f2")
        XCTAssertNil(PairingVerification.tailnetName(host: "192.168.0.4"))
    }

    func testPairingFailureReasonsMapToDesignCopy() {
        XCTAssertEqual(PairingFailureReason.classify(message: "pairing code expired", vpnConnected: true), .ticketExpired)
        XCTAssertEqual(PairingFailureReason.classify(message: "The request timed out", vpnConnected: true), .notOnTailnet)
        XCTAssertEqual(PairingFailureReason.classify(message: "anything", vpnConnected: false), .notOnTailnet)
        XCTAssertEqual(PairingFailureReason.classify(message: "boom", vpnConnected: true), .other("boom"))
    }

    func testResultCodeLegendCoversEveryAfExitCode() {
        XCTAssertEqual(AfExitCode.allCases.map(\.rawValue), [0, 1, 2, 3, 4, 78])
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

    // MARK: - Prompt / form submission outcome

    func testFormSubmissionIsAcceptedOnlyWhenServerReturnsRunId() {
        let reducer = BotsReducer()
        var state = reducer.reduce(state: BotsState(), intent: .sendPrompt(botId: "b", prompt: "x", tag: "blk")).state
        XCTAssertTrue(state.pendingSubmissions.contains("blk"))
        XCTAssertNil(state.acceptedSubmissions["blk"])
        state = reducer.reduce(state: state, intent: .promptFailed(botId: "b", message: "오프라인", tag: "blk")).state
        XCTAssertEqual(state.failedSubmissions["blk"], "오프라인")
        XCTAssertFalse(state.pendingSubmissions.contains("blk"))
        state = reducer.reduce(state: state, intent: .sendPrompt(botId: "b", prompt: "x", tag: "blk")).state
        XCTAssertNil(state.failedSubmissions["blk"])
        state = reducer.reduce(state: state, intent: .promptQueued(botId: "b", runId: "run_1", tag: "blk")).state
        XCTAssertEqual(state.acceptedSubmissions["blk"], "run_1")
    }

    func testHaltStatusIsUnknownUntilServerAnswers() {
        let reducer = GlobalHaltReducer()
        var state = reducer.reduce(state: GlobalHaltState(), intent: .failed("offline")).state
        XCTAssertFalse(state.statusKnown)
        XCTAssertEqual(state.errorMessage, "offline")
        state = reducer.reduce(state: state, intent: .updated(.inactive)).state
        XCTAssertTrue(state.statusKnown)
    }
}
