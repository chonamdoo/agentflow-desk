import AgentFlowData
import AgentFlowDesignSystem
import AgentFlowDomain
import SwiftUI
import UniformTypeIdentifiers
#if os(iOS)
import PhotosUI
import UIKit
#elseif os(macOS)
import AppKit
#endif

struct VoiceDestination: Equatable {
    var hostID: String?
    var baseURL: URL?
    var pairedGeneration: UInt64?
    var scope: MobileScope?
    var directory: WorkspaceClient.ComposerDestination?
    var sessionID: String?
    var roomID: String?
    var reply: RoomReplyTarget?
    var context: [String?] = []
}

struct ComposerActionFramePreferenceKey: PreferenceKey {
    static let defaultValue: [String: CGRect] = [:]

    static func reduce(value: inout [String: CGRect], nextValue: () -> [String: CGRect]) {
        value.merge(nextValue(), uniquingKeysWith: { _, latest in latest })
    }
}

struct UnifiedComposerModelConfig {
    let repository: any ComposerModelRepository
    let target: ComposerModelTarget?
    let currentProvider: String?
    let currentAccountId: String?
    let currentHostLoginInUse: Bool
    let currentModel: String?
    let currentServiceTier: String?
    let autonomy: SessionAutonomy?
    let selection: Binding<ComposerModel?>
    let isDisabled: Bool

    init(
        repository: any ComposerModelRepository,
        target: ComposerModelTarget?,
        currentProvider: String? = nil,
        currentAccountId: String? = nil,
        currentHostLoginInUse: Bool = false,
        currentModel: String?,
        currentServiceTier: String? = nil,
        autonomy: SessionAutonomy? = nil,
        selection: Binding<ComposerModel?>,
        isDisabled: Bool = false
    ) {
        self.repository = repository
        self.target = target
        self.currentProvider = currentProvider
        self.currentAccountId = currentAccountId
        self.currentHostLoginInUse = currentHostLoginInUse
        self.currentModel = currentModel
        self.currentServiceTier = currentServiceTier
        self.autonomy = autonomy
        self.selection = selection
        self.isDisabled = isDisabled
    }
}

struct ComposerRoomToolAction: Identifiable {
    let id: String
    let title: String
    let systemImage: String
    let action: () -> Void
}

struct UnifiedComposerReplyTargetConfig {
    let selection: RoomReplyTarget
    let candidates: [RoomMentionParser.MentionCandidate]
    let visibilityMemberCount: Int?
    let isDisabled: Bool
    let onSelect: (RoomReplyTarget) -> Void

    init(
        selection: RoomReplyTarget,
        candidates: [RoomMentionParser.MentionCandidate],
        visibilityMemberCount: Int? = nil,
        isDisabled: Bool = false,
        onSelect: @escaping (RoomReplyTarget) -> Void
    ) {
        self.selection = selection
        self.candidates = candidates
        self.visibilityMemberCount = visibilityMemberCount
        self.isDisabled = isDisabled
        self.onSelect = onSelect
    }

    var contextLabelKo: String {
        switch selection {
        case .auto:
            return "답장: 자동"
        case .all:
            return "답장: 모든 봇"
        case .bot(_, let displayName):
            let trimmed = displayName.trimmingCharacters(in: .whitespacesAndNewlines)
            return "답장: \(trimmed.isEmpty ? "봇" : trimmed)"
        }
    }
}

enum ComposerLayoutMetrics {
    static let maxWidth = AgentFlowComponentSize.composerMaxWidth
    static let minHeight: CGFloat = 96
    static let radius = AgentFlowRadius.xl
    static let inputFontSize = AgentFlowTypeSize.body
    static let inputMinHeight = AgentFlowSpace.u6
    static let visibleLines = 4
    static let inputMaxHeight = inputMinHeight * CGFloat(visibleLines)
    static let buttonTouchTarget = AgentFlowComponentSize.composerButton
    static let toolInset = AgentFlowSpace.u4 + AgentFlowBorder.hairline
    static let toolTopInset = AgentFlowSpace.u2 + AgentFlowBorder.hairline
    static let toolGap = AgentFlowSpace.u2
    static let toolGroupGap = AgentFlowSpace.u3 + AgentFlowSpace.u3 + AgentFlowBorder.hairline
    static var toolPanelHeight: CGFloat {
        let primary = buttonTouchTarget * 4 + toolGap * 3
        let secondary = buttonTouchTarget * 6 + toolGap * 5
        return toolTopInset + buttonTouchTarget + primary + toolGroupGap + secondary + toolInset
    }
    static let modelLabelMinWidth = buttonTouchTarget * 6
    static let cardInset = AgentFlowSpace.u1
    static let cardVerticalInset = AgentFlowSpace.u1
    static let textInset = AgentFlowSpace.u3
    static let rowGap = AgentFlowSpace.u0_5
    static let attachmentTextGap = AgentFlowSpace.u3
    static let attachedTextHeight = inputMinHeight * 3 + AgentFlowSpace.u1
    static let attachmentGap = AgentFlowSpace.u1 - AgentFlowBorder.hairline
    static func twoFileLimit(width: CGFloat) -> CGFloat {
        let sharedWidth = width - AgentFlowSpace.u2
        return max(buttonTouchTarget * 2, sharedWidth / 2)
    }
    static let attachedRowHeight = buttonTouchTarget + AgentFlowSpace.u0_5
    static let buttonTextGap: CGFloat = 10
    static let chevronRightInset: CGFloat = AgentFlowSpace.u3
}

struct ComposerTextMetrics {
    var size = ComposerLayoutMetrics.inputFontSize

    var lineHeight: CGFloat {
        ceil(ComposerLayoutMetrics.inputMinHeight * size / ComposerLayoutMetrics.inputFontSize)
    }

    var lineCount: Int {
        min(ComposerLayoutMetrics.visibleLines, max(1, Int(ComposerLayoutMetrics.inputMaxHeight / lineHeight)))
    }
}

private struct ComposerTypography: ViewModifier {
    let metrics: ComposerTextMetrics

    func body(content: Content) -> some View {
        let field = content.font(.system(size: metrics.size, weight: .regular))
        if #available(iOS 26, macOS 26, *) {
            field.lineHeight(.exact(points: metrics.lineHeight))
        } else {
            field.modifier(ComposerFallbackTypography(metrics: metrics))
        }
    }
}

struct ComposerFallbackTypography: ViewModifier {
    var metrics = ComposerTextMetrics()

    #if os(macOS)
    private static let standardHeight = measureHeight(size: ComposerLayoutMetrics.inputFontSize)

    private static func measureHeight(size: CGFloat) -> CGFloat {
        NSHostingView(rootView: Text("Ag").font(.system(size: size, weight: .regular)).fixedSize()).fittingSize.height
    }
    #endif

    private static func centeredVerticalInset(for leading: CGFloat) -> CGFloat {
        leading / 2
    }

    func body(content: Content) -> some View {
        #if os(iOS)
        let natural = UIFont.systemFont(ofSize: metrics.size).lineHeight
        #else
        let natural = metrics.size == ComposerLayoutMetrics.inputFontSize ? Self.standardHeight : Self.measureHeight(size: metrics.size)
        #endif
        let leading = max(0, metrics.lineHeight - natural)
        content.lineSpacing(leading).padding(.vertical, Self.centeredVerticalInset(for: leading))
    }
}

