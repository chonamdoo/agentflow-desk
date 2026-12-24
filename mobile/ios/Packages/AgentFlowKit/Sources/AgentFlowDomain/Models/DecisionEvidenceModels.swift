import Darwin
import Foundation

public enum DecisionEvidenceKind: String, CaseIterable, Codable, Sendable, Equatable, Hashable {
    case fileLine = "file_line", commandOutput = "command_output", measuredValue = "measured_value", link = "link"
    case conversationRef = "conversation_ref"
    public init?(wireValue: String?) { guard let wireValue else { return nil }; self.init(rawValue: wireValue) }
    public var chipLabelKo: String {
        switch self { case .fileLine: return "파일"; case .commandOutput: return "명령"; case .measuredValue: return "실측"; case .link: return "링크"; case .conversationRef: return "대화" }
    }
}

public struct DecisionEvidenceItem: Codable, Sendable, Equatable, Hashable {
    public let kind: String
    public let path, command, output, metric, value, url, title, note, messageId, quote: String?
    public let line, lineEnd: Int?

    public init(
        kind: String, path: String? = nil, line: Int? = nil, lineEnd: Int? = nil,
        command: String? = nil, output: String? = nil, metric: String? = nil, value: String? = nil,
        url: String? = nil, title: String? = nil, note: String? = nil,
        messageId: String? = nil, quote: String? = nil
    ) {
        self.kind = kind; self.path = path; self.line = line; self.lineEnd = lineEnd
        self.command = command; self.output = output; self.metric = metric; self.value = value
        self.url = url; self.title = title; self.note = note
        self.messageId = messageId; self.quote = quote
    }

    public var knownKind: DecisionEvidenceKind? { DecisionEvidenceKind(wireValue: kind) }
    public var chipLabelKo: String { knownKind?.chipLabelKo ?? DecisionEvidenceValidator.cleanText(kind, preserveNewlines: false) }
    public var safeExternalURL: URL? { knownKind == .link ? url.flatMap(DecisionEvidenceValidator.safeWebURL) : nil }

