import AgentFlowDomain
import Foundation

struct A2UiMessageReducer {
    private let root: String
    private let kindHint: String?
    private var nodes: [A2UiComponentNode] = []
    private var positions: [String: Int] = [:]
    private var model: [String: A2UiValue] = [:]

    static func reduce(_ messages: JsonValue) -> A2UiSurface? {
        guard case .array(let history) = messages else { return nil }
        var surfaceId: String?
        var state: Self?
        var seenCreate = false
        for message in history {
            guard var envelope = message.objectValue else { return nil }
            let version = envelope.removeValue(forKey: "version")
            guard envelope.count == 1, let (operation, payload) = envelope.first,
                  let body = payload.objectValue,
                  let id = body["surfaceId"]?.stringValue?.trimmingCharacters(in: .whitespacesAndNewlines),
                  !id.isEmpty, surfaceId == nil || surfaceId == id else { return nil }
            surfaceId = id
            let legacy = version == .string("0.9.1")
            let supported = version == nil || version == .string(A2UiSpec.version) || legacy
            if !supported { state = nil }
            switch operation {
            case "createSurface", "beginRendering":
                seenCreate = true
                if supported { state = Self(body) }
            case "deleteSurface":
                state = nil
            case "updateComponents", "surfaceUpdate":
                guard seenCreate else { return nil }
                if state?.updateNodes(body["components"], legacy: legacy) == false {
                    state = nil
                }
            case "updateDataModel", "dataModelUpdate":
                guard seenCreate else { return nil }
                if state?.updateModel(body) == false { state = nil }
            default:
                return nil
            }
        }
        guard let surfaceId else { return nil }
        return state?.surface(id: surfaceId)
    }

    static func flat(_ body: [String: JsonValue], blockId: String) -> A2UiSurface? {
        Self(body)?.surface(id: body["surfaceId"]?.stringValue ?? blockId)
    }

    private func surface(id: String) -> A2UiSurface? {
        guard nodes.allSatisfy({ node in node.childIds.allSatisfy { positions[$0] != nil } }) else { return nil }
        return A2UiSurface(surfaceId: id, root: root, kindHint: kindHint, components: nodes, dataModel: model)
    }

    static func declaredKind(in records: [[String: JsonValue]]) -> String? {
        let values = records.flatMap { [$0["kind"], $0["componentType"], $0["kindHint"]] }
        return consistentText(values.filter { $0 != .null }) { text in
            switch text.lowercased() {
            case "select_list": return "choice_list"
            case "data_table": return "table"
            default: return text.lowercased()
            }
        }
    }

    private static func consistentText(_ values: [JsonValue?], normalize: (String) -> String) -> String? {
        var result = ""
        for case let value? in values {
            guard let raw = value.stringValue else { return nil }
            let text = normalize(raw.trimmingCharacters(in: .whitespacesAndNewlines))
            if text.isEmpty { continue }
            guard result.isEmpty || result == text else { return nil }
            result = text
        }
        return result
    }

    private init?(_ body: [String: JsonValue]) {
        guard let rootId = Self.consistentText([body["root"], body["rootId"]], normalize: { $0 }),
              let kind = Self.declaredKind(in: [body]) else { return nil }
        root = rootId.isEmpty ? "root" : rootId
        kindHint = kind.isEmpty ? nil : kind
        if let initial = body["dataModel"] {
            guard case .object(let values) = initial else { return nil }
            model = values.mapValues(GenUiActivityMapper.toA2UiValue)
        }
        if let batch = body["components"], !updateNodes(batch, legacy: false) { return nil }
    }

    private mutating func updateNodes(_ batch: JsonValue?, legacy: Bool) -> Bool {
        guard case .array(let entries)? = batch else { return false }
        var seen: Set<String> = []
        for entry in entries {
            guard let node = Self.messageNode(entry) else {
                if legacy { continue }
                return false
            }
            if !legacy && !seen.insert(node.id).inserted { return false }
            if let index = positions[node.id] {
                nodes[index] = node
            } else {
                positions[node.id] = nodes.count
                nodes.append(node)
            }
        }
        return true
    }

