#if os(macOS)
@testable import AgentFlowData
@testable import AgentFlowDesignSystem
import AgentFlowDomain
@testable import AgentFlowFeatures
import Foundation
import XCTest

private final class CountingLiveSurfaceClient: LiveSurfaceClientProtocol, @unchecked Sendable {
    private let base: LiveSurfaceClient
    private let lock = NSLock()
    private var ticketCalls = 0

    init(base: LiveSurfaceClient) {
        self.base = base
    }

    var ticketCount: Int {
        lock.withLock { ticketCalls }
    }

    func fetchCapabilities() async throws -> LiveSurfaceCapabilities {
        try await base.fetchCapabilities()
    }

    func listSurfaces(sessionId: String) async throws -> LiveSurfaceListResponse {
        try await base.listSurfaces(sessionId: sessionId)
    }

    func createSurface(sessionId: String, request: LiveSurfaceCreateRequest) async throws -> LiveSurfaceSummary {
        try await base.createSurface(sessionId: sessionId, request: request)
    }

    func fetchSurface(surfaceId: String) async throws -> LiveSurfaceSummary {
        try await base.fetchSurface(surfaceId: surfaceId)
    }

    func deleteSurface(surfaceId: String) async throws {
        try await base.deleteSurface(surfaceId: surfaceId)
    }

    func issueTicket(surfaceId: String) async throws -> LiveSurfaceTicketResponse {
        lock.withLock { ticketCalls += 1 }
        return try await base.issueTicket(surfaceId: surfaceId)
    }

    func shutdownDevice(platform: LiveSurfaceKind, deviceId: String) async throws {
        try await base.shutdownDevice(platform: platform, deviceId: deviceId)
    }

    func listDevices() async throws -> [LiveSurfaceDevice] {
        try await base.listDevices()
    }

    func webSocketURL(surfaceId: String, ticket: String) async -> URL? {
        await base.webSocketURL(surfaceId: surfaceId, ticket: ticket)
    }

    func makeWebSocket(url: URL) -> any LiveSurfaceWebSocketTask {
        base.makeWebSocket(url: url)
    }
}

private struct DeviceTools {
    static let emulatorId = "emulator-5554"
    static let personalPhone = "R3CW123456"
    static let simulatorId = "12345678-1234-4234-8234-1234567890AB"

    let folder: URL

