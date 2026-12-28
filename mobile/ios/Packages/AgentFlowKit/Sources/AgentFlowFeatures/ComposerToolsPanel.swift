import AgentFlowDesignSystem
import SwiftUI

extension View {
    @ViewBuilder func composerToolPresentation<Content: View>(
        isPresented: Binding<Bool>,
        onDismiss: @escaping () -> Void,
        @ViewBuilder content: @escaping () -> Content
    ) -> some View {
        #if os(iOS)
        if UIDevice.current.userInterfaceIdiom == .phone {
            mobileDrawer(isPresented: isPresented, onDismiss: onDismiss, content: content)
        } else {
            sheet(isPresented: isPresented, onDismiss: onDismiss, content: content)
        }
        #else
        sheet(isPresented: isPresented, onDismiss: onDismiss, content: content)
        #endif
    }
}

struct ComposerToolsPanel<Content: View>: View {
    let close: () -> Void
    @ViewBuilder let content: () -> Content
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.dynamicTypeSize) private var size
    @ScaledMetric(relativeTo: .headline) private var titleSize = AgentFlowTypeSize.title
    @State private var expandedToLarge = false

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        #if os(iOS)
        if UIDevice.current.userInterfaceIdiom == .phone {
            GeometryReader { proxy in
                let available = proxy.size.height
                let desired = max(ComposerLayoutMetrics.toolPanelHeight, available * 0.72)
                let canExpandToLarge = !size.isAccessibilitySize && desired < available
                let targetHeight = (!canExpandToLarge || expandedToLarge)
                    ? available
                    : min(available, desired)
                ZStack(alignment: .bottom) {
                    Color.black.opacity(AgentFlowOpacity.scrim)
                        .ignoresSafeArea()
                        .onTapGesture(perform: close)
                        .accessibilityHidden(true)
                    panel(
                        palette,
                        showsGrabber: true,
                        canExpandToLarge: canExpandToLarge,
                        bottomPadding: proxy.safeAreaInsets.bottom + AgentFlowSpace.u6
                    )
                    .frame(height: max(0, targetHeight))
                    .background(
                        palette.sheetBg.clipShape(UnevenRoundedRectangle(
                            topLeadingRadius: AgentFlowRadius.xl2, topTrailingRadius: AgentFlowRadius.xl2
                        )).ignoresSafeArea(edges: .bottom)
                    )
                    .accessibilityAction(.escape, close)
                }
                .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .bottom)
            }
        } else {
            sheetPanel(palette)
        }
        #else
        sheetPanel(palette)
        #endif
    }

    private func panel(
        _ palette: AgentFlowPalette,
        showsGrabber: Bool,
        canExpandToLarge: Bool = false,
        bottomPadding: CGFloat
    ) -> some View {
        VStack(spacing: 0) {
            VStack(spacing: 0) {
                if showsGrabber {
                    Capsule()
                        .fill(palette.line2)
                        .frame(width: 36, height: 5)
                        .padding(.top, AgentFlowSpace.u2)
                        .accessibilityHidden(true)
                }
                HStack(spacing: AgentFlowSpace.u2) {
                    Text("입력 도구")
                        .font(.system(size: titleSize, weight: .bold))
                        .fixedSize(horizontal: false, vertical: true)
                        .accessibilityAddTraits(.isHeader)
                    Spacer(minLength: 0)
                    Button(action: close) {
                        Image(systemName: "xmark")
                            .font(.system(size: AgentFlowComponentSize.iconLg, weight: .medium))
                            .frame(width: ComposerLayoutMetrics.buttonTouchTarget, height: ComposerLayoutMetrics.buttonTouchTarget)
                            .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .accessibilityLabel("닫기")
                    .accessibilityIdentifier("composer-tools-close")
                }
                .padding(.leading, ComposerLayoutMetrics.toolInset + AgentFlowSpace.u1)
                .padding(.trailing, ComposerLayoutMetrics.toolInset)
                .padding(.top, showsGrabber ? AgentFlowSpace.u1 : ComposerLayoutMetrics.toolTopInset)
            }
            .contentShape(Rectangle())
            .simultaneousGesture(DragGesture().onEnded { value in
                if value.translation.height < -ComposerLayoutMetrics.buttonTouchTarget &&
                    abs(value.translation.width) < abs(value.translation.height) {
                    if canExpandToLarge {
                        withAnimation(AgentFlowMotion.quickSpring) {
                            expandedToLarge = true
                        }
                    }
                } else if value.translation.height > ComposerLayoutMetrics.buttonTouchTarget &&
                    abs(value.translation.width) < value.translation.height {
                    if canExpandToLarge && expandedToLarge {
                        withAnimation(AgentFlowMotion.quickSpring) {
                            expandedToLarge = false
                        }
                    } else {
                        close()
                    }
                }
            })
            ScrollView {
                VStack(alignment: .leading, spacing: ComposerLayoutMetrics.toolGap) {
                    content()
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(.horizontal, ComposerLayoutMetrics.toolInset)
                .padding(.bottom, bottomPadding)
            }
        }
        .foregroundStyle(palette.fg)
        .tint(palette.fg)
    }

    private func sheetPanel(_ palette: AgentFlowPalette) -> some View {
        panel(palette, showsGrabber: false, bottomPadding: AgentFlowSpace.u6)
        .background(palette.sheetBg)
        .presentationBackground(palette.sheetBg)
        .presentationDetents([.fraction(AgentFlowLayout.composerToolsFraction), .large])
        .presentationContentInteraction(.scrolls)
        .presentationCornerRadius(AgentFlowRadius.xl2)
        .presentationDragIndicator(.visible)
    }
}

struct ComposerToolRow: View {
    let title: String
    let icon: String
    var shortcut: String?
    let select: () -> Void
    @Environment(\.colorScheme) private var colorScheme
    @ScaledMetric(relativeTo: .body) private var labelSize = AgentFlowTypeSize.body

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        Button(action: select) {
            HStack(spacing: AgentFlowSpace.u3) {
                Image(systemName: icon)
                    .font(.system(size: AgentFlowComponentSize.iconMd, weight: .regular))
                    .foregroundStyle(palette.fg2)
                    .frame(width: AgentFlowComponentSize.iconLg)
                    .accessibilityHidden(true)
                Text(title)
                    .font(.system(size: labelSize, weight: .regular))
                    .foregroundStyle(palette.fg)
                    .multilineTextAlignment(.leading)
                    .fixedSize(horizontal: false, vertical: true)
                Spacer(minLength: 0)
                if let shortcut {
                    Text(shortcut)
                        .font(AgentFlowFont.mono)
                        .foregroundStyle(palette.fg3)
                        .accessibilityHidden(true)
                }
            }
            .padding(.horizontal, AgentFlowSpace.u3)
            .padding(.vertical, AgentFlowSpace.u1)
            .frame(maxWidth: .infinity, minHeight: ComposerLayoutMetrics.buttonTouchTarget, alignment: .leading)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(title)
    }
}

extension HomeComposerQuickAction {
    var isComposerShortcut: Bool {
        switch destination {
        case .openBots, .chooseProject, .openMaterials, .openPair: true
        case .fillPrompt, .openConfirmations, .openProjects: false
        }
    }
}
