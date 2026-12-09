import AgentFlowDomain
import SwiftUI

public struct DecisionRecommendationBadge: View {
    @Environment(\.colorScheme) private var colorScheme
    public init() {}
    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        Text(DecisionCardCopy.recommendationBadge)
            .font(AgentFlowFont.xxs.weight(.semibold))
            .foregroundStyle(palette.fg)
            .lineLimit(1).fixedSize()
            .padding(.horizontal, AgentFlowSpace.u2).padding(.vertical, AgentFlowSpace.u1)
            .background(Capsule(style: .continuous).fill(palette.ember.opacity(0.16)))
            .overlay(Capsule(style: .continuous).strokeBorder(palette.ember.opacity(0.36)))
    }
}

public struct DecisionSplitBadge: View {
    public init() {}
    public var body: some View { StatusPill(text: DecisionCardCopy.splitHighlightLabel, tone: .needs) }
}

public struct DecisionDashedPill: View {
    @Environment(\.colorScheme) private var colorScheme
    private let glyph, text: String
    public init(glyph: String, text: String) { self.glyph = glyph; self.text = text }
    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        HStack(spacing: AgentFlowSpace.u1) {
            Text(glyph).font(AgentFlowFont.monoXxs).foregroundStyle(palette.fg3)
            Text(text).font(AgentFlowFont.xxs.weight(.semibold)).foregroundStyle(palette.fg2).lineLimit(1).fixedSize()
        }
        .padding(.horizontal, AgentFlowSpace.u2).padding(.vertical, AgentFlowSpace.u1)
        .overlay(Capsule(style: .continuous).strokeBorder(palette.line2, style: StrokeStyle(dash: [AgentFlowSpace.u1, AgentFlowSpace.u1])))
    }
}

public struct DecisionCardHeaderSectionsView: View {
    @Environment(\.colorScheme) private var colorScheme
    private let presentation: DecisionCardPresentation
    public init(presentation: DecisionCardPresentation) { self.presentation = presentation }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        if presentation.showsMissingEvidenceNotice || presentation.evidenceNotice != nil
            || presentation.recommendation != nil || presentation.triangulation != nil {
            VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                if presentation.showsMissingEvidenceNotice {
                    Text(DecisionCardCopy.missingEvidenceNotice)
                        .font(AgentFlowFont.xxs).foregroundStyle(palette.fg3)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .padding(.horizontal, AgentFlowSpace.u2).padding(.vertical, AgentFlowSpace.u1)
                        .background(RoundedRectangle(cornerRadius: AgentFlowRadius.sm, style: .continuous).fill(palette.s2))
                        .overlay(RoundedRectangle(cornerRadius: AgentFlowRadius.sm, style: .continuous).strokeBorder(palette.line))
                }
                if let notice = presentation.evidenceNotice {
                    Text(notice).font(AgentFlowFont.xxxs).foregroundStyle(palette.fg3)
                        .fixedSize(horizontal: false, vertical: true).frame(maxWidth: .infinity, alignment: .leading)
                }
                if let rec = presentation.recommendation {
                    VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                        AgentFlowWrapLayout(spacing: AgentFlowSpace.u1) {
                            DecisionRecommendationBadge()
                            Text(rec.optionLabel).font(AgentFlowFont.ui.weight(.semibold)).foregroundStyle(palette.fg)
                                .fixedSize(horizontal: false, vertical: true)
                        }
                        Text(rec.reason).font(AgentFlowFont.ui).foregroundStyle(palette.fg)
                            .fixedSize(horizontal: false, vertical: true).frame(maxWidth: .infinity, alignment: .leading)
                        DecisionEvidenceListView(items: rec.evidence)
                    }
                    .padding(AgentFlowSpace.u2).frame(maxWidth: .infinity, alignment: .leading)
                    .background(RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous).fill(palette.ember.opacity(0.12)))
                    .overlay(RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous).strokeBorder(palette.ember.opacity(0.32)))
                }
                if let tri = presentation.triangulation {
                    triangulationSection(tri, palette: palette)
                }
            }
        }
    }

    private func triangulationSection(_ tri: DecisionCardPresentation.TriangulationDisplay, palette: AgentFlowPalette) -> some View {
        VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
            AgentFlowWrapLayout(spacing: AgentFlowSpace.u1) {
                switch tri.outcome {
                case .agree: StatusPill(text: tri.outcomeLabel, tone: .human)
                case .split: StatusPill(text: tri.outcomeLabel, tone: .needs)
                case .abstain: DecisionDashedPill(glyph: "!", text: tri.outcomeLabel)
                }
                if let ind = tri.independenceLabel { KindTag(ind) }
                if tri.verifiedCount > 0 { KindTag(DecisionCardCopy.verifiedEvidenceCountLabel(tri.verifiedCount)) }
                if tri.failedCount > 0 { KindTag(DecisionCardCopy.failedEvidenceCountLabel(tri.failedCount)) }
            }
            if tri.outcome == .split && !tri.votes.isEmpty {
                VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
                    ForEach(Array(tri.votes.enumerated()), id: \.offset) { _, vote in
                        VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
                            AgentFlowWrapLayout(spacing: AgentFlowSpace.u1) {
                                KindTag(vote.sourceLabel)
                                if !vote.optionLabel.isEmpty { Text(vote.optionLabel).font(AgentFlowFont.xxs.weight(.semibold)).foregroundStyle(palette.fg) }
                            }
                            if !vote.reason.isEmpty {
                                Text(vote.reason).font(AgentFlowFont.xxs).foregroundStyle(palette.fg2)
                                    .fixedSize(horizontal: false, vertical: true).frame(maxWidth: .infinity, alignment: .leading)
                            }
                        }
                        .padding(AgentFlowSpace.u2).frame(maxWidth: .infinity, alignment: .leading)
                        .background(RoundedRectangle(cornerRadius: AgentFlowRadius.sm, style: .continuous).fill(palette.s2))
                        .overlay(RoundedRectangle(cornerRadius: AgentFlowRadius.sm, style: .continuous).strokeBorder(palette.needs.opacity(0.32)))
                    }
                    if !tri.splitDifferingEvidenceRefs.isEmpty {
                        AgentFlowWrapLayout(spacing: AgentFlowSpace.u1) {
                            ForEach(tri.splitDifferingEvidenceRefs, id: \.self) { KindTag($0) }
                        }
                    }
                }
            }
        }
    }
}

