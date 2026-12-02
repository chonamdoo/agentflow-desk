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
        case .notDetermined:
            return .requestSpeechThenMicrophone
        case .granted:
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
        case .notDetermined:
            return .requestMicrophone
        case .granted:
            return .authorized
        }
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

#if os(iOS)
private enum SpeechPipelineFailure: Error, Sendable {
    case recognizerUnavailable
    case simulatorAudioUnavailable
    case audioSessionFailed
    case noAudioInput
    case engineStartFailed
}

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

private final class InterruptionObserverBox: @unchecked Sendable {
    private let token: NSObjectProtocol

    init(onInterruptionBegan: @escaping @Sendable () -> Void) {
        self.token = NotificationCenter.default.addObserver(
            forName: AVAudioSession.interruptionNotification,
            object: nil,
            queue: .main
        ) { notification in
            guard let rawType = notification.userInfo?[AVAudioSessionInterruptionTypeKey] as? UInt,
                  let type = AVAudioSession.InterruptionType(rawValue: rawType),
                  type == .began else {
                return
            }
            onInterruptionBegan()
        }
    }

    deinit {
        NotificationCenter.default.removeObserver(token)
    }
}

private enum VoiceAuthorizationBridge {
    static func currentSpeechStatus() -> VoiceAuthorizationStatus {
        mapSpeechStatus(SFSpeechRecognizer.authorizationStatus())
    }

    static func currentMicrophoneStatus() -> VoiceAuthorizationStatus {
        mapMicrophoneStatus(AVAudioApplication.shared.recordPermission)
    }

    static func requestSpeechStatus() async -> VoiceAuthorizationStatus {
        await withCheckedContinuation { continuation in
            SFSpeechRecognizer.requestAuthorization { status in
                continuation.resume(returning: mapSpeechStatus(status))
            }
        }
    }

