import AgentFlowAGUI
@testable import AgentFlowData
import AgentFlowDomain
import CryptoKit
import Darwin
import Foundation
import XCTest

#if os(macOS)
private final class IsolatedJourneyServer {
    let baseURL: URL
    let port: UInt16
    let token: String
    let serverBinPath: String
    let serverBinSha256: String
    let migrationsDir: URL
    let rootDir: URL
    let homeDir: URL
    let stateRootDir: URL
    private var process: Process?

    init(serverBinPath: String, migrationsDir: URL) throws {
        let fm = FileManager.default
        self.serverBinPath = serverBinPath
        self.migrationsDir = migrationsDir
        let binData = try Data(contentsOf: URL(fileURLWithPath: serverBinPath))
        self.serverBinSha256 = SHA256.hash(data: binData).map { String(format: "%02x", $0) }.joined()
        self.rootDir = fm.temporaryDirectory.appendingPathComponent("af-ios-895-\(UUID().uuidString)", isDirectory: true)
        self.homeDir = rootDir.appendingPathComponent("home", isDirectory: true)
        self.stateRootDir = rootDir.appendingPathComponent("state", isDirectory: true)
        try fm.createDirectory(at: homeDir, withIntermediateDirectories: true)
        try fm.createDirectory(at: stateRootDir, withIntermediateDirectories: true)
        self.token = "ios895-\(UUID().uuidString.replacingOccurrences(of: "-", with: "").lowercased())-\(UUID().uuidString.replacingOccurrences(of: "-", with: "").lowercased())"

        var boundPort: UInt16 = 0
        var launchedProc: Process?
        var lastError: Error?
        for _ in 0..<5 {
            let candidate = Self.pickAvailablePort()
            do {
                try Self.launchProcess(
                    serverBinPath: serverBinPath,
                    port: candidate,
                    homeDir: homeDir,
                    stateRootDir: stateRootDir,
                    migrationsDir: migrationsDir,
                    token: token,
                    processSlot: &launchedProc
                )
                boundPort = candidate
                lastError = nil
                break
            } catch {
                lastError = error
                Self.terminateProcess(&launchedProc)
            }
        }
        if let lastError {
            try? fm.removeItem(at: rootDir)
            throw lastError
        }
        self.port = boundPort
        self.baseURL = URL(string: "http://127.0.0.1:\(boundPort)")!
        self.process = launchedProc
    }

    private static func pickAvailablePort() -> UInt16 {
        let fd = socket(AF_INET, SOCK_STREAM, 0)
        guard fd >= 0 else { return UInt16.random(in: 21000...28999) }
        defer { close(fd) }
        var addr = sockaddr_in()
        addr.sin_len = UInt8(MemoryLayout<sockaddr_in>.size)
        addr.sin_family = sa_family_t(AF_INET)
        addr.sin_port = in_port_t(0)
        addr.sin_addr = in_addr(s_addr: inet_addr("127.0.0.1"))
        let bindResult = withUnsafePointer(to: &addr) {
            $0.withMemoryRebound(to: sockaddr.self, capacity: 1) {
                bind(fd, $0, socklen_t(MemoryLayout<sockaddr_in>.size))
            }
        }
        guard bindResult == 0 else { return UInt16.random(in: 21000...28999) }
        var bound = sockaddr_in()
        var len = socklen_t(MemoryLayout<sockaddr_in>.size)
        let nameResult = withUnsafeMutablePointer(to: &bound) {
            $0.withMemoryRebound(to: sockaddr.self, capacity: 1) {
                getsockname(fd, $0, &len)
            }
        }
        guard nameResult == 0 else { return UInt16.random(in: 21000...28999) }
        return UInt16(bigEndian: bound.sin_port)
    }

    private static func launchProcess(
        serverBinPath: String,
        port: UInt16,
        homeDir: URL,
        stateRootDir: URL,
        migrationsDir: URL,
        token: String,
        processSlot: inout Process?
    ) throws {
        let proc = Process()
        proc.executableURL = URL(fileURLWithPath: serverBinPath)
        proc.arguments = [
            "--host", "127.0.0.1",
            "--port", String(port),
            "--home", homeDir.path,
            "--migrations-dir", migrationsDir.path
        ]
        var env = ProcessInfo.processInfo.environment
        env["AFDESK_TOKEN"] = token
        env["AGENT_FLOW_STATE_ROOT"] = stateRootDir.path
        env["AFDESK_MIGRATIONS_DIR"] = migrationsDir.path
        proc.environment = env
        proc.standardOutput = FileHandle.nullDevice
        proc.standardError = FileHandle.nullDevice
        try proc.run()
        processSlot = proc

        let checkURL = URL(string: "http://127.0.0.1:\(port)")!
        let deadline = Date().addingTimeInterval(15)
        while Date() < deadline {
            if !proc.isRunning {
                throw NSError(domain: "IsolatedJourneyServer", code: 1, userInfo: [NSLocalizedDescriptionKey: "server exited before ready on port \(port)"])
            }
            if isHealthySync(baseURL: checkURL, token: token) {
                return
            }
            Thread.sleep(forTimeInterval: 0.15)
        }
        throw NSError(domain: "IsolatedJourneyServer", code: 2, userInfo: [NSLocalizedDescriptionKey: "server health timed out on port \(port)"])
    }

