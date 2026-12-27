import AgentFlowDomain
import Foundation

enum A2UiReplayLimits {
    static let messages = 256
    static let components = 128
    static let children = 256
    static let dataEntries = 1_024
    static let dataDepth = 12
    static let wireDepth = 18
    static let graphDepth = 16
    static let graphVisits = 2_048
    static let identifierBytes = 128
    static let pointerBytes = 256
    static let stringBytes = 8_192
    static let replayCost = 65_536
    static let numberBytes = 64
    static let safeInteger: Int64 = 9_007_199_254_740_991
}

enum A2UiIdentity: Equatable {
    case absent
    case null
    case blank
    case malformed
    case exact(String)

    init(_ raw: JsonValue?) {
        switch raw {
        case nil: self = .absent
        case .null?: self = .null
        case .string(let text)?: self.init(text: text)
        default: self = .malformed
        }
    }

    static func fits(_ text: String) -> Bool {
        text.utf8.count <= A2UiReplayLimits.identifierBytes
    }

    init(text: String) {
        guard Self.fits(text) else {
            self = .malformed
            return
        }
        var bytes = text.utf8[...]
        while bytes.first == 0x20 { bytes.removeFirst() }
        while bytes.last == 0x20 { bytes.removeLast() }
        guard let first = bytes.first else {
            self = .blank
            return
        }
        guard Self.isAlphanumeric(first),
              bytes.allSatisfy({ Self.isAlphanumeric($0) || Self.marks.contains($0) }) else {
            self = .malformed
            return
        }
        self = .exact(String(decoding: bytes, as: UTF8.self))
    }

    var value: String? {
        if case .exact(let value) = self { return value }
        return nil
    }

    private static let marks: Set<UInt8> = Set("._:/-".utf8)

    private static func isAlphanumeric(_ byte: UInt8) -> Bool {
        (0x30...0x39).contains(byte) || (0x41...0x5A).contains(byte) || (0x61...0x7A).contains(byte)
    }
}

enum A2UiReadResult: Equatable {
    case absent
    case invalid
    case deleted
    case ready(A2UiSurface, replayed: Bool)
}

enum A2UiSurfaceReader {
    private typealias Object = [String: JsonValue]

    private struct Rejected: Error {}

    private enum Operation {
        case create, updateComponents, updateData, delete
    }

    private struct ReplayBudget {
        private var usedEntries = 0
        private var usedCost = 0

        mutating func addEntry() throws {
            usedEntries += 1
            if usedEntries > A2UiReplayLimits.dataEntries { throw Rejected() }
        }

        mutating func charge(_ amount: Int) throws {
            usedCost += amount
            if usedCost > A2UiReplayLimits.replayCost { throw Rejected() }
        }
    }

    private struct State {
        let source: [String: JsonValue]
        var root = "root"
        var nodes: [A2UiComponentNode] = []
        var positions: [String: Int] = [:]
        var model: [String: A2UiValue] = [:]

        init(source: [String: JsonValue]) {
            self.source = source
        }
    }

    private static let versions: Set<String> = ["1.0", "0.9.1"]
    private static let unsafeKeys: Set<String> = ["__proto__", "constructor", "prototype"]
    private static let structuralKeys: Set<String> = ["id", "component", "type", "child", "children", "props"]
    private static let componentNames = A2UiSpec.allowedCatalogComponents.union(A2UiSpec.rejectedCatalogComponents)
    private static let operations: [String: Operation] = [
        "createSurface": .create,
        "beginRendering": .create,
        "updateComponents": .updateComponents,
        "surfaceUpdate": .updateComponents,
        "updateDataModel": .updateData,
        "dataModelUpdate": .updateData,
        "deleteSurface": .delete
    ]

    static let operationNames: Set<String> = Set(operations.keys)
    static let replayKeys: Set<String> = operationNames.union(["messages", "components", "dataModel"])

    static func read(_ content: [String: JsonValue], blockId: String) -> A2UiReadResult {
        do {
            return try readSources(content, blockId: blockId)
        } catch {
            return .invalid
        }
    }

    static func refusedSurface(_ content: [String: JsonValue], blockId: String) -> A2UiSurface? {
        let screened = try? readSources(content, blockId: blockId, screeningCatalog: A2UiSpec.catalogId)
        guard case .ready(let surface, _)? = screened, A2UiCardPolicy.verdict(surface) == .refused else { return nil }
        return surface
    }

    private static func present(_ object: Object, _ key: String) -> JsonValue? {
        guard let value = object[key] else { return nil }
        if case .null = value { return nil }
        return value
    }

