import AgentFlowDomain
import SwiftUI

public struct A2UiCardView: View {
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.openURL) private var openURL
    private let surface: A2UiSurface
    private let isSubmitted: Bool
    private let isSending: Bool
    private let onReply: ((String) -> Void)?

    @State private var edits: [String: A2UiValue] = [:]
    @State private var page: Int
    @State private var isUnfolded = false
    @FocusState private var focusedInput: String?

    public init(
        surface: A2UiSurface, isSubmitted: Bool = false, isSending: Bool = false,
        initialPage: Int = 0, onReply: ((String) -> Void)? = nil
    ) {
        self.surface = surface
        self.isSubmitted = isSubmitted
        self.isSending = isSending
        self.onReply = onReply
        self._page = State(initialValue: initialPage)
    }

    static func choiceSymbol(multiple: Bool, isSelected: Bool) -> String {
        if multiple { return isSelected ? "checkmark.square.fill" : "square" }
        return isSelected ? "checkmark.circle.fill" : "circle"
    }

    private var palette: AgentFlowPalette { AgentFlowPalette.resolved(for: colorScheme) }
    private var isLocked: Bool { onReply == nil || isSubmitted || isSending }

    public var body: some View {
        let elements = A2UiCardDocument.elements(of: surface, edits: edits)
        let paging = A2UiCardPaging(elements: elements)
        let current = min(max(page, 0), max(paging.pages.count - 1, 0))
        VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
            if paging.pages.count > 1 {
                Text("\(current + 1)/\(paging.pages.count)")
                    .font(AgentFlowFont.xxs.monospacedDigit())
                    .foregroundStyle(palette.fg3)
                    .frame(maxWidth: .infinity, alignment: .trailing)
                    .accessibilityIdentifier("a2ui-page")
            }
            if current == 0 {
                ForEach(paging.heading) { element($0) }
                if let label = paging.foldLabel {
                    Button {
                        isUnfolded.toggle()
                    } label: {
                        HStack(spacing: AgentFlowSpace.u2) {
                            Text(isUnfolded ? "설명 접기" : label)
                                .font(AgentFlowFont.xxs.weight(.semibold))
                                .multilineTextAlignment(.leading)
                            Spacer(minLength: 0)
                            Image(systemName: isUnfolded ? "chevron.up" : "chevron.down")
                        }
                        .foregroundStyle(palette.fg2)
                        .frame(minHeight: GenUiFrameView.minimumTouchTargetHeight)
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .accessibilityIdentifier("a2ui-fold")
                    if isUnfolded {
                        ForEach(paging.folded) { element($0) }
                    }
                }
            }
            if paging.pages.indices.contains(current) {
                ForEach(paging.pages[current]) { element($0) }
            }
            if paging.pages.count > 1 {
                HStack(spacing: AgentFlowSpace.u2) {
                    if current > 0 {
                        Button("이전") {
                            focusedInput = nil
                            page = current - 1
                        }
                        .buttonStyle(SurfaceSecondaryButtonStyle())
                        .accessibilityIdentifier("a2ui-prev")
                    }
                    if current < paging.pages.count - 1 {
                        Button("다음") {
                            focusedInput = nil
                            page = current + 1
                        }
                        .buttonStyle(SurfaceSecondaryButtonStyle())
                        .accessibilityIdentifier("a2ui-next")
                    }
                }
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("a2ui-card")
    }

    private func element(_ element: A2UiCardElement) -> AnyView {
        switch element {
        case .text(_, let value, let variant):
            return AnyView(
                Text(value)
                    .font(font(for: variant))
                    .foregroundStyle(variant == "caption" ? palette.fg3 : palette.fg)
                    .fixedSize(horizontal: false, vertical: true)
            )
        case .icon(_, let name):
            return AnyView(
                Image(systemName: Self.symbol(name))
                    .font(AgentFlowFont.ui)
                    .foregroundStyle(palette.fg2)
                    .accessibilityLabel(name)
            )
        case .divider(_, let vertical):
            return AnyView(
                Rectangle()
                    .fill(palette.line2)
                    .frame(width: vertical ? AgentFlowBorder.hairline : nil, height: vertical ? nil : AgentFlowBorder.hairline)
                    .accessibilityHidden(true)
            )
        case .media(_, let media):
            return AnyView(mediaRow(media))
        case .progress(_, let label, let fraction):
            return AnyView(
                VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
                    HStack(alignment: .firstTextBaseline, spacing: AgentFlowSpace.u2) {
                        Text(label).font(AgentFlowFont.ui).foregroundStyle(palette.fg)
                        Spacer(minLength: 0)
                        Text("\(Int((fraction * 100).rounded()))%")
                            .font(AgentFlowFont.xxs.monospacedDigit())
                            .foregroundStyle(palette.fg3)
                    }
                    ProgressView(value: fraction)
                        .tint(palette.fg2)
                }
                .accessibilityElement(children: .combine)
            )
        case .input(let input):
            return AnyView(control(input))
        case .button(let button):
            return AnyView(replyButton(button))
        case .stack(_, let horizontal, let children):
            let column = VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                ForEach(children) { self.element($0) }
            }
            guard horizontal else { return AnyView(column) }
            return AnyView(
                ViewThatFits(in: .horizontal) {
                    HStack(alignment: .top, spacing: AgentFlowSpace.u2) {
                        ForEach(children) { child in
                            self.element(child)
                                .fixedSize(horizontal: child.isCompact, vertical: false)
                        }
                    }
                    .fixedSize(horizontal: false, vertical: true)
                    column
                }
            )
        }
    }

    private func mediaRow(_ media: A2UiCardMedia) -> some View {
        let name: String
        let symbol: String
        switch media.kind {
        case .image: (name, symbol) = ("그림", "photo")
        case .video: (name, symbol) = ("영상", "play.rectangle")
        case .audio: (name, symbol) = ("소리", "waveform")
        }
        return Button {
            if let link = media.link { openURL(link) }
        } label: {
            HStack(spacing: AgentFlowSpace.u2) {
                Image(systemName: symbol).foregroundStyle(palette.fg2)
                Text(media.title.isEmpty ? name : "\(name) · \(media.title)")
                    .font(AgentFlowFont.ui)
                    .foregroundStyle(palette.fg)
                    .multilineTextAlignment(.leading)
                Spacer(minLength: 0)
                if media.link != nil {
                    Image(systemName: "arrow.up.right").foregroundStyle(palette.fg3)
                }
            }
            .padding(.horizontal, AgentFlowSpace.u3)
            .frame(minHeight: GenUiFrameView.minimumTouchTargetHeight)
            .background(RoundedRectangle(cornerRadius: AgentFlowRadius.sm, style: .continuous).fill(palette.s2))
        }
        .buttonStyle(.plain)
        .disabled(media.link == nil)
        .accessibilityIdentifier("a2ui-media-\(name)")
    }

    private func control(_ input: A2UiCardInput) -> some View {
        VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
            if !input.label.isEmpty && input.kind != .toggle {
                Text(input.label).font(AgentFlowFont.xxs).foregroundStyle(palette.fg3)
            }
            switch input.kind {
            case .text(let multiline):
                TextField(
                    input.label,
                    text: Binding(
                        get: { A2UiExpression.string(input.value) },
                        set: { if !isLocked { edits[input.key] = .string($0) } }
                    ),
                    prompt: Text(input.placeholder).foregroundStyle(palette.fg4),
                    axis: multiline ? .vertical : .horizontal
                )
                .focused($focusedInput, equals: input.id)
                .textFieldStyle(.plain)
                .foregroundStyle(palette.fg)
                .padding(.horizontal, AgentFlowSpace.u3)
                .frame(minHeight: GenUiFrameView.minimumTouchTargetHeight)
                .background(RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous).fill(palette.sunk))
                .overlay(
                    RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous)
                        .strokeBorder(palette.line, lineWidth: AgentFlowBorder.hairline)
                )
                .disabled(isLocked)
                .accessibilityIdentifier("a2ui-input-\(input.id)")
            case .toggle:
                Toggle(isOn: Binding(
                    get: { input.value == .bool(true) },
                    set: { edits[input.key] = .bool($0) }
                )) {
                    Text(input.label).font(AgentFlowFont.ui).foregroundStyle(palette.fg)
                }
                .tint(palette.fg2)
                .frame(minHeight: GenUiFrameView.minimumTouchTargetHeight)
                .disabled(isLocked)
                .accessibilityIdentifier("a2ui-input-\(input.id)")
            case .slider(let minimum, let maximum, let step):
                let current = min(max(A2UiExpression.number(input.value, model: [:]) ?? minimum, minimum), maximum)
                HStack(spacing: AgentFlowSpace.u2) {
                    Slider(
                        value: Binding(get: { current }, set: { edits[input.key] = .number($0) }),
                        in: minimum...maximum, step: step
                    )
                    .tint(palette.fg2)
                    .accessibilityIdentifier("a2ui-input-\(input.id)")
                    Text(A2UiExpression.canonical(current))
                        .font(AgentFlowFont.xxs.monospacedDigit())
                        .foregroundStyle(palette.fg)
                }
                .frame(minHeight: GenUiFrameView.minimumTouchTargetHeight)
                .disabled(isLocked)
            case .choice(let options, let multiple):
                ForEach(options) { option in
                    let isSelected = input.selectedIds.contains(option.id)
                    Button {
                        if multiple {
                            let kept = isSelected
                                ? input.selectedIds.filter { $0 != option.id }
                                : input.selectedIds + [option.id]
                            edits[input.key] = .array(kept.map { .string($0) })
                        } else {
                            edits[input.key] = .string(option.id)
                        }
                    } label: {
                        HStack(alignment: .top, spacing: AgentFlowSpace.u2) {
                            VStack(alignment: .leading, spacing: AgentFlowSpace.u0_5) {
                                HStack(spacing: AgentFlowSpace.u1_5) {
                                    Text(option.label)
                                        .font(AgentFlowFont.ui)
                                        .foregroundStyle(palette.fg)
                                        .multilineTextAlignment(.leading)
                                    if option.recommended {
                                        Text("추천")
                                            .font(AgentFlowFont.xxxs)
                                            .foregroundStyle(palette.fg2)
                                            .padding(.horizontal, AgentFlowSpace.u2)
                                            .padding(.vertical, AgentFlowSpace.u0_5)
                                            .background(Capsule(style: .continuous).fill(palette.hov))
                                    }
                                }
                                if let description = option.description, !description.isEmpty {
                                    Text(description)
                                        .font(AgentFlowFont.xxs)
                                        .foregroundStyle(palette.fg3)
                                        .lineLimit(1)
                                        .truncationMode(.tail)
                                }
                            }
                            Spacer(minLength: 0)
                            Image(systemName: Self.choiceSymbol(multiple: multiple, isSelected: isSelected))
                                .foregroundStyle(isSelected ? palette.fg : palette.fg4)
                        }
                        .padding(.horizontal, AgentFlowSpace.u3)
                        .padding(.vertical, AgentFlowSpace.u2)
                        .frame(minHeight: GenUiFrameView.minimumTouchTargetHeight)
                        .background(
                            RoundedRectangle(cornerRadius: AgentFlowRadius.sm, style: .continuous)
                                .fill(isSelected ? palette.s3 : palette.s2)
                        )
                    }
                    .buttonStyle(.plain)
                    .disabled(isLocked)
                    .accessibilityAddTraits(isSelected ? .isSelected : [])
                    .accessibilityIdentifier("a2ui-option-\(option.id)")
                }
            case .dateTime(let date, let time):
                dateControl(input, date: date, time: time)
            }
        }
    }

    private func dateControl(_ input: A2UiCardInput, date: Bool, time: Bool) -> some View {
        let formatter = DateFormatter()
        formatter.locale = Locale(identifier: "en_US_POSIX")
        formatter.dateFormat = date && time ? "yyyy-MM-dd'T'HH:mm" : (time ? "HH:mm" : "yyyy-MM-dd")
        let stored = A2UiExpression.string(input.value)
        var components: DatePickerComponents = []
        if date { components.insert(.date) }
        if time { components.insert(.hourAndMinute) }
        return DatePicker(
            input.label,
            selection: Binding(
                get: { formatter.date(from: String(stored.prefix(formatter.dateFormat.filter { $0 != "'" }.count))) ?? Date() },
                set: { edits[input.key] = .string(formatter.string(from: $0)) }
            ),
            displayedComponents: components
        )
        .labelsHidden()
        .frame(minHeight: GenUiFrameView.minimumTouchTargetHeight)
        .disabled(isLocked)
        .accessibilityIdentifier("a2ui-input-\(input.id)")
    }

    @ViewBuilder
    private func replyButton(_ button: A2UiCardButton) -> some View {
        let action = Button {
            guard !isLocked,
                  let message = A2UiCardDocument.reply(buttonId: button.id, surface: surface, edits: edits) else { return }
            focusedInput = nil
            onReply?(message)
        } label: {
            Text(button.label)
                .multilineTextAlignment(.center)
                .frame(maxWidth: .infinity)
        }
        .disabled(isLocked || !button.isEnabled)
        .accessibilityIdentifier("a2ui-button-\(button.id)")
        if button.isPrimary {
            action.buttonStyle(AchromaticPrimaryButtonStyle())
        } else {
            action.buttonStyle(SurfaceSecondaryButtonStyle())
        }
    }

    private func font(for variant: String) -> Font {
        switch variant {
        case "h1", "h2": return AgentFlowFont.title
        case "h3", "h4", "h5": return AgentFlowFont.ui.weight(.semibold)
        case "caption": return AgentFlowFont.xxs
        default: return AgentFlowFont.ui
        }
    }

    static func symbol(_ name: String) -> String {
        let symbols = [
            "info": "info.circle", "check": "checkmark", "clock": "clock", "star": "star",
            "warning": "exclamationmark.triangle", "error": "xmark.circle", "close": "xmark",
            "add": "plus", "search": "magnifyingglass", "settings": "gearshape", "person": "person",
            "folder": "folder", "mail": "envelope", "calendarToday": "calendar", "arrowForward": "arrow.right",
            "arrowBack": "arrow.left", "edit": "pencil", "delete": "trash", "download": "arrow.down.circle",
            "upload": "arrow.up.circle", "home": "house", "lock": "lock", "link": "link", "play": "play"
        ]
        return symbols[name] ?? "circle"
    }
}

private extension A2UiCardElement {
    var isCompact: Bool {
        switch self {
        case .icon, .divider: return true
        default: return false
        }
    }
}
