@testable import AgentFlowData
@testable import AgentFlowDomain
@testable import AgentFlowFeatures
import CryptoKit
import Foundation
import XCTest

#if os(macOS)
private struct ApprovingBiometrics: BiometricAuthenticator {
    func authenticate(reason: String) async -> Result<Void, DomainError> { .success(()) }
}

private struct SoftwareP256Signer: BiometricSigner {
    let key = P256.Signing.PrivateKey()
    var isHardwareSecureEnclaveAvailable: Bool { true }
    func existingPublicKey() -> String? { key.publicKey.derRepresentation.base64EncodedString() }
    func createKeyIfNeeded() throws -> String { key.publicKey.derRepresentation.base64EncodedString() }
    func sign(payload: String, reason: String) async -> Result<String, DomainError> {
        do {
            let sig = try key.signature(for: Data(payload.utf8))
            return .success(sig.derRepresentation.base64EncodedString())
        } catch {
            return .failure(.biometricFailed(error.localizedDescription))
        }
    }
}

private struct LocalMessenger {
    static let ok = #"printf 'HTTP/1.1 200 OK\r\ncontent-type: application/json\r\n\r\n{"ok":true,"ts":"1.1"}\n200'"#
    static let refused = #"printf 'HTTP/1.1 200 OK\r\ncontent-type: application/json\r\n\r\n{"ok":false,"error":"channel_not_found"}\n200'"#
    static let timeout = "exit 28"

    let folder: URL
    private var log: URL { folder.appendingPathComponent("sent.log") }

    init() throws {
        folder = FileManager.default.temporaryDirectory.appendingPathComponent("af-ios-2877-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        try reply(Self.ok)
    }

    func reply(_ script: String) throws {
        let curl = folder.appendingPathComponent("curl")
        try "#!/bin/sh\n{ cat; echo \"== end\"; } >> '\(log.path)'\n\(script)\n".write(to: curl, atomically: true, encoding: .utf8)
        try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: curl.path)
    }

    func sent() -> [String] {
        let text = (try? String(contentsOf: log, encoding: .utf8)) ?? ""
        return text.components(separatedBy: "== end\n").filter { $0.contains("/chat.postMessage") }
    }

    func remove() { try? FileManager.default.removeItem(at: folder) }
}

private struct OwnerDesk {
    private struct Created: Decodable {
        struct Bot: Decodable { let botId: String }
        let bot: Bot
    }
    private struct Asked: Decodable { let approvalId: String }
    private struct Listed: Decodable {
        struct Item: Decodable { let approvalId: String }
        let approvals: [Item]
    }
    private struct Pairing: Decodable { let code: String }
    private struct Paired: Decodable { let sessionToken: String }

    let baseURL: URL
    let token: String

    private func call<Answer: Decodable>(_ type: Answer.Type, _ method: String, _ path: String, _ body: String? = nil) async throws -> Answer {
        try JSONDecoder().decode(type, from: try await data(method, path, body))
    }

    @discardableResult
    private func data(_ method: String, _ path: String, _ body: String? = nil) async throws -> Data {
        var request = URLRequest(url: try XCTUnwrap(URL(string: baseURL.absoluteString + path)))
        request.httpMethod = method
        request.setValue("Bearer \(token)", forHTTPHeaderField: "Authorization")
        if let body {
            request.setValue("application/json", forHTTPHeaderField: "Content-Type")
            request.httpBody = Data(body.utf8)
        }
        let (data, response) = try await URLSession.shared.data(for: request)
        let status = (response as? HTTPURLResponse)?.statusCode ?? 0
        guard (200..<300).contains(status) else {
            throw DomainError.networkFailure("\(method) \(path) HTTP \(status): \(String(decoding: data, as: UTF8.self))")
        }
        return data
    }

    func prepareBot() async throws -> String {
        try await data("POST", "/api/setup/complete", "{}")
        try await data(
            "POST", "/api/connectors",
            #"{"id":"team-slack","kind":"slack","label":"Team Slack","accountLabel":"Team","apiBaseUrl":"https://192.88.99.1/api","#
                + #""secrets":{"botToken":"synthetic-e2e-token"},"persistenceMode":"memory_only"}"#
        )
        let botId = try await call(
            Created.self, "POST", "/api/bots", #"{"slug":"replier","displayName":"알림 봇","role":"ops","agentHarness":"acme-local"}"#
        ).bot.botId
        try await data(
            "PUT", "/api/connectors/bots/\(botId)/bindings/team-slack",
            #"{"mode":"send_with_approval","ownerOnlyChat":true,"allowedChannels":["C_TEAM"]}"#
        )
        return botId
    }

    func ask(_ text: String, botId: String) async throws -> String {
        try await call(
            Asked.self, "POST", "/api/connectors/team-slack/send-request",
            #"{"botId":"\#(botId)","runId":"run-\#(text)","preview":{"connectorId":"team-slack","kind":"slack","#
                + #""accountLabel":"Team","recipientsOrTarget":["C_TEAM"],"bodyPreview":"\#(text)"}}"#
        ).approvalId
    }