    private static func readSources(
        _ content: Object, blockId: String, screeningCatalog: String? = nil
    ) throws -> A2UiReadResult {
        let rawNested = content["content"]
        let nested: Object?
        switch rawNested {
        case .object?:
            nested = try rawNested.map(sourceRecord)
        case .array(let items)?:
            guard items.count <= A2UiReplayLimits.messages else { throw Rejected() }
            let isHistory = items.contains { $0.objectValue.map(hasOperation) ?? false }
            nested = isHistory ? ["messages": .array(items)] : nil
        default:
            nested = nil
        }
        let wrappers = try [present(content, "a2ui"), present(rawNested?.objectValue ?? [:], "a2ui")]
            .compactMap { $0 }
            .map(sourceRecord)
        guard wrappers.allSatisfy({ present($0, "messages") != nil || present($0, "components") != nil }) else {
            throw Rejected()
        }
        let records = [content, nested].compactMap { $0 } + wrappers
        let histories = records.compactMap { present($0, "messages") }
        let flats = records.filter { present($0, "components") != nil }
        if histories.isEmpty && flats.isEmpty { return .absent }

        let surfaceId: String
        let state: State
        if let history = histories.first {
            guard histories.count == 1, case .array(let messages) = history else { throw Rejected() }
            let (id, live) = try replay(messages)
            guard let live else { return .deleted }
            surfaceId = id
            state = live
        } else {
            guard flats.count == 1, let source = flats.first else { throw Rejected() }
            switch A2UiIdentity(source["surfaceId"]) {
            case .absent, .null: surfaceId = blockId
            case .exact(let id): surfaceId = id
            case .blank, .malformed: throw Rejected()
            }
            var budget = ReplayBudget()
            try checkWireCost([source["components"], source["dataModel"]].compactMap { $0 }, depth: 3, budget: &budget)
            state = try create(source, budget: &budget)
        }
        if let screeningCatalog {
            guard [content["catalogId"], state.source["catalogId"]].contains(.string(screeningCatalog)) else { return .absent }
        } else {
            try checkGraph(state)
        }
        let surface = A2UiSurface(
            surfaceId: surfaceId,
            root: state.root,
            kindHint: try declaredKind(records + [state.source]),
            components: state.nodes,
            dataModel: state.model
        )
        return .ready(surface, replayed: !histories.isEmpty)
    }

    private static func hasOperation(_ record: Object) -> Bool {
        operations.keys.contains { record[$0] != nil }
    }

    private static func sourceRecord(_ raw: JsonValue) throws -> Object {
        switch raw {
        case .array: return ["messages": raw]
        case .object(let record): return hasOperation(record) ? ["messages": .array([raw])] : record
        default: throw Rejected()
        }
    }

    private static func declaredKind(_ records: [Object]) throws -> String? {
        var declared: String?
        for record in records {
            for key in ["componentType", "kind", "kindHint"] {
                let kind: String
                switch A2UiIdentity(record[key]) {
                case .absent, .null, .blank: continue
                case .malformed: throw Rejected()
                case .exact(let value): kind = canonicalKind(value)
                }
                if let declared, declared != kind { throw Rejected() }
                declared = kind
            }
        }
        return declared
    }

    private static func canonicalKind(_ raw: String) -> String {
        let kind = raw.lowercased()
        switch kind {
        case "select_list": return "choice_list"
        case "data_table": return "table"
        default: return kind
        }
    }

    private static func checkWireCost(_ roots: [JsonValue], depth: Int, budget: inout ReplayBudget) throws {
        try budget.charge(roots.count)
        var pending = roots.map { ($0, depth) }
        while let (element, level) = pending.popLast() {
            if level > A2UiReplayLimits.wireDepth { throw Rejected() }
            switch element {
            case .object(let object):
                try budget.charge(object.count)
                for (key, value) in object {
                    try budget.charge(textBytes(key))
                    try checkKey(key)
                    pending.append((value, level + 1))
                }
            case .array(let items):
                try budget.charge(items.count)
                for item in items { pending.append((item, level + 1)) }
            case .string(let text):
                try budget.charge(textBytes(text))
            case .int(let value):
                let limit = A2UiReplayLimits.safeInteger
                guard (-limit...limit).contains(value) else { throw Rejected() }
            case .double(let value):
                guard value.magnitude <= Double(A2UiReplayLimits.safeInteger) else { throw Rejected() }
            case .null, .bool:
                break
            }
        }
    }