struct ComposerCandidate: Identifiable {
    let id: String
    let prefix: String
    let title: String
    let detail: String
    var badge: String? = nil
    var notice: String? = nil
    let select: () -> Void
}

struct ComposerCandidateList: View {
    @Environment(\.colorScheme) private var colorScheme
    let title: String?
    let items: [ComposerCandidate]

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let rowHeight = AgentFlowComponentSize.controlLg
        let hasExpandedNotice = items.contains { $0.notice?.isEmpty == false }
        AgentFlowGroupedBox {
            if let title, !title.isEmpty {
                Text(title)
                    .font(AgentFlowFont.ui.weight(.semibold))
                    .foregroundStyle(palette.fg2)
                    .padding(.horizontal, AgentFlowSpace.u3)
                    .frame(minHeight: AgentFlowComponentSize.controlSm)
                    .accessibilityAddTraits(.isHeader)
            }
            ScrollView(.vertical) {
                LazyVStack(spacing: 0) {
                    ForEach(items) { item in
                        Button(action: item.select) {
                            VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
                                HStack(spacing: AgentFlowSpace.u2_5) {
                                    Text(item.prefix)
                                        .font(AgentFlowFont.title)
                                        .foregroundStyle(palette.fg2)
                                        .accessibilityHidden(true)
                                    Text(item.title)
                                        .font(AgentFlowFont.body)
                                        .foregroundStyle(palette.fg)
                                        .lineLimit(1)
                                    if let badge = item.badge, !badge.isEmpty {
                                        Text(badge)
                                            .font(AgentFlowFont.xxxs.weight(.semibold))
                                            .foregroundStyle(palette.failed)
                                            .padding(.horizontal, AgentFlowSpace.u1_5)
                                            .padding(.vertical, AgentFlowSpace.u0_5)
                                            .background(Capsule().fill(palette.s2))
                                            .accessibilityIdentifier("\(item.id)-badge")
                                    }
                                    Spacer(minLength: 0)
                                    Text(item.detail)
                                        .font(AgentFlowFont.ui)
                                        .foregroundStyle(palette.fg3)
                                        .lineLimit(1)
                                        .truncationMode(.middle)
                                }
                                if let notice = item.notice, !notice.isEmpty {
                                    Text(notice)
                                        .font(AgentFlowFont.xxxs)
                                        .foregroundStyle(palette.fg3)
                                        .fixedSize(horizontal: false, vertical: true)
                                        .accessibilityIdentifier("\(item.id)-notice")
                                }
                            }
                            .padding(.horizontal, AgentFlowSpace.u3)
                            .padding(.vertical, item.notice?.isEmpty == false ? AgentFlowSpace.u2 : 0)
                            .frame(maxWidth: .infinity, minHeight: rowHeight, alignment: .leading)
                            .contentShape(Rectangle())
                        }
                        .buttonStyle(.plain)
                        .accessibilityIdentifier(item.id)
                    }
                }
            }
            .frame(maxHeight: CGFloat(min(items.count, 3)) * (hasExpandedNotice ? rowHeight + AgentFlowSpace.u8 : rowHeight))
        }
    }
}

struct ComposerFollowupSuggestionConfig {
    let suggestion: FollowupSuggestion
    let index: Int
    let total: Int
    let sendOnClick: Bool
    let busy: Bool
    let onCycle: (Int) -> Void
    let onApply: (Bool) -> Void
    let onDismiss: () -> Void
}

