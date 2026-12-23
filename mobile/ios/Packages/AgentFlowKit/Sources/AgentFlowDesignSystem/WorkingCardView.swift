import AgentFlowDomain
import SwiftUI
#if canImport(UIKit)
import UIKit
#elseif canImport(AppKit)
import AppKit
#endif

public enum WorkingStage: String, CaseIterable, Sendable, Equatable, Hashable {
    case thinking
    case reading
    case usingTools
    case writing
    case done

    public var labelKo: String {
        switch self {
        case .thinking: return "생각 중"
        case .reading: return "파일 읽는 중"
        case .usingTools: return "도구 쓰는 중"
        case .writing: return "글 쓰는 중"
        case .done: return "완료"
        }
    }

    public var liveHeartbeatLabelKo: String {
        switch self {
        case .thinking: return "생각 중…"
        case .reading, .usingTools: return "작업 중…"
        case .writing: return "쓰는 중…"
        case .done: return ""
        }
    }

    public var defaultStepLabelKo: String {
        switch self {
        case .thinking: return "무엇을 할지 고르는 중"
        case .reading: return "파일 읽는 중"
        case .usingTools: return "명령 실행 중"
        case .writing: return "초안 쓰는 중"
        case .done: return "완료"
        }
    }
}

public enum WorkingCardState: String, CaseIterable, Sendable, Equatable, Hashable {
    case running
    case waiting
    case late
    case stopped
    case failed
    case done

    public var headerStatusLabelKo: String {
        switch self {
        case .running: return "작업 중"
        case .waiting: return "대기 중"
        case .late: return "응답이 늦습니다"
        case .stopped: return "사람이 멈췄습니다"
        case .failed: return "멈춤 — 명령이 실패했습니다"
        case .done: return "완료"
        }
    }

    public var botCharacterState: BotCharacterState {
        switch self {
        case .running, .late, .stopped:
            return .working
        case .failed:
            return .blocked
        case .waiting, .done:
            return .idle
        }
    }

    public var isActive: Bool {
        self == .running || self == .late
    }
}

public enum WorkingStepKind: String, CaseIterable, Sendable, Equatable, Hashable {
    case thinking
    case file
    case command
    case writing

    public var glyph: DsGlyph {
        switch self {
        case .thinking: return .workingThinking
        case .file: return .workingFolder
        case .command: return .workingTerminal
        case .writing: return .workingThinking
        }
    }
}

public enum WorkingStepStatus: String, CaseIterable, Sendable, Equatable, Hashable {
    case running
    case done
    case skipped
    case failed
}

public struct WorkingStep: Identifiable, Sendable, Equatable, Hashable {
    public let id: String
    public let kind: WorkingStepKind
    public let label: String
    public let detail: String?
    public let status: WorkingStepStatus

    public init(
        id: String,
        kind: WorkingStepKind,
        label: String,
        detail: String? = nil,
        status: WorkingStepStatus
    ) {
        self.id = id
        self.kind = kind
        self.label = label
        self.detail = detail
        self.status = status
    }
}

public enum WorkingNoteKind: String, CaseIterable, Sendable, Equatable, Hashable {
    case warn
    case bad
    case info

    public var glyph: DsGlyph {
        switch self {
        case .warn: return .workingWarn
        case .bad: return .workingBad
        case .info: return .workingInfo
        }
    }
}

public struct WorkingNote: Sendable, Equatable, Hashable {
    public let kind: WorkingNoteKind
    public let emphasis: String?
    public let body: String

    public init(kind: WorkingNoteKind, emphasis: String? = nil, body: String) {
        self.kind = kind
        self.emphasis = emphasis
        self.body = body
    }

    public static func lateSilence(seconds: Int = 20) -> WorkingNote {
        WorkingNote(
            kind: .warn,
            emphasis: "\(max(1, seconds))초째 아무 소식이 없습니다.",
            body: "명령이 뭔가를 기다리고 있을 수 있습니다. 멈추면 여기까지 한 것은 그대로 남습니다."
        )
    }

    public static let stoppedRepositoryIntact = WorkingNote(
        kind: .info,
        emphasis: "저장소는 그대로입니다.",
        body: "읽기까지 끝내고 멈췄습니다. 명령은 보내기 전이라"
    )

    public static let commandFailed = WorkingNote(
        kind: .bad,
        emphasis: "명령을 찾지 못했습니다.",
        body: "무엇이 없는지 그대로 적고 숨기지 않습니다. 다시 하기를 누르면 같은 자리에서 이어서 합니다."
    )
}

public struct WorkingReadFile: Identifiable, Sendable, Equatable, Hashable {
    public let id: String
    public let path: String
    public let lineCount: Int

