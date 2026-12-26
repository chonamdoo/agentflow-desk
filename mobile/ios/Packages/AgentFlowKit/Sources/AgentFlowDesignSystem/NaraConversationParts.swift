import AgentFlowDomain
import SwiftUI

public enum NaraMessageConfidence: String, Sendable, Equatable {
    case verified
    case guess
    case retracted

    public var label: String {
        switch self {
        case .verified: return "확인함"
        case .guess: return "추측"
        case .retracted: return "틀림"
        }
    }
}

public struct NaraMsg<Attachment: View>: View {
    @Environment(\.colorScheme) private var colorScheme
    private let speaker: String
    private let text: String
    private let isUser: Bool
    private let confidence: NaraMessageConfidence?
    private let failedReason: String?
    private let onRetry: (() -> Void)?
    private let onOpenEvidence: (() -> Void)?
    private let attachment: Attachment

    public init(
        speaker: String,
        text: String,
        isUser: Bool,
        confidence: NaraMessageConfidence? = nil,
        failedReason: String? = nil,
        onRetry: (() -> Void)? = nil,
        onOpenEvidence: (() -> Void)? = nil,
        @ViewBuilder attachment: () -> Attachment = { EmptyView() }
    ) {
        self.speaker = speaker
        self.text = text
        self.isUser = isUser
        self.confidence = confidence
        self.failedReason = failedReason
        self.onRetry = onRetry
        self.onOpenEvidence = onOpenEvidence
        self.attachment = attachment()
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let shape = RoundedRectangle(cornerRadius: AgentFlowRadius.xl, style: .continuous)
        let initial = speaker.first.map(String.init) ?? "?"
        VStack(alignment: isUser ? .trailing : .leading, spacing: AgentFlowSpace.u1_5) {
            if !isUser {
                HStack(spacing: AgentFlowSpace.u1_5) {
                    Text(initial)
                        .font(AgentFlowFont.xxxs)
                        .foregroundStyle(palette.tileFg)
                        .frame(width: AgentFlowComponentSize.avatarSm, height: AgentFlowComponentSize.avatarSm)
                        .background(Circle().fill(palette.tileBg))
                        .accessibilityHidden(true)
                    Text(verbatim: speaker)
                        .font(AgentFlowFont.xxs.weight(.semibold))
                        .foregroundStyle(palette.fg3)
                        .lineLimit(1)
                    if let confidence {
                        Text(confidence.label)
                            .font(AgentFlowFont.xxxs)
                            .foregroundStyle(confidence == .retracted ? palette.failed : palette.fg2)
                            .padding(.horizontal, AgentFlowSpace.u1_5)
                            .padding(.vertical, AgentFlowSpace.u0_5)
                            .background(Capsule(style: .continuous).fill(palette.s2))
                    }
                }
            }
            if isUser {
                Text(verbatim: text)
                    .font(AgentFlowFont.body)
                    .foregroundStyle(palette.userBubbleFg)
                    .textSelection(.enabled)
                    .padding(.horizontal, AgentFlowSpace.u3_5)
                    .padding(.vertical, AgentFlowSpace.u2_5)
                    .background(shape.fill(palette.userBubbleBg))
                    .overlay(shape.strokeBorder(palette.line, lineWidth: AgentFlowBorder.hairline))
            } else {
                Text(verbatim: text)
                    .font(AgentFlowFont.body)
                    .foregroundStyle(palette.fg)
                    .textSelection(.enabled)
                    .fixedSize(horizontal: false, vertical: true)
            }
            attachment
            if let onOpenEvidence, !isUser {
                Button("근거 열기", action: onOpenEvidence)
                    .font(AgentFlowFont.xxs.weight(.semibold))
                    .foregroundStyle(palette.fg2)
                    .frame(minHeight: AgentFlowComponentSize.controlMd)
                    .buttonStyle(.plain)
            }
            if let failedReason, !failedReason.isEmpty {
                HStack(spacing: AgentFlowSpace.u2) {
                    Text(failedReason)
                        .font(AgentFlowFont.xxxs)
                        .foregroundStyle(palette.failed)
                    if let onRetry {
                        Button("다시 보내기", action: onRetry)
                            .font(AgentFlowFont.xxxs.weight(.semibold))
                            .foregroundStyle(palette.fg)
                            .frame(minHeight: AgentFlowComponentSize.controlMd)
                            .buttonStyle(.plain)
                    }
                }
            }
        }
        .frame(maxWidth: .infinity, alignment: isUser ? .trailing : .leading)
    }
}

