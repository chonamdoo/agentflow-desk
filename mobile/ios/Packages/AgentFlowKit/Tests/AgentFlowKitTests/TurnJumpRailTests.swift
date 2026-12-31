@testable import AgentFlowDesignSystem
@testable import AgentFlowDomain
@testable import AgentFlowFeatures
import Foundation
import XCTest

@MainActor
final class TurnJumpRailTests: XCTestCase {
    private var suiteName: String!
    private var defaults: UserDefaults!

    override func setUp() async throws {
        try await super.setUp()
        suiteName = "agentflow.turnjump.tests.\(UUID().uuidString)"
        defaults = UserDefaults(suiteName: suiteName)
    }

    override func tearDown() async throws {
        defaults.removePersistentDomain(forName: suiteName)
        defaults = nil
        suiteName = nil
        try await super.tearDown()
    }

    func testExtractsSingleSessionTurnsAndSkipsBlankEntries() {
        let baseDate = Date(timeIntervalSince1970: 1_700_000_000)
        let messages = [
            ProjectSessionMessage(id: "m1", role: .user, content: "  First\n  question  ", createdAt: baseDate),
            ProjectSessionMessage(id: "m-empty", role: .assistant, content: "   \n\t  "),
            ProjectSessionMessage(id: "m2", role: .assistant, content: "Answer here", createdAt: baseDate.addingTimeInterval(5), isError: true),
            ProjectSessionMessage(id: "m3", role: .system, content: "Notice"),
            ProjectSessionMessage(id: "m4", role: .tool, content: "Tool output")
        ]

        let items = TurnJumpRailItem.fromSessionMessages(messages, assistantLabel: "코더", bookmarkedIds: ["m2"])

        XCTAssertEqual(items.map(\.id), ["m1", "m2", "m3", "m4"])
        XCTAssertEqual(items.map(\.turnIndex), [0, 1, 2, 3])
        XCTAssertEqual(items.map(\.speakerLabel), ["나", "코더", "시스템", "도구"])
        XCTAssertEqual(items[0].preview, "First question")
        XCTAssertFalse(items[0].isBookmarked)
        XCTAssertTrue(items[1].isBookmarked)
        XCTAssertTrue(items[1].hasError)
        XCTAssertEqual(items[1].timestamp, baseDate.addingTimeInterval(5))
    }

    func testExtractsBotTurnsWithFailureDetection() {
        let messages = [
            BotChatMessage(messageId: "b1", role: .user, content: "Hello bot"),
            BotChatMessage(messageId: "b2", role: .assistant, content: "Timed out", phase: .failed),
            BotChatMessage(messageId: "b3", role: .assistant, content: "Status failed", statusCode: "FAILED", phase: .done),
            BotChatMessage(messageId: "b-blank", role: .assistant, content: "")
        ]

        let items = TurnJumpRailItem.fromBotMessages(messages, botName: "NaraBot", bookmarkedIds: ["b3"])

        XCTAssertEqual(items.map(\.id), ["b1", "b2", "b3"])
        XCTAssertEqual(items.map(\.turnIndex), [0, 1, 2])
        XCTAssertEqual(items.map(\.speakerLabel), ["나", "NaraBot", "NaraBot"])
        XCTAssertEqual(items.map(\.hasError), [false, true, true])
        XCTAssertEqual(items.map(\.isBookmarked), [false, false, true])
    }

    func testExtractsMultiSpeakerRoomTurnsAndSkipsPassSignals() {
        let messages = [
            RoomMessage(messageId: "r1", roomId: "room-1", senderRole: .user, content: "Start discussion"),
            RoomMessage(messageId: "r-pass", roomId: "room-1", senderRole: .assistant, senderBotId: "bot-a", content: "(pass)"),
            RoomMessage(messageId: "r2", roomId: "room-1", senderRole: .assistant, senderBotId: "bot-a", content: "Alpha opinion"),
            RoomMessage(messageId: "r3", roomId: "room-1", senderRole: .assistant, senderBotId: "bot-b", content: "Beta failed", status: "failed"),
            RoomMessage(messageId: "r4", roomId: "room-1", senderRole: .system, content: "Room paused")
        ]
        let names = ["bot-a": "Alpha", "bot-b": "Beta"]

        let items = TurnJumpRailItem.fromRoomMessages(
            messages,
            speakerName: { message in
                message.senderBotId.flatMap { names[$0] } ?? "봇"
            },
            bookmarkedIds: ["r2"]
        )

        XCTAssertEqual(items.map(\.id), ["r1", "r2", "r3", "r4"])
        XCTAssertEqual(items.map(\.turnIndex), [0, 1, 2, 3])
        XCTAssertEqual(items.map(\.speakerLabel), ["나", "Alpha", "Beta", "시스템"])
        XCTAssertEqual(items.map(\.hasError), [false, false, true, false])
        XCTAssertEqual(items.map(\.isBookmarked), [false, true, false, false])
    }

