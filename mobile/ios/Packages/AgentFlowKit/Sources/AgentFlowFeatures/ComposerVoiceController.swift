import AgentFlowData
import AgentFlowDesignSystem
import Foundation
import SwiftUI
#if os(iOS)
import AVFoundation
import Speech
import UIKit
#endif

public enum VoiceAuthorizationStatus: Equatable, Sendable {
    case notDetermined
    case granted
    case denied
    case restricted
}

struct VoiceFirstUse {
    private var pending: VoiceDestination?

    func alert(for locale: Locale) -> NaraAlertModel? {
        pending == nil ? nil : VoiceProcessingLocationNotice.alert(for: locale)
    }

    mutating func request(_ destination: VoiceDestination, acknowledged: Bool) -> Bool {
        pending = acknowledged ? nil : destination
        return acknowledged
    }

    mutating func accept(_ destination: VoiceDestination, enabled: Bool, phase: ScenePhase) -> Bool {
        defer { cancel() }
        return pending == destination && enabled && phase == .active
    }

    mutating func cancel() {
        pending = nil
    }
}

public enum VoiceSpeechServiceStatus: Equatable, Sendable {
    case available
    case unavailable
    case unverified
}

public enum VoiceProcessingLocationNotice {
    static func alert(for locale: Locale) -> NaraAlertModel {
        let english = isEnglish(locale: locale)
        return NaraAlertModel(
            id: "composer-voice-first-use",
            title: english ? "Voice input" : "음성 입력",
            message: text(for: locale),
            primaryLabel: english ? "Start" : "시작",
            secondaryLabel: english ? "Cancel" : "취소"
        )
    }

    public static func text(for locale: Locale = .autoupdatingCurrent) -> String {
        if isEnglish(locale: locale) {
            return "Processing location: iOS speech recognition (on-device-only mode is not set; audio may leave this device)."
        }
        return "처리 위치: iOS 음성 인식 (기기 내 전용 미설정 · 기기 밖 전송 가능)"
    }

    public static func deviceSpeechServiceStatus() -> VoiceSpeechServiceStatus {
        #if os(iOS)
        if let recognizer = SFSpeechRecognizer(locale: Locale(identifier: "ko-KR")),
           recognizer.isAvailable {
            return .available
        }
        return .unavailable
        #else
        return .unverified
        #endif
    }

    public static func deviceStatusNote(
        for locale: Locale = .autoupdatingCurrent,
        status: VoiceSpeechServiceStatus = deviceSpeechServiceStatus()
    ) -> String {
        if isEnglish(locale: locale) {
            switch status {
            case .available:
                return "Device speech recognition service is available. Check device speech settings to confirm Korean support."
            case .unavailable:
                return "Speech recognition service is currently unavailable on this device. Check dictation and Korean settings on this device."
            case .unverified:
                return "Check speech recognition availability and Korean support in iOS device settings."
            }
        }
        switch status {
        case .available:
            return "기기 음성 인식 서비스가 확인됐습니다. 한국어 지원 여부는 기기 음성 설정에서 확인하세요."
        case .unavailable:
            return "지금 이 기기에서 음성 인식 서비스를 쓸 수 없습니다. 기기 음성 설정에서 받아쓰기와 한국어 지원 여부를 확인하세요."
        case .unverified:
            return "음성 인식 상태와 한국어 지원 여부는 iOS 기기의 음성 설정에서 확인하세요."
        }
    }

    private static func isEnglish(locale: Locale) -> Bool {
        if locale != .current && locale != .autoupdatingCurrent {
            return locale.language.languageCode == "en"
        }
        return Locale.preferredLanguages.first.map {
            Locale.Language(identifier: $0).languageCode == "en"
        } ?? false
    }
}

public enum VoicePermissionOutcome: Equatable, Sendable {
    case authorized
    case requestSpeechThenMicrophone
    case requestMicrophone
    case speechDenied(message: String, canOpenSettings: Bool)
    case microphoneDenied(message: String, canOpenSettings: Bool)
}

public enum VoicePermissionDecision {
    public static func evaluate(
        speech: VoiceAuthorizationStatus,
        microphone: VoiceAuthorizationStatus
    ) -> VoicePermissionOutcome {
        switch speech {
        case .denied:
            return .speechDenied(
                message: "음성 인식 권한이 꺼져 있어요. 설정에서 권한을 켜면 음성으로 입력할 수 있어요.",
                canOpenSettings: true
            )
        case .restricted:
            return .speechDenied(
                message: "이 기기에서는 음성 인식 권한이 제한되어 있어요.",
                canOpenSettings: false
            )
        case .notDetermined, .granted:
            break
        }

        switch microphone {
        case .denied:
            return .microphoneDenied(
                message: "마이크 권한이 꺼져 있어요. 설정에서 권한을 켜면 음성으로 입력할 수 있어요.",
                canOpenSettings: true
            )
        case .restricted:
            return .microphoneDenied(
                message: "이 기기에서는 마이크 사용이 제한되어 있어요.",
                canOpenSettings: false
            )
        case .notDetermined, .granted:
            break
        }

        if speech == .notDetermined {
            return .requestSpeechThenMicrophone
        }
        if microphone == .notDetermined {
            return .requestMicrophone
        }
        return .authorized
    }
}

public enum VoiceTranscriptMerger {
    public static func merge(prefix: String, spoken: String) -> String {
        let cleanSpoken = spoken.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !cleanSpoken.isEmpty else {
            return prefix
        }
        guard !prefix.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else {
            return cleanSpoken
        }
        var trimmedPrefix = prefix
        while let last = trimmedPrefix.last, last == " " || last == "\t" {
            trimmedPrefix.removeLast()
        }
        if trimmedPrefix.hasSuffix("\n") {
            return "\(trimmedPrefix)\(cleanSpoken)"
        }
        return "\(trimmedPrefix) \(cleanSpoken)"
    }
}