public struct NaraSuggestionBar: View {
    @Environment(\.colorScheme) private var colorScheme
    private let suggestion: String
    private let indexLabel: String?
    private let onInsert: () -> Void
    private let onNext: (() -> Void)?

    public init(
        suggestion: String,
        indexLabel: String? = nil,
        onInsert: @escaping () -> Void,
        onNext: (() -> Void)? = nil
    ) {
        self.suggestion = suggestion
        self.indexLabel = indexLabel
        self.onInsert = onInsert
        self.onNext = onNext
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let shape = RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous)
        HStack(spacing: AgentFlowSpace.u2) {
            Text(verbatim: suggestion)
                .font(AgentFlowFont.xxs)
                .foregroundStyle(palette.fg3)
                .lineLimit(1)
                .truncationMode(.tail)
            Spacer(minLength: AgentFlowSpace.u1)
            if let indexLabel, let onNext {
                Button(indexLabel, action: onNext)
                    .font(AgentFlowFont.xxxs)
                    .foregroundStyle(palette.fg3)
                    .frame(minWidth: AgentFlowComponentSize.controlMd, minHeight: AgentFlowComponentSize.controlMd)
                    .buttonStyle(.plain)
            }
            Button(NaraCopy.insertAction, action: onInsert)
                .font(AgentFlowFont.xxs.weight(.semibold))
                .foregroundStyle(palette.fg)
                .padding(.horizontal, AgentFlowSpace.u2_5)
                .frame(minHeight: AgentFlowComponentSize.controlMd)
                .background(shape.fill(palette.s2))
                .buttonStyle(.plain)
        }
        .padding(.horizontal, AgentFlowSpace.u3)
        .frame(minHeight: AgentFlowComponentSize.controlMd)
        .background(shape.fill(palette.hov))
    }
}

public struct NaraInput: View {
    @Environment(\.colorScheme) private var colorScheme
    @Binding private var text: String
    private let placeholder: String
    private let recipient: String?
    private let model: String?
    private let isRunning: Bool
    private let isOffline: Bool
    private let suggestion: String?
    private let onRecipient: (() -> Void)?
    private let onModel: (() -> Void)?
    private let onAttach: (() -> Void)?
    private let onVoice: (() -> Void)?
    private let onSend: () -> Void
    private let onStop: (() -> Void)?

    public init(
        text: Binding<String>,
        placeholder: String,
        recipient: String? = nil,
        model: String? = nil,
        isRunning: Bool = false,
        isOffline: Bool = false,
        suggestion: String? = nil,
        onRecipient: (() -> Void)? = nil,
        onModel: (() -> Void)? = nil,
        onAttach: (() -> Void)? = nil,
        onVoice: (() -> Void)? = nil,
        onSend: @escaping () -> Void,
        onStop: (() -> Void)? = nil
    ) {
        self._text = text
        self.placeholder = placeholder
        self.recipient = recipient
        self.model = model
        self.isRunning = isRunning
        self.isOffline = isOffline
        self.suggestion = suggestion
        self.onRecipient = onRecipient
        self.onModel = onModel
        self.onAttach = onAttach
        self.onVoice = onVoice
        self.onSend = onSend
        self.onStop = onStop
    }

    private var hasDraft: Bool {
        !text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
    }

