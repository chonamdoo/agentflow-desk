import Foundation

public enum A2UiButtonCopy {
    static let substringWords = [
        "approve", "allow", "grant permission", "install now",
        "승인", "허용", "권한 부여", "권한 허용", "설치 승인", "자동 설치"
    ]
    static let exactWords: Set<String> = ["확인", "confirm", "확인하기", "확인했어요", "확인함", "confirmed"]
    private static let punctuation = CharacterSet(charactersIn: ".!?,:;…()[]\"'").union(.whitespacesAndNewlines)

    public static func normalized(_ text: String) -> String {
        var visible = String.UnicodeScalarView()
        for scalar in text.unicodeScalars {
            if scalar.properties.isDefaultIgnorableCodePoint { continue }
            if scalar.properties.generalCategory == .control && !scalar.properties.isWhitespace { continue }
            visible.append(scalar)
        }
        return String(visible)
            .precomposedStringWithCompatibilityMapping
            .lowercased()
            .split(whereSeparator: \.isWhitespace)
            .joined(separator: " ")
    }

    public static func isBlocked(_ label: String) -> Bool {
        let text = normalized(label)
        if substringWords.contains(where: { text.contains($0) }) { return true }
        return exactWords.contains(text.trimmingCharacters(in: punctuation))
    }
}