public enum VoiceAudioFormatGuard {
    public static func isValid(sampleRate: Double, channelCount: UInt32) -> Bool {
        sampleRate.isFinite && sampleRate > 0 && channelCount > 0
    }
}

public struct VoiceTranscriptUpdate: Equatable, Sendable {
    public let mergedText: String?
    public let partialText: String
    public let isFinal: Bool

    public init(mergedText: String?, partialText: String, isFinal: Bool) {
        self.mergedText = mergedText
        self.partialText = partialText
        self.isFinal = isFinal
    }
}

public struct VoiceSessionGate: Equatable, Sendable {
    public private(set) var generation: UInt64 = 0
    public private(set) var latestSequence: UInt64 = 0
    public private(set) var baseText: String = ""
    public private(set) var lastEmittedText: String?

    public init() {}

    public mutating func beginSession(baseText: String) -> UInt64 {
        generation &+= 1
        latestSequence = 0
        self.baseText = baseText
        lastEmittedText = nil
        return generation
    }

    public mutating func invalidate() -> UInt64 {
        generation &+= 1
        latestSequence = 0
        lastEmittedText = nil
        return generation
    }

    public func isCurrent(generation candidate: UInt64) -> Bool {
        candidate == generation
    }

    public mutating func acceptTranscript(
        spoken: String,
        isFinal: Bool,
        sequence: UInt64,
        generation candidate: UInt64
    ) -> VoiceTranscriptUpdate? {
        guard candidate == generation else {
            return nil
        }
        guard sequence >= latestSequence else {
            return nil
        }
        latestSequence = sequence
        let cleanSpoken = spoken.trimmingCharacters(in: .whitespacesAndNewlines)
        let merged: String?
        if cleanSpoken.isEmpty {
            merged = nil
        } else {
            let nextText = VoiceTranscriptMerger.merge(prefix: baseText, spoken: spoken)
            lastEmittedText = nextText
            merged = nextText
        }
        if isFinal {
            generation &+= 1
            latestSequence = 0
            lastEmittedText = nil
        }
        return VoiceTranscriptUpdate(mergedText: merged, partialText: spoken, isFinal: isFinal)
    }

    public func shouldCancelForManualEdit(updatedText: String, isActive: Bool) -> Bool {
        guard isActive else {
            return false
        }
        return updatedText != lastEmittedText
    }
}

public enum VoiceLifecyclePolicy {
    public static func shouldStop(for phase: ScenePhase, state: ComposerVoiceState) -> Bool {
        switch phase {
        case .active:
            return false
        case .inactive:
            return state.isListening
        case .background:
            return state.isActive
        @unknown default:
            return state.isActive
        }
    }
}

public enum ComposerVoiceState: Equatable, Sendable {
    case idle(notice: String? = nil)
    case starting
    case listening(partialText: String = "")
    case permissionDenied(message: String, canOpenSettings: Bool)
    case unavailable(message: String)
    case error(message: String)

    public var isListening: Bool {
        if case .listening = self {
            return true
        }
        return false
    }

    public var isActive: Bool {
        switch self {
        case .starting, .listening:
            return true
        case .idle, .permissionDenied, .unavailable, .error:
            return false
        }
    }

    public var bannerMessage: String? {
        switch self {
        case .idle(let notice):
            return notice
        case .starting, .listening:
            return nil
        case .permissionDenied(let message, _),
             .unavailable(let message),
             .error(let message):
            return message
        }
    }

    public var canOpenSettings: Bool {
        if case .permissionDenied(_, let canOpen) = self {
            return canOpen
        }
        return false
    }

    public var isErrorTone: Bool {
        switch self {
        case .permissionDenied, .error:
            return true
        case .idle, .starting, .listening, .unavailable:
            return false
        }
    }
}

public enum VoicePipelineFailure: Error, Equatable, Sendable {
    case recognizerUnavailable
    case simulatorAudioUnavailable
    case audioSessionFailed
    case noAudioInput
    case engineStartFailed
}

public enum VoiceAudioSessionEvent: Equatable, Sendable {
    case interruptionBegan
    case routeOldDeviceUnavailable
    case routeInputUnavailable
    case mediaServicesReset
    case didEnterBackground
}

public protocol VoiceAuthorizationProviding: Sendable {
    func currentSpeechStatus() -> VoiceAuthorizationStatus
    func currentMicrophoneStatus() -> VoiceAuthorizationStatus
    func requestSpeechStatus() async -> VoiceAuthorizationStatus
    func requestMicrophoneStatus() async -> VoiceAuthorizationStatus
}

public protocol VoiceAudioFinishing: Sendable {
    func finishAsync(expectedToken: UInt64)
}

public protocol VoiceAudioPipelineProviding: Sendable {
    func startAsync(
        token: UInt64,
        onTranscript: @escaping @Sendable (String, Bool, UInt64) -> Void,
        onError: @escaping @Sendable (String, Int) -> Void
    ) async throws
    func stopAsync(expectedToken: UInt64?)
}

#if !os(iOS)
private struct UnavailableVoiceAuthorizationProvider: VoiceAuthorizationProviding {
    func currentSpeechStatus() -> VoiceAuthorizationStatus { .restricted }
    func currentMicrophoneStatus() -> VoiceAuthorizationStatus { .restricted }
    func requestSpeechStatus() async -> VoiceAuthorizationStatus { .restricted }
    func requestMicrophoneStatus() async -> VoiceAuthorizationStatus { .restricted }
}

private struct UnavailableVoiceAudioPipeline: VoiceAudioPipelineProviding {
    func startAsync(
        token: UInt64,
        onTranscript: @escaping @Sendable (String, Bool, UInt64) -> Void,
        onError: @escaping @Sendable (String, Int) -> Void
    ) async throws {
        _ = token
        _ = onTranscript
        _ = onError
        throw VoicePipelineFailure.recognizerUnavailable
    }