    private static func textBytes(_ text: String) throws -> Int {
        let size = text.utf8.count
        if size > A2UiReplayLimits.stringBytes { throw Rejected() }
        return size
    }

    private static func checkKey(_ key: String) throws {
        if unsafeKeys.contains(key) || key.unicodeScalars.contains(where: isUnsafeScalar) { throw Rejected() }
        guard isComposed(key) else { throw Rejected() }
    }

    static func isComposed(_ key: String) -> Bool {
        key.unicodeScalars.elementsEqual(key.precomposedStringWithCanonicalMapping.unicodeScalars)
    }

    private static func isUnsafeScalar(_ scalar: Unicode.Scalar) -> Bool {
        switch scalar.value {
        case 0x00..<0x20, 0x7F...0x9F, 0x061C, 0x200B...0x200F, 0x2028...0x202E,
             0x2060...0x2069, 0xFEFF, 0xE0000...0xE007F:
            return true
        default:
            return false
        }
    }

    private static func exact(_ raw: JsonValue?) throws -> String {
        guard let value = A2UiIdentity(raw).value else { throw Rejected() }
        return value
    }

    private static func replay(_ messages: [JsonValue]) throws -> (String, State?) {
        guard !messages.isEmpty, messages.count <= A2UiReplayLimits.messages else { throw Rejected() }
        var budget = ReplayBudget()
        try checkWireCost([.array(messages)], depth: 0, budget: &budget)
        var surfaceId: String?
        var created = false
        var live: State?
        for raw in messages {
            guard var message = raw.objectValue else { throw Rejected() }
            if let version = message.removeValue(forKey: "version") {
                guard let text = version.stringValue, versions.contains(text) else { throw Rejected() }
            }
            guard message.count == 1, let (key, payload) = message.first,
                  let operation = operations[key], let body = payload.objectValue else { throw Rejected() }
            let id = try exact(body["surfaceId"])
            if let surfaceId, surfaceId != id { throw Rejected() }
            surfaceId = id
            switch operation {
            case .create:
                created = true
                live = try create(body, budget: &budget)
            case .delete:
                live = nil
            case .updateComponents, .updateData:
                guard created else { throw Rejected() }
                var target = live ?? State(source: body)
                let isLive = live != nil
                live = nil
                if operation == .updateComponents {
                    try addNodes(to: &target, body["components"], budget: &budget)
                } else {
                    try updateModel(of: &target, body, budget: &budget)
                }
                if isLive { live = target }
            }
        }
        guard let surfaceId else { throw Rejected() }
        return (surfaceId, live)
    }

    private static func create(_ source: Object, budget: inout ReplayBudget) throws -> State {
        var state = State(source: source)
        var declaredRoot: String?
        for raw in [source["root"], source["rootId"]] {
            switch A2UiIdentity(raw) {
            case .absent, .null:
                continue
            case .blank, .malformed:
                throw Rejected()
            case .exact(let id):
                if let declaredRoot, declaredRoot != id { throw Rejected() }
                declaredRoot = id
            }
        }
        state.root = declaredRoot ?? "root"
        if let raw = source["dataModel"] {
            guard let model = raw.objectValue else { throw Rejected() }
            state.model = try plainObject(model, depth: 0, budget: &budget)
        }
        if let components = source["components"] { try addNodes(to: &state, components, budget: &budget) }
        return state
    }

    private static func addNodes(to state: inout State, _ raw: JsonValue?, budget: inout ReplayBudget) throws {
        guard let batch = raw?.arrayValue, batch.count <= A2UiReplayLimits.components else { throw Rejected() }
        var seen: Set<String> = []
        for entry in batch {
            let node = try parseNode(entry, budget: &budget)
            guard seen.insert(node.id).inserted else { throw Rejected() }
            if let position = state.positions[node.id] {
                state.nodes[position] = node
            } else {
                guard state.nodes.count < A2UiReplayLimits.components else { throw Rejected() }
                state.positions[node.id] = state.nodes.count
                state.nodes.append(node)
            }
        }
    }

    private static func namesOtherComponent(_ raw: JsonValue?, than component: String) -> Bool {
        guard let type = A2UiIdentity(raw).value else { return false }
        return type != component && componentNames.contains(type)
    }

