import SwiftUI

public struct NaraView<BodyContent: View>: View {
    @Environment(\.colorScheme) private var colorScheme
    private let title: String
    private let emptyMessage: String?
    private let onQuote: (() -> Void)?
    private let content: BodyContent

    public init(
        title: String,
        emptyMessage: String? = nil,
        onQuote: (() -> Void)? = nil,
        @ViewBuilder content: () -> BodyContent
    ) {
        self.title = title
        self.emptyMessage = emptyMessage
        self.onQuote = onQuote
        self.content = content()
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let shape = RoundedRectangle(cornerRadius: AgentFlowRadius.xl, style: .continuous)
        VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
            HStack(spacing: AgentFlowSpace.u2) {
                Text(verbatim: title)
                    .font(AgentFlowFont.title)
                    .foregroundStyle(palette.fg)
                    .lineLimit(1)
                Spacer(minLength: AgentFlowSpace.u1)
                if let onQuote {
                    Button(NaraCopy.quoteAction, action: onQuote)
                        .font(AgentFlowFont.xxs.weight(.semibold))
                        .foregroundStyle(palette.fg2)
                        .frame(minHeight: AgentFlowComponentSize.controlMd)
                        .buttonStyle(.plain)
                }
            }
            if let emptyMessage, !emptyMessage.isEmpty {
                Text(verbatim: emptyMessage)
                    .font(AgentFlowFont.body)
                    .foregroundStyle(palette.fg3)
                    .frame(maxWidth: .infinity, minHeight: AgentFlowComponentSize.controlLg, alignment: .leading)
            } else {
                content
            }
        }
        .padding(AgentFlowSpace.u4)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(shape.fill(palette.s1))
        .overlay(shape.strokeBorder(palette.line, lineWidth: AgentFlowBorder.hairline))
    }
}

public struct NaraSift<CardContent: View>: View {
    @Environment(\.colorScheme) private var colorScheme
    private let remainingCount: Int
    private let aiGuessReason: String?
    private let onAccept: () -> Void
    private let onReject: () -> Void
    private let onHold: (() -> Void)?
    private let content: CardContent

    public init(
        remainingCount: Int,
        aiGuessReason: String? = nil,
        onAccept: @escaping () -> Void,
        onReject: @escaping () -> Void,
        onHold: (() -> Void)? = nil,
        @ViewBuilder content: () -> CardContent
    ) {
        self.remainingCount = remainingCount
        self.aiGuessReason = aiGuessReason
        self.onAccept = onAccept
        self.onReject = onReject
        self.onHold = onHold
        self.content = content()
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let shape = RoundedRectangle(cornerRadius: AgentFlowRadius.xl, style: .continuous)
        VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
            HStack(spacing: AgentFlowSpace.u2) {
                Text("남은 수 \(remainingCount)")
                    .font(AgentFlowFont.xxs.weight(.semibold))
                    .foregroundStyle(palette.fg2)
                Spacer(minLength: AgentFlowSpace.u1)
                if let aiGuessReason, !aiGuessReason.isEmpty {
                    Text("추측")
                        .font(AgentFlowFont.xxxs)
                        .foregroundStyle(palette.fg2)
                        .padding(.horizontal, AgentFlowSpace.u2)
                        .padding(.vertical, AgentFlowSpace.u0_5)
                        .background(Capsule(style: .continuous).fill(palette.s2))
                }
            }
            content
            if let aiGuessReason, !aiGuessReason.isEmpty {
                Text(verbatim: aiGuessReason)
                    .font(AgentFlowFont.xxs)
                    .foregroundStyle(palette.fg3)
            }
            HStack(spacing: AgentFlowSpace.u2) {
                Button("빼기", action: onReject)
                    .buttonStyle(SurfaceSecondaryButtonStyle())
                if let onHold {
                    Button("보류", action: onHold)
                        .buttonStyle(SurfaceSecondaryButtonStyle())
                }
                Button("고르기", action: onAccept)
                    .buttonStyle(AchromaticPrimaryButtonStyle())
            }
        }
        .padding(AgentFlowSpace.u4)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(shape.fill(palette.s1))
        .overlay(shape.strokeBorder(palette.line, lineWidth: AgentFlowBorder.hairline))
    }
}

public struct NaraSent: View {
    @Environment(\.colorScheme) private var colorScheme
    private let recipient: String
    private let summary: String
    private let statusLabel: String
    private let timestamp: String
    private let actionTitle: String?
    private let onAction: (() -> Void)?