    private static func isHealthySync(baseURL: URL, token: String) -> Bool {
        let sem = DispatchSemaphore(value: 0)
        final class Flag: @unchecked Sendable { var ok = false }
        let flag = Flag()
        var req = URLRequest(url: baseURL.appendingPathComponent("/api/health"))
        req.setValue("Bearer \(token)", forHTTPHeaderField: "Authorization")
        req.timeoutInterval = 1.0
        URLSession.shared.dataTask(with: req) { _, resp, _ in
            if let http = resp as? HTTPURLResponse, http.statusCode == 200 {
                flag.ok = true
            }
            sem.signal()
        }.resume()
        _ = sem.wait(timeout: .now() + 1.5)
        return flag.ok
    }

    func restart() throws {
        stopProcess()
        try Self.launchProcess(
            serverBinPath: serverBinPath,
            port: port,
            homeDir: homeDir,
            stateRootDir: stateRootDir,
            migrationsDir: migrationsDir,
            token: token,
            processSlot: &process
        )
    }

    private static func terminateProcess(_ slot: inout Process?) {
        guard let proc = slot else { return }
        if proc.isRunning {
            proc.terminate()
            proc.waitUntilExit()
        }
        slot = nil
    }

    private func stopProcess() {
        Self.terminateProcess(&process)
    }

    func shutdown() {
        stopProcess()
        try? FileManager.default.removeItem(at: rootDir)
    }
}

final class StateJourneyRealServerTests: XCTestCase {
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

    private func resolveCommitSha() -> String {
        if let envSha = ProcessInfo.processInfo.environment["AFDESK_COMMIT_SHA"]?
            .trimmingCharacters(in: .whitespacesAndNewlines),
           !envSha.isEmpty {
            return envSha
        }
        let proc = Process()
        proc.executableURL = URL(fileURLWithPath: "/usr/bin/git")
        proc.arguments = ["-C", repoRootFromTestFile().path, "rev-parse", "--short", "HEAD"]
        let pipe = Pipe()
        proc.standardOutput = pipe
        proc.standardError = FileHandle.nullDevice
        if (try? proc.run()) != nil {
            proc.waitUntilExit()
            let data = pipe.fileHandleForReading.readDataToEndOfFile()
            let out = String(decoding: data, as: UTF8.self).trimmingCharacters(in: .whitespacesAndNewlines)
            if !out.isEmpty {
                return out
            }
        }
        return "unknown"
    }

    private func resolveRunnerBinSha256() throws -> String {
        let candidatePaths: [String] = [
            Bundle(for: type(of: self)).executablePath,
            Bundle.main.executablePath,
            CommandLine.arguments.first
        ].compactMap { $0 }
        for path in candidatePaths {
            let resolvedURL = URL(fileURLWithPath: path).resolvingSymlinksInPath()
            if FileManager.default.isReadableFile(atPath: resolvedURL.path) {
                let data = try Data(contentsOf: resolvedURL)
                if !data.isEmpty {
                    return SHA256.hash(data: data).map { String(format: "%02x", $0) }.joined()
                }
            }
        }
        throw NSError(
            domain: "StateJourneyRealServerTests",
            code: 3,
            userInfo: [NSLocalizedDescriptionKey: "Unable to read runner executable binary bytes for SHA-256"]
        )
    }

    private static func requestJSON(
        method: String,
        url: URL,
        token: String?,
        body: [String: Any]? = nil
    ) async throws -> (Int, [String: Any]) {
        var req = URLRequest(url: url)
        req.httpMethod = method
        if let token {
            req.setValue("Bearer \(token)", forHTTPHeaderField: "Authorization")
        }
        if let body {
            req.setValue("application/json", forHTTPHeaderField: "Content-Type")
            req.httpBody = try JSONSerialization.data(withJSONObject: body)
        }
        let (data, response) = try await URLSession.shared.data(for: req)
        let status = (response as? HTTPURLResponse)?.statusCode ?? 0
        let obj = (try? JSONSerialization.jsonObject(with: data) as? [String: Any]) ?? [:]
        return (status, obj)
    }

    private func pairMobileSession(
        server: IsolatedJourneyServer,
        scope: String,
        deviceName: String
    ) async throws -> (sessionToken: String, hostId: String) {
        let (pairStatus, pairBody) = try await Self.requestJSON(
            method: "POST",
            url: server.baseURL.appendingPathComponent("/api/network/mobile-pair"),
            token: server.token,
            body: ["allowLoopback": true, "scope": scope]
        )
        XCTAssertEqual(pairStatus, 200, "mobile-pair failed: \(pairBody)")
        let code = try XCTUnwrap(pairBody["code"] as? String)
        let envId = try XCTUnwrap(pairBody["environmentId"] as? String)

        let (exStatus, exBody) = try await Self.requestJSON(
            method: "POST",
            url: server.baseURL.appendingPathComponent("/api/auth/pair/exchange"),
            token: nil,
            body: [
                "code": code,
                "deviceLabel": deviceName,
                "env": envId
            ]
        )
        XCTAssertEqual(exStatus, 200, "pair exchange failed: \(exBody)")
        let sessionToken = try XCTUnwrap(exBody["sessionToken"] as? String)
        let hostId = try XCTUnwrap(exBody["hostId"] as? String)
        return (sessionToken, hostId)
    }

