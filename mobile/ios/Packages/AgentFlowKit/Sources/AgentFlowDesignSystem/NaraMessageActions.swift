import AgentFlowDomain
import Observation
import SwiftUI
#if canImport(UIKit)
import UIKit
#elseif canImport(AppKit)
import AppKit
#endif

public struct NaraClipboardOutcome: Sendable, Equatable {
    public let ok: Bool
    public let message: String

    public init(ok: Bool, message: String) {
        self.ok = ok
        self.message = message
    }

    public static let success = NaraClipboardOutcome(ok: true, message: "복사했어요.")
    public static let failedPermission = NaraClipboardOutcome(ok: false, message: "복사하지 못했어요. 권한을 확인해 주세요.")
    public static let unavailable = NaraClipboardOutcome(ok: false, message: "이 화면에서는 복사할 수 없어요.")
}

@MainActor
public enum NaraClipboard {
    public static func copy(_ value: String) -> NaraClipboardOutcome {
        let trimmed = value.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else {
            return .unavailable
        }
        #if os(iOS)
        let pasteboard = UIPasteboard.general
        let previousCount = pasteboard.changeCount
        pasteboard.string = value
        if pasteboard.changeCount != previousCount {
            return .success
        }
        return .failedPermission
        #elseif os(macOS)
        let pasteboard = NSPasteboard.general
        pasteboard.clearContents()
        return pasteboard.setString(value, forType: .string) ? .success : .failedPermission
        #else
        return .unavailable
        #endif
    }
}

public enum NaraMessageActionPolicy {
    public static let maxQuoteChars = 16_000
    public static let sentIconSize: CGFloat = 14
    public static let toastDurationMs = 2_200
    public static let copiedResetMs = 2_000
    public static let compactLandscapeMaxHeight: CGFloat = 460

    public static func hasCopyableUserText(
        rawText: String?,
        hasAttachments: Bool,
        content: String
    ) -> Bool {
        userCopyText(rawText: rawText, hasAttachments: hasAttachments, content: content) != nil
    }

    public static func userCopyText(
        rawText: String?,
        hasAttachments: Bool,
        content: String
    ) -> String? {
        if let rawText {
            let trimmedRaw = rawText.trimmingCharacters(in: .whitespacesAndNewlines)
            if !trimmedRaw.isEmpty {
                return trimmedRaw
            }
            if hasAttachments {
                return nil
            }
        }
        if hasAttachments {
            return nil
        }
        let trimmedContent = content.trimmingCharacters(in: .whitespacesAndNewlines)
        return trimmedContent.isEmpty ? nil : trimmedContent
    }

    public static func formatQuoteBlock(_ phrase: String, maxChars: Int = maxQuoteChars) -> String {
        let trimmed = phrase.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return "" }
        let kept = trimmed.count > maxChars ? String(trimmed.prefix(maxChars)) + "…" : trimmed
        return kept
            .replacingOccurrences(of: "\r\n", with: "\n")
            .replacingOccurrences(of: "\r", with: "\n")
            .split(separator: "\n", omittingEmptySubsequences: false)
            .map { "> \($0)" }
            .joined(separator: "\n")
    }

    public static func combineQuotedDraft(quote: String?, draft: String) -> String {
        guard let quote else { return draft }
        let block = formatQuoteBlock(quote)
        guard !block.isEmpty else { return draft }
        let trimmedDraft = draft.trimmingCharacters(in: .whitespacesAndNewlines)
        return trimmedDraft.isEmpty ? block : "\(block)\n\n\(trimmedDraft)"
    }

    public static func combineSideChatQuestion(quote: String?, question: String) -> String {
        combineQuotedDraft(quote: quote, draft: question)
    }

    public static func shouldDismissSideChat(
        activeAlertPresent: Bool,
        topOverlayId: String?,
        sideChatSheetId: String
    ) -> Bool {
        if activeAlertPresent {
            return false
        }
        if let topOverlayId, topOverlayId != sideChatSheetId {
            return false
        }
        return true
    }

    public static func isCompactHeight(_ height: CGFloat) -> Bool {
        height > 0 && height <= compactLandscapeMaxHeight
    }
}

public enum NaraMessageToastTone: Sendable, Equatable {
    case ok
    case error
}

public struct NaraMessageToastPayload: Identifiable, Sendable, Equatable {
    public let id: UUID
    public let message: String
    public let tone: NaraMessageToastTone

