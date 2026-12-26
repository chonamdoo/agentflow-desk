import AgentFlowData
import AgentFlowDesignSystem
import AgentFlowDomain
import Foundation
import Network
import os
import SwiftUI
import XCTest
@testable import AgentFlowFeatures
#if os(macOS)
import AppKit
#endif

final class AppUpdateAndComposerTests: XCTestCase {

    func testReducerBlocksDuplicateChecksDropsLateAndNonCheckingResponsesAndRejectsTargetMismatch() {
        let reducer = AppUpdateReducer()
        let installed = InstalledAppIdentity(version: "1.0.0", build: "20", channel: .appStore)
        let initial = AppUpdateState(installed: installed)

        let unsolicitedMeta = OfficialReleaseMetadata(
            productId: InstalledAppIdentity.iosProductId,
            platform: InstalledAppIdentity.iosPlatform,
            channel: .appStore,
            latestVersion: "1.1.0",
            summary: "Should be ignored while idle"
        )
        let ignoredWhileIdle = reducer.reduce(
            state: initial,
            intent: .received(.success(unsolicitedMeta), generation: 0)
        )
        XCTAssertEqual(ignoredWhileIdle.state.phase, .idle)

        let firstCheck = reducer.reduce(state: initial, intent: .check(isOnline: true))
        XCTAssertEqual(firstCheck.state.phase, .checking)
        XCTAssertEqual(firstCheck.state.activeGeneration, 1)
        XCTAssertEqual(firstCheck.effects, [.fetchRelease(installed: installed, generation: 1)])
        XCTAssertFalse(firstCheck.state.canStartCheck)

        let duplicateCheck = reducer.reduce(state: firstCheck.state, intent: .check(isOnline: true))
        XCTAssertTrue(duplicateCheck.effects.isEmpty)
        XCTAssertEqual(duplicateCheck.state.activeGeneration, 1)

        let serverPayload = OfficialReleaseMetadata(
            productId: "agentflow-desk",
            platform: "macos",
            channel: .appStore,
            latestVersion: "9.9.9",
            summary: "Remote desk server version must never be treated as iOS app version."
        )
        let mismatched = reducer.reduce(
            state: firstCheck.state,
            intent: .received(.success(serverPayload), generation: 1)
        )
        if case .error(.targetMismatch) = mismatched.state.phase {
        } else {
            XCTFail("Expected targetMismatch error for non-iOS payload")
        }
        XCTAssertFalse(mismatched.state.showsHomeNotice)
        XCTAssertFalse(mismatched.state.hasApplyGuideAction)

        let duplicateDeliveryAfterError = reducer.reduce(
            state: mismatched.state,
            intent: .received(.success(unsolicitedMeta), generation: 1)
        )
        XCTAssertEqual(duplicateDeliveryAfterError.state.phase, mismatched.state.phase)

        let secondCheck = reducer.reduce(state: mismatched.state, intent: .check(isOnline: true))
        XCTAssertEqual(secondCheck.state.activeGeneration, 2)

        let staleMeta = OfficialReleaseMetadata(
            productId: InstalledAppIdentity.iosProductId,
            platform: InstalledAppIdentity.iosPlatform,
            channel: .appStore,
            latestVersion: "1.1.0",
            summary: "Stale response"
        )
        let ignoredLate = reducer.reduce(
            state: secondCheck.state,
            intent: .received(.success(staleMeta), generation: 1)
        )
        XCTAssertEqual(ignoredLate.state.phase, .checking)
        XCTAssertNil(ignoredLate.state.lastSuccessfulCheck)
    }

    func testContextKeyKeepsRoomBotAndConversationWithSameIdentifierSeparate() {
        XCTAssertEqual(ComposerUsageSource.sessionID(for: .session("42"), roomID: nil), "42")
        XCTAssertEqual(ComposerUsageSource.sessionID(for: .bot("42"), roomID: nil), "bot:42")
        XCTAssertEqual(ComposerUsageSource.sessionID(for: .bot("42"), roomID: "42"), "room:42")
        XCTAssertNil(ComposerUsageSource.sessionID(for: .bot(""), roomID: nil))
        XCTAssertNil(ComposerUsageSource.sessionID(for: nil, roomID: ""))
        XCTAssertNil(ComposerUsageSource.sessionID(for: nil, roomID: nil))
    }

