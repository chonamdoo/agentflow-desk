import SwiftUI
import XCTest
@testable import AgentFlowData
@testable import AgentFlowFeatures

private final class LockedVoiceState<Value>: @unchecked Sendable {
    private let lock = NSLock()
    private var value: Value

    init(_ value: Value) {
        self.value = value
    }

    func withLock<R>(_ body: (inout Value) -> R) -> R {
        lock.lock()
        defer { lock.unlock() }
        return body(&value)
    }
}

private final class StubVoiceAuthorizationProvider: VoiceAuthorizationProviding, @unchecked Sendable {
    struct Snapshot {
        var speech: VoiceAuthorizationStatus
        var microphone: VoiceAuthorizationStatus
        var speechPromptResult: VoiceAuthorizationStatus
        var microphonePromptResult: VoiceAuthorizationStatus
        var speechPromptCount: Int = 0
        var microphonePromptCount: Int = 0
    }

    private let box: LockedVoiceState<Snapshot>

    init(
        speech: VoiceAuthorizationStatus,
        microphone: VoiceAuthorizationStatus,
        speechPromptResult: VoiceAuthorizationStatus? = nil,
        microphonePromptResult: VoiceAuthorizationStatus? = nil
    ) {
        self.box = LockedVoiceState(
            Snapshot(
                speech: speech,
                microphone: microphone,
                speechPromptResult: speechPromptResult ?? speech,
                microphonePromptResult: microphonePromptResult ?? microphone
            )
        )
    }

    func setStatuses(speech: VoiceAuthorizationStatus, microphone: VoiceAuthorizationStatus) {
        box.withLock {
            $0.speech = speech
            $0.microphone = microphone
        }
    }

    func currentSpeechStatus() -> VoiceAuthorizationStatus {
        box.withLock { $0.speech }
    }

    func currentMicrophoneStatus() -> VoiceAuthorizationStatus {
        box.withLock { $0.microphone }
    }

    func requestSpeechStatus() async -> VoiceAuthorizationStatus {
        box.withLock {
            $0.speechPromptCount += 1
            $0.speech = $0.speechPromptResult
            return $0.speechPromptResult
        }
    }

    func requestMicrophoneStatus() async -> VoiceAuthorizationStatus {
        box.withLock {
            $0.microphonePromptCount += 1
            $0.microphone = $0.microphonePromptResult
            return $0.microphonePromptResult
        }
    }

    func promptCounts() -> (speech: Int, microphone: Int) {
        box.withLock { ($0.speechPromptCount, $0.microphonePromptCount) }
    }
}

private final class StubVoiceAudioPipeline: VoiceAudioPipelineProviding, VoiceAudioFinishing, @unchecked Sendable {
    struct State {
        var startCount: Int = 0
        var stopCount: Int = 0
        var finishCount: Int = 0
        var activeToken: UInt64?
        var failure: Error?
        var onTranscript: (@Sendable (String, Bool, UInt64) -> Void)?
        var onError: (@Sendable (String, Int) -> Void)?
    }

    private let box = LockedVoiceState(State())

    func setFailure(_ error: Error?) {
        box.withLock { $0.failure = error }
    }

    func startAsync(
        token: UInt64,
        onTranscript: @escaping @Sendable (String, Bool, UInt64) -> Void,
        onError: @escaping @Sendable (String, Int) -> Void
    ) async throws {
        let error = box.withLock { state -> Error? in
            state.startCount += 1
            if let failure = state.failure {
                return failure
            }
            state.activeToken = token
            state.onTranscript = onTranscript
            state.onError = onError
            return nil
        }
        if let error {
            throw error
        }
    }

    var finishCount: Int { box.withLock { $0.finishCount } }

    func finishAsync(expectedToken: UInt64) {
        box.withLock { state in
            if expectedToken == state.activeToken { state.finishCount += 1 }
        }
    }

    func stopAsync(expectedToken: UInt64?) {
        box.withLock { state in
            state.stopCount += 1
            if expectedToken == nil || state.activeToken == expectedToken {
                state.activeToken = nil
            }
        }
    }

    func emitTranscript(_ text: String, isFinal: Bool, sequence: UInt64) {
        let handler = box.withLock { $0.onTranscript }
        handler?(text, isFinal, sequence)
    }

    func emitError(domain: String, code: Int) {
        let handler = box.withLock { $0.onError }
        handler?(domain, code)
    }

    func snapshot() -> (starts: Int, stops: Int, activeToken: UInt64?) {
        box.withLock { ($0.startCount, $0.stopCount, $0.activeToken) }
    }
}

#if canImport(AVFoundation)
@MainActor
private final class StubSpeechSynthesizerDriver: SpeechSynthesizerDriver {
    var isSpeaking: Bool = false
    var onFinished: (@MainActor (UInt64) -> Void)?
    var spokenTexts: [String] = []
    var spokenTokens: [UInt64] = []
    var stopCount: Int = 0

    func speak(_ text: String, language: String, token: UInt64) {
        _ = language
        spokenTexts.append(text)
        spokenTokens.append(token)
        isSpeaking = true
    }

    func stopImmediate() {
        stopCount += 1
        isSpeaking = false
    }

    func completeNaturalPlayback(token: UInt64? = nil) {
        let target = token ?? spokenTokens.last ?? 0
        if target == spokenTokens.last {
            isSpeaking = false
        }
        onFinished?(target)
    }

