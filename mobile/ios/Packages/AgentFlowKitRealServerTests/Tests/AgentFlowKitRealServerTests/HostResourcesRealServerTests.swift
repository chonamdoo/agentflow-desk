#if os(macOS)
@testable import AgentFlowData
import AgentFlowDomain
@testable import AgentFlowFeatures
import Darwin
import Factory
import Foundation
import XCTest

@MainActor
final class HostResourcesRealServerTests: XCTestCase {
    func testUnauthenticatedHostStatusReturns401AndAuthenticatedDetectsProjectServer() async throws {
        try await LiveDesk.run { desk in
            var unauthRequest = URLRequest(url: desk.baseURL.appendingPathComponent("/api/host/status"))
            unauthRequest.httpMethod = "GET"
            let (unauthData, unauthResponse) = try await URLSession.shared.data(for: unauthRequest)
            XCTAssertEqual((unauthResponse as? HTTPURLResponse)?.statusCode, 401)
            let unauthBody = String(decoding: unauthData, as: UTF8.self)
            XCTAssertFalse(unauthBody.contains("hostResources"))

            let workDir = desk.homeDir.appendingPathComponent("host-res-proj", isDirectory: true)
            try FileManager.default.createDirectory(at: workDir, withIntermediateDirectories: true)
            let canonicalPath = try canonicalRealPath(workDir.path)
            let created = try await desk.call(
                "POST",
                "/api/projects",
                [
                    "name": "host-res-ios-live",
                    "source": ["type": "local", "path": canonicalPath]
                ]
            )
            let projectDict = try XCTUnwrap(created["project"] as? [String: Any])
            let projectId = try XCTUnwrap(projectDict["id"] as? String)

            let port = try allocateEphemeralPort()
            let process = Process()
            process.executableURL = URL(fileURLWithPath: "/usr/bin/env")
            process.arguments = ["python3", "-m", "http.server", "\(port)", "--bind", "127.0.0.1"]
            process.currentDirectoryURL = URL(fileURLWithPath: canonicalPath, isDirectory: true)
            process.standardOutput = Pipe()
            process.standardError = Pipe()
            try process.run()
            defer {
                if process.isRunning {
                    process.terminate()
                    process.waitUntilExit()
                }
            }

            try await waitUntilPortOpen(port: port, timeoutSeconds: 10)

            let phone = try await desk.pair(.standard)
            let hostRepo = LiveHostModeRepository(apiClient: phone.api, profileStore: phone.profiles)

            let deadline = Date().addingTimeInterval(15)
            var matchedServer: HostLocalServer?
            var lastServers: [HostLocalServer] = []
            while Date() < deadline && matchedServer == nil {
                let status = try await hostRepo.fetchHostStatus()
                let resources = try XCTUnwrap(status.hostResources)
                XCTAssertGreaterThanOrEqual(resources.cpuCores, 1)
                let servers = status.servers ?? []
                lastServers = servers
                let mobileFiltered = HostResourcesFormatter.sortAndFilterServers(
                    servers,
                    currentProjectId: projectId,
                    mobileOnly: true
                )
                XCTAssertEqual(mobileFiltered.count, servers.filter { $0.source == "project" }.count)
                if let match = mobileFiltered.first(where: { $0.port == port && $0.projectId == projectId }) {
                    XCTAssertEqual(match.source, "project")
                    XCTAssertEqual(match.url, "http://localhost:\(port)")
                    matchedServer = match
                } else {
                    try await Task.sleep(for: .milliseconds(500))
                }
            }

            XCTAssertNotNil(
                matchedServer,
                "Expected temporary project server on port \(port) for project \(projectId); lastServers=\(lastServers)"
            )
        }
    }

