import Foundation

public struct A2UiCardChoice: Identifiable, Equatable, Sendable {
    public let id: String
    public let label: String
    public let description: String?
    public let recommended: Bool

    public init(id: String, label: String, description: String? = nil, recommended: Bool = false) {
        self.id = id
        self.label = label
        self.description = description
        self.recommended = recommended
    }
}

public struct A2UiCardInput: Identifiable, Equatable, Sendable {
    public enum Kind: Equatable, Sendable {
        case text(multiline: Bool)
        case toggle
        case slider(minimum: Double, maximum: Double, step: Double)
        case choice(options: [A2UiCardChoice], multiple: Bool)
        case dateTime(date: Bool, time: Bool)
    }

    public let id: String
    public let key: String
    public let label: String
    public let placeholder: String
    public let kind: Kind
    public let value: A2UiValue?

    public var selectedIds: [String] {
        switch value {
        case .array(let items)?: return items.map { A2UiExpression.string($0) }.filter { !$0.isEmpty }
        default:
            let single = A2UiExpression.string(value)
            return single.isEmpty ? [] : [single]
        }
    }

    public var answer: String {
        switch kind {
        case .toggle:
            if case .bool(let flag)? = value { return flag ? "예" : "아니요" }
            return "아니요"
        case .choice(let options, _):
            let selected = Set(selectedIds)
            return options.filter { selected.contains($0.id) }.map(\.label).joined(separator: ", ")
        case .slider, .text, .dateTime:
            return A2UiExpression.string(value).trimmingCharacters(in: .whitespacesAndNewlines)
        }
    }

    var rows: Int {
        switch kind {
        case .choice(let options, _): return options.count + 1
        case .text, .slider: return 2
        case .toggle, .dateTime: return 1
        }
    }
}

public struct A2UiCardButton: Identifiable, Equatable, Sendable {
    public let id: String
    public let label: String
    public let isEnabled: Bool
    public let isPrimary: Bool
}

public struct A2UiCardMedia: Equatable, Sendable {
    public enum Kind: Equatable, Sendable { case image, video, audio }

    public let kind: Kind
    public let url: String
    public let title: String

    public var link: URL? {
        guard let url = URL(string: url), let scheme = url.scheme?.lowercased(), scheme == "https" || scheme == "http" else { return nil }
        return url
    }
}

public indirect enum A2UiCardElement: Identifiable, Equatable, Sendable {
    case text(id: String, value: String, variant: String)
    case icon(id: String, name: String)
    case divider(id: String, vertical: Bool)
    case media(id: String, A2UiCardMedia)
    case progress(id: String, label: String, fraction: Double)
    case input(A2UiCardInput)
    case button(A2UiCardButton)
    case stack(id: String, horizontal: Bool, children: [A2UiCardElement])

    public var id: String {
        switch self {
        case .text(let id, _, _), .icon(let id, _), .divider(let id, _), .media(let id, _),
             .progress(let id, _, _), .stack(let id, _, _): return id
        case .input(let input): return input.id
        case .button(let button): return button.id
        }
    }

    public var inputs: [A2UiCardInput] {
        switch self {
        case .input(let input): return [input]
        case .stack(_, _, let children): return children.flatMap(\.inputs)
        default: return []
        }
    }

    public var medias: [A2UiCardMedia] {
        switch self {
        case .media(_, let media): return [media]
        case .stack(_, _, let children): return children.flatMap(\.medias)
        default: return []
        }
    }

    public var buttons: [A2UiCardButton] {
        switch self {
        case .button(let button): return [button]
        case .stack(_, _, let children): return children.flatMap(\.buttons)
        default: return []
        }
    }
}

public enum A2UiCardDocument {
    public static let replyActions: Set<String> = ["choice.submit", "form.submit", "card.reply"]
    public static let blockedButtonLabel = "보낼 수 없는 말이에요"
    private static let depthLimit = 16
    private static let checkLimit = 32

    public static func model(of surface: A2UiSurface, edits: [String: A2UiValue]) -> [String: A2UiValue] {
        var model = surface.dataModel
        for (key, value) in edits.sorted(by: { $0.key < $1.key }) where key.hasPrefix("/") {
            guard let segments = A2UiJsonPointer.decodeSegments(key), !segments.isEmpty else { continue }
            model = writing(value, at: segments[...], into: model)
        }
        return model
    }

