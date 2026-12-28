@testable import AgentFlowData
@testable import AgentFlowDomain
import Darwin
import Foundation
import XCTest

final class NaraQuestionRealServerTests: XCTestCase {
    private static let testToken = "af_test_token_0123456789abcdef0123456789abcdef"

    func testLiveDeskApiClientSessionAndQuestionRefusalFlow() async throws {
        let serverBinary = try resolveServerBinary()
        let migrationsDir = try resolveMigrationsDirectory()
        let port = try allocateEphemeralPort()

        let tempRoot = FileManager.default.temporaryDirectory
            .appendingPathComponent("af-ios-real-server-\(UUID().uuidString)", isDirectory: true)
        let homeDir = tempRoot.appendingPathComponent("home", isDirectory: true)
        let dataDir = tempRoot.appendingPathComponent("data", isDirectory: true)
        let projectDir = tempRoot.appendingPathComponent("project", isDirectory: true)
        let tokenFile = tempRoot.appendingPathComponent("token", isDirectory: false)
        try FileManager.default.createDirectory(at: homeDir, withIntermediateDirectories: true)
        try FileManager.default.createDirectory(at: dataDir, withIntermediateDirectories: true)
        try FileManager.default.createDirectory(at: projectDir, withIntermediateDirectories: true)
        try Data((Self.testToken + "\n").utf8).write(to: tokenFile)
        try FileManager.default.setAttributes([.posixPermissions: 0o600], ofItemAtPath: tokenFile.path)

        let process = Process()
        process.executableURL = serverBinary
        var env = ProcessInfo.processInfo.environment
        env["HOME"] = homeDir.path
        env["AF_HOME"] = homeDir.appendingPathComponent(".agent-flow", isDirectory: true).path
        env["AFDESK_HOME"] = homeDir.path
        process.environment = env
        process.arguments = [
            "--host", "127.0.0.1",
            "--port", String(port),
            "--home", homeDir.path,
            "--data-dir", dataDir.path,
            "--token-file", tokenFile.path,
            "--migrations-dir", migrationsDir.path
        ]
        let stderrPipe = Pipe()
        process.standardOutput = Pipe()
        process.standardError = stderrPipe
        try process.run()
        defer {
            if process.isRunning {
                process.terminate()
                process.waitUntilExit()
            }
            try? FileManager.default.removeItem(at: tempRoot)
        }

        let baseURL = try XCTUnwrap(URL(string: "http://127.0.0.1:\(port)"))
        try await waitUntilHealthy(baseURL: baseURL, process: process, stderrPipe: stderrPipe)

        let apiClient = AgentFlowAPIClient(session: URLSession(configuration: .ephemeral))
        let tokenStore = InMemoryTokenStore()
        let profileStore = RemoteProfileStore(tokenStore: tokenStore, apiClient: apiClient)
        let profile = RemoteHostProfile(
            id: baseURL.absoluteString,
            label: "Local Test Server",
            baseURL: baseURL,
            scope: .standard
        )
        try await profileStore.saveProfile(profile, bearerToken: Self.testToken)
        _ = try await profileStore.selectProfile(id: profile.id)
        let repository = LiveAgentFlowRepository(apiClient: apiClient, profileStore: profileStore, signer: RealServerStubSigner())

        let projectsBefore = try await repository.fetchProjects()
        XCTAssertTrue(projectsBefore.isEmpty)

        var createProjectRequest = URLRequest(url: baseURL.appendingPathComponent("api/projects"))
        createProjectRequest.httpMethod = "POST"
        createProjectRequest.setValue("Bearer \(Self.testToken)", forHTTPHeaderField: "Authorization")
        createProjectRequest.setValue("application/json", forHTTPHeaderField: "Content-Type")
        createProjectRequest.httpBody = try JSONSerialization.data(withJSONObject: [
            "name": "RealServerProbe",
            "path": projectDir.path
        ])
        let (createProjectData, createProjectResponse) = try await URLSession.shared.data(for: createProjectRequest)
        let projectHTTP = try XCTUnwrap(createProjectResponse as? HTTPURLResponse)
        XCTAssertEqual(projectHTTP.statusCode, 201, String(decoding: createProjectData, as: UTF8.self))
        let projectJSON = try XCTUnwrap(JSONSerialization.jsonObject(with: createProjectData) as? [String: Any])
        let projectObj = try XCTUnwrap(projectJSON["project"] as? [String: Any])
        let createdProjectId = try XCTUnwrap(projectObj["id"] as? String)

        let projects = try await repository.fetchProjects()
        XCTAssertTrue(projects.contains { $0.id == createdProjectId && $0.name == "RealServerProbe" })

        do {
            try await repository.respondToSessionQuestion(
                sessionId: "missing-session",
                requestId: "missing-request",
                response: .cancel
            )
            XCTFail("Expected server refusal for missing session")
        } catch DomainError.serverRefused(let code, let message) {
            XCTAssertEqual(code, "session_not_found")
            let phase = SessionQuestionPhase.refusal(code: code, message: message)
            XCTAssertFalse(phase.acceptsInput)
            if case .closed = phase {} else {
                XCTFail("Expected .closed phase for session_not_found, got \(phase)")
            }
        }

        let readonlyStore = RemoteProfileStore(tokenStore: InMemoryTokenStore(), apiClient: apiClient)
        let readonlyProfile = RemoteHostProfile(
            id: baseURL.absoluteString,
            label: "Readonly Test Server",
            baseURL: baseURL,
            scope: .readonly
        )
        try await readonlyStore.saveProfile(readonlyProfile, bearerToken: Self.testToken)
        _ = try await readonlyStore.selectProfile(id: readonlyProfile.id)
        let readonlyRepository = LiveAgentFlowRepository(apiClient: apiClient, profileStore: readonlyStore, signer: RealServerStubSigner())
        do {
            try await readonlyRepository.respondToSessionQuestion(
                sessionId: "missing-session",
                requestId: "missing-request",
                response: .answer(["q0": ["o0"]])
            )
            XCTFail("Expected mobile_readonly refusal")
        } catch DomainError.serverRefused(let code, _) {
            XCTAssertEqual(code, "mobile_readonly")
        }

        var createSessionRequest = URLRequest(url: baseURL.appendingPathComponent("api/sessions"))
        createSessionRequest.httpMethod = "POST"
        createSessionRequest.setValue("Bearer \(Self.testToken)", forHTTPHeaderField: "Authorization")
        createSessionRequest.setValue("application/json", forHTTPHeaderField: "Content-Type")
        createSessionRequest.httpBody = try JSONSerialization.data(withJSONObject: [
            "provider": "claude",
            "role": "worker",
            "autonomy": "supervised",
            "cwd": projectDir.path,
            "projectId": createdProjectId,
            "title": "Wave3Probe"
        ])
        let (createSessionData, createSessionResponse) = try await URLSession.shared.data(for: createSessionRequest)
        let sessionHTTP = try XCTUnwrap(createSessionResponse as? HTTPURLResponse)
        XCTAssertTrue(
            (200...299).contains(sessionHTTP.statusCode),
            "POST /api/sessions failed (\(sessionHTTP.statusCode)): \(String(decoding: createSessionData, as: UTF8.self))"
        )
        let sessionJSON = try XCTUnwrap(JSONSerialization.jsonObject(with: createSessionData) as? [String: Any])
        let sessionObj = sessionJSON["session"] as? [String: Any]
        let sessionId = try XCTUnwrap((sessionJSON["sessionId"] as? String) ?? (sessionObj?["id"] as? String))
        let detail = try await repository.fetchSessionDetail(sessionId: sessionId)
        XCTAssertEqual(detail.session.id, sessionId)

        var createProjectlessRequest = URLRequest(url: baseURL.appendingPathComponent("api/sessions"))
        createProjectlessRequest.httpMethod = "POST"
        createProjectlessRequest.setValue("Bearer \(Self.testToken)", forHTTPHeaderField: "Authorization")
        createProjectlessRequest.setValue("application/json", forHTTPHeaderField: "Content-Type")
        createProjectlessRequest.httpBody = try JSONSerialization.data(withJSONObject: [
            "provider": "claude",
            "role": "worker",
            "autonomy": "supervised",
            "cwd": projectDir.path,
            "title": "ProjectlessProbe"
        ])
        let (createProjectlessData, createProjectlessResponse) = try await URLSession.shared.data(for: createProjectlessRequest)
        let projectlessHTTP = try XCTUnwrap(createProjectlessResponse as? HTTPURLResponse)
        XCTAssertTrue((200...299).contains(projectlessHTTP.statusCode), String(decoding: createProjectlessData, as: UTF8.self))
        let projectlessJSON = try XCTUnwrap(JSONSerialization.jsonObject(with: createProjectlessData) as? [String: Any])
        let projectlessSessionId = try XCTUnwrap((projectlessJSON["sessionId"] as? String) ?? ((projectlessJSON["session"] as? [String: Any])?["id"] as? String))
        let snapshot = try await repository.fetchProjectsSnapshot()
        XCTAssertTrue(snapshot.projectlessSessions.contains { $0.id == projectlessSessionId && $0.projectId.isEmpty })
        do {
            try await repository.respondToSessionQuestion(
                sessionId: sessionId,
                requestId: "missing-request",
                response: .cancel
            )
            XCTFail("Expected server refusal for missing question request")
        } catch DomainError.serverRefused(let code, let message) {
            let phase = SessionQuestionPhase.refusal(code: code, message: message)
            XCTAssertFalse(phase.acceptsInput)
            if case .closed = phase {} else {
                XCTFail("Expected .closed phase for \(String(describing: code)), got \(phase)")
            }
        }
    }