    func testStarterIssueWorkKeyPersistsAndRevokedDeviceTriggersWsUnauthorizedStop() async throws {
        actor UnauthorizedRecorder {
            private var ids: [String] = []
            private var streamFinished = false
            private var evidenceUnauthorizedCount = 0
            func record(_ id: String) { ids.append(id) }
            func markStreamFinished() { streamFinished = true }
            func recordEvidenceUnauthorized() { evidenceUnauthorizedCount += 1 }
            func snapshot() -> (ids: [String], streamFinished: Bool, evidenceUnauthorizedCount: Int) {
                (ids, streamFinished, evidenceUnauthorizedCount)
            }
        }

        try await LiveDesk.run { desk in
            let projectDir = desk.homeDir.appendingPathComponent("issue-link-proj", isDirectory: true)
            try FileManager.default.createDirectory(at: projectDir, withIntermediateDirectories: true)
            let createdProject = try await desk.call("POST", "/api/projects", [
                "name": "issue-link-proj",
                "path": projectDir.path
            ])
            let projectId = try XCTUnwrap(
                (createdProject["project"] as? [String: Any])?["id"] as? String
                    ?? (createdProject["registration"] as? [String: Any])?["projectId"] as? String
                    ?? createdProject["id"] as? String
            )

            let phone = try await desk.pair(.standard)
            let workspace = WorkspaceClient(api: phone.api, profiles: phone.profiles, host: phone.profile)
            let createdSession = try await workspace.createGeneralSession(
                projectId: projectId,
                prompt: "이슈 연결 실서버 시험",
                attachments: [],
                requestId: "req-issue-3373-live",
                provider: "claude",
                issue: SessionIssueLink(
                    number: 3373,
                    repo: "chonamdoo/agentflow-desk",
                    title: "iPhone 이슈 연결"
                ),
                workKey: "issue:chonamdoo/agentflow-desk#3373"
            )
            XCTAssertFalse(createdSession.id.isEmpty)
            XCTAssertFalse(createdSession.id.contains("'"))
            let fetched = try await desk.call("GET", "/api/sessions/\(createdSession.id)")
            let fetchedSession = fetched["session"] as? [String: Any]
            XCTAssertEqual(fetchedSession?["workKey"] as? String, "issue:chonamdoo/agentflow-desk#3373")

            let runId = "run-3373-live"
            try desk.sql("UPDATE sessions SET af_run = '\(runId)' WHERE id = '\(createdSession.id)'")
            let maybeRawToken = await phone.profiles.bearerToken(for: phone.profile.id)
            let rawToken = try XCTUnwrap(maybeRawToken)
            await assertRefused("저장 파일 증거 없는 대화 diff 409", codes: ["session_file_evidence_unavailable"]) {
                let _: SessionDiffResponseDTO = try await phone.api.post(
                    baseURL: phone.profile.baseURL,
                    path: "/api/sessions/\(createdSession.id)/diff",
                    body: SessionDiffScopeRequestDTO(kind: "session"),
                    bearerToken: rawToken
                )
            }

            let devicesRepo = LiveSurfaceRepository(
                apiClient: phone.api,
                profileStore: phone.profiles,
                approvals: phone.repository()
            )
            let liveEvidence = try await devicesRepo.fetchEvidence(
                project: projectId,
                run: runId,
                state: .needsYou,
                title: "이슈 연결 실서버 시험",
                pullRequests: []
            )
            XCTAssertEqual(liveEvidence.runId, runId)
            XCTAssertTrue(liveEvidence.diffFiles.isEmpty)

            let staleAction = RunAction(index: 0, op: "approve", label: "승인", actionKey: "stale-3373")
            do {
                _ = try await devicesRepo.performAction(
                    project: projectId,
                    run: runId,
                    action: staleAction,
                    answer: RunActionAnswer()
                )
                XCTFail("Expected server refusal for non-existent run action")
            } catch DomainError.serverRefused(let code, _) {
                XCTAssertFalse(code.isEmpty)
            }

            let recorder = UnauthorizedRecorder()
            let evidenceStore = makeEvidenceStore(
                repository: devicesRepo,
                currentHost: { phone.profile.id },
                notifyIfUnauthorized: { error in
                    if case DomainError.unauthorized = error {
                        Task { await recorder.recordEvidenceUnauthorized() }
                    }
                }
            ) { [] }
            let evidenceCard = BoardCard(
                id: "run:\(runId)",
                title: "이슈 연결 실서버 시험",
                cardState: .needsYou,
                waitingKind: .human,
                origin: .afRun(project: projectId, run: runId),
                characterSeed: runId
            )
            evidenceStore.send(.open(evidenceCard))
            try await desk.wait("증거 스토어 초기 로드") {
                evidenceStore.state.evidence?.runId == runId && !evidenceStore.state.isLoading
            }
            XCTAssertTrue(evidenceStore.state.evidence?.diffFiles.isEmpty == true)

            let realtime = LiveDeskRoomRealtimeClient(
                profileStore: phone.profiles,
                onUnauthorized: { profileId in
                    Task { await recorder.record(profileId) }
                }
            )
            let directory = try await devicesRepo.fetchDevices()
            let currentDevice = try XCTUnwrap(directory.devices.first(where: \.isCurrent))
            _ = try await desk.call("DELETE", "/api/mobile/devices/\(currentDevice.id)")

            let streamTask = Task {
                for await _ in realtime.streamHostResourcesEvents() {}
                await recorder.markStreamFinished()
            }
            defer { streamTask.cancel() }

            try await desk.wait("폐기 기기 WS 4001/401 감지 및 스트림 종료") {
                let snap = await recorder.snapshot()
                return snap.ids.contains(phone.profile.id) && snap.streamFinished
            }
            await streamTask.value

            evidenceStore.send(.perform(staleAction))
            try await desk.wait("폐기 기기 증거 작업·재조회 401 알림") {
                let snap = await recorder.snapshot()
                return snap.evidenceUnauthorizedCount >= 2
                    && evidenceStore.state.actionError != nil
                    && evidenceStore.state.errorMessage != nil
            }

            do {
                try await devicesRepo.revokeCurrentDevice()
                XCTFail("Expected 401 unauthorized when revoking already-revoked device")
            } catch DomainError.unauthorized {
            }

            PushTokenCenter.shared.update(deviceToken: Data([0xab, 0xcd]))
            let disconnectStore = AppStores.makeConnectionStore(
                connectionRepo: phone.profiles,
                deviceRepo: devicesRepo,
                pushRepo: devicesRepo,
                signer: RealServerStubSigner(),
                pairRemoteHost: PairRemoteHostUseCase(repository: phone.profiles)
            )
            disconnectStore.send(.load)
            try await desk.wait("연결 해제 대상 로드") {
                disconnectStore.state.activeProfile?.id == phone.profile.id
            }
            disconnectStore.send(.disconnectThisDevice)
            try await desk.wait("폐기 기기 연결 해제 401 후 로컬 프로필 삭제") {
                !disconnectStore.state.profiles.contains(where: { $0.id == phone.profile.id })
                    && disconnectStore.state.activeProfile?.id != phone.profile.id
                    && disconnectStore.state.disconnectError == nil
            }
            let remainingAfterDisconnect = await phone.profiles.loadProfiles()
            XCTAssertFalse(remainingAfterDisconnect.contains(where: { $0.id == phone.profile.id }))

            let signOutPhone = try await desk.pair(.standard)
            let signOutSurfaces = LiveSurfaceRepository(
                apiClient: signOutPhone.api,
                profileStore: signOutPhone.profiles,
                approvals: signOutPhone.repository()
            )
            let signOutDevices = try await signOutSurfaces.fetchDevices()
            let signOutDevice = try XCTUnwrap(signOutDevices.devices.first(where: \.isCurrent))
            _ = try await desk.call("DELETE", "/api/mobile/devices/\(signOutDevice.id)")

            Container.shared.manager.reset()
            defer { Container.shared.manager.reset() }
            Container.shared.apiClient.register { signOutPhone.api }
            Container.shared.remoteProfileStore.register { signOutPhone.profiles }
            Container.shared.biometricSigner.register { RealServerStubSigner() }

            let signOutStore = AppStores.makeConnectionStore(
                connectionRepo: signOutPhone.profiles,
                deviceRepo: signOutSurfaces,
                pushRepo: signOutSurfaces,
                signer: RealServerStubSigner(),
                pairRemoteHost: PairRemoteHostUseCase(repository: signOutPhone.profiles)
            )
            signOutStore.send(.load)
            try await desk.wait("로그아웃 대상 401 감지 및 로드") {
                signOutStore.state.activeProfile?.id == signOutPhone.profile.id
                    && signOutStore.state.requiresRepair
            }
            signOutStore.send(.signOutThisDevice)
            try await desk.wait("폐기 기기 로그아웃 401 후 로컬 프로필 삭제") {
                !signOutStore.state.profiles.contains(where: { $0.id == signOutPhone.profile.id })
                    && signOutStore.state.activeProfile?.id != signOutPhone.profile.id
                    && signOutStore.state.disconnectError == nil
            }
            let remainingAfterSignOut = await signOutPhone.profiles.loadProfiles()
            XCTAssertFalse(remainingAfterSignOut.contains(where: { $0.id == signOutPhone.profile.id }))
        }
    }