struct UnifiedChatComposer: View {
    @Environment(\.dynamicTypeSize) private var dynamicTypeSize
    @ScaledMetric(relativeTo: .body) private var scaledInputSize = ComposerLayoutMetrics.inputFontSize
    private var textMetrics: ComposerTextMetrics { ComposerTextMetrics(size: scaledInputSize) }
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.locale) private var locale
    @Environment(\.scenePhase) private var scenePhase
    @Environment(\.naraLayoutTier) private var layoutTier
    @State private var attachmentWidth = ComposerLayoutMetrics.maxWidth
    @StateObject private var voiceController = ComposerVoiceController()
    @AppStorage("voice.processingLocationAcknowledged.v1") private var voiceNoticeAccepted = false
    @State private var firstVoiceUse = VoiceFirstUse()
    private enum InputTool {
        case camera, photos, file, voice, recall, mention, skills
        case room(String)
        case quick(String)
    }

    @State private var showingTools = false
    @State private var choosingSkill = false
    @State private var suggestionCursorToken = 0
    @State private var pendingTool: InputTool?
    @State private var usageState = ComposerUsageState()
    @State private var showCameraSheet = false
    @State private var showPhotosPicker = false
    @State private var showFileImporter = false
    #if os(iOS)
    @State private var selectedPhotoItems: [PhotosPickerItem] = []
    #endif
    @Binding var text: String
    let voiceContext: [String?]
    let placeholder: String
    let compactPlaceholder: String?
    private var isDictating: Bool {
        voiceController.state.isListening || voiceController.pendingSend != nil
    }
    private var displayedPlaceholder: String {
        placeholder
    }
    private var prompt: String {
        dynamicTypeSize.isAccessibilitySize ? (compactPlaceholder ?? placeholder) : placeholder
    }
    let isSending: Bool
    let canSend: Bool
    let isInputDisabled: Bool
    let isSessionArchived: Bool
    let isDisconnected: Bool
    let isRunning: Bool
    let isStopping: Bool
    let onStop: (() -> Void)?
    var isFocused: FocusState<Bool>.Binding
    let directoryTarget: WorkspaceClient.ComposerDestination?
    let directoryProvider: String?
    let projectSkillTrust: ProjectSkillTrustEvaluation?
    let candidateTitle: String?
    let candidates: [ComposerCandidate]
    let quickActions: [HomeComposerQuickAction]
    let onQuickAction: ((HomeComposerQuickAction.Destination) -> Void)?
    let onRecallQuote: (() -> Void)?
    let attachments: Binding<[ChatAttachmentDraft]>?
    let onAttachmentError: ((String) -> Void)?
    let roomTools: [ComposerRoomToolAction]
    let roomUsageID: String?
    let modelConfig: UnifiedComposerModelConfig?
    let replyTargetConfig: UnifiedComposerReplyTargetConfig?
    let projectModel: String?
    let footerLabel: String?
    let footerStyle: ComposerFooterStyle
    let cursorEndRequestToken: Int
    let followupSuggestion: ComposerFollowupSuggestionConfig?
    let textFieldIdentifier: String
    let sendButtonIdentifier: String
    let voiceButtonIdentifier: String
    let compactionPhase: SessionCompactionPhase?
    let onCompactNow: ((ComposerUsageScope) -> Bool)?
    let onSubmit: () -> Void

    init(
        text: Binding<String>,
        voiceContext: [String?] = [],
        placeholder: String,
        compactPlaceholder: String? = nil,
        isSending: Bool,
        canSend: Bool,
        isInputDisabled: Bool = false,
        isSessionArchived: Bool = false,
        isDisconnected: Bool = false,
        isRunning: Bool = false,
        isStopping: Bool = false,
        onStop: (() -> Void)? = nil,
        isFocused: FocusState<Bool>.Binding,
        directoryTarget: WorkspaceClient.ComposerDestination? = nil,
        directoryProvider: String? = nil,
        projectSkillTrust: ProjectSkillTrustEvaluation? = nil,
        candidateTitle: String? = nil,
        candidates: [ComposerCandidate] = [],
        quickActions: [HomeComposerQuickAction] = [],
        onQuickAction: ((HomeComposerQuickAction.Destination) -> Void)? = nil,
        onRecallQuote: (() -> Void)? = nil,
        attachments: Binding<[ChatAttachmentDraft]>? = nil,
        onAttachmentError: ((String) -> Void)? = nil,
        roomTools: [ComposerRoomToolAction] = [],
        roomUsageID: String? = nil,
        modelConfig: UnifiedComposerModelConfig? = nil,
        replyTargetConfig: UnifiedComposerReplyTargetConfig? = nil,
        projectModel: String? = nil,
        footerLabel: String? = nil,
        footerStyle: ComposerFooterStyle = .workspace,
        cursorEndRequestToken: Int = 0,
        followupSuggestion: ComposerFollowupSuggestionConfig? = nil,
        textFieldIdentifier: String = "composer-field",
        sendButtonIdentifier: String = "composer-send",
        voiceButtonIdentifier: String = "composer-voice-mic",
        compactionPhase: SessionCompactionPhase? = nil,
        onCompactNow: ((ComposerUsageScope) -> Bool)? = nil,
        onSubmit: @escaping () -> Void
    ) {
        self._text = text
        self.voiceContext = voiceContext
        self.placeholder = placeholder
        self.compactPlaceholder = compactPlaceholder
        self.isSending = isSending
        self.canSend = canSend
        self.isInputDisabled = isInputDisabled
        self.isSessionArchived = isSessionArchived
        self.isDisconnected = isDisconnected
        self.isRunning = isRunning
        self.isStopping = isStopping
        self.onStop = onStop
        self.isFocused = isFocused
        self.directoryTarget = directoryTarget
        self.directoryProvider = directoryProvider
        self.projectSkillTrust = projectSkillTrust
        self.candidateTitle = candidateTitle
        self.candidates = candidates
        self.quickActions = quickActions
        self.onQuickAction = onQuickAction
        self.onRecallQuote = onRecallQuote
        self.attachments = attachments
        self.onAttachmentError = onAttachmentError
        self.roomTools = roomTools
        self.roomUsageID = roomUsageID
        self.modelConfig = modelConfig
        self.replyTargetConfig = replyTargetConfig
        self.projectModel = projectModel
        self.footerLabel = footerLabel
        self.footerStyle = footerStyle
        self.cursorEndRequestToken = cursorEndRequestToken
        self.followupSuggestion = followupSuggestion
        self.textFieldIdentifier = textFieldIdentifier
        self.sendButtonIdentifier = sendButtonIdentifier
        self.voiceButtonIdentifier = voiceButtonIdentifier
        self.compactionPhase = compactionPhase
        self.onCompactNow = onCompactNow
        self.onSubmit = onSubmit
    }

    @Environment(\.composerUsageSource) private var usageSource
    @Environment(\.providerDirectory) private var providers

    static func slashProvider(
        target: WorkspaceClient.ComposerDestination?,
        selected: String?,
        explicit: String?,
        current: String?,
        providers: ProviderDirectory
    ) -> String? {
        let chosen = activeProvider(selected: selected, explicit: explicit, current: current, providers: providers)
            .map { ProviderId($0) }
        if case .session = target, chosen == providers.id(for: current) { return nil }
        return chosen?.wire
    }

    static func activeProvider(
        selected: String?,
        explicit: String?,
        current: String?,
        providers: ProviderDirectory
    ) -> String? {
        providers.id(for: selected ?? explicit ?? current)?.wire
    }

    private var voiceDestination: VoiceDestination {
        VoiceDestination(
            hostID: usageSource?.profile.id,
            baseURL: usageSource?.profile.baseURL,
            pairedGeneration: usageSource?.generation,
            scope: usageSource?.profile.scope,
            directory: directoryTarget,
            sessionID: usageID,
            roomID: roomUsageID,
            reply: replyTargetConfig?.selection,
            context: voiceContext
        )
    }

    private var usageID: String? {
        ComposerUsageSource.sessionID(for: modelConfig?.target, roomID: roomUsageID)
    }

    private var usageScope: ComposerUsageScope? {
        guard let usageSource, let usageID, !usageID.isEmpty else { return nil }
        return ComposerUsageScope(profile: usageSource.profile, sessionID: usageID)
    }

    private var canEditDraft: Bool { !isInputDisabled && !isSending }
    private var canUseVoice: Bool { canEditDraft }

    private var mentionOptions: ComposerMentionOptions {
        ComposerMentionOptions(target: directoryTarget, hasBotTitle: candidateTitle != nil, canAttach: attachments != nil)
    }

    private var hasTools: Bool {
        canUseVoice
            || (!quickActions.isEmpty && onQuickAction != nil)
            || usageSource != nil
            || (onRecallQuote != nil && !isInputDisabled)
            || (attachments != nil && !isInputDisabled)
            || !roomTools.isEmpty
    }

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let isDark = colorScheme == .dark
        let inRoom = replyTargetConfig != nil && modelConfig == nil
        let currentAttachments = attachments?.wrappedValue ?? []
        let hasFiles = !inRoom && !currentAttachments.isEmpty
        let dictating = voiceController.state.isListening || voiceController.pendingSend != nil
        let colors = hasFiles ? ComposerVoicePalette(scheme: colorScheme) : nil
        let shape = RoundedRectangle(cornerRadius: ComposerLayoutMetrics.radius, style: .continuous)
        let cardFill = colorScheme == .dark ? palette.lift : palette.composerColors.surface
        let chipFill = palette.composerColors.control
        let attachmentGap = ComposerLayoutMetrics.attachmentGap
        let chipLimit = hasFiles && currentAttachments.count == 2
            ? ComposerLayoutMetrics.twoFileLimit(width: attachmentWidth) : nil
        let rowHeight = hasFiles ? ComposerLayoutMetrics.attachedRowHeight : ComposerLayoutMetrics.buttonTouchTarget
        VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
            VoiceStatusBanner(
                state: voiceController.state,
                onOpenSettings: { voiceController.openSettings() },
                onDismiss: { voiceController.dismissBanner() }
            )

            if canEditDraft, let directoryTarget {
                ComposerDirectorySuggestions(
                    target: directoryTarget,
                    provider: Self.slashProvider(
                        target: directoryTarget,
                        selected: modelConfig?.selection.wrappedValue?.provider,
                        explicit: directoryProvider,
                        current: modelConfig?.currentProvider,
                        providers: providers
                    ),
                    activeProvider: Self.activeProvider(
                        selected: modelConfig?.selection.wrappedValue?.provider,
                        explicit: directoryProvider,
                        current: modelConfig?.currentProvider,
                        providers: providers
                    ),
                    projectSkillTrust: projectSkillTrust,
                    text: $text,
                    choosingSkill: $choosingSkill,
                    bots: candidates,
                    attachments: currentAttachments,
                    addFile: attachments == nil ? nil : { showFileImporter = true },
                    onInsert: {
                        suggestionCursorToken += 1
                        isFocused.wrappedValue = true
                    }
                )
            } else if !candidates.isEmpty {
                ComposerCandidateList(title: candidateTitle, items: candidates)
            }

            VStack(alignment: .leading, spacing: ComposerLayoutMetrics.rowGap) {
                if let attachmentsBinding = attachments, !attachmentsBinding.wrappedValue.isEmpty {
                    ScrollView(.horizontal, showsIndicators: false) {
                        HStack(spacing: AgentFlowSpace.u2) {
                            ForEach(attachmentsBinding.wrappedValue) { item in
                                HStack(alignment: .center, spacing: inRoom ? AgentFlowSpace.u1 : attachmentGap) {
                                    if !inRoom {
                                        Image(systemName: item.isImage ? "photo" : "doc")
                                            .font(.system(size: AgentFlowTypeSize.xxxs, weight: .medium))
                                            .frame(width: AgentFlowTypeSize.xxs)
                                            .foregroundStyle(colors?.fg ?? palette.fg2)
                                    }
                                    Text(item.name)
                                        .font(inRoom ? AgentFlowFont.xxs.weight(.medium) : AgentFlowFont.xxs)
                                        .foregroundStyle(inRoom ? palette.fg : colors?.fg ?? palette.fg)
                                        .tracking(inRoom ? 0 : -AgentFlowTypeSize.xxs * 0.03)
                                        .lineLimit(1)
                                        .frame(maxWidth: 150, alignment: .leading)
                                        .background(
                                            GeometryReader { proxy in
                                                Color.clear.preference(
                                                    key: ComposerActionFramePreferenceKey.self,
                                                    value: ["composer-attachment-name-\(item.id)": proxy.frame(in: .global)]
                                                )
                                            }
                                        )
                                        .accessibilityIdentifier("composer-attachment-name-\(item.id)")
                                    Button {
                                        attachmentsBinding.wrappedValue.removeAll { $0.id == item.id }
                                    } label: {
                                        Image(systemName: "xmark")
                                            .font(.system(size: AgentFlowLegacyTypeSize.v10, weight: .bold))
                                            .foregroundStyle(inRoom ? palette.fg2 : colors?.sub ?? palette.fg3)
                                            .frame(
                                                minWidth: ComposerLayoutMetrics.buttonTouchTarget,
                                                minHeight: ComposerLayoutMetrics.buttonTouchTarget
                                            )
                                            .contentShape(Rectangle())
                                    }
                                    .buttonStyle(.plain)
                                    .background(
                                        GeometryReader { proxy in
                                            Color.clear.preference(
                                                key: ComposerActionFramePreferenceKey.self,
                                                value: ["composer-attachment-remove-\(item.id)": proxy.frame(in: .global)]
                                            )
                                        }
                                    )
                                    .accessibilityLabel("첨부 삭제")
                                    .accessibilityIdentifier("composer-attachment-remove-\(item.id)")
                                }
                                .padding(.leading, inRoom ? AgentFlowSpace.u1 : AgentFlowSpace.u2)
                                .padding(.trailing, 0)
                                .frame(maxWidth: chipLimit, minHeight: ComposerLayoutMetrics.buttonTouchTarget)
                                .background(
                                    RoundedRectangle(cornerRadius: colors?.chipRadius ?? AgentFlowRadius.md, style: .continuous)
                                        .fill(inRoom ? cardFill.opacity(0.001) : chipFill)
                                )
                                .background(
                                    GeometryReader { proxy in
                                        Color.clear.preference(
                                            key: ComposerActionFramePreferenceKey.self,
                                            value: ["composer-attachment-chip-\(item.id)": proxy.frame(in: .global)]
                                        )
                                    }
                                )
                                .accessibilityElement(children: .contain)
                                .accessibilityIdentifier("composer-attachment-chip-\(item.id)")
                            }
                        }
                        .padding(.horizontal, inRoom ? ComposerLayoutMetrics.textInset : 0)
                    }
                    .onGeometryChange(for: CGFloat.self) { $0.size.width } action: { attachmentWidth = $0 }
                    .padding(.bottom, ComposerLayoutMetrics.attachmentTextGap - ComposerLayoutMetrics.rowGap)
                    .accessibilityElement(children: .contain)
                    .accessibilityIdentifier("composer-attachment-strip")
                }

                if let followupSuggestion, text.isEmpty, !isDictating {
                    Button {
                        followupSuggestion.onApply(false)
                        if !followupSuggestion.sendOnClick {
                            suggestionCursorToken += 1
                        }
                    } label: {
                        Text(followupSuggestion.suggestion.prompt)
                            .lineLimit(textMetrics.lineCount)
                            .modifier(ComposerTypography(metrics: textMetrics))
                            .foregroundStyle(palette.fg3)
                            .multilineTextAlignment(.leading)
                            .frame(
                                maxWidth: .infinity,
                                minHeight: AgentFlowComponentSize.controlMd,
                                alignment: .leading
                            )
                            .padding(.horizontal, AgentFlowSpace.u3)
                            .padding(.vertical, AgentFlowSpace.u2)
                            .background(
                                RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous)
                                    .fill(palette.composerColors.control)
                            )
                            .contentShape(RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous))
                    }
                    .buttonStyle(.plain)
                    .disabled(followupSuggestion.sendOnClick && followupSuggestion.busy)
                    .accessibilityLabel("\(followupSuggestion.sendOnClick ? "보내기" : "넣기"): \(followupSuggestion.suggestion.prompt)")
                    .accessibilityIdentifier("composer-followup-apply")
                }

                HStack(spacing: AgentFlowSpace.u1) {
                    composerInputField(palette: palette, hasFiles: hasFiles, ink: colors?.fg ?? palette.fg)
                        .padding(.top, currentAttachments.isEmpty ? AgentFlowSpace.u0_5 : 0)
                        .frame(minHeight: AgentFlowSpace.u8, alignment: .leading)
                }

                if dictating {
                    ComposerVoiceToolbar(
                        finishing: voiceController.isFinishing || voiceController.pendingSend != nil,
                        running: isRunning || isStopping,
                        stopping: isStopping,
                        onCancel: { voiceController.stopListening() },
                        onFinish: { send in voiceController.finishDictation(send: send && !isRunning && !isStopping) },
                        onStop: onStop
                    )
                    .frame(minHeight: rowHeight)
                } else {
                    ComposerActionRow(
                        showTools: hasTools,
                        toolsID: attachments != nil ? "composer-plus" : "home-composer-plus",
                        onTools: {
                            isFocused.wrappedValue = false
                            showingTools = true
                        },
                        model: modelConfig,
                        leadingAfterTools: {
                            if let replyTargetConfig {
                                replyTargetMenu(replyTargetConfig, palette: palette)
                            }
                        }
                    ) {
                        if modelConfig == nil, let model = projectModel?.trimmingCharacters(in: .whitespacesAndNewlines), !model.isEmpty {
                            Text(model)
                                .font(AgentFlowFont.ui)
                                .foregroundStyle(palette.fg)
                                .lineLimit(1)
                                .truncationMode(.middle)
                                .accessibilityLabel("프로젝트 기본 모델")
                                .accessibilityValue(model)
                                .accessibilityIdentifier("project-default-model")
                        }
                    } mic: {
                        VoiceMicButton(
                            isListening: voiceController.state.isActive,
                            isDisabled: !canUseVoice,
                            identifier: voiceButtonIdentifier
                        ) {
                            toggleVoiceDictation()
                        }
                    } primary: {
                        primaryActionControl(palette: palette, isDark: isDark, currentAttachments: currentAttachments)
                    }
                    .frame(minHeight: rowHeight)
                }
            }
            .padding(.horizontal, ComposerLayoutMetrics.cardInset)
            .padding(.vertical, ComposerLayoutMetrics.cardVerticalInset)
            .frame(maxWidth: ComposerLayoutMetrics.maxWidth, minHeight: ComposerLayoutMetrics.minHeight)
            .background(shape.fill(cardFill))
            .accessibilityElement(children: .contain)
            .accessibilityIdentifier("composer-container")

            if let cleanFooter = footerLabel?.trimmingCharacters(in: .whitespacesAndNewlines), !cleanFooter.isEmpty {
                HStack(spacing: AgentFlowSpace.u1) {
                    Image(systemName: footerStyle.systemImage)
                        .font(AgentFlowFont.xxs)
                        .foregroundStyle(palette.fg4)
                        .fixedSize()
                        .accessibilityHidden(true)
                    Text(cleanFooter)
                        .font(AgentFlowFont.xxs)
                        .foregroundStyle(palette.fg3)
                        .lineLimit(2)
                        .truncationMode(.middle)
                        .fixedSize(horizontal: false, vertical: true)
                    Spacer(minLength: 0)
                }
                .font(AgentFlowFont.xxs)
                .foregroundStyle(palette.fg3)
                .padding(.horizontal, AgentFlowSpace.u2)
                .accessibilityElement(children: .combine)
                .accessibilityLabel(footerStyle.accessibilityLabel(for: cleanFooter))
                .accessibilityIdentifier(footerStyle.accessibilityIdentifier)
            }
        }
        .padding(.horizontal, AgentFlowSpace.u2)
        .padding(.top, AgentFlowSpace.u1)
        .padding(.bottom, AgentFlowLayout.composerBottomInset)
        .onChange(of: directoryTarget) { _, _ in
            choosingSkill = false
            pendingTool = nil
            showingTools = false
        }
        .onChange(of: usageSource?.generation) { _, _ in
            choosingSkill = false
            pendingTool = nil
            showingTools = false
        }
        .onChange(of: usageSource?.profile) { _, _ in
            choosingSkill = false
            pendingTool = nil
            showingTools = false
            usageState.resetForConnectionChange()
        }
        .onChange(of: usageScope) { _, next in
            pendingTool = nil
            showingTools = false
            usageState.transition(to: next)
        }
        .composerToolPresentation(isPresented: $showingTools, onDismiss: performTool) {
            inputTools(palette: palette, inRoom: inRoom)
        }
        .naraManagedAlert(
            model: firstVoiceUse.alert(for: locale),
            onPrimary: {
                guard firstVoiceUse.accept(voiceDestination, enabled: canUseVoice, phase: scenePhase) else { return }
                voiceNoticeAccepted = true
                startVoiceInput()
            },
            onSecondary: { firstVoiceUse.cancel() }
        )
        .onChange(of: voiceDestination) { _, current in
            cancelVoiceNotice()
            voiceController.invalidateIfChanged(current)
        }
        .onChange(of: voiceController.pendingSend) { _, _ in submitFinalDictation() }
        .onChange(of: text) { _, _ in submitFinalDictation() }
        .onChange(of: canEditDraft) { _, enabled in
            if !enabled {
                cancelVoiceNotice()
                voiceController.stopListening()
            }
        }
        .onChange(of: isRunning || isStopping) { _, busy in
            if busy { voiceController.discardSend() }
        }
        .onChange(of: scenePhase) { _, newPhase in
            if newPhase == .background { cancelVoiceNotice() }
            if VoiceLifecyclePolicy.shouldStop(for: newPhase, state: voiceController.state) {
                voiceController.stopListening()
            }
        }
        .onDisappear {
            cancelVoiceNotice()
            voiceController.stopListening()
        }
        #if os(iOS)
        .sheet(isPresented: $showCameraSheet) {
            CameraImagePickerSheet(
                onImageCaptured: { image in
                    showCameraSheet = false
                    handleCapturedCameraImage(image)
                },
                onCancel: {
                    showCameraSheet = false
                }
            )
            .ignoresSafeArea()
        }
        .photosPicker(
            isPresented: $showPhotosPicker,
            selection: $selectedPhotoItems,
            maxSelectionCount: max(1, ChatAttachmentDraft.maxAttachments - (attachments?.wrappedValue.count ?? 0)),
            matching: .images
        )
        .onChange(of: selectedPhotoItems) { _, nextItems in
            guard !nextItems.isEmpty else { return }
            let picked = nextItems
            selectedPhotoItems = []
            Task {
                await handlePickedPhotos(picked)
            }
        }
        #endif
        .fileImporter(
            isPresented: $showFileImporter,
            allowedContentTypes: [.image, .pdf, .plainText, .json, .commaSeparatedText],
            allowsMultipleSelection: true
        ) { result in
            handleImportedFiles(result)
        }
    }

    @ViewBuilder
    private func composerTextField(palette: AgentFlowPalette, ink: Color) -> some View {
        let placeholderTint = palette.fg3
        let baseField: AnyView = {
            if #available(iOS 18.0, macOS 15.0, *) {
                return AnyView(
                    SelectableComposerTextField(
                        textMetrics: textMetrics,
                        placeholder: displayedPlaceholder,
                        prompt: prompt,
                        text: $text,
                        isFocused: isFocused,
                        isInputDisabled: isInputDisabled,
                        cursorEndRequestToken: cursorEndRequestToken + suggestionCursorToken,
                        textFieldIdentifier: textFieldIdentifier,
                        foregroundColor: ink,
                        placeholderColor: placeholderTint,
                        onTextEdited: { updated in
                            voiceController.handleManualEdit(updatedText: updated)
                        },
                        onSubmit: submitWithVoiceStop
                    )
                )
            } else {
                return AnyView(
                    TextField(
                        displayedPlaceholder,
                        text: SafeTextInput.binding($text, isLocked: isInputDisabled),
                        prompt: Text(prompt).foregroundColor(placeholderTint),
                        axis: .vertical
                    )
                        .textFieldStyle(.plain)
                        .focusEffectDisabled(true)
                        .focused(isFocused)
                        .lineLimit(nil)
                        .submitLabel(.send)
                        .onSubmit {
                            submitWithVoiceStop()
                        }
                        .onChange(of: text) { _, updated in
                            voiceController.handleManualEdit(updatedText: updated)
                        }
                        .safeTextInputLocked(isInputDisabled, isFocused: isFocused.wrappedValue) {
                            isFocused.wrappedValue = false
                        }
                        .modifier(ComposerTypography(metrics: textMetrics))
                        .foregroundStyle(ink)
                        .frame(
                            maxWidth: .infinity,
                            maxHeight: .infinity,
                            alignment: .topLeading
                        )
                        .clipped()
                        .accessibilityLabel(Text(displayedPlaceholder))
                        .accessibilityIdentifier(textFieldIdentifier)
                )
            }
        }()
        if #available(iOS 17.0, macOS 14.0, *) {
            baseField
                .onKeyPress(keys: [.tab], phases: .down) { press in
                    guard press.modifiers.isEmpty, !isDictating, let followupSuggestion, text.isEmpty else { return .ignored }
                    followupSuggestion.onApply(true)
                    suggestionCursorToken += 1
                    return .handled
                }
                .onKeyPress(keys: [.upArrow], phases: .down) { press in
                    guard press.modifiers.isEmpty, !isDictating, let followupSuggestion, text.isEmpty, followupSuggestion.total > 1 else { return .ignored }
                    followupSuggestion.onCycle(-1)
                    return .handled
                }
                .onKeyPress(keys: [.downArrow], phases: .down) { press in
                    guard press.modifiers.isEmpty, !isDictating, let followupSuggestion, text.isEmpty, followupSuggestion.total > 1 else { return .ignored }
                    followupSuggestion.onCycle(1)
                    return .handled
                }
                .onKeyPress(keys: [.escape], phases: .down) { press in
                    guard press.modifiers.isEmpty, !isDictating, let followupSuggestion, text.isEmpty else { return .ignored }
                    followupSuggestion.onDismiss()
                    return .handled
                }
        } else {
            baseField
        }
    }

    @ViewBuilder
    private func composerInputField(palette: AgentFlowPalette, hasFiles: Bool, ink: Color) -> some View {
        let sizingText = text.isEmpty ? " " : text
        Text(sizingText)
            .lineLimit(textMetrics.lineCount)
            .modifier(ComposerTypography(metrics: textMetrics))
            .frame(
                maxWidth: .infinity,
                minHeight: textMetrics.lineHeight,
                maxHeight: textMetrics.lineHeight * CGFloat(textMetrics.lineCount),
                alignment: .topLeading
            )
            .fixedSize(horizontal: false, vertical: true)
            .frame(minHeight: hasFiles ? ComposerLayoutMetrics.attachedTextHeight : nil, alignment: .topLeading)
            .opacity(0)
            .allowsHitTesting(false)
            .accessibilityHidden(true)
            .overlay(alignment: .topLeading) {
                composerTextField(palette: palette, ink: ink)
            }
            .padding(.horizontal, ComposerLayoutMetrics.textInset)
            .background(
                GeometryReader { proxy in
                    Color.clear.preference(
                        key: ComposerActionFramePreferenceKey.self,
                        value: [textFieldIdentifier: proxy.frame(in: .global)]
                    )
                }
            )
    }

    private func replyTargetMenu(_ replyTargetConfig: UnifiedComposerReplyTargetConfig, palette: AgentFlowPalette) -> some View {
        Menu {
            Button {
                replyTargetConfig.onSelect(.auto)
            } label: {
                if replyTargetConfig.selection == .auto {
                    Label("자동 (기본)", systemImage: "checkmark")
                } else {
                    Text("자동 (기본)")
                }
            }
            Button {
                replyTargetConfig.onSelect(.all)
            } label: {
                if replyTargetConfig.selection == .all {
                    Label("모든 봇", systemImage: "checkmark")
                } else {
                    Text("모든 봇")
                }
            }
            if !replyTargetConfig.candidates.isEmpty {
                Divider()
                ForEach(replyTargetConfig.candidates) { candidate in
                    let candidateTarget = RoomReplyTarget.bot(
                        botId: candidate.botId,
                        displayName: candidate.displayName
                    )
                    Button {
                        replyTargetConfig.onSelect(candidateTarget)
                    } label: {
                        if replyTargetConfig.selection == candidateTarget {
                            Label(candidate.displayName, systemImage: "checkmark")
                        } else {
                            Text(candidate.displayName)
                        }
                    }
                }
            }
        } label: {
            let isExplicit = replyTargetConfig.selection != .auto
            HStack(alignment: .center, spacing: AgentFlowSpace.u1_5) {
                Text(replyTargetConfig.contextLabelKo)
                    .font(AgentFlowFont.xxs.weight(.semibold))
                    .foregroundStyle(isExplicit ? palette.fg : palette.fg2)
                    .lineLimit(1)
                    .truncationMode(.tail)
                Image(systemName: "chevron.down")
                    .font(AgentFlowFont.xxxs.weight(.semibold))
                    .foregroundStyle(isExplicit ? palette.fg2 : palette.fg3)
                    .fixedSize()
                    .background(
                        GeometryReader { proxy in
                            Color.clear.preference(
                                key: ComposerActionFramePreferenceKey.self,
                                value: ["composer-reply-target-chevron": proxy.frame(in: .global)]
                            )
                        }
                    )
            }
            .padding(.horizontal, AgentFlowSpace.u3)
            .frame(minHeight: AgentFlowComponentSize.controlSm)
            .background(
                Capsule(style: .continuous)
                    .fill(palette.composerColors.control)
            )
            .overlay(
                Capsule(style: .continuous)
                    .strokeBorder(palette.line, lineWidth: AgentFlowBorder.hairline)
            )
            .frame(minHeight: ComposerLayoutMetrics.buttonTouchTarget)
            .background(
                GeometryReader { proxy in
                    Color.clear.preference(
                        key: ComposerActionFramePreferenceKey.self,
                        value: ["composer-reply-target-chip": proxy.frame(in: .global)]
                    )
                }
            )
            .contentShape(Rectangle())
        }
        .composerDisabled(replyTargetConfig.isDisabled)
        .accessibilityLabel(replyTargetConfig.contextLabelKo)
        .accessibilityHint(
            replyTargetConfig.visibilityMemberCount.flatMap { $0 > 0 ? "\($0)명에게 공개" : nil } ?? ""
        )
        .accessibilityIdentifier("room-reply-target-menu")
    }

    private func selectTool(_ tool: InputTool) {
        pendingTool = tool
        showingTools = false
    }

    private func performTool() {
        defer { pendingTool = nil }
        guard let pendingTool else { return }
        switch pendingTool {
        case .quick(let id):
            if let item = quickActions.first(where: { $0.id == id }) {
                onQuickAction?(item.destination)
            }
        case .room(let id):
            roomTools.first(where: { $0.id == id })?.action()
        case .camera, .photos, .file:
            guard attachments != nil, !isInputDisabled else { return }
            if case .camera = pendingTool { showCameraSheet = true }
            if case .photos = pendingTool { showPhotosPicker = true }
            if case .file = pendingTool { showFileImporter = true }
        case .voice:
            toggleVoiceDictation()
        case .recall:
            guard !isInputDisabled else { return }
            onRecallQuote?()
        case .skills:
            guard canEditDraft, directoryTarget != nil, usageSource?.workspace != nil else { return }
            choosingSkill = true
            isFocused.wrappedValue = true
        case .mention:
            guard canEditDraft, mentionOptions.title != nil else { return }
            choosingSkill = false
            text = ComposerDirectoryQuery.mention(in: text)
            suggestionCursorToken += 1
            isFocused.wrappedValue = true
        }
    }

    private func inputTools(palette: AgentFlowPalette, inRoom: Bool) -> some View {
        let shortcuts = onQuickAction == nil ? [] : quickActions.filter(\.isComposerShortcut)
        let extraActions = onQuickAction == nil ? [] : quickActions.filter { !$0.isComposerShortcut }
        let allowsFiles = attachments != nil && !isInputDisabled
        let allowsRecall = onRecallQuote != nil && !isInputDisabled && !inRoom
        return ComposerToolsPanel(close: { showingTools = false }) {
            if allowsFiles {
                ComposerToolRow(title: "파일 추가", icon: "paperclip") { selectTool(.file) }
            }
            if canEditDraft, let title = mentionOptions.title {
                ComposerToolRow(title: title, icon: "at", shortcut: "@") { selectTool(.mention) }
            }
            if canEditDraft, directoryTarget != nil, usageSource?.workspace != nil {
                ComposerToolRow(title: "스킬 호출", icon: "command", shortcut: "/") { selectTool(.skills) }
            }
            if canUseVoice {
                ComposerToolRow(
                    title: voiceController.state.isActive ? "음성 입력 중지" : "음성 입력",
                    icon: voiceController.state.isActive ? "mic.slash" : "mic"
                ) { selectTool(.voice) }
                .accessibilityIdentifier(inRoom ? "room-composer-voice-menu-item" : "composer-voice-menu-item")
                Text(VoiceProcessingLocationNotice.text(for: locale))
                    .font(AgentFlowFont.xxs)
                    .foregroundStyle(palette.fg3)
                    .fixedSize(horizontal: false, vertical: true)
                    .padding(.horizontal, AgentFlowSpace.u3)
                    .padding(.bottom, AgentFlowSpace.u1)
                    .accessibilityIdentifier("composer-voice-processing-location")
            }
            if (allowsFiles || canUseVoice) && (!shortcuts.isEmpty || !extraActions.isEmpty || !roomTools.isEmpty || allowsRecall || usageSource != nil) {
                toolDivider(palette)
            }
            ForEach(roomTools) { tool in
                ComposerToolRow(title: tool.title, icon: tool.systemImage) { selectTool(.room(tool.id)) }
                    .accessibilityIdentifier(tool.id)
            }
            if allowsRecall {
                ComposerToolRow(title: "이전 지시 인용", icon: "text.quote") { selectTool(.recall) }
                    .accessibilityIdentifier("composer-recall-quote-menu-item")
            }
            quickToolRows(shortcuts)
            #if os(iOS)
            if allowsFiles {
                ComposerToolRow(title: "사진 선택", icon: "photo.on.rectangle") { selectTool(.photos) }
                if CameraImagePickerSheet.isCameraAvailable {
                    ComposerToolRow(title: "카메라 촬영", icon: "camera") { selectTool(.camera) }
                }
            }
            #endif
            if let usageSource {
                ComposerPermissionRow(source: usageSource)
                if let scope = usageScope {
                    let effectiveCanMutate = usageSource.canMutateCompaction && !isSessionArchived && !isDisconnected
                    let effectiveDisabledReason: String? = {
                        if isDisconnected {
                            return "Nara에 연결되어 있지 않아 조회만 가능합니다."
                        }
                        if isSessionArchived {
                            return "보관한 대화에서는 압축 설정과 수동 압축을 실행할 수 없습니다."
                        }
                        return usageSource.mutationDisabledReason
                    }()
                    ComposerUsageButton(
                        repository: usageSource.repository,
                        compactionRepository: usageSource.compactionRepository,
                        scope: scope,
                        busy: isRunning || isSending,
                        state: $usageState,
                        canMutate: effectiveCanMutate,
                        mutationDisabledReason: effectiveDisabledReason,
                        compactionPhase: compactionPhase,
                        onCompactNow: onCompactNow
                    )
                    .id(scope)
                    .padding(.horizontal, AgentFlowSpace.u3)
                    .frame(minHeight: ComposerLayoutMetrics.buttonTouchTarget)
                }
                HStack(alignment: .center, spacing: AgentFlowSpace.u3) {
                    Image(systemName: "slider.horizontal.3")
                        .font(.system(size: AgentFlowComponentSize.iconMd, weight: .regular))
                        .foregroundStyle(palette.fg3)
                        .frame(width: AgentFlowComponentSize.iconLg)
                        .accessibilityHidden(true)
                    MobileSubscriptionServices(selected: modelConfig?.selection.wrappedValue?.accountId, compact: true)
                }
                .padding(.horizontal, AgentFlowSpace.u3)
                .padding(.top, AgentFlowSpace.u2)
                .frame(maxWidth: .infinity, minHeight: ComposerLayoutMetrics.buttonTouchTarget, alignment: .leading)
            }
            quickToolRows(extraActions)
        }
    }

    private func quickToolRows(_ actions: [HomeComposerQuickAction]) -> some View {
        ForEach(actions) { item in
            ComposerToolRow(title: item.title, icon: item.systemImage) { selectTool(.quick(item.id)) }
                .accessibilityIdentifier(item.id)
        }
    }

    private func toolDivider(_ palette: AgentFlowPalette) -> some View {
        Rectangle()
            .fill(palette.line)
            .frame(height: AgentFlowBorder.hairline)
            .padding(.vertical, AgentFlowSpace.u1)
    }

    @ViewBuilder
    private func primaryActionControl(
        palette: AgentFlowPalette,
        isDark: Bool,
        currentAttachments: [ChatAttachmentDraft]
    ) -> some View {
        if Self.showsStoppingIndicator(
            isStopping: isStopping,
            isSending: isSending,
            text: text,
            attachments: currentAttachments
        ) {
            Button {} label: {
                ComposerCircleFace(fill: palette.composerColors.stoppingFill) {
                    ProgressView()
                        .controlSize(.small)
                        .tint(palette.composerColors.stoppingInk)
                }
            }
            .buttonStyle(TactilePillButtonStyle())
            .composerDisabled(true)
            .background(
                GeometryReader { proxy in
                    Color.clear.preference(
                        key: ComposerActionFramePreferenceKey.self,
                        value: ["composer-stopping-indicator": proxy.frame(in: .global)]
                    )
                }
            )
            .accessibilityLabel("중단 중")
            .accessibilityIdentifier("composer-stopping-indicator")
        } else if Self.showsStopButton(
            isRunning: isRunning,
            isSending: isSending,
            isStopping: isStopping,
            text: text,
            attachments: currentAttachments,
            hasStopHandler: onStop != nil && !isDisconnected
        ), let onStop {
            Button {
                voiceController.stopListening()
                onStop()
            } label: {
                ComposerCircleFace(fill: isDark ? palette.composerColors.control : palette.action) {
                    ShellActionSymbol("stop.fill", size: AgentFlowTypeSize.xxxs, weight: .semibold)
                        .foregroundStyle(isDark ? palette.fg : palette.actionInk)
                }
            }
            .buttonStyle(TactilePillButtonStyle())
            .background(
                GeometryReader { proxy in
                    Color.clear.preference(
                        key: ComposerActionFramePreferenceKey.self,
                        value: ["composer-stop-button": proxy.frame(in: .global)]
                    )
                }
            )
            .accessibilityLabel("멈추기")
            .accessibilityIdentifier("composer-stop-button")
        } else {
            Button {
                submitWithVoiceStop()
            } label: {
                ComposerCircleFace(fill: (canSend && !isDisconnected) ? palette.action : palette.s3) {
                    if isSending {
                        ProgressView()
                            .controlSize(.small)
                            .tint((canSend && !isDisconnected) ? palette.actionInk : palette.fg3)
                    } else {
                        ShellActionSymbol(
                            "arrow.up",
                            size: layoutTier == .phone ? AgentFlowComponentSize.iconMd : AgentFlowComponentSize.iconLg,
                            weight: .semibold
                        )
                        .foregroundStyle((canSend && !isDisconnected) ? palette.actionInk : palette.fg3)
                    }
                }
            }
            .buttonStyle(TactilePillButtonStyle())
            .composerDisabled(!canSend || isDisconnected)
            .background(
                GeometryReader { proxy in
                    Color.clear.preference(
                        key: ComposerActionFramePreferenceKey.self,
                        value: [sendButtonIdentifier: proxy.frame(in: .global)]
                    )
                }
            )
            .accessibilityLabel("보내기")
            .accessibilityIdentifier(sendButtonIdentifier)
        }
    }

    nonisolated static func showsStopButton(
        isRunning: Bool,
        isSending: Bool = false,
        isStopping: Bool = false,
        text: String,
        attachments: [ChatAttachmentDraft],
        hasStopHandler: Bool
    ) -> Bool {
        isRunning
            && !isSending
            && !isStopping
            && hasStopHandler
            && text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
            && attachments.isEmpty
    }

    nonisolated static func showsStoppingIndicator(
        isStopping: Bool,
        isSending: Bool = false,
        text: String,
        attachments: [ChatAttachmentDraft]
    ) -> Bool {
        isStopping
            && !isSending
            && text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
            && attachments.isEmpty
    }

    private func cancelVoiceNotice() {
        firstVoiceUse.cancel()
        if case .voice? = pendingTool { pendingTool = nil }
    }

    private func toggleVoiceDictation() {
        guard canUseVoice, scenePhase == .active else { return }
        if voiceController.state.isActive || firstVoiceUse.request(voiceDestination, acknowledged: voiceNoticeAccepted) {
            startVoiceInput()
        }
    }

    private func startVoiceInput() {
        voiceController.startDictation(currentText: text, destination: voiceDestination) { text = $0 }
    }

    private func submitFinalDictation() {
        guard canSend, canEditDraft, !isDisconnected, !isRunning, !isStopping, scenePhase == .active,
              voiceController.consumeSend(currentText: text, destination: voiceDestination) else { return }
        isFocused.wrappedValue = false
        onSubmit()
    }

    private func submitWithVoiceStop() {
        guard voiceController.pendingSend == nil, !isDisconnected else { return }
        if voiceController.state.isListening {
            if !isRunning && !isStopping { voiceController.finishDictation(send: true) }
            return
        }
        guard canSend else { return }
        isFocused.wrappedValue = false
        voiceController.stopListening()
        onSubmit()
    }

    @discardableResult
    private func appendDraft(_ draft: ChatAttachmentDraft) -> Bool {
        guard let attachmentsBinding = attachments else { return false }
        switch ChatAttachmentNormalizer.append(draft, to: attachmentsBinding.wrappedValue) {
        case .success(let updated):
            attachmentsBinding.wrappedValue = updated
            return true
        case .failure(let error):
            onAttachmentError?(error.localizedDescription)
            return false
        }
    }

    #if os(iOS)
    private func handleCapturedCameraImage(_ image: UIImage) {
        guard let jpeg = ChatAttachmentNormalizer.encodeBoundedJPEG(image) else {
            onAttachmentError?("촬영한 사진을 처리하지 못했습니다.")
            return
        }
        let stamp = Int(Date().timeIntervalSince1970)
        switch ChatAttachmentNormalizer.makeDraft(data: jpeg, fileName: "camera_\(stamp).jpg", mimeType: "image/jpeg") {
        case .success(let draft):
            appendDraft(draft)
        case .failure(let error):
            onAttachmentError?(error.localizedDescription)
        }
    }

    @MainActor
    private func handlePickedPhotos(_ items: [PhotosPickerItem]) async {
        let baseStamp = Int(Date().timeIntervalSince1970)
        for (idx, item) in items.enumerated() {
            do {
                guard let data = try await item.loadTransferable(type: Data.self) else {
                    onAttachmentError?("선택한 사진을 불러오지 못했습니다.")
                    continue
                }
                let mime = item.supportedContentTypes.first?.preferredMIMEType ?? "image/jpeg"
                let ext = item.supportedContentTypes.first?.preferredFilenameExtension ?? "jpg"
                let name = "photo_\(baseStamp)_\(idx + 1).\(ext)"
                switch ChatAttachmentNormalizer.makeDraft(data: data, fileName: name, mimeType: mime) {
                case .success(let draft):
                    if !appendDraft(draft) {
                        return
                    }
                case .failure(let error):
                    onAttachmentError?(error.localizedDescription)
                    return
                }
            } catch {
                onAttachmentError?("선택한 사진을 불러오지 못했습니다.")
            }
        }
    }
    #endif

    private func handleImportedFiles(_ result: Result<[URL], any Error>) {
        switch result {
        case .failure:
            onAttachmentError?("파일을 불러오지 못했습니다.")
        case .success(let urls):
            for url in urls {
                let accessed = url.startAccessingSecurityScopedResource()
                defer {
                    if accessed { url.stopAccessingSecurityScopedResource() }
                }
                do {
                    let data = try Data(contentsOf: url)
                    let mime = ChatAttachmentNormalizer.inferMimeType(for: url)
                    let name = url.lastPathComponent.isEmpty ? "file.txt" : url.lastPathComponent
                    switch ChatAttachmentNormalizer.makeDraft(data: data, fileName: name, mimeType: mime) {
                    case .success(let draft):
                        if !appendDraft(draft) {
                            return
                        }
                    case .failure(let error):
                        onAttachmentError?(error.localizedDescription)
                        return
                    }
                } catch {
                    onAttachmentError?("선택한 파일을 읽지 못했습니다.")
                }
            }
        }
    }
}

