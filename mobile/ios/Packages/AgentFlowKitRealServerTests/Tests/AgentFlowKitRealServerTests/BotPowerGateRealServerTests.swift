import AgentFlowAGUI
@testable import AgentFlowData
import AgentFlowDomain
@testable import AgentFlowFeatures
import Foundation
import XCTest

#if os(macOS)
final class RealServerTokenStore: SecureTokenStore, @unchecked Sendable {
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

struct RealServerStubSigner: BiometricSigner {
    var isHardwareSecureEnclaveAvailable: Bool { true }
    func existingPublicKey() -> String? { nil }
    func createKeyIfNeeded() throws -> String { "stub-key" }
    func sign(payload: String, reason: String) async -> Result<String, DomainError> { .success("sig") }
}

final class LockedDataBuffer: @unchecked Sendable {
    private let lock = NSLock()
    private var storage = Data()

    func append(_ data: Data) {
        guard !data.isEmpty else { return }
        lock.lock()
        storage.append(data)
        lock.unlock()
    }

    func snapshot() -> Data {
        lock.lock()
        defer { lock.unlock() }
        return storage
    }
}

final class RealAfDeskServerHandle {
    let baseURL: URL
    let token: String
    let homeDir: URL
    let gateDir: URL
    let holdingFile: URL
    let releaseFile: URL
    let powerStateFile: URL
    let rootDir: URL
    private let process: Process
    private let stdoutHandle: FileHandle
    private let stderrHandle: FileHandle

    private init(
        baseURL: URL,
        token: String,
        rootDir: URL,
        homeDir: URL,
        gateDir: URL,
        holdingFile: URL,
        releaseFile: URL,
        powerStateFile: URL,
        process: Process,
        stdoutHandle: FileHandle,
        stderrHandle: FileHandle
    ) {
        self.baseURL = baseURL
        self.token = token
        self.rootDir = rootDir
        self.homeDir = homeDir
        self.gateDir = gateDir
        self.holdingFile = holdingFile
        self.releaseFile = releaseFile
        self.powerStateFile = powerStateFile
        self.process = process
        self.stdoutHandle = stdoutHandle
        self.stderrHandle = stderrHandle
    }

    static func start(
        serverBinPath: String, migrationsDir: URL, providerScriptOverride: String? = nil,
        extraEnvironment: [String: String] = [:],
        prepare: (@Sendable (URL, URL) throws -> Void)? = nil
    ) throws -> sending RealAfDeskServerHandle {
        let fm = FileManager.default
        let rootDir = fm.temporaryDirectory.appendingPathComponent("af-ios-410-\(UUID().uuidString)", isDirectory: true)
        let homeDir = rootDir.appendingPathComponent("home", isDirectory: true)
        let userHomeDir = rootDir.appendingPathComponent("user-home", isDirectory: true)
        let afStateDir = rootDir.appendingPathComponent("af-state", isDirectory: true)
        let gateDir = rootDir.appendingPathComponent("gate", isDirectory: true)
        try fm.createDirectory(at: homeDir, withIntermediateDirectories: true)
        try fm.createDirectory(at: userHomeDir.appendingPathComponent(".claude", isDirectory: true), withIntermediateDirectories: true)
        try fm.createDirectory(at: userHomeDir.appendingPathComponent(".codex", isDirectory: true), withIntermediateDirectories: true)
        try fm.createDirectory(at: afStateDir, withIntermediateDirectories: true)
        try fm.createDirectory(at: gateDir, withIntermediateDirectories: true)
        try "# Test\n".write(
            to: userHomeDir.appendingPathComponent(".claude/CLAUDE.md"),
            atomically: true,
            encoding: .utf8
        )

        let token = UUID().uuidString.replacingOccurrences(of: "-", with: "").lowercased()
            + UUID().uuidString.replacingOccurrences(of: "-", with: "").lowercased()
        let tokenFile = homeDir.appendingPathComponent("install-token")
        try (token + "\n").write(to: tokenFile, atomically: true, encoding: .utf8)
        try fm.setAttributes([.posixPermissions: 0o600], ofItemAtPath: tokenFile.path)

        let holdingFile = gateDir.appendingPathComponent("holding")
        let releaseFile = gateDir.appendingPathComponent("release")
        let powerStateFile = rootDir.appendingPathComponent("power-state.json")
        try #"{"darkWake":false,"settled":true,"epoch":1}"#.write(
            to: powerStateFile,
            atomically: true,
            encoding: .utf8
        )

        let providerBin = rootDir.appendingPathComponent("fake-provider.sh")
        let providerScript = """
        #!/bin/sh
        set -eu
        CLI_ARGS="$*"
        INPUT=$(cat 2>/dev/null || true)
        ALL="$CLI_ARGS $INPUT"
        emit_rest() {
          TEXT="$1"
          case "$CLI_ARGS" in
            *exec*)
              printf '{"type":"item.completed","item":{"id":"m1","type":"agent_message","text":"%s"}}\\n' "$TEXT"
              printf '{"type":"turn.completed","usage":{"input_tokens":1,"output_tokens":1}}\\n'
              ;;
            *)
              printf '{"type":"result","subtype":"success","session_id":"ios-410-session","result":"%s"}\\n' "$TEXT"
              ;;
          esac
        }
        case "$ALL" in
          *AFTER_RETRACT_SURVIVES*)
            case "$CLI_ARGS" in
              *exec*) printf '{"type":"thread.started","thread_id":"ios-410-thread"}\\n' ;;
            esac
            emit_rest "FOLLOWUP_COMPLETED"
            exit 0
            ;;
          *HOLD_TURN_MARKER*)
            case "$CLI_ARGS" in
              *exec*) printf '{"type":"thread.started","thread_id":"ios-410-thread"}\\n' ;;
            esac
            : > "\(holdingFile.path)"
            while [ ! -f "\(releaseFile.path)" ]; do
              sleep 0.05
            done
            emit_rest "HOLD_COMPLETED"
            exit 0
            ;;
          *)
            case "$CLI_ARGS" in
              *exec*) printf '{"type":"thread.started","thread_id":"ios-410-thread"}\\n' ;;
            esac
            emit_rest "SEED_COMPLETED"
            exit 0
            ;;
        esac
        """
        try (providerScriptOverride ?? providerScript).write(to: providerBin, atomically: true, encoding: .utf8)
        try fm.setAttributes([.posixPermissions: 0o755], ofItemAtPath: providerBin.path)

