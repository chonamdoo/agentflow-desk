import SwiftUI
import XCTest
@testable import AgentFlowFeatures

final class ComposerVoiceTests: XCTestCase {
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
}