    public init(id: String? = nil, path: String, lineCount: Int) {
        self.id = id ?? path
        self.path = path
        self.lineCount = lineCount
    }

    public var lineCountLabelKo: String {
        "\(lineCount)줄"
    }
}

public struct WorkingTimeBreakdown: Sendable, Equatable, Hashable {
    public let thinkingSeconds: Double
    public let commandSeconds: Double
    public let writingSeconds: Double

    public init(thinkingSeconds: Double, commandSeconds: Double, writingSeconds: Double) {
        self.thinkingSeconds = max(0, thinkingSeconds)
        self.commandSeconds = max(0, commandSeconds)
        self.writingSeconds = max(0, writingSeconds)
    }

    public var totalSeconds: Double {
        thinkingSeconds + commandSeconds + writingSeconds
    }

    public var isDisplayable: Bool {
        totalSeconds > 0
    }
}

public struct WorkingDetailPayload: Sendable, Equatable, Hashable {
    public let fullCommand: String?
    public let readFiles: [WorkingReadFile]
    public let timeBreakdown: WorkingTimeBreakdown?

    public init(
        fullCommand: String? = nil,
        readFiles: [WorkingReadFile] = [],
        timeBreakdown: WorkingTimeBreakdown? = nil
    ) {
        self.fullCommand = fullCommand
        self.readFiles = readFiles
        self.timeBreakdown = timeBreakdown
    }

    public var isEmpty: Bool {
        let hasCommand = !(fullCommand?.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty ?? true)
        let hasBreakdown = timeBreakdown?.isDisplayable ?? false
        return !hasCommand && readFiles.isEmpty && !hasBreakdown
    }
}

public struct WorkingCardModel: Identifiable, Sendable, Equatable, Hashable {
    public let id: String
    public let isPlain: Bool
    public let botName: String?
    public let botIdentity: BotVisualIdentity?
    public let stage: WorkingStage
    public let state: WorkingCardState
    public let elapsedSeconds: Double
    public let doneSummary: String?
    public let steps: [WorkingStep]
    public let streamingText: String?
    public let liveHeartbeatLabel: String?
    public let note: WorkingNote?
    public let details: WorkingDetailPayload?

    public init(
        id: String,
        isPlain: Bool = false,
        botName: String? = nil,
        botIdentity: BotVisualIdentity? = nil,
        stage: WorkingStage,
        state: WorkingCardState,
        elapsedSeconds: Double,
        doneSummary: String? = nil,
        steps: [WorkingStep] = [],
        streamingText: String? = nil,
        liveHeartbeatLabel: String? = nil,
        note: WorkingNote? = nil,
        details: WorkingDetailPayload? = nil
    ) {
        self.id = id
        self.isPlain = isPlain
        self.botName = isPlain ? nil : botName
        self.botIdentity = isPlain ? nil : (botIdentity ?? botName.map { BotVisualIdentity.derived(from: $0) })
        self.stage = stage
        self.state = state
        self.elapsedSeconds = max(0, elapsedSeconds)
        self.doneSummary = doneSummary
        self.steps = steps
        self.streamingText = streamingText
        let trimmedHeartbeat = liveHeartbeatLabel?.trimmingCharacters(in: .whitespacesAndNewlines)
        self.liveHeartbeatLabel = (trimmedHeartbeat?.isEmpty == false) ? trimmedHeartbeat : nil
        self.note = note
        self.details = details
    }

    public var formattedElapsed: String {
        WorkingElapsedFormatter.format(seconds: elapsedSeconds, showTenths: state == .done)
    }

    public var headerStatusText: String {
        if state == .done {
            return doneSummary ?? Self.defaultDoneSummary(steps: steps, details: details)
        }
        return state.headerStatusLabelKo
    }

    public var effectiveLiveHeartbeatLabel: String {
        liveHeartbeatLabel ?? stage.liveHeartbeatLabelKo
    }

    public var showsLiveHeartbeat: Bool {
        state == .running && stage != .done && !effectiveLiveHeartbeatLabel.isEmpty
    }

    public var showsStepsByDefault: Bool {
        state != .done && !steps.isEmpty
    }

    public var hasExpandableContent: Bool {
        !steps.isEmpty || !(details?.isEmpty ?? true)
    }

    public static func defaultDoneSummary(steps: [WorkingStep], details: WorkingDetailPayload?) -> String {
        let commandCount = steps.filter { $0.kind == .command }.count
        let fileCount = max(details?.readFiles.count ?? 0, steps.filter { $0.kind == .file }.count)
        var parts = ["완료"]
        if commandCount > 0 {
            parts.append("명령 \(commandCount)개")
        }
        if fileCount > 0 {
            parts.append("파일 \(fileCount)개")
        }
        return parts.joined(separator: " · ")
    }
}

