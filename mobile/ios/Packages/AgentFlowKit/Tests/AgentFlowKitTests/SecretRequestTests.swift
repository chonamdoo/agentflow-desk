#if os(macOS)
@testable import AgentFlowData
@testable import AgentFlowDomain
@testable import AgentFlowFeatures
import SwiftUI
import XCTest

private actor SecretRequestStub: SecretRequestRepository {
    private(set) var answers: [SecretRequestAnswer] = []
    private var listed: [SecretRequest]
    private var listFailure: DomainError?
    private var answerFailure: DomainError?
    private var isHeld = false
    private var waiter: CheckedContinuation<Void, Never>?

    init(_ listed: [SecretRequest]) {
        self.listed = listed
    }

    func set(listed: [SecretRequest]? = nil, listFailure: DomainError? = nil, answerFailure: DomainError? = nil) {
        if let listed { self.listed = listed }
        self.listFailure = listFailure
        self.answerFailure = answerFailure
    }

    func hold() { isHeld = true }

    func release() {
        isHeld = false
        waiter?.resume()
        waiter = nil
    }

    func fetchSecretRequests(sessionId: String) throws -> [SecretRequest] {
        if let listFailure { throw listFailure }
        return listed.filter { $0.sessionId == sessionId }
    }

    func answerSecretRequest(sessionId: String, requestId: String, answer: SecretRequestAnswer) async throws -> SecretRequestStatus {
        answers.append(answer)
        if isHeld { await withCheckedContinuation { waiter = $0 } }
        if let answerFailure { throw answerFailure }
        let status: SecretRequestStatus = if case .decline = answer { .declined } else { .saved }
        if let index = listed.firstIndex(where: { $0.id == requestId }) { listed[index].status = status }
        return status
    }
}

@MainActor
final class SecretRequestTests: XCTestCase {
    private let plaintext = "ios-plaintext-never-leak-7f3a"

    private func request(
        _ id: String = "sr-1",
        session: String = "s1",
        status: SecretRequestStatus = .pending,
        label: String = "스토어 배포 키를 넣어 주세요",
        fields: [SecretRequestField]? = nil
    ) -> SecretRequest {
        SecretRequest(
            id: id, sessionId: session, turnId: "t1", label: label,
            reason: "5% 배포를 실행하려면 스토어 계정의 API 키가 필요해요.",
            url: URL(string: "https://store.example.com/settings/api-keys"),
            fields: fields ?? [
                SecretRequestField(name: "key", label: "API 키", placeholder: "발급받은 키", isSecret: true, isOptional: false),
                SecretRequestField(name: "mail", label: "결과를 받을 이메일", isSecret: false, isOptional: true)
            ],
            status: status
        )
    }

    private func context(
        _ sessionId: String = "s1", isReadOnly: Bool = false, isArchived: Bool = false,
        isClosed: Bool = false, blockedReason: String? = nil
    ) -> SecretRequestContext {
        SecretRequestContext(
            sessionId: sessionId, authContextKey: "desk", isReadOnly: isReadOnly,
            isArchived: isArchived, isClosed: isClosed, blockedReason: blockedReason
        )
    }

    private func typedModel(
        _ stub: SecretRequestStub, screenCapture: @escaping @MainActor () -> Bool = { false }
    ) async throws -> (SecretRequestModel, SecretRequest) {
        let model = SecretRequestModel(screenCapture: screenCapture)
        model.open(context(), repository: stub)
        model.refresh()
        await waitForScreen("비밀 값 요청") { !model.state.requests.isEmpty }
        let request = try XCTUnwrap(model.state.requests.first)
        model.setValue(plaintext, request.id, "key")
        XCTAssertTrue(model.holdsPlaintext)
        return (model, request)
    }

