import Foundation
import XCTest
@testable import AgentFlowFeatures

private actor UpdateFeed: AppUpdateChecker {
    private var answer: Result<OfficialReleaseMetadata, AppUpdateFailure>

    init(_ answer: Result<OfficialReleaseMetadata, AppUpdateFailure>) {
        self.answer = answer
    }

    func set(_ answer: Result<OfficialReleaseMetadata, AppUpdateFailure>) {
        self.answer = answer
    }

    func checkForUpdates(installed: InstalledAppIdentity) async -> Result<OfficialReleaseMetadata, AppUpdateFailure> {
        answer
    }
}

@MainActor
final class AppUpdateHiddenVersionTests: XCTestCase {
    private let installed = InstalledAppIdentity(version: "1.0.0", build: "20", channel: .appStore)

    private func release(_ version: String, _ build: String) -> Result<OfficialReleaseMetadata, AppUpdateFailure> {
        .success(OfficialReleaseMetadata(
            productId: InstalledAppIdentity.iosProductId,
            platform: InstalledAppIdentity.iosPlatform,
            channel: .appStore,
            latestVersion: version,
            latestBuild: build,
            summary: ""
        ))
    }

    private func emptyDefaults(_ name: String = #function) throws -> UserDefaults {
        let suite = "AppUpdateHiddenVersionTests.\(name)"
        let defaults = try XCTUnwrap(UserDefaults(suiteName: suite))
        defaults.removePersistentDomain(forName: suite)
        addTeardownBlock { UserDefaults.standard.removePersistentDomain(forName: suite) }
        return defaults
    }

    private func check(_ store: AppUpdateStore) async throws {
        store.send(.check(isOnline: true))
        var waits = 0
        while store.state.phase == .checking, waits < 400 {
            try await Task.sleep(nanoseconds: 5_000_000)
            waits += 1
        }
        XCTAssertNotEqual(store.state.phase, .checking)
    }

    private func openApp(_ feed: UpdateFeed, _ defaults: UserDefaults) async throws -> AppUpdateStore {
        let store = AppUpdateStoreFactory.make(installed: installed, checker: feed, defaults: defaults)
        try await check(store)
        return store
    }

    func testAHiddenVersionStaysHiddenAfterTheAppIsOpenedAgain() async throws {
        let defaults = try emptyDefaults()
        let feed = UpdateFeed(release("1.1.0", "25"))
        try await openApp(feed, defaults).send(.toggleDeferCurrentVersion)

        let reopened = try await openApp(feed, defaults)

        XCTAssertTrue(reopened.state.isDeferredForAvailableVersion)
        XCTAssertFalse(reopened.state.showsHomeNotice)
    }

    func testANewerVersionIsAnnouncedAndForgetsTheHiddenOne() async throws {
        let defaults = try emptyDefaults()
        let feed = UpdateFeed(release("1.1.0", "25"))
        try await openApp(feed, defaults).send(.toggleDeferCurrentVersion)

        await feed.set(release("1.1.0", "26"))
        let newer = try await openApp(feed, defaults)
        XCTAssertTrue(newer.state.showsHomeNotice)

        await feed.set(release("1.1.0", "25"))
        let older = try await openApp(feed, defaults)
        XCTAssertTrue(older.state.showsHomeNotice)
    }

    func testUndoingTheHideLastsAfterTheAppIsOpenedAgain() async throws {
        let defaults = try emptyDefaults()
        let feed = UpdateFeed(release("1.1.0", "25"))
        try await openApp(feed, defaults).send(.toggleDeferCurrentVersion)

        let reopened = try await openApp(feed, defaults)
        XCTAssertTrue(reopened.state.isDeferredForAvailableVersion)
        reopened.send(.toggleDeferCurrentVersion)

        let again = try await openApp(feed, defaults)
        XCTAssertTrue(again.state.showsHomeNotice)
    }

    func testAFailedCheckOrTheSameVersionAgainKeepsItHidden() async throws {
        let defaults = try emptyDefaults()
        let feed = UpdateFeed(release("1.1.0", "25"))
        try await openApp(feed, defaults).send(.toggleDeferCurrentVersion)

        await feed.set(.failure(.requestFailed("offline")))
        let app = try await openApp(feed, defaults)
        await feed.set(release("1.0.0", "20"))
        try await check(app)
        await feed.set(release("1.1.0", "25"))
        try await check(app)

        XCTAssertFalse(app.state.showsHomeNotice)
        let reopened = try await openApp(feed, defaults)
        XCTAssertFalse(reopened.state.showsHomeNotice)
    }

    func testAStoredValueThatCannotBeReadShowsTheNoticeAndDoesNotStopTheApp() async throws {
        let defaults = try emptyDefaults()
        defaults.set(Data([0xFF]), forKey: "app.updates.deferredVersion")

        let app = try await openApp(UpdateFeed(release("1.1.0", "25")), defaults)

        XCTAssertTrue(app.state.showsHomeNotice)
    }
}
