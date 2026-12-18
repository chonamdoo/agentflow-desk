import AgentFlowDomain
import Foundation

struct A2UiMessageReducer {
    private let root: String
    private let kindHint: String?
    private var nodes: [A2UiComponentNode] = []
    private var positions: [String: Int] = [:]
    private var model: [String: A2UiValue] = [:]

    static func reduce(_ messages: JsonValue, blockId: String?) -> A2UiSurface? {
        guard case .array(let history) = messages else { return nil }
        var surfaceId: String?
        var state: Self?
        for message in history {
            guard var envelope = message.objectValue else { return nil }
            let version = envelope.removeValue(forKey: "version")
            guard envelope.count == 1, let (operation, payload) = envelope.first,
                  let body = payload.objectValue,
                  let id = body["surfaceId"]?.stringValue?.trimmingCharacters(in: .whitespacesAndNewlines),
                  !id.isEmpty, surfaceId == nil || surfaceId == id else { return nil }
            surfaceId = id
            if let version, version != .string(A2UiSpec.version), version != .string("0.9.1") {
                state = nil
                continue
            }
            switch operation {
            case "createSurface":
                state = Self(body)
            case "deleteSurface":
                state = nil
            case "updateComponents":
                if state?.updateNodes(body["components"], legacy: version == .string("0.9.1")) == false {
                    state = nil
                }
            case "updateDataModel":
                if state?.updateModel(body) == false { state = nil }
            default:
                return nil
            }
        }
        guard let state, let surfaceId else { return nil }
        return A2UiSurface(
            surfaceId: blockId ?? surfaceId, root: state.root, kindHint: state.kindHint,
            components: state.nodes, dataModel: state.model
        )
    }

    private init?(_ body: [String: JsonValue]) {
        root = body["root"]?.stringValue ?? body["rootId"]?.stringValue ?? "root"
        kindHint = body["kindHint"]?.stringValue ?? body["kind"]?.stringValue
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
            guard let object = entry.objectValue, let node = GenUiActivityMapper.parseNode(object),
                  node.id.range(of: #"^[A-Za-z0-9][A-Za-z0-9._:/-]{0,127}$"#, options: .regularExpression) != nil else {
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

    private mutating func updateModel(_ body: [String: JsonValue]) -> Bool {
        guard let path = (body["path"] ?? .string("")).stringValue else { return false }
        if path.isEmpty {
            guard let values = body["value"]?.objectValue ?? body["contents"]?.objectValue else { return false }
            model.merge(values.mapValues(GenUiActivityMapper.toA2UiValue)) { _, next in next }
        } else {
            guard let value = body["value"], path.count <= 256,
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