    func testBookmarkTogglePersistsAndIsolatesScopes() {
        let storageKey = "turnjump.isolation"
        let store = TurnJumpBookmarkStore(userDefaults: defaults, storageKey: storageKey)
        let sessionScope = TurnJumpScope.session("shared-id")
        let botScope = TurnJumpScope.bot("shared-id")
        let roomScope = TurnJumpScope.room("shared-id")

        XCTAssertEqual(sessionScope.storageKey, "session:shared-id")
        XCTAssertEqual(botScope.storageKey, "bot:shared-id")
        XCTAssertEqual(roomScope.storageKey, "room:shared-id")

        XCTAssertTrue(store.toggle(scope: sessionScope, turnId: "t1"))
        XCTAssertTrue(store.toggle(scope: botScope, turnId: "t1"))
        XCTAssertFalse(store.isBookmarked(scope: roomScope, turnId: "t1"))

        XCTAssertFalse(store.toggle(scope: botScope, turnId: "t1"))
        XCTAssertTrue(store.isBookmarked(scope: sessionScope, turnId: "t1"))
        XCTAssertFalse(store.isBookmarked(scope: botScope, turnId: "t1"))

        let reloaded = TurnJumpBookmarkStore(userDefaults: defaults, storageKey: storageKey)
        XCTAssertEqual(reloaded.bookmarkedIds(for: sessionScope), ["t1"])
        XCTAssertTrue(reloaded.bookmarkedIds(for: botScope).isEmpty)
        XCTAssertTrue(reloaded.bookmarkedIds(for: roomScope).isEmpty)
    }

    func testBookmarkStoreEvictsOldestPerScopeAndGlobally() {
        let storageKey = "turnjump.caps"
        let store = TurnJumpBookmarkStore(
            userDefaults: defaults,
            storageKey: storageKey,
            maxEntriesPerScope: 2,
            maxTotalEntries: 3
        )
        let s1 = TurnJumpScope.session("s1")
        let s2 = TurnJumpScope.bot("b1")

        store.setBookmarked(true, scope: s1, turnId: "a")
        store.setBookmarked(true, scope: s1, turnId: "b")
        store.setBookmarked(true, scope: s1, turnId: "c")

        XCTAssertFalse(store.isBookmarked(scope: s1, turnId: "a"))
        XCTAssertEqual(store.bookmarkedIds(for: s1), ["b", "c"])

        store.setBookmarked(true, scope: s2, turnId: "x")
        store.setBookmarked(true, scope: s2, turnId: "y")

        XCTAssertEqual(store.totalCount, 3)
        XCTAssertFalse(store.isBookmarked(scope: s1, turnId: "b"))
        XCTAssertTrue(store.isBookmarked(scope: s1, turnId: "c"))
        XCTAssertEqual(store.bookmarkedIds(for: s2), ["x", "y"])
    }