    public init(id: UUID = UUID(), message: String, tone: NaraMessageToastTone = .ok) {
        self.id = id
        self.message = message
        self.tone = tone
    }
}

@MainActor
@Observable
public final class NaraMessageToastState {
    public private(set) var current: NaraMessageToastPayload?
    private var dismissTask: Task<Void, Never>?

    public init() {}

    public func show(_ message: String, tone: NaraMessageToastTone = .ok) {
        let trimmed = message.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return }
        dismissTask?.cancel()
        let payload = NaraMessageToastPayload(message: trimmed, tone: tone)
        current = payload
        #if os(iOS)
        UIAccessibility.post(notification: .announcement, argument: trimmed)
        #endif
        dismissTask = Task { @MainActor [weak self] in
            try? await Task.sleep(for: .milliseconds(NaraMessageActionPolicy.toastDurationMs))
            guard !Task.isCancelled, self?.current?.id == payload.id else { return }
            self?.current = nil
        }
    }

    public func show(_ outcome: NaraClipboardOutcome) {
        show(outcome.message, tone: outcome.ok ? .ok : .error)
    }

    public func dismiss() {
        dismissTask?.cancel()
        dismissTask = nil
        current = nil
    }
}

public struct NaraMessageToastModifier: ViewModifier {
    @Environment(\.colorScheme) private var colorScheme
    private let state: NaraMessageToastState
    private let bottomOffset: CGFloat

    public init(state: NaraMessageToastState, bottomOffset: CGFloat = AgentFlowSpace.u2) {
        self.state = state
        self.bottomOffset = bottomOffset
    }

    public func body(content: Content) -> some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        content.overlay(alignment: .bottom) {
            if let toast = state.current {
                Text(verbatim: toast.message)
                    .font(AgentFlowFont.xxs.weight(.medium))
                    .foregroundStyle(toast.tone == .error ? palette.bg : palette.actionInk)
                    .lineLimit(2)
                    .multilineTextAlignment(.center)
                    .padding(.horizontal, AgentFlowSpace.u3_5)
                    .padding(.vertical, AgentFlowSpace.u2)
                    .background(
                        RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous)
                            .fill(toast.tone == .error ? palette.failed : palette.action)
                    )
                    .padding(.horizontal, AgentFlowSpace.u4)
                    .padding(.bottom, bottomOffset)
                    .allowsHitTesting(false)
                    .accessibilityElement(children: .ignore)
                    .accessibilityLabel(toast.message)
                    .accessibilityIdentifier("nara-message-toast")
            }
        }
    }
}

public extension View {
    func naraMessageToast(_ state: NaraMessageToastState, bottomOffset: CGFloat = AgentFlowSpace.u2) -> some View {
        modifier(NaraMessageToastModifier(state: state, bottomOffset: bottomOffset))
    }
}

public struct NaraSentMessageCopyButton: View {
    @Environment(\.colorScheme) private var colorScheme
    @State private var copied = false
    @State private var resetTask: Task<Void, Never>?

    private let text: String
    private let copyAction: @MainActor (String) -> NaraClipboardOutcome
    private let onOutcome: @MainActor (NaraClipboardOutcome) -> Void

    public init(
        text: String,
        copyAction: @escaping @MainActor (String) -> NaraClipboardOutcome = { NaraClipboard.copy($0) },
        onOutcome: @escaping @MainActor (NaraClipboardOutcome) -> Void
    ) {
        self.text = text
        self.copyAction = copyAction
        self.onOutcome = onOutcome
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        Button {
            let outcome = copyAction(text)
            onOutcome(outcome)
            guard outcome.ok else {
                copied = false
                resetTask?.cancel()
                return
            }
            copied = true
            resetTask?.cancel()
            resetTask = Task { @MainActor in
                try? await Task.sleep(for: .milliseconds(NaraMessageActionPolicy.copiedResetMs))
                guard !Task.isCancelled else { return }
                copied = false
            }
        } label: {
            Image(systemName: copied ? "checkmark" : "doc.on.doc")
                .font(.system(size: NaraMessageActionPolicy.sentIconSize, weight: .regular))
                .foregroundStyle(palette.fg3)
                .frame(
                    width: AgentFlowLayout.controlMinHeight,
                    height: AgentFlowLayout.controlMinHeight,
                    alignment: .center
                )
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(copied ? "복사됨" : "보낸 메시지 복사")
        .accessibilityIdentifier("sent-msg-copy-button")
        .onDisappear {
            resetTask?.cancel()
            resetTask = nil
        }
    }
}

public struct NaraComposerQuoteChip: View {
    @Environment(\.colorScheme) private var colorScheme
    private let quote: String
    private let isCompact: Bool
    private let onRemove: () -> Void