    func deliverDelayedCancel(for token: UInt64) {
        onFinished?(token)
    }
}
#endif

private final class SuspendedStartVoiceAudioPipeline: VoiceAudioPipelineProviding, @unchecked Sendable {
    struct State {
        var pendingStartContinuations: [UInt64: CheckedContinuation<Void, Error>] = [:]
        var suspendFirstStart: Bool = true
        var startCount: Int = 0
        var stopTokens: [UInt64?] = []
    }

    private let box = LockedVoiceState(State())

    func startAsync(
        token: UInt64,
        onTranscript: @escaping @Sendable (String, Bool, UInt64) -> Void,
        onError: @escaping @Sendable (String, Int) -> Void
    ) async throws {
        _ = onTranscript
        _ = onError
        let shouldSuspend = box.withLock { state -> Bool in
            state.startCount += 1
            if state.suspendFirstStart {
                state.suspendFirstStart = false
                return true
            }
            return false
        }
        if shouldSuspend {
            try await withCheckedThrowingContinuation { (continuation: CheckedContinuation<Void, Error>) in
                box.withLock { $0.pendingStartContinuations[token] = continuation }
            }
        }
    }

    func hasSuspendedStart() -> Bool {
        box.withLock { !$0.pendingStartContinuations.isEmpty }
    }

    func resumeSuspendedStarts(error: Error? = nil) {
        let continuations = box.withLock { state -> [CheckedContinuation<Void, Error>] in
            let list = Array(state.pendingStartContinuations.values)
            state.pendingStartContinuations.removeAll()
            return list
        }
        for continuation in continuations {
            if let error {
                continuation.resume(throwing: error)
            } else {
                continuation.resume()
            }
        }
    }

    func stopAsync(expectedToken: UInt64?) {
        box.withLock { $0.stopTokens.append(expectedToken) }
    }
}

final class ComposerVoiceTests: XCTestCase {
    @MainActor
    private func waitForVoice(_ condition: () -> Bool, file: StaticString = #filePath, line: UInt = #line) async throws {
        let deadline = ContinuousClock.now + .seconds(2)
        while !condition(), ContinuousClock.now < deadline {
            try await Task.sleep(for: .milliseconds(5))
        }
        XCTAssertTrue(condition(), "Voice state was not reached", file: file, line: line)
    }

    @MainActor
    func testToolbarWaitsForFinalTextAndOnlySendsOnceOnExplicitSend() async throws {
        for send in [false, true] {
            let auth = StubVoiceAuthorizationProvider(speech: .granted, microphone: .granted)
            let pipeline = StubVoiceAudioPipeline()
            let controller = ComposerVoiceController(authorizationProvider: auth, pipeline: pipeline)
            var draft = "기존 초안"
            controller.toggleListening(currentText: draft, includePartialResults: false) { draft = $0 }
            try await waitForVoice { controller.state.isListening }
            XCTAssertTrue(controller.state.isListening)
            pipeline.emitTranscript("중간", isFinal: false, sequence: 1)
            try await waitForVoice { controller.state == .listening(partialText: "중간") }
            XCTAssertEqual(controller.state, .listening(partialText: "중간"))
            XCTAssertEqual(draft, "기존 초안")
            controller.finishDictation(send: send)
            controller.finishDictation(send: !send)
            XCTAssertEqual(pipeline.finishCount, 1)
            XCTAssertTrue(controller.isFinishing)
            XCTAssertNil(controller.pendingSend)
            pipeline.emitTranscript("최종", isFinal: true, sequence: 2)
            try await waitForVoice { !controller.isFinishing }
            XCTAssertEqual(draft, "기존 초안 최종")
            XCTAssertFalse(controller.isFinishing)
            XCTAssertFalse(controller.consumeSend(currentText: "기존 초안"))
            XCTAssertEqual(controller.consumeSend(currentText: draft), send)
            XCTAssertFalse(controller.consumeSend(currentText: draft))
        }
    }

    @MainActor
    func testUnchangedDestinationAcceptsMatchingFinalDraftExactlyOnce() async throws {
        let original = VoiceDestination(hostID: "a", pairedGeneration: 1, roomID: "alpha", reply: .auto)
        let auth = StubVoiceAuthorizationProvider(speech: .granted, microphone: .granted)
        let pipeline = StubVoiceAudioPipeline()
        let controller = ComposerVoiceController(authorizationProvider: auth, pipeline: pipeline)
        var draft = "동일"
        controller.startDictation(currentText: draft, destination: original) { draft = $0 }
        try await waitForVoice { controller.state.isListening }
        XCTAssertTrue(controller.state.isListening)
        controller.finishDictation(send: true)
        XCTAssertTrue(controller.isFinishing)
        XCTAssertEqual(pipeline.finishCount, 1)
        pipeline.emitTranscript("최종", isFinal: true, sequence: 1)
        try await waitForVoice { !controller.isFinishing }
        XCTAssertEqual(draft, "동일 최종")
        XCTAssertEqual(controller.pendingSend, draft)
        controller.invalidateIfChanged(original)
        XCTAssertFalse(controller.consumeSend(currentText: "동일", destination: original))
        XCTAssertEqual(controller.pendingSend, draft)
        XCTAssertTrue(controller.consumeSend(currentText: draft, destination: original))
        XCTAssertNil(controller.pendingSend)
        XCTAssertFalse(controller.consumeSend(currentText: draft, destination: original))
    }