    func testBookmarkStoreClearsScopeAndAuthRevocationAndCorruptedData() {
        let storageKey = "turnjump.auth"
        defaults.set(Data("not-json".utf8), forKey: storageKey)
        let recovered = TurnJumpBookmarkStore(userDefaults: defaults, storageKey: storageKey)
        XCTAssertEqual(recovered.totalCount, 0)
        XCTAssertNil(defaults.data(forKey: storageKey))

        let sessionScope = TurnJumpScope.session("s1")
        let roomScope = TurnJumpScope.room("r1")
        recovered.setBookmarked(true, scope: sessionScope, turnId: "m1")
        recovered.setBookmarked(true, scope: roomScope, turnId: "m2")
        let revisionBeforeClear = recovered.revision

        recovered.clear(scope: sessionScope)
        XCTAssertFalse(recovered.hasEntries(for: sessionScope))
        XCTAssertTrue(recovered.isBookmarked(scope: roomScope, turnId: "m2"))
        XCTAssertGreaterThan(recovered.revision, revisionBeforeClear)

        let revisionBeforeRevoke = recovered.revision
        recovered.handleAuthRevocation()
        XCTAssertEqual(recovered.totalCount, 0)
        XCTAssertNil(defaults.data(forKey: storageKey))
        XCTAssertGreaterThan(recovered.revision, revisionBeforeRevoke)
    }

    func testNavigationFiltersBookmarkedAndClampsPrevNextSteps() {
        let items = [
            TurnJumpRailItem(id: "t0", turnIndex: 0, preview: "zero", speakerLabel: "나", isBookmarked: false),
            TurnJumpRailItem(id: "t1", turnIndex: 1, preview: "one", speakerLabel: "봇", isBookmarked: true),
            TurnJumpRailItem(id: "t2", turnIndex: 2, preview: "two", speakerLabel: "나", isBookmarked: false),
            TurnJumpRailItem(id: "t3", turnIndex: 3, preview: "three", speakerLabel: "봇", isBookmarked: true)
        ]

        XCTAssertEqual(TurnJumpRailNavigation.filteredItems(items, bookmarkedOnly: true).map(\.id), ["t1", "t3"])
        XCTAssertEqual(TurnJumpRailNavigation.stepTarget(in: items, currentId: "t0", delta: -1)?.id, "t0")
        XCTAssertEqual(TurnJumpRailNavigation.stepTarget(in: items, currentId: "t3", delta: 1)?.id, "t3")
        XCTAssertFalse(TurnJumpRailNavigation.canStep(in: items, currentId: "t0", delta: -1))
        XCTAssertFalse(TurnJumpRailNavigation.canStep(in: items, currentId: "t3", delta: 1))
        XCTAssertTrue(TurnJumpRailNavigation.canStep(in: items, currentId: "t1", delta: 1))

        XCTAssertEqual(
            TurnJumpRailNavigation.stepTarget(in: items, currentId: "t2", delta: 1, bookmarkedOnly: true)?.id,
            "t3"
        )
        XCTAssertEqual(
            TurnJumpRailNavigation.stepTarget(in: items, currentId: "t2", delta: -1, bookmarkedOnly: true)?.id,
            "t1"
        )
        XCTAssertEqual(
            TurnJumpRailNavigation.stepTarget(in: items, currentId: "t3", delta: 1, bookmarkedOnly: true)?.id,
            "t3"
        )
        XCTAssertFalse(TurnJumpRailNavigation.canStep(in: items, currentId: "t1", delta: -1, bookmarkedOnly: true))
        XCTAssertFalse(TurnJumpRailNavigation.canStep(in: items, currentId: "t3", delta: 1, bookmarkedOnly: true))
    }

    func testSanitizedPreviewAndTickSamplingBounds() {
        let preview = TurnJumpRailNavigation.sanitizedPreview("  Hello\u{0007}\n\t  world  ", maxChars: 8)
        XCTAssertEqual(preview, "Hello wo…")

        XCTAssertEqual(TurnJumpRailNavigation.itemIndex(for: -0.5, count: 5), 0)
        XCTAssertEqual(TurnJumpRailNavigation.itemIndex(for: 0.99, count: 5), 4)
        XCTAssertEqual(TurnJumpRailNavigation.itemIndex(for: 1.5, count: 5), 4)

        let sampled = TurnJumpRailNavigation.displayTickIndices(totalCount: 100, maxTicks: 24)
        XCTAssertEqual(sampled.count, 24)
        XCTAssertEqual(sampled.first, 0)
        XCTAssertEqual(sampled.last, 99)

        XCTAssertNil(TurnJumpRailNavigation.sampledItemIndex(for: 0.5, tickIndices: []))
        for slot in 0..<sampled.count {
            let centerY = (CGFloat(slot) + 0.5) / CGFloat(sampled.count)
            XCTAssertEqual(
                TurnJumpRailNavigation.sampledItemIndex(for: centerY, tickIndices: sampled),
                sampled[slot]
            )
        }
        XCTAssertEqual(TurnJumpRailNavigation.sampledItemIndex(for: -0.2, tickIndices: sampled), sampled.first)
        XCTAssertEqual(TurnJumpRailNavigation.sampledItemIndex(for: 1.2, tickIndices: sampled), sampled.last)
    }

