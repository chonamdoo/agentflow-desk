import AgentFlowDesignSystem
import AgentFlowDomain
import SwiftUI
#if canImport(UIKit)
import UIKit
#endif

enum AccountManagementRoute: Identifiable, Equatable {
    case add(provider: ProviderId, providerName: String, existingNames: [String] = [])
    case login(accountId: String, title: String)
    case logOut(accountId: String, title: String)
    case delete(accountId: String, title: String)

    var id: String {
        switch self {
        case .add(let provider, _, _): return "add-\(provider.wire)"
        case .login(let accountId, _): return "login-\(accountId)"
        case .logOut(let accountId, _): return "logout-\(accountId)"
        case .delete(let accountId, _): return "delete-\(accountId)"
        }
    }
}

enum AccountLoginFooter: Equatable {
    case none
    case sendPasted
    case cancel
    case retry
    case done

    var title: String? {
        switch self {
        case .none: return nil
        case .sendPasted: return "붙여넣은 주소 보내기"
        case .cancel: return "로그인 취소"
        case .retry: return "다시 시도"
        case .done: return "완료"
        }
    }

    static func resolve(
        attempt: ProviderLoginAttempt?,
        isStarting: Bool,
        hasError: Bool,
        canRelayCallback: Bool
    ) -> AccountLoginFooter {
        guard let attempt else { return !isStarting && hasError ? .retry : .none }
        switch attempt.state {
        case .succeeded: return .done
        case .failed, .cancelled, .expired: return .retry
        case .awaitingUser: return canRelayCallback && attempt.authorizationURL != nil ? .sendPasted : .cancel
        case .starting, .verifying, .unknown: return .cancel
        }
    }
}

enum AccountLoginCopy {
    static func status(_ attempt: ProviderLoginAttempt) -> String {
        switch attempt.state {
        case .starting: return "로그인을 준비하고 있습니다."
        case .awaitingUser: return "로그인을 기다리고 있습니다."
        case .verifying: return "계정을 확인하고 있습니다."
        case .succeeded:
            return attempt.isVerified ? "로그인을 확인했습니다." : "로그인은 끝났지만 계정을 확인하지 못했습니다."
        case .failed: return "로그인하지 못했습니다."
        case .cancelled: return "로그인을 취소했습니다."
        case .expired: return "로그인 시간이 지났습니다."
        case .unknown: return "로그인 상태를 확인하고 있습니다."
        }
    }

    static let pasteGuide = "Safari에서 로그인하면 ‘연결할 수 없음’ 화면이 나올 수 있습니다. 주소창의 localhost 주소를 복사해 아래에 붙여넣어 주세요."
    static let deviceGuide = "브라우저의 기기 로그인 화면에 이 코드를 입력해 주세요."
    static let hostGuide = "로그인 화면이 연결된 컴퓨터에 열립니다. 컴퓨터에서 마치면 여기에 반영됩니다."
    static let relayOff = "붙여넣기 로그인이 꺼져 있습니다. 연결된 컴퓨터에서 로그인을 마쳐 주세요."
    static let managementBody = "로그인은 Safari에서 합니다. 로그인 정보는 연결된 컴퓨터에만 저장합니다."
}

struct AccountManagementSheet: View {
    let route: AccountManagementRoute
    let model: AccountManagementModel
    let onClose: () -> Void
    @State private var alias = ""