    public var formattedPrimaryText: String {
        switch knownKind {
        case .fileLine:
            let p = (path ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
            if let line, let lineEnd, lineEnd > line { return "\(p):\(line)-\(lineEnd)" }
            return line.map { "\(p):\($0)" } ?? p
        case .commandOutput:
            let cmd = DecisionEvidenceValidator.cleanText(command ?? "", preserveNewlines: false)
            let outLines = DecisionEvidenceValidator.cleanText(output ?? "", preserveNewlines: true)
                .split(separator: "\n", omittingEmptySubsequences: false).map(String.init)
            var lines = ["$ \(cmd)"] + outLines.prefix(DecisionEvidenceValidator.outputDisplayLines)
            if outLines.count > DecisionEvidenceValidator.outputDisplayLines { lines.append("…") }
            return lines.joined(separator: "\n")
        case .measuredValue:
            return "\(DecisionEvidenceValidator.cleanText(metric ?? "", preserveNewlines: false)) = \(DecisionEvidenceValidator.cleanText(value ?? "", preserveNewlines: false))"
        case .link:
            return safeExternalURL?.absoluteString ?? ""
        case .conversationRef:
            return Self.conversationChipText(quote ?? "")
        case nil:
            return note.map { DecisionEvidenceValidator.cleanText($0, preserveNewlines: false) } ?? ""
        }
    }

    private static let maxConversationChipScalars = 80

    static func cleanedConversationQuote(_ raw: String) -> String {
        UnicodeWhiteSpace.trimmed(DecisionEvidenceValidator.cleanText(raw, preserveNewlines: false))
    }

    private static func conversationChipText(_ raw: String) -> String {
        let quote = cleanedConversationQuote(raw)
        let scalars = quote.unicodeScalars
        guard scalars.count > maxConversationChipScalars else { return "“\(quote)”" }
        var clipped = String.UnicodeScalarView()
        clipped.append(contentsOf: scalars.prefix(maxConversationChipScalars - 1))
        return "“\(String(clipped))…”"
    }

    public var formattedSecondaryText: String? {
        let cleanTitle = title.map { DecisionEvidenceValidator.cleanText($0, preserveNewlines: false) }
        let cleanNote = note.map { DecisionEvidenceValidator.cleanText($0, preserveNewlines: false) }
        switch knownKind {
        case .link:
            let parts = [cleanTitle, cleanNote].compactMap { $0?.isEmpty == false ? $0 : nil }
            return parts.isEmpty ? nil : parts.joined(separator: " · ")
        case nil: return nil
        default: return cleanNote?.isEmpty == false ? cleanNote : nil
        }
    }
}

public struct DecisionEvidenceClaim: Codable, Sendable, Equatable, Hashable {
    public let text: String
    public let evidence: [DecisionEvidenceItem]
    public init(text: String, evidence: [DecisionEvidenceItem] = []) { self.text = text; self.evidence = evidence }
}

public struct DecisionOptionClaims: Codable, Sendable, Equatable, Hashable {
    public let impact, pros, cons: [DecisionEvidenceClaim]
    public init(impact: [DecisionEvidenceClaim] = [], pros: [DecisionEvidenceClaim] = [], cons: [DecisionEvidenceClaim] = []) {
        self.impact = impact; self.pros = pros; self.cons = cons
    }
    public var isEmpty: Bool { impact.isEmpty && pros.isEmpty && cons.isEmpty }
}

public struct DecisionRecommendation: Codable, Sendable, Equatable, Hashable {
    public let optionId, reason: String
    public let evidence: [DecisionEvidenceItem]
    public init(optionId: String, reason: String, evidence: [DecisionEvidenceItem] = []) {
        self.optionId = optionId; self.reason = reason; self.evidence = evidence
    }
}

public struct DecisionUnverifiedItem: Codable, Sendable, Equatable, Hashable {
    public let text, origin: String
    public let optionId, field, code: String?
    public init(text: String, optionId: String? = nil, field: String? = nil, origin: String = "agent", code: String? = nil) {
        self.text = text; self.optionId = optionId; self.field = field; self.origin = origin; self.code = code
    }
    public var fieldLabelKo: String? {
        switch field {
        case "impact": return DecisionCardCopy.impactLabel
        case "pros": return DecisionCardCopy.prosLabel
        case "cons": return DecisionCardCopy.consLabel
        case "recommendation": return DecisionCardCopy.recommendationBadge
        default: return nil
        }
    }
    public var codeNoteKo: String? {
        switch code {
        case "invalid_evidence": return DecisionCardCopy.invalidEvidenceCodeNote
        case "option_mismatch": return DecisionCardCopy.optionMismatchCodeNote
        case "evidence_rejected": return DecisionCardCopy.evidenceRejectedCodeNote
        case "file_not_found": return DecisionCardCopy.fileNotFoundCodeNote
        case "line_out_of_range": return DecisionCardCopy.lineOutOfRangeCodeNote
        case "quote_not_found": return DecisionCardCopy.quoteNotFoundCodeNote
        default: return nil
        }
    }
}

public enum DecisionTriangulationMode: String, CaseIterable, Codable, Sendable, Equatable, Hashable {
    case off, auto, manual
    public init?(wireValue: String?) { guard let wireValue else { return nil }; self.init(rawValue: wireValue) }
}

public enum DecisionTriangulationIndependence: String, CaseIterable, Codable, Sendable, Equatable, Hashable {
    case crossProvider = "cross_provider", sameProvider = "same_provider"
    public init?(wireValue: String?) { guard let wireValue else { return nil }; self.init(rawValue: wireValue) }
    public var labelKo: String { self == .crossProvider ? "교차 프로바이더 확인" : "같은 프로바이더 확인" }
}

public enum DecisionTriangulationOutcome: String, CaseIterable, Codable, Sendable, Equatable, Hashable {
    case agree, split, abstain
    public init?(wireValue: String?) { guard let wireValue else { return nil }; self.init(rawValue: wireValue) }
    public var labelKo: String {
        switch self { case .agree: return "합의"; case .split: return "갈림"; case .abstain: return "교차 확인 실패" }
    }
    public var isAgreement: Bool { self == .agree }
}

public struct DecisionTriangulationVote: Codable, Sendable, Equatable, Hashable {
    public let source, optionId, reason: String
    public let evidenceRefs: [String]
    public init(source: String, optionId: String, reason: String = "", evidenceRefs: [String] = []) {
        self.source = source; self.optionId = optionId; self.reason = reason; self.evidenceRefs = evidenceRefs
    }
    public var sourceLabelKo: String {
        if source == "proposer" { return "제안자" }
        if source == "paraphrase" { return "재질문 확인" }
        if source.hasPrefix("provider:") {
            let p = DecisionEvidenceValidator.cleanText(String(source.dropFirst("provider:".count)), preserveNewlines: false)
            return p.isEmpty ? "다른 프로바이더" : "\(p) 확인"
        }
        let cleaned = DecisionEvidenceValidator.cleanText(source, preserveNewlines: false)
        return cleaned.isEmpty ? DecisionCardCopy.triangulationSectionLabel : cleaned
    }
}

public struct DecisionTriangulationEvidenceCheck: Codable, Sendable, Equatable, Hashable {
    public let verified, failed: [String]
    public init(verified: [String] = [], failed: [String] = []) { self.verified = verified; self.failed = failed }
}

public struct DecisionCardTriangulation: Codable, Sendable, Equatable, Hashable {
    public let mode: DecisionTriangulationMode?
    public let independence: DecisionTriangulationIndependence?
    public let votes: [DecisionTriangulationVote]
    public let outcome: DecisionTriangulationOutcome
    public let evidenceCheck: DecisionTriangulationEvidenceCheck

