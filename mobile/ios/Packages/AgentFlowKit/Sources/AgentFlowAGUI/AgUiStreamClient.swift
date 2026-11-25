import Foundation

public struct AgUiReconnectPolicy: Sendable, Equatable {
    public let initialDelaySeconds: Double
    public let maxDelaySeconds: Double
    public let multiplier: Double
    public let maxAttempts: Int

    public init(
        initialDelaySeconds: Double = 0.75,
        maxDelaySeconds: Double = 20.0,
        multiplier: Double = 2.0,
        maxAttempts: Int = 6
    ) {
        self.initialDelaySeconds = initialDelaySeconds
        self.maxDelaySeconds = maxDelaySeconds
        self.multiplier = multiplier
        self.maxAttempts = maxAttempts
    }

    public func delaySeconds(forAttempt attempt: Int) -> Double {
        let exponent = max(0, attempt - 1)
        let scaled = initialDelaySeconds * pow(multiplier, Double(exponent))
        return min(maxDelaySeconds, scaled)
    }
}

public enum AgUiStreamOutput: Sendable, Equatable {
    case status(AgUiStreamConnectionStatus)
    case event(AgUiEvent)
}

public protocol AgUiStreamingClient: Sendable {
    func stream(url: URL, bearerToken: String?) -> AsyncStream<AgUiStreamOutput>
}

public final class URLSessionAgUiStreamClient: AgUiStreamingClient, Sendable {
    private let session: URLSession
    private let reconnectPolicy: AgUiReconnectPolicy

    public init(
        session: URLSession = .shared,
        reconnectPolicy: AgUiReconnectPolicy = AgUiReconnectPolicy()
    ) {
        self.session = session
        self.reconnectPolicy = reconnectPolicy
    }

    public func stream(url: URL, bearerToken: String?) -> AsyncStream<AgUiStreamOutput> {
        let session = self.session
        let policy = self.reconnectPolicy
        return AsyncStream { continuation in
            let task = Task {
                var attempt = 0
                while !Task.isCancelled {
                    continuation.yield(.status(attempt == 0 ? .connecting : .reconnecting(attempt: attempt)))
                    do {
                        var request = URLRequest(url: url)
                        request.httpMethod = "GET"
                        request.setValue("text/event-stream", forHTTPHeaderField: "Accept")
                        request.setValue("no-cache", forHTTPHeaderField: "Cache-Control")
                        if let bearerToken, !bearerToken.isEmpty {
                            request.setValue("Bearer \(bearerToken)", forHTTPHeaderField: "Authorization")
                        }

                        let (bytes, response) = try await session.bytes(for: request)
                        guard let http = response as? HTTPURLResponse,
                              (200..<300).contains(http.statusCode) else {
                            let statusCode = (response as? HTTPURLResponse)?.statusCode ?? -1
                            throw URLError(.badServerResponse, userInfo: [
                                NSLocalizedDescriptionKey: "AG-UI stream returned HTTP \(statusCode)"
                            ])
                        }

                        attempt = 0
                        continuation.yield(.status(.connected))

                        var parser = SseLineParser()
                        for try await line in bytes.lines {
                            if Task.isCancelled { break }
                            if let frame = parser.feed(line: line) {
                                if let event = try? SseLineParser.decodeAgUiEvent(from: frame) {
                                    continuation.yield(.event(event))
                                }
                            }
                        }

                        if let trailing = parser.finish(),
                           let event = try? SseLineParser.decodeAgUiEvent(from: trailing) {
                            continuation.yield(.event(event))
                        }

                        if Task.isCancelled { break }
                        attempt += 1
                        if attempt > policy.maxAttempts {
                            continuation.yield(.status(.failed("Stream closed after retries")))
                            break
                        }
                        let delay = policy.delaySeconds(forAttempt: attempt)
                        try await Task.sleep(nanoseconds: UInt64(delay * 1_000_000_000))
                    } catch is CancellationError {
                        break
                    } catch {
                        attempt += 1
                        if attempt > policy.maxAttempts {
                            continuation.yield(.status(.failed(error.localizedDescription)))
                            break
                        }
                        let delay = policy.delaySeconds(forAttempt: attempt)
                        try? await Task.sleep(nanoseconds: UInt64(delay * 1_000_000_000))
                    }
                }
                continuation.yield(.status(.disconnected))
                continuation.finish()
            }

            continuation.onTermination = { _ in
                task.cancel()
            }
        }
    }
}
