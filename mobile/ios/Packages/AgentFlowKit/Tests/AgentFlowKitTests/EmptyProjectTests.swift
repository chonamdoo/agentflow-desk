import AgentFlowDomain
import Foundation
import SwiftUI
import XCTest
@testable import AgentFlowData
@testable import AgentFlowFeatures

#if os(macOS)
import AppKit
#endif

private final class EmptyProjectURLProtocol: URLProtocol, @unchecked Sendable {
    struct Sent: Sendable {
        let method: String?
        let path: String?
        let body: Data
    }

    private static let lock = NSLock()
    nonisolated(unsafe) private static var reply: Result<(Int, String), URLError> = .failure(URLError(.badURL))
    nonisolated(unsafe) private static var sent: [Sent] = []

    static func configure(_ next: Result<(Int, String), URLError>) {
        lock.withLock {
            reply = next
            sent = []
        }
    }

    static func requests() -> [Sent] {
        lock.withLock { sent }
    }

    override class func canInit(with request: URLRequest) -> Bool { true }
    override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }
    override func stopLoading() {}

    override func startLoading() {
        let received = Sent(method: request.httpMethod, path: request.url?.path, body: Self.body(of: request))
        let next = Self.lock.withLock {
            Self.sent.append(received)
            return Self.reply
        }
        switch next {
        case .failure(let error):
            client?.urlProtocol(self, didFailWithError: error)
        case .success(let (status, text)):
            guard let url = request.url,
                  let response = HTTPURLResponse(url: url, statusCode: status, httpVersion: nil, headerFields: ["Content-Type": "application/json"]) else {
                client?.urlProtocol(self, didFailWithError: URLError(.badServerResponse))
                return
            }
            client?.urlProtocol(self, didReceive: response, cacheStoragePolicy: .notAllowed)
            client?.urlProtocol(self, didLoad: Data(text.utf8))
            client?.urlProtocolDidFinishLoading(self)
        }
    }

    private static func body(of request: URLRequest) -> Data {
        if let body = request.httpBody { return body }
        guard let stream = request.httpBodyStream else { return Data() }
        stream.open()
        defer { stream.close() }
        var data = Data()
        var buffer = [UInt8](repeating: 0, count: 1024)
        while true {
            let count = stream.read(&buffer, maxLength: buffer.count)
            guard count > 0 else { return data }
            data.append(buffer, count: count)
        }
    }
}

private actor EmptyProjectSends {
    private(set) var names: [String] = []

    func record(_ name: String) {
        names.append(name)
    }
}

@MainActor
private final class OpenedProjects {
    var ids: [String] = []
}

final class EmptyProjectTests: XCTestCase {
    private let made = #"{"code":0,"stdout":"","stderr":"","timedOut":false,"registration":{"project":{"id":"p9","path":"/data/projects/봄"}}}"#

    private func makeProfile(_ scope: MobileScope = .standard) throws -> RemoteHostProfile {
        let url = try XCTUnwrap(URL(string: "https://desk.tail.ts.net"))
        return RemoteHostProfile(id: url.absoluteString, label: "Desk", baseURL: url, scope: scope)
    }

    private func makeWorkspace(_ scope: MobileScope = .standard) async throws -> WorkspaceClient {
        let config = URLSessionConfiguration.ephemeral
        config.protocolClasses = [EmptyProjectURLProtocol.self]
        let api = AgentFlowAPIClient(session: URLSession(configuration: config))
        let profiles = RemoteProfileStore(tokenStore: InMemoryTokenStore(), apiClient: api)
        let host = try makeProfile(scope)
        try await profiles.saveProfile(host, bearerToken: "cds_test_token")
        _ = try await profiles.selectProfile(id: host.id)
        return LiveAgentFlowRepository(apiClient: api, profileStore: profiles, signer: StubSigner()).workspace(for: host)
    }

    @MainActor
    private func makeConnection(_ scope: MobileScope = .standard) throws -> ConnectionStore {
        let host = try makeProfile(scope)
        return ConnectionStore(
            initialState: ConnectionState(profiles: [host], activeProfileId: host.id), reducer: ConnectionReducer()
        ) { _, _ in }
    }