public enum WorkingElapsedFormatter {
    public static let lateSilenceThresholdSeconds: TimeInterval = 20

    public static func format(seconds: Double, showTenths: Bool = false) -> String {
        let clamped = max(0, seconds)
        if clamped >= 60 {
            let totalWhole = Int(clamped.rounded(.down))
            let minutes = totalWhole / 60
            let remainder = totalWhole % 60
            return String(format: "%d:%02d", minutes, remainder)
        }
        if showTenths {
            return String(format: "%.1f초", clamped)
        }
        return "\(Int(clamped.rounded(.down)))초"
    }
}

public enum WorkingCopyCatalog {
    public static let stopLabel = "멈추기"
    public static let stopBothLabel = "둘 다 멈추기"
    public static let stopAllLabel = "모두 멈추기"
    public static let retryLabel = "다시 하기"
    public static let showDetailsLabel = "세부 보기"
    public static let hideDetailsLabel = "접기"
    public static let copyLabel = "복사"
    public static let copiedLabel = "복사됨"
    public static let fullCommandHeading = "실행한 명령 — 전체"
    public static let thinkingLegendLabel = "생각"
    public static let commandLegendLabel = "명령"
    public static let writingLegendLabel = "쓰기"

    public static func roomAnsweringCountLabel(_ count: Int) -> String {
        "\(max(0, count))명이 답하는 중"
    }

    public static func roomStopButtonLabel(activeCount: Int) -> String {
        switch activeCount {
        case ...1: return stopLabel
        case 2: return stopBothLabel
        default: return stopAllLabel
        }
    }

    public static func readFilesHeading(_ count: Int) -> String {
        "읽은 파일 \(count)개"
    }

    public static func timeBreakdownHeading(elapsedLabel: String) -> String {
        "\(elapsedLabel)가 어디에 쓰였나"
    }

    public static var allUserFacingStrings: [String] {
        var items: [String] = [
            stopLabel,
            stopBothLabel,
            stopAllLabel,
            retryLabel,
            showDetailsLabel,
            hideDetailsLabel,
            copyLabel,
            copiedLabel,
            fullCommandHeading,
            thinkingLegendLabel,
            commandLegendLabel,
            writingLegendLabel,
            roomAnsweringCountLabel(2),
            readFilesHeading(3),
            timeBreakdownHeading(elapsedLabel: "4.2초"),
            WorkingNote.lateSilence().emphasis ?? "",
            WorkingNote.lateSilence().body,
            WorkingNote.stoppedRepositoryIntact.emphasis ?? "",
            WorkingNote.stoppedRepositoryIntact.body,
            WorkingNote.commandFailed.emphasis ?? "",
            WorkingNote.commandFailed.body
        ]
        items.append(contentsOf: WorkingStage.allCases.map(\.labelKo))
        items.append(contentsOf: WorkingStage.allCases.map(\.liveHeartbeatLabelKo))
        items.append(contentsOf: WorkingStage.allCases.map(\.defaultStepLabelKo))
        items.append(contentsOf: WorkingCardState.allCases.map(\.headerStatusLabelKo))
        return items.filter { !$0.isEmpty }
    }
}

public struct WorkingSpinnerRing: View {
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    private let color: Color
    private let size: CGFloat
    @State private var rotating = false

    public init(color: Color, size: CGFloat = 14) {
        self.color = color
        self.size = size
    }

    public var body: some View {
        Circle()
            .stroke(
                AngularGradient(
                    gradient: Gradient(stops: [
                        .init(color: color, location: 0.0),
                        .init(color: color.opacity(0.35), location: 0.45),
                        .init(color: .clear, location: 0.72),
                        .init(color: .clear, location: 1.0)
                    ]),
                    center: .center
                ),
                style: StrokeStyle(lineWidth: max(1.8, size * 0.16), lineCap: .round)
            )
            .frame(width: size, height: size)
            .rotationEffect(.degrees(rotating ? 360 : 0))
            .onAppear {
                guard !reduceMotion else { return }
                withAnimation(.linear(duration: 0.95).repeatForever(autoreverses: false)) {
                    rotating = true
                }
            }
            .accessibilityHidden(true)
    }
}

public struct WorkingCardView: View {
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    private let model: WorkingCardModel
    private let isInRoom: Bool
    private let onStop: (() -> Void)?
    private let onRetry: (() -> Void)?
    private let onCopyCommand: ((String) -> Void)?
    @State private var isExpanded: Bool
    @State private var copiedFeedback = false