    private static func writing(_ value: A2UiValue, at path: ArraySlice<String>, into object: [String: A2UiValue]) -> [String: A2UiValue] {
        var object = object
        guard let head = path.first else { return object }
        if path.count == 1 {
            object[head] = value
        } else {
            var child: [String: A2UiValue] = [:]
            if case .object(let existing)? = object[head] { child = existing }
            object[head] = .object(writing(value, at: path.dropFirst(), into: child))
        }
        return object
    }

    public static func elements(of surface: A2UiSurface, edits: [String: A2UiValue] = [:]) -> [A2UiCardElement] {
        let nodes = Dictionary(surface.components.map { ($0.id, $0) }, uniquingKeysWith: { _, last in last })
        let model = model(of: surface, edits: edits)
        var visited: Set<String> = []
        guard var top = element(surface.root, nodes: nodes, model: model, edits: edits, depth: 0, visited: &visited) else { return [] }
        if nodes[surface.root]?.component == "Card", case .stack(_, false, let children) = top, children.count == 1 {
            top = children[0]
        }
        if case .stack(_, false, let children) = top { return children }
        return [top]
    }

    private static func element(
        _ id: String, nodes: [String: A2UiComponentNode], model: [String: A2UiValue],
        edits: [String: A2UiValue], depth: Int, visited: inout Set<String>
    ) -> A2UiCardElement? {
        guard depth <= depthLimit, let node = nodes[id], visited.insert(id).inserted else { return nil }
        func text(_ key: String) -> String { A2UiExpression.text(node.props[key], model: model) }
        func children() -> [A2UiCardElement] {
            node.childIds.compactMap { element($0, nodes: nodes, model: model, edits: edits, depth: depth + 1, visited: &visited) }
        }
        func input(_ kind: A2UiCardInput.Kind) -> A2UiCardElement {
            if A2UiCardPolicy.isSecretInput(node, model: model) {
                return .text(id: node.id, value: A2UiCardPolicy.refusalText, variant: "caption")
            }
            return .input(A2UiCardInput(
                id: node.id, key: inputKey(node), label: text("label"), placeholder: text("placeholder"), kind: kind,
                value: inputValue(node, model: model, edits: edits)
            ))
        }
        switch node.component {
        case "Card", "Column", "Row", "List":
            let horizontal = node.component == "Row" || (node.component == "List" && text("direction") == "horizontal")
            return .stack(id: id, horizontal: horizontal, children: children())
        case "Text":
            return .text(id: id, value: text("text"), variant: text("variant"))
        case "Icon":
            return .icon(id: id, name: text("name"))
        case "Divider":
            return .divider(id: id, vertical: text("axis") == "vertical")
        case "Image", "Video", "AudioPlayer":
            let kind: A2UiCardMedia.Kind = node.component == "Image" ? .image : node.component == "Video" ? .video : .audio
            let title = [text("title"), text("alt"), text("description")].first { !$0.isEmpty } ?? ""
            return .media(id: id, A2UiCardMedia(kind: kind, url: text("url"), title: title))
        case "ProgressBar":
            let maximum = A2UiExpression.number(node.props["max"], model: model) ?? 1
            let current = A2UiExpression.number(node.props["value"], model: model) ?? 0
            let fraction = maximum > 0 ? min(max(current / maximum, 0), 1) : 0
            return .progress(id: id, label: text("label"), fraction: fraction)
        case "TextField":
            return input(.text(multiline: text("variant") == "longText"))
        case "CheckBox":
            return input(.toggle)
        case "Slider":
            let minimum = A2UiExpression.number(node.props["min"], model: model) ?? 0
            let declared = A2UiExpression.number(node.props["max"], model: model) ?? 100
            let step = A2UiExpression.number(node.props["step"], model: model) ?? 1
            return input(.slider(minimum: minimum, maximum: max(declared, minimum + 1), step: step > 0 ? step : 1))
        case "ChoicePicker":
            return input(.choice(options: choices(of: node, model: model), multiple: isMultipleChoice(node, model: model)))
        case "DateTimeInput":
            let date = A2UiExpression.flag(node.props["enableDate"], model: model) ?? true
            let time = A2UiExpression.flag(node.props["enableTime"], model: model) ?? false
            return input(.dateTime(date: date || !time, time: time))
        case "Button":
            let texts = buttonTexts(node, nodes: nodes, model: model)
            let isBlocked = isBlockedButton(texts)
            let enabled = A2UiExpression.flag(node.props["enabled"], model: model) ?? (node.props["enabled"] == nil)
            let isReady = enabled && passesChecks(node, model: model) && nodes.values.allSatisfy {
                !A2UiCardPolicy.isInput($0) || (isAnswered($0, model: model, edits: edits) && passesChecks($0, model: model))
            }
            return .button(A2UiCardButton(
                id: id, label: isBlocked ? blockedButtonLabel : texts.joined(separator: " "),
                isEnabled: isReady && !isBlocked && actionName(node) != nil
                    && !nodes.values.contains { A2UiCardPolicy.isSecretInput($0, model: model) },
                isPrimary: text("variant") == "primary"
            ))
        default:
            return nil
        }
    }