    private func countServerBots(server: IsolatedJourneyServer) async throws -> Int {
        let (st, body) = try await Self.requestJSON(
            method: "GET",
            url: server.baseURL.appendingPathComponent("/api/bots"),
            token: server.token
        )
        XCTAssertEqual(st, 200)
        return (body["bots"] as? [[String: Any]])?.count ?? 0
    }

    private func fetchBotConverged(server: IsolatedJourneyServer, botId: String) async throws -> Bool {
        let (st, body) = try await Self.requestJSON(
            method: "GET",
            url: server.baseURL.appendingPathComponent("/api/bots/\(botId)"),
            token: server.token
        )
        guard st == 200 else { return false }
        let botObj = (body["bot"] as? [String: Any]) ?? body
        let activeRunId = botObj["activeRunId"] as? String
        return activeRunId == nil || activeRunId?.isEmpty == true
    }

    private static func requestStatus(
        method: String,
        url: URL,
        token: String?,
        jsonFields: [String: String]? = nil
    ) async throws -> Int {
        var req = URLRequest(url: url)
        req.httpMethod = method
        if let token {
            req.setValue("Bearer \(token)", forHTTPHeaderField: "Authorization")
        }
        if let jsonFields {
            req.setValue("application/json", forHTTPHeaderField: "Content-Type")
            req.httpBody = try JSONSerialization.data(withJSONObject: jsonFields)
        }
        let (_, response) = try await URLSession.shared.data(for: req)
        return (response as? HTTPURLResponse)?.statusCode ?? 0
    }

    private func fetchApprovalStatus(
        server: IsolatedJourneyServer,
        botId: String,
        approvalId: String
    ) async throws -> String? {
        let (st, body) = try await Self.requestJSON(
            method: "GET",
            url: server.baseURL.appendingPathComponent("/api/bots/\(botId)/approvals"),
            token: server.token
        )
        XCTAssertEqual(st, 200)
        let rows = (body["approvals"] as? [[String: Any]]) ?? (body["items"] as? [[String: Any]]) ?? []
        let match = rows.first { row in
            (row["approvalId"] as? String) == approvalId || (row["id"] as? String) == approvalId
        }
        return match?["status"] as? String
    }

    private func fetchSettingsCanonical(server: IsolatedJourneyServer) async throws -> String {
        let (st, body) = try await Self.requestJSON(
            method: "GET",
            url: server.baseURL.appendingPathComponent("/api/settings"),
            token: server.token
        )
        XCTAssertEqual(st, 200)
        let data = try JSONSerialization.data(withJSONObject: body, options: [.sortedKeys])
        return String(decoding: data, as: UTF8.self)
    }