    public init(
        model: WorkingCardModel,
        isInRoom: Bool = false,
        initiallyExpanded: Bool = false,
        onStop: (() -> Void)? = nil,
        onRetry: (() -> Void)? = nil,
        onCopyCommand: ((String) -> Void)? = nil
    ) {
        self.model = model
        self.isInRoom = isInRoom
        self.onStop = onStop
        self.onRetry = onRetry
        self.onCopyCommand = onCopyCommand
        self._isExpanded = State(initialValue: initiallyExpanded)
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let shape = RoundedRectangle(cornerRadius: AgentFlowRadius.lg, style: .continuous)

        VStack(alignment: .leading, spacing: 0) {
            headerSection(palette: palette)

            if shouldShowSteps {
                stepsSection(palette: palette)
            }

            if model.state == .running, let streaming = model.streamingText, !streaming.isEmpty {
                streamingProseSection(streaming, palette: palette)
            }

            if model.showsLiveHeartbeat {
                liveHeartbeatSection(palette: palette)
            }

            if let note = model.note {
                noteSection(note, palette: palette)
            }

            if isExpanded, let details = model.details, !details.isEmpty {
                detailsSection(details, palette: palette)
            }
        }
        .frame(maxWidth: isInRoom ? .infinity : 620, alignment: .leading)
        .background(palette.s1)
        .clipShape(shape)
        .overlay(TopHighlightOverlay(cornerRadius: AgentFlowRadius.lg, color: palette.hl))
        .overlay(shape.strokeBorder(palette.line, lineWidth: AgentFlowBorder.hairline))
        .opacity(model.state == .waiting ? 0.62 : 1.0)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("working-card-\(model.id)")
    }

    private var shouldShowSteps: Bool {
        guard !model.steps.isEmpty else { return false }
        if model.state == .done {
            return isExpanded
        }
        return true
    }

    @ViewBuilder
    private func headerSection(palette: AgentFlowPalette) -> some View {
        let headerBg = headerBackgroundColor(palette: palette)
        let bottomLine = headerBottomBorderColor(palette: palette)
        let botGround = model.state == .done ? palette.sunk : palette.s1

        HStack(spacing: AgentFlowLegacySpace.v9) {
            if !model.isPlain, let botIdentity = model.botIdentity {
                BotCharacterView(
                    identity: botIdentity,
                    state: model.state.botCharacterState,
                    size: 26,
                    groundColor: botGround
                )
            }

            HStack(spacing: AgentFlowLegacySpace.v7) {
                if !model.isPlain, let botName = model.botName, !botName.isEmpty {
                    Text(botName)
                        .font(AgentFlowFont.xxs.weight(.semibold))
                        .foregroundStyle(palette.fg)
                        .lineLimit(1)
                        .truncationMode(.tail)
                }

                if model.state == .done {
                    DsGlyphView(.workingCheck, size: 15, color: palette.done)
                } else if !model.isPlain, model.botName != nil {
                    Text("·")
                        .font(AgentFlowFont.xxs)
                        .foregroundStyle(palette.fg4)
                }

                Text(model.formattedElapsed)
                    .font(model.isPlain ? AgentFlowFont.monoSmall.weight(.semibold) : AgentFlowFont.monoSmall)
                    .foregroundStyle(elapsedColor(palette: palette))
                    .lineLimit(1)
                    .fixedSize()
                    .accessibilityIdentifier("working-card-elapsed")

                Text(model.headerStatusText)
                    .font(AgentFlowFont.xxs.weight(.semibold))
                    .foregroundStyle(statusColor(palette: palette))
                    .lineLimit(1)
                    .truncationMode(.tail)
                    .minimumScaleFactor(0.9)
                    .accessibilityIdentifier("working-card-status")
            }
            .frame(maxWidth: .infinity, alignment: .leading)

            headerActionButton(palette: palette)
        }
        .padding(.horizontal, AgentFlowLegacySpace.v15)
        .padding(.vertical, AgentFlowSpace.u1_5)
        .frame(minHeight: 52)
        .background(headerBg)
        .overlay(alignment: .bottom) {
            if let bottomLine {
                Rectangle().fill(bottomLine).frame(height: AgentFlowBorder.hairline)
            }
        }
    }