        let process = Process()
        process.executableURL = URL(fileURLWithPath: serverBinPath)
        process.arguments = [
            "--host", "127.0.0.1",
            "--port", "0",
            "--token-file", tokenFile.path,
            "--lock-home", homeDir.path,
            "--data-dir", homeDir.path,
            "--migrations-dir", migrationsDir.path
        ]
        var env = ProcessInfo.processInfo.environment
        env["HOME"] = userHomeDir.path
        env["CODEDEN_HOME"] = homeDir.path
        env["AGENT_FLOW_STATE_ROOT"] = afStateDir.path
        env["AFDESK_TEST"] = "1"
        env["AFDESK_TEST_POWER_STATE_FILE"] = powerStateFile.path
        env["AFDESK_TEST_PROVIDER_BIN"] = providerBin.path
        env["AFDESK_DISABLE_LIVE_MODEL_DISCOVERY"] = "1"
        env["XDG_DATA_HOME"] = rootDir.appendingPathComponent("xdg-data").path
        env["XDG_CONFIG_HOME"] = rootDir.appendingPathComponent("xdg-config").path
        env["XDG_STATE_HOME"] = rootDir.appendingPathComponent("xdg-state").path
        env["XDG_CACHE_HOME"] = rootDir.appendingPathComponent("xdg-cache").path
        env.removeValue(forKey: "AF_BIN")
        env.merge(extraEnvironment) { _, added in added }
        do {
            try prepare?(rootDir, homeDir)
        } catch {
            try? fm.removeItem(at: rootDir)
            throw error
        }
        process.environment = env

        let stdoutPipe = Pipe()
        let stderrPipe = Pipe()
        process.standardOutput = stdoutPipe
        process.standardError = stderrPipe

        let stdoutBuffer = LockedDataBuffer()
        let stderrBuffer = LockedDataBuffer()
        let stdoutHandle = stdoutPipe.fileHandleForReading
        let stderrHandle = stderrPipe.fileHandleForReading
        stdoutHandle.readabilityHandler = { handle in
            let chunk = handle.availableData
            if chunk.isEmpty {
                handle.readabilityHandler = nil
            } else {
                stdoutBuffer.append(chunk)
            }
        }
        stderrHandle.readabilityHandler = { handle in
            let chunk = handle.availableData
            if chunk.isEmpty {
                handle.readabilityHandler = nil
            } else {
                stderrBuffer.append(chunk)
            }
        }

        do {
            try process.run()
        } catch {
            stdoutHandle.readabilityHandler = nil
            stderrHandle.readabilityHandler = nil
            try? fm.removeItem(at: rootDir)
            throw error
        }

        let deadline = Date().addingTimeInterval(20)
        var discoveredPort: Int?
        while Date() < deadline {
            if let text = String(data: stdoutBuffer.snapshot(), encoding: .utf8) {
                for line in text.split(whereSeparator: \.isNewline) {
                    let trimmed = line.trimmingCharacters(in: .whitespacesAndNewlines)
                    guard trimmed.hasPrefix("{"),
                          let data = trimmed.data(using: .utf8),
                          let obj = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
                          let port = obj["port"] as? Int,
                          port > 0 else {
                        continue
                    }
                    discoveredPort = port
                    break
                }
            }
            if discoveredPort != nil { break }
            if !process.isRunning {
                stdoutHandle.readabilityHandler = nil
                stderrHandle.readabilityHandler = nil
                let errText = String(data: stderrBuffer.snapshot(), encoding: .utf8) ?? ""
                try? fm.removeItem(at: rootDir)
                throw NSError(
                    domain: "RealAfDeskServerHandle",
                    code: Int(process.terminationStatus),
                    userInfo: [NSLocalizedDescriptionKey: "af-desk-server exited early: \(errText)"]
                )
            }
            Thread.sleep(forTimeInterval: 0.05)
        }

        guard let port = discoveredPort,
              let baseURL = URL(string: "http://127.0.0.1:\(port)") else {
            stdoutHandle.readabilityHandler = nil
            stderrHandle.readabilityHandler = nil
            if process.isRunning {
                process.terminate()
                process.waitUntilExit()
            }
            let errText = String(data: stderrBuffer.snapshot(), encoding: .utf8) ?? ""
            try? fm.removeItem(at: rootDir)
            throw NSError(
                domain: "RealAfDeskServerHandle",
                code: 1,
                userInfo: [NSLocalizedDescriptionKey: "Timed out waiting for af-desk-server ready port: \(errText)"]
            )
        }

        return RealAfDeskServerHandle(
            baseURL: baseURL,
            token: token,
            rootDir: rootDir,
            homeDir: homeDir,
            gateDir: gateDir,
            holdingFile: holdingFile,
            releaseFile: releaseFile,
            powerStateFile: powerStateFile,
            process: process,
            stdoutHandle: stdoutHandle,
            stderrHandle: stderrHandle
        )
    }

