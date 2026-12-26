@testable import AgentFlowData
import AgentFlowDomain
@testable import AgentFlowFeatures
import Foundation
import XCTest

#if os(macOS)
final class SessionDefaultModelRealServerTests: XCTestCase {
    private func repoRootFromTestFile() -> URL {
        var url = URL(fileURLWithPath: #filePath)
        for _ in 0..<7 { url.deleteLastPathComponent() }
        return url
    }

    static func postJSON(
        url: URL,
        token: String,
        body: [String: Any]
    ) async throws -> [String: Any] {
        var request = URLRequest(url: url)
        request.httpMethod = "POST"
        request.setValue("Bearer \(token)", forHTTPHeaderField: "Authorization")
        request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        request.httpBody = try JSONSerialization.data(withJSONObject: body)
        let (data, response) = try await URLSession.shared.data(for: request)
        let status = (response as? HTTPURLResponse)?.statusCode ?? 0
        guard (200..<300).contains(status) else {
            let text = String(data: data, encoding: .utf8) ?? ""
            throw NSError(
                domain: "SessionDefaultModelRealServerTests",
                code: status,
                userInfo: [NSLocalizedDescriptionKey: "POST \(url.path) HTTP \(status): \(text)"]
            )
        }
        return (try JSONSerialization.jsonObject(with: data) as? [String: Any]) ?? [:]
    }

    static func startIsolatedServer(
        serverBinPath: String,
        migrationsDir: URL,
        logFile: URL
    ) throws -> (process: Process, baseURL: URL, token: String, rootDir: URL) {
        let fm = FileManager.default
        let rootDir = fm.temporaryDirectory.appendingPathComponent("af-ios-1916-srv-\(UUID().uuidString)", isDirectory: true)
        let homeDir = rootDir.appendingPathComponent("home", isDirectory: true)
        let userHomeDir = rootDir.appendingPathComponent("user-home", isDirectory: true)
        let binDir = rootDir.appendingPathComponent("bin", isDirectory: true)
        try fm.createDirectory(at: homeDir, withIntermediateDirectories: true)
        try fm.createDirectory(at: userHomeDir, withIntermediateDirectories: true)
        try fm.createDirectory(at: binDir, withIntermediateDirectories: true)

        let token = UUID().uuidString.replacingOccurrences(of: "-", with: "").lowercased()
            + UUID().uuidString.replacingOccurrences(of: "-", with: "").lowercased()
        let tokenFile = homeDir.appendingPathComponent("install-token")
        try (token + "\n").write(to: tokenFile, atomically: true, encoding: .utf8)
        try fm.setAttributes([.posixPermissions: 0o600], ofItemAtPath: tokenFile.path)

        let discoveryClaude = binDir.appendingPathComponent("claude")
        let discoveryScript = """
        #!/bin/sh
        if [ "${1:-}" = "auth" ]; then
          echo '{"loggedIn":true,"authMethod":"claude.ai","subscriptionType":"max"}'
          exit 0
        fi
        read -r _line || true
        echo '{"type":"control_response","response":{"subtype":"success","request_id":"req_1","response":{"models":[{"value":"claude-opus-4-6","resolvedModel":"claude-opus-4-6","displayName":"Claude Opus 4.6","supportedEffortLevels":["low","medium","high"]}]}}}'
        """
        try discoveryScript.write(to: discoveryClaude, atomically: true, encoding: .utf8)
        try fm.setAttributes([.posixPermissions: 0o755], ofItemAtPath: discoveryClaude.path)

        let providerBin = rootDir.appendingPathComponent("fake-provider.sh")
        let providerScript = """
        #!/bin/sh
        set -eu
        MODEL_FLAG="NONE"
        while [ "$#" -gt 0 ]; do
          if [ "$1" = "--model" ] && [ "$#" -ge 2 ]; then
            MODEL_FLAG="$2"
            shift 2
          else
            shift
          fi
        done
        _INPUT=$(cat 2>/dev/null || true)
        printf 'model=%s\\n' "$MODEL_FLAG" >> "\(logFile.path)"
        printf '{"type":"result","subtype":"success","session_id":"ios-1916-session","result":"OK"}\\n'
        """
        try providerScript.write(to: providerBin, atomically: true, encoding: .utf8)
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
        env["AFDESK_TEST"] = "1"
        env["AFDESK_TEST_PROVIDER_BIN"] = providerBin.path
        env["PATH"] = "\(binDir.path):/usr/bin:/bin"
        env["XDG_DATA_HOME"] = rootDir.appendingPathComponent("xdg-data").path
        env["XDG_CONFIG_HOME"] = rootDir.appendingPathComponent("xdg-config").path
        env["XDG_STATE_HOME"] = rootDir.appendingPathComponent("xdg-state").path
        env["XDG_CACHE_HOME"] = rootDir.appendingPathComponent("xdg-cache").path
        env.removeValue(forKey: "AF_BIN")
        process.environment = env

        let stdoutPipe = Pipe()
        let stderrPipe = Pipe()
        process.standardOutput = stdoutPipe
        process.standardError = stderrPipe
        try process.run()

        let outHandle = stdoutPipe.fileHandleForReading
        let deadline = Date().addingTimeInterval(20)
        var discoveredPort: Int?
        var accumulated = Data()
        while Date() < deadline {
            if !process.isRunning {
                let errData = stderrPipe.fileHandleForReading.readDataToEndOfFile()
                let errText = String(data: errData, encoding: .utf8) ?? ""
                try? fm.removeItem(at: rootDir)
                throw NSError(
                    domain: "SessionDefaultModelRealServerTests",
                    code: Int(process.terminationStatus),
                    userInfo: [NSLocalizedDescriptionKey: "af-desk-server exited early: \(errText)"]
                )
            }
            let chunk = outHandle.availableData
            if !chunk.isEmpty {
                accumulated.append(chunk)
                if let text = String(data: accumulated, encoding: .utf8) {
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
            }
            if discoveredPort != nil { break }
            Thread.sleep(forTimeInterval: 0.05)
        }
        guard let port = discoveredPort,
              let baseURL = URL(string: "http://127.0.0.1:\(port)") else {
            process.terminate()
            process.waitUntilExit()
            try? fm.removeItem(at: rootDir)
            throw NSError(
                domain: "SessionDefaultModelRealServerTests",
                code: 1,
                userInfo: [NSLocalizedDescriptionKey: "Timed out waiting for af-desk-server ready port"]
            )
        }
        return (process, baseURL, token, rootDir)
    }

    @MainActor
    static func waitUntil(
        timeout: TimeInterval = 20,
        description: String,
        condition: () async throws -> Bool
    ) async throws {
        let deadline = Date().addingTimeInterval(timeout)
        while Date() < deadline {
            if try await condition() {
                return
            }
            try await Task.sleep(for: .milliseconds(100))
        }
        throw NSError(
            domain: "SessionDefaultModelRealServerTests",
            code: 408,
            userInfo: [NSLocalizedDescriptionKey: "Timed out waiting for: \(description)"]
        )
    }

    private static func readLogLines(at url: URL) -> [String] {
        guard let raw = try? String(contentsOf: url, encoding: .utf8) else {
            return []
        }
        return raw
            .split(whereSeparator: \.isNewline)
            .map(String.init)
            .filter { !$0.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty }
    }

    @MainActor
    func testSessionDefaultModelResetDropsModelFlagOnRealServerWhileUntouchedPreservesPreviousModel() async throws {
        guard let rawServerBin = ProcessInfo.processInfo.environment["AFDESK_SERVER_BIN"]?
            .trimmingCharacters(in: .whitespacesAndNewlines),
              !rawServerBin.isEmpty,
              FileManager.default.isExecutableFile(atPath: rawServerBin) else {
            return XCTFail("AFDESK_SERVER_BIN must point to an executable af-desk-server binary")
        }
        let migrationsDir = repoRootFromTestFile()
            .appendingPathComponent("server-rs/crates/af-desk-db/migrations", isDirectory: true)
        let logFile = FileManager.default.temporaryDirectory
            .appendingPathComponent("af-ios-1916-\(UUID().uuidString).log")
        defer { try? FileManager.default.removeItem(at: logFile) }

        let server = try Self.startIsolatedServer(
            serverBinPath: rawServerBin,
            migrationsDir: migrationsDir,
            logFile: logFile
        )
        defer {
            if server.process.isRunning {
                server.process.terminate()
                server.process.waitUntilExit()
            }
            try? FileManager.default.removeItem(at: server.rootDir)
        }
        let profileStore = RemoteProfileStore(tokenStore: RealServerTokenStore())
        let profile = RemoteHostProfile(
            id: server.baseURL.absoluteString,
            label: "Real1916DefaultModel",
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

            let projectDir = server.rootDir.appendingPathComponent("c58-project", isDirectory: true)
            try FileManager.default.createDirectory(at: projectDir, withIntermediateDirectories: true)
            try "# c58\n".write(to: projectDir.appendingPathComponent("README.md"), atomically: true, encoding: .utf8)

            _ = try await Self.postJSON(
                url: server.baseURL.appendingPathComponent("/api/setup/complete"),
                token: server.token,
                body: [:]
            )
            _ = try await Self.postJSON(
                url: server.baseURL.appendingPathComponent("/api/providers/claude/refresh-models"),
                token: server.token,
                body: [:]
            )
            let createdProject = try await Self.postJSON(
                url: server.baseURL.appendingPathComponent("/api/projects"),
                token: server.token,
                body: ["source": ["type": "local", "path": projectDir.path]]
            )
            let projectId = try XCTUnwrap((createdProject["project"] as? [String: Any])?["id"] as? String)
            let createdSession = try await Self.postJSON(
                url: server.baseURL.appendingPathComponent("/api/sessions"),
                token: server.token,
                body: [
                    "projectId": projectId,
                    "provider": "claude",
                    "purpose": "C58 default model reset"
                ]
            )
            let sessionId = try XCTUnwrap(createdSession["sessionId"] as? String)

            let models = try await repo.fetchComposerModels(for: .session(sessionId))
            let chosenModel = try XCTUnwrap(
                models.first { $0.provider == "claude" && !ComposerModel.isDefaultModelName($0.model) },
                "Expected a non-default claude model in catalog: \(models)"
            )

            let reducer = ProjectSessionReducer()
            let initialDetail = try await repo.fetchSessionDetail(sessionId: sessionId)
            var state = reducer.reduce(
                state: ProjectSessionState(),
                intent: .open(sessionId: sessionId, projectName: "c58", cachedSession: initialDetail.session)
            ).state
            state = reducer.reduce(
                state: state,
                intent: .loaded(initialDetail, generation: state.loadGeneration)
            ).state

            state = reducer.reduce(state: state, intent: .selectModel(chosenModel)).state
            state = reducer.reduce(state: state, intent: .updateComposer("first turn explicit model")).state
            let turn1 = reducer.reduce(state: state, intent: .sendMessage)
            guard case let .postMessage(_, text1, token1, model1, _, cmid1)? = turn1.effects.first else {
                throw NSError(domain: "SessionDefaultModelRealServerTests", code: 10, userInfo: [NSLocalizedDescriptionKey: "Expected postMessage for turn 1, got \(turn1.effects)"])
            }
            _ = try await repo.sendSessionMessage(
                sessionId: sessionId,
                text: text1,
                model: model1,
                attachments: [],
                materialRef: nil,
                quoteRefs: [],
                excludeMemoryIds: [],
                clientMessageId: cmid1
            )
            state = reducer.reduce(
                state: turn1.state,
                intent: .messageSent(sessionId: sessionId, sentText: text1, sendToken: token1)
            ).state

            try await Self.waitUntil(description: "turn 1 completes with explicit model") {
                let detail = try await repo.fetchSessionDetail(sessionId: sessionId)
                return !detail.session.isActiveTurn && Self.readLogLines(at: logFile).count >= 1
            }
            let afterTurn1 = try await repo.fetchSessionDetail(sessionId: sessionId)
            XCTAssertEqual(afterTurn1.session.model, chosenModel.model)
            let log1 = Self.readLogLines(at: logFile)
            let turn1Args = try XCTUnwrap(log1.first)
            XCTAssertEqual(
                turn1Args,
                "model=\(chosenModel.model)",
                "Turn 1 must pass --model \(chosenModel.model), got: \(turn1Args)"
            )

            state = reducer.reduce(
                state: state,
                intent: .loaded(afterTurn1, generation: state.loadGeneration)
            ).state

            let untouchedState = reducer.reduce(
                state: ProjectSessionState(),
                intent: .open(sessionId: sessionId, projectName: "c58", cachedSession: afterTurn1.session)
            ).state
            let untouchedLoaded = reducer.reduce(
                state: untouchedState,
                intent: .loaded(afterTurn1, generation: untouchedState.loadGeneration)
            ).state
            let untouchedDrafted = reducer.reduce(state: untouchedLoaded, intent: .updateComposer("untouched keeps previous")).state
            let untouchedTurn = reducer.reduce(state: untouchedDrafted, intent: .sendMessage)
            guard case let .postMessage(_, untouchedText, _, untouchedModel, _, untouchedCmid)? = untouchedTurn.effects.first else {
                throw NSError(domain: "SessionDefaultModelRealServerTests", code: 11, userInfo: [NSLocalizedDescriptionKey: "Expected postMessage for untouched turn"])
            }
            XCTAssertNil(untouchedModel)
            _ = try await repo.sendSessionMessage(
                sessionId: sessionId,
                text: untouchedText,
                model: untouchedModel,
                attachments: [],
                materialRef: nil,
                quoteRefs: [],
                excludeMemoryIds: [],
                clientMessageId: untouchedCmid
            )
            try await Self.waitUntil(description: "untouched turn preserves previous model") {
                let detail = try await repo.fetchSessionDetail(sessionId: sessionId)
                return !detail.session.isActiveTurn && Self.readLogLines(at: logFile).count >= 2
            }
            let afterUntouched = try await repo.fetchSessionDetail(sessionId: sessionId)
            XCTAssertEqual(afterUntouched.session.model, chosenModel.model)
            let log2 = Self.readLogLines(at: logFile)
            XCTAssertGreaterThanOrEqual(log2.count, 2)
            let untouchedArgs = try XCTUnwrap(log2.dropFirst().first)
            XCTAssertEqual(
                untouchedArgs,
                "model=\(chosenModel.model)",
                "Untouched turn must keep --model \(chosenModel.model), got: \(untouchedArgs)"
            )

            let defaultReset = try XCTUnwrap(
                ComposerModelFormatters.defaultOptionSelection(
                    target: .session(sessionId),
                    currentProvider: afterUntouched.session.provider
                )
            )
            state = reducer.reduce(state: state, intent: .selectModel(defaultReset)).state
            state = reducer.reduce(state: state, intent: .updateComposer("second turn default reset")).state
            let turn2 = reducer.reduce(state: state, intent: .sendMessage)
            guard case let .postMessage(_, text2, token2, model2, _, cmid2)? = turn2.effects.first else {
                throw NSError(domain: "SessionDefaultModelRealServerTests", code: 12, userInfo: [NSLocalizedDescriptionKey: "Expected postMessage for turn 2"])
            }
            XCTAssertEqual(model2, defaultReset)
            _ = try await repo.sendSessionMessage(
                sessionId: sessionId,
                text: text2,
                model: model2,
                attachments: [],
                materialRef: nil,
                quoteRefs: [],
                excludeMemoryIds: [],
                clientMessageId: cmid2
            )
            state = reducer.reduce(
                state: turn2.state,
                intent: .messageSent(sessionId: sessionId, sentText: text2, sendToken: token2)
            ).state
            XCTAssertNil(state.selectedModel)

            try await Self.waitUntil(description: "default reset turn completes without --model") {
                let detail = try await repo.fetchSessionDetail(sessionId: sessionId)
                return !detail.session.isActiveTurn && Self.readLogLines(at: logFile).count >= 3
            }
            let afterReset = try await repo.fetchSessionDetail(sessionId: sessionId)
            XCTAssertEqual(afterReset.session.model, "default")
            let log3 = Self.readLogLines(at: logFile)
            XCTAssertGreaterThanOrEqual(log3.count, 3)
            let resetArgs = try XCTUnwrap(log3.dropFirst(2).first)
            XCTAssertEqual(
                resetArgs,
                "model=NONE",
                "Default reset turn must not pass --model, got: \(resetArgs)"
            )

            state = reducer.reduce(
                state: state,
                intent: .loaded(afterReset, generation: state.loadGeneration)
            ).state
            state = reducer.reduce(state: state, intent: .updateComposer("third turn untouched after reset")).state
            let turn3 = reducer.reduce(state: state, intent: .sendMessage)
            guard case let .postMessage(_, text3, _, model3, _, cmid3)? = turn3.effects.first else {
                throw NSError(domain: "SessionDefaultModelRealServerTests", code: 13, userInfo: [NSLocalizedDescriptionKey: "Expected postMessage for turn 3"])
            }
            XCTAssertNil(model3)
            _ = try await repo.sendSessionMessage(
                sessionId: sessionId,
                text: text3,
                model: model3,
                attachments: [],
                materialRef: nil,
                quoteRefs: [],
                excludeMemoryIds: [],
                clientMessageId: cmid3
            )
            try await Self.waitUntil(description: "follow-up turn stays on default model") {
                let detail = try await repo.fetchSessionDetail(sessionId: sessionId)
                return !detail.session.isActiveTurn && Self.readLogLines(at: logFile).count >= 4
            }
            let afterFollowup = try await repo.fetchSessionDetail(sessionId: sessionId)
            XCTAssertEqual(afterFollowup.session.model, "default")
            let log4 = Self.readLogLines(at: logFile)
            XCTAssertGreaterThanOrEqual(log4.count, 4)
            let followupArgs = try XCTUnwrap(log4.dropFirst(3).first)
            XCTAssertEqual(
                followupArgs,
                "model=NONE",
                "Follow-up turn after reset must not pass --model, got: \(followupArgs)"
            )
        } catch {
            caughtError = error
        }

        try? await profileStore.deleteProfile(id: profile.id)
        if let caughtError { throw caughtError }
    }
}
#endif