    func stopAsync(expectedToken: UInt64?) {
        _ = expectedToken
    }
}
#endif

#if os(iOS)
private final class AudioBufferSink: @unchecked Sendable {
    let request: SFSpeechAudioBufferRecognitionRequest

    init(_ request: SFSpeechAudioBufferRecognitionRequest) {
        self.request = request
    }
}

private final class MonotonicSequenceCounter: @unchecked Sendable {
    private let lock = NSLock()
    private var current: UInt64 = 0

    func next() -> UInt64 {
        lock.lock()
        current &+= 1
        let value = current
        lock.unlock()
        return value
    }
}

private final class VoiceAudioEventObserverBox: @unchecked Sendable {
    private var tokens: [NSObjectProtocol] = []

    init(
        onAudioEvent: @escaping @Sendable (VoiceAudioSessionEvent) -> Void,
        onDidBecomeActive: @escaping @Sendable () -> Void
    ) {
        let center = NotificationCenter.default
        tokens.append(
            center.addObserver(
                forName: AVAudioSession.interruptionNotification,
                object: nil,
                queue: .main
            ) { notification in
                guard let rawType = notification.userInfo?[AVAudioSessionInterruptionTypeKey] as? UInt,
                      let type = AVAudioSession.InterruptionType(rawValue: rawType),
                      type == .began else {
                    return
                }
                onAudioEvent(.interruptionBegan)
            }
        )
        tokens.append(
            center.addObserver(
                forName: AVAudioSession.routeChangeNotification,
                object: nil,
                queue: .main
            ) { notification in
                guard let rawReason = notification.userInfo?[AVAudioSessionRouteChangeReasonKey] as? UInt,
                      let reason = AVAudioSession.RouteChangeReason(rawValue: rawReason) else {
                    return
                }
                if reason == .oldDeviceUnavailable {
                    onAudioEvent(.routeOldDeviceUnavailable)
                } else if !AVAudioSession.sharedInstance().isInputAvailable {
                    onAudioEvent(.routeInputUnavailable)
                }
            }
        )
        tokens.append(
            center.addObserver(
                forName: AVAudioSession.mediaServicesWereResetNotification,
                object: nil,
                queue: .main
            ) { _ in
                onAudioEvent(.mediaServicesReset)
            }
        )
        tokens.append(
            center.addObserver(
                forName: UIApplication.didEnterBackgroundNotification,
                object: nil,
                queue: .main
            ) { _ in
                onAudioEvent(.didEnterBackground)
            }
        )
        tokens.append(
            center.addObserver(
                forName: UIApplication.didBecomeActiveNotification,
                object: nil,
                queue: .main
            ) { _ in
                onDidBecomeActive()
            }
        )
    }

    deinit {
        for token in tokens {
            NotificationCenter.default.removeObserver(token)
        }
    }
}

private struct LiveVoiceAuthorizationProvider: VoiceAuthorizationProviding {
    func currentSpeechStatus() -> VoiceAuthorizationStatus {
        Self.mapSpeechStatus(SFSpeechRecognizer.authorizationStatus())
    }

    func currentMicrophoneStatus() -> VoiceAuthorizationStatus {
        Self.mapMicrophoneStatus(AVAudioApplication.shared.recordPermission)
    }

    func requestSpeechStatus() async -> VoiceAuthorizationStatus {
        await withCheckedContinuation { continuation in
            SFSpeechRecognizer.requestAuthorization { status in
                continuation.resume(returning: Self.mapSpeechStatus(status))
            }
        }
    }

    func requestMicrophoneStatus() async -> VoiceAuthorizationStatus {
        let granted = await AVAudioApplication.requestRecordPermission()
        return granted ? .granted : .denied
    }

    static func mapSpeechStatus(_ status: SFSpeechRecognizerAuthorizationStatus) -> VoiceAuthorizationStatus {
        switch status {
        case .authorized:
            return .granted
        case .denied:
            return .denied
        case .restricted:
            return .restricted
        case .notDetermined:
            return .notDetermined
        @unknown default:
            return .denied
        }
    }

    static func mapMicrophoneStatus(_ permission: AVAudioApplication.recordPermission) -> VoiceAuthorizationStatus {
        switch permission {
        case .granted:
            return .granted
        case .denied:
            return .denied
        case .undetermined:
            return .notDetermined
        @unknown default:
            return .denied
        }
    }
}

private final class SpeechAudioPipeline: VoiceAudioPipelineProviding, VoiceAudioFinishing, @unchecked Sendable {
    private let queue = DispatchQueue(label: "app.agentflow.voice.audio", qos: .userInitiated)
    private var activeToken: UInt64?
    private var speechRecognizer: SFSpeechRecognizer?
    private var audioEngine: AVAudioEngine?
    private var recognitionRequest: SFSpeechAudioBufferRecognitionRequest?
    private var recognitionTask: SFSpeechRecognitionTask?
    private var tapInstalled = false
    private var sessionActivated = false
    private var previousCategory: AVAudioSession.Category?
    private var previousMode: AVAudioSession.Mode?
    private var previousOptions: AVAudioSession.CategoryOptions?

    func startAsync(
        token: UInt64,
        onTranscript: @escaping @Sendable (String, Bool, UInt64) -> Void,
        onError: @escaping @Sendable (String, Int) -> Void
    ) async throws {
        try await withCheckedThrowingContinuation { (continuation: CheckedContinuation<Void, Error>) in
            queue.async { [self] in
                do {
                    try self.startOnAudioQueue(
                        token: token,
                        onTranscript: onTranscript,
                        onError: onError
                    )
                    continuation.resume()
                } catch {
                    continuation.resume(throwing: error)
                }
            }
        }
    }

    func stopAsync(expectedToken: UInt64?) {
        queue.async { [self] in
            self.stopOnAudioQueue(expectedToken: expectedToken)
        }
    }

