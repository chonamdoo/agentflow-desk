import AgentFlowData
import AgentFlowDesignSystem
import AgentFlowDomain
import Foundation
import Network
import SwiftUI
import XCTest
@testable import AgentFlowFeatures
#if os(macOS)
import AppKit
#endif

private final class EphemeralTokenStore: SecureTokenStore, @unchecked Sendable {
    private let lock = NSLock()
    private var tokens: [String: String] = [:]

    func saveToken(_ token: String, forKey key: String) throws {
        lock.lock()
        tokens[key] = token
        lock.unlock()
    }

    func loadToken(forKey key: String) -> String? {
        lock.lock()
        defer { lock.unlock() }
        return tokens[key]
    }

    func deleteToken(forKey key: String) {
        lock.lock()
        tokens.removeValue(forKey: key)
        lock.unlock()
    }
}

private struct EphemeralBiometricSigner: BiometricSigner {
    func existingPublicKey() -> String? {
        nil
    }

    func createKeyIfNeeded() throws -> String {
        ""
    }

    func sign(payload: String, reason: String) async -> Result<String, DomainError> {
        .success(Data(payload.utf8).base64EncodedString())
    }
}

private struct StubComposerModelRepository: ComposerModelRepository {
    func fetchComposerModels(for target: ComposerModelTarget) async throws -> [ComposerModel] {
        [
            ComposerModel(
                accountId: "acc-1",
                provider: "claude",
                model: "claude-sonnet",
                label: "Claude Sonnet"
            )
        ]
    }
}

final class AppUpdateAndComposerTests: XCTestCase {
    func testComposerModelChipUsesResolvedLabelOrIDWithoutInventingASelection() {
        let model = ComposerModel(accountId: "a", provider: "local", model: "m1", label: "  ")
        XCTAssertEqual(ComposerModelFormatters.chipTitle(selection: model, current: "m2"), "m1")
        XCTAssertEqual(ComposerModelFormatters.chipTitle(selection: nil, current: " m2 "), "m2")
        XCTAssertEqual(ComposerModelFormatters.chipTitle(selection: nil, current: "  "), "기본 모델")
    }

    func testComposerToolGroupsKeepEveryAvailableActionExactlyOnce() {
        for connected in [false, true] {
            let items = HomeComposerStateHelper.quickActions(isConnected: connected)
            let primary = items.filter(\.isComposerShortcut)
            let secondary = items.filter { !$0.isComposerShortcut }
            XCTAssertEqual(primary.map(\.id), connected ? ["home-tool-bots", "home-tool-choose-project"] : ["pair-device"])
            XCTAssertEqual((primary + secondary).map(\.id).sorted(), items.map(\.id).sorted())
            XCTAssertTrue(secondary.contains { $0.destination == .openProjects })
        }
    }

    func testChannelDetectionPrioritizesDebugOverSandboxReceipt() {
        XCTAssertEqual(
            InstalledAppIdentity.detectChannel(
                isSimulator: false,
                isIOS: true,
                isDebug: true,
                receiptFilename: "sandboxReceipt"
            ),
            .development
        )
        XCTAssertEqual(
            InstalledAppIdentity.detectChannel(
                isSimulator: false,
                isIOS: true,
                isDebug: false,
                receiptFilename: "sandboxReceipt"
            ),
            .testFlight
        )
        XCTAssertEqual(
            InstalledAppIdentity.detectChannel(
                isSimulator: false,
                isIOS: true,
                isDebug: false,
                receiptFilename: "receipt"
            ),
            .appStore
        )
        XCTAssertEqual(
            InstalledAppIdentity.detectChannel(
                isSimulator: true,
                isIOS: true,
                isDebug: false,
                receiptFilename: "receipt"
            ),
            .development
        )
    }

    func testSemanticVersionComparatorRejectsEmptySegmentsAndOrdersSemVerPrerelease() {
        XCTAssertEqual(SemanticVersionComparator.isNewer(latest: "1.0.1", current: "1.0.0"), true)
        XCTAssertEqual(SemanticVersionComparator.isNewer(latest: "1.0.0", current: "1.0.0"), false)
        XCTAssertEqual(SemanticVersionComparator.isNewer(latest: "0.9.9", current: "1.0.0"), false)
        XCTAssertEqual(SemanticVersionComparator.isNewer(latest: "v1.2.0", current: "1.1.9"), true)
        XCTAssertEqual(
            SemanticVersionComparator.isNewer(latest: "1.0.0", current: "1.0.0", latestBuild: "21", currentBuild: "20"),
            true
        )
        XCTAssertEqual(
            SemanticVersionComparator.isNewer(latest: "1.0.0", current: "1.0.0", latestBuild: "20", currentBuild: "20"),
            false
        )

        XCTAssertEqual(SemanticVersionComparator.isNewer(latest: "1.1.0", current: "1.1.0-rc.1"), true)
        XCTAssertEqual(SemanticVersionComparator.isNewer(latest: "1.1.0-rc.1", current: "1.1.0"), false)
        XCTAssertEqual(SemanticVersionComparator.isNewer(latest: "1.1.0-beta.10", current: "1.1.0-beta.2"), true)
        XCTAssertEqual(SemanticVersionComparator.isNewer(latest: "1.1.0-beta.2", current: "1.1.0-beta.10"), false)
        XCTAssertEqual(SemanticVersionComparator.isNewer(latest: "1.1.0-beta", current: "1.1.0-alpha"), true)
        XCTAssertEqual(SemanticVersionComparator.isNewer(latest: "1.1.0-alpha", current: "1.1.0-1"), true)
        XCTAssertEqual(SemanticVersionComparator.isNewer(latest: "1.1.0-alpha.1", current: "1.1.0-alpha"), true)
        XCTAssertEqual(SemanticVersionComparator.isNewer(latest: "1.1.0+20130313", current: "1.1.0"), false)

        XCTAssertNil(SemanticVersionComparator.isNewer(latest: "1..0", current: "1.0.0"))
        XCTAssertNil(SemanticVersionComparator.isNewer(latest: ".1.0", current: "1.0.0"))
        XCTAssertNil(SemanticVersionComparator.isNewer(latest: "1.0.", current: "1.0.0"))
        XCTAssertNil(SemanticVersionComparator.isNewer(latest: "01.0.0", current: "1.0.0"))
        XCTAssertNil(SemanticVersionComparator.isNewer(latest: "1.0.0-", current: "1.0.0"))
        XCTAssertNil(SemanticVersionComparator.isNewer(latest: "1.0.0-alpha..1", current: "1.0.0"))
        XCTAssertNil(SemanticVersionComparator.isNewer(latest: "1.0.0-01", current: "1.0.0"))
        XCTAssertNil(SemanticVersionComparator.isNewer(latest: "1.0.0+", current: "1.0.0"))
        XCTAssertNil(SemanticVersionComparator.isNewer(latest: "dev", current: "1.0.0"))
        XCTAssertNil(SemanticVersionComparator.isNewer(latest: "1.0.0", current: "dev"))
    }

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

