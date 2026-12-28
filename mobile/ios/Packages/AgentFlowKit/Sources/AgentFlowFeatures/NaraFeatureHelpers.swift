import AgentFlowDesignSystem
import AgentFlowDomain
import SwiftUI

public enum NaraLoadState: Sendable, Equatable {
    case loading
    case ready
    case offline
    case failed

    public var isFailed: Bool {
        self == .failed
    }

    public static func forUsageValue(
        hasValue: Bool,
        isLoading: Bool,
        isStale: Bool,
        hasLoadError: Bool
    ) -> NaraLoadState {
        if hasValue {
            return isStale ? .offline : .ready
        }
        if hasLoadError {
            return .failed
        }
        return isLoading ? .loading : .ready
    }
}

public struct NaraReconnectionNote: View {
    private let onReconnect: () -> Void

    public init(onReconnect: @escaping () -> Void) {
        self.onReconnect = onReconnect
    }

    public var body: some View {
        NaraNote(
            message: NaraCopy.connectionExpired,
            tone: .failed,
            actionTitle: NaraCopy.reconnect,
            actionIdentifier: "connection-expired-reconnect",
            onAction: onReconnect
        )
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("connection-expired-note")
    }
}

@MainActor
struct NaraSingleSlotAlertPresenter: ViewModifier {
    @Environment(\.naraSheetCoordinator) private var sharedCoordinator
    @State private var localCoordinator = NaraSheetCoordinator()
    let model: NaraAlertModel?
    let onPrimary: () -> Void
    let onSecondary: () -> Void

    private var coordinator: NaraSheetCoordinator {
        sharedCoordinator ?? localCoordinator
    }

    private var activeModel: NaraAlertModel? {
        guard let model, coordinator.activeAlert?.id == model.id else { return nil }
        return model
    }

    static func sync(
        oldValue: NaraAlertModel?,
        newValue: NaraAlertModel?,
        coordinator: NaraSheetCoordinator,
        onRejected: () -> Void
    ) {
        if let oldValue, oldValue.id != newValue?.id, coordinator.activeAlert?.id == oldValue.id {
            coordinator.dismissAlert()
        }
        guard let newValue else { return }
        if coordinator.activeAlert?.id == newValue.id {
            return
        }
        if !coordinator.presentAlert(newValue) {
            onRejected()
        }
    }

    func body(content: Content) -> some View {
        content
            .onChange(of: model, initial: true) { oldValue, newValue in
                Self.sync(
                    oldValue: oldValue,
                    newValue: newValue,
                    coordinator: coordinator,
                    onRejected: onSecondary
                )
            }
            .onDisappear {
                if let model, coordinator.activeAlert?.id == model.id {
                    coordinator.dismissAlert()
                }
            }
            .alert(
                activeModel?.title ?? "",
                isPresented: Binding(
                    get: { activeModel != nil },
                    set: { isPresented in
                        if !isPresented, let model, coordinator.activeAlert?.id == model.id {
                            coordinator.dismissAlert()
                            onSecondary()
                        }
                    }
                ),
                presenting: activeModel
            ) { alert in
                Button(alert.primaryLabel) {
                    coordinator.dismissAlert()
                    onPrimary()
                }
                if let secondary = alert.secondaryLabel {
                    Button(secondary, role: .cancel) {
                        coordinator.dismissAlert()
                        onSecondary()
                    }
                }
            } message: { alert in
                Text(verbatim: alert.message)
            }
    }
}

extension View {
    func naraManagedAlert(
        model: NaraAlertModel?,
        onPrimary: @escaping () -> Void,
        onSecondary: @escaping () -> Void = {}
    ) -> some View {
        modifier(NaraSingleSlotAlertPresenter(model: model, onPrimary: onPrimary, onSecondary: onSecondary))
    }
}

public struct NaraFullScreenImageOverlay: View {
    @Environment(\.colorScheme) private var colorScheme
    private let title: String
    private let image: Image
    private let caption: String?
    private let onDismiss: () -> Void

    public init(
        title: String,
        image: Image,
        caption: String? = nil,
        onDismiss: @escaping () -> Void
    ) {
        self.title = title
        self.image = image
        self.caption = caption
        self.onDismiss = onDismiss
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        NaraOverlay(title: title, onDismiss: onDismiss) {
            VStack(spacing: AgentFlowSpace.u3) {
                ScrollView([.horizontal, .vertical]) {
                    image
                        .resizable()
                        .scaledToFit()
                        .frame(maxWidth: .infinity, maxHeight: .infinity)
                        .padding(AgentFlowSpace.u3)
                }
                if let caption, !caption.isEmpty {
                    Text(verbatim: caption)
                        .font(AgentFlowFont.xxs)
                        .foregroundStyle(palette.fg3)
                        .multilineTextAlignment(.leading)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .padding(.horizontal, AgentFlowSpace.u4)
                        .padding(.bottom, AgentFlowSpace.u4)
                }
            }
        }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("nara-image-overlay")
    }
}

@MainActor
enum NaraSheetSlotHelper {
    @discardableResult
    static func acquire(
        id: String,
        coordinator: NaraSheetCoordinator?
    ) -> Bool {
        guard let coordinator else { return true }
        return coordinator.presentSheet(id: id)
    }

    static func release(
        id: String,
        coordinator: NaraSheetCoordinator?
    ) {
        coordinator?.dismissSheet(id: id)
    }
}

extension NaraAlertModel {
    static func deleteBotConfirmation(idPrefix: String, bot: BotSummary) -> NaraAlertModel {
        NaraAlertModel(
            id: "\(idPrefix)-\(bot.id)",
            title: UserFacingCopy.deleteBotConfirmTitle,
            message: UserFacingCopy.deleteBotConfirmMessage(botName: bot.displayName),
            primaryLabel: "삭제",
            secondaryLabel: NaraCopy.cancelFallback
        )
    }
}

struct DeleteBotConfirmAlertOverlay: View {
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.naraSheetCoordinator) private var sheetCoordinator
    let idPrefix: String
    let bot: BotSummary
    let estopActive: Bool
    let onDeleteBot: ((String) -> Void)?
    let onDismiss: () -> Void

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        ZStack {
            palette.scrim
                .ignoresSafeArea()
                .onTapGesture {
                    dismiss()
                }
            NaraAlert(
                model: .deleteBotConfirmation(idPrefix: idPrefix, bot: bot),
                onPrimary: {
                    if !estopActive {
                        onDeleteBot?(bot.id)
                    }
                    dismiss()
                },
                onSecondary: {
                    dismiss()
                }
            )
            .padding(.horizontal, AgentFlowSpace.u4)
        }
    }

    private func dismiss() {
        sheetCoordinator?.dismissAlert()
        onDismiss()
    }
}