    public init(
        recipient: String,
        summary: String,
        statusLabel: String,
        timestamp: String,
        actionTitle: String? = nil,
        onAction: (() -> Void)? = nil
    ) {
        self.recipient = recipient
        self.summary = summary
        self.statusLabel = statusLabel
        self.timestamp = timestamp
        self.actionTitle = actionTitle
        self.onAction = onAction
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        HStack(spacing: AgentFlowSpace.u3) {
            VStack(alignment: .leading, spacing: AgentFlowSpace.u0_5) {
                Text(verbatim: recipient)
                    .font(AgentFlowFont.ui.weight(.semibold))
                    .foregroundStyle(palette.fg)
                    .lineLimit(1)
                Text(verbatim: summary)
                    .font(AgentFlowFont.xxs)
                    .foregroundStyle(palette.fg2)
                    .lineLimit(1)
                Text("\(statusLabel) · \(timestamp)")
                    .font(AgentFlowFont.xxxs)
                    .foregroundStyle(palette.fg3)
            }
            Spacer(minLength: AgentFlowSpace.u1)
            if let actionTitle, let onAction {
                Button(actionTitle, action: onAction)
                    .font(AgentFlowFont.xxs.weight(.semibold))
                    .foregroundStyle(palette.fg)
                    .padding(.horizontal, AgentFlowSpace.u3)
                    .frame(minHeight: AgentFlowComponentSize.controlMd)
                    .background(
                        RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous)
                            .fill(palette.s2)
                    )
                    .buttonStyle(.plain)
            }
        }
        .padding(.horizontal, AgentFlowSpace.u3)
        .padding(.vertical, AgentFlowSpace.u2)
        .frame(maxWidth: .infinity, minHeight: AgentFlowComponentSize.controlLg, alignment: .leading)
    }
}

public struct NaraHist: View {
    @Environment(\.colorScheme) private var colorScheme
    private let timestamp: String
    private let change: String
    private let author: String
    private let nonRevertibleReason: String?
    private let onRevert: (() -> Void)?

    public init(
        timestamp: String,
        change: String,
        author: String,
        nonRevertibleReason: String? = nil,
        onRevert: (() -> Void)? = nil
    ) {
        self.timestamp = timestamp
        self.change = change
        self.author = author
        self.nonRevertibleReason = nonRevertibleReason
        self.onRevert = onRevert
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        HStack(spacing: AgentFlowSpace.u3) {
            VStack(alignment: .leading, spacing: AgentFlowSpace.u0_5) {
                Text(verbatim: change)
                    .font(AgentFlowFont.ui)
                    .foregroundStyle(palette.fg)
                    .lineLimit(2)
                Text("\(timestamp) · \(author)")
                    .font(AgentFlowFont.xxxs)
                    .foregroundStyle(palette.fg3)
                if let nonRevertibleReason, !nonRevertibleReason.isEmpty {
                    Text(verbatim: nonRevertibleReason)
                        .font(AgentFlowFont.xxxs)
                        .foregroundStyle(palette.fg3)
                }
            }
            Spacer(minLength: AgentFlowSpace.u1)
            if nonRevertibleReason == nil, let onRevert {
                Button("되돌리기", action: onRevert)
                    .font(AgentFlowFont.xxs.weight(.semibold))
                    .foregroundStyle(palette.fg)
                    .padding(.horizontal, AgentFlowSpace.u3)
                    .frame(minHeight: AgentFlowComponentSize.controlMd)
                    .background(
                        RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous)
                            .fill(palette.s2)
                    )
                    .buttonStyle(.plain)
            }
        }
        .padding(.horizontal, AgentFlowSpace.u3)
        .padding(.vertical, AgentFlowSpace.u2)
        .frame(maxWidth: .infinity, minHeight: AgentFlowComponentSize.controlMd, alignment: .leading)
    }
}

public struct NaraNum: View {
    @Environment(\.colorScheme) private var colorScheme
    private let label: String
    private let value: String?
    private let unit: String?
    private let comparison: String?
    private let ratio: Double?
    private let sampledAt: String?
    private let failed: Bool
    private let isAtLimit: Bool

    public init(
        label: String,
        value: String?,
        unit: String? = nil,
        comparison: String? = nil,
        ratio: Double? = nil,
        sampledAt: String? = nil,
        failed: Bool = false,
        isAtLimit: Bool = false
    ) {
        self.label = label
        self.value = value
        self.unit = unit
        self.comparison = comparison
        self.ratio = ratio
        self.sampledAt = sampledAt
        self.failed = failed
        self.isAtLimit = isAtLimit
    }

