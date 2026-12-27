import Foundation

public struct AgUiReconnectPolicy: Sendable, Equatable {
    public let initialDelaySeconds: Double
    public let maxDelaySeconds: Double
    public let multiplier: Double
    public let maxAttempts: Int
    public let maxRetryAfterSeconds: Double
    public let minHealthyConnectionSeconds: Double
    public let maxRetryAfterAttempts: Int
    public let jitterRatio: Double

    public static let defaultJitterRatio: Double = 0.2

    public init(
        initialDelaySeconds: Double = 0.75,
        maxDelaySeconds: Double = 20.0,
        multiplier: Double = 2.0,
        maxAttempts: Int = 6,
        maxRetryAfterSeconds: Double = 120.0,
        minHealthyConnectionSeconds: Double = 5.0,
        maxRetryAfterAttempts: Int? = nil,
        jitterRatio: Double = AgUiReconnectPolicy.defaultJitterRatio
    ) {
        self.initialDelaySeconds = initialDelaySeconds
        self.maxDelaySeconds = maxDelaySeconds
        self.multiplier = multiplier
        self.maxAttempts = maxAttempts
        self.maxRetryAfterSeconds = max(0, maxRetryAfterSeconds)
        self.minHealthyConnectionSeconds = max(0, minHealthyConnectionSeconds)
        self.maxRetryAfterAttempts = max(1, maxRetryAfterAttempts ?? max(1, maxAttempts * 4))
        self.jitterRatio = max(0, min(1, jitterRatio))
    }

    public func delaySeconds(forAttempt attempt: Int) -> Double {
        let exponent = max(0, attempt - 1)
        let scaled = initialDelaySeconds * pow(multiplier, Double(exponent))
        return min(maxDelaySeconds, scaled)
    }

    public func jitteredDelaySeconds(
        forAttempt attempt: Int,
        randomUnit: () -> Double = { Double.random(in: 0.0...1.0) }
    ) -> Double {
        let base = delaySeconds(forAttempt: attempt)
        guard base > 0 else { return 0.0 }
        guard jitterRatio > 0 else { return base }
        let unit = max(0.0, min(1.0, randomUnit()))
        let factor = 1.0 + (unit * 2.0 - 1.0) * jitterRatio
        let upper = max(0.001, maxDelaySeconds)
        return min(upper, max(0.001, base * factor))
    }
}

public enum AgUiStreamOutput: Sendable, Equatable {
    case status(AgUiStreamConnectionStatus)
    case event(AgUiEvent)
    case unverifiedGenUi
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
    private let sleepHandler: @Sendable (Double) async throws -> Void
    private let nowProvider: @Sendable () -> Date
    private let randomUnit: @Sendable () -> Double

    public static let maxRetryAfterSeconds: Double = 120.0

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

    public static func parseRetryAfterSeconds(
        _ headerValue: String?,
        now: Date = Date(),
        maxSeconds: Double = maxRetryAfterSeconds
    ) -> Double? {
        guard let trimmed = headerValue?.trimmingCharacters(in: .whitespacesAndNewlines),
              !trimmed.isEmpty else {
            return nil
        }
        let upperBound = max(0, maxSeconds)
        if let seconds = Double(trimmed), seconds.isFinite {
            guard seconds >= 0 else { return nil }
            return min(upperBound, seconds)
        }
        let normalizedSpaces = trimmed.split(whereSeparator: \.isWhitespace).joined(separator: " ")
        let formats = [
            "EEE, dd MMM yyyy HH:mm:ss zzz",
            "EEEE, dd-MMM-yy HH:mm:ss zzz",
            "EEE MMM d HH:mm:ss yyyy"
        ]
        for format in formats {
            let formatter = DateFormatter()
            formatter.locale = Locale(identifier: "en_US_POSIX")
            formatter.timeZone = TimeZone(secondsFromGMT: 0)
            formatter.dateFormat = format
            if let date = formatter.date(from: normalizedSpaces) {
                let delta = max(0, date.timeIntervalSince(now))
                return min(upperBound, delta)
            }
        }
        return nil
    }

    public convenience init(
        session: URLSession = URLSessionAgUiStreamClient.makeStreamSession(),
        reconnectPolicy: AgUiReconnectPolicy = AgUiReconnectPolicy(),
        maxFrameBytes: Int = SseLineParser.defaultMaxFrameBytes
    ) {
        self.init(
            session: session,
            reconnectPolicy: reconnectPolicy,
            maxFrameBytes: maxFrameBytes,
            sleep: { delay in
                try await Task.sleep(nanoseconds: UInt64(max(0, delay) * 1_000_000_000))
            },
            now: Date.init
        )
    }

