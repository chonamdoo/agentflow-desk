import AgentFlowDomain
import SwiftUI

public struct GenUiFrameView: View {
    @Environment(\.colorScheme) private var colorScheme
    private let block: GenUiBlock
    private let onSubmitForReview: ([String: String]) -> Void

    @State private var fieldValues: [String: String]
    @State private var selectedOptionIds: Set<String>

    public init(
        block: GenUiBlock,
        onSubmitForReview: @escaping ([String: String]) -> Void = { _ in }
    ) {
        self.block = block
        self.onSubmitForReview = onSubmitForReview
        let initialFields = Dictionary(uniqueKeysWithValues: block.fields.map { ($0.id, $0.value) })
        self._fieldValues = State(initialValue: initialFields)
        self._selectedOptionIds = State(
            initialValue: Set(block.options.filter(\.selected).map(\.id))
        )
    }

    public var body: some View {
        let decision = GenUiGateEvaluator.evaluate(block)
        switch decision {
        case .fallbackToPlainText(let reason, let plainText):
            BotProseCard(
                agentName: block.agentName,
                text: plainText,
                fallbackNotice: "Blocked UI block (\(reason)) — downgraded to plain text"
            )
        case .allowed(let kind):
            allowedFrame(kind: kind)
        }
    }

    @ViewBuilder
    private func allowedFrame(kind: GenUiAllowedKind) -> some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        HStack(spacing: 0) {
            Rectangle()
                .fill(palette.agentColor(index: BotVisualIdentity.derived(from: block.agentName).hueIndex))
                .frame(width: 3)

            VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
                HStack(spacing: 6) {
                    Image(systemName: "sparkles.rectangle.stack")
                        .font(.system(size: 11, weight: .semibold))
                        .foregroundStyle(palette.fg3)
                    Text("Rendered by \(block.agentName) · agent UI")
                        .font(AgentFlowFont.xxs)
                        .foregroundStyle(palette.fg3)
                    Spacer(minLength: 0)
                    Text(kind.rawValue)
                        .font(AgentFlowFont.monoSmall)
                        .foregroundStyle(palette.fg4)
                }

                Text(block.title)
                    .font(AgentFlowFont.title)
                    .foregroundStyle(palette.fg)

                if let subtitle = block.subtitle {
                    Text(subtitle)
                        .font(AgentFlowFont.body)
                        .foregroundStyle(palette.fg2)
                }

                content(for: kind, palette: palette)
            }
            .padding(AgentFlowSpace.u3)
            .frame(maxWidth: .infinity, alignment: .leading)
        }
        .background(
            RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous)
                .fill(palette.s2)
        )
        .clipShape(RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous))
        .overlay(
            RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous)
                .strokeBorder(palette.line2, lineWidth: 1)
        )
    }

    @ViewBuilder
    private func content(for kind: GenUiAllowedKind, palette: AgentFlowPalette) -> some View {
        switch kind {
        case .form:
            VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                ForEach(block.fields) { field in
                    VStack(alignment: .leading, spacing: 4) {
                        Text(field.label)
                            .font(AgentFlowFont.xxs)
                            .foregroundStyle(palette.fg3)
                        TextField(
                            field.placeholder,
                            text: Binding(
                                get: { fieldValues[field.id] ?? field.value },
                                set: { fieldValues[field.id] = $0 }
                            )
                        )
                        .textFieldStyle(.plain)
                        .padding(8)
                        .background(
                            RoundedRectangle(cornerRadius: AgentFlowRadius.sm, style: .continuous)
                                .fill(palette.s1)
                        )
                        .overlay(
                            RoundedRectangle(cornerRadius: AgentFlowRadius.sm, style: .continuous)
                                .strokeBorder(palette.line2, lineWidth: 1)
                        )
                        .foregroundStyle(palette.fg)
                    }
                }
                Text("Submitting routes to an AgentFlow approval card; agents cannot self-execute.")
                    .font(AgentFlowFont.xxxs)
                    .foregroundStyle(palette.fg3)
                Button(block.submitLabel ?? "Send to Review") {
                    onSubmitForReview(fieldValues)
                }
                .buttonStyle(AchromaticPrimaryButtonStyle())
            }

        case .choiceList:
            VStack(spacing: AgentFlowSpace.u2) {
                ForEach(block.options) { option in
                    let isSelected = selectedOptionIds.contains(option.id)
                    Button {
                        selectedOptionIds = [option.id]
                    } label: {
                        HStack {
                            VStack(alignment: .leading, spacing: 2) {
                                Text(option.title)
                                    .font(AgentFlowFont.ui)
                                    .foregroundStyle(palette.fg)
                                Text(option.subtitle)
                                    .font(AgentFlowFont.xxs)
                                    .foregroundStyle(palette.fg3)
                            }
                            Spacer(minLength: 0)
                            Image(systemName: isSelected ? "checkmark.circle.fill" : "circle")
                                .foregroundStyle(isSelected ? palette.fg : palette.fg4)
                        }
                        .padding(AgentFlowSpace.u2)
                        .background(
                            RoundedRectangle(cornerRadius: AgentFlowRadius.sm, style: .continuous)
                                .fill(isSelected ? palette.s3 : palette.s1)
                        )
                    }
                    .buttonStyle(.plain)
                }
            }

        case .progressGroup:
            VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                ForEach(block.progressItems) { item in
                    VStack(alignment: .leading, spacing: 4) {
                        HStack {
                            Text(item.label)
                                .font(AgentFlowFont.xxs)
                                .foregroundStyle(palette.fg2)
                            Spacer(minLength: 0)
                            Text("\(Int(item.fraction * 100))%")
                                .font(AgentFlowFont.monoSmall)
                                .foregroundStyle(palette.fg3)
                        }
                        ProgressView(value: item.fraction)
                            .tint(palette.running)
                    }
                }
            }

        case .table:
            VStack(alignment: .leading, spacing: 6) {
                HStack {
                    ForEach(block.columns, id: \.self) { col in
                        Text(col)
                            .font(AgentFlowFont.xxxs)
                            .foregroundStyle(palette.fg3)
                            .frame(maxWidth: .infinity, alignment: .leading)
                    }
                }
                Divider().overlay(palette.line2)
                ForEach(Array(block.rows.enumerated()), id: \.offset) { _, row in
                    HStack {
                        ForEach(Array(row.enumerated()), id: \.offset) { _, cell in
                            Text(cell)
                                .font(AgentFlowFont.monoSmall)
                                .foregroundStyle(palette.fg)
                                .frame(maxWidth: .infinity, alignment: .leading)
                        }
                    }
                }
            }

        case .previewCard:
            VStack(alignment: .leading, spacing: 4) {
                Text(block.plainTextFallback)
                    .font(AgentFlowFont.body)
                    .foregroundStyle(palette.fg2)
            }
            .padding(AgentFlowSpace.u2)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(
                RoundedRectangle(cornerRadius: AgentFlowRadius.sm, style: .continuous)
                    .fill(palette.s1)
            )

        case .toggleGroup:
            VStack(spacing: AgentFlowSpace.u2) {
                ForEach(block.options) { option in
                    Toggle(
                        isOn: Binding(
                            get: { selectedOptionIds.contains(option.id) },
                            set: { on in
                                if on {
                                    selectedOptionIds.insert(option.id)
                                } else {
                                    selectedOptionIds.remove(option.id)
                                }
                            }
                        )
                    ) {
                        VStack(alignment: .leading, spacing: 2) {
                            Text(option.title)
                                .font(AgentFlowFont.ui)
                                .foregroundStyle(palette.fg)
                            Text(option.subtitle)
                                .font(AgentFlowFont.xxs)
                                .foregroundStyle(palette.fg3)
                        }
                    }
                    .tint(palette.fg)
                }
            }
        }
    }
}
