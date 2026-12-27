import AgentFlowDesignSystem
import AgentFlowDomain
import SwiftUI

struct SecretRequestCard: View {
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.openURL) private var openURL
    @FocusState private var focusedField: String?
    @State private var pageAlert: NaraAlertModel?
    let request: SecretRequest
    let model: SecretRequestModel

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        Group {
            switch model.state.cardState(for: request) {
            case .input(let failure):
                SecretRequestFrame(title: request.label) { input(failure: failure, palette: palette) }
            case .locked(let lock):
                SecretRequestFrame(title: request.label) { SecretRequestText(text: lock.message) }
            case .ended(let failure):
                SecretRequestOutcomeLine(systemImage: "stop.circle", text: failure.message)
            case .closed(let status, let failure):
                SecretRequestOutcomeLine(status: status, note: failure?.message)
            }
        }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("secret-request-\(request.id)")
    }

    @ViewBuilder
    private func input(failure: SecretRequestFailure?, palette: AgentFlowPalette) -> some View {
        let isSaving = model.state.submittingId == request.id
        SecretRequestText(text: request.reason)
        if let url = request.url {
            Button {
                focusedField = nil
                pageAlert = NaraAlertModel(
                    id: "secret-request-page-\(request.id)",
                    title: SecretRequestCopy.openPageTitle,
                    message: SecretRequestCopy.openPageMessage(url),
                    primaryLabel: SecretRequestCopy.openPageAction,
                    secondaryLabel: NaraCopy.cancelFallback
                )
            } label: {
                Label(SecretRequestCopy.openPage, systemImage: "globe")
                    .font(AgentFlowFont.ui)
                    .foregroundStyle(palette.fg2)
                    .frame(minHeight: AgentFlowLayout.controlMinHeight)
                    .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityIdentifier("secret-request-open-page")
            .naraManagedAlert(
                model: pageAlert,
                onPrimary: {
                    pageAlert = nil
                    openURL(url)
                },
                onSecondary: { pageAlert = nil }
            )
        }
        if model.isScreenCaptured {
            NaraNote(message: SecretRequestCopy.screenCaptured, tone: .neutral)
                .accessibilityIdentifier("secret-request-captured")
        } else {
            VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                ForEach(request.fields) { fieldRow($0, palette: palette) }
            }
        }
        if let failure {
            NaraNote(message: failure.message, tone: .failed)
                .accessibilityIdentifier("secret-request-failure")
        }
        if let blockedReason = model.blockedReason {
            NaraNote(message: blockedReason, tone: .neutral)
                .accessibilityIdentifier("secret-request-blocked")
        }
        Text(SecretRequestCopy.terms)
            .font(AgentFlowFont.xxs)
            .foregroundStyle(palette.fg3)
            .fixedSize(horizontal: false, vertical: true)
        VStack(spacing: AgentFlowSpace.u2) {
            Button(action: save) {
                HStack(spacing: AgentFlowSpace.u2) {
                    if isSaving { ProgressView() }
                    Text(isSaving ? SecretRequestCopy.saving : SecretRequestCopy.save)
                }
            }
            .buttonStyle(AchromaticPrimaryButtonStyle())
            .disabled(!model.canSave(request))
            .accessibilityIdentifier("secret-request-save")
            Button(SecretRequestCopy.decline) {
                focusedField = nil
                model.decline(request)
            }
            .buttonStyle(SecretRequestDeclineStyle())
            .disabled(!model.canDecline(request.id))
            .accessibilityIdentifier("secret-request-decline")
        }
    }

    private func save() {
        focusedField = nil
        model.save(request)
    }

    private func submitFromKeyboard(after field: SecretRequestField) {
        if model.canSave(request) {
            save()
        } else if let index = request.fields.firstIndex(of: field), index + 1 < request.fields.count {
            focusedField = request.fields[index + 1].name
        }
    }

    private func fieldRow(_ field: SecretRequestField, palette: AgentFlowPalette) -> some View {
        let isRevealed = model.isRevealed(request.id, field.name)
        let isLocked = !model.canEdit(request.id)
        let shape = RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous)
        return VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
            Text(field.isOptional ? "\(field.label) \(SecretRequestCopy.optional)" : field.label)
                .font(AgentFlowFont.xxs)
                .foregroundStyle(palette.fg3)
                .fixedSize(horizontal: false, vertical: true)
                .accessibilityHidden(true)
            HStack(spacing: 0) {
                entry(field, isMasked: field.isSecret && !isRevealed, isLocked: isLocked, palette: palette)
                    .textFieldStyle(.plain)
                    .font(AgentFlowFont.body)
                    .foregroundStyle(palette.fg)
                    .autocorrectionDisabled(true)
                    #if canImport(UIKit)
                    .textContentType(.none)
                    .textInputAutocapitalization(.never)
                    #endif
                    .focused($focusedField, equals: field.name)
                    .onSubmit { submitFromKeyboard(after: field) }
                    .frame(minHeight: AgentFlowLayout.controlMinHeight)
                    .padding(.leading, AgentFlowSpace.u3)
                    .padding(.trailing, field.isSecret ? 0 : AgentFlowSpace.u3)
                    .accessibilityLabel(field.isOptional ? "\(field.label) \(SecretRequestCopy.optional)" : field.label)
                    .accessibilityIdentifier("secret-request-field-\(field.name)")
                if field.isSecret {
                    Button {
                        let wasFocused = focusedField == field.name
                        model.toggleReveal(request.id, field.name)
                        if wasFocused { Task { focusedField = field.name } }
                    } label: {
                        Image(systemName: isRevealed ? "eye.slash" : "eye")
                            .font(.system(size: AgentFlowComponentSize.iconMd))
                            .foregroundStyle(palette.fg3)
                            .frame(width: AgentFlowLayout.controlMinHeight, height: AgentFlowLayout.controlMinHeight)
                            .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .accessibilityLabel(SecretRequestCopy.revealLabel(field.label))
                    .accessibilityAddTraits(isRevealed ? .isSelected : [])
                    .accessibilityIdentifier("secret-request-reveal-\(field.name)")
                }
            }
            .background(shape.fill(palette.sunk))
            .overlay {
                if focusedField == field.name {
                    shape.strokeBorder(palette.fg3, lineWidth: AgentFlowBorder.thick)
                }
            }
            .safeTextInputLocked(isLocked, isFocused: focusedField == field.name) {
                if focusedField == field.name { focusedField = nil }
            }
        }
    }

    @ViewBuilder
    private func entry(_ field: SecretRequestField, isMasked: Bool, isLocked: Bool, palette: AgentFlowPalette) -> some View {
        let text = SafeTextInput.binding(
            get: { model.value(request.id, field.name) },
            set: { model.setValue($0, request.id, field.name) },
            isLocked: isLocked
        )
        let prompt = field.placeholder.map { Text(verbatim: $0).foregroundStyle(palette.fg3) }
        if isMasked {
            SecureField(field.label, text: text, prompt: prompt)
        } else {
            TextField(field.label, text: text, prompt: prompt)
        }
    }
}

