import AgentFlowAGUI
import AgentFlowData
import AgentFlowDesignSystem
import AgentFlowDomain
import Foundation
import SwiftUI
import XCTest
@testable import AgentFlowFeatures

private final class PhaseBMockURLProtocol: URLProtocol, @unchecked Sendable {
    private static let lock = NSLock()
    nonisolated(unsafe) private static var handler: ((URLRequest) throws -> (HTTPURLResponse, Data))?
    nonisolated(unsafe) private static var capturedRequests: [URLRequest] = []

    static func configure(_ block: @escaping (URLRequest) throws -> (HTTPURLResponse, Data)) {
        lock.lock()
        handler = block
        capturedRequests = []
        lock.unlock()
    }

    static func recordedRequests() -> [URLRequest] {
        lock.lock()
        defer { lock.unlock() }
        return capturedRequests
    }

    override class func canInit(with request: URLRequest) -> Bool {
        true
    }

    override class func canonicalRequest(for request: URLRequest) -> URLRequest {
        request
    }

    override func startLoading() {
        Self.lock.lock()
        Self.capturedRequests.append(request)
        let activeHandler = Self.handler
        Self.lock.unlock()

        guard let activeHandler else {
            client?.urlProtocol(self, didFailWithError: URLError(.badURL))
            return
        }

        do {
            let (response, data) = try activeHandler(request)
            client?.urlProtocol(self, didReceive: response, cacheStoragePolicy: .notAllowed)
            client?.urlProtocol(self, didLoad: data)
            client?.urlProtocolDidFinishLoading(self)
        } catch {
            client?.urlProtocol(self, didFailWithError: error)
        }
    }

    override func stopLoading() {}
}

private struct PhaseBStubSigner: BiometricSigner {
    var isHardwareSecureEnclaveAvailable: Bool { true }
    func existingPublicKey() -> String? { nil }
    func createKeyIfNeeded() throws -> String { "stub-key" }
    func sign(payload: String, reason: String) async -> Result<String, DomainError> { .success("sig") }
}

final class HomeProjectStartPhaseBTests: XCTestCase {
    private func makeRepository(scope: MobileScope = .standard) async throws -> (LiveAgentFlowRepository, RemoteProfileStore) {
        let config = URLSessionConfiguration.ephemeral
        config.protocolClasses = [PhaseBMockURLProtocol.self]
        let session = URLSession(configuration: config)
        let apiClient = AgentFlowAPIClient(session: session)
        let tokenStore = InMemoryTokenStore()
        let profileStore = RemoteProfileStore(tokenStore: tokenStore, apiClient: apiClient)
        let profile = RemoteHostProfile(
            id: "https://desk.tail.ts.net",
            label: "Desk",
            baseURL: try XCTUnwrap(URL(string: "https://desk.tail.ts.net")),
            environmentId: "env-1",
            scope: scope
        )
        try await profileStore.saveProfile(profile, bearerToken: "cds_phase_b_token")
        _ = try await profileStore.selectProfile(id: profile.id)
        return (LiveAgentFlowRepository(apiClient: apiClient, profileStore: profileStore, signer: PhaseBStubSigner()), profileStore)
    }

    private func response(_ url: URL, _ statusCode: Int = 200, headers: [String: String] = [:]) throws -> HTTPURLResponse {
        var allHeaders = ["Content-Type": "application/json", "Cache-Control": "no-store"]
        for (k, v) in headers {
            allHeaders[k] = v
        }
        return try XCTUnwrap(
            HTTPURLResponse(url: url, statusCode: statusCode, httpVersion: "HTTP/1.1", headerFields: allHeaders)
        )
    }

    private func readBody(_ request: URLRequest) -> Data {
        if let body = request.httpBody {
            return body
        }
        guard let stream = request.httpBodyStream else { return Data() }
        stream.open()
        defer { stream.close() }
        var data = Data()
        var buffer = [UInt8](repeating: 0, count: 4096)
        while stream.hasBytesAvailable {
            let count = stream.read(&buffer, maxLength: buffer.count)
            if count > 0 {
                data.append(buffer, count: count)
            } else {
                break
            }
        }
        return data
    }

    private func sampleMaterialRef(projectId: String = "proj-1", kind: ProjectMaterialKind = .document) -> MaterialRef {
        MaterialRef(
            id: "mat-draft-1",
            projectId: projectId,
            sha256: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
            kind: kind
        )
    }

    private func sampleMaterialDraft(projectId: String = "proj-1", kind: ProjectMaterialKind = .document) -> AttachedMaterialDraft {
        AttachedMaterialDraft(
            ref: sampleMaterialRef(projectId: projectId, kind: kind),
            title: "행사 기획서 초안",
            relPath: "docs/event-draft.md"
        )
    }

    private func sampleAttachment(id: String = "att-1", name: String = "note.txt") -> ChatAttachmentDraft {
        ChatAttachmentDraft(
            id: id,
            name: name,
            mimeType: "text/plain",
            dataBase64: Data("hello".utf8).base64EncodedString(),
            sizeBytes: 5
        )
    }

