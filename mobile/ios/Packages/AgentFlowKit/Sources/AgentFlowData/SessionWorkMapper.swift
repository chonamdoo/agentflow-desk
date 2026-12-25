import AgentFlowAGUI
import AgentFlowDomain
import Foundation

enum SessionWorkMapper {
    private static let answerKinds: Set<String> = ["assistant_message", "agent_message", "error"]
    private static let shownElsewhere: Set<String> = answerKinds.union([
        "user_message", "user_question", "todo_list", "subagent", "followups"
    ])

    static func weave(
        _ entries: [SessionItemDTO],
        message: (SessionItemDTO) -> ProjectSessionMessage?
    ) -> [ProjectSessionMessage] {
        let fileEditTurns = fileEditTurnIds(entries)
        var woven: [ProjectSessionMessage] = []
        var pending: [SessionWorkRow] = []
        var pendingTurn = ""
        var pendingAt: Date?

        func flush() {
            guard let first = pending.first else { return }
            var entry = ProjectSessionMessage(
                id: "work-\(first.id)",
                turnId: pendingTurn.isEmpty ? nil : pendingTurn,
                role: .system,
                content: "",
                createdAt: pendingAt
            )
            entry.work = pending
            woven.insert(entry, at: endOfTurn(entry.turnId, in: woven))
            pending = []
        }

        func hold(_ rows: [SessionWorkRow], from entry: SessionItemDTO) {
            if pending.isEmpty {
                pendingTurn = entry.turnId ?? ""
                pendingAt = entry.createdAt?.date ?? entry.updatedAt?.date
            }
            for row in rows {
                if let index = pending.firstIndex(where: { $0.id == row.id }) {
                    pending[index] = row
                } else {
                    pending.append(row)
                }
            }
        }

        for entry in entries {
            guard let obj = entry.item?.objectValue else { continue }
            if (entry.turnId ?? "") != pendingTurn { flush() }
            let fallbackId = "\(entry.turnId ?? "turn")-\(entry.position ?? 0)"
            let itemId = nonBlank(obj["id"]?.stringValue) ?? fallbackId
            if let row = itemRow(obj, id: itemId) {
                hold([row], from: entry)
                continue
            }
            let kind = trimmed(obj["kind"]?.stringValue).lowercased()
            let hasFileEditTool = fileEditTurns.contains(trimmed(entry.turnId))
            let files = answerKinds.contains(kind) && !hasFileEditTool ? fileRows(obj, itemId: itemId) : []
            if !files.isEmpty { hold(files, from: entry) }
            if var mapped = message(entry) {
                if answerKinds.contains(kind) {
                    mapped.work = pending
                    pending = []
                } else {
                    flush()
                }
                woven.append(mapped)
            } else if !files.isEmpty {
                flush()
            }
        }
        flush()
        return woven
    }

    private static func fileEditTurnIds(_ entries: [SessionItemDTO]) -> Set<String> {
        var turns: Set<String> = []
        for entry in entries {
            let turnId = trimmed(entry.turnId)
            guard !turnId.isEmpty,
                  let obj = entry.item?.objectValue,
                  trimmed(obj["kind"]?.stringValue).lowercased() == "tool_call",
                  trimmed(obj["toolKind"]?.stringValue) == "file_edit" else { continue }
            turns.insert(turnId)
        }
        return turns
    }

    private static func endOfTurn(_ turnId: String?, in messages: [ProjectSessionMessage]) -> Int {
        guard let turnId, let own = messages.lastIndex(where: { $0.turnId == turnId }) else { return messages.count }
        return messages[(own + 1)...].firstIndex { $0.turnId != nil && $0.turnId != turnId } ?? messages.count
    }

    static func itemRow(_ item: [String: JsonValue], id: String) -> SessionWorkRow? {
        let kind = trimmed(item["kind"]?.stringValue)
        guard !kind.isEmpty, !shownElsewhere.contains(kind.lowercased()) else { return nil }
        let rawStatus = trimmed(item["status"]?.stringValue)
        let reportedExit = item["exitCode"]?.intValue
        let exitCode = reportedExit == 0 ? nil : reportedExit
        let errorMessage = trimmed(item["error"]?.objectValue?["message"]?.stringValue)
        let failed = exitCode != nil || !errorMessage.isEmpty || rawStatus == "failed" || rawStatus == "declined"
        let isTool = kind.lowercased() == "tool_call"
        let headline = isTool ? toolHeadline(item) : (title: kind, summary: otherSummary(item))
        let output = item["output"]?.objectValue
        let body: String = isTool ? changedFiles(item) : (item["text"]?.stringValue ?? "")
        let outputText: String = output?["text"]?.stringValue ?? ""
        let cut: String = output?["truncated"]?.boolValue == true ? "… 출력 일부만 표시" : ""
        let exitText: String = exitCode.map { "종료 코드 \($0)" } ?? ""
        let candidates: [String] = [headline.summary, body, outputText, cut, errorMessage, exitText]
        var parts: [String] = []
        for part in candidates where !trimmed(part).isEmpty && !parts.contains(part) {
            parts.append(part)
        }
        return SessionWorkRow(
            id: id,
            title: headline.title,
            status: statusLabel(failed && (rawStatus == "completed" || rawStatus.isEmpty) ? "failed" : rawStatus),
            summary: headline.summary,
            detail: parts.joined(separator: "\n\n"),
            isFailed: failed
        )
    }