    public init(
        quote: String,
        isCompact: Bool = false,
        onRemove: @escaping () -> Void
    ) {
        self.quote = quote
        self.isCompact = isCompact
        self.onRemove = onRemove
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let shape = RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous)
        HStack(alignment: .top, spacing: AgentFlowSpace.u2) {
            Rectangle()
                .fill(palette.accent)
                .frame(width: 2)
                .padding(.vertical, AgentFlowSpace.u0_5)
            VStack(alignment: .leading, spacing: AgentFlowSpace.u0_5) {
                Text("인용")
                    .font(AgentFlowFont.xxxs.weight(.semibold))
                    .foregroundStyle(palette.fg3)
                Text(verbatim: quote)
                    .font(AgentFlowFont.xxs)
                    .foregroundStyle(palette.fg)
                    .lineLimit(isCompact ? 2 : 3)
                    .frame(maxWidth: .infinity, alignment: .leading)
            }
            Button(action: onRemove) {
                Image(systemName: "xmark")
                    .font(.system(size: NaraMessageActionPolicy.sentIconSize, weight: .semibold))
                    .foregroundStyle(palette.fg3)
                    .frame(width: AgentFlowLayout.controlMinHeight, height: AgentFlowLayout.controlMinHeight)
                    .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityLabel("인용 빼기")
            .accessibilityIdentifier("composer-quote-remove-button")
        }
        .padding(.leading, AgentFlowSpace.u2_5)
        .padding(.vertical, isCompact ? AgentFlowSpace.u1_5 : AgentFlowSpace.u2)
        .padding(.trailing, AgentFlowSpace.u1)
        .background(shape.fill(palette.s1))
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("composer-quote-chip")
    }
}

public struct NaraSideChatQuoteBox: View {
    @Environment(\.colorScheme) private var colorScheme
    private let quote: String
    private let isCompact: Bool

    public init(quote: String, isCompact: Bool = false) {
        self.quote = quote
        self.isCompact = isCompact
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let shape = RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous)
        HStack(alignment: .top, spacing: AgentFlowSpace.u2) {
            Rectangle()
                .fill(palette.accent)
                .frame(width: 2)
                .padding(.vertical, AgentFlowSpace.u0_5)
            VStack(alignment: .leading, spacing: AgentFlowSpace.u0_5) {
                Text("선택한 구절")
                    .font(AgentFlowFont.xxxs.weight(.semibold))
                    .foregroundStyle(palette.fg3)
                Text(verbatim: quote)
                    .font(AgentFlowFont.xxs)
                    .foregroundStyle(palette.fg)
                    .lineLimit(isCompact ? 2 : 3)
                    .frame(maxWidth: .infinity, alignment: .leading)
            }
        }
        .padding(.horizontal, AgentFlowSpace.u2_5)
        .padding(.vertical, isCompact ? AgentFlowSpace.u1_5 : AgentFlowSpace.u2)
        .background(shape.fill(palette.s1))
        .accessibilityElement(children: .combine)
        .accessibilityIdentifier("side-chat-quote-box")
    }
}

public struct NaraSelectableAnswerText: View {
    @Environment(\.colorScheme) private var colorScheme
    private let text: String
    private let font: Font
    private let color: Color?
    private let lineSpacing: CGFloat
    private let highlightsMentions: Bool
    private let onQuoteSelection: ((String) -> Void)?
    private let onSideChatSelection: ((String) -> Void)?
    private let onSelectionChanged: ((String?) -> Void)?

