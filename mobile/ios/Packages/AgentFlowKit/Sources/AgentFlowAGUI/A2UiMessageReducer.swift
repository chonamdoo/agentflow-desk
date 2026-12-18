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
        guard let state, let surfaceId else { return nil }
        return A2UiSurface(
            surfaceId: surfaceId, root: state.root, kindHint: state.kindHint,
            components: state.nodes, dataModel: state.model
        )
    }

    private init?(_ body: [String: JsonValue]) {
        func text(_ key: String) -> String? {
            guard let value = body[key]?.stringValue?.trimmingCharacters(in: .whitespacesAndNewlines),
                  !value.isEmpty else { return nil }
            return value
        }
        root = text("root") ?? text("rootId") ?? "root"
        kindHint = text("kindHint") ?? text("kind")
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

    private static func messageNode(_ entry: JsonValue) -> A2UiComponentNode? {
        guard var object = entry.objectValue,
              let id = object["id"]?.stringValue?.trimmingCharacters(in: .whitespacesAndNewlines),
              id.range(of: #"^[A-Za-z0-9][A-Za-z0-9._:/-]{0,127}$"#, options: .regularExpression) != nil else { return nil }
        object["id"] = .string(id)
        if case .object(let wrapped)? = object["component"] {
            guard wrapped.count == 1, let (name, props) = wrapped.first, case .object = props else { return nil }
            object["component"] = .string(name)
            object["props"] = props
        }
        guard let name = (object["component"] ?? object["type"])?.stringValue?.trimmingCharacters(in: .whitespacesAndNewlines),
              !name.isEmpty else { return nil }
        object["component"] = .string(name)
        let children = object["children"] ?? object["props"]?.objectValue?["children"]
        if let list = children?.objectValue?["explicitList"] { object["children"] = list }
        return GenUiActivityMapper.parseNode(object)
    }

    private mutating func updateModel(_ body: [String: JsonValue]) -> Bool {
        guard let path = (body["path"] ?? .string("")).stringValue else { return false }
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