    init(
        installed: Bool = true,
        avdState: String = "running",
        avdBootBehavior: String = "succeed",
        extraStoppedAvds: [String] = []
    ) throws {
        folder = FileManager.default.temporaryDirectory.appendingPathComponent("af-live-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        guard installed else {
            try script("xcrun", "exit 1")
            return
        }
        try show("mDreamingLockscreen=false")
        let runningFile = folder.appendingPathComponent("emu_running")
        if avdState == "running" {
            try Data("1\n".utf8).write(to: runningFile)
        }
        let emuLog = folder.appendingPathComponent("emu.log")
        let adbLog = folder.appendingPathComponent("adb.log")
        try Data([0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0, 0, 0, 13, 0x49, 0x48, 0x44, 0x52]
            + [0, 0, 1, 0, 0, 0, 2, 0, 8, 6, 0, 0, 0, 0, 0, 0, 0]).write(to: folder.appendingPathComponent("screen.png"))
        try Data([0xFF, 0xD8, 0xFF, 0xC0, 0x00, 0x11, 0x08, 0x02, 0x00, 0x01, 0x00]
            + [0x03, 0x01, 0x22, 0x00, 0x02, 0x11, 0x01, 0x03, 0x11, 0x01, 0xFF, 0xD9])
            .write(to: folder.appendingPathComponent("screen.jpg"))
        let avdList = (["Pixel_10"] + extraStoppedAvds).joined(separator: "\\n") + "\\n"
        try script("emulator", """
        if [ "$1" = "-list-avds" ]; then
          printf '\(avdList)'
          exit 0
        fi
        printf '%s\\n' "$*" >> "\(emuLog.path)"
        if [ "\(avdBootBehavior)" = "fail" ]; then
          echo "emulator failed to start" >&2
          exit 1
        fi
        printf '1\\n' > "\(runningFile.path)"
        exit 0
        """)
        try script("adb", """
        printf '%s\\n' "$*" >> "\(adbLog.path)"
        if [ "$1" = "devices" ]; then
          printf 'List of devices attached\\n'
          if [ -f "\(runningFile.path)" ]; then
            printf '\(Self.emulatorId) device product:sdk model:Pixel_10 device:emu\\n'
          fi
          printf '\(Self.personalPhone) device usb:1-1 product:e1s model:SM_S921N device:e1s\\n'
        elif [ "$3" = "exec-out" ]; then
          cat "\(folder.path)/screen.png"
        elif [ "$4" = "dumpsys" ]; then
          cat "\(folder.path)/window.txt"
        elif [ "$3" = "emu" ] && [ "$4" = "kill" ]; then
          rm -f "\(runningFile.path)"
        elif [ "$3" = "emu" ]; then
          if [ -f "\(runningFile.path)" ]; then
            printf 'Pixel_10\\nOK\\n'
          else
            exit 1
          fi
        elif [ "$3" = "shell" ] && [ "$4" = "getprop" ]; then
          if [ -f "\(runningFile.path)" ]; then
            printf '1\\n'
          else
            printf '0\\n'
          fi
        fi
        exit 0
        """)
        try script("xcrun", """
        if [ "$1" = "--find" ]; then exit 0; fi
        if [ "$2" = "list" ] && [ "$3" = "devicetypes" ]; then
          printf '{"devicetypes":[{"identifier":"com.apple.CoreSimulator.SimDeviceType.iPhone-17","bundlePath":"\(folder.path)"}]}'
        elif [ "$2" = "list" ]; then
          printf '{"devices":{"com.apple.CoreSimulator.SimRuntime.iOS-18-0":[{"udid":"\(Self.simulatorId)","name":"iPhone 17","state":"Booted","isAvailable":true,"deviceTypeIdentifier":"com.apple.CoreSimulator.SimDeviceType.iPhone-17"}]}}'
        elif [ "$2" = "io" ] && [ "$4" = "screenshot" ] && [ -n "$6" ] && [ "$6" != "-" ]; then
          cp "\(folder.path)/screen.jpg" "$6"
        else
          cat "\(folder.path)/screen.jpg"
        fi
        exit 0
        """)
        try script("plutil", #"printf '{"capabilities":{"displays":[{"scale":3.0}]}}'"#)
        try script("idb", "exit 0")
    }

    var emulatorLog: String {
        (try? String(contentsOf: folder.appendingPathComponent("emu.log"), encoding: .utf8)) ?? ""
    }

    var adbLog: String {
        (try? String(contentsOf: folder.appendingPathComponent("adb.log"), encoding: .utf8)) ?? ""
    }

    var environment: [String: String] {
        ["PATH": "\(folder.path):/usr/bin:/bin:/usr/sbin:/sbin", "ANDROID_HOME": "", "ANDROID_SDK_ROOT": ""]
    }

    func show(_ window: String) throws {
        try Data("\(window)\n".utf8).write(to: folder.appendingPathComponent("window.txt"), options: .atomic)
    }

    func remove() {
        try? FileManager.default.removeItem(at: folder)
    }

    private func script(_ name: String, _ body: String) throws {
        let file = folder.appendingPathComponent(name)
        try Data("#!/bin/sh\n\(body)\n".utf8).write(to: file)
        try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: file.path)
    }
}

@MainActor
final class LiveSurfaceRealServerTests: XCTestCase {
    private func run(
        installed: Bool = true,
        avdState: String = "running",
        avdBootBehavior: String = "succeed",
        extraStoppedAvds: [String] = [],
        _ body: @MainActor (LiveDesk, DeviceTools) async throws -> Void
    ) async throws {
        let tools = try DeviceTools(
            installed: installed,
            avdState: avdState,
            avdBootBehavior: avdBootBehavior,
            extraStoppedAvds: extraStoppedAvds
        )
        defer { tools.remove() }
        try await LiveDesk.run(extraEnvironment: tools.environment) { try await body($0, tools) }
    }

    private func liveClient(_ phone: PairedPhone) -> LiveSurfaceClient {
        LiveSurfaceClient(api: phone.api, profileStore: phone.profiles, boundHost: phone.profile)
    }

    private func choice(_ model: LiveSurfaceMirrorViewModel, _ kind: LiveSurfaceKind) throws -> LiveSurfaceChoice {
        try XCTUnwrap(model.choices.first { $0.kind == kind })
    }

