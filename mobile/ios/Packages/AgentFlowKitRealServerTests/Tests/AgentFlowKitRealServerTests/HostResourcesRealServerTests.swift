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
            let phone = try await desk.pair(.standard)
            let workItemsRepo = WorkspaceClient(api: phone.api, profiles: phone.profiles, host: phone.profile).workItemsRepository()
            let devicesRepo = LiveSurfaceRepository(
                apiClient: phone.api,
                profileStore: phone.profiles,
                approvals: phone.repository()
            )
            let directory = try await devicesRepo.fetchDevices()
            let currentDevice = try XCTUnwrap(directory.devices.first(where: \.isCurrent))

            var conn = ConnectionState(profiles: [phone.profile], activeProfileId: phone.profile.id)
            let scopeBefore = HostDraftScope(conn)

            let item = SessionWorkItem(
                id: "wi-live-1",
                sessionId: "sess-live-1",
                projectId: "proj-live-1",
                originTurnSeq: 1,
                title: "검증 항목",
                assignee: "ops",
                dependsOn: [],
                verbatimConstraint: nil,
                status: .open,
                evidenceRef: nil,
                revision: 1,
                createdAt: "2026-12-26T00:00:00Z",
                updatedAt: "2026-12-26T00:00:00Z"
            )
            struct StaticRepo: SessionWorkItemsRepository {
                let items: [SessionWorkItem]
                func fetchWorkItems(sessionId: String) async throws -> SessionWorkItemsSnapshot {
                    SessionWorkItemsSnapshot(
                        sessionId: sessionId,
                        workItems: items,
                        completionAuthority: "run.done",
                        isRunDoneTruth: false
                    )
                }
                func createWorkItem(sessionId: String, input: SessionWorkItemCreateInput) async throws -> SessionWorkItemMutationResult {
                    throw DomainError.unauthorized
                }
                func transitionWorkItem(
                    sessionId: String,
                    workItemId: String,
                    input: SessionWorkItemTransitionInput
                ) async throws -> SessionWorkItemMutationResult {
                    throw DomainError.unauthorized
                }
                func fetchHistory(sessionId: String, workItemId: String?) async throws -> SessionWorkItemsHistorySnapshot {
                    SessionWorkItemsHistorySnapshot(
                        sessionId: sessionId,
                        workItemId: workItemId,
                        workItem: nil,
                        history: [],
                        completionAuthority: "run.done",
                        isRunDoneTruth: false
                    )
                }
            }
            let vm = SessionWorkItemsViewModel()
            await vm.load(
                sessionId: "sess-live-1",
                hostId: phone.profile.id,
                authContextKey: "\(phone.profile.id):1:standard:1",
                preserveDrafts: false,
                repository: StaticRepo(items: [item])
            )
            vm.setEvidenceDraft("만료 직전 작성 초안", forItemId: item.id)

            _ = try await desk.call("DELETE", "/api/mobile/devices/\(currentDevice.id)")
            do {
                _ = try await workItemsRepo.fetchWorkItems(sessionId: "sess-live-1")
                XCTFail("Expected 401 unauthorized after revoking mobile device")
            } catch DomainError.unauthorized {
                conn.requiresRepair = true
            }

            XCTAssertEqual(HostDraftScope(conn), scopeBefore)
            XCTAssertFalse(SessionWorkItemsSectionView.canSubmitSheetAction(canMutate: true, isExpired: conn.requiresRepair, isMutating: false, hasRequiredText: true))
            await vm.load(sessionId: "sess-live-1", hostId: phone.profile.id, authContextKey: "\(phone.profile.id):1:standard:0", preserveDrafts: conn.requiresRepair, repository: nil)
            XCTAssertEqual(vm.items.count, 1)
            XCTAssertEqual(vm.evidenceDraft(for: item), "만료 직전 작성 초안")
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