public struct DecisionOptionClaimsView: View {
    @Environment(\.colorScheme) private var colorScheme
    private let claims: DecisionOptionClaims
    public init(claims: DecisionOptionClaims) { self.claims = claims }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        if !claims.isEmpty {
            VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                if !claims.impact.isEmpty { claimGroup(DecisionCardCopy.impactLabel, "◇", palette.fg3, claims.impact, palette) }
                if !claims.pros.isEmpty { claimGroup(DecisionCardCopy.prosLabel, "+", palette.diffAdd, claims.pros, palette) }
                if !claims.cons.isEmpty { claimGroup(DecisionCardCopy.consLabel, "−", palette.diffDel, claims.cons, palette) }
            }
            .padding(.top, AgentFlowSpace.u1).frame(maxWidth: .infinity, alignment: .leading)
        }
    }

    private func claimGroup(_ title: String, _ glyph: String, _ glyphColor: Color, _ items: [DecisionEvidenceClaim], _ palette: AgentFlowPalette) -> some View {
        VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
            Text(title).font(AgentFlowFont.xxs.weight(.semibold)).foregroundStyle(palette.fg3)
            ForEach(Array(items.enumerated()), id: \.offset) { _, claim in
                VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
                    HStack(alignment: .firstTextBaseline, spacing: AgentFlowSpace.u1) {
                        Text(glyph).font(AgentFlowFont.ui.weight(.semibold)).foregroundStyle(glyphColor)
                        Text(claim.text).font(AgentFlowFont.ui).foregroundStyle(palette.fg2)
                            .fixedSize(horizontal: false, vertical: true).frame(maxWidth: .infinity, alignment: .leading)
                    }
                    DecisionEvidenceListView(items: claim.evidence).padding(.leading, AgentFlowSpace.u3)
                }
            }
        }
    }
}

