import AgentFlowDesignSystem
import AgentFlowDomain
import SwiftUI

public struct LiveSurfaceStageView: View {
    private let viewModel: LiveSurfaceMirrorViewModel
    private let client: (any LiveSurfaceClientProtocol)?
    private let onCaptureScreenshot: ((Data) -> Void)?

    public init(
        viewModel: LiveSurfaceMirrorViewModel,
        client: (any LiveSurfaceClientProtocol)?,
        onCaptureScreenshot: ((Data) -> Void)? = nil
    ) {
        self.viewModel = viewModel
        self.client = client
        self.onCaptureScreenshot = onCaptureScreenshot
    }

    public var body: some View {
        if viewModel.isShowingOverlay {
            LiveSurfaceMirrorView(viewModel: viewModel, client: client, onCaptureScreenshot: onCaptureScreenshot)
        } else {
            LiveSurfaceDevicesView(viewModel: viewModel, client: client)
        }
    }
}

public struct LiveSurfaceDevicesView: View {
    @Environment(\.colorScheme) private var colorScheme
    private let viewModel: LiveSurfaceMirrorViewModel
    private let client: (any LiveSurfaceClientProtocol)?

    public init(viewModel: LiveSurfaceMirrorViewModel, client: (any LiveSurfaceClientProtocol)?) {
        self.viewModel = viewModel
        self.client = client
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let choices = viewModel.choices
        let tiles = LiveSurfaceKind.phoneOrder.compactMap { kind in
            choices.first { $0.kind == kind && viewModel.isActive($0) } ?? choices.first { $0.kind == kind }
        }
        let others = choices.filter { choice in !tiles.contains { $0.id == choice.id } }
        let blocked = viewModel.isReadonly ? [] : choices.filter { $0.unavailableReason != nil }

        VStack(spacing: 0) {
            NaraHead(
                title: "실행 화면",
                leading: NaraHeadAction(
                    id: "live-surface-devices-close",
                    systemImage: "xmark",
                    label: "닫기",
                    action: { viewModel.dismiss(client: client) }
                ),
                actions: [
                    NaraHeadAction(
                        id: "live-surface-devices-refresh",
                        systemImage: "arrow.clockwise",
                        label: "새로 고침",
                        isEnabled: viewModel.openingChoice == nil,
                        action: { Task { await viewModel.openDevices(client: client) } }
                    )
                ]
            )
            Divider().overlay(palette.line)
            ScrollView {
                VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
                    if let message = viewModel.errorMessage, !message.isEmpty {
                        NaraNote(message: message, tone: .failed)
                            .accessibilityIdentifier("live-surface-devices-error")
                    }
                    if viewModel.isReadonly {
                        NaraNote(
                            message: "보기만 할 수 있어요",
                            reason: "조작은 허용한 컴퓨터에서 해요",
                            systemImage: "shield"
                        )
                        .accessibilityIdentifier("live-surface-devices-readonly")
                    }
                    HStack(alignment: .top, spacing: AgentFlowSpace.u2) {
                        ForEach(tiles) { tile($0, palette: palette) }
                    }
                    if !others.isEmpty {
                        VStack(spacing: 0) {
                            ForEach(others) { choice in
                                let rowStatus = viewModel.statusText(of: choice)
                                let rowA11y = choice.unavailableReason.map {
                                    "\(choice.name), \(choice.kind.categoryKo), \(rowStatus), \($0)"
                                } ?? "\(choice.name), \(choice.kind.categoryKo), \(rowStatus)"
                                NaraRow(
                                    title: choice.name,
                                    subtitle: choice.kind.categoryKo,
                                    trailingText: rowStatus,
                                    action: { open(choice) },
                                    leading: { icon(choice.kind, palette: palette) }
                                )
                                .disabled(choice.unavailableReason != nil || viewModel.openingChoice != nil)
                                .accessibilityLabel(rowA11y)
                                .accessibilityIdentifier("live-surface-device-\(choice.id)")
                            }
                        }
                    }
                    ForEach(blocked) { choice in
                        NaraNote(message: choice.targetId == nil ? choice.kind.labelKo : choice.name, reason: choice.unavailableReason)
                            .accessibilityElement(children: .combine)
                            .accessibilityIdentifier(
                                choice.targetId == nil
                                    ? "live-surface-reason-\(choice.kind.rawValue)"
                                    : "live-surface-reason-\(choice.id)"
                            )
                    }
                    Text(footer)
                        .font(AgentFlowFont.xxs)
                        .foregroundStyle(palette.fg3)
                        .fixedSize(horizontal: false, vertical: true)
                        .accessibilityIdentifier("live-surface-devices-guide")
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(.horizontal, AgentFlowSpace.u4)
                .padding(.vertical, AgentFlowSpace.u3)
            }
        }
        .background(palette.bg.ignoresSafeArea())
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("live-surface-devices")
    }

