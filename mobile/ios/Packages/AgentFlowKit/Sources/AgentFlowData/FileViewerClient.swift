import AgentFlowDomain
import Foundation

public final class LiveFileViewerClient: FileViewerDataSource, Sendable {
    private let apiClient: AgentFlowAPIClient
    private let profileStore: RemoteProfileStore
    private let decoder: JSONDecoder

    private static let passthroughStatuses: Set<Int> = [400, 401, 403, 404, 409, 412, 413, 415, 416]

    public init(
        apiClient: AgentFlowAPIClient,
        profileStore: RemoteProfileStore,
        decoder: JSONDecoder = JSONDecoder()
    ) {
        self.apiClient = apiClient
        self.profileStore = profileStore
        self.decoder = decoder
    }

    public static func routePath(projectId: String, endpoint: String) throws -> String {
        guard let encodedProject = RemoteHostProfile.encodePathSegment(projectId) else {
            throw FileViewerError(kind: .invalidRequest, code: "invalid_project", message: "프로젝트 경로가 올바르지 않아요")
        }
        return "/api/projects/\(encodedProject)/files/\(endpoint)"
    }

    public func fetchMeta(projectId: String, path: String) async throws -> FileMetaResponse {
        try await profileStore.executeIsolated { context in
            let route = try Self.routePath(projectId: projectId, endpoint: "meta")
            let (data, response) = try await apiClient.getData(
                baseURL: context.profile.baseURL,
                path: route,
                queryItems: [URLQueryItem(name: "path", value: path)],
                bearerToken: context.token,
                accept: "application/json",
                cachePolicy: .reloadIgnoringLocalAndRemoteCacheData,
                passthroughStatuses: Self.passthroughStatuses
            )
            try throwIfErrorStatus(data: data, response: response)
            do {
                return try decoder.decode(FileMetaResponse.self, from: data)
            } catch {
                throw FileViewerError(kind: .network(error.localizedDescription), message: "파일 정보를 해석하지 못했어요")
            }
        }
    }

    public func fetchPreview(projectId: String, path: String) async throws -> FileViewerPreviewPayload {
        try await profileStore.executeIsolated { context in
            let route = try Self.routePath(projectId: projectId, endpoint: "preview")
            let (data, response) = try await apiClient.getData(
                baseURL: context.profile.baseURL,
                path: route,
                queryItems: [URLQueryItem(name: "path", value: path)],
                bearerToken: context.token,
                accept: "text/html, image/svg+xml, text/plain",
                cachePolicy: .reloadIgnoringLocalAndRemoteCacheData,
                passthroughStatuses: Self.passthroughStatuses
            )
            try throwIfErrorStatus(data: data, response: response)
            guard let body = String(data: data, encoding: .utf8) else {
                throw FileViewerError(kind: .unsupported, message: "미리보기 인코딩을 해석하지 못했어요")
            }
            return FileViewerPreviewPayload(
                body: body,
                etag: FileViewerTextPolicy.normalizedEtag(response.value(forHTTPHeaderField: "ETag")),
                contentType: response.value(forHTTPHeaderField: "Content-Type")
            )
        }
    }

    public func fetchRaw(
        projectId: String,
        path: String,
        expectedEtag: String? = nil,
        byteRange: String? = nil
    ) async throws -> FileViewerRawPayload {
        try await profileStore.executeIsolated { context in
            let route = try Self.routePath(projectId: projectId, endpoint: "raw")
            var headers: [String: String] = [:]
            if let expectedEtag = FileViewerTextPolicy.normalizedEtag(expectedEtag) {
                headers["If-Match"] = expectedEtag
            }
            if let byteRange, !byteRange.isEmpty {
                headers["Range"] = byteRange
            }
            let (data, response) = try await apiClient.getData(
                baseURL: context.profile.baseURL,
                path: route,
                queryItems: [URLQueryItem(name: "path", value: path)],
                bearerToken: context.token,
                accept: "*/*",
                additionalHeaders: headers,
                cachePolicy: .reloadIgnoringLocalAndRemoteCacheData,
                passthroughStatuses: Self.passthroughStatuses
            )
            try throwIfErrorStatus(data: data, response: response)
            let actualEtag = FileViewerTextPolicy.normalizedEtag(response.value(forHTTPHeaderField: "ETag"))
            if let expectedEtag, !FileViewerTextPolicy.etagsMatch(expectedEtag, actualEtag) {
                throw FileViewerError(
                    kind: .changed,
                    code: "preview_changed",
                    message: "파일이 바뀌었어요. 다시 열어 주세요"
                )
            }
            let contentLength = response.value(forHTTPHeaderField: "Content-Length").flatMap(UInt64.init)
            return FileViewerRawPayload(
                data: data,
                etag: actualEtag,
                contentType: response.value(forHTTPHeaderField: "Content-Type"),
                contentLength: contentLength
            )
        }
    }

    public func headRaw(projectId: String, path: String) async throws -> FileViewerRawPayload {
        try await profileStore.executeIsolated { context in
            let route = try Self.routePath(projectId: projectId, endpoint: "raw")
            let (data, response) = try await apiClient.getData(
                baseURL: context.profile.baseURL,
                path: route,
                queryItems: [URLQueryItem(name: "path", value: path)],
                bearerToken: context.token,
                accept: "*/*",
                method: "HEAD",
                cachePolicy: .reloadIgnoringLocalAndRemoteCacheData,
                passthroughStatuses: Self.passthroughStatuses
            )
            try throwIfErrorStatus(data: data, response: response)
            let contentLength = response.value(forHTTPHeaderField: "Content-Length").flatMap(UInt64.init)
            return FileViewerRawPayload(
                data: Data(),
                etag: FileViewerTextPolicy.normalizedEtag(response.value(forHTTPHeaderField: "ETag")),
                contentType: response.value(forHTTPHeaderField: "Content-Type"),
                contentLength: contentLength
            )
        }
    }

    public func fetchGallery(projectId: String, dir: String) async throws -> GalleryResponse {
        try await profileStore.executeIsolated { context in
            let route = try Self.routePath(projectId: projectId, endpoint: "gallery")
            let queryItems = dir.isEmpty ? [] : [URLQueryItem(name: "dir", value: dir)]
            let (data, response) = try await apiClient.getData(
                baseURL: context.profile.baseURL,
                path: route,
                queryItems: queryItems,
                bearerToken: context.token,
                accept: "application/json",
                cachePolicy: .reloadIgnoringLocalAndRemoteCacheData,
                passthroughStatuses: Self.passthroughStatuses
            )
            try throwIfErrorStatus(data: data, response: response)
            do {
                return try decoder.decode(GalleryResponse.self, from: data)
            } catch {
                throw FileViewerError(kind: .network(error.localizedDescription), message: "파일 목록을 해석하지 못했어요")
            }
        }
    }

    private func throwIfErrorStatus(data: Data, response: HTTPURLResponse) throws {
        guard !(200..<300).contains(response.statusCode) else {
            return
        }
        let envelope = try? decoder.decode(ApiErrorEnvelope.self, from: data)
        throw FileViewerError.fromHTTPStatus(
            response.statusCode,
            code: envelope?.error?.code,
            message: envelope?.error?.message
        )
    }
}