    static func fileRows(_ item: [String: JsonValue], itemId: String) -> [SessionWorkRow] {
        guard let evidence = item["fileEvidence"]?.objectValue else { return [] }
        let files = evidence["files"]?.arrayValue ?? []
        var rows: [SessionWorkRow] = []
        var proposed: [[String]: Int] = [:]
        for (index, raw) in files.enumerated() {
            guard let file = raw.objectValue, let path = nonBlank(file["path"]?.stringValue) else { continue }
            let action: String = file["action"]?.stringValue ?? ""
            let state = file["state"]?.stringValue ?? ""
            let patch: String = file["patch"]?.stringValue ?? ""
            let cut: String = file["patchTruncated"]?.boolValue == true ? "… 변경 내용 일부만 표시" : ""
            let pieces: [String] = [path, patch, cut]
            let detail = pieces.filter { !trimmed($0).isEmpty }.joined(separator: "\n\n")
            let key: [String] = [path, action, patch, cut]
            let earlier = proposed.removeValue(forKey: key)
            let row = SessionWorkRow(
                id: earlier.map { rows[$0].id } ?? "\(itemId):file:\(index)",
                title: actionLabel(action),
                status: fileStateLabel(state),
                summary: path,
                detail: detail,
                isFailed: state == "failed"
            )
            if let earlier {
                rows[earlier] = row
            } else {
                rows.append(row)
            }
            if state == "proposed", !trimmed(patch).isEmpty { proposed[key] = earlier ?? rows.count - 1 }
        }
        if evidence["truncated"]?.boolValue == true {
            rows.append(SessionWorkRow(id: "\(itemId):file:more", title: "파일 기록 일부만 표시", isNote: true))
        }
        return rows
    }

    private static func toolHeadline(_ item: [String: JsonValue]) -> (title: String, summary: String) {
        let input = item["input"]?.objectValue
        let toolKind = item["toolKind"]?.stringValue ?? ""
        let toolName = nonBlank(item["toolName"]?.stringValue)
        let given = nonBlank(item["title"]?.stringValue)
        func field(_ keys: String...) -> String {
            keys.lazy.compactMap { nonBlank(item[$0]?.stringValue ?? input?[$0]?.stringValue) }.first ?? ""
        }
        func orElse(_ value: String, _ fallback: String?) -> String {
            value.isEmpty ? (fallback ?? "") : value
        }
        switch toolKind {
        case "command":
            return ("명령 실행", orElse(field("command"), given))
        case "file_edit":
            return ("파일 수정", orElse(changedPaths(item), given ?? toolName))
        case "file_read":
            return ("파일 읽기", orElse(field("path", "file_path"), given))
        case "search":
            return ("검색", orElse(field("query", "pattern"), given))
        case "web":
            return ("웹", given ?? field("url", "query"))
        case "browser":
            return ("브라우저", given ?? [field("action"), field("url")].filter { !$0.isEmpty }.joined(separator: " "))
        case "mcp":
            let target = [field("server"), field("tool")].filter { !$0.isEmpty }.joined(separator: " · ")
            return (given ?? orElse(target, toolName ?? toolKind), "")
        default:
            return (toolName ?? orElse(toolKind, "tool_call"), given ?? "")
        }
    }

    private static func otherSummary(_ item: [String: JsonValue]) -> String {
        ["title", "message", "summary", "label"].lazy.compactMap { nonBlank(item[$0]?.stringValue) }.first ?? ""
    }

    private static func changes(_ item: [String: JsonValue]) -> [[String: JsonValue]] {
        (item["changes"]?.arrayValue ?? []).compactMap(\.objectValue)
    }

    private static func changedPaths(_ item: [String: JsonValue]) -> String {
        let paths = changes(item).compactMap { nonBlank($0["path"]?.stringValue) }
        return paths.count > 1 ? "파일 \(paths.count)개" : (paths.first ?? "")
    }

    private static func changedFiles(_ item: [String: JsonValue]) -> String {
        changes(item)
            .map { change in
                [change["path"]?.stringValue ?? "", change["diff"]?.stringValue ?? ""]
                    .filter { !trimmed($0).isEmpty }
                    .joined(separator: "\n")
            }
            .joined(separator: "\n\n")
    }

    private static func statusLabel(_ raw: String) -> String {
        switch raw {
        case "in_progress": return "실행 중"
        case "completed": return "완료"
        case "failed": return "실패"
        case "declined": return "거절됨"
        case "cancelled": return "취소됨"
        default: return raw
        }
    }

    private static func actionLabel(_ raw: String) -> String {
        switch raw {
        case "read": return "파일 읽기"
        case "edit": return "파일 수정"
        case "add": return "파일 추가"
        case "delete": return "파일 삭제"
        case "rename": return "파일 이름 변경"
        default: return raw.isEmpty ? "파일" : raw
        }
    }

    private static func fileStateLabel(_ raw: String) -> String {
        switch raw {
        case "requested": return "요청됨"
        case "proposed": return "제안됨"
        case "applied": return "적용됨"
        case "reported": return "보고됨"
        case "read": return "읽음"
        case "failed": return "실패"
        default: return raw
        }
    }

    private static func trimmed(_ value: String?) -> String {
        (value ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
    }

    private static func nonBlank(_ value: String?) -> String? {
        guard let value, !trimmed(value).isEmpty else { return nil }
        return value
    }
}