    private var showsStop: Bool {
        isRunning && !hasDraft && onStop != nil
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let shape = RoundedRectangle(cornerRadius: AgentFlowComponentSize.composerRadius, style: .continuous)
        VStack(alignment: .leading, spacing: AgentFlowSpace.u1_5) {
            if let suggestion, !hasDraft, !isRunning, !isOffline {
                NaraSuggestionBar(suggestion: suggestion, onInsert: { text = suggestion })
            }
            VStack(spacing: AgentFlowSpace.u2) {
                TextField(placeholder, text: $text, axis: .vertical)
                    .font(AgentFlowFont.body)
                    .foregroundStyle(palette.fg)
                    .lineLimit(1...4)
                    .frame(maxWidth: .infinity, minHeight: AgentFlowComponentSize.controlMd, alignment: .leading)
                HStack(spacing: AgentFlowSpace.u2) {
                    if let onAttach {
                        Button(action: onAttach) {
                            Image(systemName: "plus")
                                .font(.system(size: AgentFlowComponentSize.iconMd, weight: .medium))
                                .foregroundStyle(palette.fg)
                                .frame(width: AgentFlowComponentSize.controlMd, height: AgentFlowComponentSize.controlMd)
                                .background(Circle().fill(palette.s2))
                        }
                        .buttonStyle(TactilePillButtonStyle())
                        .accessibilityLabel("첨부 및 도구")
                    }
                    if let recipient, !recipient.isEmpty {
                        chipButton(label: recipient, palette: palette, action: onRecipient)
                    }
                    Spacer(minLength: AgentFlowSpace.u1)
                    if let model, !model.isEmpty {
                        chipButton(label: model, palette: palette, action: onModel)
                    }
                    if let onVoice {
                        Button(action: onVoice) {
                            Image(systemName: "mic")
                                .font(.system(size: AgentFlowComponentSize.iconMd, weight: .medium))
                                .foregroundStyle(palette.fg2)
                                .frame(width: AgentFlowComponentSize.controlMd, height: AgentFlowComponentSize.controlMd)
                        }
                        .buttonStyle(TactilePillButtonStyle())
                        .accessibilityLabel("말하기")
                    }
                    if showsStop, let onStop {
                        Button(action: onStop) {
                            Image(systemName: "stop.fill")
                                .font(.system(size: AgentFlowComponentSize.iconSm, weight: .semibold))
                                .foregroundStyle(palette.actionInk)
                                .frame(width: AgentFlowComponentSize.controlMd, height: AgentFlowComponentSize.controlMd)
                                .background(Circle().fill(palette.action))
                        }
                        .buttonStyle(TactilePillButtonStyle())
                        .accessibilityLabel("멈추기")
                    } else {
                        Button(action: onSend) {
                            Image(systemName: "arrow.up")
                                .font(.system(size: AgentFlowComponentSize.iconMd, weight: .semibold))
                                .foregroundStyle(hasDraft && !isOffline ? palette.actionInk : palette.fg3)
                                .frame(width: AgentFlowComponentSize.controlMd, height: AgentFlowComponentSize.controlMd)
                                .background(Circle().fill(hasDraft && !isOffline ? palette.action : palette.s2))
                        }
                        .buttonStyle(TactilePillButtonStyle())
                        .disabled(!hasDraft || isOffline)
                        .accessibilityLabel("보내기")
                    }
                }
            }
            .padding(AgentFlowSpace.u3)
            .background(shape.fill(palette.s1))
            .overlay(shape.strokeBorder(palette.line, lineWidth: AgentFlowBorder.hairline))
        }
    }

    @ViewBuilder
    private func chipButton(label: String, palette: AgentFlowPalette, action: (() -> Void)?) -> some View {
        let chip = Text(verbatim: label)
            .font(AgentFlowFont.xxs.weight(.medium))
            .foregroundStyle(palette.fg2)
            .lineLimit(1)
            .truncationMode(.middle)
            .padding(.horizontal, AgentFlowSpace.u2)
            .frame(minHeight: AgentFlowComponentSize.controlMd)
            .background(Capsule(style: .continuous).fill(palette.s2))
        if let action {
            Button(action: action) { chip }
                .buttonStyle(.plain)
        } else {
            chip
        }
    }
}

public struct NaraAsk: View {
    @Environment(\.colorScheme) private var colorScheme
    private let question: String
    private let detail: String
    private let stepLabel: String?
    private let settledLine: String?
    private let primaryTitle: String
    private let secondaryTitle: String
    private let isDisabled: Bool
    private let onEvidence: (() -> Void)?
    private let onPrimary: () -> Void
    private let onSecondary: () -> Void