    @MainActor
    func testDestinationChangeRejectsActiveRecognitionAndPendingSendEvenWithIdenticalDrafts() async throws {
        let original = VoiceDestination(hostID: "a", pairedGeneration: 1, roomID: "alpha", reply: .auto)
        for changed in [
            VoiceDestination(hostID: "b", pairedGeneration: 1, roomID: "alpha", reply: .auto),
            VoiceDestination(hostID: "a", pairedGeneration: 2, roomID: "alpha", reply: .auto),
            VoiceDestination(hostID: "a", pairedGeneration: 1, roomID: "beta", reply: .auto),
            VoiceDestination(hostID: "a", pairedGeneration: 1, roomID: "alpha", reply: .all),
            VoiceDestination(hostID: "a", pairedGeneration: 1, roomID: "alpha", reply: .auto, context: ["other"])
        ] {
            let auth = StubVoiceAuthorizationProvider(speech: .granted, microphone: .granted)
            let pipeline = StubVoiceAudioPipeline()
            let controller = ComposerVoiceController(authorizationProvider: auth, pipeline: pipeline)
            var draft = "동일"
            controller.startDictation(currentText: draft, destination: original) { draft = $0 }
            try await waitForVoice { controller.state.isListening }
            XCTAssertTrue(controller.state.isListening)
            controller.finishDictation(send: true)
            XCTAssertTrue(controller.isFinishing)
            XCTAssertEqual(pipeline.finishCount, 1)
            controller.invalidateIfChanged(changed)
            XCTAssertFalse(controller.state.isActive)
            XCTAssertFalse(controller.isFinishing)
            pipeline.emitTranscript("이전 방", isFinal: true, sequence: 1)
            await Task.yield()
            XCTAssertEqual(draft, "동일")
            XCTAssertNil(controller.pendingSend)
            controller.startDictation(currentText: draft, destination: original) { draft = $0 }
            try await waitForVoice { controller.state.isListening }
            XCTAssertTrue(controller.state.isListening)
            controller.finishDictation(send: true)
            XCTAssertTrue(controller.isFinishing)
            XCTAssertEqual(pipeline.finishCount, 2)
            pipeline.emitTranscript("최종", isFinal: true, sequence: 1)
            try await waitForVoice { !controller.isFinishing }
            XCTAssertEqual(controller.pendingSend, "동일 최종")
            XCTAssertFalse(controller.consumeSend(currentText: draft, destination: changed))
            XCTAssertEqual(controller.pendingSend, "동일 최종")
            controller.invalidateIfChanged(changed)
            XCTAssertNil(controller.pendingSend)
            XCTAssertFalse(controller.consumeSend(currentText: draft, destination: original))
        }
    }

    @MainActor
    func testToolbarCancellationErrorEditAndEmptyResultNeverSubmitDraft() async throws {
        for event in ["cancel", "error", "manual", "empty", "background"] {
            let auth = StubVoiceAuthorizationProvider(speech: .granted, microphone: .granted)
            let pipeline = StubVoiceAudioPipeline()
            let controller = ComposerVoiceController(authorizationProvider: auth, pipeline: pipeline)
            var draft = "초안"
            controller.toggleListening(currentText: draft, includePartialResults: false) { draft = $0 }
            try await waitForVoice { controller.state.isListening }
            XCTAssertTrue(controller.state.isListening)
            controller.finishDictation(send: true)
            XCTAssertTrue(controller.isFinishing)
            switch event {
            case "manual":
                draft = "직접 수정"
                controller.handleManualEdit(updatedText: draft)
            case "error": pipeline.emitError(domain: "Voice", code: 42)
            case "empty": pipeline.emitTranscript("  ", isFinal: true, sequence: 1)
            case "background": controller.handleAudioSessionEvent(.didEnterBackground)
            default: controller.stopListening()
            }
            try await waitForVoice { !controller.isFinishing }
            XCTAssertFalse(controller.isFinishing)
            pipeline.emitTranscript("늦은 결과", isFinal: true, sequence: 2)
            await Task.yield()
            XCTAssertEqual(draft, event == "manual" ? "직접 수정" : "초안")
            XCTAssertNil(controller.pendingSend)
        }
    }

    func testTranscriptMergerPreservesPrefixAndSeparatesCleanly() {
        XCTAssertEqual(VoiceTranscriptMerger.merge(prefix: "", spoken: "안녕"), "안녕")
        XCTAssertEqual(VoiceTranscriptMerger.merge(prefix: "   ", spoken: "  오늘 요약해 줘  "), "오늘 요약해 줘")
        XCTAssertEqual(VoiceTranscriptMerger.merge(prefix: "기존 입력", spoken: ""), "기존 입력")
        XCTAssertEqual(VoiceTranscriptMerger.merge(prefix: "기존 입력", spoken: "   "), "기존 입력")
        XCTAssertEqual(
            VoiceTranscriptMerger.merge(prefix: "기존 입력", spoken: "추가 음성"),
            "기존 입력 추가 음성"
        )
        XCTAssertEqual(
            VoiceTranscriptMerger.merge(prefix: "기존 입력   ", spoken: "  추가 음성  "),
            "기존 입력 추가 음성"
        )
        XCTAssertEqual(
            VoiceTranscriptMerger.merge(prefix: "첫 줄\n", spoken: "둘째 줄"),
            "첫 줄\n둘째 줄"
        )
    }