    public init(
        mode: DecisionTriangulationMode? = nil, independence: DecisionTriangulationIndependence? = nil,
        votes: [DecisionTriangulationVote] = [], outcome: DecisionTriangulationOutcome,
        evidenceCheck: DecisionTriangulationEvidenceCheck = DecisionTriangulationEvidenceCheck()
    ) {
        self.mode = mode; self.independence = independence; self.votes = votes
        self.outcome = outcome; self.evidenceCheck = evidenceCheck
    }

    public var isAgreement: Bool { outcome.isAgreement }
    public var splitHighlightedOptionIds: Set<String> {
        guard outcome == .split else { return [] }
        return Set(votes.map { DecisionEvidenceValidator.cleanText($0.optionId, preserveNewlines: false) }.filter { !$0.isEmpty })
    }
    public static func displayEvidenceRef(_ raw: String) -> String {
        let ref = DecisionEvidenceValidator.cleanText(raw, preserveNewlines: false)
        if ref == "conv:purged" { return DecisionCardCopy.purgedQuoteRefLabel }
        return ref.hasPrefix("conv:") ? DecisionCardCopy.conversationRefLabel : ref
    }

    public var splitDifferingEvidenceRefs: [String] {
        guard outcome == .split, votes.count >= 2 else { return [] }
        let sets = votes.map { Set($0.evidenceRefs.map(Self.displayEvidenceRef).filter { !$0.isEmpty }) }
        var seen: Set<String> = []
        var differing: [String] = []
        for vote in votes {
            for raw in vote.evidenceRefs {
                let ref = Self.displayEvidenceRef(raw)
                if !ref.isEmpty, seen.insert(ref).inserted, !sets.allSatisfy({ $0.contains(ref) }) { differing.append(ref) }
            }
        }
        return differing
    }
}

public struct DecisionCardEvidence: Codable, Sendable, Equatable, Hashable {
    public let recommendation: DecisionRecommendation?
    public let unverified: [DecisionUnverifiedItem]
    public let unverifiedOverflow: Int
    public let groundingSkipped: Int
    public let triangulation: DecisionCardTriangulation?

    public init(
        recommendation: DecisionRecommendation? = nil, unverified: [DecisionUnverifiedItem] = [],
        unverifiedOverflow: Int = 0, triangulation: DecisionCardTriangulation? = nil, groundingSkipped: Int = 0
    ) {
        self.recommendation = recommendation; self.unverified = unverified
        self.unverifiedOverflow = max(0, unverifiedOverflow); self.triangulation = triangulation
        self.groundingSkipped = max(0, groundingSkipped)
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        self.init(
            recommendation: try c.decodeIfPresent(DecisionRecommendation.self, forKey: .recommendation),
            unverified: try c.decode([DecisionUnverifiedItem].self, forKey: .unverified),
            unverifiedOverflow: try c.decode(Int.self, forKey: .unverifiedOverflow),
            triangulation: try c.decodeIfPresent(DecisionCardTriangulation.self, forKey: .triangulation),
            groundingSkipped: try c.decodeIfPresent(Int.self, forKey: .groundingSkipped) ?? 0
        )
    }

    public var isEmpty: Bool {
        recommendation == nil && unverified.isEmpty && unverifiedOverflow == 0 && groundingSkipped == 0 && triangulation == nil
    }
}

public enum RoomCardEvidenceState: String, Codable, Sendable, Equatable, Hashable {
    case legacy, missingEvidence = "missing_evidence", present
}

public enum DecisionCardCopy {
    public static let evidenceNotice = "에이전트 제시 근거 · 호스트는 형식과 원본 존재만 확인"
    public static let missingEvidenceNotice = "근거 미제시"
    public static let impactLabel = "영향 범위"
    public static let prosLabel = "장점"
    public static let consLabel = "단점"
    public static let recommendationBadge = "추천"
    public static let unverifiedHeader = "[미확인]"
    public static let triangulationSectionLabel = "교차 확인"
    public static let splitHighlightLabel = "의견 갈림"
    public static let invalidEvidenceCodeNote = "(근거 형식 오류)"
    public static let optionMismatchCodeNote = "(추천 대상 옵션 없음)"
    public static let evidenceRejectedCodeNote = "(근거 구조 오류로 전체 제외)"
    public static let fileNotFoundCodeNote = "(파일 없음)"
    public static let lineOutOfRangeCodeNote = "(줄 범위 밖)"
    public static let quoteNotFoundCodeNote = "(대화에 없음)"
    public static let conversationRefLabel = "대화 인용"
    public static let purgedQuoteRefLabel = "삭제된 인용"

    public static func verifiedEvidenceCountLabel(_ count: Int) -> String { "근거 확인 \(count)건" }
    public static func failedEvidenceCountLabel(_ count: Int) -> String { "확인 실패 \(count)건" }
    public static func overflowLabel(_ count: Int) -> String { "외 \(count)건" }
    public static func groundingSkippedLabel(_ count: Int) -> String { "검사 생략 \(count)건" }

