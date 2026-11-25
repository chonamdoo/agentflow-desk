import Foundation

public enum JsonPatchError: Error, Sendable, Equatable {
    case invalidPointer(String)
    case forbiddenKey(String)
    case missingParent(String)
    case indexOutOfBounds(Int, count: Int)
    case nonContainerTarget(String)
    case keyNotFound(String)
}

public enum JsonPatchReducer {
    private static let forbiddenKeys: Set<String> = ["__proto__", "constructor", "prototype"]

    public static func apply(
        _ ops: [JsonPatchOp],
        to root: [String: JsonValue]
    ) throws -> [String: JsonValue] {
        var current = JsonValue.object(root)
        for op in ops {
            current = try apply(op, to: current)
        }
        guard case .object(let updated) = current else {
            throw JsonPatchError.nonContainerTarget("")
        }
        return updated
    }

    public static func apply(_ op: JsonPatchOp, to root: JsonValue) throws -> JsonValue {
        switch op {
        case .add(let path, let value):
            let tokens = try parsePointer(path)
            if tokens.isEmpty { return value }
            return try applyMutation(to: root, tokens: tokens, index: 0, mode: .add(value))

        case .replace(let path, let value):
            let tokens = try parsePointer(path)
            if tokens.isEmpty { return value }
            return try applyMutation(to: root, tokens: tokens, index: 0, mode: .replace(value))

        case .remove(let path):
            let tokens = try parsePointer(path)
            guard !tokens.isEmpty else {
                throw JsonPatchError.invalidPointer(path)
            }
            return try applyMutation(to: root, tokens: tokens, index: 0, mode: .remove)
        }
    }

    private enum MutationMode {
        case add(JsonValue)
        case replace(JsonValue)
        case remove
    }

    private static func parsePointer(_ pointer: String) throws -> [String] {
        if pointer.isEmpty { return [] }
        guard pointer.hasPrefix("/") else {
            throw JsonPatchError.invalidPointer(pointer)
        }
        let rawSegments = pointer.dropFirst().split(separator: "/", omittingEmptySubsequences: false)
        return try rawSegments.map { raw in
            let unescaped = String(raw)
                .replacingOccurrences(of: "~1", with: "/")
                .replacingOccurrences(of: "~0", with: "~")
            if forbiddenKeys.contains(unescaped) {
                throw JsonPatchError.forbiddenKey(unescaped)
            }
            return unescaped
        }
    }

    private static func applyMutation(
        to container: JsonValue,
        tokens: [String],
        index: Int,
        mode: MutationMode
    ) throws -> JsonValue {
        let token = tokens[index]
        let isLeaf = index == tokens.count - 1

        switch container {
        case .object(var dict):
            if isLeaf {
                switch mode {
                case .add(let value):
                    dict[token] = value
                case .replace(let value):
                    guard dict[token] != nil else {
                        throw JsonPatchError.keyNotFound(token)
                    }
                    dict[token] = value
                case .remove:
                    guard dict.removeValue(forKey: token) != nil else {
                        throw JsonPatchError.keyNotFound(token)
                    }
                }
                return .object(dict)
            }

            guard let child = dict[token] else {
                throw JsonPatchError.missingParent(token)
            }
            dict[token] = try applyMutation(to: child, tokens: tokens, index: index + 1, mode: mode)
            return .object(dict)

        case .array(var array):
            if isLeaf {
                switch mode {
                case .add(let value):
                    if token == "-" {
                        array.append(value)
                    } else {
                        guard let idx = Int(token), idx >= 0, idx <= array.count else {
                            throw JsonPatchError.indexOutOfBounds(Int(token) ?? -1, count: array.count)
                        }
                        array.insert(value, at: idx)
                    }
                case .replace(let value):
                    guard let idx = Int(token), idx >= 0, idx < array.count else {
                        throw JsonPatchError.indexOutOfBounds(Int(token) ?? -1, count: array.count)
                    }
                    array[idx] = value
                case .remove:
                    guard let idx = Int(token), idx >= 0, idx < array.count else {
                        throw JsonPatchError.indexOutOfBounds(Int(token) ?? -1, count: array.count)
                    }
                    array.remove(at: idx)
                }
                return .array(array)
            }

            guard let idx = Int(token), idx >= 0, idx < array.count else {
                throw JsonPatchError.indexOutOfBounds(Int(token) ?? -1, count: array.count)
            }
            array[idx] = try applyMutation(to: array[idx], tokens: tokens, index: index + 1, mode: mode)
            return .array(array)

        default:
            throw JsonPatchError.nonContainerTarget(token)
        }
    }
}