    var body: some View {
        switch route {
        case .add(let provider, let providerName, let existingNames):
            if model.attempt != nil || model.hasCreatedAccount {
                AccountLoginSheet(model: model, title: providerName, onClose: onClose) {
                    Task { await model.addAccountAndLogIn(provider: provider, alias: alias, existingNames: existingNames) }
                }
            } else {
                AccountAddSheet(
                    providerName: providerName,
                    existingNames: existingNames,
                    alias: $alias,
                    errorMessage: model.loginError,
                    isSubmitting: model.isStarting,
                    isAccessRevoked: model.isAccessRevoked,
                    onEditAlias: { model.clearLoginError() },
                    onClose: onClose
                ) { submittedAlias in
                    alias = submittedAlias
                    Task { await model.addAccountAndLogIn(provider: provider, alias: submittedAlias, existingNames: existingNames) }
                }
            }
        case .login(let accountId, let title):
            AccountLoginSheet(model: model, title: title, onClose: onClose) {
                Task { await model.logIn(accountId: accountId) }
            }
            .task { await model.logIn(accountId: accountId) }
        case .logOut(let accountId, let title):
            AccountRemovalSheet(model: model, removal: .logOut, accountId: accountId, title: title, onClose: onClose)
        case .delete(let accountId, let title):
            AccountRemovalSheet(model: model, removal: .delete, accountId: accountId, title: title, onClose: onClose)
        }
    }
}

#if os(iOS)
private struct AccountNameTextField: UIViewRepresentable {
    @Binding var text: String
    @Binding var isComposing: Bool
    let commitRequest: Int
    let placeholder: String
    let textColor: Color
    let placeholderColor: Color
    let onCommittedSubmit: (String) -> Void

    final class Coordinator: NSObject, UITextFieldDelegate {
        var parent: AccountNameTextField
        var lastCommitRequest: Int

        init(_ parent: AccountNameTextField) {
            self.parent = parent
            self.lastCommitRequest = parent.commitRequest
        }

        @objc func editingChanged(_ textField: UITextField) {
            let composing = textField.markedTextRange != nil
            parent.isComposing = composing
            parent.text = textField.text ?? ""
        }

        func textFieldDidEndEditing(_ textField: UITextField) {
            parent.isComposing = false
            parent.text = textField.text ?? ""
        }

        func textFieldShouldReturn(_ textField: UITextField) -> Bool {
            if textField.markedTextRange != nil {
                textField.unmarkText()
            }
            let stillComposing = textField.markedTextRange != nil
            let committed = textField.text ?? ""
            parent.isComposing = stillComposing
            parent.text = committed
            if stillComposing {
                return false
            }
            parent.onCommittedSubmit(committed)
            return true
        }
    }

    func makeCoordinator() -> Coordinator {
        Coordinator(self)
    }

    func makeUIView(context: Context) -> UITextField {
        let field = UITextField()
        field.delegate = context.coordinator
        field.addTarget(context.coordinator, action: #selector(Coordinator.editingChanged(_:)), for: .editingChanged)
        field.font = UIFont.preferredFont(forTextStyle: .subheadline)
        field.adjustsFontForContentSizeCategory = true
        field.autocorrectionType = .no
        field.spellCheckingType = .no
        field.autocapitalizationType = .none
        field.returnKeyType = .done
        field.textColor = UIColor(textColor)
        field.attributedPlaceholder = NSAttributedString(
            string: placeholder,
            attributes: [.foregroundColor: UIColor(placeholderColor)]
        )
        field.accessibilityLabel = "계정 이름 (필수)"
        field.accessibilityIdentifier = "account-add-alias"
        field.setContentHuggingPriority(.defaultLow, for: .horizontal)
        field.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        return field
    }

    func updateUIView(_ field: UITextField, context: Context) {
        context.coordinator.parent = self
        field.textColor = UIColor(textColor)
        field.attributedPlaceholder = NSAttributedString(
            string: placeholder,
            attributes: [.foregroundColor: UIColor(placeholderColor)]
        )
        if field.markedTextRange == nil, field.text != text {
            field.text = text
        }
        if context.coordinator.lastCommitRequest != commitRequest {
            context.coordinator.lastCommitRequest = commitRequest
            if field.markedTextRange != nil {
                field.unmarkText()
            }
            let stillComposing = field.markedTextRange != nil
            let committed = field.text ?? ""
            DispatchQueue.main.async {
                self.isComposing = stillComposing
                self.text = committed
                if !stillComposing {
                    self.onCommittedSubmit(committed)
                }
            }
        }
    }
}
#endif

struct AccountAddSheet: View {
    @Environment(\.colorScheme) private var colorScheme
    let providerName: String
    var existingNames: [String] = []
    @Binding var alias: String
    var errorMessage: String? = nil
    var isSubmitting: Bool = false
    var isAccessRevoked: Bool = false
    var onEditAlias: (() -> Void)? = nil
    let onClose: () -> Void
    let onSubmit: (String) -> Void
    @State private var isComposing = false
    @State private var commitRequest = 0