    private static func parseNode(_ raw: JsonValue, budget: inout ReplayBudget) throws -> A2UiComponentNode {
        guard let node = raw.objectValue else { throw Rejected() }
        let id = try exact(node["id"])
        let declared = present(node, "component")
        let nestedProps = present(node, "props")
        let name: String
        let separateProps: Object?
        if let wrapped = declared?.objectValue {
            guard nestedProps == nil, wrapped.count == 1, let (key, payload) = wrapped.first,
                  let fields = payload.objectValue else { throw Rejected() }
            name = try exact(.string(key))
            separateProps = fields
        } else {
            name = try exact(declared ?? present(node, "type"))
            separateProps = nestedProps?.objectValue
            guard nestedProps == nil || separateProps != nil else { throw Rejected() }
        }
        if let separateProps {
            let conflicts = separateProps.keys.contains {
                node[$0] != nil || $0 == "id" || $0 == "component" || $0 == "props"
            }
            if conflicts { throw Rejected() }
        }
        let sources = [node, separateProps].compactMap { $0 }
        if sources.contains(where: { namesOtherComponent($0["type"], than: name) }) { throw Rejected() }
        let single = sources.compactMap { present($0, "child") }
        let multiple = sources.compactMap { present($0, "children") }
        guard single.count + multiple.count <= 1 else { throw Rejected() }
        let props = (separateProps ?? node).filter { !structuralKeys.contains($0.key) }
        return A2UiComponentNode(
            id: id,
            component: name,
            child: try single.first.map { try exact($0) },
            children: try multiple.first.map(childList) ?? [],
            props: try plainObject(props, depth: 0, budget: &budget)
        )
    }

    private static func childList(_ raw: JsonValue) throws -> [String] {
        let list: [JsonValue]
        switch raw {
        case .array(let items):
            list = items
        case .object(let object):
            guard object.count == 1, let items = object["explicitList"]?.arrayValue else { throw Rejected() }
            list = items
        default:
            throw Rejected()
        }
        guard list.count <= A2UiReplayLimits.children else { throw Rejected() }
        let ids = try list.map { try exact($0) }
        guard Set(ids).count == ids.count else { throw Rejected() }
        return ids
    }

    private static func updateModel(of state: inout State, _ body: Object, budget: inout ReplayBudget) throws {
        let path: String
        switch present(body, "path") {
        case nil: path = ""
        case .string(let text)?: path = text
        default: throw Rejected()
        }
        if path.isEmpty {
            let values = [present(body, "value"), present(body, "contents")].compactMap { $0 }
            guard values.count == 1, let patch = values[0].objectValue else { throw Rejected() }
            try budget.charge(state.model.count + patch.count)
            state.model.merge(try plainObject(patch, depth: 0, budget: &budget)) { _, next in next }
            return
        }
        guard present(body, "contents") == nil, let raw = body["value"] else { throw Rejected() }
        let segments = try pointerSegments(path)
        let value = try plainValue(raw, depth: segments.count, budget: &budget)
        state.model = try put(value, at: segments[...], in: state.model, budget: &budget)
    }

    static func isSafePatch(_ operations: [JsonPatchOp]) -> Bool {
        operations.count <= A2UiReplayLimits.messages && operations.allSatisfy { operation in
            switch operation {
            case .add(let path, _), .replace(let path, _), .remove(let path):
                return path.isEmpty || (try? decodedPointer(path)) != nil
            }
        }
    }

    static func isBounded(_ content: [String: JsonValue]) -> Bool {
        var pending = content.values.map { ($0, 1) }
        var visits = pending.count + 1
        guard visits <= A2UiReplayLimits.replayCost else { return false }
        while let (element, level) = pending.popLast() {
            let children: [JsonValue]
            switch element {
            case .object(let object): children = Array(object.values)
            case .array(let items): children = items
            case .double(let number):
                guard number.isFinite else { return false }
                continue
            case .null, .bool, .int, .string: continue
            }
            visits += children.count
            guard children.isEmpty || level < A2UiReplayLimits.wireDepth, visits <= A2UiReplayLimits.replayCost else { return false }
            for child in children { pending.append((child, level + 1)) }
        }
        return true
    }

    private static func pointerSegments(_ path: String) throws -> [String] {
        let segments = try decodedPointer(path)
        guard segments.count <= A2UiReplayLimits.dataDepth else { throw Rejected() }
        return segments
    }

    private static func decodedPointer(_ path: String) throws -> [String] {
        let bytes = path.utf8
        guard bytes.count <= A2UiReplayLimits.pointerBytes, bytes.first == 0x2F else { throw Rejected() }
        return try Array(bytes).dropFirst()
            .split(separator: 0x2F, omittingEmptySubsequences: false)
            .map(decodeSegment)
    }

