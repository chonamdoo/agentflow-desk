import AgentFlowDomain
import SwiftUI

public enum NaraApprovalWarningKind: String, Sendable, Equatable, Hashable {
    case securityWarning
    case hiddenCharacters
    case taintedInput
    case emptyPlanBlocked
}

public struct NaraApprovalWarningReason: Identifiable, Sendable, Equatable, Hashable {
    public let id: String
    public let kind: NaraApprovalWarningKind
    public let title: String
    public let summary: String
    public let rawText: String?
    public let hiddenCharacterCount: Int
    public let annotatedText: String?

    public init(
        kind: NaraApprovalWarningKind,
        title: String,
        summary: String,
        rawText: String? = nil,
        hiddenCharacterCount: Int = 0,
        annotatedText: String? = nil
    ) {
        self.kind = kind
        self.title = title.trimmingCharacters(in: .whitespacesAndNewlines)
        self.summary = summary.trimmingCharacters(in: .whitespacesAndNewlines)
        let cleanRaw = rawText?.trimmingCharacters(in: .whitespacesAndNewlines)
        self.rawText = (cleanRaw?.isEmpty == false) ? rawText : nil
        self.hiddenCharacterCount = max(0, hiddenCharacterCount)
        self.annotatedText = annotatedText
        self.id = "\(kind.rawValue)|\(self.title)|\(self.summary)|\(self.rawText ?? "")"
    }
}

public struct NaraApprovalWarningModel: Identifiable, Sendable, Equatable {
    public let requestId: String
    public let reasons: [NaraApprovalWarningReason]
    public let reviewActionLabel: String?
    public let accessibilityIdentifier: String

    public var id: String { requestId }

    public init(
        requestId: String,
        reasons: [NaraApprovalWarningReason],
        reviewActionLabel: String? = nil,
        accessibilityIdentifier: String = "nara-approval-warning-slot"
    ) {
        self.requestId = requestId
        var seen = Set<String>()
        var deduplicated: [NaraApprovalWarningReason] = []
        for reason in reasons {
            if seen.insert(reason.id).inserted {
                deduplicated.append(reason)
            }
        }
        self.reasons = deduplicated
        self.reviewActionLabel = reviewActionLabel
        self.accessibilityIdentifier = accessibilityIdentifier
    }

    public var isEmpty: Bool {
        reasons.isEmpty
    }

    public var totalHiddenCharacterCount: Int {
        reasons.reduce(0) { $0 + $1.hiddenCharacterCount }
    }

    public var headlineKo: String {
        if reasons.count == 1, let first = reasons.first {
            return first.title
        }
        return "승인 전 보안 경고 \(reasons.count)건"
    }
}

public struct NaraApprovalWarningSlot: View {
    @Environment(\.colorScheme) private var colorScheme
    private let model: NaraApprovalWarningModel
    private let onReview: (() -> Void)?
    @State private var expandedReasonIds: Set<String> = []

    public init(
        model: NaraApprovalWarningModel,
        onReview: (() -> Void)? = nil
    ) {
        self.model = model
        self.onReview = onReview
    }