    @ViewBuilder
    private func headerActionButton(palette: AgentFlowPalette) -> some View {
        switch model.state {
        case .running:
            if let onStop {
                WorkingCompactButton(
                    title: WorkingCopyCatalog.stopLabel,
                    glyph: .workingStop,
                    isDanger: false,
                    action: onStop
                )
                .accessibilityIdentifier("working-card-stop")
            }
        case .late:
            if let onStop {
                WorkingCompactButton(
                    title: WorkingCopyCatalog.stopLabel,
                    glyph: .workingStop,
                    isDanger: true,
                    action: onStop
                )
                .accessibilityIdentifier("working-card-stop")
            }
        case .stopped, .failed:
            if let onRetry {
                WorkingCompactButton(
                    title: WorkingCopyCatalog.retryLabel,
                    glyph: .workingRetry,
                    isDanger: false,
                    action: onRetry
                )
                .accessibilityIdentifier("working-card-retry")
            }
        case .done:
            if model.hasExpandableContent {
                WorkingCompactButton(
                    title: isExpanded ? WorkingCopyCatalog.hideDetailsLabel : WorkingCopyCatalog.showDetailsLabel,
                    glyph: isExpanded ? .workingChevronUp : .workingChevronDown,
                    isDanger: false
                ) {
                    withAnimation(reduceMotion ? nil : AgentFlowMotion.quickSpring) {
                        isExpanded.toggle()
                    }
                }
                .accessibilityIdentifier("working-card-details-toggle")
            }
        case .waiting:
            if let onStop {
                WorkingCompactButton(
                    title: WorkingCopyCatalog.stopLabel,
                    glyph: .workingStop,
                    isDanger: false,
                    action: onStop
                )
            }
        }
    }

    @ViewBuilder
    private func stepsSection(palette: AgentFlowPalette) -> some View {
        VStack(alignment: .leading, spacing: 0) {
            ForEach(Array(model.steps.enumerated()), id: \.element.id) { index, step in
                if index > 0 {
                    Rectangle().fill(palette.line).frame(height: AgentFlowBorder.hairline)
                }
                stepRow(step, palette: palette)
            }
        }
        .overlay(alignment: .top) {
            Rectangle().fill(palette.line).frame(height: AgentFlowBorder.hairline)
        }
    }

    @ViewBuilder
    private func stepRow(_ step: WorkingStep, palette: AgentFlowPalette) -> some View {
        HStack(spacing: AgentFlowSpace.u2_5) {
            if step.status == .running {
                DsGlyphView(.working, size: 15, color: palette.running)
            } else {
                DsGlyphView(step.kind.glyph, size: 15, color: palette.fg4)
            }

            Text(step.label)
                .font(step.status == .running ? AgentFlowFont.xxs.weight(.semibold) : AgentFlowFont.xxs)
                .foregroundStyle(step.status == .running ? palette.fg : palette.fg2)
                .lineLimit(1)
                .fixedSize(horizontal: true, vertical: false)

            if let detail = step.detail, !detail.isEmpty {
                Text(detail)
                    .font(AgentFlowFont.monoXxs)
                    .foregroundStyle(palette.fg4)
                    .lineLimit(1)
                    .truncationMode(.tail)
                    .frame(maxWidth: .infinity, alignment: .leading)
            } else {
                Spacer(minLength: 0)
            }

            if step.status == .done {
                DsGlyphView(.workingCheck, size: 14, color: palette.done)
            }
        }
        .padding(.horizontal, AgentFlowLegacySpace.v15)
        .padding(.vertical, AgentFlowSpace.u2_5)
        .opacity(step.status == .skipped ? 0.5 : 1.0)
    }

    @ViewBuilder
    private func streamingProseSection(_ text: String, palette: AgentFlowPalette) -> some View {
        let preserved = UnicodeSafeText.preserveTranscriptBlock(text)
        (Text(verbatim: preserved).foregroundStyle(palette.fg2) + Text("\u{200A}\u{258F}").foregroundStyle(palette.ember))
            .font(AgentFlowFont.body)
            .lineSpacing(6)
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(.horizontal, AgentFlowLegacySpace.v15)
            .padding(.vertical, AgentFlowLegacySpace.v13)
            .overlay(alignment: .top) {
                Rectangle().fill(palette.line).frame(height: AgentFlowBorder.hairline)
            }
    }

    @ViewBuilder
    private func liveHeartbeatSection(palette: AgentFlowPalette) -> some View {
        HStack(spacing: AgentFlowSpace.u2_5) {
            WorkingSpinnerRing(color: palette.running, size: 14)
            Text(model.effectiveLiveHeartbeatLabel)
                .font(AgentFlowFont.xxs)
                .foregroundStyle(palette.fg3)
                .lineLimit(2)
                .fixedSize(horizontal: false, vertical: true)
            Spacer(minLength: 0)
        }
        .padding(.horizontal, AgentFlowLegacySpace.v15)
        .padding(.vertical, AgentFlowLegacySpace.v11)
        .overlay(alignment: .top) {
            Rectangle().fill(palette.line).frame(height: AgentFlowBorder.hairline)
        }
        .accessibilityIdentifier("working-card-live-heartbeat")
    }

