import AgentFlowDesignSystem
import AgentFlowDomain
import SwiftUI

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

struct UnifiedChatComposer: View {
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.scenePhase) private var scenePhase
    @StateObject private var voiceController = ComposerVoiceController()
    @Binding var text: String
    let placeholder: String
    let isSending: Bool
    let canSend: Bool
    let isInputDisabled: Bool
    var isFocused: FocusState<Bool>.Binding
    let quickActions: [HomeComposerQuickAction]
    let onQuickAction: ((HomeComposerQuickAction.Destination) -> Void)?
    let modelConfig: UnifiedComposerModelConfig?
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
        isFocused: FocusState<Bool>.Binding,
        quickActions: [HomeComposerQuickAction] = [],
        onQuickAction: ((HomeComposerQuickAction.Destination) -> Void)? = nil,
        modelConfig: UnifiedComposerModelConfig? = nil,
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
        self.isFocused = isFocused
        self.quickActions = quickActions
        self.onQuickAction = onQuickAction
        self.modelConfig = modelConfig
        self.textFieldIdentifier = textFieldIdentifier
        self.sendButtonIdentifier = sendButtonIdentifier
        self.voiceButtonIdentifier = voiceButtonIdentifier
        self.onSubmit = onSubmit
    }

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let isDark = colorScheme == .dark
        let shape = RoundedRectangle(cornerRadius: 24, style: .continuous)
        let cardFill = isDark ? palette.s2 : palette.s1
        let chipFill = isDark ? palette.s3 : palette.s2
        let shadowColor = AgentFlowElevation.lift2.shadowColor(isDark: isDark)
        let shadowRadius = AgentFlowElevation.lift2.shadowRadius(isDark: isDark)
        let shadowY = AgentFlowElevation.lift2.shadowY()

        VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
            VoiceStatusBanner(
                state: voiceController.state,
                onOpenSettings: { voiceController.openSettings() },
                onDismiss: { voiceController.dismissBanner() }
            )

            VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
                if voiceController.state.isListening {
                    VoiceListeningStrip(onStop: { voiceController.stopListening() })
                }

                TextField(placeholder, text: $text, axis: .vertical)
                    .focused(isFocused)
                    .lineLimit(1...4)
                    .submitLabel(.send)
                    .onSubmit {
                        submitWithVoiceStop()
                    }
                    .onChange(of: text) { _, updated in
                        voiceController.handleManualEdit(updatedText: updated)
                    }
                    .composerDisabled(isInputDisabled)
                    .font(AgentFlowFont.body)
                    .foregroundStyle(palette.fg)
                    .padding(.horizontal, AgentFlowSpace.u1)
                    .padding(.vertical, 6)
                    .frame(minHeight: 38)
                    .accessibilityIdentifier(textFieldIdentifier)

                HStack(spacing: AgentFlowSpace.u2) {
                    if !quickActions.isEmpty, let onQuickAction {
                        Menu {
                            ForEach(quickActions) { item in
                                Button {
                                    onQuickAction(item.destination)
                                } label: {
                                    Label(item.title, systemImage: item.systemImage)
                                }
                            }
                        } label: {
                            Circle()
                                .fill(chipFill)
                                .overlay(Circle().strokeBorder(palette.line, lineWidth: 1))
                                .frame(width: 34, height: 34)
                                .overlay {
                                    Image(systemName: "plus")
                                        .font(.system(size: 14, weight: .semibold))
                                        .foregroundStyle(palette.fg2)
                                }
                                .frame(minWidth: 44, minHeight: 44)
                                .contentShape(Circle())
                        }
                        .accessibilityLabel("빠른 작업 메뉴")
                        .accessibilityIdentifier("home-composer-plus")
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

                        Button {
                            submitWithVoiceStop()
                        } label: {
                            Circle()
                                .fill(palette.action.opacity(canSend ? 1.0 : 0.28))
                                .frame(width: 34, height: 34)
                                .overlay {
                                    if isSending {
                                        ProgressView()
                                            .controlSize(.small)
                                            .tint(palette.actionInk)
                                    } else {
                                        Image(systemName: "arrow.up")
                                            .font(.system(size: 15, weight: .semibold))
                                            .foregroundStyle(palette.actionInk)
                                    }
                                }
                                .frame(minWidth: 44, minHeight: 44)
                                .contentShape(Circle())
                        }
                        .buttonStyle(TactilePillButtonStyle())
                        .composerDisabled(!canSend)
                        .accessibilityLabel("보내기")
                        .accessibilityIdentifier(sendButtonIdentifier)
                    }
                }
            }
            .padding(.horizontal, AgentFlowSpace.u3)
            .padding(.top, AgentFlowSpace.u2)
            .padding(.bottom, AgentFlowSpace.u1)
            .background(
                shape.fill(cardFill.shadow(.drop(color: shadowColor, radius: shadowRadius, x: 0, y: shadowY)))
            )
            .overlay(TopHighlightOverlay(cornerRadius: 24, color: palette.hl))
            .overlay(shape.strokeBorder(palette.line2, lineWidth: 1))
        }
        .padding(.horizontal, AgentFlowSpace.u4)
        .padding(.top, AgentFlowSpace.u1)
        .padding(.bottom, AgentFlowSpace.u2)
        .onChange(of: scenePhase) { _, newPhase in
            if VoiceLifecyclePolicy.shouldStop(for: newPhase, state: voiceController.state) {
                voiceController.stopListening()
            }
        }
        .onDisappear {
            voiceController.stopListening()
        }
    }

    private func submitWithVoiceStop() {
        guard canSend else { return }
        voiceController.stopListening()
        onSubmit()
    }
}