public struct DecisionEvidenceListView: View {
    @Environment(\.colorScheme) private var colorScheme
    private let items: [DecisionEvidenceItem]
    public init(items: [DecisionEvidenceItem]) { self.items = items }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        if !items.isEmpty {
            VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
                ForEach(Array(items.enumerated()), id: \.offset) { _, item in
                    let primary = item.formattedPrimaryText
                    VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
                        AgentFlowWrapLayout(spacing: AgentFlowSpace.u1) {
                            KindTag(item.chipLabelKo)
                            if let safeURL = item.safeExternalURL {
                                Link(destination: safeURL) {
                                    Text(primary).font(AgentFlowFont.monoSmall).foregroundStyle(palette.human)
                                        .underline().fixedSize(horizontal: false, vertical: true)
                                }
                            } else if !primary.isEmpty {
                                Text(primary).font(AgentFlowFont.monoSmall).foregroundStyle(palette.fg2)
                                    .fixedSize(horizontal: false, vertical: true)
                            }
                        }
                        if let secondary = item.formattedSecondaryText, !secondary.isEmpty {
                            Text(secondary).font(AgentFlowFont.xxs).foregroundStyle(palette.fg3)
                                .fixedSize(horizontal: false, vertical: true).frame(maxWidth: .infinity, alignment: .leading)
                        }
                    }
                    .padding(.horizontal, AgentFlowSpace.u2).padding(.vertical, AgentFlowSpace.u1)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .background(RoundedRectangle(cornerRadius: AgentFlowRadius.sm, style: .continuous).fill(palette.sunk))
                    .overlay(RoundedRectangle(cornerRadius: AgentFlowRadius.sm, style: .continuous).strokeBorder(palette.line))
                }
            }
        }
    }
}

public struct DecisionReadOnlyOptionEntry: Identifiable, Sendable, Equatable {
    public let id, label: String
    public let claims: DecisionOptionClaims
    public init(id: String, label: String, claims: DecisionOptionClaims) {
        self.id = id; self.label = label; self.claims = claims
    }
}

public struct DecisionReadOnlyOptionClaimsListView: View {
    @Environment(\.colorScheme) private var colorScheme
    private let entries: [DecisionReadOnlyOptionEntry]
    private let recommendedOptionId: String?
    private let splitOptionIds: Set<String>

    public init(entries: [DecisionReadOnlyOptionEntry], recommendedOptionId: String? = nil, splitOptionIds: Set<String> = []) {
        self.entries = entries; self.recommendedOptionId = recommendedOptionId; self.splitOptionIds = splitOptionIds
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        if !entries.isEmpty {
            VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                ForEach(entries) { entry in
                    VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
                        AgentFlowWrapLayout(spacing: AgentFlowSpace.u1) {
                            Text(entry.label).font(AgentFlowFont.xxs.weight(.semibold)).foregroundStyle(palette.fg)
                            if recommendedOptionId == entry.id { DecisionRecommendationBadge() }
                            if splitOptionIds.contains(entry.id) { DecisionSplitBadge() }
                        }
                        DecisionOptionClaimsView(claims: entry.claims)
                    }
                    .padding(AgentFlowSpace.u2).frame(maxWidth: .infinity, alignment: .leading)
                    .background(RoundedRectangle(cornerRadius: AgentFlowRadius.sm, style: .continuous).fill(palette.s2))
                    .overlay(RoundedRectangle(cornerRadius: AgentFlowRadius.sm, style: .continuous).strokeBorder(palette.line))
                }
            }
        }
    }
}

public struct DecisionUnverifiedSectionView: View {
    @Environment(\.colorScheme) private var colorScheme
    private let items: [DecisionCardPresentation.UnverifiedDisplay]
    private let overflowText: String?
    private let skippedText: String?
    public init(items: [DecisionCardPresentation.UnverifiedDisplay], overflowText: String? = nil, skippedText: String? = nil) {
        self.items = items; self.overflowText = overflowText; self.skippedText = skippedText
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        if !items.isEmpty || overflowText != nil || skippedText != nil {
            VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                Divider().overlay(palette.line)
                HStack(spacing: AgentFlowSpace.u2) {
                    if !items.isEmpty || overflowText != nil {
                        DecisionDashedPill(glyph: "?", text: DecisionCardCopy.unverifiedHeader)
                    }
                    if let skippedText { Text(skippedText).font(AgentFlowFont.xxs).foregroundStyle(palette.fg3) }
                }
                ForEach(Array(items.enumerated()), id: \.offset) { _, item in
                    VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
                        if let chip = item.contextChip { KindTag(chip) }
                        AgentFlowWrapLayout(spacing: AgentFlowSpace.u1) {
                            Text(item.text).font(AgentFlowFont.ui).foregroundStyle(palette.fg3).fixedSize(horizontal: false, vertical: true)
                            if let codeNote = item.codeNote {
                                Text(codeNote).font(AgentFlowFont.xxs).foregroundStyle(palette.fg4).fixedSize(horizontal: false, vertical: true)
                            }
                        }
                    }
                    .frame(maxWidth: .infinity, alignment: .leading)
                }
                if let overflowText { Text(overflowText).font(AgentFlowFont.xxs).foregroundStyle(palette.fg3) }
            }
            .padding(.top, AgentFlowSpace.u2).frame(maxWidth: .infinity, alignment: .leading)
        }
    }
}