    private var validation: AccountNameValidation {
        AccountNameRules.validate(alias, existingNames: existingNames)
    }

    private var canSubmit: Bool {
        !isSubmitting && !isAccessRevoked && validation.isValid
    }

    private var hintText: String {
        switch validation {
        case .valid(let name):
            let badge = AccountNameRules.previewBadge(for: name, existingAliases: existingNames)
            return badge.isEmpty ? "첫 계정은 아이콘 배지 없이 표시해요." : "아이콘에 표시할 글자 · \(badge)"
        case .invalid(_, let message):
            return alias.isEmpty ? AccountNameRules.defaultHint : message
        }
    }

    private var isInvalidVisible: Bool {
        !isComposing && !alias.isEmpty && !validation.isValid
    }

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        NaraSheet(
            title: "계정 추가",
            onClose: onClose,
            footerTitle: "추가하고 로그인",
            isFooterDisabled: !canSubmit,
            onFooterAction: submitIfValid
        ) {
            VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
                Text(providerName)
                    .font(AgentFlowFont.title)
                    .foregroundStyle(palette.fg)
                    .fixedSize(horizontal: false, vertical: true)
                VStack(alignment: .leading, spacing: AgentFlowSpace.u1_5) {
                    Text("계정 이름 (필수)")
                        .font(AgentFlowFont.xxs.weight(.medium))
                        .foregroundStyle(palette.fg2)
                        .fixedSize(horizontal: false, vertical: true)
                    nameField(palette: palette)
                        .padding(AgentFlowSpace.u3)
                        .frame(minHeight: ComposerLayoutMetrics.buttonTouchTarget)
                        .background(RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous).fill(palette.s2))
                        .overlay(
                            RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous)
                                .strokeBorder(isInvalidVisible ? palette.amb : palette.edge, lineWidth: AgentFlowBorder.hairline)
                        )
                    Text(hintText)
                        .font(AgentFlowFont.xxs)
                        .foregroundStyle(isInvalidVisible ? palette.amb : palette.fg3)
                        .fixedSize(horizontal: false, vertical: true)
                        .accessibilityIdentifier("account-add-alias-hint")
                }
                if isSubmitting {
                    ProgressView("계정을 추가하고 있습니다.").font(AgentFlowFont.xxs)
                }
                if let errorMessage, !errorMessage.isEmpty {
                    NaraNote(message: errorMessage, tone: .failed)
                        .accessibilityIdentifier("account-add-error")
                }
                Text(AccountLoginCopy.managementBody)
                    .font(AgentFlowFont.xxs)
                    .foregroundStyle(palette.fg3)
                    .fixedSize(horizontal: false, vertical: true)
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(.top, AgentFlowSpace.u3)
        }
        .onChange(of: alias) { _, _ in
            onEditAlias?()
        }
        .accessibilityIdentifier("account-add-sheet")
    }

    @ViewBuilder
    private func nameField(palette: AgentFlowPalette) -> some View {
        #if os(iOS)
        AccountNameTextField(
            text: $alias,
            isComposing: $isComposing,
            commitRequest: commitRequest,
            placeholder: "예) 업무용",
            textColor: palette.fg,
            placeholderColor: palette.fg3,
            onCommittedSubmit: submitCommitted
        )
        #else
        TextField("예) 업무용", text: $alias)
            .font(AgentFlowFont.ui)
            .foregroundStyle(palette.fg)
            .autocorrectionDisabled()
            .onSubmit(submitIfValid)
            .accessibilityLabel("계정 이름 (필수)")
            .accessibilityIdentifier("account-add-alias")
        #endif
    }

    private func submitIfValid() {
        guard !isSubmitting, !isAccessRevoked else { return }
        #if os(iOS)
        if isComposing {
            commitRequest += 1
            return
        }
        #endif
        submitCommitted(alias)
    }

    private func submitCommitted(_ candidate: String) {
        guard !isSubmitting, !isAccessRevoked,
              AccountNameRules.validate(candidate, existingNames: existingNames).isValid else {
            return
        }
        onSubmit(candidate)
    }
}