    public var body: some View {
        if !model.isEmpty {
            let palette = AgentFlowPalette.resolved(for: colorScheme)
            let shape = RoundedRectangle(cornerRadius: AgentFlowRadius.lg, style: .continuous)
            VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                HStack(alignment: .top, spacing: AgentFlowSpace.u2) {
                    Image(systemName: "exclamationmark.triangle.fill")
                        .font(.system(size: AgentFlowComponentSize.iconMd, weight: .semibold))
                        .foregroundStyle(palette.amb)
                        .frame(width: AgentFlowComponentSize.iconLg, height: AgentFlowComponentSize.iconLg)
                        .accessibilityHidden(true)
                    VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
                        Text(verbatim: model.headlineKo)
                            .font(AgentFlowFont.ui.weight(.semibold))
                            .foregroundStyle(palette.fg)
                            .fixedSize(horizontal: false, vertical: true)
                        ForEach(model.reasons) { reason in
                            reasonBlock(reason, palette: palette)
                        }
                    }
                    .frame(maxWidth: .infinity, alignment: .leading)
                }

                if let reviewLabel = model.reviewActionLabel, !reviewLabel.isEmpty, let onReview {
                    Button(reviewLabel, action: onReview)
                        .buttonStyle(SurfaceSecondaryButtonStyle(fillsWidth: false))
                        .accessibilityIdentifier("\(model.accessibilityIdentifier)-review")
                }
            }
            .padding(AgentFlowSpace.u3)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(shape.fill(palette.ambs))
            .overlay(shape.strokeBorder(palette.line2, lineWidth: AgentFlowBorder.hairline))
            .accessibilityElement(children: .contain)
            .accessibilityIdentifier(model.accessibilityIdentifier)
        }
    }

    @ViewBuilder
    private func reasonBlock(_ reason: NaraApprovalWarningReason, palette: AgentFlowPalette) -> some View {
        let isExpanded = expandedReasonIds.contains(reason.id)
        let displayRaw = reason.annotatedText ?? reason.rawText
        let needsExpansion = (displayRaw?.count ?? 0) > 160 || (displayRaw?.contains("\n") == true)
        VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
            if model.reasons.count > 1 && !reason.title.isEmpty {
                Text(verbatim: reason.title)
                    .font(AgentFlowFont.xxs.weight(.semibold))
                    .foregroundStyle(palette.fg)
                    .fixedSize(horizontal: false, vertical: true)
            }
            if !reason.summary.isEmpty {
                Text(verbatim: reason.summary)
                    .font(AgentFlowFont.xxs)
                    .foregroundStyle(palette.fg2)
                    .fixedSize(horizontal: false, vertical: true)
            }
            if reason.kind != .hiddenCharacters && reason.hiddenCharacterCount > 0 {
                Text(verbatim: "숨은 제어·방향 문자 \(reason.hiddenCharacterCount)개를 코드로 표시했어요.")
                    .font(AgentFlowFont.xxxs.weight(.medium))
                    .foregroundStyle(palette.amb)
                    .fixedSize(horizontal: false, vertical: true)
            }
            if let displayRaw, !displayRaw.isEmpty {
                if !needsExpansion || isExpanded {
                    Text(verbatim: displayRaw)
                        .font(AgentFlowFont.monoSmall)
                        .foregroundStyle(palette.fg)
                        .fixedSize(horizontal: false, vertical: true)
                        .textSelection(.enabled)
                }
                if needsExpansion {
                    Button(isExpanded ? "경고 원문 접기" : "경고 원문 펼치기") {
                        if isExpanded {
                            expandedReasonIds.remove(reason.id)
                        } else {
                            expandedReasonIds.insert(reason.id)
                        }
                    }
                    .font(AgentFlowFont.xxs.weight(.semibold))
                    .foregroundStyle(palette.fg)
                    .frame(minHeight: AgentFlowComponentSize.controlMd, alignment: .leading)
                    .buttonStyle(.plain)
                    .accessibilityIdentifier("\(model.accessibilityIdentifier)-expand-\(reason.kind.rawValue)")
                }
            }
        }
    }
}

public struct NaraPmTaskRowModel: Identifiable, Sendable, Equatable {
    public let id: String
    public let title: String
    public let statusLabel: String
    public let statusTone: StatusTone
    public let summary: String?
    public let isActive: Bool
    public let isCompactTouch: Bool
    public let accessibilityIdentifier: String?
    public let statusAccessibilityIdentifier: String?

    public init(
        id: String,
        title: String,
        statusLabel: String,
        statusTone: StatusTone,
        summary: String? = nil,
        isActive: Bool = false,
        isCompactTouch: Bool = true,
        accessibilityIdentifier: String? = nil,
        statusAccessibilityIdentifier: String? = nil
    ) {
        self.id = id
        self.title = title
        self.statusLabel = statusLabel
        self.statusTone = statusTone
        let cleanSummary = summary?.trimmingCharacters(in: .whitespacesAndNewlines)
        self.summary = (cleanSummary?.isEmpty == false) ? cleanSummary : nil
        self.isActive = isActive
        self.isCompactTouch = isCompactTouch
        self.accessibilityIdentifier = accessibilityIdentifier
        self.statusAccessibilityIdentifier = statusAccessibilityIdentifier
    }
}

public struct NaraPmTaskRowView: View {
    @Environment(\.colorScheme) private var colorScheme
    private let model: NaraPmTaskRowModel
    private let onOpenDetail: () -> Void