    func testPhoneOpensSwitchesAndClosesDevicesFromReportedCapabilities() async throws {
        try await run { desk, _ in
            let sessionId = try await makeSession(on: desk, suffix: "devices")
            let otherId = try await makeSession(on: desk, suffix: "other")
            let client = liveClient(try await desk.pair(.standard))
            try await desk.wait("서버가 iOS 도구를 확인함") { try await client.fetchCapabilities().ios }
            let caps = try await client.fetchCapabilities()
            XCTAssertTrue(caps.surface && caps.android && caps.remoteControl, "\(caps)")

            let model = LiveSurfaceMirrorViewModel()
            await model.load(sessionId: sessionId, scope: .standard, client: client)
            await model.openDevices(client: client)
            XCTAssertEqual(model.capabilities, caps)
            let android = try choice(model, .android)
            XCTAssertEqual(android.targetId, DeviceTools.emulatorId)
            let attached = try await client.listDevices()
            XCTAssertTrue(attached.contains { $0.deviceId == DeviceTools.personalPhone && $0.isRunning }, "\(attached)")
            XCTAssertFalse(model.choices.contains { $0.targetId == DeviceTools.personalPhone })
            await model.open(
                LiveSurfaceChoice(kind: .android, targetId: DeviceTools.personalPhone, name: "SM_S921N", availability: .closed),
                client: client
            )
            XCTAssertEqual(model.errorMessage, LiveSurfaceOpenCopy.noRunningDevice(.android))
            let untouched = try await client.listSurfaces(sessionId: sessionId)
            XCTAssertTrue(untouched.surfaces.isEmpty)
            XCTAssertEqual(try choice(model, .ios).name, "iPhone 17")

            await model.open(android, client: client)
            XCTAssertNil(model.errorMessage)
            try await desk.wait("Android 화면") { model.isShowingOverlay && model.latestFrameData != nil }
            let androidId = try XCTUnwrap(model.activeSurface?.surfaceId)

            let other = LiveSurfaceMirrorViewModel()
            await other.load(sessionId: otherId, scope: .standard, client: client)
            await other.openDevices(client: client)
            await other.open(try choice(other, .android), client: client)
            XCTAssertEqual(other.errorMessage, "다른 대화에서 이 기기를 쓰고 있어요. 그 대화에서 닫으면 열 수 있어요.")
            XCTAssertEqual(other.presentation, .devices)
            other.close()

            await model.open(try choice(model, .ios), client: client)
            try await desk.wait("iOS 화면") { model.activeSurface?.kind == .ios && model.latestFrameData != nil }
            let iosId = try XCTUnwrap(model.activeSurface?.surfaceId)
            try await desk.wait("서버에 iOS만 남음") {
                try await client.listSurfaces(sessionId: sessionId).surfaces.map(\.surfaceId) == [iosId]
            }
            await model.refreshSurfaces(client: client)

            await model.open(try choice(model, .android), client: client)
            try await desk.wait("Android 다시 열림") { model.activeSurface?.kind == .android && model.latestFrameData != nil }
            XCTAssertNotEqual(model.activeSurface?.surfaceId, androidId)

            model.close()
            try await desk.wait("서버에서 모두 닫힘") {
                try await client.listSurfaces(sessionId: sessionId).surfaces.isEmpty
            }
        }
    }

    func testMissingToolsRefuseWithReportedReason() async throws {
        try await run(installed: false) { desk, _ in
            let sessionId = try await makeSession(on: desk, suffix: "missing")
            let client = liveClient(try await desk.pair(.standard))
            let caps = try await client.fetchCapabilities()
            XCTAssertFalse(caps.android)
            XCTAssertFalse(caps.ios)
            await assertRefused("Android 도구 없음", codes: [LiveSurfaceContract.errorCapabilityUnavailable]) {
                _ = try await client.createSurface(
                    sessionId: sessionId,
                    request: LiveSurfaceCreateRequest(kind: .android, targetId: DeviceTools.emulatorId)
                )
            }
            let stale = LiveSurfaceCapabilities(surface: true, android: true, ios: true, chrome: true, remoteControl: true)
            let model = LiveSurfaceMirrorViewModel()
            await model.load(sessionId: sessionId, scope: .standard, capabilities: stale, client: client)
            await model.openDevices(client: client)
            let android = LiveSurfaceChoice(
                kind: .android, targetId: DeviceTools.emulatorId, name: "Pixel 10", availability: .closed
            )
            await model.open(android, client: client)
            XCTAssertEqual(model.errorMessage, "컴퓨터에 Android 개발 도구가 없어요. 설치하면 열 수 있어요.")
            XCTAssertEqual(model.capabilities, caps)
            XCTAssertNotNil(try choice(model, .android).unavailableReason)
            model.close()
        }
    }