    func testBookmarkedOnlyDirectionalSteppingReturnsNilAtUnbookmarkedBoundaries() {
        let items = [
            TurnJumpRailItem(id: "t0", turnIndex: 0, preview: "before", speakerLabel: "나", isBookmarked: false),
            TurnJumpRailItem(id: "t1", turnIndex: 1, preview: "first-bm", speakerLabel: "봇", isBookmarked: true),
            TurnJumpRailItem(id: "t2", turnIndex: 2, preview: "middle", speakerLabel: "나", isBookmarked: false),
            TurnJumpRailItem(id: "t3", turnIndex: 3, preview: "last-bm", speakerLabel: "봇", isBookmarked: true),
            TurnJumpRailItem(id: "t4", turnIndex: 4, preview: "after", speakerLabel: "나", isBookmarked: false)
        ]

        XCTAssertNil(TurnJumpRailNavigation.stepTarget(in: items, currentId: "t4", delta: 1, bookmarkedOnly: true))
        XCTAssertFalse(TurnJumpRailNavigation.canStep(in: items, currentId: "t4", delta: 1, bookmarkedOnly: true))
        XCTAssertEqual(TurnJumpRailNavigation.stepTarget(in: items, currentId: "t4", delta: -1, bookmarkedOnly: true)?.id, "t3")
        XCTAssertTrue(TurnJumpRailNavigation.canStep(in: items, currentId: "t4", delta: -1, bookmarkedOnly: true))

        XCTAssertNil(TurnJumpRailNavigation.stepTarget(in: items, currentId: "t0", delta: -1, bookmarkedOnly: true))
        XCTAssertFalse(TurnJumpRailNavigation.canStep(in: items, currentId: "t0", delta: -1, bookmarkedOnly: true))
        XCTAssertEqual(TurnJumpRailNavigation.stepTarget(in: items, currentId: "t0", delta: 1, bookmarkedOnly: true)?.id, "t1")
        XCTAssertTrue(TurnJumpRailNavigation.canStep(in: items, currentId: "t0", delta: 1, bookmarkedOnly: true))
    }