    public init(
        _ text: String,
        font: Font = AgentFlowFont.body,
        color: Color? = nil,
        lineSpacing: CGFloat = AgentFlowSpace.u1,
        highlightsMentions: Bool = false,
        onQuoteSelection: ((String) -> Void)? = nil,
        onSideChatSelection: ((String) -> Void)? = nil,
        onSelectionChanged: ((String?) -> Void)? = nil
    ) {
        self.text = UnicodeSafeText.preserveTranscriptBlock(text)
        self.font = font
        self.color = color
        self.lineSpacing = lineSpacing
        self.highlightsMentions = highlightsMentions
        self.onQuoteSelection = onQuoteSelection
        self.onSideChatSelection = onSideChatSelection
        self.onSelectionChanged = onSelectionChanged
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        #if os(iOS)
        if onQuoteSelection != nil || onSideChatSelection != nil || onSelectionChanged != nil {
            NaraSelectableUITextView(
                text: text,
                palette: palette,
                textColor: color ?? palette.fg,
                lineSpacing: lineSpacing,
                highlightsMentions: highlightsMentions,
                isMonospaced: font == AgentFlowFont.monoSmall,
                onQuoteSelection: onQuoteSelection,
                onSideChatSelection: onSideChatSelection,
                onSelectionChanged: onSelectionChanged
            )
            .frame(maxWidth: .infinity, alignment: .leading)
        } else {
            MarkdownText(
                text,
                font: font,
                color: color,
                lineSpacing: lineSpacing,
                highlightsMentions: highlightsMentions
            )
            .textSelection(.enabled)
        }
        #else
        MarkdownText(
            text,
            font: font,
            color: color,
            lineSpacing: lineSpacing,
            highlightsMentions: highlightsMentions
        )
        .textSelection(.enabled)
        #endif
    }
}

#if os(iOS)
private struct NaraSelectableUITextView: UIViewRepresentable {
    let text: String
    let palette: AgentFlowPalette
    let textColor: Color
    let lineSpacing: CGFloat
    let highlightsMentions: Bool
    let isMonospaced: Bool
    let onQuoteSelection: ((String) -> Void)?
    let onSideChatSelection: ((String) -> Void)?
    let onSelectionChanged: ((String?) -> Void)?

    func makeCoordinator() -> Coordinator {
        Coordinator(parent: self)
    }

    func makeUIView(context: Context) -> UITextView {
        let textView = UITextView()
        textView.backgroundColor = .clear
        textView.isEditable = false
        textView.isSelectable = true
        textView.isScrollEnabled = false
        textView.textContainerInset = .zero
        textView.textContainer.lineFragmentPadding = 0
        textView.adjustsFontForContentSizeCategory = true
        textView.dataDetectorTypes = []
        textView.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        textView.delegate = context.coordinator
        textView.attributedText = buildAttributedText()
        return textView
    }

    func updateUIView(_ uiView: UITextView, context: Context) {
        context.coordinator.parent = self
        let nextAttributed = buildAttributedText()
        if uiView.attributedText.string != nextAttributed.string || context.coordinator.lastTextKey != styleKey {
            let selected = uiView.selectedRange
            uiView.attributedText = nextAttributed
            if selected.location != NSNotFound && NSMaxRange(selected) <= uiView.attributedText.length {
                uiView.selectedRange = selected
            }
            context.coordinator.lastTextKey = styleKey
        }
    }

    func sizeThatFits(_ proposal: ProposedViewSize, uiView: UITextView, context: Context) -> CGSize? {
        let width = proposal.width ?? uiView.bounds.width
        guard width > 0 else { return nil }
        let fitting = uiView.sizeThatFits(CGSize(width: width, height: .greatestFiniteMagnitude))
        return CGSize(width: width, height: ceil(fitting.height))
    }

    private var styleKey: String {
        "\(isMonospaced)-\(highlightsMentions)-\(lineSpacing)-\(text.hashValue)"
    }