    func stop() async {
        var req = URLRequest(url: baseURL.appendingPathComponent("/api/shutdown"))
        req.httpMethod = "POST"
        req.setValue("Bearer \(token)", forHTTPHeaderField: "Authorization")
        req.setValue("application/json", forHTTPHeaderField: "Content-Type")
        req.httpBody = Data(#"{"stopRunner":true}"#.utf8)
        _ = try? await URLSession.shared.data(for: req)

        let deadline = Date().addingTimeInterval(5)
        while process.isRunning && Date() < deadline {
            try? await Task.sleep(for: .milliseconds(50))
        }
        if process.isRunning {
            process.terminate()
            process.waitUntilExit()
        }
        stdoutHandle.readabilityHandler = nil
        stderrHandle.readabilityHandler = nil
        try? FileManager.default.removeItem(at: rootDir)
    }
}

final class BotPowerGateRealServerTests: XCTestCase {
    private func repoRootFromTestFile() -> URL {
        URL(fileURLWithPath: #filePath)
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .deletingLastPathComponent()
    }

    private static func postJSON(url: URL, token: String, body: [String: Any]) async throws -> [String: Any] {
        var req = URLRequest(url: url)
        req.httpMethod = "POST"
        req.setValue("Bearer \(token)", forHTTPHeaderField: "Authorization")
        req.setValue("application/json", forHTTPHeaderField: "Content-Type")
        req.httpBody = try JSONSerialization.data(withJSONObject: body)
        let (data, response) = try await URLSession.shared.data(for: req)
        let status = (response as? HTTPURLResponse)?.statusCode ?? 0
        XCTAssertLessThan(status, 300, "POST \(url.path) failed with HTTP \(status): \(String(data: data, encoding: .utf8) ?? "")")
        let decoded = try JSONSerialization.jsonObject(with: data) as? [String: Any]
        return decoded ?? [:]
    }

    @MainActor
    func testLateInboxSnapshotCannotResubmitAcceptedDecision() async throws {
        let server = try RealAfDeskServerHandle.start(
            serverBinPath: try XCTUnwrap(ProcessInfo.processInfo.environment["AFDESK_SERVER_BIN"]),
            migrationsDir: repoRootFromTestFile().appendingPathComponent("server-rs/crates/af-desk-db/migrations")
        )
        var caughtError: Error?
        do {
            try await verifyLateInboxSnapshot(baseURL: server.baseURL, rootDir: server.rootDir, token: server.token)
        } catch {
            caughtError = error
        }
        await server.stop()
        if let caughtError { throw caughtError }
    }

    @MainActor
    private func verifyLateInboxSnapshot(baseURL: URL, rootDir: URL, token: String) async throws {
        func post(_ path: String, _ body: sending [String: Any]) async throws -> [String: Any] {
            try await Self.postJSON(url: baseURL.appendingPathComponent(path), token: token, body: body)
        }
        _ = try await post("/api/setup/complete", [:])
        _ = try await post("/api/bots", ["botId": "reviewer", "displayName": "Reviewer", "role": "reviewer", "kind": "assistant", "autonomyLevel": 1])
        let dir = rootDir.appendingPathComponent("project", isDirectory: true)
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        let project = try await post("/api/projects", ["name": "Review", "path": dir.path])
        let projectId = try XCTUnwrap((project["project"] as? [String: Any])?["id"] as? String)
        var ids: [String] = []
        for step in ["first", "second"] {
            let created = try await post("/api/bots/reviewer/approvals", [
                "runId": "run-\(step)", "stepId": step, "actionClass": "af_delegate", "repoId": projectId, "task": step
            ])
            ids.append(try XCTUnwrap(created["approvalId"] as? String))
        }

        let profiles = RemoteProfileStore(tokenStore: RealServerTokenStore())
        let profile = RemoteHostProfile(id: baseURL.absoluteString, label: "Approval test", baseURL: baseURL, scope: .standard)
        try await profiles.saveProfile(profile, bearerToken: token)
        addTeardownBlock { try await profiles.deleteProfile(id: profile.id) }
        _ = try await profiles.selectProfile(id: profile.id)
        let repo = LiveAgentFlowRepository(apiClient: AgentFlowAPIClient(), profileStore: profiles, signer: SecureEnclaveBiometricSigner())
        let load = LoadPendingApprovalsUseCase(repository: repo)
        let reducer = InboxReducer()
        var state = InboxState()
        func send(_ intent: InboxIntent) -> [InboxEffect] {
            let result = reducer.reduce(state: state, intent: intent)
            state = result.state
            return result.effects
        }
        func readSnapshot(_ effects: [InboxEffect]) async throws -> InboxIntent {
            guard case .fetchApprovals(let generation) = try XCTUnwrap(effects.first) else {
                throw DomainError.invalidInput("확인 목록 조회 효과 없음")
            }
            return .loaded(try await load.execute(), generation: generation)
        }
        func deny(_ id: String) async throws -> [InboxEffect] {
            let effects = send(.decide(approvalId: id, decision: .deny, reason: "Cancel"))
            guard case .executeDecision(let approval, let decision, let reason, let connection, let attempt) = try XCTUnwrap(effects.first) else {
                throw DomainError.invalidInput("거절 효과 없음")
            }
            let outcome = try await repo.submitApprovalDecision(approval: approval, decision: decision, biometricAttested: false, denialReason: reason)
            XCTAssertTrue(outcome.acceptedByServer)
            XCTAssertNil(outcome.refusalCode)
            let staleAttempt = send(.decisionSubmitted(outcome, key: ApprovalDraftKey(approval: approval), connection: connection, attempt: attempt - 1))
            XCTAssertTrue(staleAttempt.isEmpty)
            XCTAssertTrue(state.pendingSubmissionIds.contains(approval.id))
            return send(.decisionSubmitted(outcome, key: ApprovalDraftKey(approval: approval), connection: connection, attempt: attempt))
        }

        _ = send(try await readSnapshot(send(.load)))
        XCTAssertEqual(Set(state.approvals.map(\.id)), Set(ids))
        let delayed = try await readSnapshot(send(.load))
        let fresh = try await readSnapshot(deny(ids[0]))
        _ = send(fresh)
        XCTAssertEqual(state.approvals.map(\.id), [ids[1]])
        XCTAssertTrue(send(delayed).isEmpty)
        XCTAssertTrue(send(.decide(approvalId: ids[0], decision: .deny)).isEmpty)
        _ = send(try await readSnapshot(deny(ids[1])))
        XCTAssertTrue(state.approvals.isEmpty)
    }

    @MainActor
    private func fetchViaProductionEffect(
        botId: String,
        conversationId: String?,
        botRepo: any BotRepository,
        reducer: BotsReducer,
        state: inout BotsState
    ) async throws {
        let loadResult = reducer.reduce(state: state, intent: .loadBotMessages(botId: botId, conversationId: conversationId))
        state = loadResult.state
        let generation = state.chatLoadGenerationByBotId[botId]
        var capturedIntent: BotsIntent?
        await AppStores.handleFetchBotMessagesEffect(
            botId: botId,
            conversationId: conversationId,
            generation: generation,
            botRepo: botRepo,
            notifyIfUnauthorized: { _ in },
            dispatch: { intent in
                capturedIntent = intent
            }
        )
        let intent = try XCTUnwrap(capturedIntent)
        state = reducer.reduce(state: state, intent: intent).state
    }

    @MainActor
    private func waitUntil(
        timeout: TimeInterval = 15.0,
        description: String,
        condition: @escaping @MainActor () async throws -> Bool
    ) async throws {
        let deadline = Date().addingTimeInterval(timeout)
        while Date() < deadline {
            if try await condition() {
                return
            }
            try await Task.sleep(for: .milliseconds(50))
        }
        XCTFail("Timed out waiting for: \(description)")
    }

    @MainActor
    func testRoomMissedHaltAndStaleResumePreserveDraftUntilExplicitRetry() async throws {
        let bin = try XCTUnwrap(ProcessInfo.processInfo.environment["AFDESK_SERVER_BIN"])
        let server = try RealAfDeskServerHandle.start(
            serverBinPath: bin,
            migrationsDir: repoRootFromTestFile().appendingPathComponent("server-rs/crates/af-desk-db/migrations")
        )
        do {
            try await verifyRoomResume(baseURL: server.baseURL, token: server.token)
        } catch {
            await server.stop()
            throw error
        }
        await server.stop()
    }

    @MainActor
    private func verifyRoomResume(baseURL: URL, token: String) async throws {
        let profiles = RemoteProfileStore(tokenStore: RealServerTokenStore())
        let profile = RemoteHostProfile(id: "room", label: "Room", baseURL: baseURL, scope: .standard)
        try await profiles.saveProfile(profile, bearerToken: token)
        _ = try await profiles.selectProfile(id: profile.id)
        let repo = LiveAgentFlowRepository(apiClient: AgentFlowAPIClient(), profileStore: profiles, signer: RealServerStubSigner())
        let id = "room-resume"
        let reducer = RoomDetailReducer()
        let now = Date()
        func post(_ path: String, _ body: sending [String: Any]) async throws {
            _ = try await Self.postJSON(url: baseURL.appendingPathComponent(path), token: token, body: body)
        }
        try await post("/api/setup/complete", [:])
        for bot in ["writer", "editor"] {
            try await post("/api/bots", ["botId": bot, "displayName": bot, "role": bot, "kind": "assistant", "autonomyLevel": 1])
        }
        try await post("/api/bots/rooms", [
            "roomId": id, "name": id, "mode": "coordinator", "coordinatorBotId": "writer",
            "members": ["writer", "editor"], "autoRun": false
        ])
        let target = RoomReplyTarget.bot(botId: "editor", displayName: "editor")
        let room = try await repo.fetchRoomDetail(roomId: id)
        var state = RoomDetailState(roomId: id, room: room, composerText: "draft", replyTarget: target)

        func submit(_ intent: RoomDetailIntent, expecting conflict: String?) async throws {
            let send = reducer.reduce(state: state, intent: intent)
            guard case let .postMessage(roomId, content, seq, bot, attachments, mode, resume, drill, reply, _) = send.effects.first else {
                return XCTFail("Missing room submission")
            }
            do {
                let result = try await repo.sendRoomMessage(
                    roomId: roomId, content: content, turnSeq: seq, targetBotId: bot,
                    attachments: attachments, sendMode: mode, resume: resume, deepDrill: drill, replyTarget: reply
                )
                XCTAssertNil(conflict)
                state = reducer.reduce(state: send.state, intent: .messageSent(result, roomId: id)).state
            } catch DomainError.serverRefused(let code, let message) {
                XCTAssertEqual(code, conflict)
                let failure = AppStores.roomPostFailure(DomainError.serverRefused(code: code, message: message), roomId: id)
                let failed = reducer.reduce(state: send.state, intent: failure)
                XCTAssertEqual(failed.effects, [.fetchRoom(roomId: id)])
                let updated = try await repo.fetchRoomDetail(roomId: id)
                state = reducer.reduce(state: failed.state, intent: .loaded(updated)).state
                XCTAssertEqual(state.composerText, "draft")
                XCTAssertEqual(state.replyTarget, target)
            }
        }

        try await post("/api/bots/rooms/\(id)/halt", ["state": "HALTED_BUDGET"])
        try await submit(.sendMessage(now: now), expecting: "room_not_active")
        XCTAssertEqual(state.room?.state, "HALTED_BUDGET")
        XCTAssertTrue(state.room?.messages.isEmpty == true)
        let staleSeq = try XCTUnwrap(state.room?.turnSeq)
        XCTAssertGreaterThan(staleSeq, 0)
        try await post("/api/bots/rooms/\(id)/messages", [
            "content": "winner", "turnSeq": staleSeq, "resume": true, "replyTarget": ["mode": "bot", "botId": "writer"]
        ])
        try await waitUntil(description: "budget resume completed") {
            try await repo.fetchRoomDetail(roomId: id).isCompleted
        }
        try await post("/api/bots/rooms/\(id)/halt", ["state": "HALTED_LOOP"])
        let resume = RoomDetailIntent.resumeRoom(prompt: nil, now: now)
        try await submit(resume, expecting: "turn_seq_conflict")
        XCTAssertEqual(state.room?.state, "HALTED_LOOP")
        XCTAssertGreaterThan(try XCTUnwrap(state.room?.turnSeq), staleSeq)
        XCTAssertEqual(state.room?.messages.map(\.content), ["winner", "SEED_COMPLETED"])
        try await submit(resume, expecting: nil)
        try await waitUntil(description: "loop resume completed") {
            try await repo.fetchRoomDetail(roomId: id).isCompleted
        }
        let saved = try await repo.fetchRoomDetail(roomId: id)
        XCTAssertEqual(saved.messages.map(\.content), ["winner", "SEED_COMPLETED", "draft", "SEED_COMPLETED"])
        XCTAssertEqual(saved.messages.compactMap(\.senderBotId), ["writer", "editor"])
        XCTAssertTrue(state.composerText.isEmpty)
    }

    @MainActor
    func testRealServerRoomOutboxUncertainDeliveryReconcileRestartAndZeroDuplicateSends() async throws {
        let bin = try XCTUnwrap(ProcessInfo.processInfo.environment["AFDESK_SERVER_BIN"])
        let tempRoot = FileManager.default.temporaryDirectory.appendingPathComponent("af-ios-972-e2e-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: tempRoot, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: tempRoot) }

        let invocationLog = tempRoot.appendingPathComponent("provider-invocations.log")
        let outboxDir = tempRoot.appendingPathComponent("PendingRooms", isDirectory: true)
        let providerScript = """
        #!/bin/sh
        set -eu
        echo "call" >> "\(invocationLog.path)"
        CLI_ARGS="$*"
        INPUT=$(cat 2>/dev/null || true)
        case "$CLI_ARGS" in
          *exec*)
            printf '{"type":"thread.started","thread_id":"ios-972-thread"}\\n'
            printf '{"type":"item.completed","item":{"id":"m1","type":"agent_message","text":"REAL_E2E_OK"}}\\n'
            printf '{"type":"turn.completed","usage":{"input_tokens":1,"output_tokens":1}}\\n'
            ;;
          *)
            printf '{"type":"result","subtype":"success","session_id":"ios-972-session","result":"REAL_E2E_OK"}\\n'
            ;;
        esac
        """
        let migrationsDir = ProcessInfo.processInfo.environment["AFDESK_MIGRATIONS_DIR"].map(URL.init(fileURLWithPath:))
            ?? repoRootFromTestFile().appendingPathComponent("server-rs/crates/af-desk-db/migrations")
        let server = try RealAfDeskServerHandle.start(
            serverBinPath: bin,
            migrationsDir: migrationsDir,
            providerScriptOverride: providerScript
        )
        do {
            try await verifyRealServerRoomOutboxJourney(
                baseURL: server.baseURL,
                token: server.token,
                outboxDir: outboxDir,
                invocationLog: invocationLog
            )
        } catch {
            await server.stop()
            throw error
        }
        await server.stop()
    }

    @MainActor
    private func verifyRealServerRoomOutboxJourney(
        baseURL: URL,
        token: String,
        outboxDir: URL,
        invocationLog: URL
    ) async throws {
        func providerCallCount() -> Int {
            guard let text = try? String(contentsOf: invocationLog, encoding: .utf8) else { return 0 }
            return text.split(separator: "\n").count
        }
        func post(_ path: String, _ body: sending [String: Any]) async throws -> (Int, Data) {
            var req = URLRequest(url: baseURL.appendingPathComponent(path))
            req.httpMethod = "POST"
            req.setValue("Bearer \(token)", forHTTPHeaderField: "Authorization")
            req.setValue("application/json", forHTTPHeaderField: "Content-Type")
            req.httpBody = try JSONSerialization.data(withJSONObject: body)
            let (data, resp) = try await URLSession.shared.data(for: req)
            let http = try XCTUnwrap(resp as? HTTPURLResponse)
            return (http.statusCode, data)
        }
        func makeStack(for profileURL: URL, tokenValue: String) async throws -> (RemoteProfileStore, LiveAgentFlowRepository, RoomOutbox) {
            let outbox = RoomOutbox(directory: outboxDir, storageScope: "real-e2e-972")
            let tokenStore = RealServerTokenStore()
            let apiClient = AgentFlowAPIClient()
            let profiles = RemoteProfileStore(tokenStore: tokenStore, apiClient: apiClient, roomOutbox: outbox)
            let profile = RemoteHostProfile(id: "real-972", label: "Real972", baseURL: profileURL, scope: .standard)
            try await profiles.saveProfile(profile, bearerToken: tokenValue)
            _ = try await profiles.selectProfile(id: profile.id)
            let repo = LiveAgentFlowRepository(apiClient: apiClient, profileStore: profiles, signer: RealServerStubSigner())
            return (profiles, repo, outbox)
        }

        _ = try await post("/api/setup/complete", [:])
        for bot in ["writer", "editor"] {
            _ = try await post("/api/bots", [
                "botId": bot, "displayName": bot, "role": bot, "kind": "assistant", "autonomyLevel": 1
            ])
        }
        let roomA = "room-outbox-a"
        let roomB = "room-outbox-b"
        for rid in [roomA, roomB] {
            _ = try await post("/api/bots/rooms", [
                "roomId": rid, "name": rid, "mode": "coordinator", "coordinatorBotId": "writer",
                "members": ["writer", "editor"], "autoRun": false
            ])
        }

        let (_, repo1, outbox1) = try await makeStack(for: baseURL, tokenValue: token)
        let loadedA = try await repo1.loadRoom(roomId: roomA)
        let contextA = try XCTUnwrap(loadedA.delivery)
        let loadedB = try await repo1.loadRoom(roomId: roomB)
        let contextB = try XCTUnwrap(loadedB.delivery)

        let profileObj = RemoteHostProfile(id: "real-972", label: "Real972", baseURL: baseURL, scope: .standard)
        let keyA = try RoomDeliveryKey(profile: profileObj, token: token, roomId: roomA, scope: contextA.scope)

        let req1 = SendRoomMessageRequestDTO(
            content: "first-uncertain-before-server",
            roomSendScope: contextA.scope,
            clientMessageId: "ios-real-972-req-1",
            replyTarget: .bot(botId: "writer", displayName: "writer")
        )
        do {
            _ = try await outbox1.deliver(keyA, request: req1, retry: nil) { _ in
                throw URLError(.networkConnectionLost)
            }
            XCTFail("Expected deferred on transport loss")
        } catch let deferred as RoomDeliveryDeferred {
            XCTAssertEqual(deferred.record.id, "ios-real-972-req-1")
        }
        XCTAssertEqual(providerCallCount(), 0)

        let (_, repoRestart1, _) = try await makeStack(for: baseURL, tokenValue: token)
        let pendingB = try await repoRestart1.pendingRoomMessage(contextB)
        XCTAssertNil(pendingB)
        let restored1 = try await repoRestart1.pendingRoomMessage(contextA)
        XCTAssertEqual(restored1, PendingRoomDelivery(id: "ios-real-972-req-1", damaged: false, confirmed: false))

        _ = try await repoRestart1.deliverRoomMessage(contextA, retry: restored1)
        try await waitUntil(description: "first real-server delivery completed") {
            try await repoRestart1.fetchRoomDetail(roomId: roomA).isCompleted
        }
        let afterFirstPending = try await repoRestart1.pendingRoomMessage(contextA)
        XCTAssertNil(afterFirstPending)
        XCTAssertEqual(providerCallCount(), 1)

        let req2 = SendRoomMessageRequestDTO(
            content: "second-response-dropped-after-server-200",
            roomSendScope: contextA.scope,
            clientMessageId: "ios-real-972-req-2",
            replyTarget: .bot(botId: "editor", displayName: "editor")
        )
        let (_, _, outbox2) = try await makeStack(for: baseURL, tokenValue: token)
        do {
            _ = try await outbox2.deliver(keyA, request: req2, retry: nil) { wireBytes in
                var postReq = URLRequest(url: baseURL.appendingPathComponent("/api/bots/rooms/\(roomA)/messages"))
                postReq.httpMethod = "POST"
                postReq.setValue("Bearer \(token)", forHTTPHeaderField: "Authorization")
                postReq.setValue("application/json", forHTTPHeaderField: "Content-Type")
                postReq.httpBody = wireBytes
                let (_, response) = try await URLSession.shared.data(for: postReq)
                let http = try XCTUnwrap(response as? HTTPURLResponse)
                XCTAssertEqual(http.statusCode, 200)
                throw URLError(.networkConnectionLost)
            }
            XCTFail("Expected client response drop after real server 200")
        } catch let deferred as RoomDeliveryDeferred {
            XCTAssertEqual(deferred.record.id, "ios-real-972-req-2")
        }

        try await waitUntil(description: "second real-server turn completed before retry") {
            let detail = try await repoRestart1.fetchRoomDetail(roomId: roomA)
            return detail.isCompleted && detail.messages.count == 4
        }
        XCTAssertEqual(providerCallCount(), 2)

        let (conflictStatus, conflictData) = try await post("/api/bots/rooms/\(roomA)/messages", [
            "clientMessageId": "ios-real-972-req-2",
            "roomSendScope": contextA.scope,
            "content": "tampered-payload-must-409"
        ])
        XCTAssertEqual(conflictStatus, 409)
        let conflictJson = try XCTUnwrap(try JSONSerialization.jsonObject(with: conflictData) as? [String: Any])
        let conflictErr = try XCTUnwrap(conflictJson["error"] as? [String: Any])
        XCTAssertEqual(conflictErr["code"] as? String, "room_message_id_conflict")

        let (_, repoRestart2, _) = try await makeStack(for: baseURL, tokenValue: token)
        let restored2 = try await repoRestart2.pendingRoomMessage(contextA)
        XCTAssertEqual(restored2, PendingRoomDelivery(id: "ios-real-972-req-2", damaged: false, confirmed: false))

        _ = try await repoRestart2.deliverRoomMessage(contextA, retry: restored2)
        let cleared2 = try await repoRestart2.pendingRoomMessage(contextA)
        XCTAssertNil(cleared2)

        let afterIdempotentRetry = try await repoRestart2.fetchRoomDetail(roomId: roomA)
        XCTAssertEqual(afterIdempotentRetry.messages.count, 4)
        XCTAssertEqual(providerCallCount(), 2)

        _ = try await repoRestart2.sendRoomMessage(
            roomId: roomA,
            content: "fresh-distinct-send",
            turnSeq: nil,
            targetBotId: nil,
            attachments: [],
            sendMode: nil,
            resume: false,
            deepDrill: nil,
            replyTarget: .bot(botId: "writer", displayName: "writer")
        )
        try await waitUntil(description: "third distinct send completed") {
            let detail = try await repoRestart2.fetchRoomDetail(roomId: roomA)
            return detail.isCompleted && detail.messages.count == 6
        }
        XCTAssertEqual(providerCallCount(), 3)
    }

    @MainActor
    func testReal410ServerWsRetractionTriggersProductionFetchAndPrunesOnlyPendingPair() async throws {
        guard let rawServerBin = ProcessInfo.processInfo.environment["AFDESK_SERVER_BIN"]?
            .trimmingCharacters(in: .whitespacesAndNewlines),
              !rawServerBin.isEmpty,
              FileManager.default.isExecutableFile(atPath: rawServerBin) else {
            return XCTFail("AFDESK_SERVER_BIN must point to an executable #410 af-desk-server binary")
        }

        let migrationsDir = repoRootFromTestFile()
            .appendingPathComponent("server-rs/crates/af-desk-db/migrations", isDirectory: true)
        XCTAssertTrue(
            FileManager.default.fileExists(atPath: migrationsDir.path),
            "Migrations directory missing at \(migrationsDir.path)"
        )

        let server = try RealAfDeskServerHandle.start(
            serverBinPath: rawServerBin,
            migrationsDir: migrationsDir
        )
        let tokenStore = RealServerTokenStore()
        let profileStore = RemoteProfileStore(tokenStore: tokenStore)
        let profile = RemoteHostProfile(
            id: server.baseURL.absoluteString,
            label: "Real410PowerGate",
            baseURL: server.baseURL
        )

        var viewModel: BotLiveStreamViewModel?
        do {
            try await profileStore.saveProfile(profile, bearerToken: server.token)
            _ = try await profileStore.selectProfile(id: profile.id)

            let botRepo = LiveAgentFlowRepository(
                apiClient: AgentFlowAPIClient(),
                profileStore: profileStore,
                signer: RealServerStubSigner()
            )
            let realtimeClient = LiveDeskRoomRealtimeClient(profileStore: profileStore)
            let streamClient = URLSessionAgUiStreamClient()
            let activeViewModel = BotLiveStreamViewModel(
                client: streamClient,
                progressClient: realtimeClient,
                profileStore: profileStore
            )
            viewModel = activeViewModel

            _ = try await Self.postJSON(
                url: server.baseURL.appendingPathComponent("/api/setup/complete"),
                token: server.token,
                body: [:]
            )
            let createdBot = try await Self.postJSON(
                url: server.baseURL.appendingPathComponent("/api/bots"),
                token: server.token,
                body: [
                    "displayName": "iOS Power Gate Real Bot",
                    "role": "Real server retraction verifier",
                    "kind": "assistant",
                    "autonomyLevel": 1
                ]
            )
            let botId = try XCTUnwrap(
                ((createdBot["bot"] as? [String: Any])?["botId"] as? String)
                    ?? (createdBot["botId"] as? String)
            )

            let createdRoutine = try await Self.postJSON(
                url: server.baseURL.appendingPathComponent("/api/bots/\(botId)/routines"),
                token: server.token,
                body: [
                    "title": "실서버 전원 회수 루틴",
                    "scheduleMode": "daily",
                    "timeOfDay": "23:59",
                    "timezone": "Asia/Seoul",
                    "promptMd": "DEFER_ROUTINE_PROMPT",
                    "paused": true
                ]
            )
            let routineId = try XCTUnwrap(
                (createdRoutine["routine"] as? [String: Any])?["routineId"] as? String
            )

            _ = try await Self.postJSON(
                url: server.baseURL.appendingPathComponent("/api/bots/\(botId)/messages"),
                token: server.token,
                body: ["content": "OLDER_HISTORY_SEED"]
            )

            let reducer = BotsReducer()
            var botsState = reducer.reduce(state: BotsState(), intent: .selectBot(botId)).state
            try await waitUntil(description: "SEED_COMPLETED in initial bot messages") {
                try await self.fetchViaProductionEffect(
                    botId: botId,
                    conversationId: botsState.chatConversationIdByBotId[botId],
                    botRepo: botRepo,
                    reducer: reducer,
                    state: &botsState
                )
                let msgs = botsState.chatMessagesByBotId[botId] ?? []
                return msgs.contains(where: { $0.content.contains("OLDER_HISTORY_SEED") })
                    && msgs.contains(where: { $0.content.contains("SEED_COMPLETED") && $0.phase == .done })
            }

            let convId = try XCTUnwrap(botsState.chatConversationIdByBotId[botId])
            activeViewModel.updateActiveConversationId(convId)
            activeViewModel.reconcileStream(with: botsState.chatMessagesByBotId[botId] ?? [], conversationId: convId)
            activeViewModel.connect(botId: botId, runId: nil)

            try await waitUntil(description: "AgUi stream connection established") {
                activeViewModel.sessionState.connectionStatus == .connected
            }
            try await Task.sleep(for: .milliseconds(250))

            _ = try await Self.postJSON(
                url: server.baseURL.appendingPathComponent("/api/bots/\(botId)/messages"),
                token: server.token,
                body: ["content": "HOLD_TURN_MARKER"]
            )
            try await waitUntil(description: "gate/holding marker file created") {
                FileManager.default.fileExists(atPath: server.holdingFile.path)
            }

            _ = try await Self.postJSON(
                url: server.baseURL.appendingPathComponent("/api/bots/\(botId)/routines/\(routineId)/run"),
                token: server.token,
                body: ["prompt": "DEFER_ROUTINE_PROMPT"]
            )

            try await waitUntil(description: "DEFER_ROUTINE_PROMPT pending pair loaded in iOS state") {
                try await self.fetchViaProductionEffect(
                    botId: botId,
                    conversationId: convId,
                    botRepo: botRepo,
                    reducer: reducer,
                    state: &botsState
                )
                let msgs = botsState.chatMessagesByBotId[botId] ?? []
                return msgs.contains(where: { $0.content.contains("DEFER_ROUTINE_PROMPT") })
                    && msgs.contains(where: { $0.phase == .pending })
            }

            let preRetractMessages = botsState.chatMessagesByBotId[botId] ?? []
            activeViewModel.reconcileStream(with: preRetractMessages, conversationId: convId)
            let pendingAssistant = try XCTUnwrap(
                preRetractMessages.last(where: { $0.role == .assistant && $0.phase == .pending })
            )
            XCTAssertTrue(activeViewModel.sessionState.activeChatMessageIds.contains(pendingAssistant.messageId))
            let revisionBeforeRetract = activeViewModel.sessionState.botChatRevision

            try #"{"darkWake":true,"settled":true,"epoch":1}"#.write(
                to: server.powerStateFile,
                atomically: true,
                encoding: .utf8
            )
            try "go\n".write(to: server.releaseFile, atomically: true, encoding: .utf8)

            try await waitUntil(description: "real server WS retraction event increments botChatRevision and records terminal event") {
                activeViewModel.sessionState.botChatRevision > revisionBeforeRetract
                    && activeViewModel.sessionState.lastTerminalBotChatMessage?.messageId == pendingAssistant.messageId
                    && activeViewModel.sessionState.lastTerminalBotChatMessage?.phase == .pending
                    && activeViewModel.sessionState.lastTerminalBotChatMessage?.isFinal == true
            }

            try await fetchViaProductionEffect(
                botId: botId,
                conversationId: convId,
                botRepo: botRepo,
                reducer: reducer,
                state: &botsState
            )
            let postRetractMessages = botsState.chatMessagesByBotId[botId] ?? []
            activeViewModel.reconcileStream(with: postRetractMessages, conversationId: convId)

            XCTAssertTrue(postRetractMessages.contains(where: { $0.content.contains("OLDER_HISTORY_SEED") }))
            XCTAssertTrue(postRetractMessages.contains(where: { $0.content.contains("SEED_COMPLETED") }))
            XCTAssertTrue(postRetractMessages.contains(where: { $0.content.contains("HOLD_TURN_MARKER") }))
            XCTAssertTrue(postRetractMessages.contains(where: { $0.content.contains("HOLD_COMPLETED") }))
            XCTAssertFalse(postRetractMessages.contains(where: { $0.content.contains("DEFER_ROUTINE_PROMPT") }))
            XCTAssertFalse(postRetractMessages.contains(where: { $0.phase == .pending }))
            XCTAssertFalse(postRetractMessages.contains(where: { $0.phase == .failed || $0.content.contains("실행 실패") }))
            XCTAssertTrue(activeViewModel.sessionState.activeChatMessageIds.isEmpty)
            XCTAssertTrue(BotChatPollPolicy.activeMessageIds(in: postRetractMessages).isEmpty)

            try #"{"darkWake":false,"settled":true,"epoch":1}"#.write(
                to: server.powerStateFile,
                atomically: true,
                encoding: .utf8
            )
            _ = try await Self.postJSON(
                url: server.baseURL.appendingPathComponent("/api/bots/\(botId)/messages"),
                token: server.token,
                body: ["content": "AFTER_RETRACT_SURVIVES"]
            )
            try await waitUntil(description: "FOLLOWUP_COMPLETED arrives after retraction") {
                try await self.fetchViaProductionEffect(
                    botId: botId,
                    conversationId: convId,
                    botRepo: botRepo,
                    reducer: reducer,
                    state: &botsState
                )
                let msgs = botsState.chatMessagesByBotId[botId] ?? []
                return msgs.contains(where: { $0.content.contains("FOLLOWUP_COMPLETED") && $0.phase == .done })
            }
        } catch {
            viewModel?.disconnect()
            await server.stop()
            try? await profileStore.deleteProfile(id: profile.id)
            throw error
        }

        viewModel?.disconnect()
        await server.stop()
        try? await profileStore.deleteProfile(id: profile.id)
    }

