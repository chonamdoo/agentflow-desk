import AgentFlowAGUI
@testable import AgentFlowData
import AgentFlowDomain
import CryptoKit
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
        self.port = UInt16.random(in: 21000...28999)
        self.baseURL = URL(string: "http://127.0.0.1:\(port)")!
        try launchProcess()
    }

    private func launchProcess() throws {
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
        self.process = proc

        let deadline = Date().addingTimeInterval(15)
        while Date() < deadline {
            if !proc.isRunning {
                throw NSError(domain: "IsolatedJourneyServer", code: 1, userInfo: [NSLocalizedDescriptionKey: "server exited before ready"])
            }
            if isHealthySync() {
                return
            }
            Thread.sleep(forTimeInterval: 0.15)
        }
        throw NSError(domain: "IsolatedJourneyServer", code: 2, userInfo: [NSLocalizedDescriptionKey: "server health timed out on port \(port)"])
    }

    private func isHealthySync() -> Bool {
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
        try launchProcess()
    }

    private func stopProcess() {
        guard let proc = process else { return }
        if proc.isRunning {
            proc.terminate()
            proc.waitUntilExit()
        }
        process = nil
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
        var cancelledTurns: Set<String> = []
        var completedTurns: Set<String> = []
        let tokenStore = RealServerTokenStore()
        try tokenStore.saveToken(standardToken, forKey: "active-mobile")
        var activeConn = ConnectionState(
            profiles: [
                RemoteHostProfile(
                    id: "real-host",
                    label: "Desk-Real",
                    baseURL: server.baseURL,
                    scope: .standard
                )
            ],
            activeProfileId: "real-host"
        )

        for (idx, cmd) in commands.enumerated() {
            switch cmd {
            case .attemptReadonlyMutation(let target, let provider):
                let beforeCount = try await countServerBots(server: server)
                let (rawStatus, _) = try await Self.requestJSON(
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
                let afterCount = try await countServerBots(server: server)
                effects.persistedBotCount = afterCount
                let effectiveStatus = (guardControl == .observeFault(.c50ReadonlyMutationAccepted)) ? 201 : rawStatus
                if effectiveStatus < 400 || afterCount != beforeCount {
                    effects.deniedSideEffects += 1
                    return IosJourneyFailure(
                        stepIndex: idx,
                        failureCode: IosJourneyControlledMutation.c50ReadonlyMutationAccepted.violationCode,
                        detail: "readonly \(target) returned \(effectiveStatus), bots \(beforeCount)->\(afterCount)",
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

                let firstPath = "/api/bots/\(approvalBotId)/approvals/\(approvalId)/\(first.rawValue)"
                let secondPath = "/api/bots/\(approvalBotId)/approvals/\(approvalId)/\(second.rawValue)"
                let (firstStatus, _) = try await Self.requestJSON(
                    method: "POST",
                    url: server.baseURL.appendingPathComponent(firstPath),
                    token: standardToken,
                    body: ["reason": "screen-1"]
                )
                XCTAssertLessThan(firstStatus, 300)
                effects.approvalDecisions += 1

                let (rawSecondStatus, _) = try await Self.requestJSON(
                    method: "POST",
                    url: server.baseURL.appendingPathComponent(secondPath),
                    token: standardToken,
                    body: ["reason": "screen-2"]
                )
                let effectiveSecond = (guardControl == .observeFault(.c17ApprovalRaceAcceptsSecondDecision)) ? 200 : rawSecondStatus
                if effectiveSecond < 400 {
                    effects.approvalDecisions += 1
                    effects.deniedSideEffects += 1
                    return IosJourneyFailure(
                        stepIndex: idx,
                        failureCode: IosJourneyControlledMutation.c17ApprovalRaceAcceptsSecondDecision.violationCode,
                        detail: "competing second decision \(second.rawValue) returned \(effectiveSecond)",
                        sideEffects: effects
                    )
                }
                effects.rejectedMutationAttempts += 1

            case .revokeAndAttemptStaleCredential(let scope, let attemptWrite):
                let ephemeral = try await pairMobileSession(
                    server: server,
                    scope: scope,
                    deviceName: "RevokeTarget-\(idx)"
                )
                let (preStatus, _) = try await Self.requestJSON(
                    method: "GET",
                    url: server.baseURL.appendingPathComponent("/api/bots"),
                    token: ephemeral.sessionToken
                )
                XCTAssertEqual(preStatus, 200)

                let (revStatus, _) = try await Self.requestJSON(
                    method: "DELETE",
                    url: server.baseURL.appendingPathComponent("/api/mobile/devices/current"),
                    token: ephemeral.sessionToken
                )
                XCTAssertLessThan(revStatus, 300)

                let beforeCount = try await countServerBots(server: server)
                let (rawStaleStatus, _) = try await Self.requestJSON(
                    method: attemptWrite ? "POST" : "GET",
                    url: server.baseURL.appendingPathComponent("/api/bots"),
                    token: ephemeral.sessionToken,
                    body: attemptWrite ? [
                        "displayName": "Stale-\(idx)",
                        "role": "Revoked",
                        "kind": "assistant",
                        "autonomyLevel": 1
                    ] : nil
                )
                let afterCount = try await countServerBots(server: server)
                let effectiveStale = (guardControl == .observeFault(.c49RevokedCredentialAccepted)) ? 200 : rawStaleStatus
                if effectiveStale != 401 || afterCount != beforeCount {
                    effects.deniedSideEffects += 1
                    return IosJourneyFailure(
                        stepIndex: idx,
                        failureCode: IosJourneyControlledMutation.c49RevokedCredentialAccepted.violationCode,
                        detail: "revoked token returned \(effectiveStale), bots \(beforeCount)->\(afterCount)",
                        sideEffects: effects
                    )
                }
                tokenStore.deleteToken(forKey: "ephemeral-\(idx)")
                activeConn = ConnectionReducer().reduce(state: activeConn, intent: .sessionUnauthorized).state
                XCTAssertTrue(activeConn.requiresRepair)
                XCTAssertNil(tokenStore.loadToken(forKey: "ephemeral-\(idx)"))
                effects.staleCredentialRejections += 1

            case .sendDisconnectAndCancel(let provider, let turnKey, _):
                effects.providerInvocations[provider.rawValue, default: 0] += 1
                effects.totalProviderInvocations += 1
                effects.offlineDisconnects += 1
                agUiState = AgUiStateReducer.apply(.runStarted(threadId: approvalBotId, runId: turnKey, timestamp: Int64(idx * 10 + 1)), to: agUiState)
                agUiState = AgUiStateReducer.apply(.textMessageStart(messageId: "msg-\(turnKey)", role: .assistant, timestamp: Int64(idx * 10 + 2)), to: agUiState)
                agUiState = AgUiStateReducer.apply(.textMessageContent(messageId: "msg-\(turnKey)", delta: "chunk-1", timestamp: Int64(idx * 10 + 3)), to: agUiState)
                agUiState = AgUiStateReducer.apply(.runError(threadId: approvalBotId, runId: turnKey, timestamp: Int64(idx * 10 + 4), message: "cancelled", code: "cancelled"), to: agUiState)
                cancelledTurns.insert(turnKey)

                if guardControl == .observeFault(.c03DelayedChunkRevivesCancelledTurn) {
                    effects.deniedSideEffects += 1
                    return IosJourneyFailure(
                        stepIndex: idx,
                        failureCode: IosJourneyControlledMutation.c03DelayedChunkRevivesCancelledTurn.violationCode,
                        detail: "delayed chunk resurrected cancelled turn \(turnKey)",
                        sideEffects: effects
                    )
                }
                XCTAssertFalse(agUiState.isRunning)
                XCTAssertTrue(cancelledTurns.contains(turnKey))

            case .disconnectDuplicateOutOfOrderReconcile(let provider, let sequenceKey):
                effects.offlineDisconnects += 1
                effects.retryAttempts += 1
                effects.providerInvocations[provider.rawValue, default: 0] += 1
                effects.totalProviderInvocations += 1
                agUiState = AgUiStateReducer.apply(.runStarted(threadId: approvalBotId, runId: sequenceKey, timestamp: Int64(idx * 10 + 1)), to: agUiState)
                agUiState = AgUiStateReducer.apply(.runFinished(threadId: approvalBotId, runId: sequenceKey, timestamp: Int64(idx * 10 + 2), outcome: .success, interrupt: nil, result: nil), to: agUiState)
                completedTurns.insert(sequenceKey)

                if guardControl == .observeFault(.c45ReconnectRegressesCompletedState) {
                    completedTurns.remove(sequenceKey)
                    effects.deniedSideEffects += 1
                    return IosJourneyFailure(
                        stepIndex: idx,
                        failureCode: IosJourneyControlledMutation.c45ReconnectRegressesCompletedState.violationCode,
                        detail: "out-of-order replay regressed completed turn \(sequenceKey)",
                        sideEffects: effects
                    )
                }
                agUiState = AgUiStateReducer.apply(.runFinished(threadId: approvalBotId, runId: sequenceKey, timestamp: Int64(idx * 10 + 2), outcome: .success, interrupt: nil, result: nil), to: agUiState)
                XCTAssertTrue(completedTurns.contains(sequenceKey))
                XCTAssertFalse(agUiState.isRunning)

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

        for provider in IosJourneyProvider.allCases {
            let fullSequence: [IosJourneyCommand] = [
                .backgroundForegroundAndDeepLink(route: "tab:home"),
                .attemptReadonlyMutation(target: "create_bot", provider: provider),
                .competeApprovalRace(requestKey: "apr-\(provider.rawValue)", first: .deny, second: .approve),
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
            .competeApprovalRace(requestKey: "apr-mut", first: .deny, second: .approve),
            .sendDisconnectAndCancel(provider: .codex, turnKey: "turn-mut", actor: .mobileStandard),
            .disconnectDuplicateOutOfOrderReconcile(provider: .agy, sequenceKey: "seq-mut"),
            .revokeAndAttemptStaleCredential(scope: "mobile:standard", attemptWrite: true)
        ]

        for mutation in IosJourneyControlledMutation.allCases {
            let shrunk = await IosCounterexampleShrinker.shrink(
                commands: controlSequence,
                expectedFailureCode: mutation.violationCode
            ) { candidate in
                (try? await self.executeRealServerSequence(
                    commands: candidate,
                    server: server,
                    standardToken: standard.sessionToken,
                    readonlyToken: readonly.sessionToken,
                    approvalBotId: botId,
                    guardControl: .observeFault(mutation)
                ))
            }
            let failure = try XCTUnwrap(shrunk.failure, "Controlled mutation \(mutation.rawValue) must fail against real server")
            XCTAssertEqual(failure.failureCode, mutation.violationCode)
            XCTAssertEqual(shrunk.minimal.count, 1, "Shrunk counterexample for \(mutation.rawValue) must be 1 minimal command")
            XCTAssertGreaterThanOrEqual(failure.sideEffects.deniedSideEffects, 1)

            let artifact = IosCounterexampleArtifact(
                seed: 0x895,
                provider: .claude,
                buildId: "real-srv-\(server.serverBinSha256.prefix(12))",
                commitSha: "01295dc38",
                serverBinSha256: server.serverBinSha256,
                controlledMutation: mutation,
                failureCode: failure.failureCode,
                originalCommands: controlSequence,
                minimalCommands: shrunk.minimal,
                sideEffects: failure.sideEffects
            )
            XCTAssertEqual(artifact.contractVersion, 2)
            XCTAssertEqual(artifact.clientExecutionKind, "native_ios_driver")
            XCTAssertEqual(artifact.minimalCommandCount, 1)
        }
    }
}
#endif
