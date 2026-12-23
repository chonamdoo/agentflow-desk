@testable import AgentFlowData
import AgentFlowDomain
@testable import AgentFlowFeatures
import Foundation
import XCTest

#if os(macOS)
final class FileRestoreRealServerTests: XCTestCase {
    private struct Desk {
        let baseURL: URL
        let ownerToken: String
        let repo: URL

        var note: URL { repo.appendingPathComponent("note.txt") }
        var made: URL { repo.appendingPathComponent("made.txt") }

        func text(_ file: URL) throws -> String { try String(contentsOf: file, encoding: .utf8) }
        func write(_ text: String, to file: URL) throws { try text.write(to: file, atomically: true, encoding: .utf8) }
    }

    private static func git(_ arguments: [String], in directory: URL) throws {
        let process = Process()
        process.executableURL = URL(fileURLWithPath: "/usr/bin/git")
        process.arguments = ["-c", "user.name=Tester", "-c", "user.email=tester@example.com"] + arguments
        process.currentDirectoryURL = directory
        var environment = ProcessInfo.processInfo.environment.filter { !$0.key.hasPrefix("GIT_") }
        environment["GIT_CONFIG_GLOBAL"] = "/dev/null"
        environment["GIT_CONFIG_SYSTEM"] = "/dev/null"
        process.environment = environment
        let output = Pipe()
        process.standardOutput = output
        process.standardError = output
        try process.run()
        let data = output.fileHandleForReading.readDataToEndOfFile()
        process.waitUntilExit()
        guard process.terminationStatus == 0 else {
            throw NSError(
                domain: "FileRestoreRealServerTests", code: 1,
                userInfo: [NSLocalizedDescriptionKey: String(decoding: data, as: UTF8.self)]
            )
        }
    }

    @MainActor
    private static func call(
        _ desk: Desk, _ method: String, _ path: String, token: String?, body: [String: Any]? = nil
    ) async throws -> [String: Any] {
        var request = URLRequest(url: try XCTUnwrap(URL(string: desk.baseURL.absoluteString + path)))
        request.httpMethod = method
        if let token { request.setValue("Bearer \(token)", forHTTPHeaderField: "Authorization") }
        if let body {
            request.setValue("application/json", forHTTPHeaderField: "Content-Type")
            request.httpBody = try JSONSerialization.data(withJSONObject: body)
        }
        let (data, response) = try await URLSession.shared.data(for: request)
        let status = (response as? HTTPURLResponse)?.statusCode ?? 0
        guard (200..<300).contains(status) else {
            throw NSError(
                domain: "FileRestoreRealServerTests", code: status,
                userInfo: [NSLocalizedDescriptionKey: "\(method) \(path): \(status) \(String(decoding: data, as: UTF8.self))"]
            )
        }
        return (try? JSONSerialization.jsonObject(with: data) as? [String: Any]) ?? [:]
    }

    @MainActor
    private static func phone(_ desk: Desk, token scope: MobileScope) async throws -> FileRestoreClient {
        let pair = try await call(
            desk, "POST", "/api/network/mobile-pair", token: desk.ownerToken,
            body: ["allowLoopback": true, "scope": scope.rawValue]
        )
        let exchange = try await call(
            desk, "POST", "/api/auth/pair/exchange", token: nil,
            body: [
                "code": try XCTUnwrap(pair["code"] as? String), "scope": scope.rawValue,
                "deviceName": "iOS restore", "platform": "ios"
            ]
        )
        let token = try XCTUnwrap(exchange["sessionToken"] as? String)
        let api = AgentFlowAPIClient(connectionIdStore: RealtimeConnectionIdStore())
        let profiles = RemoteProfileStore(tokenStore: RealServerTokenStore(), apiClient: api)
        let profile = RemoteHostProfile(id: scope.rawValue, label: "Desk", baseURL: desk.baseURL, scope: .standard)
        try await profiles.saveProfile(profile, bearerToken: token)
        _ = try await profiles.selectProfile(id: profile.id)
        return FileRestoreClient(api: api, profiles: profiles, host: profile)
    }

    @MainActor
    private static func conversation(_ desk: Desk, role: String) async throws -> String {
        _ = try await call(desk, "POST", "/api/setup/complete", token: desk.ownerToken, body: [:])
        let project = try await call(
            desk, "POST", "/api/projects", token: desk.ownerToken, body: ["name": "restore", "path": desk.repo.path]
        )
        let session = try await call(
            desk, "POST", "/api/sessions", token: desk.ownerToken,
            body: [
                "projectId": try XCTUnwrap((project["project"] as? [String: Any])?["id"] as? String), "cwd": desk.repo.path, "title": "되돌리기",
                "provider": "claude", "role": role, "autonomy": "supervised"
            ]
        )
        return try XCTUnwrap(session["sessionId"] as? String)
    }

    @MainActor
    private static func savedPoints(_ desk: Desk, _ session: String) async throws -> Int {
        let body = try await call(desk, "GET", "/api/sessions/\(session)/checkpoints", token: desk.ownerToken)
        return try XCTUnwrap(body["checkpoints"] as? [Any]).count
    }

    @MainActor
    private static func waitUntil(_ what: String, _ ready: @MainActor () async throws -> Bool) async throws {
        let deadline = Date().addingTimeInterval(30)
        while Date() < deadline {
            if try await ready() { return }
            try await Task.sleep(for: .milliseconds(100))
        }
        throw NSError(domain: "FileRestoreRealServerTests", code: 1, userInfo: [NSLocalizedDescriptionKey: "timed out: \(what)"])
    }