    public init(
        question: String,
        detail: String,
        stepLabel: String? = nil,
        settledLine: String? = nil,
        primaryTitle: String,
        secondaryTitle: String,
        isDisabled: Bool = false,
        onEvidence: (() -> Void)? = nil,
        onPrimary: @escaping () -> Void,
        onSecondary: @escaping () -> Void
    ) {
        self.question = question
        self.detail = detail
        self.stepLabel = stepLabel
        self.settledLine = settledLine
        self.primaryTitle = primaryTitle
        self.secondaryTitle = secondaryTitle
        self.isDisabled = isDisabled
        self.onEvidence = onEvidence
        self.onPrimary = onPrimary
        self.onSecondary = onSecondary
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let shape = RoundedRectangle(cornerRadius: AgentFlowRadius.xl, style: .continuous)
        if let settledLine, !settledLine.isEmpty {
            HStack(spacing: AgentFlowSpace.u2) {
                Image(systemName: "checkmark.circle")
                    .foregroundStyle(palette.fg3)
                    .accessibilityHidden(true)
                Text(verbatim: settledLine)
                    .font(AgentFlowFont.xxs)
                    .foregroundStyle(palette.fg3)
                    .lineLimit(1)
                Spacer(minLength: 0)
            }
            .padding(.horizontal, AgentFlowSpace.u3)
            .frame(minHeight: AgentFlowComponentSize.controlMd)
            .background(shape.fill(palette.hov))
        } else {
            VStack(alignment: .leading, spacing: AgentFlowSpace.u2_5) {
                HStack(spacing: AgentFlowSpace.u2) {
                    Text(verbatim: question)
                        .font(AgentFlowFont.title)
                        .foregroundStyle(palette.fg)
                        .fixedSize(horizontal: false, vertical: true)
                    Spacer(minLength: AgentFlowSpace.u1)
                    if let stepLabel, !stepLabel.isEmpty {
                        Text(stepLabel)
                            .font(AgentFlowFont.xxxs)
                            .foregroundStyle(palette.fg3)
                    }
                }
                Text(verbatim: detail)
                    .font(AgentFlowFont.body)
                    .foregroundStyle(palette.fg2)
                    .fixedSize(horizontal: false, vertical: true)
                if let onEvidence {
                    Button("근거 열기", action: onEvidence)
                        .font(AgentFlowFont.xxs.weight(.semibold))
                        .foregroundStyle(palette.fg2)
                        .frame(minHeight: AgentFlowComponentSize.controlMd)
                        .buttonStyle(.plain)
                }
                HStack(spacing: AgentFlowSpace.u2) {
                    Button(secondaryTitle, action: onSecondary)
                        .buttonStyle(SurfaceSecondaryButtonStyle())
                        .disabled(isDisabled)
                    Button(primaryTitle, action: onPrimary)
                        .buttonStyle(AchromaticPrimaryButtonStyle())
                        .disabled(isDisabled)
                }
            }
            .padding(AgentFlowSpace.u4)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(shape.fill(palette.s1))
            .overlay(shape.strokeBorder(palette.line, lineWidth: AgentFlowBorder.hairline))
        }
    }
}

public enum NaraRunState: Sendable, Equatable {
    case running
    case waiting(String)
    case failed(String)
    case done
}

public struct NaraRun<Detail: View>: View {
    @Environment(\.colorScheme) private var colorScheme
    private let actor: String
    private let summary: String
    private let timestamp: String
    private let progressLabel: String?
    private let state: NaraRunState
    private let detail: Detail
    @State private var expanded = false