    @ViewBuilder
    private func noteSection(_ note: WorkingNote, palette: AgentFlowPalette) -> some View {
        HStack(alignment: .top, spacing: AgentFlowSpace.u2_5) {
            DsGlyphView(note.kind.glyph, size: 15, color: noteIconColor(note.kind, palette: palette))
                .padding(.top, AgentFlowLegacySpace.v1)

            noteText(note, palette: palette)
                .font(AgentFlowFont.xxs)
                .lineSpacing(4)
                .frame(maxWidth: .infinity, alignment: .leading)
        }
        .padding(.horizontal, AgentFlowLegacySpace.v15)
        .padding(.vertical, AgentFlowSpace.u3)
        .overlay(alignment: .top) {
            Rectangle().fill(palette.line).frame(height: AgentFlowBorder.hairline)
        }
        .accessibilityIdentifier("working-card-note-\(note.kind.rawValue)")
    }

    private func noteText(_ note: WorkingNote, palette: AgentFlowPalette) -> Text {
        guard let emphasis = note.emphasis, !emphasis.isEmpty else {
            return Text(note.body).foregroundStyle(palette.fg3)
        }
        if note.kind == .info {
            return Text(note.body + " ").foregroundStyle(palette.fg3)
                + Text(emphasis).fontWeight(.semibold).foregroundStyle(palette.fg2)
        }
        return Text(emphasis + " ").fontWeight(.semibold).foregroundStyle(palette.fg2)
            + Text(note.body).foregroundStyle(palette.fg3)
    }

    @ViewBuilder
    private func detailsSection(_ details: WorkingDetailPayload, palette: AgentFlowPalette) -> some View {
        VStack(alignment: .leading, spacing: AgentFlowLegacySpace.v13) {
            if let command = details.fullCommand, !command.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                VStack(alignment: .leading, spacing: AgentFlowLegacySpace.v7) {
                    Text(WorkingCopyCatalog.fullCommandHeading)
                        .font(AgentFlowFont.xxxs.weight(.bold))
                        .tracking(0.8)
                        .foregroundStyle(palette.fg4)

                    HStack(alignment: .top, spacing: AgentFlowSpace.u2_5) {
                        Text(verbatim: UnicodeSafeText.preserveTranscriptBlock(command))
                            .font(AgentFlowFont.monoXxs)
                            .foregroundStyle(palette.fg2)
                            .lineSpacing(4)
                            .frame(maxWidth: .infinity, alignment: .leading)
                            .textSelection(.enabled)

                        WorkingCompactButton(
                            title: copiedFeedback ? WorkingCopyCatalog.copiedLabel : WorkingCopyCatalog.copyLabel,
                            glyph: copiedFeedback ? .workingCheck : .workingCopy,
                            isDanger: false
                        ) {
                            copyCommandToClipboard(command)
                            onCopyCommand?(command)
                            copiedFeedback = true
                            Task { @MainActor in
                                try? await Task.sleep(for: .seconds(1.5))
                                copiedFeedback = false
                            }
                        }
                        .accessibilityIdentifier("working-card-copy-command")
                    }
                    .padding(.horizontal, AgentFlowLegacySpace.v13)
                    .padding(.vertical, AgentFlowLegacySpace.v11)
                    .background(RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous).fill(palette.sunk))
                    .overlay(RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous).strokeBorder(palette.line, lineWidth: AgentFlowBorder.hairline))
                }
            }

            if !details.readFiles.isEmpty {
                VStack(alignment: .leading, spacing: AgentFlowLegacySpace.v7) {
                    Text(WorkingCopyCatalog.readFilesHeading(details.readFiles.count))
                        .font(AgentFlowFont.xxxs.weight(.bold))
                        .tracking(0.8)
                        .foregroundStyle(palette.fg4)

                    VStack(alignment: .leading, spacing: AgentFlowSpace.u1_5) {
                        ForEach(details.readFiles) { file in
                            HStack(spacing: AgentFlowLegacySpace.v9) {
                                DsGlyphView(.workingFolder, size: 14, color: palette.fg4)
                                Text(file.path)
                                    .font(AgentFlowFont.monoXxs)
                                    .foregroundStyle(palette.fg3)
                                    .lineLimit(1)
                                    .truncationMode(.middle)
                                Spacer(minLength: AgentFlowSpace.u2)
                                Text(file.lineCountLabelKo)
                                    .font(AgentFlowFont.monoXxs)
                                    .foregroundStyle(palette.fg4)
                            }
                        }
                    }
                }
            }

            if let breakdown = details.timeBreakdown, breakdown.isDisplayable {
                VStack(alignment: .leading, spacing: AgentFlowLegacySpace.v7) {
                    Text(WorkingCopyCatalog.timeBreakdownHeading(elapsedLabel: model.formattedElapsed))
                        .font(AgentFlowFont.xxxs.weight(.bold))
                        .tracking(0.8)
                        .foregroundStyle(palette.fg4)

                    WorkingTimeSplitBar(breakdown: breakdown, palette: palette)

                    AgentFlowWrapLayout(spacing: AgentFlowSpace.u3_5) {
                        legendItem(
                            color: palette.agentColor(index: 2),
                            label: WorkingCopyCatalog.thinkingLegendLabel,
                            seconds: breakdown.thinkingSeconds,
                            palette: palette
                        )
                        legendItem(
                            color: palette.agentColor(index: 5),
                            label: WorkingCopyCatalog.commandLegendLabel,
                            seconds: breakdown.commandSeconds,
                            palette: palette
                        )
                        legendItem(
                            color: palette.ember,
                            label: WorkingCopyCatalog.writingLegendLabel,
                            seconds: breakdown.writingSeconds,
                            palette: palette
                        )
                    }
                    .padding(.top, AgentFlowSpace.u0_5)
                }
            }
        }
        .padding(.horizontal, AgentFlowLegacySpace.v15)
        .padding(.vertical, AgentFlowLegacySpace.v13)
        .overlay(alignment: .top) {
            Rectangle().fill(palette.line).frame(height: AgentFlowBorder.hairline)
        }
        .accessibilityIdentifier("working-card-details")
    }

    @ViewBuilder
    private func legendItem(color: Color, label: String, seconds: Double, palette: AgentFlowPalette) -> some View {
        HStack(spacing: AgentFlowSpace.u1_5) {
            Circle()
                .fill(color)
                .frame(width: 8, height: 8)
            Text("\(label) \(WorkingElapsedFormatter.format(seconds: seconds, showTenths: true))")
                .font(AgentFlowFont.xxxs)
                .foregroundStyle(palette.fg4)
        }
    }

    private func headerBackgroundColor(palette: AgentFlowPalette) -> Color {
        switch model.state {
        case .late: return palette.needs.opacity(0.10)
        case .failed: return palette.failed.opacity(0.10)
        case .done: return palette.sunk
        case .running, .waiting, .stopped: return palette.s1
        }
    }

    private func headerBottomBorderColor(palette: AgentFlowPalette) -> Color? {
        switch model.state {
        case .late: return palette.needs.opacity(0.28)
        case .failed: return palette.failed.opacity(0.28)
        default: return nil
        }
    }

    private func elapsedColor(palette: AgentFlowPalette) -> Color {
        switch model.state {
        case .late: return palette.needs
        default: return model.isPlain ? palette.fg2 : palette.fg3
        }
    }

    private func statusColor(palette: AgentFlowPalette) -> Color {
        switch model.state {
        case .late: return palette.needs
        case .stopped, .waiting: return palette.fg3
        case .failed: return palette.failed
        case .running, .done: return palette.fg2
        }
    }

    private func noteIconColor(_ kind: WorkingNoteKind, palette: AgentFlowPalette) -> Color {
        switch kind {
        case .warn: return palette.needs
        case .bad: return palette.failed
        case .info: return palette.fg4
        }
    }

    private func copyCommandToClipboard(_ text: String) {
        #if canImport(UIKit)
        UIPasteboard.general.string = text
        #elseif canImport(AppKit)
        NSPasteboard.general.clearContents()
        NSPasteboard.general.setString(text, forType: .string)
        #endif
    }
}