    func testRevokedDeviceTriggers401WhilePreservingDraftScopeAndWorkItemEvidenceDraft() async throws {
        try await LiveDesk.run { desk in
            let projectDir = desk.homeDir.appendingPathComponent("expired-draft-proj", isDirectory: true)
            try FileManager.default.createDirectory(at: projectDir, withIntermediateDirectories: true)
            let createdProject = try await desk.call("POST", "/api/projects", [
                "name": "expired-draft-proj",
                "path": projectDir.path
            ])
            let projectId = try XCTUnwrap(
                (createdProject["project"] as? [String: Any])?["id"] as? String
                    ?? (createdProject["registration"] as? [String: Any])?["projectId"] as? String
                    ?? createdProject["id"] as? String
            )
            let createdSession = try await desk.call("POST", "/api/sessions", [
                "projectId": projectId,
                "provider": "claude",
                "title": "만료 초안 실서버 시험"
            ])
            let sessionId = try XCTUnwrap(
                (createdSession["session"] as? [String: Any])?["id"] as? String
                    ?? createdSession["sessionId"] as? String
                    ?? createdSession["id"] as? String
            )

            let phone = try await desk.pair(.standard)
            let workItemsRepo = WorkspaceClient(api: phone.api, profiles: phone.profiles, host: phone.profile).workItemsRepository()
            let devicesRepo = LiveSurfaceRepository(
                apiClient: phone.api,
                profileStore: phone.profiles,
                approvals: phone.repository()
            )
            let directory = try await devicesRepo.fetchDevices()
            let currentDevice = try XCTUnwrap(directory.devices.first(where: \.isCurrent))

            let created = try await workItemsRepo.createWorkItem(
                sessionId: sessionId,
                input: SessionWorkItemCreateInput(
                    title: "만료 검증 항목",
                    assignee: "ops",
                    verbatimConstraint: nil,
                    idempotencyKey: "ios-expired-draft-live-1"
                )
            )
            let item = created.workItem

            var conn = ConnectionState(profiles: [phone.profile], activeProfileId: phone.profile.id)
            let scopeBefore = HostDraftScope(conn)

            let vm = SessionWorkItemsViewModel()
            await vm.load(
                sessionId: sessionId,
                hostId: phone.profile.id,
                authContextKey: "\(phone.profile.id):\(conn.pairedGeneration):standard:1",
                preserveDrafts: false,
                repository: workItemsRepo
            )
            XCTAssertEqual(vm.items.map(\.id), [item.id])
            vm.setEvidenceDraft("만료 직전 작성 초안", forItemId: item.id)

            _ = try await desk.call("DELETE", "/api/mobile/devices/\(currentDevice.id)")
            do {
                _ = try await workItemsRepo.fetchWorkItems(sessionId: sessionId)
                XCTFail("Expected 401 unauthorized after revoking mobile device")
            } catch DomainError.unauthorized {
                conn = ConnectionReducer().reduce(state: conn, intent: .sessionUnauthorized).state
            }

            XCTAssertTrue(conn.requiresRepair)
            XCTAssertEqual(HostDraftScope(conn), scopeBefore)
            XCTAssertFalse(SessionWorkItemsSectionView.canSubmitSheetAction(canMutate: true, isExpired: conn.requiresRepair, isMutating: false, hasRequiredText: true))
            await vm.load(
                sessionId: sessionId,
                hostId: phone.profile.id,
                authContextKey: "\(phone.profile.id):\(conn.pairedGeneration):standard:0",
                preserveDrafts: conn.requiresRepair,
                repository: nil
            )
            XCTAssertEqual(vm.items.map(\.id), [item.id])
            XCTAssertEqual(vm.evidenceDraft(for: item), "만료 직전 작성 초안")
        }
    }