    private func locateRepoRoot() -> URL? {
        var cursor = URL(fileURLWithPath: #filePath).deletingLastPathComponent()
        for _ in 0..<10 {
            let candidate = cursor.appendingPathComponent("server-rs/crates/af-desk-db/migrations", isDirectory: true)
            if FileManager.default.fileExists(atPath: candidate.path) {
                return cursor
            }
            cursor.deleteLastPathComponent()
        }
        return nil
    }

    private func resolveServerBinary() throws -> URL {
        let fm = FileManager.default
        if let envPath = ProcessInfo.processInfo.environment["AFDESK_SERVER_BIN"]?.trimmingCharacters(in: .whitespacesAndNewlines),
           !envPath.isEmpty {
            let url = URL(fileURLWithPath: envPath)
            if fm.isExecutableFile(atPath: url.path) {
                return url
            }
            throw NSError(
                domain: "NaraQuestionRealServerTests",
                code: 1,
                userInfo: [NSLocalizedDescriptionKey: "AFDESK_SERVER_BIN is not executable at \(url.path)"]
            )
        }
        if let repoRoot = locateRepoRoot() {
            for rel in ["server-rs/target/debug/af-desk-server", "server-rs/target/release/af-desk-server"] {
                let candidate = repoRoot.appendingPathComponent(rel, isDirectory: false)
                if fm.isExecutableFile(atPath: candidate.path) {
                    return candidate
                }
            }
        }
        throw NSError(
            domain: "NaraQuestionRealServerTests",
            code: 1,
            userInfo: [NSLocalizedDescriptionKey: "No af-desk-server binary found via AFDESK_SERVER_BIN or server-rs/target/{debug,release}/af-desk-server"]
        )
    }

    private func resolveMigrationsDirectory() throws -> URL {
        if let repoRoot = locateRepoRoot() {
            return repoRoot.appendingPathComponent("server-rs/crates/af-desk-db/migrations", isDirectory: true)
        }
        throw NSError(
            domain: "NaraQuestionRealServerTests",
            code: 2,
            userInfo: [NSLocalizedDescriptionKey: "Could not locate server-rs/crates/af-desk-db/migrations"]
        )
    }

    private func allocateEphemeralPort() throws -> UInt16 {
        let fd = socket(AF_INET, SOCK_STREAM, 0)
        guard fd >= 0 else {
            throw NSError(domain: NSPOSIXErrorDomain, code: Int(errno))
        }
        defer { close(fd) }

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

        var boundAddr = sockaddr_in()
        var addrLen = socklen_t(MemoryLayout<sockaddr_in>.size)
        let nameResult = withUnsafeMutablePointer(to: &boundAddr) {
            $0.withMemoryRebound(to: sockaddr.self, capacity: 1) {
                getsockname(fd, $0, &addrLen)
            }
        }
        guard nameResult == 0 else {
            throw NSError(domain: NSPOSIXErrorDomain, code: Int(errno))
        }
        return UInt16(bigEndian: boundAddr.sin_port)
    }

    private func waitUntilHealthy(baseURL: URL, process: Process, stderrPipe: Pipe) async throws {
        let healthURL = baseURL.appendingPathComponent("api/health")
        for _ in 0..<80 {
            if !process.isRunning {
                let errData = stderrPipe.fileHandleForReading.readDataToEndOfFile()
                let errText = String(decoding: errData, as: UTF8.self)
                throw NSError(
                    domain: "NaraQuestionRealServerTests",
                    code: 3,
                    userInfo: [NSLocalizedDescriptionKey: "af-desk-server exited early: \(errText)"]
                )
            }
            if let (_, response) = try? await URLSession.shared.data(from: healthURL),
               let http = response as? HTTPURLResponse,
               http.statusCode == 200 {
                return
            }
            try await Task.sleep(nanoseconds: 100_000_000)
        }
        throw NSError(
            domain: "NaraQuestionRealServerTests",
            code: 4,
            userInfo: [NSLocalizedDescriptionKey: "Timed out waiting for af-desk-server health endpoint"]
        )
    }
}