struct SecretRequestAnnouncedCard: View {
    let requestId: String
    let lock: SecretRequestLock

    var body: some View {
        SecretRequestFrame(title: SecretRequestCopy.cardLabel) { SecretRequestText(text: lock.message) }
            .accessibilityElement(children: .contain)
            .accessibilityIdentifier("secret-request-\(requestId)")
    }
}

private struct SecretRequestFrame<Content: View>: View {
    @Environment(\.colorScheme) private var colorScheme
    let title: String
    @ViewBuilder let content: () -> Content

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
            HStack(alignment: .firstTextBaseline, spacing: AgentFlowSpace.u2) {
                Image(systemName: "lock")
                    .font(.system(size: AgentFlowComponentSize.iconMd))
                    .foregroundStyle(palette.fg3)
                    .frame(width: AgentFlowComponentSize.iconLg)
                    .accessibilityHidden(true)
                Text(verbatim: title)
                    .font(AgentFlowFont.title)
                    .foregroundStyle(palette.fg)
                    .fixedSize(horizontal: false, vertical: true)
                    .accessibilityAddTraits(.isHeader)
            }
            content()
        }
        .padding(AgentFlowSpace.u4)
        .frame(maxWidth: .infinity, alignment: .leading)
        .agentFlowCard()
    }
}