    private var footer: String {
        viewModel.isReadonly
            ? "화면을 누르면 전체 화면으로 볼 수 있어요. 조작은 허용한 컴퓨터에서 해요."
            : "화면을 누르면 전체 화면으로 열려요. 홈, 뒤로, 글자 입력은 거기서 해요."
    }

    private func open(_ choice: LiveSurfaceChoice) {
        Task { await viewModel.open(choice, client: client) }
    }

    private func icon(_ kind: LiveSurfaceKind, palette: AgentFlowPalette) -> some View {
        Image(systemName: kind.systemIconName)
            .font(.system(size: AgentFlowComponentSize.iconLg, weight: .medium))
            .foregroundStyle(palette.fg3)
    }

    private func tile(_ choice: LiveSurfaceChoice, palette: AgentFlowPalette) -> some View {
        let isBlocked = choice.unavailableReason != nil
        let isDimmed = isBlocked || choice.requiresBoot
        let isOpening = viewModel.openingChoice?.id == choice.id
        let status = viewModel.statusText(of: choice)
        let shape = RoundedRectangle(cornerRadius: AgentFlowRadius.lg, style: .continuous)
        return Button { open(choice) } label: {
            VStack(spacing: AgentFlowSpace.u1) {
                shape
                    .fill(choice.isOpen ? palette.sel : palette.s2)
                    .overlay(shape.strokeBorder(palette.line, lineWidth: AgentFlowBorder.hairline))
                    .overlay {
                        if isOpening {
                            ProgressView()
                        } else {
                            icon(choice.kind, palette: palette)
                                .opacity(isDimmed ? AgentFlowOpacity.disabled : 1)
                        }
                    }
                    .frame(maxWidth: .infinity, minHeight: AgentFlowSpace.u9 * 2, maxHeight: AgentFlowSpace.u9 * 2)
                    .padding(.bottom, AgentFlowSpace.u1)
                Text(choice.name)
                    .font(AgentFlowFont.xxs.weight(.medium))
                    .foregroundStyle(isBlocked ? palette.fg3 : palette.fg)
                Text(status)
                    .font(AgentFlowFont.xxxs)
                    .foregroundStyle(isBlocked ? palette.fg3 : palette.fg2)
                if choice.kind.categoryKo != choice.name {
                    Text(choice.kind.categoryKo)
                        .font(AgentFlowFont.xxxs)
                        .foregroundStyle(palette.fg3)
                }
            }
            .multilineTextAlignment(.center)
            .fixedSize(horizontal: false, vertical: true)
            .frame(maxWidth: .infinity)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .disabled(isBlocked || viewModel.openingChoice != nil)
        .accessibilityLabel(
            choice.unavailableReason.map { "\(choice.name), \(choice.kind.categoryKo), \(status), \($0)" }
                ?? "\(choice.name), \(choice.kind.categoryKo), \(status)"
        )
        .accessibilityIdentifier("live-surface-tile-\(choice.kind.rawValue)")
    }
}