    func testPermissionDecisionCoversAllSpeechAndMicrophoneCombinations() {
        XCTAssertEqual(
            VoicePermissionDecision.evaluate(speech: .granted, microphone: .granted),
            .authorized
        )
        XCTAssertEqual(
            VoicePermissionDecision.evaluate(speech: .notDetermined, microphone: .notDetermined),
            .requestSpeechThenMicrophone
        )
        XCTAssertEqual(
            VoicePermissionDecision.evaluate(speech: .notDetermined, microphone: .granted),
            .requestSpeechThenMicrophone
        )
        XCTAssertEqual(
            VoicePermissionDecision.evaluate(speech: .granted, microphone: .notDetermined),
            .requestMicrophone
        )

        if case .speechDenied(let message, let canOpenSettings) = VoicePermissionDecision.evaluate(
            speech: .denied,
            microphone: .granted
        ) {
            XCTAssertTrue(canOpenSettings)
            XCTAssertTrue(message.contains("음성 인식"))
        } else {
            XCTFail("Expected speechDenied for denied speech status")
        }

        if case .speechDenied(let message, let canOpenSettings) = VoicePermissionDecision.evaluate(
            speech: .restricted,
            microphone: .granted
        ) {
            XCTAssertFalse(canOpenSettings)
            XCTAssertTrue(message.contains("제한"))
        } else {
            XCTFail("Expected speechDenied for restricted speech status")
        }

        if case .microphoneDenied(let message, let canOpenSettings) = VoicePermissionDecision.evaluate(
            speech: .granted,
            microphone: .denied
        ) {
            XCTAssertTrue(canOpenSettings)
            XCTAssertTrue(message.contains("마이크"))
        } else {
            XCTFail("Expected microphoneDenied for denied microphone status")
        }

        if case .microphoneDenied(let message, let canOpenSettings) = VoicePermissionDecision.evaluate(
            speech: .granted,
            microphone: .restricted
        ) {
            XCTAssertFalse(canOpenSettings)
            XCTAssertTrue(message.contains("제한"))
        } else {
            XCTFail("Expected microphoneDenied for restricted microphone status")
        }

        if case .microphoneDenied(let message, let canOpenSettings) = VoicePermissionDecision.evaluate(
            speech: .notDetermined,
            microphone: .denied
        ) {
            XCTAssertTrue(canOpenSettings)
            XCTAssertTrue(message.contains("마이크"))
        } else {
            XCTFail("Expected microphoneDenied before requesting speech when microphone is denied")
        }

        if case .microphoneDenied(let message, let canOpenSettings) = VoicePermissionDecision.evaluate(
            speech: .notDetermined,
            microphone: .restricted
        ) {
            XCTAssertFalse(canOpenSettings)
            XCTAssertTrue(message.contains("제한"))
        } else {
            XCTFail("Expected microphoneDenied before requesting speech when microphone is restricted")
        }
    }

    func testComposerVoiceStateDerivedPropertiesIncludeStarting() {
        let idle = ComposerVoiceState.idle()
        XCTAssertFalse(idle.isListening)
        XCTAssertFalse(idle.isActive)
        XCTAssertNil(idle.bannerMessage)
        XCTAssertFalse(idle.canOpenSettings)
        XCTAssertFalse(idle.isErrorTone)

        let starting = ComposerVoiceState.starting
        XCTAssertFalse(starting.isListening)
        XCTAssertTrue(starting.isActive)
        XCTAssertNil(starting.bannerMessage)
        XCTAssertFalse(starting.canOpenSettings)
        XCTAssertFalse(starting.isErrorTone)

        let idleNotice = ComposerVoiceState.idle(notice: "음성이 들리지 않았어요.")
        XCTAssertFalse(idleNotice.isListening)
        XCTAssertFalse(idleNotice.isActive)
        XCTAssertEqual(idleNotice.bannerMessage, "음성이 들리지 않았어요.")
        XCTAssertFalse(idleNotice.canOpenSettings)
        XCTAssertFalse(idleNotice.isErrorTone)

        let listening = ComposerVoiceState.listening(partialText: "테스트")
        XCTAssertTrue(listening.isListening)
        XCTAssertTrue(listening.isActive)
        XCTAssertNil(listening.bannerMessage)
        XCTAssertFalse(listening.canOpenSettings)

        let denied = ComposerVoiceState.permissionDenied(message: "권한이 꺼져 있어요.", canOpenSettings: true)
        XCTAssertFalse(denied.isListening)
        XCTAssertFalse(denied.isActive)
        XCTAssertEqual(denied.bannerMessage, "권한이 꺼져 있어요.")
        XCTAssertTrue(denied.canOpenSettings)
        XCTAssertTrue(denied.isErrorTone)

        let unavailable = ComposerVoiceState.unavailable(message: "사용할 수 없어요.")
        XCTAssertFalse(unavailable.isListening)
        XCTAssertFalse(unavailable.isActive)
        XCTAssertEqual(unavailable.bannerMessage, "사용할 수 없어요.")
        XCTAssertFalse(unavailable.canOpenSettings)
        XCTAssertFalse(unavailable.isErrorTone)

        let error = ComposerVoiceState.error(message: "문제가 생겼어요.")
        XCTAssertFalse(error.isListening)
        XCTAssertFalse(error.isActive)
        XCTAssertEqual(error.bannerMessage, "문제가 생겼어요.")
        XCTAssertFalse(error.canOpenSettings)
        XCTAssertTrue(error.isErrorTone)
    }