    public init(
        actor: String,
        summary: String,
        timestamp: String,
        progressLabel: String? = nil,
        state: NaraRunState = .running,
        @ViewBuilder detail: () -> Detail = { EmptyView() }
    ) {
        self.actor = actor
        self.summary = summary
        self.timestamp = timestamp
        self.progressLabel = progressLabel
        self.state = state
        self.detail = detail()
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let shape = RoundedRectangle(cornerRadius: AgentFlowRadius.lg, style: .continuous)
        VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
            Button {
                expanded.toggle()
            } label: {
                HStack(spacing: AgentFlowSpace.u2_5) {
                    statusMark(palette)
                        .frame(width: AgentFlowComponentSize.avatarSm, height: AgentFlowComponentSize.avatarSm)
                    VStack(alignment: .leading, spacing: AgentFlowSpace.u0_5) {
                        Text(verbatim: summary)
                            .font(AgentFlowFont.ui)
                            .foregroundStyle(palette.fg)
                            .lineLimit(expanded ? nil : 1)
                        HStack(spacing: AgentFlowSpace.u1_5) {
                            Text(verbatim: actor)
                            if let progressLabel, !progressLabel.isEmpty {
                                Text("·")
                                Text(verbatim: progressLabel)
                            }
                            if case .failed(let reason) = state {
                                Text("·")
                                Text(verbatim: reason)
                                    .foregroundStyle(palette.failed)
                            } else if case .waiting(let target) = state {
                                Text("·")
                                Text(verbatim: target)
                            }
                        }
                        .font(AgentFlowFont.xxxs)
                        .foregroundStyle(palette.fg3)
                        .lineLimit(1)
                    }
                    Spacer(minLength: AgentFlowSpace.u1)
                    Text(verbatim: timestamp)
                        .font(AgentFlowFont.xxxs)
                        .foregroundStyle(palette.fg3)
                        .lineLimit(1)
                }
                .padding(.horizontal, AgentFlowSpace.u3)
                .padding(.vertical, AgentFlowSpace.u2)
                .frame(maxWidth: .infinity, minHeight: AgentFlowComponentSize.controlMd, alignment: .leading)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            if expanded {
                detail
                    .padding(.horizontal, AgentFlowSpace.u3)
                    .padding(.bottom, AgentFlowSpace.u2)
            }
        }
        .background(shape.fill(palette.hov))
    }

    @ViewBuilder
    private func statusMark(_ palette: AgentFlowPalette) -> some View {
        switch state {
        case .running:
            ProgressView()
                .controlSize(.small)
                .tint(palette.fg2)
        case .waiting:
            Circle()
                .fill(palette.needs)
                .frame(width: AgentFlowSpace.u2, height: AgentFlowSpace.u2)
        case .failed:
            Image(systemName: "xmark.circle.fill")
                .foregroundStyle(palette.failed)
        case .done:
            Image(systemName: "checkmark.circle")
                .foregroundStyle(palette.fg3)
        }
    }
}

public enum NaraFlowStepState: Sendable, Equatable {
    case pending
    case active
    case waitingForHuman
    case failed
    case done
}

public struct NaraFlowStep: Identifiable, Sendable, Equatable {
    public let id: String
    public let title: String
    public let owner: String
    public let state: NaraFlowStepState

    public init(id: String, title: String, owner: String, state: NaraFlowStepState) {
        self.id = id
        self.title = title
        self.owner = owner
        self.state = state
    }
}

public struct NaraFlow: View {
    @Environment(\.colorScheme) private var colorScheme
    private let steps: [NaraFlowStep]
    private let onEdit: (() -> Void)?

    public init(steps: [NaraFlowStep], onEdit: (() -> Void)? = nil) {
        self.steps = steps
        self.onEdit = onEdit
    }

    public var body: some View {
        if steps.count > 1 {
            let palette = AgentFlowPalette.resolved(for: colorScheme)
            let shape = RoundedRectangle(cornerRadius: AgentFlowRadius.lg, style: .continuous)
            VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                ScrollView(.horizontal, showsIndicators: false) {
                    HStack(spacing: AgentFlowSpace.u2) {
                        ForEach(Array(steps.enumerated()), id: \.element.id) { index, step in
                            HStack(spacing: AgentFlowSpace.u1_5) {
                                dot(step.state, palette: palette)
                                VStack(alignment: .leading, spacing: 0) {
                                    Text(verbatim: step.title)
                                        .font(AgentFlowFont.xxs.weight(.semibold))
                                        .foregroundStyle(palette.fg)
                                        .lineLimit(1)
                                    Text(verbatim: step.owner)
                                        .font(AgentFlowFont.xxxs)
                                        .foregroundStyle(palette.fg3)
                                        .lineLimit(1)
                                }
                            }
                            if index < steps.count - 1 {
                                Rectangle()
                                    .fill(palette.line2)
                                    .frame(width: AgentFlowSpace.u4, height: AgentFlowBorder.hairline)
                            }
                        }
                    }
                }
                if let onEdit {
                    Button("고치기", action: onEdit)
                        .font(AgentFlowFont.xxs.weight(.semibold))
                        .foregroundStyle(palette.fg2)
                        .frame(minHeight: AgentFlowComponentSize.controlMd)
                        .buttonStyle(.plain)
                }
            }
            .padding(AgentFlowSpace.u3)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(shape.fill(palette.s1))
            .overlay(shape.strokeBorder(palette.line, lineWidth: AgentFlowBorder.hairline))
        }
    }

    @ViewBuilder
    private func dot(_ state: NaraFlowStepState, palette: AgentFlowPalette) -> some View {
        switch state {
        case .pending:
            Circle().strokeBorder(palette.line2, lineWidth: AgentFlowBorder.hairline)
                .frame(width: AgentFlowSpace.u3, height: AgentFlowSpace.u3)
        case .active:
            Circle().fill(palette.fg2)
                .frame(width: AgentFlowSpace.u3, height: AgentFlowSpace.u3)
        case .waitingForHuman:
            Circle().fill(palette.needs)
                .frame(width: AgentFlowSpace.u3, height: AgentFlowSpace.u3)
        case .failed:
            Circle().fill(palette.failed)
                .frame(width: AgentFlowSpace.u3, height: AgentFlowSpace.u3)
        case .done:
            Image(systemName: "checkmark.circle.fill")
                .font(.system(size: AgentFlowSpace.u3))
                .foregroundStyle(palette.fg3)
        }
    }
}