    internal init(
        session: URLSession,
        reconnectPolicy: AgUiReconnectPolicy = AgUiReconnectPolicy(),
        maxFrameBytes: Int = SseLineParser.defaultMaxFrameBytes,
        sleep: @escaping @Sendable (Double) async throws -> Void,
        now: @escaping @Sendable () -> Date = Date.init,
        randomUnit: @escaping @Sendable () -> Double = { Double.random(in: 0.0...1.0) }
    ) {
        self.session = session
        self.reconnectPolicy = reconnectPolicy
        self.maxFrameBytes = maxFrameBytes
        self.sleepHandler = sleep
        self.nowProvider = now
        self.randomUnit = randomUnit
    }

    private static func output(for frame: SseFrame) -> AgUiStreamOutput? {
        do {
            return .event(try SseLineParser.decodeAgUiEvent(from: frame))
        } catch is GenUiEnvelopeError {
            return .unverifiedGenUi
        } catch {
            return nil
        }
    }

    public func stream(url: URL, bearerToken: String?) -> AsyncStream<AgUiStreamOutput> {
        let session = self.session
        let policy = self.reconnectPolicy
        let maxFrameBytes = self.maxFrameBytes
        let sleepHandler = self.sleepHandler
        let nowProvider = self.nowProvider
        let randomUnit = self.randomUnit
        return AsyncStream { continuation in
            let task = Task {
                var attempt = 0
                var retryAfterAttempts = 0
                var hasStarted = false
                var terminatedWithFailure = false
                var lastEventId: String?
                while !Task.isCancelled {
                    continuation.yield(.status(hasStarted ? .reconnecting(attempt: max(1, attempt)) : .connecting))
                    hasStarted = true
                    var connectedAt: Date?
                    var receivedEventCount = 0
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
                        if http.statusCode == 429 || http.statusCode == 503,
                           let retryAfter = Self.parseRetryAfterSeconds(
                               http.value(forHTTPHeaderField: "Retry-After"),
                               now: nowProvider(),
                               maxSeconds: policy.maxRetryAfterSeconds
                           )
                        {
                            retryAfterAttempts += 1
                            if retryAfterAttempts > policy.maxRetryAfterAttempts {
                                terminatedWithFailure = true
                                continuation.yield(.status(.failed("AG-UI stream returned HTTP \(http.statusCode) after retries")))
                                break
                            }
                            let backoff = policy.jitteredDelaySeconds(
                                forAttempt: max(1, max(attempt + 1, retryAfterAttempts)),
                                randomUnit: randomUnit
                            )
                            let waitSeconds = min(policy.maxRetryAfterSeconds, max(retryAfter, backoff))
                            try await sleepHandler(waitSeconds)
                            continue
                        }
                        guard (200..<300).contains(http.statusCode) else {
                            throw URLError(.badServerResponse, userInfo: [
                                NSLocalizedDescriptionKey: "AG-UI stream returned HTTP \(http.statusCode)"
                            ])
                        }

                        connectedAt = nowProvider()
                        receivedEventCount = 0
                        continuation.yield(.status(.connected))

                        var parser = SseLineParser(maxFrameBytes: maxFrameBytes)
                        for try await byte in bytes {
                            if Task.isCancelled { break }
                            if let frame = try parser.feed(byte: byte) {
                                if let frameId = frame.id, !frameId.isEmpty {
                                    lastEventId = frameId
                                }
                                if let output = Self.output(for: frame) {
                                    if output != .unverifiedGenUi { receivedEventCount += 1 }
                                    continuation.yield(output)
                                }
                            }
                        }

                        if let trailing = try parser.finish() {
                            if let frameId = trailing.id, !frameId.isEmpty {
                                lastEventId = frameId
                            }
                            if let output = Self.output(for: trailing) {
                                if output != .unverifiedGenUi { receivedEventCount += 1 }
                                continuation.yield(output)
                            }
                        }

                        if Task.isCancelled { break }
                        if let connectedAt,
                           receivedEventCount > 0,
                           nowProvider().timeIntervalSince(connectedAt) >= policy.minHealthyConnectionSeconds
                        {
                            attempt = 0
                            retryAfterAttempts = 0
                        }
                        attempt += 1
                        if attempt > policy.maxAttempts {
                            terminatedWithFailure = true
                            continuation.yield(.status(.failed("Stream closed after retries")))
                            break
                        }
                        let delay = policy.jitteredDelaySeconds(forAttempt: attempt, randomUnit: randomUnit)
                        try await sleepHandler(delay)
                    } catch is CancellationError {
                        break
                    } catch let parserError as SseParserError {
                        terminatedWithFailure = true
                        continuation.yield(.status(.failed(parserError.localizedDescription)))
                        break
                    } catch {
                        if let connectedAt,
                           receivedEventCount > 0,
                           nowProvider().timeIntervalSince(connectedAt) >= policy.minHealthyConnectionSeconds
                        {
                            attempt = 0
                            retryAfterAttempts = 0
                        }
                        attempt += 1
                        if attempt > policy.maxAttempts {
                            terminatedWithFailure = true
                            continuation.yield(.status(.failed(error.localizedDescription)))
                            break
                        }
                        let delay = policy.jitteredDelaySeconds(forAttempt: attempt, randomUnit: randomUnit)
                        try? await sleepHandler(delay)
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
