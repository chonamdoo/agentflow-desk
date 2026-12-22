import AppKit

final class Chime: NSObject, NSSoundDelegate {
    func sound(_ sound: NSSound, didFinishPlaying flag: Bool) {
        exit(flag ? 0 : 1)
    }
}

let chime = Chime()
guard let sound = NSSound(named: "Glass") else { exit(1) }
sound.delegate = chime
guard sound.play() else { exit(1) }
DispatchQueue.main.asyncAfter(deadline: .now() + 5) { exit(1) }
RunLoop.main.run()
