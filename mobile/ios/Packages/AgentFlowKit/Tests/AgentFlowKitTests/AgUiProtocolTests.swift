import AgentFlowAGUI
import Foundation
import XCTest

final class AgUiProtocolTests: XCTestCase {
    func testSseLineParserHandlesCommentsMultiLineDataAndCRLF() throws {
        var parser = SseLineParser()
        XCTAssertNil(try parser.feed(line: ": keep-alive\r"))
        XCTAssertNil(try parser.feed(line: "\r"))

        XCTAssertNil(try parser.feed(line: "id: 42\r"))
        XCTAssertNil(try parser.feed(line: "data: {\"type\":\"RUN_STARTED\",\r"))
        XCTAssertNil(try parser.feed(line: "data: \"threadId\":\"bot-1\",\"runId\":\"run-7\",\"timestamp\":1764115200000}\r"))
        let frame = try parser.feed(line: "\r")
        XCTAssertNotNil(frame)
        XCTAssertEqual(frame?.id, "42")

        let event = try SseLineParser.decodeAgUiEvent(from: try XCTUnwrap(frame))
        XCTAssertEqual(
            event,
            .runStarted(threadId: "bot-1", runId: "run-7", timestamp: 1_764_115_200_000)
        )
    }

    func testRawByteSseParserFlushesMultipleFramesLiveOnLFAndCRLF() throws {
        var parser = SseLineParser()
        let firstLF = "data: {\"type\":\"RUN_STARTED\",\"threadId\":\"b1\",\"runId\":\"r1\",\"timestamp\":1}\n\n"
        let secondCRLF = ": keepalive\r\n\r\ndata: {\"type\":\"STEP_STARTED\",\"threadId\":\"b1\",\"runId\":\"r1\",\"stepName\":\"plan\",\"timestamp\":2}\r\n\r\n"

        let frames1 = try parser.feed(bytes: Data(firstLF.utf8))
        XCTAssertEqual(frames1.count, 1)
        let event1 = try SseLineParser.decodeAgUiEvent(from: frames1[0])
        XCTAssertEqual(event1, .runStarted(threadId: "b1", runId: "r1", timestamp: 1))

        let frames2 = try parser.feed(bytes: Data(secondCRLF.utf8))
        XCTAssertEqual(frames2.count, 1)
        let event2 = try SseLineParser.decodeAgUiEvent(from: frames2[0])
        XCTAssertEqual(event2, .stepStarted(threadId: "b1", runId: "r1", stepName: "plan", timestamp: 2))

        XCTAssertNil(try parser.finish())
    }

    func testRawByteSseParserRejectsFramesExceedingFourMiB() throws {
        var lineOverflowParser = SseLineParser()
        let fourMiB = SseLineParser.defaultMaxFrameBytes
        XCTAssertEqual(fourMiB, 4 * 1024 * 1024)
        let oversizedSingleLine = Data(repeating: UInt8(ascii: "a"), count: fourMiB + 16)
        XCTAssertThrowsError(try lineOverflowParser.feed(bytes: oversizedSingleLine)) { error in
            XCTAssertEqual(error as? SseParserError, .frameSizeExceeded(maxBytes: fourMiB))
        }

        var multiDataParser = SseLineParser(maxFrameBytes: 128)
        let chunkA = "data: " + String(repeating: "x", count: 80) + "\n"
        let chunkB = "data: " + String(repeating: "y", count: 80) + "\n"
        XCTAssertEqual(try multiDataParser.feed(bytes: Data(chunkA.utf8)).count, 0)
        XCTAssertThrowsError(try multiDataParser.feed(bytes: Data(chunkB.utf8))) { error in
            XCTAssertEqual(error as? SseParserError, .frameSizeExceeded(maxBytes: 128))
        }
    }