    func finishAsync(expectedToken: UInt64) {
        queue.async { [self] in
            guard activeToken == expectedToken else { return }
            audioEngine?.stop()
            if tapInstalled {
                audioEngine?.inputNode.removeTap(onBus: 0)
                tapInstalled = false
            }
            recognitionRequest?.endAudio()
            recognitionRequest = nil
        }
    }

    private func startOnAudioQueue(
        token: UInt64,
        onTranscript: @escaping @Sendable (String, Bool, UInt64) -> Void,
        onError: @escaping @Sendable (String, Int) -> Void
    ) throws {
        stopOnAudioQueue(expectedToken: nil)

        let recognizer = SFSpeechRecognizer(locale: Locale.autoupdatingCurrent)
            ?? SFSpeechRecognizer(locale: Locale(identifier: "ko-KR"))
        guard let recognizer, recognizer.isAvailable else {
            throw VoicePipelineFailure.recognizerUnavailable
        }

        #if targetEnvironment(simulator)
        _ = token
        throw VoicePipelineFailure.simulatorAudioUnavailable
        #else
        let audioSession = AVAudioSession.sharedInstance()
        guard audioSession.isInputAvailable else {
            throw VoicePipelineFailure.noAudioInput
        }

        let savedCategory = audioSession.category
        let savedMode = audioSession.mode
        let savedOptions = audioSession.categoryOptions

        do {
            try audioSession.setCategory(.record, mode: .measurement, options: [.duckOthers])
            try audioSession.setActive(true, options: [.notifyOthersOnDeactivation])
        } catch {
            restoreAudioSession(
                audioSession,
                category: savedCategory,
                mode: savedMode,
                options: savedOptions,
                deactivate: false
            )
            throw VoicePipelineFailure.audioSessionFailed
        }

        let engine = AVAudioEngine()
        let inputNode = engine.inputNode
        let format = inputNode.outputFormat(forBus: 0)
        guard VoiceAudioFormatGuard.isValid(sampleRate: format.sampleRate, channelCount: format.channelCount) else {
            restoreAudioSession(
                audioSession,
                category: savedCategory,
                mode: savedMode,
                options: savedOptions,
                deactivate: true
            )
            throw VoicePipelineFailure.noAudioInput
        }

        let request = SFSpeechAudioBufferRecognitionRequest()
        request.shouldReportPartialResults = true
        let bufferSink = AudioBufferSink(request)

        inputNode.installTap(onBus: 0, bufferSize: 1024, format: format) { buffer, _ in
            bufferSink.request.append(buffer)
        }

        engine.prepare()
        do {
            try engine.start()
        } catch {
            inputNode.removeTap(onBus: 0)
            restoreAudioSession(
                audioSession,
                category: savedCategory,
                mode: savedMode,
                options: savedOptions,
                deactivate: true
            )
            throw VoicePipelineFailure.engineStartFailed
        }

        let sequenceCounter = MonotonicSequenceCounter()
        let task = recognizer.recognitionTask(with: request) { result, error in
            if let result {
                let seq = sequenceCounter.next()
                onTranscript(result.bestTranscription.formattedString, result.isFinal, seq)
            }
            if let error {
                let nsError = error as NSError
                onError(nsError.domain, nsError.code)
            }
        }

        self.activeToken = token
        self.speechRecognizer = recognizer
        self.audioEngine = engine
        self.recognitionRequest = request
        self.recognitionTask = task
        self.tapInstalled = true
        self.sessionActivated = true
        self.previousCategory = savedCategory
        self.previousMode = savedMode
        self.previousOptions = savedOptions
        #endif
    }

    private func stopOnAudioQueue(expectedToken: UInt64?) {
        if let expectedToken, self.activeToken != expectedToken {
            return
        }
        let engine = self.audioEngine
        let request = self.recognitionRequest
        let task = self.recognitionTask
        let hadTap = self.tapInstalled
        let hadSession = self.sessionActivated
        let savedCategory = self.previousCategory
        let savedMode = self.previousMode
        let savedOptions = self.previousOptions

        self.activeToken = nil
        self.speechRecognizer = nil
        self.audioEngine = nil
        self.recognitionRequest = nil
        self.recognitionTask = nil
        self.tapInstalled = false
        self.sessionActivated = false
        self.previousCategory = nil
        self.previousMode = nil
        self.previousOptions = nil

        if let engine {
            engine.stop()
            if hadTap {
                engine.inputNode.removeTap(onBus: 0)
            }
        }
        request?.endAudio()
        task?.cancel()
        if hadSession {
            restoreAudioSession(
                AVAudioSession.sharedInstance(),
                category: savedCategory,
                mode: savedMode,
                options: savedOptions,
                deactivate: true
            )
        }
    }

    private func restoreAudioSession(
        _ session: AVAudioSession,
        category: AVAudioSession.Category?,
        mode: AVAudioSession.Mode?,
        options: AVAudioSession.CategoryOptions?,
        deactivate: Bool
    ) {
        if deactivate {
            try? session.setActive(false, options: [.notifyOthersOnDeactivation])
        }
        if let category, let mode, let options {
            try? session.setCategory(category, mode: mode, options: options)
        }
    }
}
#endif

@MainActor
public final class ComposerVoiceController: ObservableObject {
    @Published public private(set) var state: ComposerVoiceState = .idle()

    @Published private(set) var isFinishing = false
    @Published private(set) var pendingSend: String?
    private var destination: VoiceDestination?
    private var sendWhenReady = false
    private var includePartialResults = true
    private var finishTimeout: Task<Void, Never>?
    private var sessionGate = VoiceSessionGate()
    private var permissionTask: Task<Void, Never>?
    private var suppressionGeneration: UInt64?
    private let isVoiceSupported: Bool
    private let authorizationProvider: any VoiceAuthorizationProviding
    private let pipeline: any VoiceAudioPipelineProviding
    #if canImport(AVFoundation)
    private let speechReader: SpeechReader?
    #endif
    #if os(iOS)
    private var audioEventObserver: VoiceAudioEventObserverBox?
    #endif

