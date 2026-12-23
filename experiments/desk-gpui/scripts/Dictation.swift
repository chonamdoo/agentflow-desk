import AVFoundation
import Foundation
import Speech

final class Dictation {
    private let engine = AVAudioEngine()
    private let request = SFSpeechAudioBufferRecognitionRequest()
    private var recognizer: SFSpeechRecognizer?
    private var task: SFSpeechRecognitionTask?
    private var stopping = false
    private var lastLevel = 0.0

    private func emit(_ event: [String: Any]) {
        guard var data = try? JSONSerialization.data(withJSONObject: event) else { exit(1) }
        data.append(10)
        FileHandle.standardOutput.write(data)
    }

    private func fail(_ code: String) -> Never {
        emit(["error": code])
        exit(1)
    }

    func start() {
        AVCaptureDevice.requestAccess(for: .audio) { allowed in
            DispatchQueue.main.async {
                guard allowed else { self.fail("permission") }
                SFSpeechRecognizer.requestAuthorization { status in
                    DispatchQueue.main.async {
                        guard status == .authorized else { self.fail("permission") }
                        self.record()
                    }
                }
            }
        }
    }

    private func recognizerLocale() -> Locale? {
        guard CommandLine.arguments.count > 1 else { return .current }
        let wanted = CommandLine.arguments[1].replacingOccurrences(of: "_", with: "-")
        let supported = SFSpeechRecognizer.supportedLocales()
        func tag(_ locale: Locale) -> String {
            locale.identifier.replacingOccurrences(of: "_", with: "-")
        }
        return supported.first { tag($0) == wanted }
            ?? supported.first { tag($0).hasPrefix("\(wanted)-") }
    }

    private func record() {
        guard let locale = recognizerLocale(),
              let recognizer = SFSpeechRecognizer(locale: locale),
              recognizer.supportsOnDeviceRecognition, recognizer.isAvailable
        else { fail("unsupported") }
        self.recognizer = recognizer
        request.requiresOnDeviceRecognition = true
        request.shouldReportPartialResults = false
        let input = engine.inputNode
        let format = input.outputFormat(forBus: 0)
        guard format.channelCount > 0, format.sampleRate > 0 else { fail("device") }
        input.installTap(onBus: 0, bufferSize: 2048, format: format) { [weak self] buffer, _ in
            guard let self = self else { return }
            self.request.append(buffer)
            let now = ProcessInfo.processInfo.systemUptime
            guard now - self.lastLevel > 0.08, let channel = buffer.floatChannelData?[0] else { return }
            self.lastLevel = now
            var peak: Float = 0
            for i in 0..<Int(buffer.frameLength) { peak = max(peak, abs(channel[i])) }
            let level = Int(min(1, sqrt(peak)) * 100)
            DispatchQueue.main.async {
                if !self.stopping { self.emit(["level": level]) }
            }
        }
        task = recognizer.recognitionTask(with: request) { result, error in
            DispatchQueue.main.async {
                if let result = result, result.isFinal {
                    if !self.stopping { self.stop(asDraft: true) }
                    self.emit(["text": result.bestTranscription.formattedString])
                    exit(0)
                }
                if error != nil { self.fail("recognition") }
            }
        }
        do {
            try engine.start()
            emit(["ready": true])
            DispatchQueue.main.asyncAfter(deadline: .now() + 60) {
                self.stop(asDraft: true)
            }
        } catch { fail("device") }
    }

    func stop(asDraft: Bool = false) {
        guard !stopping else { return }
        stopping = true
        if asDraft { emit(["draft": true]) }
        engine.stop()
        engine.inputNode.removeTap(onBus: 0)
        request.endAudio()
        DispatchQueue.main.asyncAfter(deadline: .now() + 12) { self.fail("timeout") }
    }
}

guard readLine() == "start" else { exit(1) }
let dictation = Dictation()
DispatchQueue.global().async {
    while let line = readLine() {
        guard line == "stop" else { exit(1) }
        DispatchQueue.main.async { dictation.stop() }
    }
    exit(1)
}
dictation.start()
dispatchMain()