    func testPushTokenRoundTripsQuietHoursAndUnauthenticatedReturns401OnRealServer() async throws {
        try await LiveDesk.run { desk in
            var unauthRequest = URLRequest(url: desk.baseURL.appendingPathComponent("/api/mobile/push-token"))
            unauthRequest.httpMethod = "POST"
            unauthRequest.setValue("application/json", forHTTPHeaderField: "Content-Type")
            unauthRequest.httpBody = Data(#"{"platform":"apns","token":"deadbeef01"}"#.utf8)
            let (_, unauthResponse) = try await URLSession.shared.data(for: unauthRequest)
            XCTAssertEqual((unauthResponse as? HTTPURLResponse)?.statusCode, 401)

            let phone = try await desk.pair(.standard)
            let repo = LiveSurfaceRepository(apiClient: phone.api, profileStore: phone.profiles, approvals: phone.repository())
            try await repo.registerApnsToken(
                "0123456789abcdef0123456789abcdef",
                quietHours: QuietHoursSchedule(
                    enabled: true,
                    start: "23:15",
                    end: "06:45",
                    timezone: "Asia/Seoul"
                )
            )
            try await repo.registerApnsToken(
                "0123456789abcdef0123456789abcdef",
                quietHours: QuietHoursSchedule(
                    enabled: false,
                    start: "22:00",
                    end: "07:00",
                    timezone: "America/New_York"
                )
            )
            let directory = try await repo.fetchDevices()
            let currentDevice = try XCTUnwrap(directory.devices.first(where: \.isCurrent))
            _ = try await desk.call("DELETE", "/api/mobile/devices/\(currentDevice.id)")
            do {
                try await repo.registerApnsToken(
                    "0123456789abcdef0123456789abcdef",
                    quietHours: QuietHoursSchedule(enabled: true, start: "22:00", end: "07:00", timezone: "Asia/Seoul")
                )
                XCTFail("Expected DomainError.unauthorized after revoking current device")
            } catch DomainError.unauthorized {
            }
        }
    }

    private func canonicalRealPath(_ path: String) throws -> String {
        var buffer = [CChar](repeating: 0, count: Int(PATH_MAX))
        guard let resolved = Darwin.realpath(path, &buffer) else {
            throw NSError(domain: NSPOSIXErrorDomain, code: Int(errno))
        }
        return String(cString: resolved)
    }

    private func allocateEphemeralPort() throws -> Int {
        let fd = Darwin.socket(AF_INET, SOCK_STREAM, 0)
        guard fd >= 0 else {
            throw NSError(domain: NSPOSIXErrorDomain, code: Int(errno))
        }
        defer { Darwin.close(fd) }
        var addr = sockaddr_in()
        addr.sin_len = UInt8(MemoryLayout<sockaddr_in>.size)
        addr.sin_family = sa_family_t(AF_INET)
        addr.sin_port = 0
        addr.sin_addr = in_addr(s_addr: inet_addr("127.0.0.1"))
        let bindResult = withUnsafePointer(to: &addr) {
            $0.withMemoryRebound(to: sockaddr.self, capacity: 1) {
                Darwin.bind(fd, $0, socklen_t(MemoryLayout<sockaddr_in>.size))
            }
        }
        guard bindResult == 0 else {
            throw NSError(domain: NSPOSIXErrorDomain, code: Int(errno))
        }
        var len = socklen_t(MemoryLayout<sockaddr_in>.size)
        let nameResult = withUnsafeMutablePointer(to: &addr) {
            $0.withMemoryRebound(to: sockaddr.self, capacity: 1) {
                Darwin.getsockname(fd, $0, &len)
            }
        }
        guard nameResult == 0 else {
            throw NSError(domain: NSPOSIXErrorDomain, code: Int(errno))
        }
        return Int(UInt16(bigEndian: addr.sin_port))
    }

    private func waitUntilPortOpen(port: Int, timeoutSeconds: TimeInterval) async throws {
        let deadline = Date().addingTimeInterval(timeoutSeconds)
        while Date() < deadline {
            let fd = Darwin.socket(AF_INET, SOCK_STREAM, 0)
            if fd >= 0 {
                var addr = sockaddr_in()
                addr.sin_len = UInt8(MemoryLayout<sockaddr_in>.size)
                addr.sin_family = sa_family_t(AF_INET)
                addr.sin_port = UInt16(port).bigEndian
                addr.sin_addr = in_addr(s_addr: inet_addr("127.0.0.1"))
                let connected = withUnsafePointer(to: &addr) {
                    $0.withMemoryRebound(to: sockaddr.self, capacity: 1) {
                        Darwin.connect(fd, $0, socklen_t(MemoryLayout<sockaddr_in>.size))
                    }
                }
                Darwin.close(fd)
                if connected == 0 {
                    return
                }
            }
            try await Task.sleep(for: .milliseconds(100))
        }
        XCTFail("Temporary server failed to bind on port \(port)")
    }
}
#endif