@available(iOS 18.0, macOS 15.0, *)
private struct SelectableComposerTextField: View {
    let textMetrics: ComposerTextMetrics
    let placeholder: String
    let prompt: String
    @Binding var text: String
    var isFocused: FocusState<Bool>.Binding
    let isInputDisabled: Bool
    let cursorEndRequestToken: Int
    let textFieldIdentifier: String
    let foregroundColor: Color
    let placeholderColor: Color
    let onTextEdited: (String) -> Void
    let onSubmit: () -> Void
    @State private var textSelection: TextSelection?
    @State private var appliedCursorToken: Int = 0

    var body: some View {
        TextField(
            placeholder,
            text: SafeTextInput.binding($text, isLocked: isInputDisabled),
            selection: $textSelection,
            prompt: Text(prompt).foregroundColor(placeholderColor),
            axis: .vertical
        )
            .textFieldStyle(.plain)
            .focusEffectDisabled(true)
            .focused(isFocused)
            .lineLimit(nil)
            .submitLabel(.send)
            .onSubmit(onSubmit)
            .onChange(of: text) { _, updated in
                onTextEdited(updated)
            }
            .onChange(of: cursorEndRequestToken) { _, token in
                guard token > appliedCursorToken else { return }
                textSelection = TextSelection(insertionPoint: text.endIndex)
                if isFocused.wrappedValue {
                    appliedCursorToken = token
                }
            }
            .onChange(of: isFocused.wrappedValue) { _, focused in
                guard focused, cursorEndRequestToken > 0, appliedCursorToken < cursorEndRequestToken else { return }
                appliedCursorToken = cursorEndRequestToken
                textSelection = TextSelection(insertionPoint: text.endIndex)
            }
            .safeTextInputLocked(isInputDisabled, isFocused: isFocused.wrappedValue) {
                isFocused.wrappedValue = false
            }
            .modifier(ComposerTypography(metrics: textMetrics))
            .foregroundStyle(foregroundColor)
            .frame(
                maxWidth: .infinity,
                maxHeight: .infinity,
                alignment: .topLeading
            )
            .clipped()
            .accessibilityLabel(Text(placeholder))
            .accessibilityIdentifier(textFieldIdentifier)
    }
}