    func testSnapshotDecodesPhaseBCapabilitiesAndFailsClosedOnUnknownSchemaOrMissingItems() async throws {
        let (repo, _) = try await makeRepository()

        PhaseBMockURLProtocol.configure { request in
            let url = try XCTUnwrap(request.url)
            XCTAssertEqual(url.path, "/api/snapshot")
            let json = #"""
            {
              "projects": [],
              "sessions": [],
              "capabilities": {
                "schema": 1,
                "items": {
                  "projects.materials": { "state": "available" },
                  "sessions.material_ref_guard": { "state": "available" },
                  "bots.result_checklists": { "state": "unavailable", "reason": "disabled" }
                }
              }
            }
            """#
            return (try self.response(url), Data(json.utf8))
        }

        let loaded = try await repo.fetchProjectsWithCapabilities()
        XCTAssertTrue(loaded.capabilities.supportsProjectsMaterials)
        XCTAssertTrue(loaded.capabilities.supportsMaterialRefGuard)
        XCTAssertFalse(loaded.capabilities.supportsBotsResultChecklists)
        XCTAssertEqual(loaded.capabilities.botsResultChecklists, .unavailable(reason: "disabled"))

        PhaseBMockURLProtocol.configure { request in
            let url = try XCTUnwrap(request.url)
            let json = #"""
            {
              "projects": [],
              "sessions": [],
              "capabilities": {
                "schema": 2,
                "items": {
                  "projects.materials": { "state": "available" },
                  "sessions.material_ref_guard": { "state": "available" },
                  "bots.result_checklists": { "state": "available" }
                }
              }
            }
            """#
            return (try self.response(url), Data(json.utf8))
        }

        let unknownSchema = try await repo.fetchServerCapabilities()
        XCTAssertFalse(unknownSchema.supportsProjectsMaterials)
        XCTAssertFalse(unknownSchema.supportsMaterialRefGuard)
        XCTAssertFalse(unknownSchema.supportsBotsResultChecklists)
    }

    func testB1MaterialsListAndPreviewZeroWritesAndReadonlyForSendGuard() async throws {
        let (standardRepo, _) = try await makeRepository(scope: .standard)

        PhaseBMockURLProtocol.configure { request in
            let url = try XCTUnwrap(request.url)
            XCTAssertEqual(request.httpMethod, "GET")
            XCTAssertEqual(url.path, "/api/projects/proj-1/materials")
            let components = try XCTUnwrap(URLComponents(url: url, resolvingAgainstBaseURL: false))
            XCTAssertEqual(components.queryItems?.first(where: { $0.name == "limit" })?.value, "10")
            XCTAssertEqual(components.queryItems?.first(where: { $0.name == "q" })?.value, "draft")
            let json = #"""
            {
              "projectId": "proj-1",
              "items": [
                {
                  "materialId": "mat-1",
                  "projectId": "proj-1",
                  "relPath": "docs/draft.md",
                  "title": "초안 문서",
                  "kind": "document",
                  "sizeBytes": 4096,
                  "mtime": "2026-12-14T07:00:00Z",
                  "sha256": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
                  "excerpt": "행사 준비 초안",
                  "truncated": false
                }
              ],
              "truncated": false
            }
            """#
            return (try self.response(url), Data(json.utf8))
        }

        let list = try await standardRepo.fetchProjectMaterials(projectId: "proj-1", limit: 10, query: "draft")
        XCTAssertEqual(list.projectId, "proj-1")
        XCTAssertEqual(list.items.count, 1)
        XCTAssertEqual(list.items[0].materialId, "mat-1")
        XCTAssertEqual(list.items[0].kind, .document)
        XCTAssertEqual(PhaseBMockURLProtocol.recordedRequests().map(\.httpMethod), ["GET"])

        PhaseBMockURLProtocol.configure { request in
            let url = try XCTUnwrap(request.url)
            XCTAssertEqual(request.httpMethod, "GET")
            XCTAssertEqual(url.path, "/api/projects/proj-1/materials/mat-1")
            let components = try XCTUnwrap(URLComponents(url: url, resolvingAgainstBaseURL: false))
            XCTAssertEqual(components.queryItems?.first(where: { $0.name == "forSend" })?.value, "false")
            let json = #"""
            {
              "materialId": "mat-1",
              "projectId": "proj-1",
              "relPath": "docs/draft.md",
              "title": "초안 문서",
              "kind": "document",
              "sizeBytes": 4096,
              "mtime": "2026-12-14T07:00:00Z",
              "sha256": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
              "excerpt": "행사 준비 초안",
              "content": "본문 내용",
              "previewAvailable": true,
              "truncated": false
            }
            """#
            return (try self.response(url), Data(json.utf8))
        }

        let preview = try await standardRepo.fetchProjectMaterialPreview(
            projectId: "proj-1",
            materialId: "mat-1",
            forSend: false
        )
        XCTAssertTrue(preview.previewAvailable)
        XCTAssertEqual(preview.content, "본문 내용")
        XCTAssertEqual(PhaseBMockURLProtocol.recordedRequests().map(\.httpMethod), ["GET"])

        let (readonlyRepo, _) = try await makeRepository(scope: .readonly)
        PhaseBMockURLProtocol.configure { request in
            XCTFail("Readonly forSend=true must fail closed before network call")
            let url = try XCTUnwrap(request.url)
            return (try self.response(url, 403), Data())
        }

        do {
            _ = try await readonlyRepo.fetchProjectMaterialPreview(
                projectId: "proj-1",
                materialId: "mat-1",
                forSend: true
            )
            XCTFail("Expected readonly_forbidden for forSend=true on mobile:readonly")
        } catch let DomainError.serverRefused(code, _) {
            XCTAssertEqual(code, "readonly_forbidden")
        }
        XCTAssertTrue(PhaseBMockURLProtocol.recordedRequests().isEmpty)

        PhaseBMockURLProtocol.configure { request in
            let url = try XCTUnwrap(request.url)
            let json = #"""
            {
              "materialId": "mat-1",
              "projectId": "proj-1",
              "relPath": "docs/draft.md",
              "title": "초안 문서",
              "kind": "notes",
              "sizeBytes": 120,
              "mtime": "2026-12-14T07:00:00Z",
              "sha256": "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
              "excerpt": "읽기 전용 미리보기",
              "content": "메모 본문",
              "previewAvailable": true,
              "truncated": false
            }
            """#
            return (try self.response(url), Data(json.utf8))
        }

        let readonlyPreview = try await readonlyRepo.fetchProjectMaterialPreview(
            projectId: "proj-1",
            materialId: "mat-1",
            forSend: false
        )
        XCTAssertEqual(readonlyPreview.content, "메모 본문")
        XCTAssertEqual(PhaseBMockURLProtocol.recordedRequests().count, 1)

        do {
            _ = try await standardRepo.fetchProjectMaterialPreview(
                projectId: "proj-1",
                materialId: "../.env",
                forSend: false
            )
            XCTFail("Expected traversal materialId to fail validation")
        } catch DomainError.invalidInput {
        }
    }

    func testB3MaterialRefEncodesAcrossAllFiveSendPathsWithoutTrimmingUserInput() async throws {
        let (repo, _) = try await makeRepository()
        let ref = sampleMaterialRef(projectId: "proj-1", kind: .notes)
        let exactText = "  앞뒤 공백 유지\n둘째 줄  "

        func assertMaterialRefJSON(_ body: [String: Any]?) throws {
            let mat = try XCTUnwrap(body?["materialRef"] as? [String: Any])
            XCTAssertEqual(mat["id"] as? String, ref.id)
            XCTAssertEqual(mat["projectId"] as? String, ref.projectId)
            XCTAssertEqual(mat["sha256"] as? String, ref.sha256)
            XCTAssertEqual(mat["kind"] as? String, "notes")
        }

        PhaseBMockURLProtocol.configure { request in
            let url = try XCTUnwrap(request.url)
            XCTAssertEqual(request.httpMethod, "POST")
            XCTAssertEqual(url.path, "/api/sessions")
            let body = try JSONSerialization.jsonObject(with: self.readBody(request)) as? [String: Any]
            XCTAssertEqual(body?["projectId"] as? String, "proj-1")
            let inputObj = try XCTUnwrap(body?["input"] as? [String: Any])
            XCTAssertEqual(inputObj["text"] as? String, exactText)
            try assertMaterialRefJSON(body)
            let json = #"{"status":"started","sessionId":"sess-new","session":{"id":"sess-new","projectId":"proj-1","title":"새 대화","status":"running","role":"pm"}}"#
            return (try self.response(url, 201), Data(json.utf8))
        }
        let created = try await repo.createSession(
            CreateSessionInput(projectId: "proj-1", text: exactText, title: "새 대화", materialRef: ref)
        )
        XCTAssertEqual(created.id, "sess-new")

        PhaseBMockURLProtocol.configure { request in
            let url = try XCTUnwrap(request.url)
            XCTAssertEqual(request.httpMethod, "POST")
            XCTAssertEqual(url.path, "/api/sessions/sess-1/messages")
            let body = try JSONSerialization.jsonObject(with: self.readBody(request)) as? [String: Any]
            let inputObj = try XCTUnwrap(body?["input"] as? [String: Any])
            XCTAssertEqual(inputObj["text"] as? String, exactText)
            try assertMaterialRefJSON(body)
            return (try self.response(url), Data(#"{"ok":true,"status":"queued"}"#.utf8))
        }
        let sessionStatus = try await repo.sendSessionMessage(
            sessionId: "sess-1",
            text: exactText,
            model: nil,
            attachments: [],
            materialRef: ref
        )
        XCTAssertEqual(sessionStatus, "queued")

        PhaseBMockURLProtocol.configure { request in
            let url = try XCTUnwrap(request.url)
            XCTAssertEqual(request.httpMethod, "POST")
            XCTAssertEqual(url.path, "/api/orchestration/home/project-request")
            let body = try JSONSerialization.jsonObject(with: self.readBody(request)) as? [String: Any]
            XCTAssertEqual(body?["content"] as? String, exactText)
            XCTAssertEqual(body?["targetProjectId"] as? String, "proj-1")
            try assertMaterialRefJSON(body)
            let json = #"{"kind":"delivered","bindingId":"bind-1","homeMessageId":"hm-1","projectId":"proj-1","sessionId":"pm-1"}"#
            return (try self.response(url), Data(json.utf8))
        }
        let homeResult = try await repo.sendHomeProjectRequest(
            HomeProjectRequestInput(content: exactText, targetProjectId: "proj-1", materialRef: ref)
        )
        XCTAssertEqual(homeResult, .delivered(bindingId: "bind-1", homeMessageId: "hm-1", projectId: "proj-1", sessionId: "pm-1"))

        PhaseBMockURLProtocol.configure { request in
            let url = try XCTUnwrap(request.url)
            XCTAssertEqual(request.httpMethod, "POST")
            XCTAssertEqual(url.path, "/api/bots/bot-1/messages")
            let body = try JSONSerialization.jsonObject(with: self.readBody(request)) as? [String: Any]
            XCTAssertEqual(body?["content"] as? String, exactText)
            try assertMaterialRefJSON(body)
            let json = #"{"conversationId":"conv-1","userMessage":{"messageId":"u1","role":"user","content":"ok"}}"#
            return (try self.response(url), Data(json.utf8))
        }
        let botResult = try await repo.sendBotChatMessage(
            botId: "bot-1",
            prompt: exactText,
            conversationId: "conv-1",
            model: nil,
            attachments: [],
            deepDrill: nil,
            materialRef: ref
        )
        XCTAssertEqual(botResult.conversationId, "conv-1")

        let roomJSON = #"{"room":{"roomId":"room-1","name":"행사방","mode":"directed","state":"active","maxHops":4,"members":["bot-1"],"messages":[],"roomSendScope":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"}}"#
        let roomPostCounter = NSLock()
        nonisolated(unsafe) var roomPostCount = 0
        PhaseBMockURLProtocol.configure { request in
            let url = try XCTUnwrap(request.url)
            if request.httpMethod == "GET" && url.path == "/api/bots/rooms/room-1" {
                return (try self.response(url), Data(roomJSON.utf8))
            }
            XCTAssertEqual(request.httpMethod, "POST")
            XCTAssertEqual(url.path, "/api/bots/rooms/room-1/messages")
            let body = try JSONSerialization.jsonObject(with: self.readBody(request)) as? [String: Any]
            XCTAssertEqual(body?["content"] as? String, exactText)
            try assertMaterialRefJSON(body)
            roomPostCounter.lock()
            roomPostCount += 1
            roomPostCounter.unlock()
            return (try self.response(url), Data(roomJSON.utf8))
        }
        let room = try await repo.sendRoomMessage(
            roomId: "room-1",
            content: exactText,
            turnSeq: 1,
            targetBotId: nil,
            attachments: [],
            sendMode: nil,
            resume: false,
            deepDrill: nil,
            replyTarget: nil,
            materialRef: ref
        )
        XCTAssertEqual(room.id, "room-1")
        XCTAssertEqual(roomPostCount, 1)
    }

    func testB3RefusalCodesPreserveExactDraftAndAttachmentsAndUnlinkOnlyOnSuccess() {
        let refusalCases: [(String, MaterialSendRefusalKind)] = [
            ("material_permission_denied", .permissionDenied),
            ("project_forbidden", .projectForbidden),
            ("readonly_forbidden", .readonlyForbidden),
            ("material_unavailable", .unavailable),
            ("material_version_mismatch", .versionMismatch),
            ("material_recipient_mismatch", .recipientMismatch),
            ("material_request_mismatch", .requestMismatch),
            ("capability_unavailable", .capabilityUnavailable)
        ]
        for (wireCode, expected) in refusalCases {
            XCTAssertEqual(MaterialSendRefusalKind.parse(code: wireCode), expected)
            XCTAssertFalse(expected.userFacingMessageKo.isEmpty)
        }

        let material = sampleMaterialDraft(projectId: "proj-1", kind: .document)
        let attachment = sampleAttachment(id: "att-keep", name: "agenda.pdf")
        let exactDraft = "  초안 문구 유지\n줄바꿈 포함  "

        let orch = OrchestratorReducer()
        var oState = orch.reduce(state: OrchestratorState(), intent: .selectProjectTarget(id: "proj-1", name: "행사")).state
        oState = orch.reduce(state: oState, intent: .updateComposer(exactDraft)).state
        oState = orch.reduce(state: oState, intent: .attachMaterial(material)).state

        let oSubmit = orch.reduce(state: oState, intent: .submitPrompt)
        XCTAssertEqual(oSubmit.state.attachedMaterial, material)
        if case .sendHomeProjectRequest(let input, let rawInput, _, let token)? = oSubmit.effects.first {
            XCTAssertEqual(input.content, exactDraft)
            XCTAssertEqual(rawInput, exactDraft)
            XCTAssertEqual(input.materialRef, material.ref)

            let oFailed = orch.reduce(
                state: oSubmit.state,
                intent: .projectRequestFailed(
                    targetLabel: "행사",
                    rawInput: rawInput,
                    content: input.content,
                    message: MaterialSendRefusalKind.versionMismatch.userFacingMessageKo,
                    sendToken: token,
                    refusal: .versionMismatch
                )
            ).state
            XCTAssertEqual(oFailed.composerText, exactDraft)
            XCTAssertEqual(oFailed.attachedMaterial, material)
            XCTAssertEqual(oFailed.materialSendRefusal, .versionMismatch)

            let oRetry = orch.reduce(state: oFailed, intent: .submitPrompt)
            guard case .sendHomeProjectRequest(_, _, _, let retryToken)? = oRetry.effects.first else {
                return XCTFail("Expected retry home project request")
            }
            let oDelivered = orch.reduce(
                state: oRetry.state,
                intent: .projectRequestResolved(
                    .delivered(bindingId: "b1", homeMessageId: "h1", projectId: "proj-1", sessionId: "s1"),
                    content: exactDraft,
                    fallbackTargetName: "행사",
                    sendToken: retryToken
                )
            ).state
            XCTAssertNil(oDelivered.attachedMaterial)
            XCTAssertNil(oDelivered.materialSendRefusal)
        } else {
            XCTFail("Expected sendHomeProjectRequest effect")
        }

        let sessionReducer = ProjectSessionReducer()
        var sState = sessionReducer.reduce(
            state: ProjectSessionState(),
            intent: .open(sessionId: "s-1", projectName: "행사", cachedSession: nil)
        ).state
        sState = sessionReducer.reduce(state: sState, intent: .updateComposer(exactDraft)).state
        sState = sessionReducer.reduce(state: sState, intent: .updateAttachments([attachment])).state
        sState = sessionReducer.reduce(state: sState, intent: .attachMaterial(material)).state

        let sSend = sessionReducer.reduce(state: sState, intent: .sendMessage)
        guard case .postMessageWithMaterial(_, let sentSessionText, let sToken, _, let sentAtts, let sentRef)? = sSend.effects.first else {
            return XCTFail("Expected postMessageWithMaterial effect")
        }
        XCTAssertEqual(sentSessionText, exactDraft)
        XCTAssertEqual(sentAtts, [attachment])
        XCTAssertEqual(sentRef, material.ref)

        let sFailed = sessionReducer.reduce(
            state: sSend.state,
            intent: .sendFailed(
                sessionId: "s-1",
                message: MaterialSendRefusalKind.requestMismatch.userFacingMessageKo,
                sendToken: sToken,
                refusal: .requestMismatch
            )
        ).state
        XCTAssertEqual(sFailed.composerText, exactDraft)
        XCTAssertEqual(sFailed.attachments, [attachment])
        XCTAssertEqual(sFailed.attachedMaterial, material)
        XCTAssertEqual(sFailed.materialSendRefusal, .requestMismatch)

        let sRetry = sessionReducer.reduce(state: sFailed, intent: .sendMessage)
        guard case .postMessageWithMaterial(_, _, let sToken2, _, _, _)? = sRetry.effects.first else {
            return XCTFail("Expected retry postMessageWithMaterial effect")
        }
        let sSucceeded = sessionReducer.reduce(
            state: sRetry.state,
            intent: .messageSent(sessionId: "s-1", sentText: exactDraft, sendToken: sToken2)
        ).state
        XCTAssertEqual(sSucceeded.composerText, "")
        XCTAssertTrue(sSucceeded.attachments.isEmpty)
        XCTAssertNil(sSucceeded.attachedMaterial)
        XCTAssertNil(sSucceeded.materialSendRefusal)

        let botsReducer = BotsReducer()
        var bState = botsReducer.reduce(
            state: BotsState(),
            intent: .updateBotDraft(botId: "bot-1", draft: ComposerDraftSnapshot(text: exactDraft, attachments: [attachment]))
        ).state
        bState = botsReducer.reduce(state: bState, intent: .attachMaterial(botId: "bot-1", material: material)).state
        let bSend = botsReducer.reduce(
            state: bState,
            intent: .sendPrompt(botId: "bot-1", prompt: exactDraft, attachments: [attachment])
        )
        guard case .dispatchPromptWithMaterial("bot-1", let bPrompt, _, _, let bAtts, _, let bRef)? = bSend.effects.first else {
            return XCTFail("Expected dispatchPromptWithMaterial effect")
        }
        XCTAssertEqual(bPrompt, exactDraft)
        XCTAssertEqual(bAtts, [attachment])
        XCTAssertEqual(bRef, material.ref)

        let bFailed = botsReducer.reduce(
            state: bSend.state,
            intent: .promptFailed(
                botId: "bot-1",
                message: MaterialSendRefusalKind.unavailable.userFacingMessageKo,
                refusal: .unavailable
            )
        ).state
        XCTAssertEqual(bFailed.draftsByBotId["bot-1"]?.text, exactDraft)
        XCTAssertEqual(bFailed.draftsByBotId["bot-1"]?.attachments, [attachment])
        XCTAssertEqual(bFailed.attachedMaterialByBotId["bot-1"], material)
        XCTAssertEqual(bFailed.materialRefusalByBotId["bot-1"], .unavailable)

        let bRetry = botsReducer.reduce(
            state: bFailed,
            intent: .sendPrompt(botId: "bot-1", prompt: exactDraft, attachments: [attachment])
        ).state
        let bAccepted = botsReducer.reduce(
            state: bRetry,
            intent: .promptAccepted(botId: "bot-1", result: BotChatSendResult(conversationId: "conv-1", linkedRunId: "run-1"))
        ).state
        XCTAssertNil(bAccepted.attachedMaterialByBotId["bot-1"])
        XCTAssertNil(bAccepted.materialRefusalByBotId["bot-1"])
        XCTAssertNil(bAccepted.draftsByBotId["bot-1"])

        let roomReducer = RoomDetailReducer()
        let activeRoom = RoomSummary(
            id: "room-1",
            name: "행사 준비방",
            mode: "directed",
            state: "idle",
            memberCount: 1,
            maxHops: 4,
            members: ["bot-1"]
        )
        var rState = roomReducer.reduce(state: RoomDetailState(), intent: .open(roomId: "room-1")).state
        rState = roomReducer.reduce(state: rState, intent: .loaded(activeRoom)).state
        rState = roomReducer.reduce(state: rState, intent: .updateComposer(exactDraft)).state
        rState = roomReducer.reduce(state: rState, intent: .updateAttachments([attachment])).state
        rState = roomReducer.reduce(state: rState, intent: .attachMaterial(material)).state

        let rSend = roomReducer.reduce(state: rState, intent: .sendMessage(now: Date()))
        guard case .postMessageWithMaterial("room-1", let rContent, _, _, let rAtts, _, _, _, _, let rRef, _)? = rSend.effects.first else {
            return XCTFail("Expected room postMessageWithMaterial effect")
        }
        XCTAssertEqual(rContent, exactDraft)
        XCTAssertEqual(rAtts, [attachment])
        XCTAssertEqual(rRef, material.ref)

        let rFailed = roomReducer.reduce(
            state: rSend.state,
            intent: .sendFailed(
                MaterialSendRefusalKind.recipientMismatch.userFacingMessageKo,
                roomId: "room-1",
                code: "material_recipient_mismatch"
            )
        ).state
        XCTAssertEqual(rFailed.composerText, exactDraft)
        XCTAssertEqual(rFailed.attachments, [attachment])
        XCTAssertEqual(rFailed.attachedMaterial, material)
        XCTAssertEqual(rFailed.materialSendRefusal, .recipientMismatch)

        let rRetry = roomReducer.reduce(state: rFailed, intent: .sendMessage(now: Date())).state
        let rSucceeded = roomReducer.reduce(state: rRetry, intent: .messageSent(activeRoom, roomId: "room-1")).state
        XCTAssertNil(rSucceeded.attachedMaterial)
        XCTAssertNil(rSucceeded.materialSendRefusal)
    }

    func testCandidateConfirmationPreservesLaterMaterialAndRefusalAcrossRetry() {
        let reducer = OrchestratorReducer()
        let candidate = HomeProjectCandidate(projectId: "proj-1", projectName: "Alpha", targetEpoch: "10")
        let draft = sampleMaterialDraft(projectId: "proj-2")
        let state = OrchestratorState(
            projectRequestState: .ambiguous(
                bindingId: "bind", reason: "multiple_matches", content: "original",
                candidates: [candidate], confirmingProjectId: nil, error: nil
            ),
            composerText: "next", attachedMaterial: draft, materialSendRefusal: .recipientMismatch
        )
        let stale = HomeProjectCandidate(projectId: "proj-1", projectName: "Alpha", targetEpoch: "9")
        XCTAssertTrue(reducer.reduce(state: state, intent: .confirmProjectCandidate(stale)).effects.isEmpty)
        let confirm = reducer.reduce(state: state, intent: .confirmProjectCandidate(candidate))
        XCTAssertEqual(confirm.effects, [
            .confirmHomeProjectRequest(
                bindingId: "bind", input: .init(content: "original", targetProjectId: "proj-1", targetEpoch: "10"),
                chosenProjectName: "Alpha"
            )
        ])
        let failed = reducer.reduce(
            state: confirm.state, intent: .projectCandidateConfirmFailed(bindingId: "bind", message: "offline")
        )
        XCTAssertEqual(failed.state.materialSendRefusal, .recipientMismatch)
        let retry = reducer.reduce(state: failed.state, intent: .confirmProjectCandidate(candidate))
        let delivered = reducer.reduce(state: retry.state, intent: .projectCandidateConfirmed(
            .delivered(bindingId: "bind", homeMessageId: "msg", projectId: "proj-1", sessionId: "session"),
            chosenProjectName: "Alpha", bindingId: "bind"
        ))
        XCTAssertEqual(delivered.state.currentDraftSnapshot, state.currentDraftSnapshot)
        XCTAssertEqual(delivered.state.materialSendRefusal, .recipientMismatch)
    }

    func testChecklistSerializesSnapshotsPerBlockAndRefreshesAfterReconnect() {
        let reducer = BotsReducer()
        func toggle(_ item: String, block: String = "event") -> BotsIntent {
            .toggleResultChecklistItem(botId: "bot", blockId: block, itemId: item, checked: true, conversationId: nil)
        }
        let first = reducer.reduce(state: BotsState(), intent: toggle("venue"))
        XCTAssertTrue(reducer.reduce(state: first.state, intent: toggle("food")).effects.isEmpty)
        XCTAssertEqual(reducer.reduce(state: first.state, intent: toggle("food", block: "other")).effects, [
            .patchResultChecklistItem(botId: "bot", blockId: "other", itemId: "food", checked: true, conversationId: nil)
        ])
        let refresh = BotsIntent.loadResultChecklist(botId: "bot", blockId: "event")
        let reconnect = reducer.reduce(state: first.state, intent: refresh)
        XCTAssertTrue(reconnect.effects.isEmpty)
        let resync = reducer.reduce(state: reconnect.state, intent: refresh)
        let saved = BotResultChecklistSnapshot(
            botId: "bot", blockId: "event", conversationId: nil,
            items: [.init(itemId: "venue", checked: true, updatedAt: "2026-12-14T07:05:00Z")]
        )
        let reading = reducer.reduce(state: resync.state, intent: .resultChecklistLoaded(saved))
        XCTAssertEqual(reading.effects, [.fetchResultChecklist(botId: "bot", blockId: "event")])
        XCTAssertTrue(reducer.reduce(state: reading.state, intent: toggle("food")).effects.isEmpty)
        let failed = reducer.reduce(
            state: reading.state, intent: .resultChecklistFailed(botId: "bot", blockId: "event", message: "offline")
        )
        XCTAssertTrue(failed.effects.isEmpty)
        let key = BotResultChecklistSnapshot.storageKey(botId: "bot", blockId: "event")
        XCTAssertEqual(failed.state.resultChecklistsByKey[key], saved)
        XCTAssertEqual(failed.state.checklistErrorsByKey[key], "offline")
        XCTAssertEqual(reducer.reduce(state: failed.state, intent: toggle("food")).effects, [
            .patchResultChecklistItem(botId: "bot", blockId: "event", itemId: "food", checked: true, conversationId: nil)
        ])
    }

    func testChecklistRejectsSnapshotForAnotherBlock() async throws {
        let (repo, _) = try await makeRepository(scope: .standard)
        PhaseBMockURLProtocol.configure { request in
            let url = try XCTUnwrap(request.url)
            let json = #"{"botId":"bot","blockId":"other","items":[],"isRunDoneTruth":false,"createsApproval":false}"#
            return (try self.response(url), Data(json.utf8))
        }
        do {
            _ = try await repo.fetchBotResultChecklist(botId: "bot", blockId: "event")
            XCTFail("Expected mismatched checklist rejection")
        } catch let DomainError.serverRefused(code, _) {
            XCTAssertEqual(code, "invalid_checklist_contract")
        }
    }

    func testB2BotResultChecklistHydrateToggleNoLabelAndNoApprovalOrRunDoneTruth() async throws {
        let (repo, _) = try await makeRepository(scope: .standard)

        PhaseBMockURLProtocol.configure { request in
            let url = try XCTUnwrap(request.url)
            XCTAssertEqual(request.httpMethod, "GET")
            XCTAssertEqual(url.path, "/api/bots/bot-event/result-checklists/block-checklist-1")
            let json = #"""
            {
              "botId": "bot-event",
              "blockId": "block-checklist-1",
              "conversationId": "conv-event-1",
              "items": [
                {
                  "itemId": "item-venue",
                  "checked": true,
                  "updatedAt": "2026-12-14T07:05:00Z"
                }
              ],
              "isRunDoneTruth": false,
              "createsApproval": false
            }
            """#
            return (try self.response(url), Data(json.utf8))
        }

        let hydrated = try await repo.fetchBotResultChecklist(botId: "bot-event", blockId: "block-checklist-1")
        XCTAssertEqual(hydrated.botId, "bot-event")
        XCTAssertEqual(hydrated.blockId, "block-checklist-1")
        XCTAssertEqual(hydrated.conversationId, "conv-event-1")
        XCTAssertFalse(hydrated.isRunDoneTruth)
        XCTAssertFalse(hydrated.createsApproval)
        XCTAssertTrue(hydrated.isItemChecked("item-venue"))

        PhaseBMockURLProtocol.configure { request in
            let url = try XCTUnwrap(request.url)
            XCTAssertEqual(request.httpMethod, "PATCH")
            XCTAssertEqual(url.path, "/api/bots/bot-event/result-checklists/block-checklist-1/items/item-catering")
            XCTAssertFalse(url.path.contains("/genui/"))
            let body = try JSONSerialization.jsonObject(with: self.readBody(request)) as? [String: Any]
            XCTAssertEqual(body?["checked"] as? Bool, true)
            XCTAssertEqual(body?["conversationId"] as? String, "conv-event-1")
            XCTAssertNil(body?["label"])
            XCTAssertEqual(Set(body.map { Array($0.keys) } ?? []), ["checked", "conversationId"])
            let json = #"""
            {
              "botId": "bot-event",
              "blockId": "block-checklist-1",
              "conversationId": "conv-event-1",
              "items": [
                {
                  "itemId": "item-venue",
                  "checked": true,
                  "updatedAt": "2026-12-14T07:05:00Z"
                },
                {
                  "itemId": "item-catering",
                  "checked": true,
                  "updatedAt": "2026-12-14T07:06:00Z"
                }
              ],
              "isRunDoneTruth": false,
              "createsApproval": false
            }
            """#
            return (try self.response(url), Data(json.utf8))
        }

        let toggled = try await repo.toggleBotResultChecklistItem(
            botId: "bot-event",
            blockId: "block-checklist-1",
            itemId: "item-catering",
            checked: true,
            conversationId: "conv-event-1"
        )
        XCTAssertFalse(toggled.isRunDoneTruth)
        XCTAssertFalse(toggled.createsApproval)
        XCTAssertTrue(toggled.isItemChecked("item-catering"))

        PhaseBMockURLProtocol.configure { request in
            let url = try XCTUnwrap(request.url)
            let json = #"{"error":{"code":"checklist_approval_block_conflict","message":"Approval block cannot hold checklist"}}"#
            return (try self.response(url, 409), Data(json.utf8))
        }
        do {
            _ = try await repo.toggleBotResultChecklistItem(
                botId: "bot-event",
                blockId: "block-approval-1",
                itemId: "item-1",
                checked: true,
                conversationId: "conv-event-1"
            )
            XCTFail("Expected 409 checklist_approval_block_conflict")
        } catch let DomainError.serverRefused(code, _) {
            XCTAssertEqual(code, "checklist_approval_block_conflict")
            XCTAssertEqual(BotResultChecklistRefusalKind.parse(code: code), .approvalBlockConflict)
        }

        let (readonlyRepo, _) = try await makeRepository(scope: .readonly)
        PhaseBMockURLProtocol.configure { request in
            XCTFail("Readonly PATCH checklist must fail closed before network call")
            let url = try XCTUnwrap(request.url)
            return (try self.response(url, 403), Data())
        }
        do {
            _ = try await readonlyRepo.toggleBotResultChecklistItem(
                botId: "bot-event",
                blockId: "block-checklist-1",
                itemId: "item-catering",
                checked: false,
                conversationId: "conv-event-1"
            )
            XCTFail("Expected 403 readonly_forbidden")
        } catch let DomainError.serverRefused(code, _) {
            XCTAssertEqual(code, "readonly_forbidden")
        }

        let botsReducer = BotsReducer()
        let toggleStep = botsReducer.reduce(
            state: BotsState(),
            intent: .toggleResultChecklistItem(
                botId: "bot-event",
                blockId: "block-checklist-1",
                itemId: "item-catering",
                checked: true,
                conversationId: "conv-event-1"
            )
        )
        XCTAssertEqual(
            toggleStep.effects,
            [
                .patchResultChecklistItem(
                    botId: "bot-event",
                    blockId: "block-checklist-1",
                    itemId: "item-catering",
                    checked: true,
                    conversationId: "conv-event-1"
                )
            ]
        )
        XCTAssertTrue(toggleStep.state.acceptedSubmissions.isEmpty)
        XCTAssertTrue(toggleStep.state.pendingSubmissions.isEmpty)

        let toggledState = botsReducer.reduce(
            state: toggleStep.state,
            intent: .resultChecklistLoaded(toggled)
        ).state
        let key = BotResultChecklistSnapshot.storageKey(botId: "bot-event", blockId: "block-checklist-1")
        XCTAssertEqual(toggledState.resultChecklistsByKey[key]?.isItemChecked("item-catering"), true)
        XCTAssertEqual(toggledState.resultChecklistsByKey[key]?.isRunDoneTruth, false)
        XCTAssertEqual(toggledState.resultChecklistsByKey[key]?.createsApproval, false)
        XCTAssertTrue(toggledState.acceptedSubmissions.isEmpty)

        let surface = A2UiSurface(
            surfaceId: "block-checklist-1",
            root: "root",
            components: [
                A2UiComponentNode(id: "root", component: "Card", child: "col"),
                A2UiComponentNode(id: "col", component: "Column", children: ["title", "row-1", "row-2"]),
                A2UiComponentNode(id: "title", component: "Text", props: ["text": .string("행사 준비 체크리스트")]),
                A2UiComponentNode(id: "row-1", component: "Row", children: ["cb-1", "lbl-1"]),
                A2UiComponentNode(id: "cb-1", component: "CheckBox", props: ["checked": .bool(true)]),
                A2UiComponentNode(id: "lbl-1", component: "Text", props: ["text": .string("장소 예약")]),
                A2UiComponentNode(id: "row-2", component: "Row", children: ["cb-2", "lbl-2"]),
                A2UiComponentNode(id: "cb-2", component: "CheckBox", props: ["checked": .bool(false)]),
                A2UiComponentNode(id: "lbl-2", component: "Text", props: ["text": .string("케이터링 확정")])
            ]
        )
        let validation = A2UiSurfaceValidator.validate(surface, agentName: "EventBot")
        if case .valid(let block) = validation {
            XCTAssertEqual(block.rawKind, GenUiAllowedKind.toggleGroup.rawValue)
            XCTAssertEqual(block.options.map(\.id), ["row-1", "row-2"])
            XCTAssertEqual(block.options.map(\.title), ["장소 예약", "케이터링 확정"])
            XCTAssertEqual(block.options.map(\.selected), [true, false])
        } else {
            XCTFail("Expected valid toggle_group block from A2UI surface")
        }
    }

    @MainActor
    func testEnvironmentIdChangeTriggersConnectionBoundaryResetAcrossAllPhaseBStores() {
        var tracker = ConnectionBoundaryTracker()
        XCTAssertTrue(tracker.observe(profileId: "host-a", environmentId: "env-1", requiresRepair: false))
        XCTAssertFalse(tracker.observe(profileId: "host-a", environmentId: "env-1", requiresRepair: false))
        XCTAssertTrue(tracker.observe(profileId: "host-a", environmentId: "env-2", requiresRepair: false))
        XCTAssertFalse(tracker.observe(profileId: "host-a", environmentId: "env-2", requiresRepair: false))

        let material = sampleMaterialDraft(projectId: "proj-1", kind: .document)
        let checklist = BotResultChecklistSnapshot(
            botId: "bot-1",
            blockId: "block-1",
            conversationId: "conv-1",
            items: [BotResultChecklistItemState(itemId: "item-1", checked: true, updatedAt: "2026-12-14T07:00:00Z")],
            isRunDoneTruth: false,
            createsApproval: false
        )

        let bots = BotsStore(
            initialState: BotsState(
                attachedMaterialByBotId: ["bot-1": material],
                resultChecklistsByKey: [BotResultChecklistSnapshot.storageKey(botId: "bot-1", blockId: "block-1"): checklist]
            ),
            reducer: BotsReducer()
        ) { _, _ in }
        let orchestrator = OrchestratorStore(
            initialState: OrchestratorState(
                selectedProjectId: "proj-1",
                composerText: "이전 환경 초안",
                attachedMaterial: material
            ),
            reducer: OrchestratorReducer()
        ) { _, _ in }
        let projects = ProjectsStore(
            initialState: ProjectsState(
                serverCapabilities: .allAvailable,
                materialsByProjectId: ["proj-1": []]
            ),
            reducer: ProjectsReducer()
        ) { _, _ in }
        let projectSession = ProjectSessionStore(
            initialState: ProjectSessionState(
                sessionId: "s-1",
                composerText: "세션 초안",
                attachedMaterial: material
            ),
            reducer: ProjectSessionReducer()
        ) { _, _ in }
        let roomDetail = RoomDetailStore(
            initialState: RoomDetailState(
                roomId: "r-1",
                composerText: "방 초안",
                attachedMaterial: material
            ),
            reducer: RoomDetailReducer()
        ) { _, _ in }
        let healthStudio = HealthStudioStore(initialState: HealthStudioState(), reducer: HealthStudioReducer()) { _, _ in }
        let accountFailover = AccountFailoverStore(initialState: AccountFailoverState(), reducer: AccountFailoverReducer()) { _, _ in }

        AppStores.resetStoresForConnectionBoundary(
            bots: bots,
            orchestrator: orchestrator,
            projects: projects,
            projectSession: projectSession,
            roomDetail: roomDetail,
            healthStudio: healthStudio,
            accountFailover: accountFailover
        )

        XCTAssertTrue(bots.state.attachedMaterialByBotId.isEmpty)
        XCTAssertTrue(bots.state.resultChecklistsByKey.isEmpty)
        XCTAssertNil(orchestrator.state.attachedMaterial)
        XCTAssertEqual(orchestrator.state.composerText, "")
        XCTAssertEqual(projects.state.serverCapabilities, .unavailable)
        XCTAssertTrue(projects.state.materialsByProjectId.isEmpty)
        XCTAssertNil(projectSession.state.attachedMaterial)
        XCTAssertNil(roomDetail.state.attachedMaterial)
    }

    @MainActor
    func testPhaseBHomeAndMaterialViewsConstructCleanly() {
        let material = sampleMaterialDraft(projectId: "proj-1", kind: .document)
        let bar = AttachedMaterialBar(
            material: material,
            refusal: .versionMismatch,
            onRefreshMaterial: {},
            onSwitchTarget: {},
            onUnlink: {}
        )
        let topChrome = HomeTopChrome(
            title: "AgentFlow",
            pillState: .resolve(isConnected: true, pendingConfirmations: 0),
            hasAttentionDot: false,
            estopActive: false,
            onOpenDrawer: {},
            onTapPill: {}
        )
        let checklistBlock = GenUiBlock(
            id: "chk-1",
            rawKind: GenUiAllowedKind.toggleGroup.rawValue,
            agentName: "EventBot",
            title: "행사 체크리스트",
            options: [GenUiOption(id: "i-1", title: "장소 예약", subtitle: "", selected: false)],
            plainTextFallback: "행사 체크리스트"
        )
        let checklistFrame = GenUiFrameView(
            block: checklistBlock,
            checklistCheckedOverrides: ["i-1": true],
            checklistSupported: true,
            checklistReadonly: false,
            onToggleChecklistItem: { _, _ in }
        )

        XCTAssertNotNil(bar.body)
        XCTAssertNotNil(topChrome.body)
        XCTAssertNotNil(checklistFrame.body)
    }

    func testB3HomeGeneralSendForwardsMaterialRefAndPreservesExactWhitespaceOnFailure() async throws {
        let material = sampleMaterialDraft(projectId: "proj-1", kind: .document)
        let attachment = sampleAttachment(id: "att-gen-1", name: "draft.txt")
        let exactDraft = "  홈 일반 초안 공백 유지  \n둘째 줄  "

        let orch = OrchestratorReducer()
        var state = OrchestratorState()
        state = orch.reduce(state: state, intent: .updateComposer(exactDraft)).state
        state = orch.reduce(state: state, intent: .updateAttachments([attachment])).state
        state = orch.reduce(state: state, intent: .attachMaterial(material)).state
        XCTAssertNil(state.selectedProjectId)

        let submitted = orch.reduce(state: state, intent: .submitPrompt)
        XCTAssertEqual(
            submitted.effects,
            [
                .sendPrompt(
                    text: exactDraft,
                    attachments: [attachment],
                    model: nil,
                    sendToken: 1,
                    materialRef: material.ref
                )
            ]
        )

        let failed = orch.reduce(
            state: submitted.state,
            intent: .sendFailed(
                message: MaterialSendRefusalKind.recipientMismatch.userFacingMessageKo,
                sentText: exactDraft,
                sendToken: 1,
                refusal: .recipientMismatch
            )
        ).state
        XCTAssertEqual(failed.composerText, exactDraft)
        XCTAssertEqual(failed.attachments, [attachment])
        XCTAssertEqual(failed.attachedMaterial, material)
        XCTAssertEqual(failed.materialSendRefusal, .recipientMismatch)

        let retry = orch.reduce(state: failed, intent: .submitPrompt)
        let accepted = orch.reduce(
            state: retry.state,
            intent: .promptAccepted(sessionId: "orch-1", status: "running", sentText: exactDraft, sendToken: 2)
        ).state
        XCTAssertNil(accepted.attachedMaterial)
        XCTAssertNil(accepted.materialSendRefusal)

        let plainState = orch.reduce(state: OrchestratorState(), intent: .updateComposer(exactDraft)).state
        let plainSubmit = orch.reduce(state: plainState, intent: .submitPrompt)
        let plainFailed = orch.reduce(
            state: plainSubmit.state,
            intent: .sendFailed(message: "전송 실패", sentText: "홈 일반 초안 공백 유지\n둘째 줄", sendToken: 1)
        ).state
        XCTAssertEqual(plainFailed.composerText, exactDraft)

        let (repo, _) = try await makeRepository(scope: .standard)
        PhaseBMockURLProtocol.configure { request in
            let url = try XCTUnwrap(request.url)
            if request.httpMethod == "GET" && url.path == "/api/orchestration/orchestrator" {
                let json = #"{"session":{"id":"orch-1","projectId":"","title":"홈 대화","status":"idle","role":"orchestrator"}}"#
                return (try self.response(url), Data(json.utf8))
            }
            XCTAssertEqual(request.httpMethod, "POST")
            XCTAssertEqual(url.path, "/api/sessions/orch-1/messages")
            let body = try JSONSerialization.jsonObject(with: self.readBody(request)) as? [String: Any]
            let inputObj = try XCTUnwrap(body?["input"] as? [String: Any])
            XCTAssertEqual(inputObj["text"] as? String, exactDraft)
            let mat = try XCTUnwrap(body?["materialRef"] as? [String: Any])
            XCTAssertEqual(mat["id"] as? String, material.ref.id)
            XCTAssertEqual(mat["projectId"] as? String, material.ref.projectId)
            let errJson = #"{"error":{"code":"material_recipient_mismatch","message":"orchestrator session has no project"}}"#
            return (try self.response(url, 409), Data(errJson.utf8))
        }
        do {
            _ = try await repo.sendOrchestratorPrompt(
                exactDraft,
                model: nil,
                attachments: [attachment],
                materialRef: material.ref
            )
            XCTFail("Expected 409 material_recipient_mismatch from POST /api/sessions/orch-1/messages")
        } catch let error as DomainError {
            XCTAssertEqual(MaterialSendRefusalKind.parse(error: error), .recipientMismatch)
        }
        XCTAssertEqual(
            PhaseBMockURLProtocol.recordedRequests().map { "\($0.httpMethod ?? "") \($0.url?.path ?? "")" },
            ["GET /api/orchestration/orchestrator", "POST /api/sessions/orch-1/messages"]
        )

        let (readonlyRepo, _) = try await makeRepository(scope: .readonly)
        PhaseBMockURLProtocol.configure { request in
            XCTFail("Readonly orchestrator send with materialRef must fail closed before network call")
            let url = try XCTUnwrap(request.url)
            return (try self.response(url, 403), Data())
        }
        do {
            _ = try await readonlyRepo.sendOrchestratorPrompt(
                exactDraft,
                model: nil,
                attachments: [],
                materialRef: material.ref
            )
            XCTFail("Expected readonly_forbidden")
        } catch let DomainError.serverRefused(code, _) {
            XCTAssertEqual(code, "readonly_forbidden")
            XCTAssertEqual(MaterialSendRefusalKind.parse(code: code), .readonlyForbidden)
        }
        XCTAssertTrue(PhaseBMockURLProtocol.recordedRequests().isEmpty)
    }

    func testB3BotChatReadonlyWithMaterialRefThrowsReadonlyForbiddenAndParsesMobileForbidden() async throws {
        XCTAssertEqual(MaterialSendRefusalKind.parse(code: "mobile_forbidden"), .readonlyForbidden)

        let (readonlyRepo, _) = try await makeRepository(scope: .readonly)
        let ref = sampleMaterialRef(projectId: "proj-1", kind: .document)
        PhaseBMockURLProtocol.configure { request in
            XCTFail("Readonly bot chat send with materialRef must fail closed before network call")
            let url = try XCTUnwrap(request.url)
            return (try self.response(url, 403), Data())
        }

        do {
            _ = try await readonlyRepo.sendBotChatMessage(
                botId: "bot-1",
                prompt: "  자료 확인  ",
                conversationId: "conv-1",
                model: nil,
                attachments: [],
                deepDrill: nil,
                materialRef: ref
            )
            XCTFail("Expected readonly_forbidden on mobile:readonly bot chat send with materialRef")
        } catch let error as DomainError {
            guard case .serverRefused(let code, _) = error else {
                return XCTFail("Expected DomainError.serverRefused")
            }
            XCTAssertEqual(code, "readonly_forbidden")
            XCTAssertEqual(MaterialSendRefusalKind.parse(error: error), .readonlyForbidden)
        }
        XCTAssertTrue(PhaseBMockURLProtocol.recordedRequests().isEmpty)
    }
}