    func testAudioFormatGuardRejectsZeroOrNonFiniteFormats() {
        XCTAssertTrue(VoiceAudioFormatGuard.isValid(sampleRate: 44_100, channelCount: 1))
        XCTAssertTrue(VoiceAudioFormatGuard.isValid(sampleRate: 48_000, channelCount: 2))
        XCTAssertFalse(VoiceAudioFormatGuard.isValid(sampleRate: 0, channelCount: 1))
        XCTAssertFalse(VoiceAudioFormatGuard.isValid(sampleRate: 44_100, channelCount: 0))
        XCTAssertFalse(VoiceAudioFormatGuard.isValid(sampleRate: .nan, channelCount: 1))
        XCTAssertFalse(VoiceAudioFormatGuard.isValid(sampleRate: .infinity, channelCount: 1))
    }

    func testVoiceSessionGateEnforcesGenerationIsolationSequenceOrderAndManualEditDetection() {
        var gate = VoiceSessionGate()
        let firstGen = gate.beginSession(baseText: "기존")
        XCTAssertTrue(gate.isCurrent(generation: firstGen))

        let firstPartial = gate.acceptTranscript(
            spoken: "하나",
            isFinal: false,
            sequence: 2,
            generation: firstGen
        )
        XCTAssertEqual(firstPartial?.mergedText, "기존 하나")
        XCTAssertFalse(gate.shouldCancelForManualEdit(updatedText: "기존 하나", isActive: true))
        XCTAssertTrue(gate.shouldCancelForManualEdit(updatedText: "기존 하나 직접 수정", isActive: true))
        XCTAssertFalse(gate.shouldCancelForManualEdit(updatedText: "기존 하나 직접 수정", isActive: false))

        let outOfOrderPartial = gate.acceptTranscript(
            spoken: "이전 결과",
            isFinal: false,
            sequence: 1,
            generation: firstGen
        )
        XCTAssertNil(outOfOrderPartial)

        let finalResult = gate.acceptTranscript(
            spoken: "하나 둘",
            isFinal: true,
            sequence: 3,
            generation: firstGen
        )
        XCTAssertEqual(finalResult?.mergedText, "기존 하나 둘")
        XCTAssertEqual(finalResult?.isFinal, true)
        XCTAssertFalse(gate.isCurrent(generation: firstGen))

        let staleAfterFinal = gate.acceptTranscript(
            spoken: "늦은 콜백",
            isFinal: false,
            sequence: 4,
            generation: firstGen
        )
        XCTAssertNil(staleAfterFinal)

        let secondGen = gate.beginSession(baseText: "새 세션")
        XCTAssertNotEqual(firstGen, secondGen)
        _ = gate.invalidate()
        XCTAssertFalse(gate.isCurrent(generation: secondGen))
        XCTAssertNil(
            gate.acceptTranscript(
                spoken: "중지 후 도착",
                isFinal: false,
                sequence: 1,
                generation: secondGen
            )
        )
    }

    func testVoiceLifecyclePolicyPreservesStartingOnInactivePermissionPromptAndStopsOnBackgroundOrListening() {
        XCTAssertFalse(VoiceLifecyclePolicy.shouldStop(for: .inactive, state: .starting))
        XCTAssertTrue(VoiceLifecyclePolicy.shouldStop(for: .inactive, state: .listening(partialText: "말하는 중")))
        XCTAssertTrue(VoiceLifecyclePolicy.shouldStop(for: .background, state: .starting))
        XCTAssertTrue(VoiceLifecyclePolicy.shouldStop(for: .background, state: .listening(partialText: "")))
        XCTAssertFalse(VoiceLifecyclePolicy.shouldStop(for: .active, state: .listening(partialText: "테스트")))
        XCTAssertFalse(VoiceLifecyclePolicy.shouldStop(for: .active, state: .starting))
        XCTAssertFalse(VoiceLifecyclePolicy.shouldStop(for: .background, state: .idle()))
        XCTAssertFalse(VoiceLifecyclePolicy.shouldStop(for: .inactive, state: .idle(notice: "안내")))
    }

    @MainActor
    func testVoiceControllerDismissAndStopLifecycleTransitions() {
        let controller = ComposerVoiceController()
        XCTAssertEqual(controller.state, .idle())

        #if !os(iOS)
        var editedValues: [String] = []
        controller.toggleListening(currentText: "안녕") { editedValues.append($0) }
        XCTAssertEqual(controller.state, .unavailable(message: "이 기기에서는 음성 인식을 사용할 수 없어요."))
        XCTAssertTrue(editedValues.isEmpty)
        #endif

        controller.dismissBanner()
        XCTAssertEqual(controller.state, .idle())

        controller.stopListening()
        XCTAssertEqual(controller.state, .idle())
    }