    func testConnectionBoundaryPreservesColdLaunchAndWipesOnHostSwitchDisconnectOrAuthRevocation() {
        let storageKey = "turnjump.boundary"
        let scope = TurnJumpScope.session("s1")
        let initialStore = TurnJumpBookmarkStore(userDefaults: defaults, storageKey: storageKey)
        initialStore.syncHost(profileId: "host-a", environmentId: "env-1")
        initialStore.setBookmarked(true, scope: scope, turnId: "t1")

        let coldStore = TurnJumpBookmarkStore(userDefaults: defaults, storageKey: storageKey)
        AppStores.syncBookmarksForConnectionBoundary(
            from: ConnectionBoundaryTracker(),
            to: ConnectionBoundaryTracker(lastProfileId: nil, lastEnvironmentId: nil, lastRequiresRepair: false),
            bookmarkStore: coldStore
        )
        XCTAssertTrue(coldStore.isBookmarked(scope: scope, turnId: "t1"))

        AppStores.syncBookmarksForConnectionBoundary(
            from: ConnectionBoundaryTracker(),
            to: ConnectionBoundaryTracker(lastProfileId: "host-a", lastEnvironmentId: "env-1", lastRequiresRepair: false),
            bookmarkStore: coldStore
        )
        XCTAssertTrue(coldStore.isBookmarked(scope: scope, turnId: "t1"))

        let coldMismatchStore = TurnJumpBookmarkStore(userDefaults: defaults, storageKey: storageKey)
        AppStores.syncBookmarksForConnectionBoundary(
            from: ConnectionBoundaryTracker(),
            to: ConnectionBoundaryTracker(lastProfileId: "host-b", lastEnvironmentId: "env-1", lastRequiresRepair: false),
            bookmarkStore: coldMismatchStore
        )
        XCTAssertEqual(coldMismatchStore.totalCount, 0)

        let hostSwitchStore = TurnJumpBookmarkStore(userDefaults: defaults, storageKey: storageKey)
        hostSwitchStore.syncHost(profileId: "host-a", environmentId: "env-1")
        hostSwitchStore.setBookmarked(true, scope: scope, turnId: "t2")
        AppStores.syncBookmarksForConnectionBoundary(
            from: ConnectionBoundaryTracker(lastProfileId: "host-a", lastEnvironmentId: "env-1", lastRequiresRepair: false),
            to: ConnectionBoundaryTracker(lastProfileId: "host-b", lastEnvironmentId: "env-1", lastRequiresRepair: false),
            bookmarkStore: hostSwitchStore
        )
        XCTAssertEqual(hostSwitchStore.totalCount, 0)

        hostSwitchStore.setBookmarked(true, scope: scope, turnId: "t3")
        AppStores.syncBookmarksForConnectionBoundary(
            from: ConnectionBoundaryTracker(lastProfileId: "host-b", lastEnvironmentId: "env-1", lastRequiresRepair: false),
            to: ConnectionBoundaryTracker(lastProfileId: nil, lastEnvironmentId: nil, lastRequiresRepair: false),
            bookmarkStore: hostSwitchStore
        )
        XCTAssertEqual(hostSwitchStore.totalCount, 0)

        hostSwitchStore.syncHost(profileId: "host-b", environmentId: "env-1")
        hostSwitchStore.setBookmarked(true, scope: scope, turnId: "t4")
        AppStores.syncBookmarksForConnectionBoundary(
            from: ConnectionBoundaryTracker(lastProfileId: "host-b", lastEnvironmentId: "env-1", lastRequiresRepair: false),
            to: ConnectionBoundaryTracker(lastProfileId: "host-b", lastEnvironmentId: "env-1", lastRequiresRepair: true),
            bookmarkStore: hostSwitchStore
        )
        XCTAssertEqual(hostSwitchStore.totalCount, 0)
    }