    #if canImport(AVFoundation)
    public init(
        authorizationProvider: (any VoiceAuthorizationProviding)? = nil,
        pipeline: (any VoiceAudioPipelineProviding)? = nil,
        speechReader: SpeechReader? = nil
    ) {
        #if os(iOS)
        self.isVoiceSupported = true
        self.authorizationProvider = authorizationProvider ?? LiveVoiceAuthorizationProvider()
        self.pipeline = pipeline ?? SpeechAudioPipeline()
        self.speechReader = speechReader ?? SpeechReader.shared
        if authorizationProvider == nil && pipeline == nil {
            self.audioEventObserver = VoiceAudioEventObserverBox(
                onAudioEvent: { [weak self] event in
                    Task { @MainActor [weak self] in
                        self?.handleAudioSessionEvent(event)
                    }
                },
                onDidBecomeActive: { [weak self] in
                    Task { @MainActor [weak self] in
                        self?.refreshPermissionsAfterForeground()
                    }
                }
            )
        }
        #else
        let injected = authorizationProvider != nil && pipeline != nil
        self.isVoiceSupported = injected
        self.authorizationProvider = authorizationProvider ?? UnavailableVoiceAuthorizationProvider()
        self.pipeline = pipeline ?? UnavailableVoiceAudioPipeline()
        self.speechReader = speechReader ?? (injected ? nil : SpeechReader.shared)
        #endif
    }
    #else
    public init(
        authorizationProvider: (any VoiceAuthorizationProviding)? = nil,
        pipeline: (any VoiceAudioPipelineProviding)? = nil
    ) {
        let injected = authorizationProvider != nil && pipeline != nil
        self.isVoiceSupported = injected
        self.authorizationProvider = authorizationProvider ?? UnavailableVoiceAuthorizationProvider()
        self.pipeline = pipeline ?? UnavailableVoiceAudioPipeline()
    }
    #endif

    deinit {
        pipeline.stopAsync(expectedToken: nil)
        #if canImport(AVFoundation)
        if suppressionGeneration != nil, let reader = speechReader {
            Task { @MainActor in
                reader.setRecordingActive(false)
            }
        }
        #endif
    }

    private func acquireRecordingSuppression(generation: UInt64) {
        #if canImport(AVFoundation)
        suppressionGeneration = generation
        speechReader?.setRecordingActive(true)
        #else
        _ = generation
        #endif
    }

    private func releaseRecordingSuppression(expectedGeneration: UInt64? = nil) {
        #if canImport(AVFoundation)
        guard let owned = suppressionGeneration else { return }
        if let expectedGeneration, owned != expectedGeneration {
            return
        }
        suppressionGeneration = nil
        speechReader?.setRecordingActive(false)
        #else
        _ = expectedGeneration
        #endif
    }

    public func toggleListening(
        currentText: String,
        includePartialResults: Bool = true,
        onEdit: @escaping @MainActor (String) -> Void
    ) {
        if state.isActive {
            stopListening()
            return
        }
        permissionTask?.cancel()
        permissionTask = nil

        guard isVoiceSupported else {
            _ = sessionGate.invalidate()
            _ = onEdit
            state = .unavailable(message: "이 기기에서는 음성 인식을 사용할 수 없어요.")
            return
        }

        let currentSpeech = authorizationProvider.currentSpeechStatus()
        let currentMic = authorizationProvider.currentMicrophoneStatus()
        switch VoicePermissionDecision.evaluate(speech: currentSpeech, microphone: currentMic) {
        case .speechDenied(let message, let canOpenSettings),
             .microphoneDenied(let message, let canOpenSettings):
            _ = sessionGate.invalidate()
            state = .permissionDenied(message: message, canOpenSettings: canOpenSettings)
            return
        case .authorized, .requestSpeechThenMicrophone, .requestMicrophone:
            break
        }

        clearFinish()
        self.includePartialResults = includePartialResults
        let activeGeneration = sessionGate.beginSession(baseText: currentText)
        state = .starting

        permissionTask = Task { @MainActor [weak self] in
            guard let self else { return }
            await self.resolvePermissionsAndStart(generation: activeGeneration, onEdit: onEdit)
        }
    }

    func startDictation(currentText: String, destination: VoiceDestination, onEdit: @escaping @MainActor (String) -> Void) {
        self.destination = destination
        toggleListening(currentText: currentText, includePartialResults: false, onEdit: onEdit)
    }

    func invalidateIfChanged(_ current: VoiceDestination) {
        if let destination, current != destination {
            stopListening()
        }
    }

    func finishDictation(send: Bool) {
        guard state.isListening, !isFinishing else { return }
        guard let finisher = pipeline as? any VoiceAudioFinishing else {
            stopListening()
            state = .error(message: "음성 입력을 마치지 못했어요. 다시 시도해 주세요.")
            return
        }
        let token = sessionGate.generation
        sendWhenReady = send
        isFinishing = true
        finisher.finishAsync(expectedToken: token)
        finishTimeout = Task { @MainActor [weak self] in
            try? await Task.sleep(for: .seconds(12))
            guard !Task.isCancelled, let self, self.sessionGate.isCurrent(generation: token) else { return }
            self.stopListening()
            self.state = .error(message: "음성 변환 시간이 초과됐어요. 다시 시도해 주세요.")
        }
    }

    func consumeSend(currentText: String, destination current: VoiceDestination? = nil) -> Bool {
        guard let pendingSend, pendingSend == currentText, destination == current else { return false }
        clearFinish()
        return true
    }

    func discardSend() {
        sendWhenReady = false
        pendingSend = nil
    }

    private func clearFinish() {
        finishTimeout?.cancel()
        finishTimeout = nil
        isFinishing = false
        discardSend()
    }

