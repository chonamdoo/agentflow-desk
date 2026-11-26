import AgentFlowDomain
import Foundation

/// Maps an AG-UI activity (`activityType == "genui"`) to a bot-drawn block. Anything the gate
/// does not allow still maps here; the design-system view turns it into plain text.
///
/// The server sends `messageId = "genui:<blockId>"` and the validated block as `content`, with
/// its own `blockId` and `status` (`open` or `submitted`). The block id is the one the submit
/// route takes.
public enum GenUiActivityMapper {
    public static let activityType = "genui"

    public static func block(from item: AgUiActivityItem, agentName: String) -> GenUiBlock? {
        guard item.activityType.lowercased() == activityType else { return nil }
        let c = item.content
        let kind = string(c["kind"]) ?? ""
        guard !kind.isEmpty else { return nil }
        let title = string(c["title"]) ?? ""
        let prefix = "\(activityType):"
        let blockId = string(c["blockId"]) ?? (item.id.hasPrefix(prefix) ? String(item.id.dropFirst(prefix.count)) : item.id)
        return GenUiBlock(
            id: blockId,
            rawKind: kind,
            agentName: agentName,
            title: title,
            subtitle: string(c["subtitle"]),
            submitLabel: string(c["submitLabel"]),
            fields: objects(c["fields"]).compactMap { o in
                guard let id = string(o["id"]), let label = string(o["label"]) else { return nil }
                return GenUiField(id: id, label: label, value: string(o["value"]) ?? "", placeholder: string(o["placeholder"]) ?? "", isRequired: bool(o["required"]))
            },
            options: objects(c["options"]).compactMap { o in
                guard let id = string(o["id"]), let t = string(o["title"]) else { return nil }
                return GenUiOption(id: id, title: t, subtitle: string(o["subtitle"]) ?? "", selected: bool(o["selected"]))
            },
            progressItems: objects(c["progress"]).compactMap { o in
                guard let id = string(o["id"]), let label = string(o["label"]), let f = number(o["fraction"]) else { return nil }
                return GenUiProgressItem(id: id, label: label, fraction: f)
            },
            columns: strings(c["columns"]),
            rows: array(c["rows"]).map { strings($0) },
            plainTextFallback: string(c["fallback"]) ?? title,
            isSubmitted: string(c["status"]) == "submitted"
        )
    }

    private static func string(_ v: JsonValue?) -> String? {
        if case .string(let s)? = v { return s }
        return nil
    }

    private static func bool(_ v: JsonValue?) -> Bool {
        if case .bool(let b)? = v { return b }
        return false
    }

    private static func number(_ v: JsonValue?) -> Double? {
        switch v {
        case .double(let d)?: return d
        case .int(let i)?: return Double(i)
        default: return nil
        }
    }

    private static func array(_ v: JsonValue?) -> [JsonValue] {
        if case .array(let a)? = v { return a }
        return []
    }

    private static func objects(_ v: JsonValue?) -> [[String: JsonValue]] {
        array(v).compactMap { if case .object(let o) = $0 { return o } else { return nil } }
    }

    private static func strings(_ v: JsonValue?) -> [String] {
        array(v).compactMap { string($0) }
    }

    private static func strings(_ v: JsonValue) -> [String] {
        if case .array(let a) = v { return a.compactMap { string($0) } }
        return []
    }
}