    @MainActor
    func testDeniedMicAndSpeechNeverShowFakeRecordingPreserveDraftAndKeepTtsIndependent() async {
        #if canImport(AVFoundation)
        let ttsDriver = StubSpeechSynthesizerDriver()
        let reader = SpeechReader(driver: ttsDriver)
        reader.speak("봇 응답을 읽어줍니다")
        XCTAssertEqual(reader.state, .speaking(text: "봇 응답을 읽어줍니다"))
        #endif

        let auth = StubVoiceAuthorizationProvider(speech: .notDetermined, microphone: .denied)
        let pipeline = StubVoiceAudioPipeline()
        #if canImport(AVFoundation)
        let controller = ComposerVoiceController(authorizationProvider: auth, pipeline: pipeline, speechReader: reader)
        #else
        let controller = ComposerVoiceController(authorizationProvider: auth, pipeline: pipeline)
        #endif

        var draft = "기존 초안"
        var editCalls = 0
        controller.toggleListening(currentText: draft) { updated in
            editCalls += 1
            draft = updated
        }

        XCTAssertFalse(controller.state.isActive)
        XCTAssertFalse(controller.state.isListening)
        if case .permissionDenied(let message, let canOpenSettings) = controller.state {
            XCTAssertTrue(message.contains("마이크"))
            XCTAssertTrue(canOpenSettings)
        } else {
            XCTFail("Expected immediate permissionDenied without fake starting state or speech prompt")
        }
        XCTAssertEqual(draft, "기존 초안")
        XCTAssertEqual(editCalls, 0)
        XCTAssertEqual(auth.promptCounts().speech, 0)
        XCTAssertEqual(auth.promptCounts().microphone, 0)
        XCTAssertEqual(pipeline.snapshot().starts, 0)

        #if canImport(AVFoundation)
        XCTAssertEqual(reader.state, .speaking(text: "봇 응답을 읽어줍니다"))
        XCTAssertFalse(reader.isRecordingSuppressed)
        reader.speak("거절 뒤에도 읽어주기 동작")
        XCTAssertEqual(reader.state, .speaking(text: "거절 뒤에도 읽어주기 동작"))
        #endif

        auth.setStatuses(speech: .notDetermined, microphone: .restricted)
        controller.refreshPermissionsAfterForeground()
        if case .permissionDenied(let message, let canOpenSettings) = controller.state {
            XCTAssertTrue(message.contains("제한"))
            XCTAssertFalse(canOpenSettings)
        } else {
            XCTFail("Expected microphoneDenied for (.notDetermined, .restricted) on foreground return")
        }

        auth.setStatuses(speech: .granted, microphone: .granted)
        controller.refreshPermissionsAfterForeground()
        XCTAssertEqual(controller.state, .idle())
        XCTAssertFalse(controller.state.isActive)
        XCTAssertEqual(pipeline.snapshot().starts, 0)
        XCTAssertEqual(editCalls, 0)

        let promptDeniedAuth = StubVoiceAuthorizationProvider(
            speech: .notDetermined,
            microphone: .notDetermined,
            speechPromptResult: .granted,
            microphonePromptResult: .denied
        )
        let promptPipeline = StubVoiceAudioPipeline()
        #if canImport(AVFoundation)
        let promptController = ComposerVoiceController(
            authorizationProvider: promptDeniedAuth,
            pipeline: promptPipeline,
            speechReader: reader
        )
        #else
        let promptController = ComposerVoiceController(
            authorizationProvider: promptDeniedAuth,
            pipeline: promptPipeline
        )
        #endif
        var secondDraft = "유지할 문장"
        var secondEditCalls = 0
        promptController.toggleListening(currentText: secondDraft) { updated in
            secondEditCalls += 1
            secondDraft = updated
        }
        for _ in 0..<20 where promptController.state.isActive {
            await Task.yield()
        }
        XCTAssertFalse(promptController.state.isActive)
        XCTAssertFalse(promptController.state.isListening)
        if case .permissionDenied(_, let canOpen) = promptController.state {
            XCTAssertTrue(canOpen)
        } else {
            XCTFail("Expected permissionDenied after async mic denial")
        }
        XCTAssertEqual(secondDraft, "유지할 문장")
        XCTAssertEqual(secondEditCalls, 0)
        XCTAssertEqual(promptPipeline.snapshot().starts, 0)
        XCTAssertEqual(promptDeniedAuth.promptCounts().speech, 1)
        XCTAssertEqual(promptDeniedAuth.promptCounts().microphone, 1)

        promptDeniedAuth.setStatuses(speech: .denied, microphone: .denied)
        promptController.refreshPermissionsAfterForeground()
        if case .permissionDenied(let message, let canOpen) = promptController.state {
            XCTAssertTrue(message.contains("음성 인식"))
            XCTAssertTrue(canOpen)
        } else {
            XCTFail("Expected updated permissionDenied message on foreground return")
        }
    }

