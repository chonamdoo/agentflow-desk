import AVFoundation
import Foundation
import NaturalLanguage

struct Request: Decodable {
    let text: String
    let voice: String?
}

final class Speaker: NSObject, AVSpeechSynthesizerDelegate {
    private let synthesizer = AVSpeechSynthesizer()

    private func voice(for request: Request) -> AVSpeechSynthesisVoice? {
        if let wanted = request.voice,
           let match = AVSpeechSynthesisVoice.speechVoices().first(where: {
               $0.identifier == wanted || $0.name == wanted
           })
        {
            return match
        }
        guard let language = NLLanguageRecognizer.dominantLanguage(for: request.text)?.rawValue
        else { return nil }
        let current = AVSpeechSynthesisVoice.currentLanguageCode()
        if current.hasPrefix(language) { return AVSpeechSynthesisVoice(language: current) }
        return AVSpeechSynthesisVoice.speechVoices().first { $0.language.hasPrefix(language) }
    }

    func speak(_ request: Request) {
        let utterance = AVSpeechUtterance(string: request.text)
        utterance.voice = voice(for: request)
        synthesizer.delegate = self
        synthesizer.speak(utterance)
    }

    func speechSynthesizer(_: AVSpeechSynthesizer, didFinish _: AVSpeechUtterance) { exit(0) }
    func speechSynthesizer(_: AVSpeechSynthesizer, didCancel _: AVSpeechUtterance) { exit(1) }
}

guard let line = readLine(),
      let request = try? JSONDecoder().decode(Request.self, from: Data(line.utf8)),
      !request.text.isEmpty
else { exit(1) }
let speaker = Speaker()
DispatchQueue.global().async {
    while readLine() != nil {}
    exit(1)
}
speaker.speak(request)
RunLoop.main.run()