    public func stopListening() {
        destination = nil
        clearFinish()
        permissionTask?.cancel()
        permissionTask = nil
        _ = sessionGate.invalidate()
        pipeline.stopAsync(expectedToken: nil)
        releaseRecordingSuppression()
        if state.isActive {
            state = .idle()
        }
    }

    public func handleManualEdit(updatedText: String) {
        if let pendingSend, updatedText != pendingSend {
            clearFinish()
        }
        if sessionGate.shouldCancelForManualEdit(updatedText: updatedText, isActive: state.isActive) {
            stopListening()
        }
    }

    public func dismissBanner() {
        if !state.isActive {
            state = .idle()
        }
    }

    public func openSettings() {
        #if os(iOS)
        guard let url = URL(string: UIApplication.openSettingsURLString) else { return }
        UIApplication.shared.open(url)
        #endif
    }

    public func refreshPermissionsAfterForeground() {
        guard isVoiceSupported else { return }
        guard case .permissionDenied = state else { return }
        let outcome = VoicePermissionDecision.evaluate(
            speech: authorizationProvider.currentSpeechStatus(),
            microphone: authorizationProvider.currentMicrophoneStatus()
        )
        switch outcome {
        case .authorized, .requestSpeechThenMicrophone, .requestMicrophone:
            state = .idle()
        case .speechDenied(let message, let canOpenSettings),
             .microphoneDenied(let message, let canOpenSettings):
            state = .permissionDenied(message: message, canOpenSettings: canOpenSettings)
        }
    }

    public func handleAudioSessionEvent(_ event: VoiceAudioSessionEvent) {
        guard state.isActive else { return }
        clearFinish()
        permissionTask?.cancel()
        permissionTask = nil
        _ = sessionGate.invalidate()
        pipeline.stopAsync(expectedToken: nil)
        releaseRecordingSuppression()
        switch event {
        case .interruptionBegan:
            state = .idle(notice: "다른 오디오가 시작되어 음성 입력을 멈췄어요.")
        case .routeOldDeviceUnavailable, .routeInputUnavailable:
            state = .idle(notice: "오디오 기기 연결이 해제되어 음성 입력을 멈췄어요.")
        case .mediaServicesReset:
            state = .idle(notice: "오디오 연결이 재설정되어 음성 입력을 멈췄어요.")
        case .didEnterBackground:
            state = .idle()
        }
    }

    private func resolvePermissionsAndStart(
        generation: UInt64,
        onEdit: @escaping @MainActor (String) -> Void
    ) async {
        defer {
            if sessionGate.isCurrent(generation: generation) {
                permissionTask = nil
            }
        }
        guard !Task.isCancelled, sessionGate.isCurrent(generation: generation) else { return }
        var speechStatus = authorizationProvider.currentSpeechStatus()
        var micStatus = authorizationProvider.currentMicrophoneStatus()

        switch VoicePermissionDecision.evaluate(speech: speechStatus, microphone: micStatus) {
        case .requestSpeechThenMicrophone:
            speechStatus = await authorizationProvider.requestSpeechStatus()
            guard !Task.isCancelled, sessionGate.isCurrent(generation: generation) else { return }
            if speechStatus != .granted {
                _ = sessionGate.invalidate()
                applyDecision(VoicePermissionDecision.evaluate(speech: speechStatus, microphone: micStatus))
                return
            }
            if micStatus == .notDetermined {
                micStatus = await authorizationProvider.requestMicrophoneStatus()
                guard !Task.isCancelled, sessionGate.isCurrent(generation: generation) else { return }
            }
        case .requestMicrophone:
            micStatus = await authorizationProvider.requestMicrophoneStatus()
            guard !Task.isCancelled, sessionGate.isCurrent(generation: generation) else { return }
        case .speechDenied(let message, let canOpenSettings),
             .microphoneDenied(let message, let canOpenSettings):
            _ = sessionGate.invalidate()
            state = .permissionDenied(message: message, canOpenSettings: canOpenSettings)
            return
        case .authorized:
            break
        }

        let finalDecision = VoicePermissionDecision.evaluate(speech: speechStatus, microphone: micStatus)
        guard finalDecision == .authorized else {
            _ = sessionGate.invalidate()
            applyDecision(finalDecision)
            return
        }
        await startPipeline(generation: generation, onEdit: onEdit)
    }

    private func applyDecision(_ outcome: VoicePermissionOutcome) {
        switch outcome {
        case .speechDenied(let message, let canOpenSettings),
             .microphoneDenied(let message, let canOpenSettings):
            state = .permissionDenied(message: message, canOpenSettings: canOpenSettings)
        case .authorized, .requestSpeechThenMicrophone, .requestMicrophone:
            break
        }
    }