    public static func isMultipleChoice(_ node: A2UiComponentNode, model: [String: A2UiValue]) -> Bool {
        if case .array? = A2UiExpression.evaluate(boundValue(node), model: model) { return true }
        return A2UiExpression.text(node.props["variant"], model: model).lowercased().hasPrefix("multiple")
    }

    static func hasUsableChoices(_ node: A2UiComponentNode, model: [String: A2UiValue]) -> Bool {
        guard case .array(let raw)? = node.props["options"], !raw.isEmpty else { return false }
        let options = choices(of: node, model: model)
        func isDistinct(_ texts: [String]) -> Bool {
            let trimmed = texts.map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }
            return !trimmed.contains("") && Set(trimmed).count == raw.count
        }
        return options.count == raw.count && isDistinct(options.map(\.id)) && isDistinct(options.map(\.label))
    }

    private static func choices(of node: A2UiComponentNode, model: [String: A2UiValue]) -> [A2UiCardChoice] {
        guard case .array(let raw)? = node.props["options"] else { return [] }
        return raw.compactMap { item in
            guard case .object(let option) = item else { return nil }
            let optionId = A2UiExpression.text(option["id"] ?? option["value"], model: model)
            let label = A2UiExpression.text(option["label"], model: model)
            let rawDescription = A2UiExpression.text(option["description"], model: model)
                .trimmingCharacters(in: .whitespacesAndNewlines)
            let description = rawDescription.isEmpty ? nil : rawDescription
            let recommended = A2UiExpression.flag(option["recommended"], model: model) == true
            return optionId.isEmpty ? nil : A2UiCardChoice(
                id: optionId,
                label: label.isEmpty ? optionId : label,
                description: description,
                recommended: recommended
            )
        }
    }

    private static func boundValue(_ node: A2UiComponentNode) -> A2UiValue? {
        node.props["value"] ?? (node.component == "ChoicePicker" ? node.props["selected"] : nil)
    }

    private static func inputKey(_ node: A2UiComponentNode) -> String {
        guard case .object(let binding)? = boundValue(node), case .string(let path)? = binding["@path"] else { return "#\(node.id)" }
        return path
    }

    private static func inputValue(
        _ node: A2UiComponentNode, model: [String: A2UiValue], edits: [String: A2UiValue]
    ) -> A2UiValue? {
        edits[inputKey(node)] ?? A2UiExpression.evaluate(boundValue(node), model: model)
    }

    private static func isAnswered(
        _ node: A2UiComponentNode, model: [String: A2UiValue], edits: [String: A2UiValue]
    ) -> Bool {
        let required = A2UiExpression.text(node.props["required"], model: model)
        guard required.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() == "true" else { return true }
        let value = inputValue(node, model: model, edits: edits)
        if node.component == "CheckBox" { return value == .bool(true) }
        var answers = [A2UiExpression.string(value)]
        if case .array(let items)? = value { answers = items.map { A2UiExpression.string($0) } }
        if node.component == "ChoicePicker" { return choices(of: node, model: model).contains { answers.contains($0.id) } }
        return answers.contains { !$0.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty }
    }

    private static func passesChecks(_ node: A2UiComponentNode, model: [String: A2UiValue]) -> Bool {
        var checks: [A2UiValue] = []
        for declared in ["checks", "@checks"].compactMap({ node.props[$0] }) {
            guard case .array(let items) = declared else { return false }
            checks += items
        }
        return checks.count <= checkLimit && checks.allSatisfy { item in
            guard case .object(let check) = item, Set(check.keys) == ["condition", "message"] else { return false }
            return A2UiExpression.flag(check["condition"], model: model) == true
        }
    }

    static func buttonTexts(_ node: A2UiComponentNode, nodes: [String: A2UiComponentNode], model: [String: A2UiValue]) -> [String] {
        var texts: [String] = []
        var visited: Set<String> = []
        var pending = [node]
        while let current = pending.popLast() {
            guard visited.insert(current.id).inserted else { continue }
            let text = A2UiExpression.text(current.props["text"] ?? current.props["label"], model: model)
            if !text.isEmpty { texts.append(text) }
            pending += current.childIds.reversed().compactMap { nodes[$0] }
        }
        return texts
    }

    static func isBlockedButton(_ texts: [String]) -> Bool {
        [texts.joined(separator: " "), texts.joined()].contains(where: A2UiButtonCopy.isBlocked)
    }

    public static func actionName(_ node: A2UiComponentNode) -> String? {
        guard case .object(let action)? = node.props["action"], case .object(let event)? = action["event"],
              case .string(let name)? = event["name"] else { return nil }
        return name
    }

    public static func reply(buttonId: String, surface: A2UiSurface, edits: [String: A2UiValue]) -> String? {
        let current = elements(of: surface, edits: edits)
        guard let button = current.flatMap(\.buttons).first(where: { $0.id == buttonId }), button.isEnabled else { return nil }
        return reply(button: button, elements: current)
    }

    public static func reply(button: A2UiCardButton, elements: [A2UiCardElement]) -> String {
        let answers = elements.flatMap(\.inputs).compactMap { input -> String? in
            let answer = input.answer
            guard !answer.isEmpty else { return nil }
            return input.label.isEmpty ? answer : "\(input.label): \(answer)"
        }
        return ([button.label] + answers).joined(separator: "\n")
    }
}

