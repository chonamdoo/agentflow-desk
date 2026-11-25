import AgentFlowDomain
import Foundation

public struct ApiErrorEnvelope: Codable, Sendable {
    public struct Detail: Codable, Sendable {
        public let code: String?
        public let message: String?
    }
    public let error: Detail?
}

public final class AgentFlowAPIClient: Sendable {
    private let session: URLSession
    private let decoder: JSONDecoder
    private let encoder: JSONEncoder

    public init(session: URLSession = .shared) {
        self.session = session
        let decoder = JSONDecoder()
        decoder.dateDecodingStrategy = .iso8601
        self.decoder = decoder
        let encoder = JSONEncoder()
        encoder.dateEncodingStrategy = .iso8601
        self.encoder = encoder
    }

    public func get<Response: Decodable & Sendable>(
        baseURL: URL,
        path: String,
        queryItems: [URLQueryItem] = [],
        bearerToken: String? = nil
    ) async throws -> Response {
        let request = try buildRequest(
            baseURL: baseURL,
            path: path,
            method: "GET",
            queryItems: queryItems,
            bearerToken: bearerToken,
            bodyData: nil
        )
        return try await execute(request)
    }

    public func post<Body: Encodable & Sendable, Response: Decodable & Sendable>(
        baseURL: URL,
        path: String,
        body: Body,
        bearerToken: String? = nil
    ) async throws -> Response {
        let data = try encoder.encode(body)
        let request = try buildRequest(
            baseURL: baseURL,
            path: path,
            method: "POST",
            queryItems: [],
            bearerToken: bearerToken,
            bodyData: data
        )
        return try await execute(request)
    }

    private func buildRequest(
        baseURL: URL,
        path: String,
        method: String,
        queryItems: [URLQueryItem],
        bearerToken: String?,
        bodyData: Data?
    ) throws -> URLRequest {
        guard var components = URLComponents(url: baseURL, resolvingAgainstBaseURL: true),
              let host = components.host,
              !host.isEmpty else {
            throw DomainError.invalidInput("Invalid base URL")
        }
        let scheme = (components.scheme ?? "").lowercased()
        let transport = TailscaleAddressClassifier.classify(host: host)
        if transport == .external {
            throw DomainError.invalidInput("External hosts are not permitted.")
        }
        if let bearerToken, !bearerToken.isEmpty, transport != .loopback, scheme != "https" {
            throw DomainError.invalidInput("HTTPS is required for authenticated remote requests.")
        }
        components.percentEncodedPath = path.hasPrefix("/") ? path : "/\(path)"
        if !queryItems.isEmpty {
            components.queryItems = queryItems
        }
        guard let url = components.url else {
            throw DomainError.invalidInput("Unable to build request URL")
        }
        var request = URLRequest(url: url)
        request.httpMethod = method
        request.timeoutInterval = 20
        request.setValue("application/json", forHTTPHeaderField: "Accept")
        if let bearerToken, !bearerToken.isEmpty {
            request.setValue("Bearer \(bearerToken)", forHTTPHeaderField: "Authorization")
        }
        if let bodyData {
            request.setValue("application/json", forHTTPHeaderField: "Content-Type")
            request.httpBody = bodyData
        }
        return request
    }

    private func execute<Response: Decodable & Sendable>(_ request: URLRequest) async throws -> Response {
        let data: Data
        let response: URLResponse
        do {
            (data, response) = try await session.data(for: request)
        } catch {
            throw DomainError.networkFailure(error.localizedDescription)
        }

        guard let http = response as? HTTPURLResponse else {
            throw DomainError.networkFailure("Invalid HTTP response")
        }

        if http.statusCode == 401 {
            throw DomainError.unauthorized
        }

        guard (200..<300).contains(http.statusCode) else {
            if let envelope = try? decoder.decode(ApiErrorEnvelope.self, from: data),
               let detail = envelope.error {
                throw DomainError.serverRefused(
                    code: detail.code ?? "http_\(http.statusCode)",
                    message: detail.message ?? "Server returned status \(http.statusCode)"
                )
            }
            throw DomainError.networkFailure("HTTP \(http.statusCode)")
        }

        do {
            return try decoder.decode(Response.self, from: data)
        } catch {
            throw DomainError.networkFailure("Failed to decode response: \(error.localizedDescription)")
        }
    }
}