    private func buildAttributedText() -> NSAttributedString {
        let baseFont: UIFont = isMonospaced
            ? UIFont.monospacedSystemFont(ofSize: AgentFlowTypeSize.xxxs, weight: .medium)
            : UIFont.preferredFont(forTextStyle: .callout)
        let boldFont: UIFont = isMonospaced
            ? UIFont.monospacedSystemFont(ofSize: AgentFlowTypeSize.xxxs, weight: .bold)
            : UIFont.systemFont(ofSize: baseFont.pointSize, weight: .bold)
        let codeFont = UIFont.monospacedSystemFont(ofSize: max(12, baseFont.pointSize - 1), weight: .regular)
        let fgUIColor = UIColor(textColor)
        let codeBg = UIColor(palette.s2)
        let accentUIColor = UIColor(palette.running)
        let paragraph = NSMutableParagraphStyle()
        paragraph.lineSpacing = lineSpacing

        let blocks = MarkdownBlockParser.parse(text)
        let output = NSMutableAttributedString()

        func appendInline(_ raw: String, forceBold: Bool = false) {
            let spans = MarkdownInlineParser.spans(raw, highlightsMentions: highlightsMentions)
            for span in spans {
                var attrs: [NSAttributedString.Key: Any] = [
                    .font: span.isCode ? codeFont : ((forceBold || span.isBold) ? boldFont : baseFont),
                    .foregroundColor: (span.isMention || span.linkURL != nil) ? accentUIColor : fgUIColor,
                    .paragraphStyle: paragraph
                ]
                if span.isCode {
                    attrs[.backgroundColor] = codeBg
                }
                if let url = span.linkURL {
                    attrs[.link] = url
                    attrs[.underlineStyle] = NSUnderlineStyle.single.rawValue
                }
                output.append(NSAttributedString(string: span.text, attributes: attrs))
            }
        }

        for (index, block) in blocks.enumerated() {
            if index > 0 {
                output.append(NSAttributedString(string: "\n\n", attributes: [.font: baseFont, .paragraphStyle: paragraph]))
            }
            switch block {
            case .paragraph(let content):
                appendInline(content)
            case .heading(_, let content):
                appendInline(content, forceBold: true)
            case .list(let items):
                for (itemIndex, item) in items.enumerated() {
                    if itemIndex > 0 {
                        output.append(NSAttributedString(string: "\n", attributes: [.font: baseFont, .paragraphStyle: paragraph]))
                    }
                    let indent = String(repeating: "  ", count: item.depth)
                    output.append(NSAttributedString(string: "\(indent)\(item.marker) ", attributes: [.font: baseFont, .foregroundColor: fgUIColor, .paragraphStyle: paragraph]))
                    appendInline(item.text)
                }
            case .table(let header, let rows):
                let headerLine = header.joined(separator: " | ")
                if !headerLine.isEmpty {
                    appendInline(headerLine, forceBold: true)
                }
                for row in rows {
                    output.append(NSAttributedString(string: "\n", attributes: [.font: baseFont, .paragraphStyle: paragraph]))
                    appendInline(row.joined(separator: " | "))
                }
            case .code(let code):
                let codeAttrs: [NSAttributedString.Key: Any] = [
                    .font: codeFont,
                    .foregroundColor: fgUIColor,
                    .backgroundColor: codeBg,
                    .paragraphStyle: paragraph
                ]
                output.append(NSAttributedString(string: code, attributes: codeAttrs))
            }
        }
        return output
    }

    @MainActor
    final class Coordinator: NSObject, UITextViewDelegate {
        var parent: NaraSelectableUITextView
        var lastTextKey: String = ""

        init(parent: NaraSelectableUITextView) {
            self.parent = parent
        }

        private func selectedSubstring(in textView: UITextView, range: NSRange) -> String? {
            guard range.location != NSNotFound, range.length > 0 else { return nil }
            let full = textView.attributedText.string as NSString
            guard NSMaxRange(range) <= full.length else { return nil }
            let raw = full.substring(with: range).trimmingCharacters(in: .whitespacesAndNewlines)
            return raw.isEmpty ? nil : raw
        }

        func textViewDidChangeSelection(_ textView: UITextView) {
            parent.onSelectionChanged?(selectedSubstring(in: textView, range: textView.selectedRange))
        }

        func textView(
            _ textView: UITextView,
            editMenuForTextIn range: NSRange,
            suggestedActions: [UIMenuElement]
        ) -> UIMenu? {
            guard let phrase = selectedSubstring(in: textView, range: range) else {
                return UIMenu(children: suggestedActions)
            }
            var customActions: [UIMenuElement] = []
            if let onQuote = parent.onQuoteSelection {
                customActions.append(
                    UIAction(title: "인용", image: UIImage(systemName: "text.quote")) { [weak textView] _ in
                        textView?.selectedTextRange = nil
                        onQuote(phrase)
                    }
                )
            }
            if let onSideChat = parent.onSideChatSelection {
                customActions.append(
                    UIAction(title: "사이드 채팅에서 질문", image: UIImage(systemName: "arrow.branch")) { [weak textView] _ in
                        textView?.selectedTextRange = nil
                        onSideChat(phrase)
                    }
                )
            }
            guard !customActions.isEmpty else {
                return UIMenu(children: suggestedActions)
            }
            let primaryMenu = UIMenu(title: "", options: .displayInline, children: customActions)
            return UIMenu(children: [primaryMenu] + suggestedActions)
        }
    }
}
#endif