    public init(
        model: NaraPmTaskRowModel,
        onOpenDetail: @escaping () -> Void
    ) {
        self.model = model
        self.onOpenDetail = onOpenDetail
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        Button(action: onOpenDetail) {
            VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
                HStack(alignment: .firstTextBaseline, spacing: AgentFlowSpace.u2) {
                    Text(verbatim: model.title)
                        .font(AgentFlowFont.ui.weight(.semibold))
                        .foregroundStyle(palette.fg)
                        .lineLimit(1)
                        .truncationMode(.tail)
                    Spacer(minLength: AgentFlowSpace.u2)
                    Text(verbatim: model.statusLabel)
                        .font(AgentFlowFont.xxs.weight(.medium))
                        .foregroundStyle(statusColor(model.statusTone, palette: palette))
                        .fixedSize()
                        .accessibilityIdentifier(model.statusAccessibilityIdentifier ?? "pm-work-task-status-\(model.id)")
                }
                if let summary = model.summary {
                    Text(verbatim: summary)
                        .font(AgentFlowFont.xxs.monospacedDigit())
                        .foregroundStyle(palette.fg3)
                        .lineLimit(2)
                        .multilineTextAlignment(.leading)
                        .frame(maxWidth: .infinity, alignment: .leading)
                }
            }
            .padding(.horizontal, AgentFlowSpace.u2)
            .padding(.vertical, model.isCompactTouch ? AgentFlowSpace.u3 : AgentFlowSpace.u2_5)
            .frame(maxWidth: .infinity, minHeight: model.isCompactTouch ? AgentFlowComponentSize.controlMd : AgentFlowSpace.u7, alignment: .leading)
            .background(model.isActive ? palette.sel : Color.clear)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityIdentifier(model.accessibilityIdentifier ?? "pm-work-task-row-\(model.id)")
    }

    private func statusColor(_ tone: StatusTone, palette: AgentFlowPalette) -> Color {
        switch tone {
        case .needs: return palette.amb
        case .running: return palette.fg
        case .done: return palette.done
        case .failed: return palette.failed
        default: return palette.fg3
        }
    }
}

public struct NaraConfirmDangerFact: Identifiable, Sendable, Equatable {
    public let id: String
    public let label: String
    public let value: String
    public let isMonospaced: Bool

    public init(
        id: String? = nil,
        label: String,
        value: String,
        isMonospaced: Bool = false
    ) {
        self.id = id ?? "\(label)|\(value)"
        self.label = label
        self.value = value
        self.isMonospaced = isMonospaced
    }
}

public struct NaraConfirmDangerModel: Identifiable, Sendable, Equatable {
    public let id: String
    public let title: String
    public let summary: String?
    public let facts: [NaraConfirmDangerFact]
    public let warningSummary: String?
    public let confirmLabel: String
    public let cancelLabel: String
    public let canConfirm: Bool
    public let confirmIdentifier: String
    public let cancelIdentifier: String

    public init(
        id: String,
        title: String,
        summary: String? = nil,
        facts: [NaraConfirmDangerFact] = [],
        warningSummary: String? = nil,
        confirmLabel: String,
        cancelLabel: String,
        canConfirm: Bool = true,
        confirmIdentifier: String = "nara-confirm-danger-confirm",
        cancelIdentifier: String = "nara-confirm-danger-cancel"
    ) {
        self.id = id
        self.title = title
        let cleanSummary = summary?.trimmingCharacters(in: .whitespacesAndNewlines)
        self.summary = (cleanSummary?.isEmpty == false) ? cleanSummary : nil
        self.facts = facts
        let cleanWarning = warningSummary?.trimmingCharacters(in: .whitespacesAndNewlines)
        self.warningSummary = (cleanWarning?.isEmpty == false) ? cleanWarning : nil
        self.confirmLabel = confirmLabel
        self.cancelLabel = cancelLabel
        self.canConfirm = canConfirm
        self.confirmIdentifier = confirmIdentifier
        self.cancelIdentifier = cancelIdentifier
    }
}

public struct NaraConfirmDangerView: View {
    @Environment(\.colorScheme) private var colorScheme
    @AccessibilityFocusState private var cancelFocused: Bool
    @State private var initialFocusApplied = false
    private let model: NaraConfirmDangerModel
    private let onConfirm: () -> Void
    private let onCancel: () -> Void