    func testForcedPauseHidesTheScreenAndComesBackByItself() async throws {
        try await run { desk, tools in
            let sessionId = try await makeSession(on: desk, suffix: "forced")
            let client = liveClient(try await desk.pair(.standard))
            let model = LiveSurfaceMirrorViewModel()
            await model.load(sessionId: sessionId, scope: .standard, client: client)
            await model.openDevices(client: client)
            await model.open(try choice(model, .android), client: client)
            try await desk.wait("첫 화면") { model.latestFrameData != nil }

            let secure = "mCurrentFocus=Window{111 u0 com.example.app/Auth}\nWindow #0 Window{111 u0 com.example.app/Auth}:\n  mAttrs=fl=FLAG_SECURE"
            let restrictions = [
                (secure, LiveSurfaceContract.errorSensitiveScreen),
                ("mDreamingLockscreen=true", LiveSurfaceContract.errorDeviceLocked)
            ]
            for (window, reason) in restrictions {
                try tools.show(window)
                try await desk.wait("\(reason) 멈춤") {
                    model.activeSurface?.state == .paused && model.activeSurface?.reasonCode == reason
                }
                XCTAssertNil(model.latestFrameData)
                try await Task.sleep(for: .milliseconds(600))
                XCTAssertNil(model.latestFrameData)
                try tools.show("mDreamingLockscreen=false")
                try await desk.wait("\(reason) 뒤 새 화면") {
                    model.activeSurface?.state == .live && model.latestFrameData != nil
                }
            }
            model.close()
        }
    }

    private func makeSession(on desk: LiveDesk, suffix: String) async throws -> String {
        let dir = desk.homeDir.appendingPathComponent("proj-\(suffix)", isDirectory: true)
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        let project = try await desk.call("POST", "/api/projects", [
            "name": "라이브 화면 \(suffix)",
            "path": dir.path
        ])
        let projectId = try XCTUnwrap(
            (project["project"] as? [String: Any])?["id"] as? String ?? project["id"] as? String
        )
        let session = try await desk.call("POST", "/api/sessions", [
            "projectId": projectId,
            "cwd": dir.path,
            "title": "라이브 대화 \(suffix)",
            "provider": "claude",
            "role": "agent",
            "autonomy": "supervised"
        ])
        return try XCTUnwrap(
            (session["session"] as? [String: Any])?["id"] as? String ?? session["id"] as? String
        )
    }

    private func makeProjectAndSession(on desk: LiveDesk, suffix: String) async throws -> (projectId: String, sessionId: String) {
        let dir = desk.homeDir.appendingPathComponent("proj-\(suffix)", isDirectory: true)
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        let project = try await desk.call("POST", "/api/projects", [
            "name": "라이브 화면 \(suffix)",
            "path": dir.path
        ])
        let projectId = try XCTUnwrap(
            (project["project"] as? [String: Any])?["id"] as? String ?? project["id"] as? String
        )
        let session = try await desk.call("POST", "/api/sessions", [
            "projectId": projectId,
            "cwd": dir.path,
            "title": "라이브 대화 \(suffix)",
            "provider": "claude",
            "role": "agent",
            "autonomy": "supervised"
        ])
        let sessionId = try XCTUnwrap(
            (session["session"] as? [String: Any])?["id"] as? String ?? session["id"] as? String
        )
        return (projectId, sessionId)
    }

