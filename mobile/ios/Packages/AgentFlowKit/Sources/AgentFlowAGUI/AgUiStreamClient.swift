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

/// Streams ephemeral progress and terminal events (`agent.turn.progress`, `bot.chat.progress`,
/// `agent.turn.completed`, `bot.chat.message`) from Desk `/ws` for a bot live view.
public protocol DeskProgressStreamingClient: Sendable {
    func streamProgressEvents(botId: String, runId: String?) -> AsyncStream<AgUiEvent>
}

public final class URLSessionAgUiStreamClient: AgUiStreamingClient, Sendable {
    private let session: URLSession
    private let reconnectPolicy: AgUiReconnectPolicy
    private let maxFrameBytes: Int

    public static func makeStreamSessionConfiguration() -> URLSessionConfiguration {
        let config = URLSessionConfiguration.default
        config.timeoutIntervalForRequest = .infinity
        config.timeoutIntervalForResource = .infinity
        return config
    }

    public static func makeStreamSession() -> URLSession {
        URLSession(configuration: makeStreamSessionConfiguration())
    }

    public static func isFatalHTTPStatus(_ statusCode: Int) -> Bool {
        (400..<500).contains(statusCode) && statusCode != 429
    }

    public init(
        session: URLSession = URLSessionAgUiStreamClient.makeStreamSession(),
        reconnectPolicy: AgUiReconnectPolicy = AgUiReconnectPolicy(),
        maxFrameBytes: Int = SseLineParser.defaultMaxFrameBytes
    ) {
        self.session = session
        self.reconnectPolicy = reconnectPolicy
        self.maxFrameBytes = maxFrameBytes
    }

    public func stream(url: URL, bearerToken: String?) -> AsyncStream<AgUiStreamOutput> {
        let session = self.session
        let policy = self.reconnectPolicy
        let maxFrameBytes = self.maxFrameBytes
        return AsyncStream { continuation in
            let task = Task {
                var attempt = 0
                var terminatedWithFailure = false
                var lastEventId: String?
                while !Task.isCancelled {
                    continuation.yield(.status(attempt == 0 ? .connecting : .reconnecting(attempt: attempt)))
                    do {
                        var request = URLRequest(url: url)
                        request.httpMethod = "GET"
                        request.timeoutInterval = .infinity
                        request.setValue("text/event-stream", forHTTPHeaderField: "Accept")
                        request.setValue("no-cache", forHTTPHeaderField: "Cache-Control")
                        if let lastEventId, !lastEventId.isEmpty {
                            request.setValue(lastEventId, forHTTPHeaderField: "Last-Event-ID")
                        }
                        if let bearerToken, !bearerToken.isEmpty {
                            request.setValue("Bearer \(bearerToken)", forHTTPHeaderField: "Authorization")
                        }

                        let (bytes, response) = try await session.bytes(for: request)
                        guard let http = response as? HTTPURLResponse else {
                            throw URLError(.badServerResponse, userInfo: [
                                NSLocalizedDescriptionKey: "AG-UI stream returned invalid HTTP response"
                            ])
                        }
                        if Self.isFatalHTTPStatus(http.statusCode) {
                            terminatedWithFailure = true
                            continuation.yield(.status(.failed("AG-UI stream returned HTTP \(http.statusCode)")))
                            break
                        }
                        guard (200..<300).contains(http.statusCode) else {
                            throw URLError(.badServerResponse, userInfo: [
                                NSLocalizedDescriptionKey: "AG-UI stream returned HTTP \(http.statusCode)"
                            ])
                        }

                        attempt = 0
                        continuation.yield(.status(.connected))

                        var parser = SseLineParser(maxFrameBytes: maxFrameBytes)
                        for try await byte in bytes {
                            if Task.isCancelled { break }
                            if let frame = try parser.feed(byte: byte) {
                                if let frameId = frame.id, !frameId.isEmpty {
                                    lastEventId = frameId
                                }
                                if let event = try? SseLineParser.decodeAgUiEvent(from: frame) {
                                    continuation.yield(.event(event))
                                }
                            }
                        }

                        if let trailing = try parser.finish() {
                            if let frameId = trailing.id, !frameId.isEmpty {
                                lastEventId = frameId
                            }
                            if let event = try? SseLineParser.decodeAgUiEvent(from: trailing) {
                                continuation.yield(.event(event))
                            }
                        }

                        if Task.isCancelled { break }
                        attempt += 1
                        if attempt > policy.maxAttempts {
                            terminatedWithFailure = true
                            continuation.yield(.status(.failed("Stream closed after retries")))
                            break
                        }
                        let delay = policy.delaySeconds(forAttempt: attempt)
                        try await Task.sleep(nanoseconds: UInt64(delay * 1_000_000_000))
                    } catch is CancellationError {
                        break
                    } catch let parserError as SseParserError {
                        terminatedWithFailure = true
                        continuation.yield(.status(.failed(parserError.localizedDescription)))
                        break
                    } catch {
                        attempt += 1
                        if attempt > policy.maxAttempts {
                            terminatedWithFailure = true
                            continuation.yield(.status(.failed(error.localizedDescription)))
                            break
                        }
                        let delay = policy.delaySeconds(forAttempt: attempt)
                        try? await Task.sleep(nanoseconds: UInt64(delay * 1_000_000_000))
                    }
                }
                if !terminatedWithFailure {
                    continuation.yield(.status(.disconnected))
                }
                continuation.finish()
            }

            continuation.onTermination = { _ in
                task.cancel()
            }
        }
    }
}