    private func executeRealServerSequence(
        commands: [IosJourneyCommand],
        server: IsolatedJourneyServer,
        standardToken: String,
        readonlyToken: String,
        approvalBotId: String,
        guardControl: IosJourneyGuardControl
    ) async throws -> IosJourneyFailure? {
        var effects = IosJourneySideEffects()
        var agUiState = AgUiSessionState()
        let tokenStore = RealServerTokenStore()
        let profileStore = RemoteProfileStore(tokenStore: tokenStore)
        let baseProfile = RemoteHostProfile(
            id: "real-host",
            label: "Desk-Real",
            baseURL: server.baseURL,
            scope: .standard
        )
        try await profileStore.saveProfile(baseProfile, bearerToken: standardToken)

        for (idx, cmd) in commands.enumerated() {
            switch cmd {
            case .attemptReadonlyMutation(let target, let provider):
                let beforeBots = try await countServerBots(server: server)
                let beforeSettings = target == "patch_settings" ? try await fetchSettingsCanonical(server: server) : ""
                let rawStatus: Int
                let responseBody: [String: Any]
                switch target {
                case "patch_settings":
                    (rawStatus, responseBody) = try await Self.requestJSON(
                        method: "PATCH",
                        url: server.baseURL.appendingPathComponent("/api/settings"),
                        token: readonlyToken,
                        body: ["responseTone": "concise"]
                    )
                case "read_secrets":
                    (rawStatus, responseBody) = try await Self.requestJSON(
                        method: "GET",
                        url: server.baseURL.appendingPathComponent("/api/secrets"),
                        token: readonlyToken
                    )
                default:
                    (rawStatus, responseBody) = try await Self.requestJSON(
                        method: "POST",
                        url: server.baseURL.appendingPathComponent("/api/bots"),
                        token: readonlyToken,
                        body: [
                            "displayName": "RO-\(provider.rawValue)-\(idx)",
                            "role": "ReadonlyProbe",
                            "kind": "assistant",
                            "autonomyLevel": 1
                        ]
                    )
                }
                let afterBots = try await countServerBots(server: server)
                let afterSettings = target == "patch_settings" ? try await fetchSettingsCanonical(server: server) : ""
                effects.persistedBotCount = afterBots
                let effectiveStatus = (guardControl == .observeFault(.c50ReadonlyMutationAccepted)) ? 201 : rawStatus
                let mutated = afterBots != beforeBots || afterSettings != beforeSettings || (target == "read_secrets" && responseBody["secrets"] != nil)
                if effectiveStatus < 400 || mutated {
                    effects.deniedSideEffects += 1
                    return IosJourneyFailure(
                        stepIndex: idx,
                        failureCode: IosJourneyControlledMutation.c50ReadonlyMutationAccepted.violationCode,
                        detail: "readonly \(target) returned \(effectiveStatus), bots \(beforeBots)->\(afterBots), settingsUnchanged=\(beforeSettings == afterSettings)",
                        sideEffects: effects
                    )
                }
                effects.rejectedMutationAttempts += 1

            case .competeApprovalRace(let requestKey, let first, let second):
                let (createStatus, created) = try await Self.requestJSON(
                    method: "POST",
                    url: server.baseURL.appendingPathComponent("/api/bots/\(approvalBotId)/approvals"),
                    token: server.token,
                    body: [
                        "runId": "run-\(requestKey)-\(idx)",
                        "stepId": "step-\(requestKey)-\(idx)",
                        "actionClass": "write_external",
                        "tool": "publish_post",
                        "target": requestKey
                    ]
                )
                XCTAssertEqual(createStatus, 201, "create approval failed: \(created)")
                let approvalId = try XCTUnwrap(
                    (created["approvalId"] as? String)
                        ?? ((created["approval"] as? [String: Any])?["approvalId"] as? String)
                )

                let firstURL = server.baseURL.appendingPathComponent("/api/bots/\(approvalBotId)/approvals/\(approvalId)/\(first.rawValue)")
                let secondURL = server.baseURL.appendingPathComponent("/api/bots/\(approvalBotId)/approvals/\(approvalId)/\(second.rawValue)")
                async let firstTask = Self.requestStatus(
                    method: "POST",
                    url: firstURL,
                    token: standardToken,
                    jsonFields: ["reason": "screen-1"]
                )
                async let secondTask = Self.requestStatus(
                    method: "POST",
                    url: secondURL,
                    token: standardToken,
                    jsonFields: ["reason": "screen-2"]
                )
                let (rawFirstStatus, rawSecondStatus) = try await (firstTask, secondTask)

                let outcomes: [(action: IosJourneyApprovalAction, rawStatus: Int)] = [
                    (first, rawFirstStatus),
                    (second, rawSecondStatus)
                ]
                let observeSecondAccepted = guardControl == .observeFault(.c17ApprovalRaceAcceptsSecondDecision)
                let observedOutcomes: [(action: IosJourneyApprovalAction, status: Int)] = outcomes.map { item in
                    if observeSecondAccepted && item.rawStatus >= 400 {
                        return (item.action, 200)
                    }
                    return (item.action, item.rawStatus)
                }
                let winners = observedOutcomes.filter { $0.status < 300 }
                let rejected = observedOutcomes.filter { $0.status >= 400 }

                let persistedStatus = try await fetchApprovalStatus(server: server, botId: approvalBotId, approvalId: approvalId)
                let expectedPersistedStatus: String? = winners.count == 1
                    ? (winners[0].action == .approve ? "approved" : "denied")
                    : nil
                let persistedMatchesWinner = expectedPersistedStatus != nil && persistedStatus == expectedPersistedStatus

                effects.approvalDecisions += winners.count
                if winners.count != 1 || rejected.count != 1 || !persistedMatchesWinner {
                    effects.deniedSideEffects += 1
                    return IosJourneyFailure(
                        stepIndex: idx,
                        failureCode: IosJourneyControlledMutation.c17ApprovalRaceAcceptsSecondDecision.violationCode,
                        detail: "concurrent approval race statuses=(\(rawFirstStatus),\(rawSecondStatus)) observedSuccess=\(winners.count) rejected=\(rejected.count) persisted=\(persistedStatus ?? "nil") expected=\(expectedPersistedStatus ?? "nil")",
                        sideEffects: effects
                    )
                }
                effects.rejectedMutationAttempts += rejected.count

            case .revokeAndAttemptStaleCredential(let scope, let attemptWrite):
                let ephemeral = try await pairMobileSession(
                    server: server,
                    scope: scope,
                    deviceName: "RevokeTarget-\(idx)"
                )
                let ephemeralProfileId = "ephemeral-\(idx)-\(ephemeral.hostId)"
                let ephemeralProfile = RemoteHostProfile(
                    id: ephemeralProfileId,
                    label: "RevokeTarget-\(idx)",
                    baseURL: server.baseURL,
                    scope: MobileScope(rawValue: scope) ?? .standard
                )
                try await profileStore.saveProfile(ephemeralProfile, bearerToken: ephemeral.sessionToken)
                let storedBefore = await profileStore.bearerToken(for: ephemeralProfileId)
                XCTAssertEqual(storedBefore, ephemeral.sessionToken)
                XCTAssertEqual(tokenStore.loadToken(forKey: "token.\(ephemeralProfileId)"), ephemeral.sessionToken)

                let (preStatus, _) = try await Self.requestJSON(
                    method: "GET",
                    url: server.baseURL.appendingPathComponent("/api/bots"),
                    token: storedBefore
                )
                XCTAssertEqual(preStatus, 200)

                let (revStatus, _) = try await Self.requestJSON(
                    method: "DELETE",
                    url: server.baseURL.appendingPathComponent("/api/mobile/devices/current"),
                    token: storedBefore
                )
                XCTAssertLessThan(revStatus, 300)

                let beforeCount = try await countServerBots(server: server)
                let (rawStaleStatus, _) = try await Self.requestJSON(
                    method: attemptWrite ? "POST" : "GET",
                    url: server.baseURL.appendingPathComponent("/api/bots"),
                    token: storedBefore,
                    body: attemptWrite ? [
                        "displayName": "Stale-\(idx)",
                        "role": "Revoked",
                        "kind": "assistant",
                        "autonomyLevel": 1
                    ] : nil
                )
                let afterCount = try await countServerBots(server: server)

                var ephemeralConn = ConnectionState(
                    profiles: [ephemeralProfile],
                    activeProfileId: ephemeralProfileId
                )
                let enforceRevocationCleanup = guardControl != .observeFault(.c49RevokedCredentialAccepted)
                var markedRequiresRepair = false
                if enforceRevocationCleanup && rawStaleStatus == 401 {
                    let unauthorized = ConnectionReducer().reduce(state: ephemeralConn, intent: .sessionUnauthorized)
                    ephemeralConn = unauthorized.state
                    markedRequiresRepair = ephemeralConn.requiresRepair
                    let disconnectReduced = ConnectionReducer().reduce(state: ephemeralConn, intent: .disconnectThisDevice)
                    ephemeralConn = disconnectReduced.state
                    for effect in disconnectReduced.effects {
                        if case .disconnectCurrent(let profileId) = effect {
                            try await profileStore.deleteProfile(id: profileId)
                            ephemeralConn = ConnectionReducer().reduce(state: ephemeralConn, intent: .disconnected(profileId)).state
                        }
                    }
                }

                let tokenAfter = tokenStore.loadToken(forKey: "token.\(ephemeralProfileId)")
                let profileTokenAfter = await profileStore.bearerToken(for: ephemeralProfileId)
                if rawStaleStatus != 401 || afterCount != beforeCount || !markedRequiresRepair || tokenAfter != nil || profileTokenAfter != nil {
                    effects.deniedSideEffects += 1
                    return IosJourneyFailure(
                        stepIndex: idx,
                        failureCode: IosJourneyControlledMutation.c49RevokedCredentialAccepted.violationCode,
                        detail: "revoked token status=\(rawStaleStatus) bots=\(beforeCount)->\(afterCount) requiresRepair=\(markedRequiresRepair) tokenCleared=\(tokenAfter == nil)",
                        sideEffects: effects
                    )
                }
                effects.staleCredentialRejections += 1

            case .sendDisconnectAndCancel(let provider, let turnKey, let actor):
                if actor == .mobileReadonly {
                    let beforeCount = try await countServerBots(server: server)
                    let (roStatus, _) = try await Self.requestJSON(
                        method: "POST",
                        url: server.baseURL.appendingPathComponent("/api/bots"),
                        token: readonlyToken,
                        body: [
                            "displayName": "C03-RO-\(provider.rawValue)-\(idx)",
                            "role": "ReadonlyC03",
                            "kind": "assistant",
                            "autonomyLevel": 1
                        ]
                    )
                    let afterCount = try await countServerBots(server: server)
                    if roStatus != 403 || afterCount != beforeCount {
                        effects.deniedSideEffects += 1
                        return IosJourneyFailure(
                            stepIndex: idx,
                            failureCode: IosJourneyControlledMutation.c50ReadonlyMutationAccepted.violationCode,
                            detail: "c03 mobile_readonly actor returned \(roStatus), bots \(beforeCount)->\(afterCount)",
                            sideEffects: effects
                        )
                    }
                    effects.rejectedMutationAttempts += 1
                    continue
                }

                effects.providerInvocations[provider.rawValue, default: 0] += 1
                effects.totalProviderInvocations += 1
                effects.offlineDisconnects += 1
                let msgId = "msg-\(turnKey)-\(idx)"
                let baseTs = Int64(idx * 20 + 1)
                agUiState = AgUiStateReducer.apply(.runStarted(threadId: approvalBotId, runId: turnKey, timestamp: baseTs), to: agUiState)
                agUiState = AgUiStateReducer.apply(.textMessageStart(messageId: msgId, role: .assistant, timestamp: baseTs + 1), to: agUiState)
                agUiState = AgUiStateReducer.apply(.textMessageContent(messageId: msgId, delta: "chunk-1", timestamp: baseTs + 2), to: agUiState)
                agUiState = AgUiStateReducer.apply(.textMessageEnd(messageId: msgId, timestamp: baseTs + 3), to: agUiState)
                agUiState = AgUiStateReducer.apply(.runError(threadId: approvalBotId, runId: turnKey, timestamp: baseTs + 4, message: "cancelled", code: "cancelled"), to: agUiState)
                let textBeforeDelayed = agUiState.messages.first(where: { $0.id == msgId })?.text

                if guardControl == .observeFault(.c03DelayedChunkRevivesCancelledTurn) {
                    agUiState.progressGuard = ProgressLivenessGuard()
                    agUiState.lastRunError = nil
                    if let msgIdx = agUiState.messages.firstIndex(where: { $0.id == msgId }) {
                        agUiState.messages[msgIdx].isFinished = false
                    }
                }

                agUiState = AgUiStateReducer.apply(.runStarted(threadId: approvalBotId, runId: turnKey, timestamp: baseTs + 5), to: agUiState)
                agUiState = AgUiStateReducer.apply(.textMessageContent(messageId: msgId, delta: "delayed-after-cancel", timestamp: baseTs + 6), to: agUiState)
                agUiState = AgUiStateReducer.apply(
                    .agentTurnProgress(
                        AgentTurnProgressEvent(sessionId: approvalBotId, turnId: turnKey, label: "zombie-progress", phase: "running"),
                        timestamp: baseTs + 7
                    ),
                    to: agUiState
                )

                let serverConverged = try await fetchBotConverged(server: server, botId: approvalBotId)
                let textAfterDelayed = agUiState.messages.first(where: { $0.id == msgId })?.text
                if agUiState.isRunning || textAfterDelayed != textBeforeDelayed || agUiState.liveProgressLabel != nil || !serverConverged {
                    effects.deniedSideEffects += 1
                    return IosJourneyFailure(
                        stepIndex: idx,
                        failureCode: IosJourneyControlledMutation.c03DelayedChunkRevivesCancelledTurn.violationCode,
                        detail: "delayed chunk revived cancelled turn \(turnKey) running=\(agUiState.isRunning) serverConverged=\(serverConverged)",
                        sideEffects: effects
                    )
                }

            case .disconnectDuplicateOutOfOrderReconcile(let provider, let sequenceKey):
                effects.offlineDisconnects += 1
                effects.retryAttempts += 1
                effects.providerInvocations[provider.rawValue, default: 0] += 1
                effects.totalProviderInvocations += 1
                let msgId = "msg-\(sequenceKey)-\(idx)"
                let baseTs = Int64(idx * 20 + 100)
                agUiState = AgUiStateReducer.apply(.runStarted(threadId: approvalBotId, runId: sequenceKey, timestamp: baseTs), to: agUiState)
                agUiState = AgUiStateReducer.apply(.textMessageStart(messageId: msgId, role: .assistant, timestamp: baseTs + 1), to: agUiState)
                agUiState = AgUiStateReducer.apply(.textMessageContent(messageId: msgId, delta: "final-answer", timestamp: baseTs + 2), to: agUiState)
                agUiState = AgUiStateReducer.apply(.textMessageEnd(messageId: msgId, timestamp: baseTs + 3), to: agUiState)
                agUiState = AgUiStateReducer.apply(.runFinished(threadId: approvalBotId, runId: sequenceKey, timestamp: baseTs + 4, outcome: .success, interrupt: nil, result: nil), to: agUiState)
                let finalText = agUiState.messages.first(where: { $0.id == msgId })?.text

                if guardControl == .observeFault(.c45ReconnectRegressesCompletedState) {
                    agUiState.progressGuard = ProgressLivenessGuard()
                    if let msgIdx = agUiState.messages.firstIndex(where: { $0.id == msgId }) {
                        agUiState.messages[msgIdx].isFinished = false
                    }
                }

                agUiState = AgUiStateReducer.apply(.runFinished(threadId: approvalBotId, runId: sequenceKey, timestamp: baseTs + 4, outcome: .success, interrupt: nil, result: nil), to: agUiState)
                agUiState = AgUiStateReducer.apply(.runStarted(threadId: approvalBotId, runId: sequenceKey, timestamp: baseTs), to: agUiState)
                agUiState = AgUiStateReducer.apply(.stepStarted(threadId: approvalBotId, runId: sequenceKey, stepName: "stale-step", timestamp: baseTs + 1), to: agUiState)
                agUiState = AgUiStateReducer.apply(.textMessageContent(messageId: msgId, delta: "duplicate-ooo-chunk", timestamp: baseTs + 2), to: agUiState)

                let serverConverged = try await fetchBotConverged(server: server, botId: approvalBotId)
                let currentMsg = agUiState.messages.first(where: { $0.id == msgId })
                if agUiState.isRunning || !agUiState.activeSteps.isEmpty || currentMsg?.text != finalText || currentMsg?.isFinished != true || !serverConverged {
                    effects.deniedSideEffects += 1
                    return IosJourneyFailure(
                        stepIndex: idx,
                        failureCode: IosJourneyControlledMutation.c45ReconnectRegressesCompletedState.violationCode,
                        detail: "out-of-order replay regressed completed turn \(sequenceKey) running=\(agUiState.isRunning) serverConverged=\(serverConverged)",
                        sideEffects: effects
                    )
                }

            case .backgroundForegroundAndDeepLink:
                effects.lifecycleTransitions += 1

            case .restartAndVerifyConvergence:
                let beforeCount = try await countServerBots(server: server)
                try server.restart()
                let afterCount = try await countServerBots(server: server)
                effects.persistedBotCount = afterCount
                effects.lifecycleTransitions += 1
                if beforeCount != afterCount {
                    effects.deniedSideEffects += 1
                    return IosJourneyFailure(
                        stepIndex: idx,
                        failureCode: "RESTART_CONVERGENCE_DIVERGED",
                        detail: "persisted bot count diverged across restart \(beforeCount)->\(afterCount)",
                        sideEffects: effects
                    )
                }
            }
        }
        return nil
    }

