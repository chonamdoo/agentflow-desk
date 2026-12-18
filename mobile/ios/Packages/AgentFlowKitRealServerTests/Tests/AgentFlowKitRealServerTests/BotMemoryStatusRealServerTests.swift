@testable import AgentFlowData
import AgentFlowDomain
@testable import AgentFlowFeatures
import Foundation
import XCTest

#if os(macOS)
final class BotMemoryStatusRealServerTests: XCTestCase {
    private func repoRootFromTestFile() -> URL {
        var url = URL(fileURLWithPath: #filePath)
        for _ in 0..<7 { url.deleteLastPathComponent() }
        return url
    }

    private static func postJSON(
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
                domain: "BotMemoryStatusRealServerTests",
                code: status,
                userInfo: [NSLocalizedDescriptionKey: "POST \(url.path) HTTP \(status): \(text)"]
            )
        }
        return (try JSONSerialization.jsonObject(with: data) as? [String: Any]) ?? [:]
    }

    @MainActor
    func testBotMemoryListAndApprovePreservePendingQuarantinedExpiredAndProvenanceOnRealServer() async throws {
        guard let rawServerBin = ProcessInfo.processInfo.environment["AFDESK_SERVER_BIN"]?
            .trimmingCharacters(in: .whitespacesAndNewlines),
              !rawServerBin.isEmpty,
              FileManager.default.isExecutableFile(atPath: rawServerBin) else {
            return XCTFail("AFDESK_SERVER_BIN must point to an executable af-desk-server binary")
        }
        let migrationsDir = repoRootFromTestFile()
            .appendingPathComponent("server-rs/crates/af-desk-db/migrations", isDirectory: true)
        let server = try RealAfDeskServerHandle.start(
            serverBinPath: rawServerBin,
            migrationsDir: migrationsDir
        )
        let profileStore = RemoteProfileStore(tokenStore: RealServerTokenStore())
        let profile = RemoteHostProfile(
            id: server.baseURL.absoluteString,
            label: "Real1921BotMemory",
            baseURL: server.baseURL,
            scope: .standard
        )

        var caughtError: Error?
        do {
            try await profileStore.saveProfile(profile, bearerToken: server.token)
            _ = try await profileStore.selectProfile(id: profile.id)
            _ = try await Self.postJSON(
                url: server.baseURL.appendingPathComponent("/api/setup/complete"),
                token: server.token,
                body: [:]
            )
            let createdBot = try await Self.postJSON(
                url: server.baseURL.appendingPathComponent("/api/bots"),
                token: server.token,
                body: [
                    "botId": "bot-1921",
                    "slug": "mem-1921",
                    "displayName": "Memory 1921",
                    "role": "검토",
                    "kind": "assistant",
                    "autonomyLevel": 1
                ]
            )
            let botId = try XCTUnwrap((createdBot["bot"] as? [String: Any])?["botId"] as? String)

            _ = try await Self.postJSON(
                url: server.baseURL.appendingPathComponent("/api/bots/\(botId)/memory"),
                token: server.token,
                body: [
                    "noteId": "n-owner-active",
                    "title": "소유자 활성 기억",
                    "body": "항상 요약을 먼저 씁니다."
                ]
            )
            _ = try await Self.postJSON(
                url: server.baseURL.appendingPathComponent("/api/bots/\(botId)/memory"),
                token: server.token,
                body: [
                    "noteId": "n-owner-expired",
                    "title": "만료 시각 지난 기억",
                    "body": "임시 메모입니다.",
                    "expiresAt": 1_700_000_000_000
                ]
            )
            _ = try await Self.postJSON(
                url: server.baseURL.appendingPathComponent("/api/bots/\(botId)/memory/propose"),
                token: server.token,
                body: [
                    "noteId": "n-bot-pending",
                    "sourceRunId": "run-1921-a",
                    "title": "승인 대기 제안",
                    "body": "봇이 제안한 메모입니다.",
                    "sourceTaint": 0
                ]
            )
            _ = try await Self.postJSON(
                url: server.baseURL.appendingPathComponent("/api/bots/\(botId)/memory/propose"),
                token: server.token,
                body: [
                    "noteId": "n-bot-quarantined",
                    "sourceRunId": "run-1921-b",
                    "title": "격리된 제안",
                    "body": "외부 출처가 섞인 제안입니다.",
                    "sourceTaint": 1,
                    "sourceRef": "web:untrusted"
                ]
            )

            let client = LiveBotDashboardMemoryClient(api: AgentFlowAPIClient(), profileStore: profileStore)
            let createdViaClient = try await client.createMemoryNote(
                botId: botId,
                input: BotMemoryCreateInput(title: "클라이언트 생성 기억", body: "봉투 언랩 검증")
            )
            XCTAssertEqual(createdViaClient.status, .active)
            XCTAssertEqual(createdViaClient.provenance, .owner)
            XCTAssertEqual(createdViaClient.title, "클라이언트 생성 기억")

            let notes = try await client.listMemoryNotes(botId: botId, includeInactive: true)
            let byId = Dictionary(uniqueKeysWithValues: notes.map { ($0.noteId, $0) })

            let activeNote = try XCTUnwrap(byId["n-owner-active"])
            XCTAssertEqual(activeNote.status, .active)
            XCTAssertEqual(activeNote.effectiveStatus(), .active)
            XCTAssertEqual(activeNote.effectiveStatus().labelKo, "활성")
            XCTAssertEqual(activeNote.provenance, .owner)

            let expiredActiveNote = try XCTUnwrap(byId["n-owner-expired"])
            XCTAssertEqual(expiredActiveNote.status, .active)
            XCTAssertEqual(expiredActiveNote.effectiveStatus(), .expired)
            XCTAssertEqual(expiredActiveNote.effectiveStatus().labelKo, "만료됨")
            XCTAssertTrue(expiredActiveNote.effectiveStatus().canForget)

            let pendingNote = try XCTUnwrap(byId["n-bot-pending"])
            XCTAssertEqual(pendingNote.status, .pending)
            XCTAssertEqual(pendingNote.effectiveStatus().labelKo, "승인 대기")
            XCTAssertEqual(pendingNote.provenance, .proposed)
            XCTAssertEqual(pendingNote.provenance.labelKo, "봇 제안")
            XCTAssertTrue(pendingNote.effectiveStatus().canApprove)

            let quarantinedNote = try XCTUnwrap(byId["n-bot-quarantined"])
            XCTAssertEqual(quarantinedNote.status, .quarantined)
            XCTAssertEqual(quarantinedNote.effectiveStatus().labelKo, "격리됨")
            XCTAssertEqual(quarantinedNote.provenance, .proposed)
            XCTAssertEqual(quarantinedNote.provenance.labelKo, "봇 제안")
            XCTAssertTrue(quarantinedNote.effectiveStatus().canApprove)

            let approved = try await client.approveMemoryProposal(
                botId: botId,
                noteId: pendingNote.noteId,
                input: BotMemoryApproveInput(
                    expectedRev: pendingNote.rev,
                    expectedBodySha256: pendingNote.bodySha256
                )
            )
            XCTAssertEqual(approved.status, .active)
            XCTAssertEqual(approved.provenance, .verified)
            XCTAssertEqual(approved.provenance.labelKo, "소유자 승인")

            let viewModel = BotDashboardMemoryViewModel()
            viewModel.includeInactiveMemory = false
            await viewModel.loadAll(
                botId: botId,
                hostId: profile.id,
                authContextKey: profile.id,
                canMutate: true,
                mutationDisabledReason: nil,
                client: client,
                recallClient: nil,
                onUnauthorized: {}
            )
            XCTAssertFalse(viewModel.filteredMemoryNotes.contains { $0.noteId == "n-owner-expired" })
            XCTAssertTrue(viewModel.filteredMemoryNotes.contains { $0.noteId == "n-owner-active" })
            XCTAssertTrue(viewModel.filteredMemoryNotes.contains { $0.noteId == "n-bot-quarantined" })
            XCTAssertEqual(viewModel.memoryGraphSummary.activeBotNoteCount, 3)
            XCTAssertEqual(viewModel.memoryGraphSummary.quarantinedBotNoteCount, 1)
            XCTAssertEqual(viewModel.memoryGraphSummary.inactiveBotNoteCount, 1)

            let approvedQuarantined = try await client.approveMemoryProposal(
                botId: botId,
                noteId: quarantinedNote.noteId,
                input: BotMemoryApproveInput(
                    expectedRev: quarantinedNote.rev,
                    expectedBodySha256: quarantinedNote.bodySha256
                )
            )
            XCTAssertEqual(approvedQuarantined.status, .active)
            XCTAssertEqual(approvedQuarantined.provenance, .verified)

            try await client.forgetMemoryNote(
                botId: botId,
                noteId: expiredActiveNote.noteId,
                expectedRev: expiredActiveNote.rev
            )
            let afterForget = try await client.listMemoryNotes(botId: botId, includeInactive: true)
            XCTAssertFalse(afterForget.contains { $0.noteId == expiredActiveNote.noteId })
        } catch {
            caughtError = error
        }

        await server.stop()
        try? await profileStore.deleteProfile(id: profile.id)
        if let caughtError { throw caughtError }
    }
}
#endif