    @MainActor
    func testVoiceInterruptionRouteDisconnectBackgroundAndCancelStopRecordingWithoutAutoSend() async {
        let auth = StubVoiceAuthorizationProvider(speech: .granted, microphone: .granted)
        let pipeline = StubVoiceAudioPipeline()
        #if canImport(AVFoundation)
        let ttsDriver = StubSpeechSynthesizerDriver()
        let reader = SpeechReader(driver: ttsDriver)
        let controller = ComposerVoiceController(authorizationProvider: auth, pipeline: pipeline, speechReader: reader)
        #else
        let controller = ComposerVoiceController(authorizationProvider: auth, pipeline: pipeline)
        #endif

        let events: [(VoiceAudioSessionEvent, String?)] = [
            (.routeOldDeviceUnavailable, "오디오 기기 연결이 해제되어 음성 입력을 멈췄어요."),
            (.routeInputUnavailable, "오디오 기기 연결이 해제되어 음성 입력을 멈췄어요."),
            (.interruptionBegan, "다른 오디오가 시작되어 음성 입력을 멈췄어요."),
            (.mediaServicesReset, "오디오 연결이 재설정되어 음성 입력을 멈췄어요."),
            (.didEnterBackground, nil)
        ]

        for (event, expectedNotice) in events {
            var draft = "초안"
            var editCalls = 0
            controller.toggleListening(currentText: draft) { updated in
                editCalls += 1
                draft = updated
            }
            for _ in 0..<20 where !controller.state.isListening {
                await Task.yield()
            }
            XCTAssertTrue(controller.state.isListening)
            #if canImport(AVFoundation)
            XCTAssertTrue(reader.isRecordingSuppressed)
            #endif

            pipeline.emitTranscript("미확정 전사", isFinal: false, sequence: 1)
            for _ in 0..<20 where editCalls == 0 {
                await Task.yield()
            }
            XCTAssertEqual(draft, "초안 미확정 전사")
            XCTAssertEqual(editCalls, 1)

            controller.handleAudioSessionEvent(event)
            XCTAssertEqual(controller.state, .idle(notice: expectedNotice))
            XCTAssertFalse(controller.state.isActive)
            XCTAssertFalse(controller.state.isListening)
            #if canImport(AVFoundation)
            XCTAssertFalse(reader.isRecordingSuppressed)
            #endif

            pipeline.emitTranscript("중단 뒤 늦은 확정", isFinal: true, sequence: 2)
            for _ in 0..<10 {
                await Task.yield()
            }
            XCTAssertEqual(draft, "초안 미확정 전사")
            XCTAssertEqual(editCalls, 1)
        }

        var finalDraft = "기존"
        var finalEditCalls = 0
        controller.toggleListening(currentText: finalDraft) { updated in
            finalEditCalls += 1
            finalDraft = updated
        }
        for _ in 0..<20 where !controller.state.isListening {
            await Task.yield()
        }
        pipeline.emitTranscript("확정 문장", isFinal: true, sequence: 1)
        for _ in 0..<20 where controller.state.isActive {
            await Task.yield()
        }
        XCTAssertEqual(controller.state, .idle())
        XCTAssertEqual(finalDraft, "기존 확정 문장")
        XCTAssertEqual(finalEditCalls, 1)
    }