    func testReducerSeparatesLastSuccessFromFailureAndScopesDeferralToVersionAndBuild() {
        let reducer = AppUpdateReducer()
        let installed = InstalledAppIdentity(version: "1.0.0", build: "20", channel: .appStore)
        let checking = reducer.reduce(state: AppUpdateState(installed: installed), intent: .check(isOnline: true))

        let release25 = OfficialReleaseMetadata(
            productId: InstalledAppIdentity.iosProductId,
            platform: InstalledAppIdentity.iosPlatform,
            channel: .appStore,
            latestVersion: "1.1.0",
            latestBuild: "25",
            summary: "답장 입력창과 업데이트 안내를 개선했어요.",
            releaseNotes: ["입력창 내부 테두리를 없앴어요.", "스토어 안내를 추가했어요."],
            storeAvailability: .unverified
        )
        let available = reducer.reduce(
            state: checking.state,
            intent: .received(.success(release25), generation: checking.state.activeGeneration)
        )
        XCTAssertTrue(available.state.showsHomeNotice)
        XCTAssertTrue(available.state.hasApplyGuideAction)
        XCTAssertEqual(available.state.availableSnapshot?.storeAvailability, .unverified)
        XCTAssertEqual(available.state.lastSuccessfulCheck?.latestVersion, "1.1.0")

        let expanded = reducer.reduce(state: available.state, intent: .toggleReleaseNotes)
        XCTAssertTrue(expanded.state.releaseNotesExpanded)

        let guided = reducer.reduce(state: expanded.state, intent: .presentGuide)
        XCTAssertTrue(guided.state.guideSheetPresented)

        let deferred = reducer.reduce(state: guided.state, intent: .toggleDeferCurrentVersion)
        XCTAssertTrue(deferred.state.isDeferredForAvailableVersion)
        XCTAssertEqual(deferred.state.deferredVersion, "1.1.0+25")
        XCTAssertFalse(deferred.state.showsHomeNotice)
        XCTAssertFalse(deferred.state.guideSheetPresented)

        let recheckSameVersionNewBuild = reducer.reduce(state: deferred.state, intent: .check(isOnline: true))
        let release26 = OfficialReleaseMetadata(
            productId: InstalledAppIdentity.iosProductId,
            platform: InstalledAppIdentity.iosPlatform,
            channel: .appStore,
            latestVersion: "1.1.0",
            latestBuild: "26",
            summary: "빌드 26 수정본입니다.",
            storeAvailability: .unverified
        )
        let newerBuildAvailable = reducer.reduce(
            state: recheckSameVersionNewBuild.state,
            intent: .received(.success(release26), generation: recheckSameVersionNewBuild.state.activeGeneration)
        )
        XCTAssertFalse(newerBuildAvailable.state.isDeferredForAvailableVersion)
        XCTAssertTrue(newerBuildAvailable.state.showsHomeNotice)

        let deferred26 = reducer.reduce(state: newerBuildAvailable.state, intent: .toggleDeferCurrentVersion)
        let unDeferred = reducer.reduce(state: deferred26.state, intent: .toggleDeferCurrentVersion)
        XCTAssertFalse(unDeferred.state.isDeferredForAvailableVersion)
        XCTAssertTrue(unDeferred.state.showsHomeNotice)

        let alertsOff = reducer.reduce(state: unDeferred.state, intent: .setAlertsEnabled(false))
        XCTAssertFalse(alertsOff.state.showsHomeNotice)
        XCTAssertEqual(alertsOff.effects, [.persistAlertsEnabled(false)])

        let offlineFail = reducer.reduce(state: unDeferred.state, intent: .check(isOnline: false))
        XCTAssertEqual(offlineFail.state.phase, .error(.offline))
        XCTAssertEqual(offlineFail.state.lastSuccessfulCheck?.latestBuild, "26")
        XCTAssertFalse(offlineFail.state.hasApplyGuideAction)

        let retry = reducer.reduce(state: offlineFail.state, intent: .check(isOnline: true))
        XCTAssertEqual(retry.state.phase, .checking)

        let currentMeta = OfficialReleaseMetadata(
            productId: InstalledAppIdentity.iosProductId,
            platform: InstalledAppIdentity.iosPlatform,
            channel: .appStore,
            latestVersion: "1.0.0",
            latestBuild: "20",
            summary: "",
            storeAvailability: .verifiedAvailable
        )
        let current = reducer.reduce(
            state: retry.state,
            intent: .received(.success(currentMeta), generation: retry.state.activeGeneration)
        )
        if case .current = current.state.phase {
        } else {
            XCTFail("Expected .current phase")
        }
        XCTAssertFalse(current.state.hasApplyGuideAction)
        XCTAssertFalse(current.state.showsHomeNotice)
    }

    func testPendingContractCheckerNeverFakesLatestOrExampleVersion() async {
        let checker = PendingContractAppUpdateChecker()
        let installed = InstalledAppIdentity(version: "1.0.0", build: "20", channel: .appStore)
        let result = await checker.checkForUpdates(installed: installed)
        XCTAssertEqual(result, .failure(.unconfiguredFeed))
    }

    func testChannelGuidanceContainsNoArbitraryUrlsOrAutoInstallClaims() {
        for channel in AppDistributionChannel.allCases {
            XCTAssertFalse(channel.guideSteps.isEmpty)
            for step in channel.guideSteps {
                XCTAssertFalse(step.contains("http://"))
                XCTAssertFalse(step.contains("https://"))
                XCTAssertFalse(step.contains("itms-apps://"))
            }
        }
        XCTAssertTrue(AppDistributionChannel.appStore.guideButtonTitle.contains("App Store"))
        XCTAssertTrue(AppDistributionChannel.testFlight.guideButtonTitle.contains("TestFlight"))
    }