    public static func displayText(value: String?, failed: Bool) -> String {
        if failed { return NaraCopy.loadFailed }
        guard let value, !value.isEmpty else { return NaraCopy.noValue }
        return value
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let shape = RoundedRectangle(cornerRadius: AgentFlowRadius.lg, style: .continuous)
        VStack(alignment: .leading, spacing: AgentFlowSpace.u1_5) {
            Text(verbatim: label)
                .font(AgentFlowFont.xxs)
                .foregroundStyle(palette.fg3)
            HStack(alignment: .firstTextBaseline, spacing: AgentFlowSpace.u1) {
                Text(verbatim: Self.displayText(value: value, failed: failed))
                    .font(AgentFlowFont.h2)
                    .foregroundStyle(failed || isAtLimit ? palette.failed : ((value?.isEmpty ?? true) ? palette.fg3 : palette.fg))
                if !failed, !(value?.isEmpty ?? true), let unit, !unit.isEmpty {
                    Text(verbatim: unit)
                        .font(AgentFlowFont.xxs)
                        .foregroundStyle(palette.fg3)
                }
            }
            if let ratio, !failed {
                let clamped = min(1, max(0, ratio))
                GeometryReader { proxy in
                    ZStack(alignment: .leading) {
                        Capsule(style: .continuous)
                            .fill(isAtLimit ? palette.failed.opacity(AgentFlowOpacity.tintBorder) : palette.s2)
                        Capsule(style: .continuous)
                            .fill(isAtLimit ? palette.failed : palette.fg2)
                            .frame(width: proxy.size.width * clamped)
                    }
                }
                .frame(height: AgentFlowSpace.u1_5)
            }
            if let comparison, !comparison.isEmpty {
                Text(verbatim: comparison)
                    .font(AgentFlowFont.xxxs)
                    .foregroundStyle(palette.fg3)
            }
            if let sampledAt, !sampledAt.isEmpty {
                Text(verbatim: sampledAt)
                    .font(AgentFlowFont.xxxs)
                    .foregroundStyle(palette.fg4)
            }
        }
        .padding(AgentFlowSpace.u3)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(shape.fill(palette.s1))
        .overlay(shape.strokeBorder(palette.line, lineWidth: AgentFlowBorder.hairline))
    }
}

public enum NaraCalDot: Sendable, Equatable {
    case none
    case waiting
    case failed
    case past
}

public struct NaraCalDay: Identifiable, Sendable, Equatable {
    public let id: String
    public let dayLabel: String
    public let dot: NaraCalDot
    public let isSelected: Bool

    public init(id: String, dayLabel: String, dot: NaraCalDot = .none, isSelected: Bool = false) {
        self.id = id
        self.dayLabel = dayLabel
        self.dot = dot
        self.isSelected = isSelected
    }
}

public struct NaraCal<Agenda: View>: View {
    @Environment(\.colorScheme) private var colorScheme
    private let days: [NaraCalDay]
    private let onSelect: (NaraCalDay) -> Void
    private let agenda: Agenda

    public init(
        days: [NaraCalDay],
        onSelect: @escaping (NaraCalDay) -> Void,
        @ViewBuilder agenda: () -> Agenda
    ) {
        self.days = days
        self.onSelect = onSelect
        self.agenda = agenda()
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
            if days.isEmpty {
                Text("예약이 없어요")
                    .font(AgentFlowFont.body)
                    .foregroundStyle(palette.fg3)
            } else {
                ScrollView(.horizontal, showsIndicators: false) {
                    HStack(spacing: AgentFlowSpace.u1_5) {
                        ForEach(days) { day in
                            Button { onSelect(day) } label: {
                                VStack(spacing: AgentFlowSpace.u1) {
                                    Text(verbatim: day.dayLabel)
                                        .font(AgentFlowFont.ui.weight(day.isSelected ? .semibold : .regular))
                                        .foregroundStyle(day.dot == .past ? palette.fg3 : palette.fg)
                                    Circle()
                                        .fill(dotColor(day.dot, palette: palette))
                                        .frame(width: AgentFlowSpace.u1_5, height: AgentFlowSpace.u1_5)
                                }
                                .frame(minWidth: AgentFlowComponentSize.controlMd, minHeight: AgentFlowComponentSize.controlMd)
                                .background(
                                    RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous)
                                        .fill(day.isSelected ? palette.sel : .clear)
                                )
                            }
                            .buttonStyle(.plain)
                        }
                    }
                }
                agenda
            }
        }
    }

    private func dotColor(_ dot: NaraCalDot, palette: AgentFlowPalette) -> Color {
        switch dot {
        case .none: return .clear
        case .waiting: return palette.needs
        case .failed: return palette.failed
        case .past: return palette.fg4
        }
    }
}

