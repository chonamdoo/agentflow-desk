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

struct ComposerActionFramePreferenceKey: PreferenceKey {
    static let defaultValue: [String: CGRect] = [:]

    static func reduce(value: inout [String: CGRect], nextValue: () -> [String: CGRect]) {
        value.merge(nextValue(), uniquingKeysWith: { _, latest in latest })
    }
}

struct UnifiedComposerModelConfig {
    let repository: any ComposerModelRepository
    let target: ComposerModelTarget?
    let currentModel: String?
    let selection: Binding<ComposerModel?>
    let isDisabled: Bool

    init(
        repository: any ComposerModelRepository,
        target: ComposerModelTarget?,
        currentModel: String?,
        selection: Binding<ComposerModel?>,
        isDisabled: Bool = false
    ) {
        self.repository = repository
        self.target = target
        self.currentModel = currentModel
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
            return "답장할 봇 선택"
        case .all:
            return "모든 봇에게 답장"
        case .bot(_, let displayName):
            let trimmed = displayName.trimmingCharacters(in: .whitespacesAndNewlines)
            return "\(trimmed.isEmpty ? "봇" : trimmed)만 답장"
        }
    }
}

enum ComposerLayoutMetrics {
    static let maxWidth = AgentFlowComponentSize.composerMaxWidth
    static let minHeight = AgentFlowLayout.composerHeight
    static let radius = AgentFlowRadius.lg
    static let inputFontSize: CGFloat = 16
    static let inputMinHeight: CGFloat = 24
    static let visibleLines = 4
    static let inputMaxHeight = inputMinHeight * CGFloat(visibleLines)
    static let buttonTouchTarget = AgentFlowComponentSize.composerButton
    static let buttonTextGap: CGFloat = 10
    static let chevronRightInset: CGFloat = AgentFlowSpace.u3
}

private struct ComposerTypography: ViewModifier {
    func body(content: Content) -> some View {
        let field = content
            .font(.system(size: ComposerLayoutMetrics.inputFontSize, weight: .regular))
            .padding(.horizontal, AgentFlowSpace.u1)
        if #available(iOS 26, macOS 26, *) {
            field.lineHeight(.exact(points: ComposerLayoutMetrics.inputMinHeight))
        } else {
            field.modifier(ComposerFallbackTypography())
        }
    }
}

struct ComposerFallbackTypography: ViewModifier {
    #if os(macOS)
    private static let naturalHeight = NSHostingView(
        rootView: Text("Ag").font(.system(size: ComposerLayoutMetrics.inputFontSize, weight: .regular)).fixedSize()
    ).fittingSize.height
    #endif

    private static func centeredVerticalInset(for leading: CGFloat) -> CGFloat {
        leading / 2
    }

    func body(content: Content) -> some View {
        #if os(iOS)
        let natural = UIFont.systemFont(ofSize: ComposerLayoutMetrics.inputFontSize).lineHeight
        #else
        let natural = Self.naturalHeight
        #endif
        let leading = max(0, ComposerLayoutMetrics.inputMinHeight - natural)
        content.lineSpacing(leading).padding(.vertical, Self.centeredVerticalInset(for: leading))
    }
}

struct ComposerCandidate: Identifiable {
    let id: String
    let prefix: String
    let title: String
    let detail: String
    let select: () -> Void
}

struct ComposerCandidateList: View {
    @Environment(\.colorScheme) private var colorScheme
    let title: String?
    let items: [ComposerCandidate]

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let rowHeight = AgentFlowComponentSize.controlLg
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
                            HStack(spacing: AgentFlowSpace.u2_5) {
                                Text(item.prefix)
                                    .font(AgentFlowFont.title)
                                    .foregroundStyle(palette.fg2)
                                    .accessibilityHidden(true)
                                Text(item.title)
                                    .font(AgentFlowFont.body)
                                    .foregroundStyle(palette.fg)
                                    .lineLimit(1)
                                Spacer(minLength: 0)
                                Text(item.detail)
                                    .font(AgentFlowFont.ui)
                                    .foregroundStyle(palette.fg3)
                                    .lineLimit(1)
                                    .truncationMode(.middle)
                            }
                            .padding(.horizontal, AgentFlowSpace.u3)
                            .frame(maxWidth: .infinity, minHeight: rowHeight)
                            .contentShape(Rectangle())
                        }
                        .buttonStyle(.plain)
                        .accessibilityIdentifier(item.id)
                    }
                }
            }
            .frame(height: CGFloat(min(items.count, 3)) * rowHeight)
        }
    }
}