public enum NaraOutStatus: String, Sendable, Equatable {
    case draft
    case sent
    case verified
    case unverified

    public var label: String {
        switch self {
        case .draft: return "초안"
        case .sent: return "보냄"
        case .verified: return "사람이 확인함"
        case .unverified: return "확인 안 됨"
        }
    }
}

public struct NaraOut: View {
    @Environment(\.colorScheme) private var colorScheme
    private let name: String
    private let author: String
    private let kindIcon: String
    private let sizeLabel: String?
    private let status: NaraOutStatus
    private let onOpen: () -> Void

    public init(
        name: String,
        author: String,
        kindIcon: String = "doc",
        sizeLabel: String? = nil,
        status: NaraOutStatus = .draft,
        onOpen: @escaping () -> Void
    ) {
        self.name = name
        self.author = author
        self.kindIcon = kindIcon
        self.sizeLabel = sizeLabel
        self.status = status
        self.onOpen = onOpen
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let shape = RoundedRectangle(cornerRadius: AgentFlowRadius.lg, style: .continuous)
        Button(action: onOpen) {
            HStack(spacing: AgentFlowSpace.u3) {
                Image(systemName: kindIcon)
                    .font(.system(size: AgentFlowComponentSize.iconMd))
                    .foregroundStyle(palette.fg2)
                    .frame(width: AgentFlowComponentSize.avatarMd, height: AgentFlowComponentSize.avatarMd)
                    .background(RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous).fill(palette.s2))
                VStack(alignment: .leading, spacing: AgentFlowSpace.u0_5) {
                    Text(verbatim: name)
                        .font(AgentFlowFont.ui.weight(.semibold))
                        .foregroundStyle(palette.fg)
                        .lineLimit(1)
                        .truncationMode(.middle)
                    HStack(spacing: AgentFlowSpace.u1_5) {
                        Text(verbatim: author)
                        if let sizeLabel, !sizeLabel.isEmpty {
                            Text("·")
                            Text(verbatim: sizeLabel)
                        }
                    }
                    .font(AgentFlowFont.xxxs)
                    .foregroundStyle(palette.fg3)
                    .lineLimit(1)
                }
                Spacer(minLength: AgentFlowSpace.u1)
                Text(status.label)
                    .font(AgentFlowFont.xxxs)
                    .foregroundStyle(palette.fg2)
                    .padding(.horizontal, AgentFlowSpace.u2)
                    .padding(.vertical, AgentFlowSpace.u1)
                    .background(Capsule(style: .continuous).fill(palette.s2))
            }
            .padding(AgentFlowSpace.u3)
            .frame(maxWidth: .infinity, minHeight: AgentFlowComponentSize.controlLg, alignment: .leading)
            .background(shape.fill(palette.s1))
            .overlay(shape.strokeBorder(palette.line, lineWidth: AgentFlowBorder.hairline))
            .contentShape(Rectangle())
        }
        .buttonStyle(TactileCardButtonStyle())
    }
}