public struct A2UiCardPaging: Equatable, Sendable {
    public static let pageRows = 7
    private static let foldLines = 3
    private static let lineCharacters = 22

    public let heading: [A2UiCardElement]
    public let folded: [A2UiCardElement]
    public let foldLabel: String?
    public let pages: [[A2UiCardElement]]

    public init(elements: [A2UiCardElement]) {
        var flat = elements.flatMap(Self.split)
        if Self.needsPages(flat) { flat = flat.flatMap(Self.splitInputStacks) }
        let firstInput = flat.firstIndex { !$0.inputs.isEmpty }
        var preamble = firstInput.map { Array(flat[..<$0]) } ?? []
        var body = firstInput.map { Array(flat[$0...]) } ?? flat
        var trailingLead: [A2UiCardElement] = []
        if preamble.reduce(0, { $0 + Self.lines($1) }) > Self.foldLines {
            if let first = preamble.first, case .text = first, Self.lines(first) == 1 {
                trailingLead = [first]
                preamble.removeFirst()
            }
            heading = trailingLead
            folded = preamble.filter { $0.buttons.isEmpty }
            body = preamble.filter { !$0.buttons.isEmpty } + body
            foldLabel = folded.isEmpty ? nil : Self.label(for: folded)
        } else {
            body = preamble + body
            heading = []
            folded = []
            foldLabel = nil
        }
        pages = Self.paginate(body)
    }

    private static func split(_ element: A2UiCardElement) -> [A2UiCardElement] {
        if case .stack(_, false, let children) = element, !element.inputs.isEmpty || !element.buttons.isEmpty {
            return children.flatMap(split)
        }
        return [element]
    }

    private static func splitInputStacks(_ element: A2UiCardElement) -> [A2UiCardElement] {
        if case .stack(_, _, let children) = element, !element.inputs.isEmpty {
            return children.flatMap(splitInputStacks)
        }
        return [element]
    }

    private static func needsPages(_ elements: [A2UiCardElement]) -> Bool {
        let inputs = elements.flatMap(\.inputs)
        let pickers = inputs.filter { if case .choice = $0.kind { return true } else { return false } }
        return pickers.count > 1 || inputs.reduce(0, { $0 + $1.rows }) > pageRows
    }