public struct NaraPickItem: Identifiable, Sendable, Equatable {
    public let id: String
    public let title: String
    public let detail: String?

    public init(id: String, title: String, detail: String? = nil) {
        self.id = id
        self.title = title
        self.detail = detail
    }
}

public struct NaraPick: View {
    @Environment(\.colorScheme) private var colorScheme
    @Binding private var query: String
    private let prompt: String
    private let items: [NaraPickItem]
    private let selectedId: String?
    private let onSelect: (NaraPickItem) -> Void

    public init(
        query: Binding<String>,
        prompt: String = "찾기",
        items: [NaraPickItem],
        selectedId: String?,
        onSelect: @escaping (NaraPickItem) -> Void
    ) {
        self._query = query
        self.prompt = prompt
        self.items = items
        self.selectedId = selectedId
        self.onSelect = onSelect
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let filtered = items.filter {
            query.isEmpty || $0.title.localizedStandardContains(query) || ($0.detail?.localizedStandardContains(query) == true)
        }
        let shape = RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous)
        VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
            TextField(prompt, text: $query)
                .font(AgentFlowFont.body)
                .foregroundStyle(palette.fg)
                .padding(.horizontal, AgentFlowSpace.u3)
                .frame(minHeight: AgentFlowComponentSize.controlMd)
                .background(shape.fill(palette.s2))
                .overlay(shape.strokeBorder(palette.line, lineWidth: AgentFlowBorder.hairline))
            if filtered.isEmpty {
                Text("찾는 항목이 없어요")
                    .font(AgentFlowFont.xxs)
                    .foregroundStyle(palette.fg3)
                    .frame(maxWidth: .infinity, minHeight: AgentFlowComponentSize.controlMd, alignment: .leading)
            } else {
                ForEach(filtered) { item in
                    let isSelected = item.id == selectedId
                    NaraRow(
                        title: item.title,
                        subtitle: item.detail,
                        state: isSelected ? .selected : .normal,
                        action: { onSelect(item) }
                    ) {
                        Image(systemName: isSelected ? "checkmark" : "circle")
                            .foregroundStyle(isSelected ? palette.fg : palette.fg4)
                    }
                }
            }
        }
    }
}

public struct NaraFormRow<Control: View>: View {
    @Environment(\.colorScheme) private var colorScheme
    private let label: String
    private let errorMessage: String?
    private let control: Control

    public init(
        label: String,
        errorMessage: String? = nil,
        @ViewBuilder control: () -> Control
    ) {
        self.label = label
        self.errorMessage = errorMessage
        self.control = control()
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
            HStack(spacing: AgentFlowSpace.u3) {
                Text(verbatim: label)
                    .font(AgentFlowFont.ui)
                    .foregroundStyle(palette.fg)
                Spacer(minLength: AgentFlowSpace.u2)
                control
            }
            .frame(minHeight: AgentFlowComponentSize.controlMd)
            if let errorMessage, !errorMessage.isEmpty {
                Text(verbatim: errorMessage)
                    .font(AgentFlowFont.xxxs)
                    .foregroundStyle(palette.failed)
            }
        }
    }
}

public struct NaraForm<Rows: View>: View {
    @Environment(\.colorScheme) private var colorScheme
    private let summaryLine: String?
    private let saveTitle: String?
    private let isSaveDisabled: Bool
    private let onSave: (() -> Void)?
    private let rows: Rows

    public init(
        summaryLine: String? = nil,
        saveTitle: String? = "저장",
        isSaveDisabled: Bool = false,
        onSave: (() -> Void)? = nil,
        @ViewBuilder rows: () -> Rows
    ) {
        self.summaryLine = summaryLine
        self.saveTitle = saveTitle
        self.isSaveDisabled = isSaveDisabled
        self.onSave = onSave
        self.rows = rows()
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let shape = RoundedRectangle(cornerRadius: AgentFlowRadius.xl, style: .continuous)
        VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
            VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
                rows
            }
            .padding(AgentFlowSpace.u3)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(shape.fill(palette.s1))
            .overlay(shape.strokeBorder(palette.line, lineWidth: AgentFlowBorder.hairline))
            if let summaryLine, !summaryLine.isEmpty {
                Text(verbatim: summaryLine)
                    .font(AgentFlowFont.xxs)
                    .foregroundStyle(palette.fg3)
            }
            if let saveTitle, let onSave {
                Button(saveTitle, action: onSave)
                    .buttonStyle(AchromaticPrimaryButtonStyle())
                    .disabled(isSaveDisabled)
            }
        }
    }
}