    private static func safeId(_ raw: JsonValue?) -> String? {
        guard let id = raw?.stringValue?.trimmingCharacters(in: .whitespacesAndNewlines),
              id.range(of: #"^[A-Za-z0-9][A-Za-z0-9._:/-]{0,127}$"#, options: .regularExpression) != nil else { return nil }
        return id
    }

    private static func messageNode(_ entry: JsonValue) -> A2UiComponentNode? {
        guard let object = entry.objectValue, let id = safeId(object["id"]),
              object["component"] == nil || object["type"] == nil else { return nil }
        let component: String
        var props: [String: JsonValue]
        if case .object(let wrapped)? = object["component"] {
            guard wrapped.count == 1, let (name, payload) = wrapped.first,
                  let nested = payload.objectValue, object["props"] == nil else { return nil }
            component = name.trimmingCharacters(in: .whitespacesAndNewlines)
            props = nested
        } else {
            guard let name = (object["component"] ?? object["type"])?.stringValue else { return nil }
            component = name.trimmingCharacters(in: .whitespacesAndNewlines)
            if let nested = object["props"] {
                guard let fields = nested.objectValue else { return nil }
                props = fields
            } else {
                props = object.filter { !["id", "component", "type", "child", "children"].contains($0.key) }
            }
        }
        guard !component.isEmpty else { return nil }
        if object["props"] != nil || object["component"]?.objectValue != nil {
            let reserved: Set<String> = ["id", "component", "type", "props"]
            guard props.keys.allSatisfy({ !reserved.contains($0) && object[$0] == nil }) else { return nil }
        }
        let single = [object["child"], props.removeValue(forKey: "child")].compactMap { $0 }
        let multiple = [object["children"], props.removeValue(forKey: "children")].compactMap { $0 }
        guard single.count + multiple.count <= 1 else { return nil }
        let child = safeId(single.first)
        guard single.isEmpty || child != nil else { return nil }
        var children: [String] = []
        if let list = multiple.first {
            let explicit = list.objectValue
            guard explicit == nil || explicit?.count == 1,
                  let raw = list.arrayValue ?? explicit?["explicitList"]?.arrayValue else { return nil }
            children = raw.compactMap(safeId)
            guard children.count == raw.count, Set(children).count == children.count else { return nil }
        }
        return A2UiComponentNode(id: id, component: component, child: child, children: children,
                                 props: props.mapValues(GenUiActivityMapper.toA2UiValue))
    }

    private mutating func updateModel(_ body: [String: JsonValue]) -> Bool {
        guard body["value"] == nil || body["contents"] == nil,
              let path = (body["path"] ?? .string("")).stringValue else { return false }
        if path.isEmpty {
            guard let values = body["value"]?.objectValue ?? body["contents"]?.objectValue else { return false }
            model.merge(values.mapValues(GenUiActivityMapper.toA2UiValue)) { _, next in next }
        } else {
            guard let value = body["value"], path.utf16.count <= 256,
                  path.range(of: #"~(?![01])"#, options: .regularExpression) == nil,
                  let segments = A2UiJsonPointer.decodeSegments(path) else { return false }
            Self.set(GenUiActivityMapper.toA2UiValue(value), at: segments[...], in: &model)
        }
        return true
    }

    private static func set(_ value: A2UiValue, at path: ArraySlice<String>, in object: inout [String: A2UiValue]) {
        guard let key = path.first else { return }
        if path.count == 1 {
            object[key] = value
            return
        }
        var child: [String: A2UiValue] = [:]
        if case .object(let existing)? = object[key] { child = existing }
        set(value, at: path.dropFirst(), in: &child)
        object[key] = .object(child)
    }
}