    static func requestMicrophoneStatus() async -> VoiceAuthorizationStatus {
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

private final class SpeechAudioPipeline: @unchecked Sendable {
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

    private func startOnAudioQueue(
        token: UInt64,
        onTranscript: @escaping @Sendable (String, Bool, UInt64) -> Void,
        onError: @escaping @Sendable (String, Int) -> Void
    ) throws {
        stopOnAudioQueue(expectedToken: nil)

        let recognizer = SFSpeechRecognizer(locale: Locale.autoupdatingCurrent)
            ?? SFSpeechRecognizer(locale: Locale(identifier: "ko-KR"))
        guard let recognizer, recognizer.isAvailable else {
            throw SpeechPipelineFailure.recognizerUnavailable
        }

        #if targetEnvironment(simulator)
        _ = token
        throw SpeechPipelineFailure.simulatorAudioUnavailable
        #else
        let audioSession = AVAudioSession.sharedInstance()
        guard audioSession.isInputAvailable else {
            throw SpeechPipelineFailure.noAudioInput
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
            throw SpeechPipelineFailure.audioSessionFailed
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
            throw SpeechPipelineFailure.noAudioInput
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
            throw SpeechPipelineFailure.engineStartFailed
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

    private var sessionGate = VoiceSessionGate()
    private var permissionTask: Task<Void, Never>?
    #if os(iOS)
    private let pipeline = SpeechAudioPipeline()
    private var interruptionObserver: InterruptionObserverBox?
    #endif

    public init() {
        #if os(iOS)
        self.interruptionObserver = InterruptionObserverBox { [weak self] in
            Task { @MainActor [weak self] in
                self?.handleAudioInterruption()
            }
        }
        #endif
    }

    deinit {
        #if os(iOS)
        pipeline.stopAsync(expectedToken: nil)
        #endif
    }

    public func toggleListening(
        currentText: String,
        onEdit: @escaping @MainActor (String) -> Void
    ) {
        if state.isActive {
            stopListening()
            return
        }
        permissionTask?.cancel()
        let activeGeneration = sessionGate.beginSession(baseText: currentText)
        state = .starting

        #if os(iOS)
        permissionTask = Task { @MainActor [weak self] in
            guard let self else { return }
            await self.resolvePermissionsAndStart(generation: activeGeneration, onEdit: onEdit)
        }
        #else
        _ = activeGeneration
        _ = onEdit
        state = .unavailable(message: "이 기기에서는 음성 인식을 사용할 수 없어요.")
        #endif
    }

    public func stopListening() {
        permissionTask?.cancel()
        permissionTask = nil
        _ = sessionGate.invalidate()
        #if os(iOS)
        pipeline.stopAsync(expectedToken: nil)
        #endif
        if state.isActive {
            state = .idle()
        }
    }

    public func handleManualEdit(updatedText: String) {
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

    #if os(iOS)
    private func handleAudioInterruption() {
        guard state.isActive else { return }
        permissionTask?.cancel()
        permissionTask = nil
        _ = sessionGate.invalidate()
        pipeline.stopAsync(expectedToken: nil)
        state = .idle(notice: "다른 오디오가 시작되어 음성 입력을 멈췄어요.")
    }

    private func resolvePermissionsAndStart(
        generation: UInt64,
        onEdit: @escaping @MainActor (String) -> Void
    ) async {
        var speechStatus = VoiceAuthorizationBridge.currentSpeechStatus()
        var micStatus = VoiceAuthorizationBridge.currentMicrophoneStatus()

        switch VoicePermissionDecision.evaluate(speech: speechStatus, microphone: micStatus) {
        case .requestSpeechThenMicrophone:
            speechStatus = await VoiceAuthorizationBridge.requestSpeechStatus()
            guard !Task.isCancelled, sessionGate.isCurrent(generation: generation) else { return }
            if speechStatus != .granted {
                applyDecision(VoicePermissionDecision.evaluate(speech: speechStatus, microphone: micStatus))
                return
            }
            if micStatus == .notDetermined {
                micStatus = await VoiceAuthorizationBridge.requestMicrophoneStatus()
                guard !Task.isCancelled, sessionGate.isCurrent(generation: generation) else { return }
            }
        case .requestMicrophone:
            micStatus = await VoiceAuthorizationBridge.requestMicrophoneStatus()
            guard !Task.isCancelled, sessionGate.isCurrent(generation: generation) else { return }
        case .speechDenied(let message, let canOpenSettings),
             .microphoneDenied(let message, let canOpenSettings):
            state = .permissionDenied(message: message, canOpenSettings: canOpenSettings)
            return
        case .authorized:
            break
        }

        let finalDecision = VoicePermissionDecision.evaluate(speech: speechStatus, microphone: micStatus)
        guard finalDecision == .authorized else {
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
                return
            }
            state = .listening(partialText: "")
        } catch let failure as SpeechPipelineFailure {
            guard sessionGate.isCurrent(generation: generation) else { return }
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
            guard sessionGate.isCurrent(generation: generation) else { return }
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
        if let mergedText = update.mergedText {
            onEdit(mergedText)
        }
        if update.isFinal {
            pipeline.stopAsync(expectedToken: generation)
            state = .idle()
        } else {
            state = .listening(partialText: update.partialText)
        }
    }

    private func handleRecognitionError(domain: String, code: Int, generation: UInt64) {
        guard sessionGate.isCurrent(generation: generation) else { return }
        pipeline.stopAsync(expectedToken: generation)
        _ = sessionGate.invalidate()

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
    #endif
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
    let isListening: Bool
    let isDisabled: Bool
    let identifier: String
    let onTap: () -> Void

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let isDark = colorScheme == .dark
        let idleFill = isDark ? palette.s3 : palette.s2
        let activeLabel = isListening ? "음성 입력 중지" : "음성 입력 시작"

        Button(action: onTap) {
            ZStack {
                if isListening {
                    Circle()
                        .fill(palette.ember.opacity(0.22))
                        .frame(width: 40, height: 40)
                }
                Circle()
                    .fill(isListening ? palette.ember : idleFill)
                    .overlay {
                        if !isListening {
                            Circle().strokeBorder(palette.line, lineWidth: 1)
                        }
                    }
                    .frame(width: 34, height: 34)
                    .overlay {
                        Image(systemName: isListening ? "stop.fill" : "mic")
                            .font(.system(size: isListening ? 12 : 15, weight: .semibold))
                            .foregroundStyle(
                                isListening
                                    ? palette.emberInk
                                    : (isDisabled ? palette.fg4 : palette.fg2)
                            )
                    }
            }
            .frame(minWidth: 44, minHeight: 44)
            .contentShape(Circle())
        }
        .buttonStyle(TactilePillButtonStyle())
        .composerDisabled(isDisabled)
        .accessibilityLabel(activeLabel)
        .accessibilityValue(isListening ? "듣는 중" : "대기 중")
        .accessibilityAddTraits(isListening ? .isSelected : [])
        .accessibilityIdentifier(identifier)
    }
}

struct VoiceListeningStrip: View {
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    let onStop: () -> Void
    @State private var pulseExpanded = false

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let shape = RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous)

        HStack(spacing: AgentFlowSpace.u2) {
            Circle()
                .fill(palette.ember)
                .frame(width: 8, height: 8)
                .opacity(reduceMotion ? 1.0 : (pulseExpanded ? 0.35 : 1.0))
                .animation(
                    reduceMotion
                        ? nil
                        : .easeInOut(duration: 0.65).repeatForever(autoreverses: true),
                    value: pulseExpanded
                )

            Text("듣고 있어요…")
                .font(AgentFlowFont.ui)
                .foregroundStyle(palette.fg2)

            Spacer(minLength: 0)

            Button(action: onStop) {
                Text("중지")
                    .font(AgentFlowFont.ui.weight(.semibold))
                    .foregroundStyle(palette.ember)
                    .padding(.horizontal, AgentFlowSpace.u2)
                    .frame(minWidth: 44, minHeight: 44)
                    .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityLabel("음성 입력 중지")
            .accessibilityIdentifier("composer-voice-stop")
        }
        .padding(.leading, 10)
        .padding(.trailing, 2)
        .background(shape.fill(palette.sunk))
        .overlay(shape.strokeBorder(palette.ember.opacity(0.38), lineWidth: 1))
        .onAppear {
            pulseExpanded = !reduceMotion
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
            let accent = state.isErrorTone ? palette.failed : palette.ember
            let border = state.isErrorTone ? palette.failed.opacity(0.42) : palette.line2

            VStack(alignment: .trailing, spacing: AgentFlowSpace.u2) {
                HStack(spacing: AgentFlowSpace.u2) {
                    Image(systemName: "mic")
                        .font(.system(size: 14, weight: .semibold))
                        .foregroundStyle(accent)

                    Text(message)
                        .font(AgentFlowFont.xxs)
                        .foregroundStyle(palette.fg2)
                        .frame(maxWidth: .infinity, alignment: .leading)

                    Button(action: onDismiss) {
                        Image(systemName: "xmark")
                            .font(.system(size: 12, weight: .semibold))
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
                            .font(AgentFlowFont.ui.weight(.semibold))
                            .foregroundStyle(palette.emberInk)
                            .padding(.horizontal, 14)
                            .padding(.vertical, 8)
                            .background(Capsule(style: .continuous).fill(palette.ember))
                            .frame(minHeight: 44)
                            .contentShape(Capsule(style: .continuous))
                    }
                    .buttonStyle(TactilePillButtonStyle())
                    .accessibilityLabel("설정 열기")
                    .accessibilityIdentifier("composer-voice-open-settings")
                }
            }
            .padding(.leading, AgentFlowSpace.u3)
            .padding(.trailing, AgentFlowSpace.u1)
            .padding(.vertical, AgentFlowSpace.u2)
            .background(shape.fill(palette.s1))
            .overlay(shape.strokeBorder(border, lineWidth: 1))
            .accessibilityIdentifier("composer-voice-banner")
        }
    }
}