public struct WorkingRoomStackView: View {
    @Environment(\.colorScheme) private var colorScheme
    private let roomName: String
    private let entries: [WorkingCardModel]
    private let onStopAll: (() -> Void)?
    private let onStopEntry: ((String) -> Void)?
    private let onRetryEntry: ((String) -> Void)?
    private let onCopyCommand: ((String) -> Void)?

    public init(
        roomName: String,
        entries: [WorkingCardModel],
        onStopAll: (() -> Void)? = nil,
        onStopEntry: ((String) -> Void)? = nil,
        onRetryEntry: ((String) -> Void)? = nil,
        onCopyCommand: ((String) -> Void)? = nil
    ) {
        self.roomName = roomName
        self.entries = entries
        self.onStopAll = onStopAll
        self.onStopEntry = onStopEntry
        self.onRetryEntry = onRetryEntry
        self.onCopyCommand = onCopyCommand
    }

    public var activeCount: Int {
        entries.filter { $0.state.isActive }.count
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let isDark = colorScheme == .dark
        let shape = RoundedRectangle(cornerRadius: AgentFlowRadius.xl, style: .continuous)

        VStack(alignment: .leading, spacing: 0) {
            HStack(spacing: AgentFlowSpace.u2_5) {
                Text(roomName)
                    .font(AgentFlowFont.xxs.weight(.semibold))
                    .foregroundStyle(palette.fg)
                    .lineLimit(1)
                    .truncationMode(.tail)

                if activeCount > 0 {
                    HStack(spacing: AgentFlowLegacySpace.v7) {
                        WorkingSpinnerRing(color: palette.running, size: 12)
                        Text(WorkingCopyCatalog.roomAnsweringCountLabel(activeCount))
                            .font(AgentFlowFont.xxxs.weight(.semibold))
                            .foregroundStyle(palette.badgeTextColor(for: .running, isDark: isDark))
                            .lineLimit(1)
                    }
                    .padding(.horizontal, AgentFlowSpace.u2_5)
                    .padding(.vertical, AgentFlowLegacySpace.v3)
                    .background(Capsule(style: .continuous).fill(palette.running.opacity(0.13)))
                    .overlay(Capsule(style: .continuous).strokeBorder(palette.running.opacity(0.38), lineWidth: AgentFlowBorder.hairline))
                }

                Spacer(minLength: AgentFlowSpace.u1)

                if activeCount > 0, let onStopAll {
                    WorkingCompactButton(
                        title: WorkingCopyCatalog.roomStopButtonLabel(activeCount: activeCount),
                        glyph: .workingStop,
                        isDanger: false,
                        action: onStopAll
                    )
                    .accessibilityIdentifier("working-room-stop-all")
                }
            }
            .padding(.horizontal, AgentFlowSpace.u4)
            .padding(.vertical, AgentFlowSpace.u1_5)
            .frame(minHeight: 50)
            .background(palette.s1)
            .overlay(alignment: .bottom) {
                Rectangle().fill(palette.line).frame(height: AgentFlowBorder.hairline)
            }

            VStack(alignment: .leading, spacing: AgentFlowSpace.u3_5) {
                ForEach(entries) { entry in
                    WorkingCardView(
                        model: entry,
                        isInRoom: true,
                        onStop: onStopEntry.map { handler in { handler(entry.id) } },
                        onRetry: onRetryEntry.map { handler in { handler(entry.id) } },
                        onCopyCommand: onCopyCommand
                    )
                }
            }
            .padding(AgentFlowSpace.u4)
        }
        .background(palette.sunk)
        .clipShape(shape)
        .overlay(shape.strokeBorder(palette.line, lineWidth: AgentFlowBorder.hairline))
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("working-room-stack")
    }
}