    func testSnapshotCapabilitiesListCreateTicketWebSocketAndDeleteAgainstRealServer() async throws {
        try await run { desk, _ in
            let sessionId = try await makeSession(on: desk, suffix: "main")
            let standardPhone = try await desk.pair(.standard)
            let client = LiveSurfaceClient(
                api: standardPhone.api,
                profileStore: standardPhone.profiles,
                boundHost: standardPhone.profile
            )

            let caps = try await client.fetchCapabilities()
            XCTAssertTrue(caps.allowsRemoteControl(kind: .android, scope: .standard))
            XCTAssertFalse(caps.allowsRemoteControl(kind: .android, scope: .readonly))

            let empty = try await client.listSurfaces(sessionId: sessionId)
            XCTAssertTrue(empty.surfaces.isEmpty)
            XCTAssertTrue(empty.mobileSingleSurfaceEnforced)

            let created = try await client.createSurface(
                sessionId: sessionId,
                request: LiveSurfaceCreateRequest(
                    kind: .android,
                    targetId: DeviceTools.emulatorId,
                    viewerMode: .mobileSingle,
                    maxFps: 15
                )
            )
            XCTAssertEqual(created.sessionId, sessionId)
            XCTAssertEqual(created.kind, .android)
            XCTAssertTrue(created.canControl)

            let fetched = try await client.fetchSurface(surfaceId: created.surfaceId)
            XCTAssertEqual(fetched.surfaceId, created.surfaceId)
            XCTAssertEqual(fetched.kind, .android)

            let listed = try await client.listSurfaces(sessionId: sessionId)
            XCTAssertEqual(listed.surfaces.map(\.surfaceId), [created.surfaceId])

            let ticket = try await client.issueTicket(surfaceId: created.surfaceId)
            XCTAssertTrue(ticket.isValidScope)
            XCTAssertTrue(ticket.canControl)

            let wsURL = await client.webSocketURL(surfaceId: created.surfaceId, ticket: ticket.ticket)
            let resolvedURL = try XCTUnwrap(wsURL)
            XCTAssertEqual(resolvedURL.scheme, "ws")
            XCTAssertEqual(resolvedURL.path, LiveSurfaceContract.wsPath)

            let ws = client.makeWebSocket(url: resolvedURL)
            ws.resume()
            defer { ws.cancel(with: .normalClosure, reason: nil) }

            let hello = try XCTUnwrap(LiveSurfaceClientMessageEncoder.hello(surfaceId: created.surfaceId))
            try await ws.send(.string(hello))
            let watch = try XCTUnwrap(LiveSurfaceClientMessageEncoder.watch(surfaceId: created.surfaceId))
            try await ws.send(.string(watch))

            var receivedReady = false
            for _ in 0..<5 {
                let message = try await ws.receive()
                if case .string(let text) = message {
                    let event = LiveSurfaceEventDecoder.decode(from: Data(text.utf8))
                    if case .ready(let readyId, let kind, _, _, _, _, let canControl, _, _) = event {
                        XCTAssertEqual(readyId, created.surfaceId)
                        XCTAssertEqual(kind, .android)
                        XCTAssertTrue(canControl)
                        receivedReady = true
                        break
                    }
                }
            }
            XCTAssertTrue(receivedReady)

            try await client.deleteSurface(surfaceId: created.surfaceId)
            let afterDelete = try await client.listSurfaces(sessionId: sessionId)
            XCTAssertTrue(afterDelete.surfaces.isEmpty)
        }
    }

    func testReadonlyPhoneAndMissingSessionBoundariesAgainstRealServer() async throws {
        try await run { desk, _ in
            let sessionId = try await makeSession(on: desk, suffix: "readonly")
            let standardPhone = try await desk.pair(.standard)
            let readonlyPhone = try await desk.pair(.readonly)
            let standardClient = LiveSurfaceClient(
                api: standardPhone.api,
                profileStore: standardPhone.profiles,
                boundHost: standardPhone.profile
            )
            let readonlyClient = LiveSurfaceClient(
                api: readonlyPhone.api,
                profileStore: readonlyPhone.profiles,
                boundHost: readonlyPhone.profile
            )

            let created = try await standardClient.createSurface(
                sessionId: sessionId,
                request: LiveSurfaceCreateRequest(
                    kind: .android,
                    targetId: DeviceTools.emulatorId,
                    viewerMode: .mobileSingle,
                    maxFps: 10
                )
            )

            let readonlyList = try await readonlyClient.listSurfaces(sessionId: sessionId)
            XCTAssertEqual(readonlyList.surfaces.count, 1)
            XCTAssertFalse(readonlyList.surfaces[0].canControl)

            let readonlyTicket = try await readonlyClient.issueTicket(surfaceId: created.surfaceId)
            XCTAssertTrue(readonlyTicket.isValidScope)
            XCTAssertFalse(readonlyTicket.canControl)

            let watcher = LiveSurfaceMirrorViewModel()
            await watcher.load(sessionId: sessionId, scope: .readonly, client: readonlyClient)
            await watcher.openDevices(client: readonlyClient)
            await watcher.open(try choice(watcher, .android), client: readonlyClient)
            try await desk.wait("readonly phone sees the screen") { watcher.latestFrameData != nil }
            XCTAssertTrue(watcher.isInputLocked)
            XCTAssertEqual(watcher.activeSurface?.canControl, false)
            XCTAssertNotNil(try choice(watcher, .ios).unavailableReason)

            await assertRefused("readonly create live surface") {
                _ = try await readonlyClient.createSurface(
                    sessionId: sessionId,
                    request: LiveSurfaceCreateRequest(kind: .ios, targetId: DeviceTools.simulatorId)
                )
            }
            await assertRefused("readonly delete live surface") {
                try await readonlyClient.deleteSurface(surfaceId: created.surfaceId)
            }
            watcher.close()
            await assertRefused("missing session live surfaces", codes: ["session_not_found"]) {
                _ = try await standardClient.listSurfaces(sessionId: "missing-session-id")
            }
        }
    }