    public static var allStaticLabels: [String] {
        [
            evidenceNotice, missingEvidenceNotice, impactLabel, prosLabel, consLabel,
            recommendationBadge, unverifiedHeader, triangulationSectionLabel, splitHighlightLabel,
            invalidEvidenceCodeNote, optionMismatchCodeNote, evidenceRejectedCodeNote,
            fileNotFoundCodeNote, lineOutOfRangeCodeNote, quoteNotFoundCodeNote,
            conversationRefLabel, purgedQuoteRefLabel,
            verifiedEvidenceCountLabel(1), failedEvidenceCountLabel(1), overflowLabel(1)
        ] + DecisionEvidenceKind.allCases.map(\.chipLabelKo)
          + DecisionTriangulationOutcome.allCases.map(\.labelKo)
          + DecisionTriangulationIndependence.allCases.map(\.labelKo)
    }
}

public enum DecisionEvidenceValidator {
    public static let maxUnverifiedItems = 24
    public static let maxEvidenceLine = 1_000_000
    public static let maxEvidencePathChars = 256
    public static let maxEvidenceUrlChars = 2048
    public static let outputDisplayLines = 6
    private static let forbiddenTitlePhrases = ["nara 검증 요약", "agentflow 검증 요약", "actiondescriptor"]

    public static func isBidiOrInvisibleControl(_ scalar: Unicode.Scalar) -> Bool {
        switch scalar.value {
        case 0x061C, 0x200B...0x200F, 0x2028...0x202E, 0x2060, 0x2066...0x2069, 0xFEFF, 0xE0000...0xE007F: return true
        default: return false
        }
    }

    public static func hasDisallowedControlOrHiddenChar(_ raw: String) -> Bool {
        raw.unicodeScalars.contains { $0.properties.generalCategory == .control || isBidiOrInvisibleControl($0) }
    }

    public static func cleanText(_ value: String, preserveNewlines: Bool) -> String {
        var result = String.UnicodeScalarView()
        for scalar in value.unicodeScalars where !isBidiOrInvisibleControl(scalar) {
            if scalar.properties.generalCategory == .control {
                if preserveNewlines && (scalar == "\n" || scalar == "\t") { result.append(scalar) }
                continue
            }
            result.append(scalar)
        }
        return String(result).trimmingCharacters(in: .whitespacesAndNewlines)
    }

    public static func containsForbiddenTitlePhrase(_ text: String) -> Bool {
        let lower = text.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        return forbiddenTitlePhrases.contains { lower.contains($0) }
    }

    public static func validateFileLinePath(_ raw: String) -> String? {
        guard !hasDisallowedControlOrHiddenChar(raw) else { return nil }
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty, trimmed.count <= maxEvidencePathChars,
              !trimmed.hasPrefix("/"), !trimmed.hasPrefix("~"), !trimmed.hasPrefix("\\"),
              !trimmed.contains("://") else { return nil }
        let bytes = Array(trimmed.utf8)
        if bytes.count >= 2 && ((65...90).contains(bytes[0]) || (97...122).contains(bytes[0])) && bytes[1] == 58 { return nil }
        if trimmed.split(whereSeparator: { $0 == "/" || $0 == "\\" }).contains("..") { return nil }
        return trimmed
    }

    public static func safeWebURL(_ raw: String) -> URL? {
        guard !hasDisallowedControlOrHiddenChar(raw) else { return nil }
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty, trimmed.utf8.count <= maxEvidenceUrlChars,
              let components = URLComponents(string: trimmed), let url = components.url,
              url.absoluteString.utf8.count <= maxEvidenceUrlChars else { return nil }
        let scheme = components.scheme?.lowercased() ?? ""
        guard (scheme == "http" || scheme == "https"), trimmed.lowercased().hasPrefix("\(scheme)://"),
              components.user == nil, components.password == nil else { return nil }
        let afterScheme = trimmed.dropFirst(scheme.count + 3)
        let authorityEnd = afterScheme.firstIndex(where: { $0 == "/" || $0 == "?" || $0 == "#" }) ?? afterScheme.endIndex
        guard !afterScheme[..<authorityEnd].contains("@"),
              let encodedHost = components.percentEncodedHost, !encodedHost.isEmpty, !encodedHost.contains("%"),
              let rawHost = components.host, !rawHost.isEmpty, !hasDisallowedControlOrHiddenChar(rawHost) else { return nil }
        let host = (rawHost.hasPrefix("[") && rawHost.hasSuffix("]")) ? String(rawHost.dropFirst().dropLast()) : rawHost
        if host.contains(":") {
            guard let segments = parseIPv6Segments(host), !isForbiddenIPv6(segments) else { return nil }
            return url
        }
        let normalizedHost = host.hasSuffix(".") ? String(host.dropLast()) : host
        guard !normalizedHost.isEmpty else { return nil }
        let isAsciiDns = normalizedHost.unicodeScalars.allSatisfy { scalar in
            let v = scalar.value
            return (v >= 0x61 && v <= 0x7A) || (v >= 0x41 && v <= 0x5A)
                || (v >= 0x30 && v <= 0x39) || v == 0x2D || v == 0x2E
        }
        guard isAsciiDns, normalizedHost.split(separator: ".", omittingEmptySubsequences: false).allSatisfy({ !$0.isEmpty }) else { return nil }
        let domain = normalizedHost.lowercased()
        if let ipv4 = parseFlexibleIPv4(domain) { return isForbiddenIPv4(ipv4) ? nil : url }
        if domain == "localhost" || [".localhost", ".local", ".internal", ".ts.net"].contains(where: { domain.hasSuffix($0) }) { return nil }
        return url
    }