    public init(
        model: NaraConfirmDangerModel,
        onConfirm: @escaping () -> Void,
        onCancel: @escaping () -> Void
    ) {
        self.model = model
        self.onConfirm = onConfirm
        self.onCancel = onCancel
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
            ViewThatFits(in: .vertical) {
                detailsContent(palette: palette)
                ScrollView {
                    detailsContent(palette: palette)
                }
                .scrollBounceBehavior(.basedOnSize)
            }

            ViewThatFits(in: .horizontal) {
                HStack(spacing: AgentFlowSpace.u2) {
                    cancelButton
                    confirmButton
                }
                VStack(spacing: AgentFlowSpace.u2) {
                    confirmButton
                    cancelButton
                }
            }
        }
        .padding(AgentFlowSpace.u4)
        .frame(maxWidth: .infinity, alignment: .leading)
        .naraDialogSurface(scheme: colorScheme)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("nara-confirm-danger-\(model.id)")
        .onAppear {
            guard !initialFocusApplied else { return }
            initialFocusApplied = true
            cancelFocused = true
        }
    }

    @ViewBuilder
    private func detailsContent(palette: AgentFlowPalette) -> some View {
        VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
            Text(verbatim: model.title)
                .font(AgentFlowFont.h2)
                .foregroundStyle(palette.fg)
                .fixedSize(horizontal: false, vertical: true)
                .accessibilityAddTraits(.isHeader)

            if let summary = model.summary {
                Text(verbatim: summary)
                    .font(AgentFlowFont.body)
                    .foregroundStyle(palette.fg2)
                    .fixedSize(horizontal: false, vertical: true)
            }

            if let warningSummary = model.warningSummary {
                NaraNote(message: warningSummary, tone: .warning)
            }

            if !model.facts.isEmpty {
                VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                    ForEach(model.facts) { fact in
                        VStack(alignment: .leading, spacing: AgentFlowSpace.u0_5) {
                            Text(verbatim: fact.label)
                                .font(AgentFlowFont.xxxs.weight(.semibold))
                                .foregroundStyle(palette.fg3)
                            Text(verbatim: fact.value)
                                .font(fact.isMonospaced ? AgentFlowFont.mono : AgentFlowFont.ui)
                                .foregroundStyle(palette.fg)
                                .fixedSize(horizontal: false, vertical: true)
                                .textSelection(.enabled)
                        }
                    }
                }
                .padding(.vertical, AgentFlowSpace.u1)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    private var confirmButton: some View {
        Button(model.confirmLabel, action: onConfirm)
            .buttonStyle(AchromaticPrimaryButtonStyle())
            .disabled(!model.canConfirm)
            .accessibilityIdentifier(model.confirmIdentifier)
    }

    private var cancelButton: some View {
        Button(model.cancelLabel, action: onCancel)
            .buttonStyle(SurfaceSecondaryButtonStyle())
            .keyboardShortcut(.cancelAction)
            .accessibilityFocused($cancelFocused)
            .accessibilityIdentifier(model.cancelIdentifier)
    }
}

public struct NaraThreadScheduleRowModel: Identifiable, Sendable, Equatable {
    public let id: String
    public let name: String
    public let statusLabel: String
    public let statusTone: StatusTone
    public let timingSummary: String?
    public let lastRunResult: String?
    public let lastRunIsError: Bool
    public let isEnabled: Bool
    public let canEdit: Bool
    public let canRunNow: Bool
    public let canToggle: Bool
    public let isBusy: Bool

    public init(
        id: String,
        name: String,
        statusLabel: String,
        statusTone: StatusTone,
        timingSummary: String? = nil,
        lastRunResult: String? = nil,
        lastRunIsError: Bool = false,
        isEnabled: Bool,
        canEdit: Bool = false,
        canRunNow: Bool = false,
        canToggle: Bool = false,
        isBusy: Bool = false
    ) {
        self.id = id
        self.name = name
        self.statusLabel = statusLabel
        self.statusTone = statusTone
        let cleanTiming = timingSummary?.trimmingCharacters(in: .whitespacesAndNewlines)
        self.timingSummary = (cleanTiming?.isEmpty == false) ? cleanTiming : nil
        let cleanLast = lastRunResult?.trimmingCharacters(in: .whitespacesAndNewlines)
        self.lastRunResult = (cleanLast?.isEmpty == false) ? cleanLast : nil
        self.lastRunIsError = lastRunIsError
        self.isEnabled = isEnabled
        self.canEdit = canEdit
        self.canRunNow = canRunNow
        self.canToggle = canToggle
        self.isBusy = isBusy
    }
}

public struct NaraThreadScheduleRowView: View {
    @Environment(\.colorScheme) private var colorScheme
    private let model: NaraThreadScheduleRowModel
    private let onEdit: (() -> Void)?
    private let onRunNow: (() -> Void)?
    private let onToggle: ((Bool) -> Void)?