struct AccountLoginSheet: View {
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.openURL) private var openURL
    let model: AccountManagementModel
    let title: String
    let onClose: () -> Void
    let onRetry: () -> Void

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let footer = AccountLoginFooter.resolve(
            attempt: model.attempt,
            isStarting: model.isStarting,
            hasError: model.loginError != nil,
            canRelayCallback: model.canRelayCallback
        )
        NaraSheet(
            title: "계정 로그인",
            onClose: onClose,
            footerTitle: footer.title,
            isFooterDisabled: (footer == .retry && model.isAccessRevoked)
                || (footer == .sendPasted && (model.pasted.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty || model.isSending)),
            onFooterAction: { perform(footer) }
        ) {
            VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
                Text(title).font(AgentFlowFont.title).foregroundStyle(palette.fg)
                    .fixedSize(horizontal: false, vertical: true)
                if model.isStarting {
                    ProgressView("로그인을 준비하고 있습니다.").font(AgentFlowFont.xxs)
                }
                if let attempt = model.attempt {
                    Text(AccountLoginCopy.status(attempt))
                        .font(AgentFlowFont.body).foregroundStyle(palette.fg2)
                        .fixedSize(horizontal: false, vertical: true)
                        .accessibilityIdentifier("account-login-status")
                    if attempt.state == .awaitingUser { awaiting(attempt, palette: palette) }
                }
                if model.didSendCallback, model.attempt?.state.isTerminal == false {
                    Text("주소를 보냈습니다. 결과를 확인하고 있습니다.")
                        .font(AgentFlowFont.xxs).foregroundStyle(palette.fg3)
                        .fixedSize(horizontal: false, vertical: true)
                }
                if let error = model.loginError ?? model.pollError {
                    NaraNote(message: error, tone: .failed)
                        .accessibilityIdentifier("account-login-error")
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(.top, AgentFlowSpace.u3)
        }
        .accessibilityIdentifier("account-login-sheet")
    }

    private func perform(_ footer: AccountLoginFooter) {
        switch footer {
        case .none: return
        case .sendPasted: Task { await model.sendPasted() }
        case .cancel, .done: onClose()
        case .retry: onRetry()
        }
    }

    @ViewBuilder
    private func awaiting(_ attempt: ProviderLoginAttempt, palette: AgentFlowPalette) -> some View {
        if let code = attempt.deviceUserCode {
            Text(code)
                .font(AgentFlowFont.title.monospaced())
                .foregroundStyle(palette.fg)
                .textSelection(.enabled)
                .fixedSize(horizontal: false, vertical: true)
                .accessibilityIdentifier("account-login-device-code")
            Text(AccountLoginCopy.deviceGuide)
                .font(AgentFlowFont.xxs).foregroundStyle(palette.fg3)
                .fixedSize(horizontal: false, vertical: true)
            #if canImport(UIKit)
            Button("코드 복사") { UIPasteboard.general.string = code }
                .buttonStyle(SurfaceSecondaryButtonStyle())
            #endif
        }
        if let url = attempt.authorizationURL {
            Button("Safari에서 로그인 열기") { openURL(url) }
                .buttonStyle(SurfaceSecondaryButtonStyle())
                .accessibilityIdentifier("account-login-open-browser")
            if model.canRelayCallback {
                Text(AccountLoginCopy.pasteGuide)
                    .font(AgentFlowFont.xxs).foregroundStyle(palette.fg3)
                    .fixedSize(horizontal: false, vertical: true)
                pasteField(palette: palette)
            } else {
                Text(AccountLoginCopy.relayOff)
                    .font(AgentFlowFont.xxs).foregroundStyle(palette.fg3)
                    .fixedSize(horizontal: false, vertical: true)
            }
        } else if attempt.deviceUserCode == nil {
            Text(AccountLoginCopy.hostGuide)
                .font(AgentFlowFont.xxs).foregroundStyle(palette.fg3)
                .fixedSize(horizontal: false, vertical: true)
        }
    }

    private func pasteField(palette: AgentFlowPalette) -> some View {
        @Bindable var bound = model
        return TextField(
            "http://localhost:…",
            text: SafeTextInput.binding($bound.pasted, isLocked: model.isSending),
            axis: .vertical
        )
        .lineLimit(2...4)
        .font(AgentFlowFont.monoSmall)
        .foregroundStyle(palette.fg)
        .autocorrectionDisabled()
        #if os(iOS)
        .textInputAutocapitalization(.never)
        #endif
        .padding(AgentFlowSpace.u3)
        .background(RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous).fill(palette.s2))
        .accessibilityIdentifier("account-login-callback-field")
    }
}