    func testContextUsageSeparatesUnknownAndObservedZero() throws {
        let decoder = JSONDecoder()
        let unknown = try decoder.decode(ComposerUsage.self, from: Data(#"{"usageStatus":"unknown","usedPercent":0}"#.utf8))
        XCTAssertNil(unknown.percent)
        let zero = try decoder.decode(ComposerUsage.self, from: Data(#"{"usageStatus":"observed","usedTokens":0,"usedPercent":0}"#.utf8))
        XCTAssertEqual(zero.percent, 0)
    }

    private func stubSession(
        handler: @escaping @Sendable (URLRequest) throws -> (Int, Data)
    ) -> URLSession {
        AppUpdateLookupURLProtocol.configure(handler)
        let config = URLSessionConfiguration.ephemeral
        config.protocolClasses = [AppUpdateLookupURLProtocol.self]
        return URLSession(configuration: config)
    }

    func testAppStoreLookupUpdateCheckerHandlesOfficialResponsesAndFailures() async {
        let installed = InstalledAppIdentity(version: "1.0.0", build: "20", channel: .appStore)
        let fixedNow = Date(timeIntervalSince1970: 1_765_000_000)

        let publishedJSON = Data("""
        {
          "resultCount": 1,
          "results": [
            {
              "bundleId": "app.agentflow.ios",
              "version": "1.2.0",
              "releaseNotes": "안정성 개선\\n알림 속도 향상"
            }
          ]
        }
        """.utf8)
        let availableChecker = AppStoreLookupUpdateChecker(
            bundleId: "app.agentflow.ios",
            countryCode: "KR",
            session: stubSession { request in
                XCTAssertEqual(request.url?.host, "itunes.apple.com")
                XCTAssertEqual(request.url?.path, "/lookup")
                let items = URLComponents(url: request.url!, resolvingAgainstBaseURL: false)?.queryItems ?? []
                XCTAssertEqual(items.first(where: { $0.name == "bundleId" })?.value, "app.agentflow.ios")
                XCTAssertEqual(items.first(where: { $0.name == "country" })?.value, "kr")
                return (200, publishedJSON)
            },
            now: { fixedNow }
        )
        let availableResult = await availableChecker.checkForUpdates(installed: installed)
        switch availableResult {
        case .success(let meta):
            XCTAssertEqual(meta.latestVersion, "1.2.0")
            XCTAssertEqual(meta.releaseNotes, ["안정성 개선", "알림 속도 향상"])
            XCTAssertEqual(meta.channel, .appStore)
            XCTAssertEqual(meta.storeAvailability, .unverified)
            XCTAssertEqual(meta.checkedAt, fixedNow)
        case .failure(let failure):
            XCTFail("Expected success, got \(failure)")
        }

        let reducer = AppUpdateReducer()
        let checking = reducer.reduce(state: AppUpdateState(installed: installed), intent: .check(isOnline: true)).state
        let availableState = reducer.reduce(state: checking, intent: .received(availableResult, generation: 1)).state
        XCTAssertEqual(availableState.availableSnapshot?.latestVersion, "1.2.0")
        XCTAssertEqual(availableState.installed.version, "1.0.0")

        let unpublishedChecker = AppStoreLookupUpdateChecker(
            bundleId: "app.agentflow.ios",
            countryCode: "KR",
            session: stubSession { _ in (200, Data(#"{"resultCount":0,"results":[]}"#.utf8)) }
        )
        let unpublishedResult = await unpublishedChecker.checkForUpdates(installed: installed)
        XCTAssertEqual(unpublishedResult, .failure(.unconfiguredFeed))
        XCTAssertEqual(AppUpdateFailure.unconfiguredFeed.headlineKo, "스토어 버전을 확인할 수 없어요")

        let mismatchChecker = AppStoreLookupUpdateChecker(
            bundleId: "app.agentflow.ios",
            countryCode: "KR",
            session: stubSession { _ in
                (200, Data(#"{"resultCount":1,"results":[{"bundleId":"com.other.app","version":"9.9.9"}]}"#.utf8))
            }
        )
        let mismatchResult = await mismatchChecker.checkForUpdates(installed: installed)
        XCTAssertEqual(mismatchResult, .failure(.targetMismatch(expected: "app.agentflow.ios", actual: "com.other.app")))

        let unreadableChecker = AppStoreLookupUpdateChecker(
            bundleId: "app.agentflow.ios",
            countryCode: "KR",
            session: stubSession { _ in
                (200, Data(#"{"resultCount":1,"results":[{"bundleId":"app.agentflow.ios","version":"beta"}]}"#.utf8))
            }
        )
        let unreadableResult = await unreadableChecker.checkForUpdates(installed: installed)
        XCTAssertEqual(unreadableResult, .failure(.unreadableVersion(latest: "beta", current: "1.0.0")))

        let serverErrorChecker = AppStoreLookupUpdateChecker(
            bundleId: "app.agentflow.ios",
            countryCode: "KR",
            session: stubSession { _ in (503, Data()) }
        )
        let serverErrorResult = await serverErrorChecker.checkForUpdates(installed: installed)
        XCTAssertEqual(serverErrorResult, .failure(.requestFailed("App Store 응답을 받지 못했어요 (HTTP 503).")))

        let offlineChecker = AppStoreLookupUpdateChecker(
            bundleId: "app.agentflow.ios",
            countryCode: "KR",
            session: stubSession { _ in throw URLError(.notConnectedToInternet) }
        )
        let offlineResult = await offlineChecker.checkForUpdates(installed: installed)
        XCTAssertEqual(offlineResult, .failure(.offline))

        let devChecker = AppStoreLookupUpdateChecker(
            bundleId: "app.agentflow.ios",
            countryCode: "KR",
            session: stubSession { _ in
                XCTFail("Non-App-Store channel must not call App Store lookup")
                return (200, publishedJSON)
            }
        )
        let devInstalled = InstalledAppIdentity(version: "1.0.0", build: "20", channel: .development)
        let devResult = await devChecker.checkForUpdates(installed: devInstalled)
        XCTAssertEqual(devResult, .failure(.unconfiguredFeed))
        let tfInstalled = InstalledAppIdentity(version: "1.0.0", build: "20", channel: .testFlight)
        let tfResult = await devChecker.checkForUpdates(installed: tfInstalled)
        XCTAssertEqual(tfResult, .failure(.unconfiguredFeed))
    }

    @MainActor
    func testAppUpdateStoreFactoryWiresCacheBypassLookupCheckerEndToEnd() async throws {
        let installed = InstalledAppIdentity(version: "1.0.0", build: "20", channel: .appStore)
        let bundleIdFromMain = Bundle.main.bundleIdentifier?.trimmingCharacters(in: .whitespacesAndNewlines)
        let hasMainBundleId = (bundleIdFromMain?.isEmpty == false)
        let expectedBundleId = hasMainBundleId ? (bundleIdFromMain ?? "app.agentflow.ios") : "app.agentflow.ios"
        let publishedJSON = Data("""
        {"resultCount":1,"results":[{"bundleId":"\(expectedBundleId)","version":"1.2.0","releaseNotes":"Fix"}]}
        """.utf8)
        let requestCount = OSAllocatedUnfairLock(initialState: 0)
        AppUpdateLookupURLProtocol.configure { request in
            XCTAssertEqual(request.url?.host, "itunes.apple.com")
            XCTAssertEqual(request.url?.path, "/lookup")
            XCTAssertEqual(request.cachePolicy, .reloadIgnoringLocalCacheData)
            let items = URLComponents(url: request.url!, resolvingAgainstBaseURL: false)?.queryItems ?? []
            XCTAssertEqual(items.first(where: { $0.name == "bundleId" })?.value, expectedBundleId)
            requestCount.withLock { $0 += 1 }
            return (200, publishedJSON)
        }
        URLProtocol.registerClass(AppUpdateLookupURLProtocol.self)
        defer { URLProtocol.unregisterClass(AppUpdateLookupURLProtocol.self) }

        let suiteName = "app-update-factory-\(UUID().uuidString)"
        let defaults = try XCTUnwrap(UserDefaults(suiteName: suiteName))
        defer { defaults.removePersistentDomain(forName: suiteName) }

        let store: AppUpdateStore
        if hasMainBundleId {
            store = AppUpdateStoreFactory.make(installed: installed, defaults: defaults)
        } else {
            store = AppUpdateStoreFactory.make(
                installed: installed,
                checker: AppStoreLookupUpdateChecker(bundleId: expectedBundleId, countryCode: "KR"),
                defaults: defaults
            )
        }
        store.send(.check(isOnline: true))
        for _ in 0..<50 {
            if case .available(let snapshot) = store.state.phase {
                XCTAssertEqual(snapshot.latestVersion, "1.2.0")
                XCTAssertEqual(requestCount.withLock { $0 }, 1)
                return
            }
            try await Task.sleep(for: .milliseconds(20))
        }
        XCTFail("Expected .available(1.2.0) from AppUpdateStoreFactory.make, got \(store.state.phase)")
    }

    #if os(macOS)
    @MainActor
    func testCaptureAppUpdateCardSnapshotsIfRequested() throws {
        guard let outputDir = ProcessInfo.processInfo.environment["AF_CAPTURE_APP_UPDATE_DIR"],
              !outputDir.isEmpty else {
            return
        }
        let dirURL = URL(fileURLWithPath: outputDir, isDirectory: true)
        try FileManager.default.createDirectory(at: dirURL, withIntermediateDirectories: true)

        let installed = InstalledAppIdentity(version: "1.0.0", build: "20", channel: .appStore)
        let unknownState = AppUpdateState(installed: installed, phase: .error(.unconfiguredFeed))
        let availableSnap = AppUpdateSnapshot(
            installed: installed,
            latestVersion: "1.2.0",
            summary: "App Store에 1.2.0 버전이 등록되어 있어요.",
            releaseNotes: ["안정성 개선"],
            storeAvailability: .unverified
        )
        let availableState = AppUpdateState(installed: installed, phase: .available(availableSnap), lastSuccessfulCheck: availableSnap)

        for (schemeName, scheme) in [("light", ColorScheme.light), ("dark", ColorScheme.dark)] {
            let palette = AgentFlowPalette.resolved(for: scheme)
            for width: CGFloat in [320, 375] {
                let view = VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
                    AppUpdateCardView(state: unknownState, onToggleReleaseNotes: {}, onOpenGuide: {}, onToggleDefer: {}, onCheckForUpdates: {})
                    AppUpdateCardView(state: availableState, onToggleReleaseNotes: {}, onOpenGuide: {}, onToggleDefer: {}, onCheckForUpdates: {})
                }
                .padding(AgentFlowSpace.u3_5)
                .frame(width: width, alignment: .leading)
                .background(palette.bg)
                .environment(\.colorScheme, scheme)

                let renderer = ImageRenderer(content: view)
                renderer.proposedSize = ProposedViewSize(width: width, height: nil)
                renderer.scale = 2.0
                let image = try XCTUnwrap(renderer.cgImage)
                let rep = NSBitmapImageRep(cgImage: image)
                let data = try XCTUnwrap(rep.representation(using: .png, properties: [:]))
                try data.write(to: dirURL.appendingPathComponent("app-update-\(schemeName)-\(Int(width)).png"))
            }
        }
    }
    #endif
}

private final class AppUpdateLookupURLProtocol: URLProtocol, @unchecked Sendable {
    private static let lock = NSLock()
    nonisolated(unsafe) private static var handler: (@Sendable (URLRequest) throws -> (Int, Data))?

    static func configure(_ next: @escaping @Sendable (URLRequest) throws -> (Int, Data)) {
        lock.lock()
        handler = next
        lock.unlock()
    }

    override class func canInit(with request: URLRequest) -> Bool { true }
    override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }
    override func stopLoading() {}

    override func startLoading() {
        Self.lock.lock()
        let current = Self.handler
        Self.lock.unlock()
        guard let current, let url = request.url else {
            client?.urlProtocol(self, didFailWithError: URLError(.badURL))
            return
        }
        do {
            let (status, data) = try current(request)
            let response = HTTPURLResponse(
                url: url,
                statusCode: status,
                httpVersion: nil,
                headerFields: ["Content-Type": "application/json"]
            )!
            client?.urlProtocol(self, didReceive: response, cacheStoragePolicy: .notAllowed)
            client?.urlProtocol(self, didLoad: data)
            client?.urlProtocolDidFinishLoading(self)
        } catch {
            client?.urlProtocol(self, didFailWithError: error)
        }
    }
}