    func testClientReadsServerShapeAndSendsOnlyTypedValues() async throws {
        let desk = try await ScreenActionDesk()
        let client = LiveSecretRequestClient(api: desk.api, profileStore: desk.profiles, boundHost: desk.profile)
        func item(_ id: String, template: String = "af.secret.request", url: String = "https://example.com/tokens") -> String {
            #"{"requestId":"\#(id)","sessionId":"s1","projectId":"p1","turnId":"t1","clientRequestId":null,"label":"API Key","reason":"why","url":"\#(url)","placeholder":null,"delivery":"secretRef","fields":[{"name":"id","label":"ID","secret":false,"optional":true},{"name":"key","label":"Key","placeholder":"sk-","secret":true,"optional":false}],"status":"timed_out","surfaceId":"x","templateId":"\#(template)","card":[],"closeReason":null,"expiresAtMs":1,"createdAt":"2026-12-28T01:02:03.123456789+00:00","updatedAt":"2026-12-28T01:02:03Z","answeredAt":null}"#
        }
        desk.server.reply(
            "GET /api/sessions/s1/secret-requests",
            #"{"sessionId":"s1","secretRequests":[\#(item("sr-1")),\#(item("sr-2", template: "model.made")),\#(item("sr-3", url: "http://example.com"))]}"#
        )
        let listed = try await client.fetchSecretRequests(sessionId: "s1")
        XCTAssertEqual(listed.map(\.id), ["sr-1", "sr-3"])
        XCTAssertEqual(listed.map(\.url?.absoluteString), ["https://example.com/tokens", nil])
        XCTAssertEqual(listed[0].status, .timedOut)
        XCTAssertNotNil(listed[0].createdAt)
        XCTAssertEqual(listed[0].fields, [
            SecretRequestField(name: "id", label: "ID", isSecret: false, isOptional: true),
            SecretRequestField(name: "key", label: "Key", placeholder: "sk-", isSecret: true, isOptional: false)
        ])

        let route = "POST /api/sessions/s1/secret-requests/sr-1/answer"
        desk.server.reply(route, #"{"status":"saved","answeredAt":"2026-12-28T01:02:03Z"}"#)
        let values = SecretRequestValues(["key": plaintext])
        _ = try await client.answerSecretRequest(sessionId: "s1", requestId: "sr-1", answer: .save(values))
        _ = try await client.answerSecretRequest(sessionId: "s1", requestId: "sr-1", answer: .decline)
        let bodies = try desk.server.requests(route).map { try JSONSerialization.jsonObject(with: Data($0.body.utf8)) as? NSDictionary }
        XCTAssertEqual(bodies, [
            ["answer": ["type": "save", "values": ["key": plaintext]]],
            ["answer": ["type": "decline"]]
        ])
        XCTAssertFalse("\(values) \(String(reflecting: SecretRequestAnswer.save(values)))".contains(plaintext))
    }

    func testSocketEventReachesTheOpenSessionOnly() {
        func events(_ session: String, status: String) -> [DeskSessionEvent] {
            var cursor = DeskRealtimeFrameParser.SessionCursor()
            let frame = #"{"type":"session.secret_request.updated","seq":7,"payload":{"sessionId":"\#(session)","requestId":"sr-1","status":"\#(status)","updatedAt":"2026-12-28T01:02:03Z"}}"#
            return DeskRealtimeFrameParser.parseSessionEvents(from: Data(frame.utf8), sessionId: "s1", cursor: &cursor)
        }
        XCTAssertEqual(
            events("s1", status: "timed_out"),
            [.secretRequestUpdated(SecretRequestUpdate(sessionId: "s1", requestId: "sr-1", status: .timedOut))]
        )
        XCTAssertTrue(events("s2", status: "saved").isEmpty)
        XCTAssertTrue(events("s1", status: "unknown").isEmpty)
    }

    func testSettledRequestIsNotReopenedByALateList() {
        let reducer = SecretRequestReducer()
        var state = reducer.reduce(state: SecretRequestState(), intent: .open(sessionId: "s1", deviceLock: nil)).state
        state = reducer.reduce(state: state, intent: .loaded([request()], generation: state.generation)).state
        let updated = reducer.reduce(
            state: state, intent: .updated(SecretRequestUpdate(sessionId: "s1", requestId: "sr-1", status: .cancelled))
        )
        XCTAssertEqual(updated.effects, [.fetch(sessionId: "s1", generation: updated.state.generation)])
        let stale = reducer.reduce(state: updated.state, intent: .loaded([request()], generation: state.generation)).state
        let late = reducer.reduce(state: updated.state, intent: .loaded([request()], generation: updated.state.generation)).state
        XCTAssertEqual(stale.requests.map(\.status), [.cancelled])
        XCTAssertEqual(late.requests.map(\.status), [.cancelled])
    }

    func testPlaintextIsGoneAfterEveryWayOut() async throws {
        let archived = context(isArchived: true), deleted = context(isClosed: true)
        let exits: [(String, @MainActor (SecretRequestModel, SecretRequest, SecretRequestContext) -> Void)] = [
            ("저장", { model, request, _ in model.save(request) }),
            ("거절", { model, request, _ in model.decline(request) }),
            ("다른 대화", { model, _, other in model.open(other, repository: nil) }),
            ("보관", { model, _, _ in model.open(archived, repository: nil) }),
            ("삭제", { model, _, _ in model.open(deleted, repository: nil) }),
            ("화면을 떠남", { model, _, _ in model.discardPlaintext() }),
            ("다른 곳에서 끝남", { model, request, _ in
                model.receive(.secretRequestUpdated(SecretRequestUpdate(sessionId: "s1", requestId: request.id, status: .timedOut)))
            })
        ]
        for (name, leave) in exits {
            let stub = SecretRequestStub([request()])
            await stub.hold()
            let (model, request) = try await typedModel(stub)
            leave(model, request, context("s2"))
            XCTAssertFalse(model.holdsPlaintext, name)
            XCTAssertEqual(model.value(request.id, "key"), "", name)
            await stub.release()
        }
    }

    func testScreenIsClearedWhenTheConversationDisappears() async throws {
        let stub = SecretRequestStub([request()])
        let model = SecretRequestModel(screenCapture: { false })
        let context = context()
        func page(isShown: Bool) -> some View {
            Group {
                if isShown {
                    Color.clear.modifier(SecretRequestLifecycle(model: model, context: context, refreshToken: 0, repository: stub))
                }
            }
            .environment(\.scenePhase, .active)
        }
        let host = NSHostingView(rootView: AnyView(page(isShown: true)))
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 390, height: 400), styleMask: [.titled], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentView = host
        defer { window.close() }
        await waitForScreen("요청을 불러옴") { !model.state.requests.isEmpty }
        model.setValue(plaintext, "sr-1", "key")
        XCTAssertTrue(model.holdsPlaintext)
        host.rootView = AnyView(page(isShown: false))
        await waitForScreen("값을 지움") { !model.holdsPlaintext }
    }