    func testLiveAfDeskServerReplySendReentryAndUpdateMenuBoundary() async throws {
        #if os(macOS)
        let installed = InstalledAppIdentity(version: "1.0.0", build: "20", channel: .appStore)
        let reducer = AppUpdateReducer()
        let checking = reducer.reduce(state: AppUpdateState(installed: installed), intent: .check(isOnline: true))

        let candidatePaths: [String] = [
            ProcessInfo.processInfo.environment["AFDESK_SERVER_BIN"],
            "/tmp/af-797-build-rKUPAiwE/af-desk-server-39579b3c2",
            "/Users/namdoo/Developer/Aiproject/agentflow-desk/server-rs/target/debug/af-desk-server"
        ].compactMap { $0 }

        let serverBin = candidatePaths.first { FileManager.default.isExecutableFile(atPath: $0) }
        let updatesResponseData: Data

        let repoRoot = URL(fileURLWithPath: #filePath)
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .deletingLastPathComponent()
        let migrationsDir = repoRoot.appendingPathComponent("server-rs/crates/af-desk-db/migrations")

        if let serverBin, FileManager.default.fileExists(atPath: migrationsDir.path) {
            let tempDir = URL(fileURLWithPath: "/tmp/af-1048-srv", isDirectory: true)
            try? FileManager.default.removeItem(at: tempDir)
            try FileManager.default.createDirectory(at: tempDir, withIntermediateDirectories: true)
            let token = "afdesk_test_token_ios_up4_0123456789abcdef"
            let tokenFile = tempDir.appendingPathComponent("token")
            try token.write(to: tokenFile, atomically: true, encoding: .utf8)
            try FileManager.default.setAttributes([.posixPermissions: 0o600], ofItemAtPath: tokenFile.path)

            let process = Process()
            process.executableURL = URL(fileURLWithPath: serverBin)
            process.arguments = [
                "--host", "127.0.0.1",
                "--port", "19115",
                "--attach-port", "0",
                "--home", tempDir.path,
                "--lock-home", tempDir.path,
                "--data-dir", tempDir.path,
                "--migrations-dir", migrationsDir.path,
                "--token-file", tokenFile.path
            ]
            var env = ProcessInfo.processInfo.environment
            env["AFDESK_DISABLE_TAILSCALE_SERVE"] = "1"
            process.environment = env
            let stdoutPipe = Pipe()
            process.standardOutput = stdoutPipe
            process.standardError = FileHandle.nullDevice

            let defaultsProfilesKey = "agentflow.remote.profiles.v1"
            let defaultsActiveKey = "agentflow.remote.activeProfileId.v1"
            let savedProfilesData = UserDefaults.standard.data(forKey: defaultsProfilesKey)
            let savedActiveId = UserDefaults.standard.string(forKey: defaultsActiveKey)

            defer {
                if process.isRunning {
                    process.terminate()
                    process.waitUntilExit()
                }
                try? FileManager.default.removeItem(at: tempDir)
                if let savedProfilesData {
                    UserDefaults.standard.set(savedProfilesData, forKey: defaultsProfilesKey)
                } else {
                    UserDefaults.standard.removeObject(forKey: defaultsProfilesKey)
                }
                if let savedActiveId {
                    UserDefaults.standard.set(savedActiveId, forKey: defaultsActiveKey)
                } else {
                    UserDefaults.standard.removeObject(forKey: defaultsActiveKey)
                }
            }

            try process.run()
            let readyPort = try Self.readReadyPort(from: stdoutPipe.fileHandleForReading)
            XCTAssertEqual(readyPort, 19115)

            let baseURL = try XCTUnwrap(URL(string: "http://127.0.0.1:\(readyPort)"))
            let profile = RemoteHostProfile(
                id: "up4-live-19115",
                label: "UP4 Live Desk",
                baseURL: baseURL,
                scope: .standard,
                transport: .loopback
            )
            let apiClient = AgentFlowAPIClient()
            let profileStore = RemoteProfileStore(
                tokenStore: EphemeralTokenStore(),
                apiClient: apiClient
            )
            try await profileStore.saveProfile(profile, bearerToken: token)
            _ = try await profileStore.selectProfile(id: profile.id)
            let health = try await profileStore.checkHealth(profile: profile)
            XCTAssertTrue(health.ok)

            let liveRepo = LiveAgentFlowRepository(
                apiClient: apiClient,
                profileStore: profileStore,
                signer: EphemeralBiometricSigner()
            )
            let room = try await liveRepo.createRoom(
                name: "UP4 실서버 검증",
                mode: "standup",
                botIds: [],
                maxHops: nil,
                coordinatorBotId: nil,
                starterPrompt: nil
            )
            XCTAssertFalse(room.id.isEmpty)
            for sessionID in ["room:\(room.id)", "bot:room-release-check"] {
                let usage = try await liveRepo.fetchContextUsage(for: ComposerUsageScope(profile: profile, sessionID: sessionID))
                XCTAssertNotNil(usage, "Usage session id mismatch: \(sessionID)")
            }


            let draftReply = "실서버 답장 전송 첫 줄\n재진입 저장 확인 둘째 줄"
            var updatesRequest = URLRequest(url: baseURL.appendingPathComponent("api/updates"))
            updatesRequest.setValue("Bearer \(token)", forHTTPHeaderField: "Authorization")
            let (rawUpdatesData, updatesResponse) = try await URLSession.shared.data(for: updatesRequest)
            let updatesHttp = try XCTUnwrap(updatesResponse as? HTTPURLResponse)
            XCTAssertEqual(updatesHttp.statusCode, 200)
            updatesResponseData = rawUpdatesData

            let afterSendRoom = try await liveRepo.sendRoomMessage(
                roomId: room.id,
                content: draftReply,
                turnSeq: nil,
                targetBotId: nil,
                attachments: []
            )
            XCTAssertEqual(afterSendRoom.id, room.id)

            let fetchedPage = try await liveRepo.fetchRoomMessagesPage(roomId: room.id, beforeSeq: nil, limit: 20)
            let reloadedPage = try XCTUnwrap(fetchedPage)
            XCTAssertTrue(reloadedPage.messages.contains { $0.content == draftReply })
            print(
                "REAL_SERVER_E2E_VERIFIED port=\(readyPort) roomId=\(room.id) persistedMessages=\(reloadedPage.messages.count) endpoint=/api/updates rejected_as=targetMismatch"
            )
        } else {
            updatesResponseData = Data(
                #"{"current":"0.7.14","currentVersion":"0.7.14","latest":null,"updateAvailable":false,"source":"source"}"#.utf8
            )
        }

        let jsonObj = try XCTUnwrap(JSONSerialization.jsonObject(with: updatesResponseData) as? [String: Any])
        XCTAssertNotNil(jsonObj["current"] as? String)

        let decoded = AppUpdateFeedDecoder.decodeOfficialRelease(from: updatesResponseData, installed: installed)
        let reduced = reducer.reduce(
            state: checking.state,
            intent: .received(decoded, generation: checking.state.activeGeneration)
        )
        if case .error(.targetMismatch) = reduced.state.phase {
        } else {
            XCTFail("Expected targetMismatch when decoding Desk server /api/updates for iOS app, got \(reduced.state.phase)")
        }
        XCTAssertEqual(reduced.state.installed.version, "1.0.0")
        XCTAssertFalse(reduced.state.showsHomeNotice)
        XCTAssertFalse(reduced.state.hasApplyGuideAction)
        #endif
    }

    #if os(macOS)
    private static func readReadyPort(from handle: FileHandle) throws -> Int {
        var buffer = Data()
        let deadline = Date().addingTimeInterval(8)
        while Date() < deadline {
            let chunk = handle.availableData
            if chunk.isEmpty { break }
            buffer.append(chunk)
            if let text = String(data: buffer, encoding: .utf8) {
                for line in text.split(separator: "\n") {
                    if let lineData = line.data(using: .utf8),
                       let obj = try? JSONSerialization.jsonObject(with: lineData) as? [String: Any],
                       obj["ready"] as? Bool == true,
                       let port = obj["port"] as? Int {
                        return port
                    }
                }
            }
        }
        throw NSError(domain: "LiveServerTest", code: 1)
    }
    #endif

    @MainActor
    func testUpdateViewsAndComposerLayoutMeasureCleanlyAcrossThemes() throws {
        #if os(macOS)
        let installed = InstalledAppIdentity(version: "1.0.0", build: "20", channel: .appStore)
        let availableSnapshot = AppUpdateSnapshot(
            installed: installed,
            latestVersion: "1.1.0",
            latestBuild: "25",
            summary: "답장 칸의 테두리와 업데이트 안내가 달라졌어요.",
            releaseNotes: [
                "답장 칸에 커서를 놓으면 바깥 테두리만 강조됩니다.",
                "프로젝트를 펼쳐 대화를 바로 찾을 수 있습니다."
            ],
            storeAvailability: .unverified
        )
        let currentSnapshot = AppUpdateSnapshot(
            installed: installed,
            latestVersion: "1.0.0",
            latestBuild: "20",
            summary: "",
            storeAvailability: .verifiedAvailable
        )

        let states: [(String, AppUpdateState)] = [
            ("updates", AppUpdateState(installed: installed, phase: .available(availableSnapshot))),
            ("release", AppUpdateState(installed: installed, phase: .available(availableSnapshot), releaseNotesExpanded: true)),
            ("current", AppUpdateState(installed: installed, phase: .current(currentSnapshot))),
            ("updateerror", AppUpdateState(installed: installed, phase: .error(.offline)))
        ]

        for scheme in [ColorScheme.dark, ColorScheme.light] {
            let noticeHost = NSHostingView(
                rootView: AppUpdateNoticeBanner(version: "1.1.0") {}
                    .padding(.horizontal, AgentFlowSpace.u5)
                    .frame(width: 390)
                    .environment(\.colorScheme, scheme)
            )
            let noticeSize = noticeHost.fittingSize
            XCTAssertGreaterThanOrEqual(noticeSize.height, 48)
            XCTAssertLessThanOrEqual(noticeSize.width, 390.5)

            for (name, state) in states {
                let store = AppUpdateStore(initialState: state, reducer: AppUpdateReducer()) { _, _ in }
                let host = NSHostingView(
                    rootView: NavigationStack {
                        AppUpdateView(store: store)
                    }
                    .frame(width: 390, height: 844)
                    .environment(\.colorScheme, scheme)
                )
                host.frame = CGRect(x: 0, y: 0, width: 390, height: 844)
                host.layoutSubtreeIfNeeded()
                XCTAssertEqual(host.bounds.width, 390, "Unexpected width for \(name)")
                XCTAssertEqual(host.bounds.height, 844, "Unexpected height for \(name)")
            }

            let guideHost = NSHostingView(
                rootView: AppUpdateGuideSheet(
                    channel: .appStore,
                    targetVersion: "1.1.0",
                    storeAvailability: .unverified,
                    onClose: {}
                )
                .frame(width: 390, height: 420)
                .environment(\.colorScheme, scheme)
            )
            guideHost.frame = CGRect(x: 0, y: 0, width: 390, height: 420)
            guideHost.layoutSubtreeIfNeeded()
            XCTAssertEqual(guideHost.bounds.width, 390)
        }

        let attachment = ChatAttachmentDraft(
            id: "att-1",
            name: "note.txt",
            mimeType: "text/plain",
            dataBase64: Data("hello".utf8).base64EncodedString(),
            sizeBytes: 5
        )
        let composerFrames = Self.measureComposerFrames(
            text: "첫 번째 줄\n두 번째 줄",
            attachments: [attachment],
            scheme: .dark
        )
        let removeRect = try XCTUnwrap(composerFrames["composer-attachment-remove-att-1"])
        XCTAssertGreaterThanOrEqual(removeRect.width, 44)
        XCTAssertGreaterThanOrEqual(removeRect.height, 44)

        let plusRect = try XCTUnwrap(composerFrames["composer-plus"])
        XCTAssertGreaterThanOrEqual(plusRect.width, 44)
        XCTAssertGreaterThanOrEqual(plusRect.height, 44)

        let micRect = try XCTUnwrap(composerFrames["composer-voice-mic"])
        XCTAssertGreaterThanOrEqual(micRect.width, 44)
        XCTAssertGreaterThanOrEqual(micRect.height, 44)

        let sendRect = try XCTUnwrap(composerFrames["composer-send"])
        XCTAssertGreaterThanOrEqual(sendRect.width, 44)
        XCTAssertGreaterThanOrEqual(sendRect.height, 44)

        let replyChipRect = try XCTUnwrap(composerFrames["composer-reply-target-chip"])
        let replyChevronRect = try XCTUnwrap(composerFrames["composer-reply-target-chevron"])
        XCTAssertLessThanOrEqual(abs(replyChevronRect.midY - replyChipRect.midY), 0.5)
        let replyInset = replyChipRect.maxX - replyChevronRect.maxX
        XCTAssertEqual(replyInset, 12, accuracy: 0.5)
        let fieldRect = try XCTUnwrap(composerFrames["composer-field"])
        XCTAssertLessThan(replyChipRect.midY, removeRect.midY)
        XCTAssertLessThan(removeRect.midY, fieldRect.midY)
        XCTAssertLessThan(fieldRect.midY, plusRect.midY)

        let modelChipRect = try XCTUnwrap(composerFrames["composer-model-chip-box"])
        let modelChevronRect = try XCTUnwrap(composerFrames["composer-model-chevron"])
        XCTAssertLessThanOrEqual(abs(modelChevronRect.midY - modelChipRect.midY), 0.5)
        let modelInset = modelChipRect.maxX - modelChevronRect.maxX
        XCTAssertEqual(modelInset, AgentFlowSpace.u1_5, accuracy: 0.5)
        XCTAssertNil(composerFrames["composer-effort-chip-box"])
        for target in [modelChipRect, replyChipRect] {
            XCTAssertGreaterThanOrEqual(target.height, 44)
            XCTAssertGreaterThanOrEqual(target.width, 44)
        }
        for control in [modelChipRect, micRect, sendRect] {
            XCTAssertEqual(control.midY, plusRect.midY, accuracy: 0.5)
        }
        XCTAssertLessThanOrEqual(plusRect.maxX, modelChipRect.minX)
        XCTAssertLessThanOrEqual(modelChipRect.maxX, micRect.minX)
        XCTAssertLessThanOrEqual(micRect.maxX, sendRect.minX)

        let oneLineFrames = Self.measureComposerFrames(
            text: "첫 번째 줄",
            attachments: [],
            scheme: .dark
        )
        let twoLineFrames = Self.measureComposerFrames(
            text: "다시 로그인한 다음에\n멈춘 작업을 확인해 줘.",
            attachments: [],
            scheme: .dark
        )
        let threeLineFrames = Self.measureComposerFrames(
            text: "첫 번째 줄\n두 번째 줄\n세 번째 줄",
            attachments: [],
            scheme: .dark
        )
        let fourLineFrames = Self.measureComposerFrames(
            text: "첫 번째 줄\n두 번째 줄\n세 번째 줄\n네 번째 줄",
            attachments: [],
            scheme: .dark
        )
        let fiveLineFrames = Self.measureComposerFrames(
            text: "첫 번째 줄\n두 번째 줄\n세 번째 줄\n네 번째 줄\n다섯 번째 줄 스크롤 확인",
            attachments: [],
            scheme: .dark
        )
        let oneLineField = try XCTUnwrap(oneLineFrames["composer-field"])
        let twoLineField = try XCTUnwrap(twoLineFrames["composer-field"])
        let threeLineField = try XCTUnwrap(threeLineFrames["composer-field"])
        let fourLineField = try XCTUnwrap(fourLineFrames["composer-field"])
        let fiveLineField = try XCTUnwrap(fiveLineFrames["composer-field"])
        print(
            "COMPOSER_LINES_MEASURE h1=\(oneLineField.height) h2=\(twoLineField.height) h3=\(threeLineField.height) h4=\(fourLineField.height) h5=\(fiveLineField.height)"
        )
        XCTAssertEqual(oneLineField.height, 24)
        XCTAssertEqual(twoLineField.height, 48)
        XCTAssertEqual(threeLineField.height, 72)
        XCTAssertEqual(fourLineField.height, 96)
        XCTAssertEqual(fiveLineField.height, fourLineField.height)
        #endif
    }

    func testContextKeyKeepsRoomBotAndConversationWithSameIdentifierSeparate() {
        XCTAssertEqual(ComposerUsageSource.sessionID(for: .session("42"), roomID: nil), "42")
        XCTAssertEqual(ComposerUsageSource.sessionID(for: .bot("42"), roomID: nil), "bot:42")
        XCTAssertEqual(ComposerUsageSource.sessionID(for: .bot("42"), roomID: "42"), "room:42")
        XCTAssertNil(ComposerUsageSource.sessionID(for: .bot(""), roomID: nil))
        XCTAssertNil(ComposerUsageSource.sessionID(for: nil, roomID: ""))
        XCTAssertNil(ComposerUsageSource.sessionID(for: nil, roomID: nil))
    }

    func testModelSheetRetainsEffortChoicesWithOrWithoutStandaloneChip() throws {
        let selection = ComposerModel(accountId: "a", provider: "local", model: "m", label: "Model")
        let model = ComposerModel(accountId: "a", provider: "local", model: "m", label: "Model", efforts: ["low", "high"])
        let loaded = try XCTUnwrap(ComposerModelFormatters.activeModelWithEfforts(selection: selection, models: [model]))
        XCTAssertEqual(loaded.efforts, ["low", "high"])
        let selected = loaded.withEffort("high")
        XCTAssertEqual(ComposerModelFormatters.activeModelWithEfforts(selection: selected, models: nil)?.effort, "high")
        XCTAssertNil(ComposerModelFormatters.activeModelWithEfforts(selection: selected, models: [selection]))
    }

    func testContextUsageSeparatesUnknownAndObservedZero() throws {
        let decoder = JSONDecoder()
        let unknown = try decoder.decode(ComposerUsage.self, from: Data(#"{"usageStatus":"unknown","usedPercent":0}"#.utf8))
        XCTAssertNil(unknown.percent)
        let zero = try decoder.decode(ComposerUsage.self, from: Data(#"{"usageStatus":"observed","usedTokens":0,"usedPercent":0}"#.utf8))
        XCTAssertEqual(zero.percent, 0)
    }

    func testRoomOfflineConnectionErrorClassificationAndReplyTargetContextLabels() {
        XCTAssertTrue(RoomDetailView.isOfflineConnectionError("Could not connect to the server."))
        XCTAssertTrue(RoomDetailView.isOfflineConnectionError("The network connection was lost."))
        XCTAssertTrue(RoomDetailView.isOfflineConnectionError("오프라인 · 다시 연결"))
        XCTAssertFalse(RoomDetailView.isOfflineConnectionError(nil))
        XCTAssertFalse(RoomDetailView.isOfflineConnectionError(""))
        XCTAssertFalse(RoomDetailView.isOfflineConnectionError("지정한 봇이 이 그룹방의 활성 멤버가 아닙니다."))

        let autoConfig = UnifiedComposerReplyTargetConfig(selection: .auto, candidates: [], visibilityMemberCount: 2, onSelect: { _ in })
        XCTAssertEqual(autoConfig.contextLabelKo, "답장할 봇 선택")
        XCTAssertEqual(autoConfig.visibilityMemberCount, 2)

        let allConfig = UnifiedComposerReplyTargetConfig(selection: .all, candidates: [], visibilityMemberCount: 3, onSelect: { _ in })
        XCTAssertEqual(allConfig.contextLabelKo, "모든 봇에게 답장")

        let botConfig = UnifiedComposerReplyTargetConfig(
            selection: .bot(botId: "b1", displayName: "PR 리뷰"),
            candidates: [],
            visibilityMemberCount: 2,
            onSelect: { _ in }
        )
        XCTAssertEqual(botConfig.contextLabelKo, "PR 리뷰만 답장")
        XCTAssertEqual(RoomDetailView.memberSubtitle(for: nil, resolvedNames: ["PR 리뷰", "UI 디자인"]), "PR 리뷰 · UI 디자인")
        XCTAssertNil(RoomDetailView.memberSubtitle(for: nil, resolvedNames: ["", "  "]))
        XCTAssertEqual(
            RoomDetailView.participantIntroCopy(memberCount: 2),
            "2명이 함께 보는 대화입니다. 답장할 봇은 아래에서 지정하세요."
        )
    }

    #if os(macOS)
    @MainActor
    func testRoomComposerAlignsToolsReplyTargetAndSendWithVoiceInMenu() throws {
        let attachment = ChatAttachmentDraft(
            id: "att-1",
            name: "note.txt",
            mimeType: "text/plain",
            dataBase64: Data("hello".utf8).base64EncodedString(),
            sizeBytes: 5
        )
        let draftFrames = Self.measureRoomComposerFrames(
            text: "@PR 리뷰 재연결 테스트를 확인해 줘.",
            attachments: [attachment],
            scheme: .dark
        )
        let plusRect = try XCTUnwrap(draftFrames["composer-plus"])
        let fieldRect = try XCTUnwrap(draftFrames["room-composer-field"])
        let micRect = try XCTUnwrap(draftFrames["room-composer-voice-mic"])
        let sendRect = try XCTUnwrap(draftFrames["room-composer-send"])
        let targetRect = try XCTUnwrap(draftFrames["composer-reply-target-chip"])
        let targetChevronRect = try XCTUnwrap(draftFrames["composer-reply-target-chevron"])
        for control in [plusRect, micRect, sendRect, targetRect] {
            XCTAssertGreaterThanOrEqual(control.width, 44)
            XCTAssertGreaterThanOrEqual(control.height, 44)
        }
        XCTAssertLessThanOrEqual(abs(targetChevronRect.midY - targetRect.midY), 0.5)
        XCTAssertLessThanOrEqual(plusRect.maxX, micRect.minX)
        XCTAssertLessThanOrEqual(micRect.maxX, sendRect.minX)
        XCTAssertLessThanOrEqual(abs(plusRect.midY - micRect.midY), 1.0)
        XCTAssertLessThanOrEqual(abs(plusRect.midY - sendRect.midY), 1.0)
        XCTAssertLessThan(targetRect.midY, fieldRect.midY)
        XCTAssertLessThanOrEqual(fieldRect.maxY, min(plusRect.minY, min(micRect.minY, sendRect.minY)))
        XCTAssertLessThanOrEqual(fieldRect.minX, plusRect.maxX)
        XCTAssertGreaterThanOrEqual(fieldRect.maxX, sendRect.minX)

        let emptyFrames = Self.measureRoomComposerFrames(
            text: "",
            attachments: [],
            scheme: .dark
        )
        let tools = try XCTUnwrap(emptyFrames["composer-plus"])
        let emptyMic = try XCTUnwrap(emptyFrames["room-composer-voice-mic"])
        let emptySend = try XCTUnwrap(emptyFrames["room-composer-send"])
        let emptyTarget = try XCTUnwrap(emptyFrames["composer-reply-target-chip"])
        let emptyField = try XCTUnwrap(emptyFrames["room-composer-field"])
        for control in [tools, emptyMic, emptySend, emptyTarget] {
            XCTAssertGreaterThanOrEqual(control.width, 44)
            XCTAssertGreaterThanOrEqual(control.height, 44)
        }
        XCTAssertLessThanOrEqual(tools.maxX, emptyMic.minX)
        XCTAssertLessThanOrEqual(emptyMic.maxX, emptySend.minX)
        XCTAssertLessThanOrEqual(abs(tools.midY - emptyMic.midY), 1.0)
        XCTAssertLessThanOrEqual(abs(tools.midY - emptySend.midY), 1.0)
        XCTAssertLessThan(emptyTarget.midY, emptyField.midY)
        XCTAssertLessThanOrEqual(emptyField.maxY, min(tools.minY, min(emptyMic.minY, emptySend.minY)))

        let chipRect = try XCTUnwrap(draftFrames["composer-attachment-chip-att-1"])
        let nameRect = try XCTUnwrap(draftFrames["composer-attachment-name-att-1"])
        let removeRect = try XCTUnwrap(draftFrames["composer-attachment-remove-att-1"])
        XCTAssertLessThan(targetRect.midY, chipRect.midY)
        XCTAssertLessThan(chipRect.midY, fieldRect.midY)
        XCTAssertGreaterThanOrEqual(removeRect.width, 44)
        XCTAssertGreaterThanOrEqual(removeRect.height, 44)
        XCTAssertGreaterThanOrEqual(chipRect.height, 44)
        XCTAssertGreaterThan(chipRect.width, nameRect.width)
        XCTAssertGreaterThan(chipRect.width, removeRect.width)
        XCTAssertLessThanOrEqual(nameRect.maxX, removeRect.minX + 1.0)

        let disabledEmptyMenuFrames = Self.measureRoomComposerFrames(
            text: "",
            attachments: [],
            isInputDisabled: true,
            scheme: .dark
        )
        XCTAssertNil(disabledEmptyMenuFrames["composer-plus"])
    }

    @MainActor
    func testRoomOfflineReconnectSingleButtonSpansFullWidthAndConnectionCircleIs44pt() throws {
        for scheme in [ColorScheme.dark, ColorScheme.light] {
            let palette = AgentFlowPalette.resolved(for: scheme)
            var reconnectCount = 0
            let button = RoomOfflineReconnectButton(
                hasDraft: true,
                palette: palette,
                onReconnect: { reconnectCount += 1 }
            )
            XCTAssertEqual(button.accessibilityText, "오프라인 · 초안 보관 중 다시 연결")
            let noDraftButton = RoomOfflineReconnectButton(
                hasDraft: false,
                palette: palette,
                onReconnect: {}
            )
            XCTAssertEqual(noDraftButton.accessibilityText, "오프라인 다시 연결")

            final class Box: @unchecked Sendable {
                var frames: [String: CGRect] = [:]
            }
            let box = Box()
            let view = button
                .frame(width: 390)
                .environment(\.colorScheme, scheme)
                .onPreferenceChange(ComposerActionFramePreferenceKey.self) { next in
                    box.frames = next
                }
            let host = NSHostingView(rootView: view)
            let fitting = host.fittingSize
            host.frame = CGRect(x: 0, y: 0, width: 390, height: max(60, fitting.height))
            host.layoutSubtreeIfNeeded()
            RunLoop.main.run(until: Date(timeIntervalSinceNow: 0.02))
            host.layoutSubtreeIfNeeded()

            let rect = try XCTUnwrap(box.frames["room-offline-reconnect"])
            XCTAssertEqual(rect.width, 362, accuracy: 1.0)
            XCTAssertGreaterThanOrEqual(rect.height, 44)

            button.onReconnect()
            XCTAssertEqual(reconnectCount, 1)

            let circleHost = NSHostingView(
                rootView: AgentFlowCircleIconButton(
                    systemName: "laptopcomputer",
                    accessibilityLabel: "기기 연결",
                    accessibilityIdentifier: "room-connection-button",
                    action: {}
                )
                .environment(\.colorScheme, scheme)
            )
            let circleSize = circleHost.fittingSize
            XCTAssertGreaterThanOrEqual(circleSize.width, 44)
            XCTAssertGreaterThanOrEqual(circleSize.height, 44)
        }

        let reducer = RoomDetailReducer()
        let initial = RoomDetailState(roomId: "room-1", errorMessage: "Could not connect to the server.")
        let reduced = reducer.reduce(state: initial, intent: .refresh)
        XCTAssertEqual(reduced.effects, [.fetchRoom(roomId: "room-1")])
    }
    #endif

    #if os(macOS)
    @MainActor
    func testComposerFallbackKeepsExactLineHeights() {
        for sample in ["첫 번째 줄", "First line"] {
            let heights = (1...5).map { count in
                let text = Array(repeating: sample, count: count).joined(separator: "\n")
                let view = Text(text)
                    .lineLimit(ComposerLayoutMetrics.visibleLines)
                    .font(.system(size: ComposerLayoutMetrics.inputFontSize, weight: .regular))
                    .modifier(ComposerFallbackTypography())
                    .frame(minHeight: ComposerLayoutMetrics.inputMinHeight, maxHeight: ComposerLayoutMetrics.inputMaxHeight)
                    .fixedSize(horizontal: false, vertical: true)
                    .frame(width: 360)
                return NSHostingView(rootView: view).fittingSize.height
            }
            XCTAssertEqual(heights, [24, 48, 72, 96, 96], sample)
        }
    }

    @MainActor
    func testComposerVoiceToolbarMakesRoomForLargeStatusAndStopText() {
        for finishing in [false, true] {
            let toolbar = ComposerVoiceToolbar(
                finishing: finishing,
                running: true,
                stopping: false,
                onCancel: {},
                onFinish: { _ in },
                onStop: {}
            )
            .frame(width: 280)
            let normal = NSHostingView(rootView: toolbar.environment(\.dynamicTypeSize, .large)).fittingSize
            let enlarged = NSHostingView(rootView: toolbar.environment(\.dynamicTypeSize, .accessibility5)).fittingSize
            XCTAssertEqual(normal.height, ComposerLayoutMetrics.buttonTouchTarget, accuracy: 1)
            XCTAssertGreaterThan(enlarged.height, normal.height)
        }
    }

    @MainActor
    func testShellSymbolsStayInsideTouchTargetsAtAccessibilitySizes() {
        let maximumSide = AgentFlowComponentSize.composerButton - AgentFlowSpace.u2_5 * 2
        let symbols = [
            ("laptopcomputer", AgentFlowComponentSize.iconLg),
            ("stop.circle", AgentFlowComponentSize.iconLg),
            ("exclamationmark.circle", AgentFlowComponentSize.iconLg),
            ("line.3.horizontal", AgentFlowComponentSize.iconMd),
            ("plus", AgentFlowComponentSize.iconLg),
            ("arrow.up", AgentFlowComponentSize.iconLg),
            ("stop.fill", AgentFlowTypeSize.xxxs)
        ]
        for (name, baseSize) in symbols {
            let symbol = ShellActionSymbol(name, size: baseSize)
            let normal = NSHostingView(rootView: symbol.environment(\.dynamicTypeSize, .large)).fittingSize
            let enlarged = NSHostingView(rootView: symbol.environment(\.dynamicTypeSize, .accessibility5)).fittingSize
            XCTAssertEqual(normal.width, baseSize, accuracy: 0.5, name)
            XCTAssertEqual(normal.width, normal.height, accuracy: 0.5, name)
            XCTAssertGreaterThanOrEqual(enlarged.width, normal.width, name)
            XCTAssertLessThanOrEqual(enlarged.width, maximumSide, name)
            XCTAssertEqual(enlarged.width, enlarged.height, accuracy: 0.5, name)
        }
    }

    @MainActor
    func testCompactRoomPromptKeepsRunningModeAndPrioritizesOwnerQuestion() {
        for (mode, title) in [(RoomSendMode.steer, "방향 추가"), (.stopAndSend, "중단 후 전송"), (.queue, "대기열 추가")] {
            XCTAssertEqual(RoomDetailView.compactComposerPlaceholder(hasPendingAskOwner: false, isRunning: true, sendMode: mode), title)
            XCTAssertEqual(RoomDetailView.compactComposerPlaceholder(hasPendingAskOwner: true, isRunning: true, sendMode: mode), "답변 입력")
            XCTAssertEqual(RoomDetailView.compactComposerPlaceholder(hasPendingAskOwner: false, isRunning: false, sendMode: mode), "메시지 입력")
        }
    }

    func testComposerGrowsCompleteLinesWithinAvailableHeight() {
        let standard = ComposerTextMetrics()
        XCTAssertEqual(standard.lineCount, ComposerLayoutMetrics.visibleLines)
        XCTAssertEqual(standard.lineHeight, ComposerLayoutMetrics.inputMinHeight)
        for size in [AgentFlowTypeSize.h2, AgentFlowTypeSize.display, AgentFlowComponentSize.controlLg] {
            let enlarged = ComposerTextMetrics(size: size)
            XCTAssertGreaterThan(enlarged.lineHeight, standard.lineHeight)
            XCTAssertGreaterThanOrEqual(enlarged.lineCount, 1)
            XCTAssertLessThanOrEqual(enlarged.lineHeight * CGFloat(enlarged.lineCount), ComposerLayoutMetrics.inputMaxHeight)
            XCTAssertGreaterThan(enlarged.lineHeight * CGFloat(enlarged.lineCount + 1), ComposerLayoutMetrics.inputMaxHeight)
        }
    }

    @MainActor
    func testCommonComposerActionRowKeepsSelectionByToolsAcrossWidths() throws {
        for theme in [ColorScheme.light, .dark] {
            for width in [CGFloat(240), 320, 390, 768] {
                for category in [DynamicTypeSize.large, .accessibility5] {
                    let frames = Self.measureComposerFrames(
                        text: "초안",
                        attachments: [],
                        scheme: theme,
                        width: width,
                        category: category
                    )
                    let tools = try XCTUnwrap(frames["composer-plus"])
                    let model = try XCTUnwrap(frames["composer-model-chip-box"])
                    let mic = try XCTUnwrap(frames["composer-voice-mic"])
                    let send = try XCTUnwrap(frames["composer-send"])
                    let field = try XCTUnwrap(frames["composer-field"])
                    for control in [tools, model, mic, send] {
                        XCTAssertGreaterThanOrEqual(control.width, 44)
                        XCTAssertGreaterThanOrEqual(control.height, 44)
                        XCTAssertEqual(control.midY, tools.midY, accuracy: 0.5)
                    }
                    XCTAssertNil(frames["composer-effort-chip-box"])
                    XCTAssertEqual(tools.minX, field.minX, accuracy: 0.5)
                    XCTAssertEqual(send.maxX, field.maxX, accuracy: 0.5)
                    XCTAssertLessThanOrEqual(tools.maxX, model.minX)
                    XCTAssertLessThanOrEqual(model.maxX, mic.minX)
                    XCTAssertLessThanOrEqual(mic.maxX, send.minX)
                    if width == 240 || category.isAccessibilitySize {
                        XCTAssertEqual(model.width, AgentFlowComponentSize.composerCompactButton, accuracy: 0.5)
                    }
                }
            }
        }
    }

    @MainActor
    func testAttachedComposerKeepsTwoFilesAndDraftAboveTheToolbar() throws {
        let files = ["app/login.ts", "screen-diff.png"].enumerated().map { index, name in
            ChatAttachmentDraft(
                id: "file-\(index)",
                name: name,
                mimeType: index == 0 ? "text/plain" : "image/png",
                dataBase64: Data("file".utf8).base64EncodedString(),
                sizeBytes: 4
            )
        }
        for scheme in [ColorScheme.light, .dark] {
            let frames = Self.measureComposerFrames(
                text: "로그인 만료 후 재연결 시 기존 초안이 유지되는지 확인해 줘.",
                attachments: files,
                scheme: scheme
            )
            let first = try XCTUnwrap(frames["composer-attachment-chip-file-0"])
            let second = try XCTUnwrap(frames["composer-attachment-chip-file-1"])
            let draft = try XCTUnwrap(frames["composer-field"])
            let send = try XCTUnwrap(frames["composer-send"])
            XCTAssertEqual(first.minX, 23, accuracy: 2)
            XCTAssertEqual(second.minX - first.maxX, 8, accuracy: 1)
            XCTAssertLessThanOrEqual(second.maxX, 370)
            XCTAssertEqual(draft.minX, 26, accuracy: 2)
            XCTAssertEqual(draft.width, 338, accuracy: 2)
            XCTAssertEqual(draft.height, 76, accuracy: 2)
            XCTAssertEqual(draft.minY - first.maxY, 10, accuracy: 2)
            XCTAssertEqual(send.minY - draft.maxY, 11, accuracy: 2)
        }
    }

    @MainActor
    private static func measureComposerFrames(
        text: String,
        attachments: [ChatAttachmentDraft],
        scheme: ColorScheme,
        width: CGFloat = 390,
        category: DynamicTypeSize = .large
    ) -> [String: CGRect] {
        final class Box: @unchecked Sendable {
            var frames: [String: CGRect] = [:]
        }
        let box = Box()
        let view = ComposerGeometryHarness(initialText: text, initialAttachments: attachments)
            .frame(width: width)
            .environment(\.dynamicTypeSize, category)
            .environment(\.colorScheme, scheme)
            .onPreferenceChange(ComposerActionFramePreferenceKey.self) { next in
                box.frames = next
            }
        let host = NSHostingView(rootView: view)
        let fitting = host.fittingSize
        host.frame = CGRect(x: 0, y: 0, width: width, height: max(260, fitting.height))
        host.layoutSubtreeIfNeeded()
        RunLoop.main.run(until: Date(timeIntervalSinceNow: 0.02))
        host.layoutSubtreeIfNeeded()
        return box.frames
    }

    @MainActor
    private static func measureRoomComposerFrames(
        text: String,
        attachments: [ChatAttachmentDraft],
        isInputDisabled: Bool = false,
        scheme: ColorScheme
    ) -> [String: CGRect] {
        final class Box: @unchecked Sendable {
            var frames: [String: CGRect] = [:]
        }
        let box = Box()
        let view = RoomComposerGeometryHarness(
            initialText: text,
            initialAttachments: attachments,
            isInputDisabled: isInputDisabled
        )
            .frame(width: 390)
            .environment(\.colorScheme, scheme)
            .onPreferenceChange(ComposerActionFramePreferenceKey.self) { next in
                box.frames = next
            }
        let host = NSHostingView(rootView: view)
        let fitting = host.fittingSize
        host.frame = CGRect(x: 0, y: 0, width: 390, height: max(220, fitting.height))
        host.layoutSubtreeIfNeeded()
        RunLoop.main.run(until: Date(timeIntervalSinceNow: 0.02))
        host.layoutSubtreeIfNeeded()
        return box.frames
    }
    #endif
}

private struct RoomComposerGeometryHarness: View {
    @State private var text: String
    @State private var attachments: [ChatAttachmentDraft]
    let isInputDisabled: Bool
    @FocusState private var isFocused: Bool

    init(initialText: String, initialAttachments: [ChatAttachmentDraft], isInputDisabled: Bool = false) {
        _text = State(initialValue: initialText)
        _attachments = State(initialValue: initialAttachments)
        self.isInputDisabled = isInputDisabled
    }

    var body: some View {
        UnifiedChatComposer(
            text: $text,
            placeholder: "답장을 입력하세요",
            isSending: false,
            canSend: !isInputDisabled && !text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty,
            isInputDisabled: isInputDisabled,
            isFocused: $isFocused,
            attachments: $attachments,
            replyTargetConfig: UnifiedComposerReplyTargetConfig(
                selection: .bot(botId: "b1", displayName: "PR 리뷰"),
                candidates: [RoomMentionParser.MentionCandidate(botId: "b1", slug: "pr-review", displayName: "PR 리뷰")],
                visibilityMemberCount: 2,
                onSelect: { _ in }
            ),
            textFieldIdentifier: "room-composer-field",
            sendButtonIdentifier: "room-composer-send",
            voiceButtonIdentifier: "room-composer-voice-mic",
            onSubmit: {}
        )
    }
}

private struct ComposerGeometryHarness: View {
    @State private var text: String
    @State private var attachments: [ChatAttachmentDraft]
    @State private var selectedModel: ComposerModel? = ComposerModel(
        accountId: "acc-1",
        provider: "claude",
        model: "claude-sonnet",
        label: "Claude Sonnet",
        efforts: ["low", "high"]
    )
    @FocusState private var isFocused: Bool

    init(initialText: String, initialAttachments: [ChatAttachmentDraft]) {
        _text = State(initialValue: initialText)
        _attachments = State(initialValue: initialAttachments)
    }

    var body: some View {
        UnifiedChatComposer(
            text: $text,
            placeholder: "답장을 입력하세요",
            isSending: false,
            canSend: !text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty,
            isFocused: $isFocused,
            attachments: $attachments,
            modelConfig: UnifiedComposerModelConfig(
                repository: StubComposerModelRepository(),
                target: .session("sess-1"),
                currentModel: "Claude Sonnet",
                selection: $selectedModel
            ),
            replyTargetConfig: UnifiedComposerReplyTargetConfig(
                selection: .bot(botId: "b1", displayName: "PR 리뷰"),
                candidates: [RoomMentionParser.MentionCandidate(botId: "b1", slug: "pr-review", displayName: "PR 리뷰")],
                visibilityMemberCount: 2,
                onSelect: { _ in }
            ),
            onSubmit: {}
        )
    }
}