    public init(
        model: NaraThreadScheduleRowModel,
        onEdit: (() -> Void)? = nil,
        onRunNow: (() -> Void)? = nil,
        onToggle: ((Bool) -> Void)? = nil
    ) {
        self.model = model
        self.onEdit = onEdit
        self.onRunNow = onRunNow
        self.onToggle = onToggle
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        VStack(alignment: .leading, spacing: AgentFlowSpace.u1_5) {
            HStack(alignment: .center, spacing: AgentFlowSpace.u2) {
                VStack(alignment: .leading, spacing: AgentFlowSpace.u0_5) {
                    HStack(spacing: AgentFlowSpace.u2) {
                        Text(verbatim: model.name)
                            .font(AgentFlowFont.ui.weight(.semibold))
                            .foregroundStyle(palette.fg)
                            .lineLimit(1)
                            .truncationMode(.tail)
                        Text(verbatim: model.statusLabel)
                            .font(AgentFlowFont.xxxs.weight(.medium))
                            .foregroundStyle(statusColor(model.statusTone, palette: palette))
                            .fixedSize()
                    }
                    if let timingSummary = model.timingSummary {
                        Text(verbatim: timingSummary)
                            .font(AgentFlowFont.xxs)
                            .foregroundStyle(palette.fg3)
                            .lineLimit(2)
                    }
                }
                Spacer(minLength: AgentFlowSpace.u2)
                if model.canToggle, let onToggle {
                    Toggle(
                        "\(model.name) 켜기",
                        isOn: Binding(
                            get: { model.isEnabled },
                            set: { next in
                                if next != model.isEnabled {
                                    onToggle(next)
                                }
                            }
                        )
                    )
                    .labelsHidden()
                    .disabled(model.isBusy)
                    .accessibilityIdentifier(model.isEnabled ? "overview-schedule-pause-\(model.id)" : "overview-schedule-resume-\(model.id)")
                }
            }

            if let lastRunResult = model.lastRunResult {
                Text(verbatim: lastRunResult)
                    .font(AgentFlowFont.xxxs)
                    .foregroundStyle(model.lastRunIsError ? palette.failed : palette.fg3)
                    .fixedSize(horizontal: false, vertical: true)
            }

            if (model.canEdit && onEdit != nil) || (model.canRunNow && onRunNow != nil) {
                HStack(spacing: AgentFlowSpace.u3) {
                    if model.canEdit, let onEdit {
                        Button("편집", action: onEdit)
                            .buttonStyle(.plain)
                            .font(AgentFlowFont.xxs.weight(.medium))
                            .foregroundStyle(palette.fg2)
                            .frame(minHeight: AgentFlowComponentSize.controlMd)
                            .disabled(model.isBusy)
                            .accessibilityIdentifier("overview-schedule-edit-\(model.id)")
                    }
                    if model.canRunNow, let onRunNow {
                        Button("지금 실행", action: onRunNow)
                            .buttonStyle(.plain)
                            .font(AgentFlowFont.xxs.weight(.semibold))
                            .foregroundStyle(palette.running)
                            .frame(minHeight: AgentFlowComponentSize.controlMd)
                            .disabled(model.isBusy)
                            .accessibilityIdentifier("overview-schedule-run-\(model.id)")
                    }
                    Spacer(minLength: 0)
                }
            }
        }
        .padding(.vertical, AgentFlowSpace.u2_5)
        .frame(maxWidth: .infinity, alignment: .leading)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("nara-thread-schedule-row-\(model.id)")
    }

    private func statusColor(_ tone: StatusTone, palette: AgentFlowPalette) -> Color {
        switch tone {
        case .done: return palette.done
        case .failed: return palette.failed
        case .needs: return palette.amb
        case .running: return palette.running
        default: return palette.fg3
        }
    }
}

public struct NaraAttentionToastModel: Identifiable, Sendable, Equatable {
    public let targetId: String
    public let title: String
    public let summary: String?
    public let hasSecurityWarning: Bool
    public let hiddenCharacterCount: Int
    public let openLabel: String
    public let dismissLabel: String
    public let accessibilityIdentifier: String

    public var id: String { targetId }