struct UnifiedChatComposer: View {
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.scenePhase) private var scenePhase
    @StateObject private var voiceController = ComposerVoiceController()
    @State private var availableWidth = ComposerLayoutMetrics.maxWidth
    private enum InputTool {
        case camera, photos, file, voice, recall, mention
        case room(String)
        case quick(String)
    }

    @State private var showingTools = false
    @State private var pendingTool: InputTool?
    @State private var usageState = ComposerUsageState()
    @State private var showCameraSheet = false
    @State private var showPhotosPicker = false
    @State private var showFileImporter = false
    #if os(iOS)
    @State private var selectedPhotoItems: [PhotosPickerItem] = []
    #endif
    @Binding var text: String
    let placeholder: String
    let isSending: Bool
    let canSend: Bool
    let isInputDisabled: Bool
    let isRunning: Bool
    let isStopping: Bool
    let onStop: (() -> Void)?
    var isFocused: FocusState<Bool>.Binding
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
    let footerLabel: String?
    let footerStyle: ComposerFooterStyle
    let cursorEndRequestToken: Int
    let textFieldIdentifier: String
    let sendButtonIdentifier: String
    let voiceButtonIdentifier: String
    let onSubmit: () -> Void

    init(
        text: Binding<String>,
        placeholder: String,
        isSending: Bool,
        canSend: Bool,
        isInputDisabled: Bool = false,
        isRunning: Bool = false,
        isStopping: Bool = false,
        onStop: (() -> Void)? = nil,
        isFocused: FocusState<Bool>.Binding,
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
        footerLabel: String? = nil,
        footerStyle: ComposerFooterStyle = .workspace,
        cursorEndRequestToken: Int = 0,
        textFieldIdentifier: String = "composer-field",
        sendButtonIdentifier: String = "composer-send",
        voiceButtonIdentifier: String = "composer-voice-mic",
        onSubmit: @escaping () -> Void
    ) {
        self._text = text
        self.placeholder = placeholder
        self.isSending = isSending
        self.canSend = canSend
        self.isInputDisabled = isInputDisabled
        self.isRunning = isRunning
        self.isStopping = isStopping
        self.onStop = onStop
        self.isFocused = isFocused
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
        self.footerLabel = footerLabel
        self.footerStyle = footerStyle
        self.cursorEndRequestToken = cursorEndRequestToken
        self.textFieldIdentifier = textFieldIdentifier
        self.sendButtonIdentifier = sendButtonIdentifier
        self.voiceButtonIdentifier = voiceButtonIdentifier
        self.onSubmit = onSubmit
    }

    @Environment(\.composerUsageSource) private var usageSource

    private var usageID: String? {
        ComposerUsageSource.sessionID(for: modelConfig?.target, roomID: roomUsageID)
    }

    private var usageScope: ComposerUsageScope? {
        guard let usageSource, let usageID, !usageID.isEmpty else { return nil }
        return ComposerUsageScope(profile: usageSource.profile, sessionID: usageID)
    }

    private var canUseVoice: Bool { !isInputDisabled && !isSending }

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
        let shape = RoundedRectangle(cornerRadius: ComposerLayoutMetrics.radius, style: .continuous)
        let cardFill = palette.composerColors.surface
        let chipFill = isDark ? palette.s3 : palette.s2
        let shadowColor = AgentFlowElevation.lift2.shadowColor(isDark: isDark)
        let shadowRadius = AgentFlowElevation.lift2.shadowRadius(isDark: isDark)
        let shadowY = AgentFlowElevation.lift2.shadowY()
        let inRoom = replyTargetConfig != nil && modelConfig == nil
        let currentAttachments = attachments?.wrappedValue ?? []
        let compact = availableWidth < ComposerLayoutMetrics.buttonTouchTarget * 6
        let showEffort = availableWidth >= ComposerLayoutMetrics.buttonTouchTarget * 9
        VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
            VoiceStatusBanner(
                state: voiceController.state,
                onOpenSettings: { voiceController.openSettings() },
                onDismiss: { voiceController.dismissBanner() }
            )

            if !candidates.isEmpty {
                ComposerCandidateList(title: candidateTitle, items: candidates)
            }

            VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
                if voiceController.state.isListening {
                    VoiceListeningStrip(onStop: { voiceController.stopListening() })
                }

                if let replyTargetConfig, !inRoom || (replyTargetConfig.visibilityMemberCount ?? 0) > 0 {
                    HStack(alignment: .center, spacing: AgentFlowSpace.u2) {
                        if !inRoom {
                            replyTargetMenu(replyTargetConfig, palette: palette)
                        }

                        Spacer(minLength: AgentFlowSpace.u2)

                        if let count = replyTargetConfig.visibilityMemberCount, count > 0 {
                            Text("\(count)명에게 공개")
                                .font(AgentFlowFont.xxs)
                                .foregroundStyle(palette.fg3)
                                .lineLimit(1)
                                .fixedSize()
                                .accessibilityIdentifier("room-composer-visibility-scope")
                        }
                    }
                    .padding(.horizontal, AgentFlowSpace.u1)
                }

                if let attachmentsBinding = attachments, !attachmentsBinding.wrappedValue.isEmpty {
                    ScrollView(.horizontal, showsIndicators: false) {
                        HStack(spacing: AgentFlowSpace.u2) {
                            ForEach(attachmentsBinding.wrappedValue) { item in
                                HStack(alignment: .center, spacing: AgentFlowSpace.u1) {
                                    if !inRoom {
                                        Image(systemName: item.isImage ? "photo" : "doc")
                                            .font(.system(size: AgentFlowTypeSize.xxxs, weight: .medium))
                                            .foregroundStyle(palette.fg2)
                                    }
                                    Text(item.name)
                                        .font(inRoom ? AgentFlowFont.xxs.weight(.medium) : AgentFlowFont.xxs)
                                        .foregroundStyle(inRoom ? palette.accent : palette.fg)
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
                                            .foregroundStyle(inRoom ? palette.accent : palette.fg3)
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
                                .padding(.leading, inRoom ? AgentFlowSpace.u1 : ComposerLayoutMetrics.buttonTextGap)
                                .padding(.trailing, 0)
                                .frame(minHeight: ComposerLayoutMetrics.buttonTouchTarget)
                                .background(
                                    RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous)
                                        .fill(inRoom ? cardFill.opacity(0.001) : chipFill)
                                )
                                .overlay(
                                    RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous)
                                        .strokeBorder(inRoom ? Color.clear : palette.line, lineWidth: AgentFlowBorder.hairline)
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
                        .padding(.horizontal, AgentFlowSpace.u1)
                    }
                }

                HStack(spacing: AgentFlowSpace.u1) {
                    composerInputField(palette: palette)
                        .frame(minHeight: ComposerLayoutMetrics.buttonTouchTarget, alignment: .topLeading)
                }

                HStack(alignment: .center, spacing: AgentFlowSpace.u1) {
                    if hasTools {
                        plusMenuButton(palette: palette)
                    }
                    Spacer(minLength: 0)
                    if inRoom, let replyTargetConfig {
                        replyTargetMenu(replyTargetConfig, palette: palette)
                    }
                    if let modelConfig {
                        if let target = modelConfig.target {
                            ComposerModelPicker(
                                repository: modelConfig.repository,
                                target: target,
                                currentModel: modelConfig.currentModel,
                                selection: modelConfig.selection,
                                compact: compact,
                                showEffort: showEffort
                            )
                            .composerDisabled(modelConfig.isDisabled)
                        } else {
                            ComposerModelControlLabel(
                                title: modelConfig.selection.wrappedValue?.label
                                    ?? modelConfig.currentModel
                                    ?? "기본 모델",
                                compact: compact,
                                isDisabled: true
                            )
                            .frame(minHeight: ComposerLayoutMetrics.buttonTouchTarget)
                        }
                    }
                    primaryActionControl(palette: palette, isDark: isDark, currentAttachments: currentAttachments)
                        .layoutPriority(1)
                }
            }
            .onGeometryChange(for: CGFloat.self) { $0.size.width } action: { availableWidth = $0 }
            .padding(.horizontal, AgentFlowSpace.u2)
            .padding(.vertical, AgentFlowSpace.u2)
            .frame(maxWidth: ComposerLayoutMetrics.maxWidth, minHeight: ComposerLayoutMetrics.minHeight)
            .background(
                shape.fill(cardFill.shadow(.drop(color: shadowColor, radius: shadowRadius, x: 0, y: shadowY)))
            )
            .overlay(TopHighlightOverlay(cornerRadius: ComposerLayoutMetrics.radius, color: palette.hl))
            .overlay(
                shape.strokeBorder(
                    palette.fieldBorder(focused: isFocused.wrappedValue),
                    lineWidth: isFocused.wrappedValue ? AgentFlowBorder.focus : AgentFlowBorder.hairline
                )
            )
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
                .padding(.horizontal, AgentFlowSpace.u2)
                .accessibilityElement(children: .combine)
                .accessibilityLabel(footerStyle.accessibilityLabel(for: cleanFooter))
                .accessibilityIdentifier(footerStyle.accessibilityIdentifier)
            }
        }
        .padding(.horizontal, AgentFlowLayout.composerHorizontalInset)
        .padding(.top, AgentFlowSpace.u1)
        .padding(.bottom, AgentFlowLayout.composerBottomInset)
        .onChange(of: usageSource?.profile) { _, _ in
            pendingTool = nil
            showingTools = false
            usageState.resetForConnectionChange()
        }
        .onChange(of: usageScope) { _, next in
            pendingTool = nil
            showingTools = false
            usageState.transition(to: next)
        }
        .sheet(isPresented: $showingTools, onDismiss: performTool) {
            inputTools(palette: palette, inRoom: inRoom)
        }
        .onChange(of: scenePhase) { _, newPhase in
            if VoiceLifecyclePolicy.shouldStop(for: newPhase, state: voiceController.state) {
                voiceController.stopListening()
            }
        }
        .onDisappear {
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
    private func composerTextField(palette: AgentFlowPalette) -> some View {
        if #available(iOS 18.0, macOS 15.0, *) {
            SelectableComposerTextField(
                placeholder: placeholder,
                text: $text,
                isFocused: isFocused,
                isInputDisabled: isInputDisabled,
                cursorEndRequestToken: cursorEndRequestToken,
                textFieldIdentifier: textFieldIdentifier,
                foregroundColor: palette.fg,
                placeholderColor: palette.fg3,
                onTextEdited: { updated in
                    voiceController.handleManualEdit(updatedText: updated)
                },
                onSubmit: submitWithVoiceStop
            )
        } else {
            TextField(placeholder, text: $text, prompt: Text(placeholder).foregroundColor(palette.fg3), axis: .vertical)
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
                .composerDisabled(isInputDisabled)
                .modifier(ComposerTypography())
                .foregroundStyle(palette.fg)
                .frame(
                    maxWidth: .infinity,
                    maxHeight: .infinity,
                    alignment: .topLeading
                )
                .clipped()
                .accessibilityIdentifier(textFieldIdentifier)
        }
    }

    @ViewBuilder
    private func composerInputField(palette: AgentFlowPalette) -> some View {
        Text(text.isEmpty ? " " : text)
            .lineLimit(ComposerLayoutMetrics.visibleLines)
            .modifier(ComposerTypography())
            .frame(
                maxWidth: .infinity,
                minHeight: ComposerLayoutMetrics.inputMinHeight,
                maxHeight: ComposerLayoutMetrics.inputMaxHeight,
                alignment: .topLeading
            )
            .fixedSize(horizontal: false, vertical: true)
            .opacity(0)
            .allowsHitTesting(false)
            .accessibilityHidden(true)
            .overlay(alignment: .topLeading) {
                composerTextField(palette: palette)
            }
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
            HStack(alignment: .center, spacing: AgentFlowSpace.u2) {
                Image(systemName: "bubble.left.and.bubble.right")
                    .font(.system(size: AgentFlowTypeSize.xxs, weight: .semibold))
                    .foregroundStyle(isExplicit ? palette.accent : palette.fg2)
                    .fixedSize()
                Text(replyTargetConfig.contextLabelKo)
                    .font(AgentFlowFont.xxs.weight(.semibold))
                    .foregroundStyle(isExplicit ? palette.accent : palette.fg2)
                    .lineLimit(1)
                    .truncationMode(.tail)
                Image(systemName: "chevron.down")
                    .font(AgentFlowFont.xxxs.weight(.semibold))
                    .foregroundStyle(isExplicit ? palette.accent : palette.fg3)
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
            .padding(.leading, AgentFlowSpace.u1)
            .padding(.trailing, ComposerLayoutMetrics.chevronRightInset)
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
            guard canUseVoice else { return }
            voiceController.toggleListening(currentText: text) { text = $0 }
        case .recall:
            guard !isInputDisabled else { return }
            onRecallQuote?()
        case .mention:
            guard !isInputDisabled, !isSending, candidateTitle != nil else { return }
            text += text.isEmpty || text.last?.isWhitespace == true ? "@" : " @"
            isFocused.wrappedValue = true
        }
    }

    private func plusMenuButton(palette: AgentFlowPalette) -> some View {
        Button {
            isFocused.wrappedValue = false
            showingTools = true
        } label: {
            Image(systemName: "plus")
                .font(.system(size: AgentFlowComponentSize.iconLg, weight: .medium))
                .foregroundStyle(palette.fg)
                .frame(minWidth: ComposerLayoutMetrics.buttonTouchTarget, minHeight: ComposerLayoutMetrics.buttonTouchTarget)
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .background(
            GeometryReader { proxy in
                Color.clear.preference(
                    key: ComposerActionFramePreferenceKey.self,
                    value: ["composer-plus": proxy.frame(in: .global)]
                )
            }
        )
        .accessibilityLabel("입력 도구")
        .accessibilityIdentifier(attachments != nil ? "composer-plus" : "home-composer-plus")
        .fixedSize(horizontal: true, vertical: false)
        .layoutPriority(1)
    }

    private func inputTools(palette: AgentFlowPalette, inRoom: Bool) -> some View {
        NavigationStack {
            List {
                Section {
                    if attachments != nil && !isInputDisabled {
                        Button { selectTool(.file) } label: {
                            Label("파일 추가", systemImage: "paperclip")
                        }
                        #if os(iOS)
                        Button { selectTool(.photos) } label: {
                            Label("사진 선택", systemImage: "photo.on.rectangle")
                        }
                        if CameraImagePickerSheet.isCameraAvailable {
                            Button { selectTool(.camera) } label: {
                                Label("카메라 촬영", systemImage: "camera")
                            }
                        }
                        #endif
                    }
                    if canUseVoice {
                        if candidateTitle != nil {
                            Button { selectTool(.mention) } label: {
                                HStack {
                                    Label("봇 멘션", systemImage: "at")
                                    Spacer()
                                    Text("@").font(AgentFlowFont.mono).foregroundStyle(palette.fg3)
                                }
                            }
                        }
                        Button { selectTool(.voice) } label: {
                            Label(voiceController.state.isActive ? "음성 입력 중지" : "음성 입력",
                                  systemImage: voiceController.state.isActive ? "mic.slash" : "mic")
                        }
                        .accessibilityIdentifier(inRoom ? "room-composer-voice-menu-item" : voiceButtonIdentifier)
                    }
                }
                Section {
                    ForEach(roomTools) { tool in
                        Button { selectTool(.room(tool.id)) } label: {
                            Label(tool.title, systemImage: tool.systemImage)
                        }
                        .accessibilityIdentifier(tool.id)
                    }
                    if onRecallQuote != nil, !isInputDisabled, !inRoom {
                        Button { selectTool(.recall) } label: {
                            Label("이전 지시 인용", systemImage: "text.quote")
                        }
                        .accessibilityIdentifier("composer-recall-quote-menu-item")
                    }
                    if onQuickAction != nil {
                        ForEach(quickActions) { item in
                            Button { selectTool(.quick(item.id)) } label: {
                                Label(item.title, systemImage: item.systemImage)
                            }
                            .accessibilityIdentifier(item.id)
                        }
                    }
                }
                if let usageSource {
                    Section {
                        if let scope = usageScope {
                            ComposerUsageButton(
                                repository: usageSource.repository,
                                compactionRepository: usageSource.compactionRepository,
                                scope: scope,
                                busy: isRunning || isSending,
                                state: $usageState,
                                canMutate: usageSource.canMutateCompaction,
                                mutationDisabledReason: usageSource.mutationDisabledReason
                            )
                            .id(scope)
                        }
                        MobileSubscriptionServices(selected: modelConfig?.selection.wrappedValue?.accountId)
                    }
                }
            }
            .tint(palette.fg)
            .listStyle(.plain)
            .navigationTitle("입력 도구")
            #if os(iOS)
            .navigationBarTitleDisplayMode(.inline)
            #endif
            .toolbar {
                ToolbarItem(placement: .confirmationAction) {
                    Button { showingTools = false } label: {
                        Image(systemName: "xmark")
                            .frame(width: AgentFlowComponentSize.composerButton, height: AgentFlowComponentSize.composerButton)
                            .contentShape(Rectangle())
                    }
                    .accessibilityLabel("닫기")
                    .accessibilityIdentifier("composer-tools-close")
                }
            }
        }
        .presentationDetents([.fraction(AgentFlowLayout.composerToolsFraction), .large])
        .presentationDragIndicator(.visible)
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
                Circle()
                    .fill(palette.composerColors.stoppingFill)
                    .overlay(
                        Circle()
                            .strokeBorder(isDark ? palette.line2 : Color.clear, lineWidth: AgentFlowBorder.hairline)
                    )
                    .frame(width: 34, height: 34)
                    .overlay {
                        ProgressView()
                            .controlSize(.small)
                            .tint(palette.composerColors.stoppingInk)
                    }
                    .frame(
                        minWidth: ComposerLayoutMetrics.buttonTouchTarget,
                        minHeight: ComposerLayoutMetrics.buttonTouchTarget
                    )
                    .contentShape(Circle())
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
            hasStopHandler: onStop != nil
        ), let onStop {
            Button {
                voiceController.stopListening()
                onStop()
            } label: {
                Circle()
                    .fill(isDark ? palette.s3 : palette.action)
                    .overlay(
                        Circle()
                            .strokeBorder(isDark ? palette.line2 : Color.clear, lineWidth: AgentFlowBorder.hairline)
                    )
                    .frame(width: 34, height: 34)
                    .overlay {
                        Image(systemName: "stop.fill")
                            .font(.system(size: AgentFlowTypeSize.xxxs, weight: .semibold))
                            .foregroundStyle(isDark ? palette.fg : palette.actionInk)
                    }
                    .frame(
                        minWidth: ComposerLayoutMetrics.buttonTouchTarget,
                        minHeight: ComposerLayoutMetrics.buttonTouchTarget
                    )
                    .contentShape(Circle())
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
                RoundedRectangle(cornerRadius: AgentFlowRadius.sm)
                    .fill(canSend ? palette.action : palette.s3)
                    .overlay(
                        RoundedRectangle(cornerRadius: AgentFlowRadius.sm)
                            .strokeBorder(canSend ? Color.clear : palette.line, lineWidth: AgentFlowBorder.hairline)
                    )
                    .frame(width: ComposerLayoutMetrics.buttonTouchTarget, height: ComposerLayoutMetrics.buttonTouchTarget)
                    .overlay {
                        if isSending {
                            ProgressView()
                                .controlSize(.small)
                                .tint(canSend ? palette.actionInk : palette.fg3)
                        } else {
                            Image(systemName: "arrow.up")
                                .font(.system(size: AgentFlowComponentSize.iconLg, weight: .semibold))
                                .foregroundStyle(canSend ? palette.actionInk : palette.fg3)
                        }
                    }
                    .frame(
                        minWidth: ComposerLayoutMetrics.buttonTouchTarget,
                        minHeight: ComposerLayoutMetrics.buttonTouchTarget
                    )
                    .contentShape(RoundedRectangle(cornerRadius: AgentFlowRadius.sm))
            }
            .buttonStyle(TactilePillButtonStyle())
            .composerDisabled(!canSend)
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

    private func submitWithVoiceStop() {
        guard canSend else { return }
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
    let placeholder: String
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
        TextField(placeholder, text: $text, selection: $textSelection, prompt: Text(placeholder).foregroundColor(placeholderColor), axis: .vertical)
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
            .composerDisabled(isInputDisabled)
            .modifier(ComposerTypography())
            .foregroundStyle(foregroundColor)
            .frame(
                maxWidth: .infinity,
                maxHeight: .infinity,
                alignment: .topLeading
            )
            .clipped()
            .accessibilityIdentifier(textFieldIdentifier)
    }
}