    @MainActor
    private static func turn(_ desk: Desk, _ session: String, _ text: String) async throws {
        _ = try await call(
            desk, "POST", "/api/sessions/\(session)/messages", token: desk.ownerToken, body: ["text": text]
        )
        try await waitUntil("\(text) finished") {
            let detail = try await call(desk, "GET", "/api/sessions/\(session)", token: desk.ownerToken)
            return (detail["session"] as? [String: Any])?["status"] as? String == "idle"
        }
    }

    @MainActor
    private static func twoTurns(_ desk: Desk) async throws -> String {
        let session = try await conversation(desk, role: "agent")
        try await turn(desk, session, "날짜 넣어 줘")
        try await waitUntil("the first point") { try await savedPoints(desk, session) == 2 }
        try desk.write("둘째", to: desk.note)
        try desk.write("새 파일", to: desk.made)
        try await turn(desk, session, "마감일도 넣어 줘")
        try await waitUntil("the second point") { try await savedPoints(desk, session) == 3 }
        return session
    }

    @MainActor
    func testTheFilesGoBackToBeforeTheChosenAnswer() async throws {
        try await withDesk { desk in
            let session = try await Self.twoTurns(desk)
            let phone = try await Self.phone(desk, token: .standard)
            let work = SessionFileRestore(sessionID: session, viewOnly: false, service: { phone })
            await work.open()?.value
            guard case .loaded(let timeline) = work.reading else { return XCTFail("\(work.reading)") }
            XCTAssertNil(timeline.block)
            XCTAssertEqual(timeline.points.map(\.title), ["마감일도 넣어 줘", "날짜 넣어 줘"])
            XCTAssertTrue(timeline.points.allSatisfy { $0.date != nil })
            work.choose(try XCTUnwrap(timeline.points.first))
            work.ask()
            work.sheetClosed()
            XCTAssertEqual(try desk.text(desk.note), "둘째")
            await work.confirm()?.value
            XCTAssertEqual(
                FileRestoreWords.done(work.outcome),
                "‘마감일도 넣어 줘’ 앞으로 되돌렸어요. 파일 1개를 되돌리고, 새로 만든 파일 1개를 지웠어요. 대화 내용은 그대로 남아 있어요."
            )
            XCTAssertEqual(try desk.text(desk.note), "처음")
            XCTAssertFalse(FileManager.default.fileExists(atPath: desk.made.path))
        }
    }

    @MainActor
    func testAViewOnlyPhoneReadsThePointsButTheServerKeepsTheFiles() async throws {
        try await withDesk { desk in
            let session = try await Self.twoTurns(desk)
            let phone = try await Self.phone(desk, token: .readonly)
            let points = try await phone.timeline(sessionID: session).points
            XCTAssertEqual(points.map(\.title), ["마감일도 넣어 줘", "날짜 넣어 줘"])
            let result = try await phone.restore(sessionID: session, turnID: try XCTUnwrap(points.first).turnID)
            guard case .refused(let reason) = result else { return XCTFail("\(result)") }
            XCTAssertTrue(reason.contains("권한"), reason)
            XCTAssertEqual(try desk.text(desk.note), "둘째")
            XCTAssertEqual(try desk.text(desk.made), "새 파일")
        }
    }

    @MainActor
    func testAPmConversationHasNoPointToGoBackTo() async throws {
        try await withDesk { desk in
            let session = try await Self.conversation(desk, role: "pm")
            try await Self.turn(desk, session, "상태 알려 줘")
            let timeline = try await Self.phone(desk, token: .standard).timeline(sessionID: session)
            XCTAssertEqual(timeline, FileRestoreTimeline(points: [], block: .notAvailable))
            let saved = try await Self.savedPoints(desk, session)
            XCTAssertEqual(saved, 0)
        }
    }

    @MainActor
    private func withDesk(_ body: @MainActor (Desk) async throws -> Void) async throws {
        guard let serverBin = ProcessInfo.processInfo.environment["AFDESK_SERVER_BIN"]?
            .trimmingCharacters(in: .whitespacesAndNewlines),
              !serverBin.isEmpty, FileManager.default.isExecutableFile(atPath: serverBin) else {
            return XCTFail("AFDESK_SERVER_BIN must point to an executable af-desk-server binary")
        }
        var root = URL(fileURLWithPath: #filePath)
        for _ in 0..<7 { root.deleteLastPathComponent() }
        let repo = FileManager.default.temporaryDirectory
            .appendingPathComponent("af-ios-restore-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: repo, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: repo) }
        try Self.git(["init", "-q", "-b", "main"], in: repo)
        try "처음".write(to: repo.appendingPathComponent("note.txt"), atomically: true, encoding: .utf8)
        try Self.git(["add", "-A"], in: repo)
        try Self.git(["commit", "-qm", "base"], in: repo)
        let server = try RealAfDeskServerHandle.start(
            serverBinPath: serverBin,
            migrationsDir: root.appendingPathComponent("server-rs/crates/af-desk-db/migrations", isDirectory: true)
        )
        let desk = Desk(baseURL: server.baseURL, ownerToken: server.token, repo: repo)
        do {
            try await body(desk)
        } catch {
            await server.stop()
            throw error
        }
        await server.stop()
    }
}
#endif