    func testScreenCaptureHidesFieldsAndStopsSavingUntilItEnds() async throws {
        var isCaptured = false
        let stub = SecretRequestStub([request()])
        let (model, request) = try await typedModel(stub, screenCapture: { isCaptured })
        model.toggleReveal(request.id, "key")
        let screen = HostedScreen(SecretRequestCard(request: request, model: model))
        defer { screen.close() }
        XCTAssertTrue(screen.isEnabled("secret-request-save"))
        XCTAssertNotNil(screen.element("secret-request-field-key"))

        isCaptured = true
        model.save(request)
        screen.settle()
        XCTAssertTrue(screen.shows("화면 녹화·공유 중에는 비밀 값을 입력할 수 없어요."))
        XCTAssertNil(screen.element("secret-request-field-key"))
        XCTAssertFalse(screen.texts().contains { $0.contains(plaintext) })
        XCTAssertFalse(screen.isEnabled("secret-request-save"))
        model.setValue("other", request.id, "key")
        let blocked = await stub.answers.count
        XCTAssertEqual(blocked, 0)

        isCaptured = false
        model.captureChanged()
        screen.settle()
        XCTAssertNotNil(screen.element("secret-request-field-key"))
        XCTAssertFalse(model.isRevealed(request.id, "key"))
        XCTAssertEqual(model.value(request.id, "key"), plaintext)
        XCTAssertTrue(screen.press("secret-request-save"))
        await waitForScreen("저장됨") { model.state.requests.first?.status == .saved }
        let sent = await stub.answers.count
        XCTAssertEqual(sent, 1)
    }

    func testEachStateShowsTheAgreedWordsAndOnlyPendingTakesInput() async throws {
        let outcomes: [(SecretRequestStatus, String)] = [
            (.saved, "보안 저장됨 · 원문 비공개"), (.declined, "거절됨"), (.cancelled, "요청 종료됨"), (.timedOut, "시간 초과")
        ]
        func screen(_ request: SecretRequest, _ context: SecretRequestContext, _ stub: SecretRequestStub) async -> HostedScreen {
            let model = SecretRequestModel(screenCapture: { false })
            model.open(self.context(), repository: stub)
            model.refresh()
            await waitForScreen("요청") { !model.state.requests.isEmpty }
            model.open(context, repository: stub)
            return HostedScreen(SecretRequestCard(request: model.state.requests[0], model: model))
        }
        for (status, words) in outcomes {
            let shown = await screen(request(), context(), SecretRequestStub([request(status: status)]))
            XCTAssertTrue(shown.shows(words), words)
            XCTAssertNil(shown.element("secret-request-save"), words)
            shown.close()
        }
        let locks: [(SecretRequestContext, SecretRequestLock)] = [
            (context(isReadOnly: true), .readOnly), (context(isArchived: true), .replayed)
        ]
        for (context, lock) in locks {
            let shown = await screen(request(), context, SecretRequestStub([request()]))
            XCTAssertTrue(shown.shows(lock.message), lock.message)
            XCTAssertNil(shown.element("secret-request-field-key"))
            XCTAssertNil(shown.element("secret-request-save"))
            shown.close()
        }
        let pending = await screen(request(), context(), SecretRequestStub([request()]))
        XCTAssertTrue(pending.shows("24시간 후 자동 만료 · 암호화 저장"))
        XCTAssertFalse(pending.isEnabled("secret-request-save"))
        XCTAssertTrue(pending.isEnabled("secret-request-decline"))
        pending.close()
        let offline = await screen(request(), context(blockedReason: "연결"), SecretRequestStub([request()]))
        XCTAssertFalse(offline.isEnabled("secret-request-save"))
        XCTAssertFalse(offline.isEnabled("secret-request-decline"))
        offline.close()
    }

