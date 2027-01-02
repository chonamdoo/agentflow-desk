import Foundation

package struct ComposerDirectoryWithdrawnInfo: Hashable, Sendable {
    package let reason: String
    package let replacement: String?

    package init(reason: String, replacement: String? = nil) {
        self.reason = reason
        let cleanReplacement = replacement?.trimmingCharacters(in: .whitespacesAndNewlines)
        self.replacement = (cleanReplacement?.isEmpty == false) ? cleanReplacement : nil
    }
}

package struct ComposerDirectoryEntry: Hashable, Sendable {
    package enum Kind: String, Hashable, Sendable {
        case skill
        case command
        case file
    }

    package let name: String
    package let kind: Kind
    package let withdrawn: ComposerDirectoryWithdrawnInfo?
    package let source: String?
    package let isApprovedProjectSkill: Bool?

    package init(
        name: String,
        kind: Kind,
        withdrawn: ComposerDirectoryWithdrawnInfo? = nil,
        source: String? = nil,
        isApprovedProjectSkill: Bool? = nil
    ) {
        self.name = name
        self.kind = kind
        self.withdrawn = withdrawn
        let cleanSource = source?.trimmingCharacters(in: .whitespacesAndNewlines)
        self.source = (cleanSource?.isEmpty == false) ? cleanSource : nil
        self.isApprovedProjectSkill = isApprovedProjectSkill
    }
}

struct SlashDirectoryWireEntry: Decodable, Sendable {
    let name: String
    let kind: String
    let provider: String?
    let source: String?
    let scope: String?
    let approved: Bool?
}

enum SlashDirectoryCompat {
    static let reservedNames: Set<String> = ["compact", "restore", "btw", "side", "side-chat", "skill", "dry-run"]
    static let maxSegmentBytes = 64
    static let maxNameBytes = 128
    static let UNSHIP_TRIGGER = "3~6개월 뒤나 새 주요 모델 출시 때 같은 과제로 비교해 어느 쪽도 나빠지지 않으면 제거한다"
    static var isIsolated: Bool { ProcessInfo.processInfo.environment["AFDESK_B_OFF"] == "1" }

    static func isSafeSkillSlug(_ name: String) -> Bool {
        !name.isEmpty && name.utf8.count <= maxSegmentBytes && name.utf8.allSatisfy(isSlugByte)
    }

    static func isSafeCommandName(_ name: String) -> Bool {
        guard !name.isEmpty, name.utf8.count <= maxNameBytes else { return false }
        let segments = name.split(separator: ":", omittingEmptySubsequences: false)
        guard let head = segments.first, !reservedNames.contains(head.lowercased()) else { return false }
        return segments.allSatisfy { isSafeSkillSlug(String($0)) }
    }

    static func entries(
        from wire: [SlashDirectoryWireEntry], provider requested: String?, isolated: Bool = isIsolated
    ) -> [ComposerDirectoryEntry] {
        if isolated {
            return wire.compactMap { row in
                ComposerDirectoryEntry.Kind(rawValue: row.kind).map { ComposerDirectoryEntry(name: row.name, kind: $0) }
            }
        }
        var seen = Set<ComposerDirectoryEntry>()
        return wire.compactMap { row in
            if let requested, let owner = row.provider, owner.caseInsensitiveCompare(requested) != .orderedSame {
                return nil
            }
            guard let kind = ComposerDirectoryEntry.Kind(rawValue: row.kind), kind != .file else { return nil }
            let name = kind == .skill && row.name.hasPrefix("skill:") ? String(row.name.dropFirst("skill:".count)) : row.name
            guard kind == .skill ? isSafeSkillSlug(name) : isSafeCommandName(name) else { return nil }
            let resolvedSource = row.source ?? row.scope
            let entry = ComposerDirectoryEntry(
                name: name,
                kind: kind,
                source: resolvedSource,
                isApprovedProjectSkill: row.approved
            )
            return seen.insert(entry).inserted ? entry : nil
        }
    }

    private static func isSlugByte(_ byte: UInt8) -> Bool {
        switch byte {
        case UInt8(ascii: "a")...UInt8(ascii: "z"), UInt8(ascii: "A")...UInt8(ascii: "Z"),
             UInt8(ascii: "0")...UInt8(ascii: "9"), UInt8(ascii: "-"), UInt8(ascii: "_"):
            return true
        default:
            return false
        }
    }
}