    @MainActor
    func testRealHomeProjectRequestAmbiguityAndConfirmFlow() async throws {
        guard let rawServerBin = ProcessInfo.processInfo.environment["AFDESK_SERVER_BIN"]?
            .trimmingCharacters(in: .whitespacesAndNewlines),
              !rawServerBin.isEmpty,
              FileManager.default.isExecutableFile(atPath: rawServerBin) else {
            return XCTFail("AFDESK_SERVER_BIN must point to an executable af-desk-server binary")
        }

        let migrationsDir = repoRootFromTestFile()
            .appendingPathComponent("server-rs/crates/af-desk-db/migrations", isDirectory: true)
        XCTAssertTrue(FileManager.default.fileExists(atPath: migrationsDir.path))

        let server = try RealAfDeskServerHandle.start(
            serverBinPath: rawServerBin,
            migrationsDir: migrationsDir
        )
        let tokenStore = RealServerTokenStore()
        let profileStore = RemoteProfileStore(tokenStore: tokenStore)
        let profile = RemoteHostProfile(
            id: server.baseURL.absoluteString,
            label: "RealHomeRouting",
            baseURL: server.baseURL,
            scope: .standard
        )

        var caughtError: Error?
        do {
            let repoRootA = server.homeDir.appendingPathComponent("repo-alpha-1", isDirectory: true)
            let repoRootB = server.homeDir.appendingPathComponent("repo-alpha-2", isDirectory: true)
            try FileManager.default.createDirectory(at: repoRootA, withIntermediateDirectories: true)
            try FileManager.default.createDirectory(at: repoRootB, withIntermediateDirectories: true)

            try await profileStore.saveProfile(profile, bearerToken: server.token)
            _ = try await profileStore.selectProfile(id: profile.id)

            _ = try await Self.postJSON(
                url: server.baseURL.appendingPathComponent("/api/setup/complete"),
                token: server.token,
                body: [:]
            )
            let p1 = try await Self.postJSON(
                url: server.baseURL.appendingPathComponent("/api/projects"),
                token: server.token,
                body: ["name": "Alpha", "path": repoRootA.path]
            )
            let p2 = try await Self.postJSON(
                url: server.baseURL.appendingPathComponent("/api/projects"),
                token: server.token,
                body: ["name": "Alpha", "path": repoRootB.path]
            )
            let id1 = try XCTUnwrap((p1["project"] as? [String: Any])?["id"] as? String)
            let id2 = try XCTUnwrap((p2["project"] as? [String: Any])?["id"] as? String)
            XCTAssertNotEqual(id1, id2)

            let projectRepo = LiveAgentFlowRepository(
                apiClient: AgentFlowAPIClient(),
                profileStore: profileStore,
                signer: RealServerStubSigner()
            )

            let directResult = try await projectRepo.sendHomeProjectRequest(
                HomeProjectRequestInput(
                    content: "/pm Other 직접 지정 우선",
                    targetProjectId: id2,
                    requestId: UUID().uuidString
                )
            )
            if case let .delivered(_, _, deliveredPid, deliveredSid) = directResult {
                XCTAssertEqual(deliveredPid, id2)
                XCTAssertFalse(deliveredSid.isEmpty)
            } else {
                XCTFail("Expected delivered result for explicit targetProjectId, got \(directResult)")
            }

            let firstResult = try await projectRepo.sendHomeProjectRequest(
                HomeProjectRequestInput(content: "상태 점검", projectName: "Alpha", requestId: UUID().uuidString)
            )
            if case let .ambiguous(bindingId, _, reason, candidates, _) = firstResult {
                XCTAssertEqual(reason, "multiple_matches")
                XCTAssertEqual(candidates.count, 2)

                let chosen = try XCTUnwrap(candidates.first(where: { $0.projectId == id1 }))
                let confirmResult = try await projectRepo.confirmHomeProjectRequest(
                    bindingId: bindingId,
                    input: ConfirmHomeProjectRequestInput(
                        content: "상태 점검",
                        targetProjectId: chosen.projectId,
                        targetEpoch: chosen.targetEpoch
                    )
                )
                if case let .delivered(_, _, deliveredProjectId, sessionId) = confirmResult {
                    XCTAssertEqual(deliveredProjectId, chosen.projectId)
                    XCTAssertFalse(sessionId.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                } else {
                    XCTFail("Expected delivered result after confirm, got \(confirmResult)")
                }

                do {
                    _ = try await projectRepo.confirmHomeProjectRequest(
                        bindingId: bindingId,
                        input: ConfirmHomeProjectRequestInput(
                            content: "상태 점검",
                            targetProjectId: chosen.projectId,
                            targetEpoch: chosen.targetEpoch
                        )
                    )
                    XCTFail("Expected duplicate confirm to fail on real server")
                } catch let DomainError.serverRefused(code, message) {
                    let ko = UserFacingCopy.homeProjectRequestErrorKo(code: code, fallback: message)
                    XCTAssertEqual(ko, "이미 처리된 요청이에요. 새 요청을 다시 보내 주세요.")
                }
            } else {
                XCTFail("Expected ambiguous result from real server, got \(firstResult)")
            }
        } catch {
            caughtError = error
        }

        await server.stop()
        try? await profileStore.deleteProfile(id: profile.id)
        if let caughtError {
            throw caughtError
        }
    }

    @MainActor
    func testConversationStopDoesNotPauseBotOrSiblingConversation() async throws {
        guard let rawServerBin = ProcessInfo.processInfo.environment["AFDESK_SERVER_BIN"]?
            .trimmingCharacters(in: .whitespacesAndNewlines),
              !rawServerBin.isEmpty,
              FileManager.default.isExecutableFile(atPath: rawServerBin) else {
            return XCTFail("AFDESK_SERVER_BIN must point to an executable af-desk-server binary")
        }
        let migrationsDir = repoRootFromTestFile().appendingPathComponent("server-rs/crates/af-desk-db/migrations")
        let server = try RealAfDeskServerHandle.start(
            serverBinPath: rawServerBin,
            migrationsDir: migrationsDir
        )
        let profileStore = RemoteProfileStore(tokenStore: RealServerTokenStore())
        let profile = RemoteHostProfile(
            id: "real-stop-test-\(UUID().uuidString)",
            label: "RealStop",
            baseURL: server.baseURL,
            scope: .standard
        )
        var caughtError: Error?
        do {
            try await profileStore.saveProfile(profile, bearerToken: server.token)
            _ = try await profileStore.selectProfile(id: profile.id)
            let repo = LiveAgentFlowRepository(
                apiClient: AgentFlowAPIClient(),
                profileStore: profileStore,
                signer: RealServerStubSigner()
            )
            _ = try await Self.postJSON(
                url: server.baseURL.appendingPathComponent("/api/setup/complete"),
                token: server.token,
                body: [:]
            )
            let botId = "stop-bot-\(UUID().uuidString.prefix(8).lowercased())"
            _ = try await Self.postJSON(
                url: server.baseURL.appendingPathComponent("/api/bots"),
                token: server.token,
                body: [
                    "botId": botId,
                    "displayName": "StopBot",
                    "role": "assistant",
                    "kind": "assistant",
                    "autonomyLevel": 1
                ]
            )

            let convA = "conv-a"
            let convB = "conv-b"
            let held = try await repo.sendBotChatMessage(
                botId: botId,
                prompt: "HOLD_TURN_MARKER conv-a",
                conversationId: convA,
                model: nil,
                attachments: [],
                deepDrill: nil,
                materialRef: nil
            )
            let heldAssistantId = try XCTUnwrap(held.assistantMessage?.messageId)

            try await waitUntil(timeout: 20, description: "provider entered hold for conv-a") {
                FileManager.default.fileExists(atPath: server.holdingFile.path)
            }
            let threadBefore = try await repo.fetchBotMessages(botId: botId, conversationId: convA)
            let beforeMsg = try XCTUnwrap(threadBefore.messages.first(where: { $0.messageId == heldAssistantId }))
            XCTAssertFalse(BotMessageMergePolicy.isTerminalMessage(beforeMsg))

            try await repo.stopBotConversation(botId: botId, conversationId: convA)

            var stoppedMsg: BotChatMessage?
            try await waitUntil(timeout: 20, description: "stopped conv-a message reached terminal state") {
                let thread = try await repo.fetchBotMessages(botId: botId, conversationId: convA)
                guard let msg = thread.messages.first(where: { $0.messageId == heldAssistantId }),
                      BotMessageMergePolicy.isTerminalMessage(msg) else {
                    return false
                }
                stoppedMsg = msg
                return true
            }
            XCTAssertNotEqual(stoppedMsg?.content, "HOLD_COMPLETED")
            try Data().write(to: server.releaseFile)

            let bots = try await repo.fetchBots()
            let updatedBot = try XCTUnwrap(bots.first(where: { $0.id == botId }))
            XCTAssertNotEqual(updatedBot.state, .paused)

            let sibling = try await repo.sendBotChatMessage(
                botId: botId,
                prompt: "sibling normal turn",
                conversationId: convB,
                model: nil,
                attachments: [],
                deepDrill: nil,
                materialRef: nil
            )
            let siblingAssistantId = try XCTUnwrap(sibling.assistantMessage?.messageId)
            try await waitUntil(timeout: 20, description: "sibling conv-b completed") {
                let thread = try await repo.fetchBotMessages(botId: botId, conversationId: convB)
                guard let msg = thread.messages.first(where: { $0.messageId == siblingAssistantId }) else {
                    return false
                }
                return msg.phase == .done
            }

            let followUp = try await repo.sendBotChatMessage(
                botId: botId,
                prompt: "follow-up after stop",
                conversationId: convA,
                model: nil,
                attachments: [],
                deepDrill: nil,
                materialRef: nil
            )
            let followUpAssistantId = try XCTUnwrap(followUp.assistantMessage?.messageId)
            try await waitUntil(timeout: 20, description: "follow-up in conv-a completed") {
                let thread = try await repo.fetchBotMessages(botId: botId, conversationId: convA)
                guard let msg = thread.messages.first(where: { $0.messageId == followUpAssistantId }) else {
                    return false
                }
                return msg.phase == .done
            }

            try await repo.stopBotConversation(botId: botId, conversationId: convA)
        } catch {
            caughtError = error
        }

        await server.stop()
        try? await profileStore.deleteProfile(id: profile.id)
        if let caughtError {
            throw caughtError
        }
    }
}
#endif