    public static func isValidStoredEvidenceItem(_ item: DecisionEvidenceItem) -> Bool {
        switch DecisionEvidenceKind(wireValue: item.kind) {
        case .fileLine:
            guard let path = item.path, validateFileLinePath(path) != nil,
                  let line = item.line, (1...maxEvidenceLine).contains(line) else { return false }
            if let lineEnd = item.lineEnd, (lineEnd < line || lineEnd > maxEvidenceLine) { return false }
            return true
        case .commandOutput:
            return !cleanText(item.command ?? "", preserveNewlines: false).isEmpty
                && !cleanText(item.output ?? "", preserveNewlines: true).isEmpty
        case .measuredValue:
            return !cleanText(item.metric ?? "", preserveNewlines: false).isEmpty
                && !cleanText(item.value ?? "", preserveNewlines: false).isEmpty
        case .link: return item.url.flatMap(safeWebURL) != nil
        case .conversationRef: return !DecisionEvidenceItem.cleanedConversationQuote(item.quote ?? "").isEmpty
        case nil: return !cleanText(item.kind, preserveNewlines: false).isEmpty
        }
    }

    public static func normalizeStoredDecision(
        optionEntries: [(id: String, claims: DecisionOptionClaims)],
        blockClaims: DecisionOptionClaims,
        rawEvidence: DecisionCardEvidence
    ) -> (options: [(id: String, claims: DecisionOptionClaims)], blockClaims: DecisionOptionClaims, evidence: DecisionCardEvidence) {
        let validIds = Set(optionEntries.map { $0.id.trimmingCharacters(in: .whitespacesAndNewlines) }.filter { !$0.isEmpty })
        var moved: [DecisionUnverifiedItem] = []
        let outOptions = optionEntries.map { entry -> (id: String, claims: DecisionOptionClaims) in
            let trimmedId = entry.id.trimmingCharacters(in: .whitespacesAndNewlines)
            let optId = trimmedId.isEmpty ? nil : trimmedId
            return (trimmedId, DecisionOptionClaims(
                impact: filterClaims(entry.claims.impact, optionId: optId, field: "impact", moved: &moved),
                pros: filterClaims(entry.claims.pros, optionId: optId, field: "pros", moved: &moved),
                cons: filterClaims(entry.claims.cons, optionId: optId, field: "cons", moved: &moved)
            ))
        }
        let outBlock = DecisionOptionClaims(
            impact: filterClaims(blockClaims.impact, optionId: nil, field: "impact", moved: &moved),
            pros: filterClaims(blockClaims.pros, optionId: nil, field: "pros", moved: &moved),
            cons: filterClaims(blockClaims.cons, optionId: nil, field: "cons", moved: &moved)
        )
        var recommendation: DecisionRecommendation?
        if let rec = rawEvidence.recommendation {
            let reason = cleanText(rec.reason, preserveNewlines: false)
            let optionId = rec.optionId.trimmingCharacters(in: .whitespacesAndNewlines)
            let validEv = rec.evidence.filter(isValidStoredEvidenceItem)
            if reason.isEmpty || containsForbiddenTitlePhrase(reason) {
                recommendation = nil
            } else if optionId.isEmpty || !validIds.contains(optionId) {
                moved.append(DecisionUnverifiedItem(text: reason, optionId: nil, field: "recommendation", origin: "host", code: "option_mismatch"))
            } else if validEv.isEmpty {
                moved.append(DecisionUnverifiedItem(text: reason, optionId: optionId, field: "recommendation", origin: "host", code: "no_evidence"))
            } else {
                recommendation = DecisionRecommendation(optionId: optionId, reason: reason, evidence: validEv)
            }
        }
        var unverified = rawEvidence.unverified.compactMap { item -> DecisionUnverifiedItem? in
            let text = cleanText(item.text, preserveNewlines: false)
            guard !text.isEmpty, !containsForbiddenTitlePhrase(text) else { return nil }
            let origin = item.origin.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty ? "agent" : item.origin
            return DecisionUnverifiedItem(text: text, optionId: item.optionId, field: item.field, origin: origin, code: item.code)
        } + moved
        var overflow = rawEvidence.unverifiedOverflow
        if unverified.count > maxUnverifiedItems {
            let (sum, didOverflow) = overflow.addingReportingOverflow(unverified.count - maxUnverifiedItems)
            overflow = didOverflow ? Int.max : sum
            unverified = Array(unverified.prefix(maxUnverifiedItems))
        }
        return (outOptions, outBlock, DecisionCardEvidence(
            recommendation: recommendation, unverified: unverified,
            unverifiedOverflow: overflow, triangulation: rawEvidence.triangulation.flatMap(sanitizeTriangulation),
            groundingSkipped: rawEvidence.groundingSkipped
        ))
    }