    func testRefusalsBecomeKoreanWordsAndTheRightCard() async throws {
        func refused(_ code: String) -> DomainError { .serverRefused(code: code, message: "English server text") }
        let cases: [(DomainError, SecretRequestCardState)] = [
            (refused("owner_required"), .locked(.settingOff)),
            (refused("forbidden"), .locked(.notAllowed)),
            (refused("already_answered"), .ended(.alreadyAnswered)),
            (refused("agent_stopped"), .closed(.cancelled, .agentStopped)),
            (refused("expired"), .closed(.timedOut, .expired)),
            (refused("not_found"), .ended(.notFound)),
            (refused("invalid_value"), .input(.invalidValues)),
            (refused("store_failed"), .input(.notSaved)),
            (.transportFailure(.timedOut, "timeout"), .input(.unconfirmed))
        ]
        for (error, expected) in cases {
            let stub = SecretRequestStub([request()])
            let (model, request) = try await typedModel(stub)
            let lost: DomainError? = if case .locked = expected { error } else { nil }
            await stub.set(listFailure: lost, answerFailure: error)
            model.save(request)
            await waitForScreen("\(error)") { model.state.submittingId == nil }
            let current = try XCTUnwrap(model.state.requests.first)
            XCTAssertEqual(model.state.cardState(for: current), expected)
            XCTAssertFalse(model.holdsPlaintext)
        }
        XCTAssertEqual(SecretRequestFailure(refused("forbidden"), isReadOnly: true), .locked(.readOnly))
    }

    func testFieldsAndButtonsStayInsideNarrowPhones() async throws {
        let labels = ["스토어 API 키", "서명 키 비밀번호", "서명 키 별칭", "오류 보고 토큰", "결제 확인 키", "팀 ID", "알림 웹훅 주소", "키 관리 메모"]
        let fields = labels.enumerated().map {
            SecretRequestField(name: "m\($0.offset)", label: $0.element, isSecret: $0.offset % 3 != 2, isOptional: $0.offset > 5)
        }
        let long = request(label: "스토어 배포와 오류 보고, 결제 확인에 함께 쓸 비밀 값 여덟 개를 넣어 주세요", fields: fields)
        for width in [320, 390] as [CGFloat] {
            for scheme in [ColorScheme.light, .dark] {
                let model = SecretRequestModel(screenCapture: { false })
                model.open(context(), repository: SecretRequestStub([long]))
                model.refresh()
                await waitForScreen("요청") { !model.state.requests.isEmpty }
                let screen = HostedScreen(
                    SecretRequestCard(request: long, model: model).padding(.horizontal, 16), colorScheme: scheme, width: width
                )
                defer { screen.close() }
                let card = try XCTUnwrap(screen.frame("secret-request-sr-1"))
                XCTAssertLessThanOrEqual(card.width, width - 32)
                let save = try XCTUnwrap(screen.frame("secret-request-save"))
                let decline = try XCTUnwrap(screen.frame("secret-request-decline"))
                XCTAssertGreaterThanOrEqual(save.height, 44)
                XCTAssertGreaterThanOrEqual(decline.height, 44)
                XCTAssertEqual(save.width, decline.width, accuracy: 1)
                XCTAssertGreaterThanOrEqual(save.minY - decline.maxY, 8)
                var above: NSRect?
                for field in fields {
                    let frame = try XCTUnwrap(screen.frame("secret-request-field-\(field.name)"))
                    XCTAssertTrue(card.insetBy(dx: 8, dy: 8).contains(frame), "\(width) \(field.name)")
                    if let above { XCTAssertGreaterThan(above.minY, frame.maxY) }
                    if let eye = screen.frame("secret-request-reveal-\(field.name)") {
                        XCTAssertTrue(card.contains(eye))
                        XCTAssertLessThanOrEqual(frame.maxX, eye.minX + 1)
                    }
                    above = frame
                }
            }
        }
    }

    func testModelMadeCardsStillCannotAskForSecrets() {
        for name in ["password", "api_key", "secret", "access token"] {
            XCTAssertTrue(A2UiSurfaceValidator.asksSecret(name), name)
        }
    }
}
#endif