    private static func paginate(_ elements: [A2UiCardElement]) -> [[A2UiCardElement]] {
        guard needsPages(elements) else { return [elements] }
        let buttons = elements.filter { !$0.buttons.isEmpty && $0.inputs.isEmpty }
        var pages: [[A2UiCardElement]] = []
        var page: [A2UiCardElement] = []
        for element in elements where element.buttons.isEmpty || !element.inputs.isEmpty {
            let current = page.flatMap(\.inputs)
            let incoming = element.inputs
            if !current.isEmpty, !incoming.isEmpty {
                let rows = (current + incoming).reduce(0) { $0 + $1.rows }
                let secondPicker = [current, incoming].allSatisfy { group in
                    group.contains { if case .choice = $0.kind { return true } else { return false } }
                }
                if rows > pageRows || secondPicker {
                    pages.append(page)
                    page = []
                }
            }
            page.append(element)
        }
        pages.append(page + buttons)
        return pages
    }

    private static func lines(_ element: A2UiCardElement) -> Int {
        switch element {
        case .text(_, let value, _):
            return value.split(separator: "\n", omittingEmptySubsequences: false)
                .reduce(0) { $0 + max(1, ($1.count + lineCharacters - 1) / lineCharacters) }
        case .media: return 2
        case .stack(_, let horizontal, let children):
            let counts = children.map(lines)
            return horizontal ? (counts.max() ?? 0) : counts.reduce(0, +)
        case .divider, .icon: return 0
        default: return 1
        }
    }

    private static func label(for folded: [A2UiCardElement]) -> String {
        let medias = folded.flatMap(\.medias)
        let counts = [(A2UiCardMedia.Kind.video, "영상"), (.image, "그림"), (.audio, "소리")].compactMap { kind, name -> String? in
            let count = medias.filter { $0.kind == kind }.count
            return count > 0 ? "\(name) \(count)개" : nil
        }
        return counts.isEmpty ? "설명 보기" : counts.joined(separator: ", ") + "와 설명 보기"
    }
}

public enum A2UiCardVerdict: Equatable, Sendable {
    case render
    case textOnly(String)
    case refused
}

public enum A2UiCardPolicy {
    public static let refusalText = "보여 줄 수 없는 카드예요"
    private static let inputComponents: Set<String> = ["TextField", "ChoicePicker", "CheckBox", "Slider", "DateTimeInput"]

    static func isInput(_ node: A2UiComponentNode) -> Bool { inputComponents.contains(node.component) }

    static func isSecretInput(_ node: A2UiComponentNode, model: [String: A2UiValue]) -> Bool {
        guard isInput(node) else { return false }
        let hints = [node.id] + ["label", "placeholder", "name", "hint"].map { A2UiExpression.text(node.props[$0], model: model) }
        let variant = A2UiExpression.text(node.props["variant"], model: model).lowercased()
        return hints.contains(where: A2UiSurfaceValidator.asksSecret) || ["password", "obscured"].contains(variant)
    }

    public static func verdict(_ surface: A2UiSurface) -> A2UiCardVerdict {
        let nodes = Dictionary(surface.components.map { ($0.id, $0) }, uniquingKeysWith: { _, last in last })
        let model = surface.dataModel
        for node in surface.components {
            if A2UiSpec.rejectedCatalogComponents.contains(node.component) { return .refused }
            if node.component == "Button" {
                if A2UiCardDocument.isBlockedButton(A2UiCardDocument.buttonTexts(node, nodes: nodes, model: model)) { return .refused }
                if node.props["action"] != nil {
                    guard let name = A2UiCardDocument.actionName(node), A2UiCardDocument.replyActions.contains(name) else { return .refused }
                }
            }
            if isSecretInput(node, model: model) { return .refused }
            if node.component == "Text",
               A2UiSurfaceValidator.mimicsSummary(A2UiExpression.text(node.props["text"], model: model)) {
                return .refused
            }
        }
        let known = surface.components.allSatisfy { A2UiSpec.allowedCatalogComponents.contains($0.component) }
        guard known, nodes[surface.root] != nil, !A2UiSurfaceValidator.hasCycle(root: surface.root, byId: nodes) else {
            return .textOnly(A2UiSurfaceValidator.collectFallback(surface))
        }
        return .render
    }
}