    func testSyncHostDiscardsOwnerlessLegacyBookmarksAndRecordsNewOwner() {
        let storageKey = "turnjump.legacy-ownerless"
        let scope = TurnJumpScope.session("s1")

        let legacyArrayData = Data(#"[{"scopeKey":"session:s1","turnId":"legacy-1"}]"#.utf8)
        defaults.set(legacyArrayData, forKey: storageKey)
        let legacyStore = TurnJumpBookmarkStore(userDefaults: defaults, storageKey: storageKey)
        XCTAssertEqual(legacyStore.totalCount, 1)
        let legacyRevision = legacyStore.revision
        legacyStore.syncHost(profileId: "host-a", environmentId: "env-1")
        XCTAssertEqual(legacyStore.totalCount, 0)
        XCTAssertFalse(legacyStore.isBookmarked(scope: scope, turnId: "legacy-1"))
        XCTAssertNil(defaults.data(forKey: storageKey))
        XCTAssertGreaterThan(legacyStore.revision, legacyRevision)

        legacyStore.setBookmarked(true, scope: scope, turnId: "owned-1")
        let reloadedSameHost = TurnJumpBookmarkStore(userDefaults: defaults, storageKey: storageKey)
        reloadedSameHost.syncHost(profileId: "host-a", environmentId: "env-1")
        XCTAssertTrue(reloadedSameHost.isBookmarked(scope: scope, turnId: "owned-1"))

        let nullOwnerPayload = Data(#"{"owner":null,"entries":[{"scopeKey":"session:s1","turnId":"null-owner-1"}]}"#.utf8)
        defaults.set(nullOwnerPayload, forKey: storageKey)
        let nullOwnerStore = TurnJumpBookmarkStore(userDefaults: defaults, storageKey: storageKey)
        XCTAssertEqual(nullOwnerStore.totalCount, 1)
        AppStores.syncBookmarksForConnectionBoundary(
            from: ConnectionBoundaryTracker(),
            to: ConnectionBoundaryTracker(lastProfileId: "host-a", lastEnvironmentId: "env-1", lastRequiresRepair: false),
            bookmarkStore: nullOwnerStore
        )
        XCTAssertEqual(nullOwnerStore.totalCount, 0)
        XCTAssertNil(defaults.data(forKey: storageKey))

        let emptyStore = TurnJumpBookmarkStore(userDefaults: defaults, storageKey: "turnjump.empty-owner")
        let emptyRevision = emptyStore.revision
        emptyStore.syncHost(profileId: "host-a", environmentId: "env-1")
        XCTAssertEqual(emptyStore.totalCount, 0)
        XCTAssertEqual(emptyStore.revision, emptyRevision)
    }

    func testSessionAndRoomGuardsIgnoreStaleIds() {
        var staleState = ProjectSessionState(sessionId: "session-a")
        staleState.messages = [
            ProjectSessionMessage(id: "a1", role: .user, content: "Stale A"),
            ProjectSessionMessage(id: "a2", role: .assistant, content: "Reply A")
        ]
        staleState.accessState = .unavailable(statusCode: 403, code: "forbidden")
        staleState.isDeleted = true

        let switched = ProjectSessionView.turnJumpRailSnapshot(
            for: "session-b",
            state: staleState,
            sessionScope: .standard
        )
        XCTAssertTrue(switched.items.isEmpty)
        XCTAssertFalse(switched.isScopeRevoked)

        let matchingUnavailable = ProjectSessionView.turnJumpRailSnapshot(
            for: "session-a",
            state: staleState,
            sessionScope: .standard
        )
        XCTAssertTrue(matchingUnavailable.isScopeRevoked)

        var healthyState = ProjectSessionState(sessionId: "session-b")
        healthyState.messages = [
            ProjectSessionMessage(id: "b1", role: .user, content: "Hello B"),
            ProjectSessionMessage(id: "b2", role: .user, content: "Queued B", turnState: .queued),
            ProjectSessionMessage(id: "b3", role: .assistant, content: "Reply B")
        ]
        let healthy = ProjectSessionView.turnJumpRailSnapshot(
            for: "session-b",
            state: healthyState,
            sessionScope: .standard
        )
        XCTAssertEqual(healthy.items.map(\.id), ["b1", "b3"])
        XCTAssertFalse(healthy.isScopeRevoked)

        let nilScope = ProjectSessionView.turnJumpRailSnapshot(
            for: "session-b",
            state: healthyState,
            sessionScope: nil
        )
        XCTAssertTrue(nilScope.isScopeRevoked)

        let staleRoom = RoomSummary(
            id: "room-a",
            name: "Room A",
            mode: "open",
            state: "idle",
            memberCount: 1,
            maxHops: 4,
            messages: [
                RoomMessage(messageId: "rm-1", roomId: "room-a", senderRole: .user, content: "Hi")
            ]
        )
        XCTAssertTrue(RoomDetailView.turnJumpRailItems(room: staleRoom, roomId: "room-b", botById: [:]).isEmpty)
        XCTAssertEqual(RoomDetailView.turnJumpRailItems(room: staleRoom, roomId: "room-a", botById: [:]).map(\.id), ["rm-1"])
    }

    func testTurnJumpRailVisibilityRespectsTouchAndSizeBoundaries() {
        XCTAssertFalse(TurnJumpRail.shouldShow(isTouchOnly: true, bodySize: CGSize(width: 1440, height: 900), turnCount: 5))
        XCTAssertFalse(TurnJumpRail.shouldShow(isTouchOnly: false, bodySize: CGSize(width: 791, height: 122), turnCount: 2))
        XCTAssertFalse(TurnJumpRail.shouldShow(isTouchOnly: false, bodySize: CGSize(width: 792, height: 121), turnCount: 2))
        XCTAssertFalse(TurnJumpRail.shouldShow(isTouchOnly: false, bodySize: CGSize(width: 792, height: 122), turnCount: 1))
        XCTAssertTrue(TurnJumpRail.shouldShow(isTouchOnly: false, bodySize: CGSize(width: 792, height: 122), turnCount: 2))
        XCTAssertTrue(TurnJumpRail.shouldShow(isTouchOnly: false, bodySize: CGSize(width: 1440, height: 900), turnCount: 4))
    }
}