    public init(
        targetId: String,
        title: String,
        summary: String? = nil,
        hasSecurityWarning: Bool = false,
        hiddenCharacterCount: Int = 0,
        openLabel: String = "열기",
        dismissLabel: String = "닫기",
        accessibilityIdentifier: String = "nara-attention-toast"
    ) {
        self.targetId = targetId
        self.title = title.trimmingCharacters(in: .whitespacesAndNewlines)
        let compactSummary = summary?
            .replacingOccurrences(of: "\n", with: " ")
            .trimmingCharacters(in: .whitespacesAndNewlines)
        self.summary = (compactSummary?.isEmpty == false) ? compactSummary : nil
        self.hasSecurityWarning = hasSecurityWarning
        self.hiddenCharacterCount = max(0, hiddenCharacterCount)
        self.openLabel = openLabel
        self.dismissLabel = dismissLabel
        self.accessibilityIdentifier = accessibilityIdentifier
    }

    public var resolvedShortLine: String? {
        var parts: [String] = []
        if hasSecurityWarning {
            parts.append("보안 경고 포함")
        }
        if hiddenCharacterCount > 0 {
            parts.append("숨은 문자 \(hiddenCharacterCount)개")
        }
        if let summary, !summary.isEmpty {
            parts.append(summary)
        }
        return parts.isEmpty ? nil : parts.joined(separator: " · ")
    }
}

public struct NaraAttentionToastView: View {
    @Environment(\.colorScheme) private var colorScheme
    private let model: NaraAttentionToastModel
    private let onOpen: () -> Void
    private let onDismiss: () -> Void

    public init(
        model: NaraAttentionToastModel,
        onOpen: @escaping () -> Void,
        onDismiss: @escaping () -> Void
    ) {
        self.model = model
        self.onOpen = onOpen
        self.onDismiss = onDismiss
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let isDark = colorScheme == .dark
        let elevation = AgentFlowElevation.lift2
        let shape = RoundedRectangle(cornerRadius: AgentFlowRadius.lg, style: .continuous)
        HStack(spacing: AgentFlowSpace.u2) {
            if model.hasSecurityWarning || model.hiddenCharacterCount > 0 {
                Image(systemName: "exclamationmark.triangle.fill")
                    .font(.system(size: AgentFlowComponentSize.iconMd, weight: .semibold))
                    .foregroundStyle(palette.amb)
                    .accessibilityHidden(true)
            }
            VStack(alignment: .leading, spacing: AgentFlowSpace.u0_5) {
                Text(verbatim: model.title)
                    .font(AgentFlowFont.ui.weight(.semibold))
                    .foregroundStyle(palette.fg)
                    .lineLimit(1)
                    .truncationMode(.tail)
                if let shortLine = model.resolvedShortLine {
                    Text(verbatim: shortLine)
                        .font(AgentFlowFont.xxs)
                        .foregroundStyle(model.hasSecurityWarning ? palette.amb : palette.fg2)
                        .lineLimit(1)
                        .truncationMode(.tail)
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)

            Button(model.openLabel, action: onOpen)
                .font(AgentFlowFont.xxs.weight(.semibold))
                .foregroundStyle(palette.fg)
                .padding(.horizontal, AgentFlowSpace.u2_5)
                .frame(minWidth: AgentFlowLayout.controlMinHeight, minHeight: AgentFlowLayout.controlMinHeight)
                .background(RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous).fill(palette.s2))
                .buttonStyle(.plain)
                .accessibilityIdentifier("\(model.accessibilityIdentifier)-open")

            Button(action: onDismiss) {
                Image(systemName: "xmark")
                    .font(.system(size: AgentFlowComponentSize.iconSm, weight: .semibold))
                    .foregroundStyle(palette.fg3)
                    .frame(width: AgentFlowLayout.controlMinHeight, height: AgentFlowLayout.controlMinHeight)
                    .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityLabel(model.dismissLabel)
            .accessibilityIdentifier("\(model.accessibilityIdentifier)-dismiss")
        }
        .padding(.horizontal, AgentFlowSpace.u3)
        .padding(.vertical, AgentFlowSpace.u1_5)
        .frame(maxWidth: .infinity, minHeight: 56, alignment: .leading)
        .background(
            shape.fill(
                palette.lift.shadow(
                    .drop(
                        color: elevation.shadowColor(isDark: isDark),
                        radius: elevation.shadowRadius(isDark: isDark),
                        y: elevation.shadowY()
                    )
                )
            )
        )
        .overlay(shape.strokeBorder(model.hasSecurityWarning ? palette.line2 : palette.line, lineWidth: AgentFlowBorder.hairline))
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier(model.accessibilityIdentifier)
    }
}