    private func startPipeline(
        generation: UInt64,
        onEdit: @escaping @MainActor (String) -> Void
    ) async {
        guard !Task.isCancelled, sessionGate.isCurrent(generation: generation) else { return }
        acquireRecordingSuppression(generation: generation)
        do {
            try await pipeline.startAsync(
                token: generation,
                onTranscript: { [weak self] spoken, isFinal, seq in
                    Task { @MainActor [weak self] in
                        self?.handleTranscript(
                            spoken,
                            isFinal: isFinal,
                            sequence: seq,
                            generation: generation,
                            onEdit: onEdit
                        )
                    }
                },
                onError: { [weak self] domain, code in
                    Task { @MainActor [weak self] in
                        self?.handleRecognitionError(domain: domain, code: code, generation: generation)
                    }
                }
            )
            guard !Task.isCancelled, sessionGate.isCurrent(generation: generation) else {
                pipeline.stopAsync(expectedToken: generation)
                releaseRecordingSuppression(expectedGeneration: generation)
                return
            }
            state = .listening(partialText: "")
        } catch let failure as VoicePipelineFailure {
            guard sessionGate.isCurrent(generation: generation) else {
                releaseRecordingSuppression(expectedGeneration: generation)
                return
            }
            _ = sessionGate.invalidate()
            releaseRecordingSuppression(expectedGeneration: generation)
            switch failure {
            case .recognizerUnavailable:
                state = .unavailable(message: "이 기기에서는 음성 인식을 사용할 수 없어요.")
            case .simulatorAudioUnavailable:
                state = .unavailable(message: "시뮬레이터에서는 마이크 입력을 사용할 수 없어요. 실제 기기에서 음성 입력을 사용해 주세요.")
            case .noAudioInput:
                state = .unavailable(message: "지금은 마이크 입력을 사용할 수 없어요. 오디오 연결을 확인해 주세요.")
            case .audioSessionFailed, .engineStartFailed:
                state = .unavailable(message: "마이크를 시작하지 못했어요. 잠시 후 다시 시도해 주세요.")
            }
        } catch {
            guard sessionGate.isCurrent(generation: generation) else {
                releaseRecordingSuppression(expectedGeneration: generation)
                return
            }
            _ = sessionGate.invalidate()
            releaseRecordingSuppression(expectedGeneration: generation)
            state = .error(message: "음성 인식을 시작하지 못했어요. 다시 시도해 주세요.")
        }
    }

    private func handleTranscript(
        _ spoken: String,
        isFinal: Bool,
        sequence: UInt64,
        generation: UInt64,
        onEdit: @escaping @MainActor (String) -> Void
    ) {
        guard let update = sessionGate.acceptTranscript(
            spoken: spoken,
            isFinal: isFinal,
            sequence: sequence,
            generation: generation
        ) else {
            return
        }
        if let mergedText = update.mergedText, update.isFinal || includePartialResults {
            onEdit(mergedText)
        }
        if update.isFinal {
            let message = sendWhenReady ? update.mergedText : nil
            clearFinish()
            if let message {
                pendingSend = message
                finishTimeout = Task { @MainActor [weak self] in
                    try? await Task.sleep(for: .seconds(2))
                    guard !Task.isCancelled else { return }
                    self?.discardSend()
                }
            }
            pipeline.stopAsync(expectedToken: generation)
            releaseRecordingSuppression(expectedGeneration: generation)
            state = .idle(notice: update.mergedText == nil ? "음성이 들리지 않았어요. 다시 말씀해 주세요." : nil)
        } else {
            state = .listening(partialText: update.partialText)
        }
    }

    private func handleRecognitionError(domain: String, code: Int, generation: UInt64) {
        guard sessionGate.isCurrent(generation: generation) else { return }
        clearFinish()
        pipeline.stopAsync(expectedToken: generation)
        _ = sessionGate.invalidate()
        releaseRecordingSuppression(expectedGeneration: generation)

        if domain == "kAFAssistantErrorDomain" && code == 216 {
            state = .idle()
            return
        }
        if domain == "kAFAssistantErrorDomain" && (code == 1110 || code == 203) {
            state = .idle(notice: "음성이 들리지 않았어요. 다시 말씀해 주세요.")
            return
        }
        state = .error(message: "음성 인식 중 문제가 생겼어요. 다시 시도해 주세요.")
    }
}

private struct ComposerDisabledModifier: ViewModifier {
    @Environment(\.isEnabled) private var parentIsEnabled
    let isDisabled: Bool

    func body(content: Content) -> some View {
        content.environment(\.isEnabled, parentIsEnabled && !isDisabled)
    }
}

extension View {
    func composerDisabled(_ isDisabled: Bool) -> some View {
        modifier(ComposerDisabledModifier(isDisabled: isDisabled))
    }
}

struct VoiceMicButton: View {
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.locale) private var locale
    @Environment(\.naraLayoutTier) private var layoutTier
    let isListening: Bool
    let isDisabled: Bool
    let identifier: String
    let onTap: () -> Void

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let activeLabel = isListening ? "음성 입력 중지" : "음성 입력 시작"
        let idleIconSize = layoutTier == .phone ? AgentFlowComponentSize.iconMd : AgentFlowComponentSize.iconLg

        Button(action: onTap) {
            ComposerCircleFace(fill: isListening ? palette.ember : .clear) {
                ShellActionSymbol(
                    isListening ? "stop.fill" : "mic",
                    size: isListening ? AgentFlowTypeSize.xxxs : idleIconSize,
                    weight: .medium
                )
                .foregroundStyle(
                    isListening
                        ? palette.emberInk
                        : (isDisabled ? palette.fg4 : palette.fg3)
                )
            }
        }
        .buttonStyle(TactilePillButtonStyle())
        .composerDisabled(isDisabled)
        .background(
            GeometryReader { proxy in
                Color.clear.preference(
                    key: ComposerActionFramePreferenceKey.self,
                    value: [identifier: proxy.frame(in: .global)]
                )
            }
        )
        .accessibilityLabel(activeLabel)
        .accessibilityValue(isListening ? "듣는 중" : "대기 중")
        .accessibilityHint(VoiceProcessingLocationNotice.text(for: locale))
        .accessibilityAddTraits(isListening ? .isSelected : [])
        .accessibilityIdentifier(identifier)
    }
}

struct ComposerVoiceToolbar: View {
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Environment(\.dynamicTypeSize) private var typeSize
    @ScaledMetric(relativeTo: .footnote) private var statusSize = AgentFlowLegacyTypeSize.v14
    let finishing: Bool
    let running: Bool
    let stopping: Bool
    let onCancel: () -> Void
    let onFinish: (Bool) -> Void
    let onStop: (() -> Void)?

    var body: some View {
        let palette = ComposerVoicePalette(scheme: colorScheme)
        VStack(spacing: AgentFlowSpace.u1) {
            if typeSize.isAccessibilitySize {
                status(palette)
            }
            controls(palette)
        }
        .foregroundStyle(palette.fg)
        .buttonStyle(TactilePillButtonStyle())
    }