    private static func decodeSegment(_ raw: ArraySlice<UInt8>) throws -> String {
        guard !raw.isEmpty else { throw Rejected() }
        var decoded: [UInt8] = []
        var iterator = raw.makeIterator()
        while let byte = iterator.next() {
            guard byte == 0x7E else {
                decoded.append(byte)
                continue
            }
            switch iterator.next() {
            case 0x30?: decoded.append(0x7E)
            case 0x31?: decoded.append(0x2F)
            default: throw Rejected()
            }
        }
        let segment = String(decoding: decoded, as: UTF8.self)
        try checkKey(segment)
        return segment
    }

    private static func put(
        _ value: A2UiValue, at path: ArraySlice<String>, in object: [String: A2UiValue], budget: inout ReplayBudget
    ) throws -> [String: A2UiValue] {
        guard let key = path.first else { throw Rejected() }
        try budget.charge(object.count)
        var copy = object
        copy[key] = try put(value, at: path.dropFirst(), replacing: object[key] ?? .null, budget: &budget)
        return copy
    }

    private static func put(
        _ value: A2UiValue, at path: ArraySlice<String>, replacing current: A2UiValue, budget: inout ReplayBudget
    ) throws -> A2UiValue {
        guard let key = path.first else { return value }
        switch current {
        case .null:
            try budget.addEntry()
            return .object(try put(value, at: path, in: [:], budget: &budget))
        case .object(let object):
            return .object(try put(value, at: path, in: object, budget: &budget))
        case .array(var items):
            let index = try arrayIndex(key)
            guard index < items.count else { throw Rejected() }
            try budget.charge(items.count)
            items[index] = try put(value, at: path.dropFirst(), replacing: items[index], budget: &budget)
            return .array(items)
        case .string, .number, .bool:
            throw Rejected()
        }
    }

    private static func arrayIndex(_ raw: String) throws -> Int {
        let digits = raw.utf8
        guard digits.allSatisfy({ (0x30...0x39).contains($0) }), digits.count == 1 || digits.first != 0x30,
              let index = Int(raw) else { throw Rejected() }
        return index
    }

    private static func checkAcyclic(_ state: State) throws {
        var incoming: [String: Int] = [:]
        for node in state.nodes {
            for child in node.childIds { incoming[child, default: 0] += 1 }
        }
        var ready = state.nodes.filter { incoming[$0.id] == nil }
        var settled = 0
        while let node = ready.popLast() {
            settled += 1
            for child in node.childIds {
                incoming[child, default: 0] -= 1
                if incoming[child] == 0, let position = state.positions[child] { ready.append(state.nodes[position]) }
            }
        }
        guard settled == state.nodes.count else { throw Rejected() }
    }

    private static func checkGraph(_ state: State) throws {
        guard state.positions[state.root] != nil else { throw Rejected() }
        for node in state.nodes {
            guard node.childIds.allSatisfy({ state.positions[$0] != nil }) else { throw Rejected() }
        }
        try checkAcyclic(state)
        var visits = 0
        var pending = [(state.root, 0)]
        while let (id, depth) = pending.popLast() {
            visits += 1
            guard visits <= A2UiReplayLimits.graphVisits, depth <= A2UiReplayLimits.graphDepth else { throw Rejected() }
            guard let position = state.positions[id] else { continue }
            for child in state.nodes[position].childIds { pending.append((child, depth + 1)) }
        }
    }

    private static func plainObject(
        _ source: Object, depth: Int, budget: inout ReplayBudget
    ) throws -> [String: A2UiValue] {
        if depth > A2UiReplayLimits.dataDepth { throw Rejected() }
        try budget.addEntry()
        var result: [String: A2UiValue] = [:]
        for (key, value) in source {
            result[key] = try plainValue(value, depth: depth + 1, budget: &budget)
        }
        return result
    }

    private static func plainValue(
        _ source: JsonValue, depth: Int, budget: inout ReplayBudget
    ) throws -> A2UiValue {
        if case .object(let object) = source {
            return .object(try plainObject(object, depth: depth, budget: &budget))
        }
        if depth > A2UiReplayLimits.dataDepth { throw Rejected() }
        try budget.addEntry()
        switch source {
        case .null: return .null
        case .bool(let value): return .bool(value)
        case .int(let value): return .number(Double(value))
        case .double(let value): return .number(value)
        case .string(let value): return .string(value)
        case .array(let items):
            var result: [A2UiValue] = []
            for item in items { result.append(try plainValue(item, depth: depth + 1, budget: &budget)) }
            return .array(result)
        case .object:
            throw Rejected()
        }
    }
}