    func approvals(_ status: String) async throws -> [String] {
        try await call(Listed.self, "GET", "/api/bots/approvals?status=\(status)").approvals.map(\.approvalId)
    }

    func pairedToken(_ scope: String, biometricPublicKey: String? = nil) async throws -> String {
        let code = try await call(Pairing.self, "POST", "/api/network/mobile-pair", #"{"allowLoopback":true,"scope":"\#(scope)"}"#).code
        let keyField = biometricPublicKey.map { #","biometricPublicKey":"\#($0)""# } ?? ""
        return try await call(
            Paired.self, "POST", "/api/auth/pair/exchange",
            #"{"code":"\#(code)","scope":"\#(scope)","deviceName":"iPhone 2877","platform":"ios"\#(keyField)}"#
        ).sessionToken
    }
}

@MainActor
private final class RealPhone {
    let store: InboxStore
    private let access = ApprovalAccess()

    init(baseURL: URL, token: String, signer: any BiometricSigner = RealServerStubSigner()) async throws {
        let api = AgentFlowAPIClient()
        let profiles = RemoteProfileStore(tokenStore: RealServerTokenStore(), apiClient: api)
        let host = RemoteHostProfile(id: baseURL.absoluteString, label: "Outbound send", baseURL: baseURL, scope: .standard)
        try await profiles.saveProfile(host, bearerToken: token)
        _ = try await profiles.selectProfile(id: host.id)
        let repository = LiveAgentFlowRepository(apiClient: api, profileStore: profiles, signer: signer)
        let sender = LiveOutboundSendRepository(apiClient: api, profileStore: profiles)
        let resolve = ResolveApprovalUseCase(repository: repository, biometrics: ApprovingBiometrics())
        let access = self.access
        store = InboxStore(initialState: InboxState(), reducer: InboxReducer()) { effect, dispatch in
            if case .executeSend(let approval, let connection, let attempt) = effect {
                return AppStores.startSend(
                    approval, connection: connection, attempt: attempt, access: access,
                    host: { host }, repository: sender, dispatch: dispatch
                )
            }
            Task { @MainActor in
                switch effect {
                case .fetchApprovals(let generation):
                    do {
                        dispatch(.loaded(try await repository.fetchPendingApprovals(), generation: generation))
                    } catch {
                        dispatch(.loadFailed(error.localizedDescription, generation: generation, unauthorized: false))
                    }
                case .executeDecision(let approval, let decision, let reason, let connection, let attempt):
                    let key = ApprovalDraftKey(approval: approval)
                    do {
                        let outcome = try await resolve.execute(approval: approval, decision: decision, denialReason: reason)
                        dispatch(.decisionSubmitted(outcome, key: key, connection: connection, attempt: attempt))
                    } catch {
                        dispatch(.decisionFailed(key: key, message: error.localizedDescription, connection: connection, attempt: attempt))
                    }
                case .executeSend, .observeApprovals, .sessionUnauthorized:
                    break
                }
            }
        }
        access.onRevoke = { [weak store = self.store] error in store?.send(.accessLost(error.localizedDescription)) }
    }

    func approve(_ id: String) async throws {
        store.send(.load)
        try await wait("list") { self.store.state.approvals.contains { $0.id == id } }
        store.send(.decide(approvalId: id, decision: .approve))
        try await wait("decision") {
            self.store.state.outboundSends[id]?.result != nil
                || self.store.state.refusals[id] != nil || self.store.state.decisionErrors[id] != nil
        }
    }

    func status(_ id: String) throws -> OutboundSendStatus {
        OutboundSendStatus(
            approval: try XCTUnwrap(OutboundSendStatus.approval(id, in: store.state)), card: store.state.outboundSends[id]
        )
    }

    func wait(_ what: String, _ condition: @MainActor () -> Bool) async throws {
        let deadline = Date().addingTimeInterval(60)
        while !condition() {
            guard Date() < deadline else { throw DomainError.networkFailure("\(what): \(store.state)") }
            try await Task.sleep(for: .milliseconds(50))
        }
    }
}

@MainActor
final class OutboundSendRealServerTests: XCTestCase {
    private func withDesk(
        _ body: @MainActor (OwnerDesk, LocalMessenger, String) async throws -> Void
    ) async throws {
        var root = URL(fileURLWithPath: #filePath)
        for _ in 0..<7 { root.deleteLastPathComponent() }
        let messenger = try LocalMessenger()
        defer { messenger.remove() }
        let path = ProcessInfo.processInfo.environment["PATH"] ?? "/usr/bin:/bin"
        let server = try RealAfDeskServerHandle.start(
            serverBinPath: try XCTUnwrap(ProcessInfo.processInfo.environment["AFDESK_SERVER_BIN"]),
            migrationsDir: root.appendingPathComponent("server-rs/crates/af-desk-db/migrations", isDirectory: true),
            extraEnvironment: ["PATH": "\(messenger.folder.path):\(path)"]
        )
        var caught: (any Error)?
        do {
            let desk = OwnerDesk(baseURL: server.baseURL, token: server.token)
            try await body(desk, messenger, try await desk.prepareBot())
        } catch {
            caught = error
        }
        await server.stop()
        if let caught { throw caught }
    }

    func testAnApprovalSendsOneMessageAndTheServerKeepsIt() async throws {
        try await withDesk { desk, messenger, botId in
            let id = try await desk.ask("hello-team", botId: botId)
            let signer = SoftwareP256Signer()
            let token = try await desk.pairedToken("mobile:standard", biometricPublicKey: signer.existingPublicKey())
            let phone = try await RealPhone(baseURL: desk.baseURL, token: token, signer: signer)
            try await phone.approve(id)
            guard case .sent? = phone.store.state.outboundSends[id]?.result else {
                return XCTFail("\(String(describing: phone.store.state.outboundSends[id])) \(phone.store.state.refusals)")
            }
            XCTAssertEqual(messenger.sent().count, 1)
            XCTAssertTrue(messenger.sent().first?.contains("hello-team") ?? false)
            let consumed = try await desk.approvals("consumed")
            XCTAssertEqual(consumed, [id])
            try await phone.wait("empty list") { phone.store.state.approvals.isEmpty }
            XCTAssertEqual(try phone.status(id).notice.title, "보냈어요")
        }
    }

    func testARefusedMessageShowsTheReasonAndNeedsANewApproval() async throws {
        try await withDesk { desk, messenger, botId in
            try messenger.reply(LocalMessenger.refused)
            let id = try await desk.ask("refused-once", botId: botId)
            let signer = SoftwareP256Signer()
            let token = try await desk.pairedToken("mobile:standard", biometricPublicKey: signer.existingPublicKey())
            let phone = try await RealPhone(baseURL: desk.baseURL, token: token, signer: signer)
            try await phone.approve(id)
            let retryId = try XCTUnwrap(phone.store.state.outboundSends[id]?.retryApprovalId, "\(phone.store.state.outboundSends)")
            XCTAssertTrue(try phone.status(id).notice.detail.contains("channel_not_found"))
            let pending = try await desk.approvals("pending")
            XCTAssertEqual(pending, [retryId])
            XCTAssertEqual(messenger.sent().count, 1)

            try messenger.reply(LocalMessenger.ok)
            try await phone.approve(retryId)
            guard case .sent? = phone.store.state.outboundSends[retryId]?.result else {
                return XCTFail("\(String(describing: phone.store.state.outboundSends[retryId]))")
            }
            XCTAssertEqual(messenger.sent().count, 2)
        }
    }

    func testAMessageThatMayHaveGoneOutIsNeverShownAsSentAndIsNotSentAgain() async throws {
        try await withDesk { desk, messenger, botId in
            try messenger.reply(LocalMessenger.timeout)
            let id = try await desk.ask("lost-on-the-way", botId: botId)
            let signer = SoftwareP256Signer()
            let token = try await desk.pairedToken("mobile:standard", biometricPublicKey: signer.existingPublicKey())
            let phone = try await RealPhone(baseURL: desk.baseURL, token: token, signer: signer)
            try await phone.approve(id)
            guard case .unknown? = phone.store.state.outboundSends[id]?.result else {
                return XCTFail("\(String(describing: phone.store.state.outboundSends[id])) \(phone.store.state.refusals)")
            }
            let status = try phone.status(id)
            XCTAssertEqual(status.notice.title, "보냈는지 확인하지 못했어요")
            XCTAssertFalse(status.offersSend || status.offersCheck || status.retryApprovalId != nil)
            phone.store.send(.decide(approvalId: id, decision: .approve))
            phone.store.send(.checkSend(approvalId: id))
            XCTAssertEqual(phone.store.state.outboundSends[id]?.phase, status.card?.phase)
            XCTAssertEqual(messenger.sent().count, 1)
        }
    }

    func testAViewOnlySessionIsRefusedByTheServerAndNothingIsSent() async throws {
        try await withDesk { desk, messenger, botId in
            let id = try await desk.ask("not-allowed", botId: botId)
            let phone = try await RealPhone(baseURL: desk.baseURL, token: try await desk.pairedToken("mobile:readonly"))
            try await phone.approve(id)
            XCTAssertEqual(phone.store.state.refusals[id]?.code, "forbidden")
            XCTAssertNil(phone.store.state.outboundSends[id])
            let pending = try await desk.approvals("pending")
            XCTAssertEqual(pending, [id])
            XCTAssertTrue(messenger.sent().isEmpty)
        }
    }
}
#endif