    @ViewBuilder
    private func status(_ palette: ComposerVoicePalette) -> some View {
        if finishing {
            Text("글자로 바꾸는 중…")
                .font(.system(size: statusSize))
                .foregroundStyle(palette.sub)
                .multilineTextAlignment(.center)
                .fixedSize(horizontal: false, vertical: true)
                .frame(maxWidth: .infinity, minHeight: AgentFlowSpace.u5 + AgentFlowSpace.u0_5)
                .accessibilityIdentifier("composer-voice-finishing")
        } else {
            TimelineView(.animation(minimumInterval: 1.0 / 15, paused: reduceMotion)) { timeline in
                Canvas { context, size in
                    let phase = reduceMotion ? 0 : timeline.date.timeIntervalSinceReferenceDate * 4
                    let thickness: CGFloat = 2.5
                    let stride = thickness + 3
                    for i in 0..<Int(size.width / stride) {
                        let height = 3 + 20 * abs(sin(Double(i) * 0.45 + phase) * cos(Double(i) * 0.17))
                        let bar = CGRect(x: CGFloat(i) * stride, y: (size.height - height) / 2, width: thickness, height: height)
                        context.fill(Path(roundedRect: bar, cornerRadius: AgentFlowLegacyRadius.v3), with: .color(palette.wave))
                    }
                }
            }
            .frame(height: AgentFlowSpace.u7 + AgentFlowSpace.u0_5)
            .mask(LinearGradient(stops: [
                .init(color: .clear, location: 0),
                .init(color: .primary, location: 0.06),
                .init(color: .primary, location: 0.94),
                .init(color: .clear, location: 1)
            ], startPoint: .leading, endPoint: .trailing))
            .padding(.horizontal, AgentFlowSpace.u3)
            .accessibilityElement(children: .ignore)
            .accessibilityLabel("음성 받아쓰기 중")
        }
    }

    private func controls(_ palette: ComposerVoicePalette) -> some View {
        HStack(spacing: AgentFlowSpace.u1) {
            Button(action: onCancel) {
                ComposerCircleFace(fill: palette.chip) {
                    ShellActionSymbol("xmark", size: AgentFlowTypeSize.xxs, weight: .regular)
                }
            }
            .accessibilityLabel("받아쓰기 취소")
            .accessibilityIdentifier("composer-voice-cancel")
            if typeSize.isAccessibilitySize {
                Spacer(minLength: 0)
            } else {
                status(palette)
            }
            if !finishing {
                Button { onFinish(false) } label: {
                    ComposerCircleFace(fill: palette.chip) {
                        ShellActionSymbol("stop.fill", size: AgentFlowTypeSize.xxxs, weight: .semibold)
                    }
                }
                .accessibilityLabel("녹음 정지 후 초안에 넣기")
                .accessibilityIdentifier("composer-voice-stop")
            }
            if running, let onStop {
                Button(action: onStop) {
                    ComposerCircleFace(fill: palette.fg) {
                        ShellActionSymbol("stop.fill", size: AgentFlowTypeSize.xxxs, weight: .semibold)
                            .foregroundStyle(palette.panel)
                    }
                }
                .disabled(stopping)
                .accessibilityLabel("멈추기")
                .accessibilityIdentifier("composer-stop-button")
            } else if !running && !finishing {
                Button { onFinish(true) } label: {
                    ComposerCircleFace(fill: palette.fg) {
                        ShellActionSymbol("arrow.up", size: AgentFlowTypeSize.body, weight: .medium)
                            .foregroundStyle(palette.panel)
                    }
                }
                .accessibilityLabel("받아쓴 내용과 초안 보내기")
                .accessibilityIdentifier("composer-voice-send")
            }
        }
    }
}

struct VoiceStatusBanner: View {
    @Environment(\.colorScheme) private var colorScheme
    let state: ComposerVoiceState
    let onOpenSettings: () -> Void
    let onDismiss: () -> Void

    var body: some View {
        if let message = state.bannerMessage {
            let palette = AgentFlowPalette.resolved(for: colorScheme)
            let shape = RoundedRectangle(cornerRadius: AgentFlowRadius.lg, style: .continuous)
            let accent = state.isErrorTone ? palette.failed : palette.fg3

            VStack(alignment: .trailing, spacing: AgentFlowSpace.u2) {
                HStack(spacing: AgentFlowSpace.u2) {
                    Image(systemName: "mic")
                        .font(.system(size: AgentFlowLegacyTypeSize.v14, weight: .semibold))
                        .foregroundStyle(accent)

                    Text(message)
                        .font(AgentFlowFont.xxs)
                        .foregroundStyle(palette.fg2)
                        .frame(maxWidth: .infinity, alignment: .leading)

                    Button(action: onDismiss) {
                        Image(systemName: "xmark")
                            .font(.system(size: AgentFlowTypeSize.xxxs, weight: .semibold))
                            .foregroundStyle(palette.fg3)
                            .frame(minWidth: 44, minHeight: 44)
                            .contentShape(Circle())
                    }
                    .buttonStyle(.plain)
                    .accessibilityLabel("안내 닫기")
                    .accessibilityIdentifier("composer-voice-dismiss")
                }

                if state.canOpenSettings {
                    Button(action: onOpenSettings) {
                        Text("설정 열기")
                    }
                    .buttonStyle(AchromaticPrimaryButtonStyle(fillsWidth: false))
                    .accessibilityLabel("설정 열기")
                    .accessibilityIdentifier("composer-voice-open-settings")
                }
            }
            .padding(.leading, AgentFlowSpace.u3)
            .padding(.trailing, AgentFlowSpace.u1)
            .padding(.vertical, AgentFlowSpace.u2)
            .background(shape.fill(palette.s2))
            .accessibilityElement(children: .contain)
            .accessibilityIdentifier("composer-voice-banner")
        }
    }
}