    func testCloseAndReopenAfterThreeSecondsDoesNotLoopForever() async throws {
        try await run { desk, _ in
            let sessionId = try await makeSession(on: desk, suffix: "reopen")
            let phone = try await desk.pair(.standard)
            let client = LiveSurfaceClient(
                api: phone.api,
                profileStore: phone.profiles,
                boundHost: phone.profile
            )
            let created = try await client.createSurface(
                sessionId: sessionId,
                request: LiveSurfaceCreateRequest(
                    kind: .android,
                    targetId: DeviceTools.emulatorId,
                    viewerMode: .mobileSingle,
                    maxFps: 15
                )
            )
            let caps = LiveSurfaceCapabilities(surface: true, android: true, ios: true, chrome: true, remoteControl: true)
            let vm = LiveSurfaceMirrorViewModel(reconnectSleep: { _ in })
            await vm.load(sessionId: sessionId, scope: .standard, capabilities: caps, client: client)
            XCTAssertEqual(vm.surfaces.map(\.surfaceId), [created.surfaceId])

            vm.openOverlay(client: client)
            try await desk.wait("server registers active viewer") {
                (try? await client.fetchSurface(surfaceId: created.surfaceId))?.activeViewers == 1
            }
            vm.closeOverlay(client: client)
            try await desk.wait("server removes idle surface after 2s") {
                try await client.listSurfaces(sessionId: sessionId).surfaces.isEmpty
            }

            let countingClient = CountingLiveSurfaceClient(base: client)
            vm.connect(surface: created, client: countingClient)
            try await Task.sleep(for: .milliseconds(450))
            XCTAssertEqual(countingClient.ticketCount, 1)
            XCTAssertFalse(vm.isShowingOverlay)
            XCTAssertFalse(vm.isConnecting)
            XCTAssertTrue(vm.surfaces.isEmpty)
            XCTAssertEqual(vm.errorMessage, "실행 화면이 종료되었어요.")
            vm.disconnect()
        }
    }

    func testTwoViewersDistinguishLocalAndRemoteControlLease() async throws {
        try await run { desk, _ in
            let sessionId = try await makeSession(on: desk, suffix: "twoviewers")
            let phoneA = try await desk.pair(.standard)
            let phoneB = try await desk.pair(.standard)
            let clientA = LiveSurfaceClient(
                api: phoneA.api,
                profileStore: phoneA.profiles,
                boundHost: phoneA.profile
            )
            let clientB = LiveSurfaceClient(
                api: phoneB.api,
                profileStore: phoneB.profiles,
                boundHost: phoneB.profile
            )
            let created = try await clientA.createSurface(
                sessionId: sessionId,
                request: LiveSurfaceCreateRequest(
                    kind: .android,
                    targetId: DeviceTools.emulatorId,
                    viewerMode: .mobileSingle,
                    maxFps: 15
                )
            )
            let caps = LiveSurfaceCapabilities(surface: true, android: true, ios: true, chrome: true, remoteControl: true)
            let vmA = LiveSurfaceMirrorViewModel(reconnectSleep: { _ in })
            let vmB = LiveSurfaceMirrorViewModel(reconnectSleep: { _ in })
            await vmA.load(sessionId: sessionId, scope: .standard, capabilities: caps, client: clientA)
            await vmB.load(sessionId: sessionId, scope: .standard, capabilities: caps, client: clientB)

            vmA.openOverlay(client: clientA)
            try await desk.wait("viewer A opened") { vmA.isShowingOverlay && vmA.activeSurface?.surfaceId == created.surfaceId }
            try await desk.wait("viewer A sees the live screen") { vmA.activeSurface?.state == .live && vmA.latestFrameData != nil }

            vmA.toggleControl()
            try await desk.wait("viewer A holds control") { vmA.holdsLocalControlLease && vmA.activeSurface?.controlOwner == .user }

            vmB.openOverlay(client: clientB)
            try await desk.wait("viewer B sees user owner") { vmB.activeSurface?.controlOwner == .user }
            XCTAssertFalse(vmB.holdsLocalControlLease)
            XCTAssertEqual(
                LiveSurfaceMirrorCopy.controlStatusTitle(
                    surface: try XCTUnwrap(vmB.activeSurface),
                    isReadonly: false,
                    holdsLocalControlLease: vmB.holdsLocalControlLease
                ),
                "다른 기기에서 다루는 중"
            )

            try await desk.wait("viewer B sees the live screen") { vmB.activeSurface?.state == .live && vmB.latestFrameData != nil }
            vmB.toggleControl()
            try await desk.wait("viewer B takes over control") { vmB.holdsLocalControlLease && vmB.activeSurface?.controlOwner == .user }
            try await desk.wait("viewer A loses control lease") { !vmA.holdsLocalControlLease }

            vmA.closeOverlay(client: clientA)
            vmB.closeOverlay(client: clientB)

            await vmA.stopActiveSurface(client: clientA)
            XCTAssertTrue(vmA.surfaces.isEmpty)
            try await desk.wait("server deletes surface after stop") {
                try await clientB.listSurfaces(sessionId: sessionId).surfaces.isEmpty
            }
            await vmB.refreshSurfaces(client: clientB)
            XCTAssertTrue(vmB.surfaces.isEmpty)
        }
    }

