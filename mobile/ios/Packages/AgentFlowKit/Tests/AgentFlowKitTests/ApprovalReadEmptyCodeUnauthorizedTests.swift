@testable import AgentFlowData
import AgentFlowDomain
import Foundation
import XCTest

private struct ApprovalReadEmptyCodeBody: Decodable, Sendable {
    let ok: Bool
}

private final class ApprovalReadEmptyCodeURLProtocol: URLProtocol, @unchecked Sendable {
    private static let lock = NSLock()
    nonisolated(unsafe) private static var status = 200
    nonisolated(unsafe) private static var body = Data()

    static func respond(status: Int, body: String) {
        lock.lock()
        self.status = status
        self.body = Data(body.utf8)
        lock.unlock()
    }

    override class func canInit(with request: URLRequest) -> Bool { true }
    override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }

    override func startLoading() {
        Self.lock.lock()
        let status = Self.status
        let body = Self.body
        Self.lock.unlock()
        guard let url = request.url,
              let response = HTTPURLResponse(
                  url: url,
                  statusCode: status,
                  httpVersion: "HTTP/1.1",
                  headerFields: ["Content-Type": "application/json"]
              ) else {
            client?.urlProtocol(self, didFailWithError: URLError(.badURL))
            return
        }
        client?.urlProtocol(self, didReceive: response, cacheStoragePolicy: .notAllowed)
        client?.urlProtocol(self, didLoad: body)
        client?.urlProtocolDidFinishLoading(self)
    }

    override func stopLoading() {}
}

final class ApprovalReadEmptyCodeUnauthorizedTests: XCTestCase {
    private func makeClient() -> AgentFlowAPIClient {
        let config = URLSessionConfiguration.ephemeral
        config.protocolClasses = [ApprovalReadEmptyCodeURLProtocol.self]
        return AgentFlowAPIClient(session: URLSession(configuration: config))
    }

    private func readError(status: Int, body: String, classifyApprovalRead: Bool) async throws -> DomainError? {
        ApprovalReadEmptyCodeURLProtocol.respond(status: status, body: body)
        let baseURL = try XCTUnwrap(URL(string: "https://host-a.tail.ts.net"))
        do {
            let _: ApprovalReadEmptyCodeBody = try await makeClient().get(
                baseURL: baseURL,
                path: "/api/v1/approvals",
                bearerToken: "tok_host_a",
                classifyApprovalRead: classifyApprovalRead
            )
            return nil
        } catch let error as DomainError {
            return error
        }
    }

    func testApprovalRead401WithEmptyCodeIsSessionUnauthorized() async throws {
        let error = try await readError(
            status: 401,
            body: #"{"error":{"code":"","message":"expired"}}"#,
            classifyApprovalRead: true
        )
        XCTAssertEqual(error, .unauthorized)
    }

    func testApprovalRead401WithMissingCodeIsSessionUnauthorized() async throws {
        let error = try await readError(
            status: 401,
            body: #"{"error":{"message":"expired"}}"#,
            classifyApprovalRead: true
        )
        XCTAssertEqual(error, .unauthorized)
    }

    func testApprovalRead401WithSessionCodeIsSessionUnauthorized() async throws {
        let error = try await readError(
            status: 401,
            body: #"{"error":{"code":"sign_in_required","message":"expired"}}"#,
            classifyApprovalRead: true
        )
        XCTAssertEqual(error, .unauthorized)
    }

    func testApprovalRead401WithNamedAccessCodeKeepsNamedRefusal() async throws {
        let error = try await readError(
            status: 401,
            body: #"{"error":{"code":"mobile_scope_denied","message":"scope"}}"#,
            classifyApprovalRead: true
        )
        XCTAssertEqual(error, .serverRefused(code: "mobile_scope_denied", message: "scope"))
    }

    func testApprovalRead401WithUnknownNamedCodeMapsToHttpStatusRefusal() async throws {
        let error = try await readError(
            status: 401,
            body: #"{"error":{"code":"device_revoked","message":"revoked"}}"#,
            classifyApprovalRead: true
        )
        XCTAssertEqual(error, .serverRefused(code: "http_401", message: "revoked"))
    }

    func testApprovalRead403WithEmptyCodeMapsToHttpStatusRefusal() async throws {
        let error = try await readError(
            status: 403,
            body: #"{"error":{"code":"","message":"denied"}}"#,
            classifyApprovalRead: true
        )
        XCTAssertEqual(error, .serverRefused(code: "http_403", message: "denied"))
    }

    func testNonApprovalRead401WithEmptyCodeKeepsExistingRefusal() async throws {
        let error = try await readError(
            status: 401,
            body: #"{"error":{"code":"","message":"expired"}}"#,
            classifyApprovalRead: false
        )
        XCTAssertEqual(error, .serverRefused(code: "", message: "expired"))
    }
}