    private static func sanitizeTriangulation(_ raw: DecisionCardTriangulation) -> DecisionCardTriangulation? {
        if raw.mode == .off { return nil }
        let sanitizedVotes = raw.votes.compactMap { vote -> DecisionTriangulationVote? in
            let src: String
            if vote.source == "proposer" || vote.source == "paraphrase" {
                src = vote.source
            } else if vote.source.hasPrefix("provider:") {
                let suffix = cleanText(String(vote.source.dropFirst("provider:".count)), preserveNewlines: false)
                src = suffix.isEmpty ? "" : "provider:\(suffix)"
            } else {
                let cleaned = cleanText(vote.source, preserveNewlines: false)
                src = (cleaned == "proposer" || cleaned == "paraphrase" || cleaned.hasPrefix("provider:")) ? "" : cleaned
            }
            let optId = cleanText(vote.optionId, preserveNewlines: false)
            let reason = cleanText(vote.reason, preserveNewlines: false)
            let refs = vote.evidenceRefs.map { cleanText($0, preserveNewlines: false) }.filter { !$0.isEmpty }
            if src.isEmpty && optId.isEmpty && reason.isEmpty && refs.isEmpty { return nil }
            return DecisionTriangulationVote(source: src, optionId: optId, reason: reason, evidenceRefs: refs)
        }
        let check = DecisionTriangulationEvidenceCheck(
            verified: raw.evidenceCheck.verified.map { cleanText($0, preserveNewlines: false) }.filter { !$0.isEmpty },
            failed: raw.evidenceCheck.failed.map { cleanText($0, preserveNewlines: false) }.filter { !$0.isEmpty }
        )
        return DecisionCardTriangulation(
            mode: raw.mode, independence: raw.independence, votes: sanitizedVotes,
            outcome: raw.outcome, evidenceCheck: check
        )
    }

    private static func filterClaims(
        _ claims: [DecisionEvidenceClaim], optionId: String?, field: String, moved: inout [DecisionUnverifiedItem]
    ) -> [DecisionEvidenceClaim] {
        var kept: [DecisionEvidenceClaim] = []
        for claim in claims {
            let text = cleanText(claim.text, preserveNewlines: false)
            guard !text.isEmpty, !containsForbiddenTitlePhrase(text) else { continue }
            let validEv = claim.evidence.filter(isValidStoredEvidenceItem)
            if validEv.isEmpty {
                moved.append(DecisionUnverifiedItem(text: text, optionId: optionId, field: field, origin: "host", code: claim.evidence.isEmpty ? "no_evidence" : "invalid_evidence"))
            } else {
                kept.append(DecisionEvidenceClaim(text: text, evidence: validEv))
            }
        }
        return kept
    }

    private static func parseFlexibleIPv4(_ host: String) -> (UInt8, UInt8, UInt8, UInt8)? {
        var addr = in_addr()
        guard host.withCString({ inet_aton($0, &addr) }) == 1 else { return nil }
        let val = UInt32(bigEndian: addr.s_addr)
        return (UInt8((val >> 24) & 0xFF), UInt8((val >> 16) & 0xFF), UInt8((val >> 8) & 0xFF), UInt8(val & 0xFF))
    }

    private static func isForbiddenIPv4(_ ip: (UInt8, UInt8, UInt8, UInt8)) -> Bool {
        let (a, b, c, _) = ip
        return a == 0 || a == 10 || a == 127 || a >= 224 || (a == 100 && (b & 0xC0) == 64)
            || (a == 169 && b == 254) || (a == 172 && (16...31).contains(b))
            || (a == 192 && b == 0 && (c == 0 || c == 2)) || (a == 192 && b == 168)
            || (a == 198 && (b == 18 || b == 19)) || (a == 198 && b == 51 && c == 100) || (a == 203 && b == 0 && c == 113)
    }

    private static func parseIPv6Segments(_ host: String) -> [UInt16]? {
        var addr = in6_addr()
        guard host.withCString({ inet_pton(AF_INET6, $0, &addr) }) == 1 else { return nil }
        return withUnsafeBytes(of: &addr) { raw in
            (0..<8).map { (UInt16(raw[$0 * 2]) << 8) | UInt16(raw[$0 * 2 + 1]) }
        }
    }

