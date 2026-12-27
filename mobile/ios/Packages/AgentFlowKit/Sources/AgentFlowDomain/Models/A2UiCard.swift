import Foundation

public struct A2UiCardChoice: Identifiable, Equatable, Sendable {
    public let id: String
    public let label: String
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
    private static let depthLimit = 16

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
            var key = "#\(node.id)"
            if case .object(let binding)? = node.props["value"], case .string(let path)? = binding["@path"] { key = path }
            let value = edits[key] ?? A2UiExpression.evaluate(node.props["value"], model: model)
            return .input(A2UiCardInput(
                id: node.id, key: key, label: text("label"), placeholder: text("placeholder"), kind: kind, value: value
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
            var options: [A2UiCardChoice] = []
            if case .array(let raw)? = node.props["options"] {
                for case .object(let option) in raw {
                    let optionId = A2UiExpression.text(option["id"] ?? option["value"], model: model)
                    let label = A2UiExpression.text(option["label"], model: model)
                    if !optionId.isEmpty { options.append(A2UiCardChoice(id: optionId, label: label.isEmpty ? optionId : label)) }
                }
            }
            var multiple = text("variant").lowercased().hasPrefix("multiple")
            if case .array? = A2UiExpression.evaluate(node.props["value"], model: model) { multiple = true }
            return input(.choice(options: options, multiple: multiple))
        case "DateTimeInput":
            let date = A2UiExpression.flag(node.props["enableDate"], model: model) ?? true
            let time = A2UiExpression.flag(node.props["enableTime"], model: model) ?? false
            return input(.dateTime(date: date || !time, time: time))
        case "Button":
            let label = buttonLabel(node, nodes: nodes, model: model)
            var enabled = A2UiExpression.flag(node.props["enabled"], model: model) ?? (node.props["enabled"] == nil)
            if case .array(let checks)? = node.props["checks"] {
                for case .object(let check) in checks where A2UiExpression.flag(check["condition"], model: model) != true {
                    enabled = false
                }
            }
            return .button(A2UiCardButton(
                id: id, label: label, isEnabled: enabled && actionName(node) != nil, isPrimary: text("variant") == "primary"
            ))
        default:
            return nil
        }
    }

    static func buttonLabel(_ node: A2UiComponentNode, nodes: [String: A2UiComponentNode], model: [String: A2UiValue]) -> String {
        let own = A2UiExpression.text(node.props["text"] ?? node.props["label"], model: model)
        let nested = node.childIds.compactMap { nodes[$0] }.map { A2UiExpression.text($0.props["text"], model: model) }
        return ([own] + nested).filter { !$0.isEmpty }.joined(separator: " ")
    }

    static func actionName(_ node: A2UiComponentNode) -> String? {
        guard case .object(let action)? = node.props["action"], case .object(let event)? = action["event"],
              case .string(let name)? = event["name"] else { return nil }
        return name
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
        let flat = elements.flatMap(Self.split)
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
            folded = preamble
            foldLabel = Self.label(for: preamble)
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

    private static func paginate(_ elements: [A2UiCardElement]) -> [[A2UiCardElement]] {
        let inputs = elements.flatMap(\.inputs)
        let pickers = inputs.filter { if case .choice = $0.kind { return true } else { return false } }
        guard pickers.count > 1 || inputs.reduce(0, { $0 + $1.rows }) > pageRows else { return [elements] }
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

    public static func verdict(_ surface: A2UiSurface) -> A2UiCardVerdict {
        let nodes = Dictionary(surface.components.map { ($0.id, $0) }, uniquingKeysWith: { _, last in last })
        let model = surface.dataModel
        for node in surface.components {
            if A2UiSpec.rejectedCatalogComponents.contains(node.component) { return .refused }
            if node.component == "Button" {
                if A2UiButtonCopy.isBlocked(A2UiCardDocument.buttonLabel(node, nodes: nodes, model: model)) { return .refused }
                if node.props["action"] != nil {
                    guard let name = A2UiCardDocument.actionName(node), A2UiCardDocument.replyActions.contains(name) else { return .refused }
                }
            }
            if ["TextField", "ChoicePicker", "CheckBox"].contains(node.component),
               A2UiSurfaceValidator.asksSecret(A2UiExpression.text(node.props["label"], model: model))
                || ["password", "obscured"].contains(A2UiExpression.text(node.props["variant"], model: model).lowercased()) {
                return .refused
            }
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
