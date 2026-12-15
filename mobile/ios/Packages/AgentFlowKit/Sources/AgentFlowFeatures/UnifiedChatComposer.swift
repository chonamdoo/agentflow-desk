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
    static let inputFontSize: CGFloat = 16
    static let inputMinHeight: CGFloat = 24
    static let visibleLines = 4
    static let inputMaxHeight = inputMinHeight * CGFloat(visibleLines)
    static let buttonTouchTarget: CGFloat = 44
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
    let attachments: Binding<[ChatAttachmentDraft]>?
    let onAttachmentError: ((String) -> Void)?
    let roomTools: [ComposerRoomToolAction]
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
        attachments: Binding<[ChatAttachmentDraft]>? = nil,
        onAttachmentError: ((String) -> Void)? = nil,
        roomTools: [ComposerRoomToolAction] = [],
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
        self.attachments = attachments
        self.onAttachmentError = onAttachmentError
        self.roomTools = roomTools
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

    private var usesSingleRowRoomLayout: Bool {
        replyTargetConfig != nil && modelConfig == nil
    }

    private var hasSingleRowPlusMenuItems: Bool {
        (attachments != nil && !isInputDisabled)
            || (!isInputDisabled && !isSending)
            || !roomTools.isEmpty
            || (!quickActions.isEmpty && onQuickAction != nil)
    }

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let isDark = colorScheme == .dark
        let shape = RoundedRectangle(cornerRadius: AgentFlowLegacyRadius.v24, style: .continuous)
        let cardFill = palette.composerColors.surface
        let chipFill = isDark ? palette.s3 : palette.s2
        let shadowColor = AgentFlowElevation.lift2.shadowColor(isDark: isDark)
        let shadowRadius = AgentFlowElevation.lift2.shadowRadius(isDark: isDark)
        let shadowY = AgentFlowElevation.lift2.shadowY()
        let singleRow = usesSingleRowRoomLayout
        let currentAttachments = attachments?.wrappedValue ?? []
        let showInlineVoiceInSingleRow = voiceController.state.isListening
            || (text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty && currentAttachments.isEmpty)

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

                if let replyTargetConfig {
                    HStack(alignment: .center, spacing: AgentFlowSpace.u2) {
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
                                    if !singleRow {
                                        Image(systemName: item.isImage ? "photo" : "doc")
                                            .font(.system(size: AgentFlowTypeSize.xxxs, weight: .medium))
                                            .foregroundStyle(palette.fg2)
                                    }
                                    Text(item.name)
                                        .font(singleRow ? AgentFlowFont.xxs.weight(.medium) : AgentFlowFont.xxs)
                                        .foregroundStyle(singleRow ? palette.accent : palette.fg)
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
                                            .foregroundStyle(singleRow ? palette.accent : palette.fg3)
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
                                .padding(.leading, singleRow ? AgentFlowSpace.u1 : ComposerLayoutMetrics.buttonTextGap)
                                .padding(.trailing, 0)
                                .frame(minHeight: ComposerLayoutMetrics.buttonTouchTarget)
                                .background(
                                    RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous)
                                        .fill(singleRow ? cardFill.opacity(0.001) : chipFill)
                                )
                                .overlay(
                                    RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous)
                                        .strokeBorder(singleRow ? Color.clear : palette.line, lineWidth: AgentFlowBorder.hairline)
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

                if singleRow {
                    HStack(alignment: .center, spacing: AgentFlowSpace.u2) {
                        if hasSingleRowPlusMenuItems {
                            plusMenuButton(palette: palette, chipFill: chipFill, singleRow: true)
                        }

                        composerInputField(palette: palette)

                        HStack(spacing: AgentFlowSpace.u1) {
                            if showInlineVoiceInSingleRow {
                                voiceMicControl
                            }
                            primaryActionControl(palette: palette, isDark: isDark, currentAttachments: currentAttachments)
                        }
                        .fixedSize(horizontal: true, vertical: false)
                        .layoutPriority(1)
                    }
                    .frame(minHeight: 50)
                } else {
                    composerInputField(palette: palette)

                    HStack(alignment: .center, spacing: ComposerLayoutMetrics.buttonTextGap) {
                        if (!quickActions.isEmpty && onQuickAction != nil) || (attachments != nil && !isInputDisabled) {
                            plusMenuButton(palette: palette, chipFill: chipFill, singleRow: false)
                        }

                        if let modelConfig {
                            if let target = modelConfig.target {
                                ComposerModelPicker(
                                    repository: modelConfig.repository,
                                    target: target,
                                    currentModel: modelConfig.currentModel,
                                    selection: modelConfig.selection
                                )
                                .composerDisabled(modelConfig.isDisabled)
                            } else {
                                ComposerModelChipLabel(
                                    title: modelConfig.selection.wrappedValue?.label
                                        ?? modelConfig.currentModel
                                        ?? "기본 모델",
                                    isDisabled: true
                                )
                                .frame(minHeight: 44)
                            }
                        }

                        Spacer(minLength: 0)

                        HStack(spacing: AgentFlowSpace.u1) {
                            voiceMicControl
                            primaryActionControl(palette: palette, isDark: isDark, currentAttachments: currentAttachments)
                        }
                        .fixedSize(horizontal: true, vertical: false)
                        .layoutPriority(1)
                    }
                }
            }
            .padding(.horizontal, singleRow ? AgentFlowSpace.u2_5 : AgentFlowSpace.u3)
            .padding(.top, singleRow ? AgentFlowSpace.u1_5 : AgentFlowSpace.u2)
            .padding(.bottom, AgentFlowSpace.u2)
            .background(
                shape.fill(cardFill.shadow(.drop(color: shadowColor, radius: shadowRadius, x: 0, y: shadowY)))
            )
            .overlay(TopHighlightOverlay(cornerRadius: AgentFlowLegacyRadius.v24, color: palette.hl))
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
        .padding(.horizontal, singleRow ? AgentFlowSpace.u3_5 : AgentFlowSpace.u4)
        .padding(.top, AgentFlowSpace.u1)
        .padding(.bottom, singleRow ? AgentFlowSpace.u1 : AgentFlowSpace.u2)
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
                onTextEdited: { updated in
                    voiceController.handleManualEdit(updatedText: updated)
                },
                onSubmit: submitWithVoiceStop
            )
        } else {
            TextField(placeholder, text: $text, axis: .vertical)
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

    @ViewBuilder
    private func plusMenuButton(palette: AgentFlowPalette, chipFill: Color, singleRow: Bool) -> some View {
        Menu {
            if attachments != nil && !isInputDisabled {
                #if os(iOS)
                if CameraImagePickerSheet.isCameraAvailable {
                    Button {
                        showCameraSheet = true
                    } label: {
                        Label("카메라 촬영", systemImage: "camera")
                    }
                }
                Button {
                    showPhotosPicker = true
                } label: {
                    Label("사진 선택", systemImage: "photo.on.rectangle")
                }
                #endif
                Button {
                    showFileImporter = true
                } label: {
                    Label("파일 선택", systemImage: "paperclip")
                }
            }
            if singleRow && !isInputDisabled && !isSending {
                Divider()
                Button {
                    voiceController.toggleListening(currentText: text) { updated in
                        text = updated
                    }
                } label: {
                    Label(
                        voiceController.state.isActive ? "음성 입력 중지" : "음성 입력",
                        systemImage: voiceController.state.isActive ? "mic.slash" : "mic"
                    )
                }
                .accessibilityIdentifier("room-composer-voice-menu-item")
            }
            if !roomTools.isEmpty {
                Divider()
                ForEach(roomTools) { tool in
                    Button {
                        tool.action()
                    } label: {
                        Label(tool.title, systemImage: tool.systemImage)
                    }
                    .accessibilityIdentifier(tool.id)
                }
            }
            if !quickActions.isEmpty, let onQuickAction {
                if attachments != nil && !isInputDisabled {
                    Divider()
                }
                ForEach(quickActions) { item in
                    Button {
                        onQuickAction(item.destination)
                    } label: {
                        Label(item.title, systemImage: item.systemImage)
                    }
                }
            }
        } label: {
            Group {
                if singleRow {
                    Image(systemName: "plus")
                        .font(.system(size: AgentFlowLegacyTypeSize.v19, weight: .regular))
                        .foregroundStyle(palette.fg)
                        .frame(
                            minWidth: ComposerLayoutMetrics.buttonTouchTarget,
                            minHeight: ComposerLayoutMetrics.buttonTouchTarget
                        )
                        .contentShape(Circle())
                } else {
                    Circle()
                        .fill(chipFill)
                        .overlay(Circle().strokeBorder(palette.line, lineWidth: AgentFlowBorder.hairline))
                        .frame(width: 34, height: 34)
                        .overlay {
                            Image(systemName: "plus")
                                .font(.system(size: AgentFlowLegacyTypeSize.v14, weight: .semibold))
                                .foregroundStyle(palette.fg2)
                        }
                        .frame(
                            minWidth: ComposerLayoutMetrics.buttonTouchTarget,
                            minHeight: ComposerLayoutMetrics.buttonTouchTarget
                        )
                        .contentShape(Circle())
                }
            }
        }
        #if os(macOS)
        .menuStyle(.button)
        .buttonStyle(.plain)
        #endif
        .menuIndicator(.hidden)
        .frame(
            minWidth: ComposerLayoutMetrics.buttonTouchTarget,
            minHeight: ComposerLayoutMetrics.buttonTouchTarget
        )
        .background(
            GeometryReader { proxy in
                Color.clear.preference(
                    key: ComposerActionFramePreferenceKey.self,
                    value: ["composer-plus": proxy.frame(in: .global)]
                )
            }
        )
        .accessibilityLabel(attachments != nil ? "첨부 및 빠른 작업" : "빠른 작업 메뉴")
        .accessibilityIdentifier(attachments != nil ? "composer-plus" : "home-composer-plus")
        .fixedSize(horizontal: true, vertical: false)
        .layoutPriority(1)
    }

    @ViewBuilder
    private var voiceMicControl: some View {
        VoiceMicButton(
            isListening: voiceController.state.isActive,
            isDisabled: isInputDisabled || isSending,
            identifier: voiceButtonIdentifier,
            onTap: {
                voiceController.toggleListening(currentText: text) { updated in
                    text = updated
                }
            }
        )
        .background(
            GeometryReader { proxy in
                Color.clear.preference(
                    key: ComposerActionFramePreferenceKey.self,
                    value: [voiceButtonIdentifier: proxy.frame(in: .global)]
                )
            }
        )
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
                    .frame(minWidth: 44, minHeight: 44)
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
                    .frame(minWidth: 44, minHeight: 44)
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
                Circle()
                    .fill(canSend ? palette.action : palette.s3)
                    .overlay(
                        Circle()
                            .strokeBorder(canSend ? Color.clear : palette.line, lineWidth: AgentFlowBorder.hairline)
                    )
                    .frame(width: usesSingleRowRoomLayout ? 40 : 34, height: usesSingleRowRoomLayout ? 40 : 34)
                    .overlay {
                        if isSending {
                            ProgressView()
                                .controlSize(.small)
                                .tint(canSend ? palette.actionInk : palette.fg3)
                        } else {
                            Image(systemName: "arrow.up")
                                .font(.system(size: AgentFlowTypeSize.ui, weight: .semibold))
                                .foregroundStyle(canSend ? palette.actionInk : palette.fg3)
                        }
                    }
                    .frame(minWidth: 44, minHeight: 44)
                    .contentShape(Circle())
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
    let onTextEdited: (String) -> Void
    let onSubmit: () -> Void
    @State private var textSelection: TextSelection?
    @State private var appliedCursorToken: Int = 0

    var body: some View {
        TextField(placeholder, text: $text, selection: $textSelection, axis: .vertical)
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