    func testStoppedAvdBootReuseCloseAndPowerOffAgainstRealServer() async throws {
        try await run(avdState: "stopped", avdBootBehavior: "succeed") { desk, tools in
            let sessionId = try await makeSession(on: desk, suffix: "avd-boot")
            let client = liveClient(try await desk.pair(.standard))
            try await desk.wait("서버 능력 확인") { try await client.fetchCapabilities().android }

            let model = LiveSurfaceMirrorViewModel()
            await model.load(sessionId: sessionId, scope: .standard, client: client)
            await model.openDevices(client: client)
            let avdChoice = try choice(model, .android)
            XCTAssertEqual(avdChoice.targetId, "avd:Pixel_10")
            XCTAssertTrue(avdChoice.requiresBoot)
            XCTAssertTrue(tools.emulatorLog.isEmpty)

            await model.open(avdChoice, client: client)
            try await desk.wait("AVD 부팅 후 화면 수신") { model.isShowingOverlay && model.latestFrameData != nil }
            XCTAssertTrue(tools.emulatorLog.contains("-avd Pixel_10 -no-window -no-audio -no-boot-anim"), tools.emulatorLog)
            XCTAssertEqual(tools.emulatorLog.split(separator: "\n").count, 1)

            model.textInputDraft = "보존 초안"
            model.closeOverlay(client: client)
            XCTAssertEqual(model.presentation, .devices)
            XCTAssertEqual(model.textInputDraft, "보존 초안")
            XCTAssertFalse(tools.adbLog.contains("emu kill"))

            try await desk.wait("기기 재조회로 실행 중 시리얼 확인") {
                model.deviceList.devices.contains { $0.deviceId == DeviceTools.emulatorId && $0.isRunning }
            }
            let reusedChoice = try choice(model, .android)
            XCTAssertEqual(reusedChoice.targetId, DeviceTools.emulatorId)
            XCTAssertFalse(reusedChoice.requiresBoot)

            await model.open(reusedChoice, client: client)
            try await desk.wait("재사용 화면 수신") { model.isShowingOverlay && model.latestFrameData != nil }
            XCTAssertEqual(tools.emulatorLog.split(separator: "\n").count, 1)
            XCTAssertTrue(model.canPowerOffActiveDevice(client: client))

            model.requestPowerOffConfirmation(client: client)
            XCTAssertNotNil(model.powerOffAlert)
            await model.confirmPowerOff(client: client)
            try await desk.wait("전원 종료 후 adb emu kill 실행") { tools.adbLog.contains("emu kill") }
            XCTAssertTrue(model.surfaces.isEmpty)
            model.close()
        }
    }

    func testStoppedAvdBootFailurePreservesReasonAgainstRealServer() async throws {
        try await run(avdState: "stopped", avdBootBehavior: "fail") { desk, tools in
            let sessionId = try await makeSession(on: desk, suffix: "avd-fail")
            let client = liveClient(try await desk.pair(.standard))
            try await desk.wait("서버 능력 확인") { try await client.fetchCapabilities().android }

            let model = LiveSurfaceMirrorViewModel()
            await model.load(sessionId: sessionId, scope: .standard, client: client)
            await model.openDevices(client: client)
            let avdChoice = try choice(model, .android)
            XCTAssertEqual(avdChoice.targetId, "avd:Pixel_10")

            await model.open(avdChoice, client: client)
            try await desk.wait("부팅 실패 복귀") { model.presentation == .devices && model.errorMessage != nil }
            XCTAssertEqual(model.errorMessage, LiveSurfaceOpenCopy.bootFailed)
            XCTAssertFalse(model.isAuthRevoked)
            XCTAssertFalse(tools.adbLog.contains("emu kill"))
            model.close()
        }
    }