private struct SecretRequestText: View {
    @Environment(\.colorScheme) private var colorScheme
    let text: String

    var body: some View {
        Text(verbatim: text)
            .font(AgentFlowFont.ui)
            .foregroundStyle(AgentFlowPalette.resolved(for: colorScheme).fg2)
            .fixedSize(horizontal: false, vertical: true)
    }
}

private struct SecretRequestOutcomeLine: View {
    @Environment(\.colorScheme) private var colorScheme
    let systemImage: String
    let text: String
    let note: String?

    init(systemImage: String, text: String, note: String? = nil) {
        self.systemImage = systemImage
        self.text = text
        self.note = note
    }

    init(status: SecretRequestStatus, note: String?) {
        let icon = switch status {
        case .pending: "lock"
        case .saved: "checkmark"
        case .declined: "xmark"
        case .cancelled: "stop.circle"
        case .timedOut: "bell"
        }
        self.init(systemImage: icon, text: SecretRequestCopy.outcome(status), note: note)
    }

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        HStack(alignment: .firstTextBaseline, spacing: AgentFlowSpace.u3) {
            Image(systemName: systemImage)
                .font(.system(size: AgentFlowComponentSize.iconSm))
                .frame(width: AgentFlowComponentSize.iconMd)
                .accessibilityHidden(true)
            VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
                Text(text).font(AgentFlowFont.ui)
                if let note { Text(note).font(AgentFlowFont.xxs) }
            }
            .fixedSize(horizontal: false, vertical: true)
        }
        .foregroundStyle(palette.fg3)
        .frame(maxWidth: .infinity, minHeight: AgentFlowLayout.controlMinHeight, alignment: .leading)
        .accessibilityElement(children: .combine)
    }
}

private struct SecretRequestDeclineStyle: ButtonStyle {
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.isEnabled) private var isEnabled

    func makeBody(configuration: Configuration) -> some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let shape = RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous)
        configuration.label
            .font(AgentFlowFont.ui.weight(.semibold))
            .foregroundStyle(isEnabled ? palette.fg3 : palette.fg4)
            .frame(maxWidth: .infinity, minHeight: AgentFlowLayout.controlMinHeight)
            .background(shape.fill(configuration.isPressed ? palette.hov : .clear))
            .overlay(shape.strokeBorder(palette.line, lineWidth: AgentFlowBorder.hairline))
            .contentShape(shape)
    }
}

struct SecretRequestLifecycle: ViewModifier {
    private struct RefreshKey: Hashable {
        let context: SecretRequestContext
        let token: UInt64
        let isActive: Bool
    }

    @Environment(\.scenePhase) private var scenePhase
    let model: SecretRequestModel
    let context: SecretRequestContext
    let refreshToken: UInt64
    let repository: (any SecretRequestRepository)?

    func body(content: Content) -> some View {
        content
            .onChange(of: context, initial: true) { _, next in model.open(next, repository: repository) }
            .task(id: RefreshKey(context: context, token: refreshToken, isActive: scenePhase == .active)) {
                guard scenePhase == .active else { return }
                model.refresh()
            }
            .onChange(of: scenePhase) { _, phase in
                model.captureChanged()
                if phase != .active { model.hideRevealed() }
            }
            .onDisappear { model.discardPlaintext() }
            #if canImport(UIKit)
            .onReceive(NotificationCenter.default.publisher(for: SecretScreenCapture.didChange)) { _ in
                model.captureChanged()
            }
            #endif
    }
}

struct SecretRequestPlacement {
    let leading: [SecretRequest]
    private let byMessage: [String: [SecretRequest]]

    init(settled: [SecretRequest], messages: [ProjectSessionMessage]) {
        var leading: [SecretRequest] = []
        var byMessage: [String: [SecretRequest]] = [:]
        for request in settled {
            let anchor = messages.last { message in
                guard let sentAt = message.createdAt, let askedAt = request.createdAt else { return message.turnId == request.turnId }
                return sentAt <= askedAt
            }
            if let anchor {
                byMessage[anchor.id, default: []].append(request)
            } else {
                leading.append(request)
            }
        }
        self.leading = leading
        self.byMessage = byMessage
    }

    func after(_ messageId: String) -> [SecretRequest] {
        byMessage[messageId] ?? []
    }
}