private struct WorkingCompactButton: View {
    @Environment(\.colorScheme) private var colorScheme
    let title: String
    let glyph: DsGlyph
    let isDanger: Bool
    let action: () -> Void

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let shape = RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous)
        let foreground = isDanger ? palette.failed : palette.fg
        let fill = isDanger ? palette.failed.opacity(0.14) : palette.s2
        let border = isDanger ? palette.failed.opacity(0.38) : palette.line2

        Button(action: action) {
            HStack(spacing: AgentFlowLegacySpace.v5) {
                DsGlyphView(glyph, size: AgentFlowComponentSize.iconSm, color: foreground)
                Text(title)
                    .font(AgentFlowFont.xxs.weight(.semibold))
                    .foregroundStyle(foreground)
                    .lineLimit(1)
                    .fixedSize()
            }
            .padding(.horizontal, AgentFlowSpace.u2_5)
            .frame(minHeight: 28)
            .background(shape.fill(fill))
            .overlay {
                if !isDanger {
                    TopHighlightOverlay(cornerRadius: AgentFlowRadius.md, color: palette.hl)
                }
            }
            .overlay(shape.strokeBorder(border, lineWidth: AgentFlowBorder.hairline))
            .frame(minHeight: 44)
            .contentShape(Rectangle())
        }
        .buttonStyle(TactilePillButtonStyle())
    }
}

private struct WorkingTimeSplitBar: View {
    let breakdown: WorkingTimeBreakdown
    let palette: AgentFlowPalette

    var body: some View {
        GeometryReader { geometry in
            let total = max(0.001, breakdown.totalSeconds)
            let thinkWidth = geometry.size.width * (breakdown.thinkingSeconds / total)
            let commandWidth = geometry.size.width * (breakdown.commandSeconds / total)
            let writeWidth = max(0, geometry.size.width - thinkWidth - commandWidth)

            HStack(spacing: 0) {
                if breakdown.thinkingSeconds > 0 {
                    Rectangle()
                        .fill(palette.agentColor(index: 2))
                        .frame(width: thinkWidth)
                }
                if breakdown.commandSeconds > 0 {
                    Rectangle()
                        .fill(palette.agentColor(index: 5))
                        .frame(width: commandWidth)
                }
                if breakdown.writingSeconds > 0 {
                    Rectangle()
                        .fill(palette.ember)
                        .frame(width: writeWidth)
                }
            }
            .clipShape(RoundedRectangle(cornerRadius: AgentFlowRadius.sm, style: .continuous))
        }
        .frame(height: 7)
        .accessibilityHidden(true)
    }
}