    private static func isForbiddenIPv6(_ segs: [UInt16]) -> Bool {
        guard segs.count == 8 else { return true }
        let zero5 = segs[0] == 0 && segs[1] == 0 && segs[2] == 0 && segs[3] == 0 && segs[4] == 0
        if zero5 && segs[5] == 0xFFFF {
            return isForbiddenIPv4((UInt8(segs[6] >> 8), UInt8(segs[6] & 0xFF), UInt8(segs[7] >> 8), UInt8(segs[7] & 0xFF)))
        }
        return (zero5 && segs[5] == 0)
            || (segs[0] == 0x0064 && segs[1] == 0xFF9B && ((segs[2] == 0 && segs[3] == 0 && segs[4] == 0 && segs[5] == 0) || segs[2] == 0x0001))
            || segs[0] == 0x2002 || (segs[0] == 0x2001 && (segs[1] == 0x0000 || segs[1] == 0x0DB8))
            || (segs[0] & 0xFF00) == 0xFF00 || (segs[0] & 0xFE00) == 0xFC00
            || (segs[0] & 0xFFC0) == 0xFE80 || (segs[0] & 0xFFC0) == 0xFEC0
    }
}

public struct DecisionCardPresentation: Sendable, Equatable, Hashable {
    public struct RecommendationDisplay: Sendable, Equatable, Hashable {
        public let optionId, optionLabel, reason: String
        public let evidence: [DecisionEvidenceItem]
    }
    public struct TriangulationVoteDisplay: Sendable, Equatable, Hashable {
        public let sourceLabel, optionId, optionLabel, reason: String
    }
    public struct TriangulationDisplay: Sendable, Equatable, Hashable {
        public let outcome: DecisionTriangulationOutcome
        public let outcomeLabel: String
        public let independenceLabel: String?
        public let isAgreement: Bool
        public let votes: [TriangulationVoteDisplay]
        public let splitHighlightedOptionIds: Set<String>
        public let splitDifferingEvidenceRefs: [String]
        public let verifiedCount, failedCount: Int

        public init(triangulation: DecisionCardTriangulation, optionLabelsById: [String: String]) {
            self.outcome = triangulation.outcome; self.outcomeLabel = triangulation.outcome.labelKo
            self.independenceLabel = triangulation.independence?.labelKo; self.isAgreement = triangulation.isAgreement
            self.votes = triangulation.votes.map { v in
                let id = DecisionEvidenceValidator.cleanText(v.optionId, preserveNewlines: false)
                return TriangulationVoteDisplay(sourceLabel: v.sourceLabelKo, optionId: id, optionLabel: optionLabelsById[id] ?? id, reason: DecisionEvidenceValidator.cleanText(v.reason, preserveNewlines: false))
            }
            self.splitHighlightedOptionIds = triangulation.splitHighlightedOptionIds
            self.splitDifferingEvidenceRefs = triangulation.splitDifferingEvidenceRefs
            self.verifiedCount = triangulation.evidenceCheck.verified.count
            self.failedCount = triangulation.evidenceCheck.failed.count
        }
    }
    public struct UnverifiedDisplay: Sendable, Equatable, Hashable {
        public let text: String
        public let contextChip, codeNote: String?

        public init(item: DecisionUnverifiedItem, optionLabelsById: [String: String]) {
            self.text = item.text
            let optLabel: String? = item.optionId.flatMap { id -> String? in
                let t = DecisionEvidenceValidator.cleanText(id, preserveNewlines: false)
                return t.isEmpty ? nil : (optionLabelsById[t] ?? t)
            }
            let parts = [optLabel, item.fieldLabelKo].compactMap { $0?.isEmpty == false ? $0 : nil }
            self.contextChip = parts.isEmpty ? nil : parts.joined(separator: " · ")
            self.codeNote = item.codeNoteKo
        }
    }

    public static let empty = DecisionCardPresentation(
        optionLabelsById: [:], optionClaimsById: [:], blockClaims: nil,
        evidence: DecisionCardEvidence(), showsMissingEvidenceNotice: false
    )

    public let showsMissingEvidenceNotice: Bool
    public let evidenceNotice, unverifiedOverflowText, groundingSkippedText: String?
    public let recommendation: RecommendationDisplay?
    public let triangulation: TriangulationDisplay?
    public let blockClaims: DecisionOptionClaims?
    public let optionClaimsById: [String: DecisionOptionClaims]
    public let unverifiedItems: [UnverifiedDisplay]

    public init(block: GenUiBlock) {
        self.init(
            optionLabelsById: Dictionary(block.options.map { ($0.id, $0.title) }, uniquingKeysWith: { first, _ in first }),
            optionClaimsById: Dictionary(block.options.compactMap { $0.claims.isEmpty ? nil : ($0.id, $0.claims) }, uniquingKeysWith: { first, _ in first }),
            blockClaims: block.blockClaims.isEmpty ? nil : block.blockClaims,
            evidence: block.decisionEvidence, showsMissingEvidenceNotice: false
        )
    }