    func testOnlyTheNameIsSentAndTheRegisteredIdComesBack() async throws {
        let client = try await makeWorkspace()
        EmptyProjectURLProtocol.configure(.success((200, made)))
        let outcome = try await client.createEmptyProject(name: "봄 모집")
        XCTAssertEqual(outcome, .created(id: "p9"))
        let sent = EmptyProjectURLProtocol.requests()
        XCTAssertEqual(sent.map(\.method), ["POST"])
        XCTAssertEqual(sent.map(\.path), ["/api/projects/empty"])
        let body = try XCTUnwrap(JSONSerialization.jsonObject(with: XCTUnwrap(sent.first).body) as? [String: String])
        XCTAssertEqual(body, ["name": "봄 모집"])
    }

    func testOkStatusIsNotSuccessUnlessTheProjectWasRegistered() {
        func outcome(_ body: String, _ status: Int = 200) -> EmptyProjectOutcome {
            EmptyProjectReply.outcome(status: status, data: Data(body.utf8))
        }
        XCTAssertEqual(outcome(#"{"code":2,"stderr":"af: refused\n","timedOut":false}"#), .refused("af: refused"))
        XCTAssertEqual(
            outcome(#"{"code":1,"stderr":"","timedOut":false,"registration":{"project":{"id":"p"}}}"#),
            .refused("컴퓨터가 요청을 받지 않았어요. 컴퓨터의 AgentFlow Desk를 확인해 주세요.")
        )
        XCTAssertEqual(outcome(#"{"code":0,"stderr":"af: no receipt","timedOut":false}"#), .unconfirmed("af: no receipt"))
        XCTAssertEqual(outcome(#"{"code":0,"stderr":"","registration":{"project":{"id":" "}}}"#), .unconfirmed(nil))
        XCTAssertEqual(outcome(#"{"code":null,"stderr":"","timedOut":false}"#), .unconfirmed(nil))
        XCTAssertEqual(
            outcome(#"{"code":0,"stderr":"","timedOut":true,"registration":{"project":{"id":"p"}}}"#), .unconfirmed(nil)
        )
        XCTAssertEqual(outcome(#"{"code":null,"stderr":"","timedOut":true}"#, 504), .unconfirmed(nil))
        XCTAssertEqual(outcome("<html>", 502), .unconfirmed(nil))
        XCTAssertEqual(outcome(#"{"error":{"code":"internal","message":"등록하지 못했어요."}}"#, 500), .unconfirmed("등록하지 못했어요."))
    }

    func testEveryRefusalShowsAReason() async throws {
        let client = try await makeWorkspace()
        let cases: [(Int, String, String, String)] = [
            (400, "invalid_project_name", "이름을 다시 정해 주세요.", "이름을 다시 정해 주세요."),
            (400, "project_folder_unavailable", "", "컴퓨터의 이 자리에 폴더를 만들 수 없어요."),
            (403, "project_add_restricted", "restricted", "이 휴대폰은 정해진 프로젝트만 쓸 수 있어요. 새 프로젝트는 컴퓨터에서 추가해 주세요."),
            (403, "forbidden", "This endpoint is not permitted.", "이 휴대폰에는 프로젝트를 만들 권한이 없어요. 보기 전용으로 연결했다면 컴퓨터에서 권한을 바꿔 다시 연결해 주세요."),
            (409, "project_folder_exists", "이미 있어요: /p/a", "이미 있어요: /p/a"),
            (502, "git_init_failed", "", "Git으로 새 프로젝트를 준비하지 못했어요."),
            (503, "git_not_found", "", "컴퓨터에 Git이 없어요. Git을 설치한 뒤 다시 시도해 주세요."),
            (409, "never_seen_before", "처음 보는 까닭", "처음 보는 까닭")
        ]
        for (status, code, message, expected) in cases {
            EmptyProjectURLProtocol.configure(.success((status, #"{"error":{"code":"\#(code)","message":"\#(message)"}}"#)))
            let outcome = try await client.createEmptyProject(name: "a")
            XCTAssertEqual(outcome, .refused(expected), code)
            XCTAssertEqual(EmptyProjectURLProtocol.requests().count, 1, code)
        }
    }

    func testALostReplyIsUnconfirmedAndNeverSentAgain() async throws {
        let client = try await makeWorkspace()
        for code in [URLError.Code.timedOut, .networkConnectionLost] {
            EmptyProjectURLProtocol.configure(.failure(URLError(code)))
            let outcome = try await client.createEmptyProject(name: "a")
            XCTAssertEqual(outcome, .unconfirmed(nil))
            XCTAssertEqual(EmptyProjectURLProtocol.requests().count, 1)
        }
    }

    func testAReadOnlyPhoneIsToldWhyWithoutSending() async throws {
        let client = try await makeWorkspace(.readonly)
        EmptyProjectURLProtocol.configure(.success((200, made)))
        let outcome = try await client.createEmptyProject(name: "a")
        guard case .refused(let reason) = outcome else { return XCTFail("\(outcome)") }
        XCTAssertTrue(reason.contains("권한"), reason)
        XCTAssertTrue(EmptyProjectURLProtocol.requests().isEmpty)
    }

    @MainActor
    func testPressingTwiceSendsOnceAndOpensTheNewProject() async throws {
        let connection = try makeConnection()
        let sends = EmptyProjectSends()
        let creation = EmptyProjectCreation()
        let opened = OpenedProjects()
        let send: @Sendable (String) async throws -> EmptyProjectOutcome = { name in
            await sends.record(name)
            return .created(id: "p9")
        }
        creation.edit("   ")
        XCTAssertFalse(creation.canCreate)
        XCTAssertNil(creation.create(connection, send: send) { opened.ids.append($0) })
        creation.edit(" 봄 모집 ")
        let first = creation.create(connection, send: send) { opened.ids.append($0) }
        XCTAssertTrue(creation.busy)
        XCTAssertNil(creation.create(connection, send: send) { opened.ids.append($0) })
        await first?.value
        let names = await sends.names
        XCTAssertEqual(names, ["봄 모집"])
        XCTAssertEqual(opened.ids, ["p9"])
        XCTAssertFalse(creation.busy)
    }

    @MainActor
    func testARefusalKeepsTheNameAndALostReplyWaitsForTheList() async throws {
        let connection = try makeConnection()
        let creation = EmptyProjectCreation()
        creation.edit("a/b")
        await creation.create(connection, send: { _ in .refused("이름을 다시 정해 주세요.") }) { _ in XCTFail("opened") }?.value
        XCTAssertEqual(creation.name, "a/b")
        XCTAssertEqual(creation.notice, .refused("이름을 다시 정해 주세요."))
        XCTAssertTrue(creation.canCreate)
        creation.edit("a")
        XCTAssertNil(creation.notice)

        await creation.create(connection, send: { _ in .unconfirmed(nil) }) { _ in XCTFail("opened") }?.value
        XCTAssertEqual(creation.name, "a")
        XCTAssertEqual(creation.notice, .unconfirmed(nil))
        XCTAssertFalse(creation.canCreate)
        XCTAssertNil(creation.create(connection, send: { _ in .created(id: "p") }) { _ in XCTFail("opened") })
    }

    @MainActor
    func testAPhoneThatCannotAddSeesTheReason() throws {
        XCTAssertNil(try makeConnection().state.addProjectBlockedReason)
        let readonly = try makeConnection(.readonly)
        XCTAssertEqual(readonly.state.addProjectBlockedReason?.contains("보기 전용"), true)
        let creation = EmptyProjectCreation()
        creation.edit("a")
        XCTAssertNil(creation.create(readonly, send: { _ in .created(id: "p") }) { _ in XCTFail("opened") })
        XCTAssertEqual(ConnectionState().addProjectBlockedReason?.contains("연결"), true)
        XCTAssertEqual(AddProjectMethod.allCases.map(\.rawValue), ["컴퓨터의 폴더", "빈 프로젝트"])
    }

    #if os(macOS)
    @MainActor
    func testALongReasonIsShownWholeOnANarrowPhone() async throws {
        let connection = try makeConnection()
        func height(_ outcome: EmptyProjectOutcome) async -> CGFloat {
            let creation = EmptyProjectCreation()
            creation.edit("봄 모집")
            await creation.create(connection, send: { _ in outcome }) { _ in }?.value
            let form = VStack {
                AddProjectMethodSection(method: .constant(.blank), busy: false, blockedReason: nil)
                EmptyProjectSection(creation: creation, submit: {}, checkList: { _ in })
            }
            return NSHostingView(rootView: form.frame(width: 328)).fittingSize.height
        }
        let short = "까닭"
        let long = String(repeating: "아주 긴 까닭을 그대로 보여 줘요. ", count: 12)
        let refused = await (height(.refused(short)), height(.refused(long)))
        XCTAssertGreaterThan(refused.1, refused.0 + 40)
        let unconfirmed = await (height(.unconfirmed(short)), height(.unconfirmed(long)))
        XCTAssertGreaterThan(unconfirmed.1, unconfirmed.0 + 40)
    }
    #endif
}