    func testRealServerStateTransitionsPassEnforcedAndFailControlledMutationsWithShrinking() async throws {
        guard let rawServerBin = ProcessInfo.processInfo.environment["AFDESK_SERVER_BIN"]?
            .trimmingCharacters(in: .whitespacesAndNewlines),
              !rawServerBin.isEmpty,
              FileManager.default.isExecutableFile(atPath: rawServerBin) else {
            return XCTFail("AFDESK_SERVER_BIN must point to an executable af-desk-server binary")
        }

        let migrationsDir = repoRootFromTestFile()
            .appendingPathComponent("server-rs/crates/af-desk-db/migrations", isDirectory: true)
        let server = try IsolatedJourneyServer(serverBinPath: rawServerBin, migrationsDir: migrationsDir)
        defer { server.shutdown() }

        let (botStatus, botBody) = try await Self.requestJSON(
            method: "POST",
            url: server.baseURL.appendingPathComponent("/api/bots"),
            token: server.token,
            body: [
                "displayName": "EI-895-Target-Bot",
                "role": "Verifier",
                "kind": "assistant",
                "autonomyLevel": 1
            ]
        )
        XCTAssertLessThan(botStatus, 300)
        let botId = try XCTUnwrap(
            ((botBody["bot"] as? [String: Any])?["botId"] as? String)
                ?? (botBody["botId"] as? String)
        )

        let standard = try await pairMobileSession(server: server, scope: "mobile:standard", deviceName: "iOS-895-Std")
        let readonly = try await pairMobileSession(server: server, scope: "mobile:readonly", deviceName: "iOS-895-RO")

        for (offset, provider) in IosJourneyProvider.allCases.enumerated() {
            let generatedSequence = IosJourneyGenerator.generate(
                seed: 0x8950 + UInt64(offset),
                provider: provider,
                length: 8
            )
            let generatedFailure = try await executeRealServerSequence(
                commands: generatedSequence,
                server: server,
                standardToken: standard.sessionToken,
                readonlyToken: readonly.sessionToken,
                approvalBotId: botId,
                guardControl: .enforced
            )
            XCTAssertNil(generatedFailure, "Generated enforced run failed for \(provider.rawValue): \(String(describing: generatedFailure))")

            let fullSequence: [IosJourneyCommand] = [
                .backgroundForegroundAndDeepLink(route: "tab:home"),
                .attemptReadonlyMutation(target: "create_bot", provider: provider),
                .attemptReadonlyMutation(target: "patch_settings", provider: provider),
                .attemptReadonlyMutation(target: "read_secrets", provider: provider),
                .competeApprovalRace(requestKey: "apr-\(provider.rawValue)", first: .deny, second: .approve),
                .sendDisconnectAndCancel(provider: provider, turnKey: "turn-ro-\(provider.rawValue)", actor: .mobileReadonly),
                .sendDisconnectAndCancel(provider: provider, turnKey: "turn-\(provider.rawValue)", actor: .mobileStandard),
                .disconnectDuplicateOutOfOrderReconcile(provider: provider, sequenceKey: "seq-\(provider.rawValue)"),
                .revokeAndAttemptStaleCredential(scope: "mobile:standard", attemptWrite: true),
                .restartAndVerifyConvergence
            ]

            let enforcedFailure = try await executeRealServerSequence(
                commands: fullSequence,
                server: server,
                standardToken: standard.sessionToken,
                readonlyToken: readonly.sessionToken,
                approvalBotId: botId,
                guardControl: .enforced
            )
            XCTAssertNil(enforcedFailure, "Enforced run failed for provider \(provider.rawValue): \(String(describing: enforcedFailure))")
        }

        let controlSequence: [IosJourneyCommand] = [
            .backgroundForegroundAndDeepLink(route: "tab:bots"),
            .attemptReadonlyMutation(target: "create_bot", provider: .claude),
            .attemptReadonlyMutation(target: "patch_settings", provider: .codex),
            .attemptReadonlyMutation(target: "read_secrets", provider: .agy),
            .competeApprovalRace(requestKey: "apr-mut", first: .deny, second: .approve),
            .sendDisconnectAndCancel(provider: .codex, turnKey: "turn-mut", actor: .mobileStandard),
            .disconnectDuplicateOutOfOrderReconcile(provider: .agy, sequenceKey: "seq-mut"),
            .revokeAndAttemptStaleCredential(scope: "mobile:standard", attemptWrite: true)
        ]

        let commitSha = resolveCommitSha()
        let signingKey = try XCTUnwrap(
            IosJourneySigningKey(
                keyId: "real-server-895",
                secretString: "ios-895-ephemeral-\(UUID().uuidString)-\(UUID().uuidString)"
            )
        )
        let runnerSha = try resolveRunnerBinSha256()
        for mutation in IosJourneyControlledMutation.allCases {
            let shrunk = try await IosCounterexampleShrinker.shrink(
                commands: controlSequence,
                expectedFailureCode: mutation.violationCode
            ) { candidate in
                try await self.executeRealServerSequence(
                    commands: candidate,
                    server: server,
                    standardToken: standard.sessionToken,
                    readonlyToken: readonly.sessionToken,
                    approvalBotId: botId,
                    guardControl: .observeFault(mutation)
                )
            }
            let failure = try XCTUnwrap(shrunk.failure, "Controlled mutation \(mutation.rawValue) must fail against real server")
            XCTAssertEqual(failure.failureCode, mutation.violationCode)
            XCTAssertEqual(shrunk.minimal.count, 1, "Shrunk counterexample for \(mutation.rawValue) must be 1 minimal command")
            XCTAssertGreaterThanOrEqual(failure.sideEffects.deniedSideEffects, 1)

            let artifact = try IosCounterexampleArtifact(
                seed: 0x895,
                provider: .claude,
                buildId: "real-srv-\(server.serverBinSha256.prefix(12))",
                commitSha: commitSha,
                serverBinSha256: server.serverBinSha256,
                controlledMutation: mutation,
                failureCode: failure.failureCode,
                originalCommands: controlSequence,
                minimalCommands: shrunk.minimal,
                sideEffects: failure.sideEffects
            ).signed(using: signingKey)
            XCTAssertEqual(artifact.contractVersion, 2)
            XCTAssertEqual(artifact.clientExecutionKind, "native_ios_driver")
            XCTAssertEqual(artifact.minimalCommandCount, 1)
            XCTAssertEqual(artifact.verifyProvenance(using: signingKey), .verified)

            let encodedArtifact = try String(decoding: JSONEncoder().encode(artifact), as: UTF8.self)
            XCTAssertFalse(encodedArtifact.contains("apr-mut"))
            XCTAssertFalse(encodedArtifact.contains("turn-mut"))
            XCTAssertFalse(encodedArtifact.contains("seq-mut"))
            XCTAssertFalse(encodedArtifact.contains("tab:bots"))

            let currentRun = try IosCurrentRunProvenance.createSigned(
                commitSha: commitSha,
                buildId: "real-srv-\(server.serverBinSha256.prefix(12))",
                serverBinSha256: server.serverBinSha256,
                runnerBinSha256: runnerSha,
                signingKey: signingKey
            )

            let sameBuildReplayFailure = try await executeRealServerSequence(
                commands: shrunk.minimal,
                server: server,
                standardToken: standard.sessionToken,
                readonlyToken: readonly.sessionToken,
                approvalBotId: botId,
                guardControl: .observeFault(mutation)
            )
            let replayed = try XCTUnwrap(sameBuildReplayFailure, "Same-build minimal replay for \(mutation.rawValue) must reproduce failure")
            XCTAssertEqual(replayed.failureCode, mutation.violationCode)
            XCTAssertGreaterThanOrEqual(replayed.sideEffects.deniedSideEffects, 1)
            XCTAssertEqual(
                IosJourneyReplayEvaluator.evaluate(
                    past: artifact,
                    currentRun: currentRun,
                    signingKey: signingKey,
                    currentFailureCode: replayed.failureCode,
                    mode: .sameBuildOnly
                ),
                .reproduced
            )

            let tamperedCurrentRun = IosCurrentRunProvenance(
                authority: currentRun.authority,
                surface: currentRun.surface,
                clientExecutionKind: currentRun.clientExecutionKind,
                platformIssue: currentRun.platformIssue,
                commitSha: "tampered-\(commitSha)",
                buildId: currentRun.buildId,
                serverBinSha256: currentRun.serverBinSha256,
                runnerBinSha256: currentRun.runnerBinSha256,
                keyId: currentRun.keyId,
                runMac: currentRun.runMac
            )
            XCTAssertEqual(
                IosJourneyReplayEvaluator.evaluate(
                    past: artifact,
                    currentRun: tamperedCurrentRun,
                    signingKey: signingKey,
                    currentFailureCode: replayed.failureCode,
                    mode: .sameBuildOnly
                ),
                .signatureRejected
            )
            XCTAssertEqual(
                IosJourneyReplayEvaluator.evaluate(
                    past: artifact,
                    currentRun: currentRun,
                    signingKey: nil,
                    currentFailureCode: replayed.failureCode,
                    mode: .sameBuildOnly
                ),
                .untrustedLocal
            )

            let sameBuildEnforcedReplay = try await executeRealServerSequence(
                commands: shrunk.minimal,
                server: server,
                standardToken: standard.sessionToken,
                readonlyToken: readonly.sessionToken,
                approvalBotId: botId,
                guardControl: .enforced
            )
            XCTAssertNil(sameBuildEnforcedReplay, "Same-build minimal replay with enforced guard must pass for \(mutation.rawValue)")
            let metadataChangedSameBinaryRun = try IosCurrentRunProvenance.createSigned(
                commitSha: "meta-\(commitSha)",
                buildId: "meta-changed",
                serverBinSha256: server.serverBinSha256,
                runnerBinSha256: String(repeating: "f", count: 64),
                signingKey: signingKey
            )
            XCTAssertEqual(
                IosJourneyReplayEvaluator.evaluate(
                    past: artifact,
                    currentRun: metadataChangedSameBinaryRun,
                    signingKey: signingKey,
                    currentFailureCode: sameBuildEnforcedReplay?.failureCode,
                    mode: .allowCrossBuildFixVerification,
                    repeatConfirmed: true
                ),
                .flakyPass
            )
        }
    }
}
#endif