    public init(roomCard: RoomOwnerCard) {
        self.init(
            optionLabelsById: Dictionary(roomCard.options.map { ($0.optionId, $0.actionKind.labelKo) }, uniquingKeysWith: { first, _ in first }),
            optionClaimsById: Dictionary(roomCard.options.compactMap { $0.claims.isEmpty ? nil : ($0.optionId, $0.claims) }, uniquingKeysWith: { first, _ in first }),
            blockClaims: nil, evidence: roomCard.decisionEvidence,
            showsMissingEvidenceNotice: roomCard.evidenceState == .missingEvidence
        )
    }

    private init(
        optionLabelsById: [String: String], optionClaimsById: [String: DecisionOptionClaims],
        blockClaims: DecisionOptionClaims?, evidence: DecisionCardEvidence, showsMissingEvidenceNotice: Bool
    ) {
        self.showsMissingEvidenceNotice = showsMissingEvidenceNotice
        self.recommendation = evidence.recommendation.map {
            let cleanOptId = DecisionEvidenceValidator.cleanText($0.optionId, preserveNewlines: false)
            return RecommendationDisplay(optionId: cleanOptId, optionLabel: optionLabelsById[cleanOptId] ?? cleanOptId, reason: $0.reason, evidence: $0.evidence)
        }
        self.triangulation = evidence.triangulation.flatMap {
            $0.mode == .off ? nil : TriangulationDisplay(triangulation: $0, optionLabelsById: optionLabelsById)
        }
        self.blockClaims = blockClaims; self.optionClaimsById = optionClaimsById
        self.unverifiedItems = evidence.unverified.map { UnverifiedDisplay(item: $0, optionLabelsById: optionLabelsById) }
        self.unverifiedOverflowText = evidence.unverifiedOverflow > 0 ? DecisionCardCopy.overflowLabel(evidence.unverifiedOverflow) : nil
        self.groundingSkippedText = evidence.groundingSkipped > 0 ? DecisionCardCopy.groundingSkippedLabel(evidence.groundingSkipped) : nil
        self.evidenceNotice = (self.recommendation != nil || blockClaims != nil || !optionClaimsById.isEmpty) ? DecisionCardCopy.evidenceNotice : nil
    }

    public var isEmpty: Bool {
        !showsMissingEvidenceNotice && evidenceNotice == nil && recommendation == nil && triangulation == nil
            && blockClaims == nil && optionClaimsById.isEmpty && unverifiedItems.isEmpty && unverifiedOverflowText == nil && groundingSkippedText == nil
    }

    public var allVisibleTexts: [String] {
        var texts: [String] = []
        if showsMissingEvidenceNotice { texts.append(DecisionCardCopy.missingEvidenceNotice) }
        if let evidenceNotice { texts.append(evidenceNotice) }
        if let rec = recommendation {
            texts += [DecisionCardCopy.recommendationBadge, rec.optionLabel, rec.reason]
            appendEvidence(rec.evidence, to: &texts)
        }
        if let tri = triangulation {
            texts.append(tri.outcomeLabel)
            if let ind = tri.independenceLabel { texts.append(ind) }
            if tri.verifiedCount > 0 { texts.append(DecisionCardCopy.verifiedEvidenceCountLabel(tri.verifiedCount)) }
            if tri.failedCount > 0 { texts.append(DecisionCardCopy.failedEvidenceCountLabel(tri.failedCount)) }
            if tri.outcome == .split {
                texts.append(DecisionCardCopy.splitHighlightLabel)
                for vote in tri.votes { texts += [vote.sourceLabel, vote.optionLabel, vote.reason].filter { !$0.isEmpty } }
                texts.append(contentsOf: tri.splitDifferingEvidenceRefs)
            }
        }
        if let blockClaims { appendClaims(blockClaims, to: &texts) }
        for key in optionClaimsById.keys.sorted() { if let c = optionClaimsById[key] { appendClaims(c, to: &texts) } }
        if !unverifiedItems.isEmpty || unverifiedOverflowText != nil {
            texts.append(DecisionCardCopy.unverifiedHeader)
        }
        if let skipped = groundingSkippedText { texts.append(skipped) }
        if !unverifiedItems.isEmpty || unverifiedOverflowText != nil {
            for item in unverifiedItems { texts += [item.contextChip, item.text, item.codeNote].compactMap { $0 } }
            if let overflow = unverifiedOverflowText { texts.append(overflow) }
        }
        return texts
    }

    private func appendClaims(_ claims: DecisionOptionClaims, to texts: inout [String]) {
        for (label, list) in [(DecisionCardCopy.impactLabel, claims.impact), (DecisionCardCopy.prosLabel, claims.pros), (DecisionCardCopy.consLabel, claims.cons)] where !list.isEmpty {
            texts.append(label)
            for claim in list { texts.append(claim.text); appendEvidence(claim.evidence, to: &texts) }
        }
    }

    private func appendEvidence(_ items: [DecisionEvidenceItem], to texts: inout [String]) {
        for item in items {
            texts.append(item.chipLabelKo)
            let primary = item.formattedPrimaryText
            if !primary.isEmpty { texts.append(primary) }
            if let secondary = item.formattedSecondaryText { texts.append(secondary) }
        }
    }
}