enum AccountRemoval: Equatable {
    case logOut
    case delete

    var title: String { self == .logOut ? "로그아웃" : "계정 삭제" }
    var confirmTitle: String { self == .logOut ? "이 계정에서 로그아웃" : "이 계정 삭제" }
    var sheetIdentifier: String { self == .logOut ? "account-logout-sheet" : "account-delete-sheet" }

    static func isConfirmDisabled(impact: AccountRemovalImpact?, isWorking: Bool) -> Bool {
        impact == nil || impact?.isBlocked == true || isWorking
    }

    func lines(_ impact: AccountRemovalImpact) -> [String] {
        var lines = [self == .logOut
            ? "로그아웃하면 다시 로그인하기 전까지 이 계정을 쓸 수 없습니다. 지난 대화 기록은 남습니다."
            : "지우면 이 계정의 로그인 연결이 없어집니다. 지난 대화 기록은 남습니다."]
        if !impact.projectNames.isEmpty {
            let lead = self == .logOut ? "이 계정을 기본으로 쓰는 프로젝트" : "기본 계정이 비는 프로젝트"
            lines.append("\(lead): \(impact.projectNames.joined(separator: ", "))")
        }
        if !impact.automationNames.isEmpty {
            lines.append("영향받는 자동 작업: \(impact.automationNames.joined(separator: ", "))")
        }
        if impact.isBlocked {
            let action = self == .logOut ? "로그아웃할" : "지울"
            lines.append("진행 중이거나 승인을 기다리는 작업이 있어 지금은 \(action) 수 없습니다.")
        }
        return lines
    }
}

struct AccountRemovalSheet: View {
    @Environment(\.colorScheme) private var colorScheme
    let model: AccountManagementModel
    let removal: AccountRemoval
    let accountId: String
    let title: String
    let onClose: () -> Void

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        NaraSheet(
            title: removal.title,
            onClose: onClose,
            footerTitle: removal.confirmTitle,
            isFooterDisabled: AccountRemoval.isConfirmDisabled(impact: model.impact, isWorking: model.isWorking),
            onFooterAction: {
                Task {
                    if await model.confirm(removal, accountId: accountId) { onClose() }
                }
            }
        ) {
            VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
                Text(title).font(AgentFlowFont.title).foregroundStyle(palette.fg)
                    .fixedSize(horizontal: false, vertical: true)
                if let impact = model.impact {
                    ForEach(removal.lines(impact), id: \.self) { line in
                        Text(line).font(AgentFlowFont.body).foregroundStyle(palette.fg2)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                } else if model.actionError == nil {
                    ProgressView("영향을 확인하고 있습니다.").font(AgentFlowFont.xxs)
                }
                if let error = model.actionError {
                    NaraNote(message: error, tone: .failed)
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(.top, AgentFlowSpace.u3)
        }
        .task { await model.loadImpact(accountId: accountId) }
        .accessibilityIdentifier(removal.sheetIdentifier)
    }
}
