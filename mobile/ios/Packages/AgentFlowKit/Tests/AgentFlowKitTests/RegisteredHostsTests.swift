#if os(macOS)
@testable import AgentFlowData
@testable import AgentFlowDomain
@testable import AgentFlowFeatures
import SwiftUI
import XCTest

@MainActor
final class RegisteredHostsTests: XCTestCase {
    private func connect(_ desk: ScreenActionDesk) async throws -> (ConnectionStore, RemoteHostProfile) {
        PushTokenCenter.shared.update(deviceToken: Data([0xab, 0xcd]))
        let studio = try ScreenActionDesk.host("studio")
        try await desk.profiles.saveProfile(studio, bearerToken: "studio-token")
        _ = try await desk.profiles.selectProfile(id: desk.profile.id)
        for route in ["GET /api/health", "GET /api/mobile/devices"] { desk.server.reply(route, #"{"ok":true,"devices":[]}"#) }
        let surfaces = LiveSurfaceRepository(apiClient: desk.api, profileStore: desk.profiles, approvals: desk.repository)
        let store = AppStores.makeConnectionStore(
            connectionRepo: desk.profiles,
            deviceRepo: surfaces,
            pushRepo: surfaces,
            signer: ScreenActionSigner(),
            pairRemoteHost: PairRemoteHostUseCase(repository: desk.profiles)
        )
        store.send(.load)
        await waitForScreen("등록된 컴퓨터 두 대") { store.state.profiles.count == 2 && !store.state.isCheckingHealth }
        XCTAssertEqual(store.state.activeProfile?.id, desk.profile.id)
        return (store, studio)
    }

    func testSwitchPressedInSettingsMovesRequestsToThatComputer() async throws {
        let desk = try await ScreenActionDesk()
        let (store, studio) = try await connect(desk)
        let screen = HostedScreen(RegisteredHostsSection(connection: store))
        defer { screen.close() }
        XCTAssertNil(screen.element("registered-host-select-\(desk.profile.id)"))

        XCTAssertTrue(screen.press("registered-host-select-\(studio.id)"))
        XCTAssertFalse(screen.press("registered-host-select-\(studio.id)"))
        await waitForScreen("전환") { store.state.activeProfile?.id == studio.id && store.state.profileAction == nil }

        let stored = await desk.profiles.activeProfile()
        XCTAssertEqual(stored?.id, studio.id)
        await waitForScreen("새 컴퓨터 상태 확인") {
            desk.server.requests("GET /api/health").contains { $0.host == "studio.tail.ts.net" }
        }
        await waitForScreen("새 컴퓨터에 푸시 등록") {
            desk.server.requests("POST /api/mobile/push-token").map(\.host) == ["studio.tail.ts.net"]
        }
    }

    func testDeleteRemovesOnlyThatComputerFromThisPhone() async throws {
        let desk = try await ScreenActionDesk()
        let (store, studio) = try await connect(desk)
        store.send(.deleteProfile(studio.id))
        await waitForScreen("삭제") { store.state.profiles.map(\.id) == [desk.profile.id] }
        XCTAssertEqual(store.state.activeProfile?.id, desk.profile.id)
        let stored = await desk.profiles.loadProfiles()
        XCTAssertEqual(stored.map(\.id), [desk.profile.id])

        store.send(.deleteProfile(desk.profile.id))
        await waitForScreen("마지막 컴퓨터 삭제") { store.state.profiles.isEmpty }
        XCTAssertNil(store.state.activeProfile)
    }

    func testDeleteButtonAsksBeforeAnythingIsRemoved() async throws {
        let desk = try await ScreenActionDesk()
        let (store, studio) = try await connect(desk)
        let screen = HostedScreen(RegisteredHostsSection(connection: store))
        defer { screen.close() }
        XCTAssertTrue(screen.press("registered-host-delete-\(studio.id)"))
        try await Task.sleep(for: .milliseconds(100))
        XCTAssertNil(store.state.profileAction)
        XCTAssertEqual(store.state.profiles.count, 2)
    }

    func testOnlyOneChangeRunsAndAFailureKeepsTheCurrentComputer() throws {
        let desk = try ScreenActionDesk.host("desk")
        let studio = try ScreenActionDesk.host("studio")
        let reducer = ConnectionReducer()
        let start = ConnectionState(profiles: [desk, studio], activeProfileId: desk.id)

        XCTAssertEqual(reducer.reduce(state: start, intent: .selectProfile(desk.id)).effects, [])
        XCTAssertEqual(reducer.reduce(state: start, intent: .selectProfile("없음")).effects, [])
        XCTAssertEqual(reducer.reduce(state: start, intent: .deleteProfile("없음")).effects, [])

        let switching = reducer.reduce(state: start, intent: .selectProfile(studio.id))
        XCTAssertEqual(switching.effects, [.activateProfile(studio.id)])
        XCTAssertEqual(switching.state.activeProfile?.id, desk.id)
        XCTAssertEqual(reducer.reduce(state: switching.state, intent: .deleteProfile(desk.id)).effects, [])
        XCTAssertEqual(reducer.reduce(state: switching.state, intent: .signOutThisDevice).effects, [])
        XCTAssertEqual(
            reducer.reduce(state: start, intent: .profileSelected(studio.id)).state.activeProfile?.id,
            desk.id
        )

        let failed = reducer.reduce(state: switching.state, intent: .profileActionFailed("저장소 오류")).state
        XCTAssertEqual(failed.activeProfile?.id, desk.id)
        XCTAssertEqual(failed.profileActionError, "저장소 오류")
        XCTAssertEqual(
            reducer.reduce(state: failed, intent: .selectProfile(studio.id)).effects,
            [.activateProfile(studio.id)]
        )
        let leaving = reducer.reduce(state: start, intent: .signOutThisDevice).state
        XCTAssertEqual(reducer.reduce(state: leaving, intent: .selectProfile(studio.id)).effects, [])
    }

    func testChangingComputersForgetsTheOldHaltState() {
        let old = GlobalHaltState(estop: EstopState(active: true, estopEpoch: 1), releaseStep: .step2Biometric, statusKnown: true)
        let result = GlobalHaltReducer().reduce(state: old, intent: .resetForConnectionChange)
        XCTAssertEqual(result.state, GlobalHaltState())
        XCTAssertEqual(result.effects, [.fetchEstop])
    }

    func testLongComputerNameFitsThePhoneInBothThemes() throws {
        let long = RemoteHostProfile(
            id: "long",
            label: String(repeating: "긴 컴퓨터 이름 ", count: 20),
            baseURL: try XCTUnwrap(URL(string: "https://\(String(repeating: "a", count: 60)).tail.ts.net"))
        )
        let state = ConnectionState(profiles: [try ScreenActionDesk.host("desk"), long], profileActionError: "실패")
        let store = ConnectionStore(initialState: state, reducer: ConnectionReducer()) { _, _ in }
        for scheme in [ColorScheme.light, .dark] {
            let host = NSHostingView(
                rootView: RegisteredHostsSection(connection: store).environment(\.colorScheme, scheme).frame(width: 320)
            )
            XCTAssertEqual(host.fittingSize.width, 320, accuracy: 0.5)
        }
    }
}
#endif