    func testProjectScopedPhoneShutdownForbiddenPreservesMirrorAndSession() async throws {
        try await run(avdState: "running") { desk, tools in
            let (projectId, sessionId) = try await makeProjectAndSession(on: desk, suffix: "scoped-shutdown")
            let client = liveClient(try await desk.pair(.standard, projectIds: [projectId]))
            try await desk.wait("서버 능력 확인") { try await client.fetchCapabilities().android }

            let model = LiveSurfaceMirrorViewModel()
            await model.load(sessionId: sessionId, scope: .standard, client: client)
            await model.openDevices(client: client)
            let android = try choice(model, .android)
            await model.open(android, client: client)
            try await desk.wait("프로젝트 스코프 미러 수신") { model.isShowingOverlay && model.latestFrameData != nil }
            model.textInputDraft = "스코프 초안"
            XCTAssertTrue(model.canPowerOffActiveDevice(client: client))

            model.requestPowerOffConfirmation(client: client)
            await model.confirmPowerOff(client: client)
            XCTAssertFalse(model.isAuthRevoked)
            XCTAssertTrue(model.isShowingOverlay)
            XCTAssertTrue(model.canOpenDevices)
            XCTAssertEqual(model.surfaces.count, 1)
            XCTAssertEqual(model.textInputDraft, "스코프 초안")
            XCTAssertEqual(model.errorMessage, LiveSurfaceOpenCopy.powerOffForbidden)
            XCTAssertFalse(tools.adbLog.contains("emu kill"))

            model.closeOverlay(client: client)
            XCTAssertEqual(model.presentation, .devices)
            model.close()
        }
    }

    func testProjectScopedPhoneBlocksStoppedAvdWithReasonAndKeepsRunningConnection() async throws {
        try await run(avdState: "running", extraStoppedAvds: ["Tablet_Off"]) { desk, tools in
            let (projectId, sessionId) = try await makeProjectAndSession(on: desk, suffix: "scoped-canboot")
            let client = liveClient(try await desk.pair(.standard, projectIds: [projectId]))
            try await desk.wait("서버 능력 확인") { try await client.fetchCapabilities().android }

            let listed = try await client.listDevices()
            let stopped = try XCTUnwrap(listed.first { $0.deviceId == "avd:Tablet_Off" })
            XCTAssertEqual(stopped.canBoot, false)
            XCTAssertNotNil(stopped.bootBlockedReason)

            let model = LiveSurfaceMirrorViewModel()
            await model.load(sessionId: sessionId, scope: .standard, client: client)
            await model.openDevices(client: client)
            let blockedChoice = try XCTUnwrap(model.choices.first { $0.targetId == "avd:Tablet_Off" })
            XCTAssertEqual(blockedChoice.availability, .unavailable(reason: LiveSurfaceOpenCopy.scopedBootForbidden))
            XCTAssertFalse(blockedChoice.requiresBoot)
            XCTAssertEqual(model.statusText(of: blockedChoice), "제한됨")

            await model.open(blockedChoice, client: client)
            let forced = LiveSurfaceChoice(kind: .android, targetId: "avd:Tablet_Off", name: "Tablet_Off", availability: .closed)
            await model.open(forced, client: client)
            XCTAssertEqual(model.errorMessage, LiveSurfaceOpenCopy.scopedBootForbidden)
            XCTAssertTrue(tools.emulatorLog.isEmpty)

            let running = try XCTUnwrap(model.choices.first { $0.targetId == DeviceTools.emulatorId })
            await model.open(running, client: client)
            try await desk.wait("실행 중 기기 연결 유지") { model.isShowingOverlay && model.latestFrameData != nil }
            model.textInputDraft = "유지 초안"
            model.requestPowerOffConfirmation(client: client)
            await model.confirmPowerOff(client: client)
            XCTAssertFalse(model.isAuthRevoked)
            XCTAssertTrue(model.isShowingOverlay)
            XCTAssertEqual(model.textInputDraft, "유지 초안")
            XCTAssertEqual(model.errorMessage, LiveSurfaceOpenCopy.powerOffForbidden)
            XCTAssertFalse(tools.adbLog.contains("emu kill"))
            XCTAssertTrue(tools.emulatorLog.isEmpty)

            model.closeOverlay(client: client)
            XCTAssertEqual(model.presentation, .devices)
            XCTAssertEqual(model.textInputDraft, "유지 초안")
            model.close()
        }
    }
}
#endif
