#if os(macOS)
@testable import AgentFlowData
import AgentFlowDomain
import AgentFlowFeatures
import Darwin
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