    @MainActor
    func testTtsPlaybackRecordingSuppressionRouteDisconnectAndPipelineFailureStayIsolated() async {
        #if canImport(AVFoundation)
        let ttsDriver = StubSpeechSynthesizerDriver()
        let reader = SpeechReader(driver: ttsDriver)
        let auth = StubVoiceAuthorizationProvider(speech: .granted, microphone: .granted)
        let pipeline = StubVoiceAudioPipeline()
        let controller = ComposerVoiceController(authorizationProvider: auth, pipeline: pipeline, speechReader: reader)

        reader.speak("먼저 읽는 내용")
        let firstToken = ttsDriver.spokenTokens.last ?? 0
        XCTAssertEqual(reader.state, .speaking(text: "먼저 읽는 내용"))

        reader.speak("교체된 새 응답")
        let secondToken = ttsDriver.spokenTokens.last ?? 0
        XCTAssertNotEqual(firstToken, secondToken)
        XCTAssertEqual(reader.state, .speaking(text: "교체된 새 응답"))

        ttsDriver.deliverDelayedCancel(for: firstToken)
        XCTAssertEqual(reader.state, .speaking(text: "교체된 새 응답"))
        XCTAssertTrue(reader.isSpeaking)

        var draft = "입력 보존"
        var editCalls = 0
        controller.toggleListening(currentText: draft) { updated in
            editCalls += 1
            draft = updated
        }
        for _ in 0..<20 where !controller.state.isListening {
            await Task.yield()
        }
        XCTAssertEqual(reader.state, .stopped)
        XCTAssertTrue(reader.isRecordingSuppressed)
        XCTAssertEqual(editCalls, 0)

        reader.speak("녹음 중 도착한 봇 응답")
        XCTAssertEqual(reader.state, .stopped)
        XCTAssertEqual(ttsDriver.spokenTexts, ["먼저 읽는 내용", "교체된 새 응답"])

        controller.stopListening()
        XCTAssertFalse(controller.state.isActive)
        XCTAssertFalse(reader.isRecordingSuppressed)
        XCTAssertEqual(draft, "입력 보존")

        reader.speak("녹음 종료 뒤 읽기")
        XCTAssertEqual(reader.state, .speaking(text: "녹음 종료 뒤 읽기"))

        reader.handleAudioRouteDisconnect()
        XCTAssertEqual(reader.state, .interrupted)
        XCTAssertFalse(reader.isSpeaking)
        XCTAssertEqual(draft, "입력 보존")

        reader.speak("다시 읽기")
        XCTAssertEqual(reader.state, .speaking(text: "다시 읽기"))
        reader.handleAudioInterruptionBegan()
        XCTAssertEqual(reader.state, .interrupted)

        reader.speak("백그라운드 테스트")
        reader.handleDidEnterBackground()
        XCTAssertEqual(reader.state, .stopped)

        reader.speak("자연 완료 테스트")
        ttsDriver.completeNaturalPlayback()
        XCTAssertEqual(reader.state, .idle)

        pipeline.setFailure(VoicePipelineFailure.noAudioInput)
        controller.toggleListening(currentText: draft) { updated in
            editCalls += 1
            draft = updated
        }
        for _ in 0..<20 where controller.state.isActive {
            await Task.yield()
        }
        XCTAssertFalse(controller.state.isActive)
        XCTAssertFalse(controller.state.isListening)
        XCTAssertFalse(reader.isRecordingSuppressed)
        if case .unavailable(let message) = controller.state {
            XCTAssertTrue(message.contains("마이크"))
        } else {
            XCTFail("Expected unavailable on noAudioInput failure")
        }
        XCTAssertEqual(draft, "입력 보존")
        XCTAssertEqual(editCalls, 0)

        let racingPipeline = SuspendedStartVoiceAudioPipeline()
        let racingController = ComposerVoiceController(
            authorizationProvider: auth,
            pipeline: racingPipeline,
            speechReader: reader
        )
        racingController.toggleListening(currentText: "첫 세션") { _ in }
        for _ in 0..<20 where !racingPipeline.hasSuspendedStart() {
            await Task.yield()
        }
        XCTAssertTrue(racingPipeline.hasSuspendedStart())
        XCTAssertTrue(reader.isRecordingSuppressed)

        racingController.stopListening()
        XCTAssertFalse(reader.isRecordingSuppressed)

        racingController.toggleListening(currentText: "둘째 세션") { _ in }
        for _ in 0..<20 where !racingController.state.isListening {
            await Task.yield()
        }
        XCTAssertTrue(racingController.state.isListening)
        XCTAssertTrue(reader.isRecordingSuppressed)

        racingPipeline.resumeSuspendedStarts()
        for _ in 0..<20 {
            await Task.yield()
        }
        XCTAssertTrue(racingController.state.isListening)
        XCTAssertTrue(reader.isRecordingSuppressed)

        racingController.stopListening()
        XCTAssertFalse(reader.isRecordingSuppressed)

        let errorRacingPipeline = SuspendedStartVoiceAudioPipeline()
        let errorRacingController = ComposerVoiceController(
            authorizationProvider: auth,
            pipeline: errorRacingPipeline,
            speechReader: reader
        )
        errorRacingController.toggleListening(currentText: "실패 첫 세션") { _ in }
        for _ in 0..<20 where !errorRacingPipeline.hasSuspendedStart() {
            await Task.yield()
        }
        XCTAssertTrue(errorRacingPipeline.hasSuspendedStart())
        XCTAssertTrue(reader.isRecordingSuppressed)

        errorRacingController.stopListening()
        XCTAssertFalse(reader.isRecordingSuppressed)

        errorRacingController.toggleListening(currentText: "유지 둘째 세션") { _ in }
        for _ in 0..<20 where !errorRacingController.state.isListening {
            await Task.yield()
        }
        XCTAssertTrue(errorRacingController.state.isListening)
        XCTAssertTrue(reader.isRecordingSuppressed)

        errorRacingPipeline.resumeSuspendedStarts(error: VoicePipelineFailure.noAudioInput)
        for _ in 0..<20 {
            await Task.yield()
        }
        XCTAssertTrue(errorRacingController.state.isListening)
        XCTAssertTrue(reader.isRecordingSuppressed)

        errorRacingController.stopListening()
        XCTAssertFalse(reader.isRecordingSuppressed)

        let immediatePipeline = StubVoiceAudioPipeline()
        let immediateController = ComposerVoiceController(
            authorizationProvider: auth,
            pipeline: immediatePipeline,
            speechReader: reader
        )
        reader.speak("즉시 취소 중 유지할 읽기")
        XCTAssertEqual(reader.state, .speaking(text: "즉시 취소 중 유지할 읽기"))

        immediateController.toggleListening(currentText: "초안") { _ in }
        immediateController.stopListening()
        for _ in 0..<20 {
            await Task.yield()
        }
        XCTAssertEqual(immediateController.state, .idle())
        XCTAssertEqual(immediatePipeline.snapshot().starts, 0)
        XCTAssertEqual(reader.state, .speaking(text: "즉시 취소 중 유지할 읽기"))
        XCTAssertFalse(reader.isRecordingSuppressed)

        immediateController.toggleListening(currentText: "첫 세대") { _ in }
        immediateController.stopListening()
        immediateController.toggleListening(currentText: "신 세대") { _ in }
        for _ in 0..<20 where !immediateController.state.isListening {
            await Task.yield()
        }
        XCTAssertTrue(immediateController.state.isListening)
        XCTAssertEqual(immediatePipeline.snapshot().starts, 1)
        XCTAssertTrue(reader.isRecordingSuppressed)
        immediateController.stopListening()
        XCTAssertFalse(reader.isRecordingSuppressed)
        #endif
    }
}
