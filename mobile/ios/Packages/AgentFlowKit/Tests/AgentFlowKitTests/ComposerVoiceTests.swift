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

    func testComposerVoiceStateDerivedProperties() {
        let idle = ComposerVoiceState.idle()
        XCTAssertFalse(idle.isListening)
        XCTAssertNil(idle.bannerMessage)
        XCTAssertFalse(idle.canOpenSettings)
        XCTAssertFalse(idle.isErrorTone)

        let idleNotice = ComposerVoiceState.idle(notice: "음성이 들리지 않았어요.")
        XCTAssertFalse(idleNotice.isListening)
        XCTAssertEqual(idleNotice.bannerMessage, "음성이 들리지 않았어요.")
        XCTAssertFalse(idleNotice.canOpenSettings)
        XCTAssertFalse(idleNotice.isErrorTone)

        let listening = ComposerVoiceState.listening(partialText: "테스트")
        XCTAssertTrue(listening.isListening)
        XCTAssertNil(listening.bannerMessage)
        XCTAssertFalse(listening.canOpenSettings)

        let denied = ComposerVoiceState.permissionDenied(message: "권한이 꺼져 있어요.", canOpenSettings: true)
        XCTAssertFalse(denied.isListening)
        XCTAssertEqual(denied.bannerMessage, "권한이 꺼져 있어요.")
        XCTAssertTrue(denied.canOpenSettings)
        XCTAssertTrue(denied.isErrorTone)

        let unavailable = ComposerVoiceState.unavailable(message: "사용할 수 없어요.")
        XCTAssertFalse(unavailable.isListening)
        XCTAssertEqual(unavailable.bannerMessage, "사용할 수 없어요.")
        XCTAssertFalse(unavailable.canOpenSettings)
        XCTAssertFalse(unavailable.isErrorTone)

        let error = ComposerVoiceState.error(message: "문제가 생겼어요.")
        XCTAssertFalse(error.isListening)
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

    @MainActor
    func testVoiceUiViewsConstructCleanly() {
        let micIdle = VoiceMicButton(
            isListening: false,
            isDisabled: false,
            identifier: "composer-voice-mic",
            onTap: {}
        )
        let micActive = VoiceMicButton(
            isListening: true,
            isDisabled: false,
            identifier: "composer-voice-mic",
            onTap: {}
        )
        let strip = VoiceListeningStrip(onStop: {})
        let banner = VoiceStatusBanner(
            state: .permissionDenied(message: "마이크 권한이 꺼져 있어요.", canOpenSettings: true),
            onOpenSettings: {},
            onDismiss: {}
        )

        XCTAssertNotNil(micIdle.body)
        XCTAssertNotNil(micActive.body)
        XCTAssertNotNil(strip.body)
        XCTAssertNotNil(banner.body)
    }
}