    func testAll17AgUiEventTypesDecodeAndReduce() throws {
        let payloads: [String] = [
            #"{"type":"STATE_SNAPSHOT","snapshot":{"bot":{"botId":"b1"},"estop":{"active":false},"pendingApprovalCount":0},"timestamp":1}"#,
            #"{"type":"RUN_STARTED","threadId":"b1","runId":"r1","timestamp":2}"#,
            #"{"type":"STEP_STARTED","threadId":"b1","runId":"r1","stepName":"plan","timestamp":3}"#,
            #"{"type":"TEXT_MESSAGE_START","messageId":"m1","role":"assistant","timestamp":4}"#,
            #"{"type":"TEXT_MESSAGE_CONTENT","messageId":"m1","delta":"Checking ","timestamp":5}"#,
            #"{"type":"TEXT_MESSAGE_CONTENT","messageId":"m1","delta":"diff.","timestamp":6}"#,
            #"{"type":"TEXT_MESSAGE_END","messageId":"m1","timestamp":7}"#,
            #"{"type":"TOOL_CALL_START","toolCallId":"tc1","toolCallName":"git_diff","parentMessageId":"m1","timestamp":8}"#,
            #"{"type":"TOOL_CALL_ARGS","toolCallId":"tc1","delta":"{\"path\":\"src\"}","timestamp":9}"#,
            #"{"type":"TOOL_CALL_END","toolCallId":"tc1","timestamp":10}"#,
            #"{"type":"TOOL_CALL_RESULT","messageId":"tm1","toolCallId":"tc1","content":"clean","role":"tool","timestamp":11}"#,
            #"{"type":"STATE_DELTA","delta":[{"op":"replace","path":"/pendingApprovalCount","value":1},{"op":"add","path":"/activeRun","value":{"runId":"r1","state":"NEEDS_YOU"}}],"timestamp":12}"#,
            #"{"type":"ACTIVITY_SNAPSHOT","messageId":"approval:a1","activityType":"NEEDS_YOU","content":{"status":"pending"},"replace":true,"timestamp":13}"#,
            #"{"type":"ACTIVITY_DELTA","messageId":"approval:a1","activityType":"NEEDS_YOU","patch":[{"op":"replace","path":"/status","value":"reviewing"}],"timestamp":14}"#,
            #"{"type":"STEP_FINISHED","threadId":"b1","runId":"r1","stepName":"plan","timestamp":15}"#,
            #"{"type":"CUSTOM","name":"agentflow.review_alpha","value":{"deliverableId":"d1","sealedSha256":"deadbeef"},"timestamp":16}"#,
            #"{"type":"RUN_FINISHED","threadId":"b1","runId":"r1","outcome":"interrupt","interrupt":{"id":"a1","reason":"approval_required:financial","payload":{"amount":42}},"timestamp":17}"#,
            #"{"type":"RUN_ERROR","threadId":"b1","runId":"r1","message":"Emergency stop engaged","code":"ESTOP","timestamp":18}"#
        ]

        var state = AgUiSessionState()
        for raw in payloads {
            let event = try SseLineParser.decodeAgUiEvent(from: SseFrame(data: raw))
            state = AgUiStateReducer.apply(event, to: state)
        }

        XCTAssertEqual(state.activeRunId, "r1")
        XCTAssertFalse(state.isRunning)
        XCTAssertTrue(state.activeSteps.isEmpty)
        XCTAssertEqual(state.completedSteps, ["plan"])
        XCTAssertEqual(state.messages.count, 1)
        XCTAssertEqual(state.messages.first?.text, "Checking diff.")
        XCTAssertEqual(state.messages.first?.isFinished, true)
        XCTAssertEqual(state.toolCalls.count, 1)
        XCTAssertEqual(state.toolCalls.first?.argumentsBuffer, #"{"path":"src"}"#)
        XCTAssertEqual(state.toolCalls.first?.resultContent, "clean")
        XCTAssertEqual(state.pendingApprovalCount, 1)
        XCTAssertEqual(state.activities.first?.content["status"]?.stringValue, "reviewing")
        XCTAssertEqual(state.lastCustomEventName, "agentflow.review_alpha")
        XCTAssertEqual(state.reviewAlphaReceipt?["sealedSha256"]?.stringValue, "deadbeef")
        XCTAssertEqual(state.activeInterrupt?.id, "a1")
        XCTAssertEqual(state.lastRunError, "[ESTOP] Emergency stop engaged")
        XCTAssertEqual(state.patchFailureCount, 0)
    }

    func testJsonPatchReducerHandlesEscapedPointersArraysAndRejectsPrototypePollution() throws {
        let initial: [String: JsonValue] = [
            "a/b": .string("old"),
            "m~n": .int(1),
            "steps": .array([.string("init")])
        ]

        let ops: [JsonPatchOp] = [
            .replace(path: "/a~1b", value: .string("new")),
            .remove(path: "/m~0n"),
            .add(path: "/steps/-", value: .string("verify")),
            .add(path: "/steps/0", value: .string("bootstrap"))
        ]

        let patched = try JsonPatchReducer.apply(ops, to: initial)
        XCTAssertEqual(patched["a/b"], .string("new"))
        XCTAssertNil(patched["m~n"])
        XCTAssertEqual(
            patched["steps"],
            .array([.string("bootstrap"), .string("init"), .string("verify")])
        )

        XCTAssertThrowsError(
            try JsonPatchReducer.apply([.add(path: "/__proto__/polluted", value: .bool(true))], to: initial)
        ) { error in
            XCTAssertEqual(error as? JsonPatchError, .forbiddenKey("__proto__"))
        }

        XCTAssertThrowsError(
            try JsonPatchReducer.apply([.add(path: "/constructor", value: .null)], to: initial)
        ) { error in
            XCTAssertEqual(error as? JsonPatchError, .forbiddenKey("constructor"))
        }
    }

    func testReconnectBackoffPolicyCapsAtMaxDelay() {
        let policy = AgUiReconnectPolicy(
            initialDelaySeconds: 1.0,
            maxDelaySeconds: 15.0,
            multiplier: 2.0,
            maxAttempts: 6
        )
        XCTAssertEqual(policy.delaySeconds(forAttempt: 1), 1.0)
        XCTAssertEqual(policy.delaySeconds(forAttempt: 2), 2.0)
        XCTAssertEqual(policy.delaySeconds(forAttempt: 3), 4.0)
        XCTAssertEqual(policy.delaySeconds(forAttempt: 4), 8.0)
        XCTAssertEqual(policy.delaySeconds(forAttempt: 5), 15.0)
        XCTAssertEqual(policy.delaySeconds(forAttempt: 6), 15.0)
    }

    func testStateSnapshotResetsStaleTransientStateAcrossReconnect() throws {
        var state = AgUiSessionState()
        let initialEvents: [String] = [
            #"{"type":"RUN_STARTED","threadId":"b1","runId":"r1","timestamp":1}"#,
            #"{"type":"STEP_STARTED","threadId":"b1","runId":"r1","stepName":"approve","timestamp":2}"#,
            #"{"type":"ACTIVITY_SNAPSHOT","messageId":"approval:stale","activityType":"NEEDS_YOU","content":{"status":"pending"},"replace":true,"timestamp":3}"#,
            #"{"type":"RUN_FINISHED","threadId":"b1","runId":"r1","outcome":"interrupt","interrupt":{"id":"stale-int","reason":"approval_required"},"timestamp":4}"#,
            #"{"type":"RUN_ERROR","threadId":"b1","runId":"r1","message":"Old error","code":"OLD","timestamp":5}"#
        ]
        for raw in initialEvents {
            let event = try SseLineParser.decodeAgUiEvent(from: SseFrame(data: raw))
            state = AgUiStateReducer.apply(event, to: state)
        }
        XCTAssertEqual(state.activities.count, 1)
        XCTAssertNotNil(state.activeInterrupt)
        XCTAssertEqual(state.activeSteps, ["approve"])
        XCTAssertEqual(state.lastRunError, "[OLD] Old error")

        let reconnectSnapshot = try SseLineParser.decodeAgUiEvent(
            from: SseFrame(data: #"{"type":"STATE_SNAPSHOT","snapshot":{"pendingApprovalCount":0},"timestamp":10}"#)
        )
        state = AgUiStateReducer.apply(reconnectSnapshot, to: state)

        XCTAssertTrue(state.activities.isEmpty)
        XCTAssertNil(state.activeInterrupt)
        XCTAssertTrue(state.activeSteps.isEmpty)
        XCTAssertNil(state.lastRunError)
        XCTAssertEqual(state.pendingApprovalCount, 0)

        let freshActivity = try SseLineParser.decodeAgUiEvent(
            from: SseFrame(data: #"{"type":"ACTIVITY_SNAPSHOT","messageId":"approval:fresh","activityType":"NEEDS_YOU","content":{"status":"pending"},"replace":true,"timestamp":11}"#)
        )
        state = AgUiStateReducer.apply(freshActivity, to: state)
        XCTAssertEqual(state.activities.map(\.id), ["approval:fresh"])
    }

    func testStreamSessionConfigurationUsesInfiniteTimeoutsAndFatalStatusClassification() {
        let config = URLSessionAgUiStreamClient.makeStreamSessionConfiguration()
        XCTAssertEqual(config.timeoutIntervalForRequest, .infinity)
        XCTAssertEqual(config.timeoutIntervalForResource, .infinity)

        XCTAssertTrue(URLSessionAgUiStreamClient.isFatalHTTPStatus(400))
        XCTAssertTrue(URLSessionAgUiStreamClient.isFatalHTTPStatus(401))
        XCTAssertTrue(URLSessionAgUiStreamClient.isFatalHTTPStatus(403))
        XCTAssertTrue(URLSessionAgUiStreamClient.isFatalHTTPStatus(404))
        XCTAssertFalse(URLSessionAgUiStreamClient.isFatalHTTPStatus(429))
        XCTAssertFalse(URLSessionAgUiStreamClient.isFatalHTTPStatus(500))
        XCTAssertFalse(URLSessionAgUiStreamClient.isFatalHTTPStatus(503))
        XCTAssertFalse(URLSessionAgUiStreamClient.isFatalHTTPStatus(200))
    }

    func testStreamClientFailsFastWithoutRetryOnFatal4xxAndRetries429() async throws {
        for fatalCode in [401, 403, 404] {
            let counter = LockedCounter()
            MockAgUiURLProtocol.handler = { request in
                counter.increment()
                let response = HTTPURLResponse(
                    url: request.url!,
                    statusCode: fatalCode,
                    httpVersion: nil,
                    headerFields: nil
                )!
                return (response, Data())
            }
            let config = URLSessionConfiguration.ephemeral
            config.protocolClasses = [MockAgUiURLProtocol.self]
            let client = URLSessionAgUiStreamClient(
                session: URLSession(configuration: config),
                reconnectPolicy: AgUiReconnectPolicy(initialDelaySeconds: 0.01, maxDelaySeconds: 0.02, multiplier: 2, maxAttempts: 6)
            )
            let url = try XCTUnwrap(URL(string: "http://127.0.0.1:4317/api/ag-ui/bots/b1/stream"))
            var statuses: [AgUiStreamConnectionStatus] = []
            for await output in client.stream(url: url, bearerToken: "tok") {
                if case .status(let status) = output {
                    statuses.append(status)
                }
            }
            XCTAssertEqual(counter.value, 1, "HTTP \(fatalCode) must fail fast without retries")
            XCTAssertEqual(statuses.last, .failed("AG-UI stream returned HTTP \(fatalCode)"))
        }

        let rateLimitCounter = LockedCounter()
        MockAgUiURLProtocol.handler = { request in
            let attempt = rateLimitCounter.increment()
            if attempt == 1 {
                let response = HTTPURLResponse(url: request.url!, statusCode: 429, httpVersion: nil, headerFields: nil)!
                return (response, Data())
            }
            let response = HTTPURLResponse(
                url: request.url!,
                statusCode: 200,
                httpVersion: nil,
                headerFields: ["Content-Type": "text/event-stream"]
            )!
            let body = Data("data: {\"type\":\"RUN_STARTED\",\"threadId\":\"b1\",\"runId\":\"r1\",\"timestamp\":1}\n\n".utf8)
            return (response, body)
        }
        let config = URLSessionConfiguration.ephemeral
        config.protocolClasses = [MockAgUiURLProtocol.self]
        let client = URLSessionAgUiStreamClient(
            session: URLSession(configuration: config),
            reconnectPolicy: AgUiReconnectPolicy(initialDelaySeconds: 0.01, maxDelaySeconds: 0.02, multiplier: 2, maxAttempts: 2)
        )
        let url = try XCTUnwrap(URL(string: "http://127.0.0.1:4317/api/ag-ui/bots/b1/stream"))
        var receivedRunStarted = false
        for await output in client.stream(url: url, bearerToken: "tok") {
            if case .event(.runStarted) = output {
                receivedRunStarted = true
                break
            }
        }
        XCTAssertTrue(receivedRunStarted)
        XCTAssertEqual(rateLimitCounter.value, 2)
        MockAgUiURLProtocol.handler = nil
    }
}

private final class LockedCounter: @unchecked Sendable {
    private let lock = NSLock()
    private var count = 0

    var value: Int {
        lock.lock()
        defer { lock.unlock() }
        return count
    }

    @discardableResult
    func increment() -> Int {
        lock.lock()
        defer { lock.unlock() }
        count += 1
        return count
    }
}

private final class MockAgUiURLProtocol: URLProtocol, @unchecked Sendable {
    nonisolated(unsafe) static var handler: ((URLRequest) throws -> (HTTPURLResponse, Data))?

    override class func canInit(with request: URLRequest) -> Bool { true }
    override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }

    override func startLoading() {
        guard let handler = Self.handler else {
            client?.urlProtocol(self, didFailWithError: URLError(.unknown))
            return
        }
        do {
            let (response, data) = try handler(request)
            client?.urlProtocol(self, didReceive: response, cacheStoragePolicy: .notAllowed)
            if !data.isEmpty {
                client?.urlProtocol(self, didLoad: data)
            }
            client?.urlProtocolDidFinishLoading(self)
        } catch {
            client?.urlProtocol(self, didFailWithError: error)
        }
    }

    override func stopLoading() {}
}
