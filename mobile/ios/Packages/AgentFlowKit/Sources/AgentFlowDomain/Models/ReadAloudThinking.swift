import Foundation

public enum ReadAloudThinking {
    private static let codeOrThinking =
        #"(```|~~~)[\s\S]*?\1|`[^`\n]*`|<(think|thinking)>[\s\S]*?(?:</\2>|\z)|</(?:think|thinking)>"#

    public static func removed(from markdown: String) -> String {
        guard let regex = try? NSRegularExpression(pattern: codeOrThinking) else { return markdown }
        let source = markdown as NSString
        var kept = ""
        var from = 0
        for match in regex.matches(in: markdown, range: NSRange(location: 0, length: source.length)) {
            kept += source.substring(with: NSRange(location: from, length: match.range.location - from))
            let found = source.substring(with: match.range)
            if found.hasPrefix("</") {
                kept = ""
            } else if found.hasPrefix("<") {
                kept += "\n"
            } else {
                kept += found
            }
            from = NSMaxRange(match.range)
        }
        return kept + source.substring(from: from)
    }
}
